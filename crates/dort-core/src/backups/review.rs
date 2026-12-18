use super::{
    Backup, Kind, canonical_copies, current_source, direct_location, invalid, publish_index,
};
use crate::{
    Result, adoption,
    context::HostContext,
    error::io_error,
    history::{self, Action, Item, Outcome, Recorder},
    journal,
    local::LocalConfig,
    observation::{self, Fingerprint, Parent, ParentHandle},
    pins,
    state::{PrivateDir, WriterLock},
};
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags},
    io::Errno,
    process::{self, Gid},
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs::File,
    path::{Path, PathBuf},
};

const TEXT_LIMIT: u64 = 256 * 1024;
pub(super) const BEFORE: &str = "before.txt";
const RECEIPT: &str = "restore.json";
const DISPLACED: &str = "displaced";

pub struct VersionReview {
    target: PathBuf,
    current: String,
    saved: String,
    approval: Option<RestoreApproval>,
}

impl VersionReview {
    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    pub fn saved(&self) -> &str {
        &self.saved
    }

    pub fn can_restore(&self) -> bool {
        self.approval.is_some()
    }

    pub fn approve(self) -> Result<RestoreApproval> {
        self.approval.ok_or_else(|| {
            if self.current == self.saved {
                invalid("There is no change to restore.")
            } else {
                invalid("Atomic restore requires the original and Dort state to be on the same supported filesystem.")
            }
        })
    }
}

pub struct RestoreApproval {
    host: HostContext,
    backup: Backup,
    target: PathBuf,
    parents: Vec<Parent>,
    current: Fingerprint,
    current_hash: String,
    saved_hash: String,
}

pub struct RestoredVersion {
    pub target: PathBuf,
    pub saved_current: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    target: PathBuf,
    sha256: String,
    mode: u32,
}

pub(super) fn root(host: &HostContext) -> PathBuf {
    host.state_dir.join("backup-restores")
}

pub(super) fn receipt_backup(host: &HostContext, slot: &Path) -> Result<Option<Backup>> {
    let Some(dir) = PrivateDir::open(slot, false)? else {
        return Ok(None);
    };
    #[cfg(target_os = "macos")]
    observation::acl::require_private_stage(&dir.file, slot)?;
    let Some(text) = dir.read_bounded(RECEIPT, 8192)? else {
        return Ok(None);
    };
    let bad_receipt = || invalid("The saved copy's restore record could not be verified.");
    let receipt: Receipt = serde_json::from_str(&text).map_err(|_| bad_receipt())?;
    if receipt.schema != 1
        || receipt.mode & !0o777 != 0
        || !journal::valid_id(&receipt.sha256)
        || !receipt
            .target
            .to_str()
            .is_some_and(|path| path.len() <= 4096)
        || observation::validate_output_path(&receipt.target).is_err()
    {
        return Err(bad_receipt());
    }
    let Some(mut row) = Backup::observe(
        host,
        Kind::OriginalFile,
        &slot.join(BEFORE),
        receipt.target.display().to_string(),
        Some(receipt.sha256),
    )?
    else {
        return Err(bad_receipt());
    };
    row.original = Some(receipt.target);
    Ok(Some(row))
}

pub(super) fn verified_receipt_backup(host: &HostContext, backup: &Backup) -> Result<Backup> {
    if direct_location(host, &backup.reference, "")
        && let Some(slot) = backup.source().parent()
        && let Some(row) = receipt_backup(host, slot)?
        && row.reference == backup.reference
        && row.expected == backup.expected
    {
        return Ok(row);
    }
    Err(changed())
}

fn changed() -> crate::Error {
    invalid("The saved version, original file, or its folder changed. Open a new review.")
}

fn ordinary_only() -> crate::Error {
    invalid("The original must be an owned regular file with one link and ordinary permissions.")
}

fn origin(host: &HostContext, backup: &Backup) -> Result<PathBuf> {
    let row = match backup.journal() {
        Some(key) => canonical_copies(host, key)?
            .into_iter()
            .find(|row| row.reference == backup.reference && row.expected == backup.expected)
            .ok_or_else(changed)?,
        None => verified_receipt_backup(host, backup)?,
    };
    row.original.ok_or_else(|| {
        invalid("The original file was not recorded as ordinary, non-sensitive content.")
    })
}

fn saved_bytes(backup: &Backup) -> Result<(Vec<u8>, String)> {
    let parent = current_source(backup)?.ok_or_else(changed)?;
    let bytes = observation::read_checked_bounded(
        &parent,
        backup.source(),
        &backup.fingerprint,
        TEXT_LIMIT,
    )?;
    let hash = journal::digest(&bytes);
    if backup.expected.as_ref() != Some(&hash) {
        return Err(changed());
    }
    Ok((bytes, hash))
}

fn text(bytes: Vec<u8>) -> Result<String> {
    if bytes.starts_with(b"age-encryption.org/")
        || bytes.starts_with(b"-----BEGIN AGE ENCRYPTED FILE-----")
        || observation::sensitive_content(&bytes)
    {
        return Err(invalid(
            "This version may contain secrets. Use copy to export the saved file privately.",
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| invalid("Text review requires UTF-8 files."))?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(invalid("Text review requires ordinary UTF-8 text."));
    }
    Ok(text)
}

fn open_target(host: &HostContext, target: &Path) -> Result<(ParentHandle, Fingerprint)> {
    if !target.starts_with(&host.home) || target == host.home {
        return Err(invalid("Only original files inside Home can be restored."));
    }
    if observation::sensitive_path(target)
        || target.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_ascii_lowercase();
            name == ".git"
                || name == "dort.toml"
                || name.starts_with(".dort-")
                || name.ends_with(".age")
        })
    {
        return Err(invalid(
            "This original is in a protected path. Use copy to export the saved file.",
        ));
    }
    let handle = observation::checked_parent(target)?;
    if handle.missing {
        return Err(invalid(
            "The original file's folder is missing. Use copy to export the saved file.",
        ));
    }
    let fp = stat(&handle.directory, &handle.name, target)?;
    if fp.size < 0 || fp.size as u64 > TEXT_LIMIT {
        return Err(invalid("Text review supports files up to 256 KiB."));
    }
    let local = LocalConfig::load(host)?;
    for path in [&host.config_dir, &host.state_dir]
        .into_iter()
        .chain(local.repositories.values().map(|r| &r.root))
    {
        if protected(target, path, &handle, &fp)? {
            return Err(invalid(
                "The original is inside Dort state, configuration, or a registered repository.",
            ));
        }
    }
    pins::guard_target(host, target)?;
    for repo in local.repositories.values() {
        let path = repo.root.join("dort.toml");
        if observation::inspect(&path, false)?.kind == observation::Kind::Missing {
            continue;
        }
        let (manifest, _) = observation::read_manifest(&path)?;
        for path in manifest
            .files
            .iter()
            .map(|f| &f.target)
            .chain(manifest.secrets.iter().map(|s| &s.target))
        {
            if protected(
                target,
                &host.target_path(path, Some(&repo.root))?,
                &handle,
                &fp,
            )? {
                return Err(invalid(
                    "Dort manages the original path. Use Files or Secrets to change it.",
                ));
            }
        }
    }
    if FileType::from_raw_mode(fp.mode as _) != FileType::RegularFile
        || fp.uid != process::geteuid().as_raw()
        || fp.links != 1
        || fp.mode & 0o7022 != 0
        || !handle
            .parents
            .last()
            .is_some_and(|p| p.fingerprint.uid == fp.uid)
    {
        return Err(ordinary_only());
    }
    Ok((handle, fp))
}

fn protected(target: &Path, path: &Path, handle: &ParentHandle, fp: &Fingerprint) -> Result<bool> {
    Ok(pins::overlap(target, path)
        || observation::inspect(path, false)?
            .fingerprint
            .is_some_and(|protected| {
                let same_inode = |candidate: &Fingerprint| {
                    candidate.device == protected.device && candidate.inode == protected.inode
                };
                same_inode(fp) || handle.parents.iter().any(|p| same_inode(&p.fingerprint))
            }))
}

fn stat(directory: &File, name: &OsStr, path: &Path) -> Result<Fingerprint> {
    match fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => Ok(Fingerprint::from_stat(&stat)),
        Err(Errno::NOENT) => Err(invalid(
            "The original file is missing. Use copy to export the saved file.",
        )),
        Err(err) => Err(io_error("inspect restore file", path, err)),
    }
}

fn plain_bytes(dir: &File, name: &OsStr, target: &Path, fp: &Fingerprint) -> Result<Vec<u8>> {
    let file = File::from(
        fs::openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io_error("open restore file", target, e))?,
    );
    let opened = fs::fstat(&file).map_err(|e| io_error("inspect restore file", target, e))?;
    if Fingerprint::from_stat(&opened) != *fp {
        return Err(changed());
    }
    #[cfg(target_os = "macos")]
    if opened.st_flags != 0 {
        return Err(ordinary_only());
    }
    ordinary_metadata(&file, target)?;
    observation::read_at_checked(dir, name, target, fp, TEXT_LIMIT)
}

fn ordinary_metadata(file: &File, target: &Path) -> Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let mut names = [0; 256];
        match fs::flistxattr(file, names.as_mut_slice()) {
            Ok(0) | Err(Errno::NOTSUP) => {}
            // macOS can attach its own process provenance to newly created files.
            #[cfg(target_os = "macos")]
            Ok(n) if &names[..n] == b"com.apple.provenance\0" => {}
            Ok(_) | Err(Errno::RANGE) => return Err(ordinary_only()),
            Err(e) => return Err(io_error("check original file attributes", target, e)),
        }
    }
    #[cfg(target_os = "macos")]
    if macos_acl(file, target)? {
        return Err(ordinary_only());
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (file, target);
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_acl(file: &File, target: &Path) -> Result<bool> {
    use std::{
        ffi::{c_int, c_void},
        os::fd::AsRawFd,
        ptr,
    };
    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, id: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    const ACL_FIRST_ENTRY: c_int = 0;
    // SAFETY: The file descriptor stays live through the ACL query.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let err = std::io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTSUP) => Ok(false),
            _ => Err(io_error("check original file access rules", target, err)),
        };
    }
    let mut entry = ptr::null_mut();
    // SAFETY: acl_get_fd_np returned a live ACL; acl_free consumes its allocation.
    let (status, err) = unsafe {
        let status = acl_get_entry(acl, ACL_FIRST_ENTRY, &mut entry);
        let err = std::io::Error::last_os_error();
        acl_free(acl);
        (status, err)
    };
    match status {
        0 => Ok(true),
        _ if err.raw_os_error() == Some(libc::EINVAL) => Ok(false),
        _ => Err(io_error("check original file access rules", target, err)),
    }
}

/// Read a verified saved version and its original without writing to either file.
/// The returned UTF-8 text is raw input for the caller's presentation layer.
pub fn review_version(host: &HostContext, backup: Backup) -> Result<VersionReview> {
    if backup.kind() != Kind::OriginalFile {
        return Err(invalid(
            "Only saved original files support text review. Use copy to export this backup.",
        ));
    }
    if backup.host_state != host.state_dir {
        return Err(changed());
    }
    if backup.fingerprint.size < 0 || backup.fingerprint.size as u64 > TEXT_LIMIT {
        return Err(invalid("Text review supports files up to 256 KiB."));
    }
    let target = origin(host, &backup)?;
    let (handle, fp) = open_target(host, &target)?;
    let current = plain_bytes(&handle.directory, &handle.name, &target, &fp)?;
    let current_hash = journal::digest(&current);
    let current = text(current)?;
    let (saved, saved_hash) = saved_bytes(&backup)?;
    let saved = text(saved)?;
    let same_filesystem = observation::inspect(&host.state_dir, false)?
        .fingerprint
        .is_some_and(|state| state.device == fp.device)
        && handle
            .parents
            .last()
            .is_some_and(|p| p.fingerprint.device == fp.device);
    let approval = (current != saved
        && same_filesystem
        && cfg!(any(target_os = "macos", target_os = "linux")))
    .then(|| RestoreApproval {
        host: host.clone(),
        backup,
        target: target.clone(),
        parents: handle.parents,
        current: fp,
        current_hash,
        saved_hash,
    });
    Ok(VersionReview {
        target,
        current,
        saved,
        approval,
    })
}

/// Restore a reviewed original and retain the exact previous contents as a saved copy.
pub fn restore_version(host: &HostContext, approval: RestoreApproval) -> Result<RestoredVersion> {
    restore_at(host, approval, || {})
}

fn restore_at(
    host: &HostContext,
    approval: RestoreApproval,
    before_exchange: impl FnOnce(),
) -> Result<RestoredVersion> {
    if approval.host.state_dir != host.state_dir
        || approval.host.config_dir != host.config_dir
        || approval.host.home != host.home
    {
        return Err(changed());
    }
    let lock = WriterLock::acquire(host)?;
    journal::ensure_writable(host)?;
    let recorder = Recorder::start(
        host,
        Action::BackupRestore,
        None,
        vec![
            Item::Path(approval.target.clone()),
            Item::Id(approval.backup.reference.id.clone()),
        ],
    );
    let result = approval.execute(host, before_exchange);
    recorder.finish(if result.is_ok() {
        Outcome::Succeeded
    } else {
        Outcome::Failed
    });
    drop(lock);
    result
}

impl RestoreApproval {
    fn verify_target(&self, host: &HostContext) -> Result<(ParentHandle, Vec<u8>)> {
        let (handle, fp) = open_target(host, &self.target)?;
        if fp != self.current
            || !observation::same_parent_identity_and_access(&handle.parents, &self.parents)
        {
            return Err(changed());
        }
        let bytes = plain_bytes(&handle.directory, &handle.name, &self.target, &fp)?;
        if journal::digest(&bytes) != self.current_hash {
            return Err(changed());
        }
        Ok((handle, bytes))
    }

    fn execute(
        self,
        host: &HostContext,
        before_exchange: impl FnOnce(),
    ) -> Result<RestoredVersion> {
        let target = &self.target;
        let (saved, hash) = saved_bytes(&self.backup)?;
        if origin(host, &self.backup)? != *target || hash != self.saved_hash {
            return Err(changed());
        }
        let (_, current) = self.verify_target(host)?;
        let parent = PrivateDir::open(&root(host), true)?.expect("created restore folder");
        let device = fs::fstat(&parent.file)
            .map_err(|e| io_error("inspect restore folder", &parent.path, e))?;
        if Fingerprint::from_stat(&device).device != self.current.device {
            return Err(invalid(
                "The original file and Dort state must be on the same filesystem for restore.",
            ));
        }
        let id = adoption::transaction_id();
        fs::mkdirat(
            &parent.file,
            id.as_str(),
            Mode::RUSR | Mode::WUSR | Mode::XUSR,
        )
        .map_err(|e| io_error("create private restore folder", &parent.path, e))?;
        parent.sync()?;
        let slot = parent.child(OsStr::new(&id))?;
        slot.create(BEFORE, &current)?;
        slot.create(DISPLACED, &saved)?;
        let stage = File::from(
            fs::openat(
                &slot.file,
                DISPLACED,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|e| io_error("open staged restore file", target, e))?,
        );
        slot.check_file(&stage, DISPLACED)?;
        ordinary_metadata(&stage, target)?;
        let mode = self.current.mode & 0o777;
        fs::fchown(&stage, None, Some(Gid::from_raw(self.current.gid)))
            .map_err(|e| io_error("preserve original file group", target, e))?;
        fs::fchmod(&stage, Mode::from_bits_truncate(mode as _))
            .map_err(|e| io_error("preserve original file permissions", target, e))?;
        stage
            .sync_all()
            .map_err(|e| io_error("sync staged restore file", target, e))?;
        let staged = Fingerprint::from_stat(
            &fs::fstat(&stage).map_err(|e| io_error("inspect staged restore file", target, e))?,
        );
        slot.create(
            RECEIPT,
            &serde_json::to_vec(&Receipt {
                schema: 1,
                target: target.clone(),
                sha256: self.current_hash.clone(),
                mode,
            })
            .map_err(|_| invalid("Could not encode the original file's restore record."))?,
        )?;
        let prior = receipt_backup(host, &slot.path)?.ok_or_else(changed)?;
        if saved_bytes(&prior)?.1 != self.current_hash {
            return Err(changed());
        }
        publish_index(host, std::slice::from_ref(&prior), None)?;
        history::backup(prior.reference());

        if origin(host, &self.backup)? != *target
            || saved_bytes(&self.backup)?.1 != self.saved_hash
            || stat(&slot.file, OsStr::new(DISPLACED), &slot.path)? != staged
        {
            return Err(changed());
        }
        let (handle, _) = self.verify_target(host)?;
        before_exchange();
        exchange(&slot, &handle, target)?;
        history::effect();
        let displaced = slot.path.join(DISPLACED);
        let state_error = |error| {
            crate::Error::Invalid(format!(
                "Could not verify restore at {}. The displaced entry is at {}. {error}",
                target.display(),
                displaced.display()
            ))
        };
        slot.sync().map_err(state_error)?;
        handle
            .directory
            .sync_all()
            .map_err(|e| state_error(io_error("sync restored file folder", target, e)))?;

        let installed = matches_exchanged(
            &handle.directory,
            &handle.name,
            target,
            &staged,
            &self.saved_hash,
        );
        let retained = matches_exchanged(
            &slot.file,
            OsStr::new(DISPLACED),
            &displaced,
            &self.current,
            &self.current_hash,
        );
        let still_named = observation::checked_parent(target).is_ok_and(|fresh| {
            observation::same_parent_identity_and_access(&fresh.parents, &handle.parents)
        });
        if !installed || !retained || !still_named {
            return Err(crate::Error::Invalid(format!(
                "A file or folder changed during restore. Check {} and the displaced entry at {}. The previous reviewed contents are also saved.",
                target.display(),
                displaced.display()
            )));
        }
        Ok(RestoredVersion {
            target: self.target,
            saved_current: prior.source().to_owned(),
        })
    }
}

fn matches_exchanged(
    dir: &File,
    name: &OsStr,
    path: &Path,
    reviewed: &Fingerprint,
    hash: &str,
) -> bool {
    let Ok(found) = stat(dir, name, path) else {
        return false;
    };
    let mut expected = reviewed.clone();
    // Atomic exchange can change ctime even when the file itself did not change.
    expected.changed = found.changed;
    found == expected
        && plain_bytes(dir, name, path, &found).is_ok_and(|bytes| journal::digest(&bytes) == hash)
}

fn exchange(slot: &PrivateDir, handle: &ParentHandle, target: &Path) -> Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        fs::renameat_with(
            &slot.file,
            DISPLACED,
            &handle.directory,
            &handle.name,
            fs::RenameFlags::EXCHANGE,
        )
        .map_err(|e| {
            io_error(
                "exchange files atomically (filesystem support required)",
                target,
                e,
            )
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (slot, handle, target);
        Err(invalid("Atomic restore is not supported on this platform."))
    }
}

#[cfg(test)]
mod tests;
