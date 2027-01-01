//! Read-only filesystem snapshots that do not follow symlinked parents.
use crate::{Error, Result, context::validate_absolute, error::io_error};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};

#[cfg(target_os = "macos")]
pub(crate) mod acl;
const MAX_CONTENT: u64 = 16 * 1024 * 1024;
const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fingerprint {
    pub device: u64,
    pub inode: u64,
    pub links: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: i64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

impl Fingerprint {
    #[allow(clippy::unnecessary_cast)] // stat field widths differ across Unix platforms.
    pub(crate) fn from_stat(s: &fs::Stat) -> Self {
        Self {
            device: s.st_dev as u64,
            inode: s.st_ino as u64,
            links: s.st_nlink as u64,
            mode: s.st_mode as u32,
            uid: s.st_uid,
            gid: s.st_gid,
            size: s.st_size as i64,
            modified: (s.st_mtime as i64, s.st_mtime_nsec as i64),
            changed: (s.st_ctime as i64, s.st_ctime_nsec as i64),
        }
    }

    fn same_identity_and_access(&self, other: &Self) -> bool {
        self.device == other.device
            && self.inode == other.inode
            && self.mode == other.mode
            && self.uid == other.uid
            && self.gid == other.gid
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Missing,
    Regular,
    Directory,
    Symlink,
    Special,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parent {
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: Kind,
    pub fingerprint: Option<Fingerprint>,
    /// Includes every existing parent, even when a later component is absent.
    pub parents: Vec<Parent>,
    pub link_target: Option<PathBuf>,
    pub sha256: Option<String>,
    pub sensitive: bool,
}

impl Entry {
    pub(crate) fn stable_parents(mut self) -> Self {
        stabilize_parents(&mut self.parents);
        self
    }
}

pub(crate) fn stabilize_parents(parents: &mut [Parent]) {
    for parent in parents {
        parent.fingerprint.links = 0;
        parent.fingerprint.size = 0;
        parent.fingerprint.modified = (0, 0);
        parent.fingerprint.changed = (0, 0);
    }
}

pub(crate) fn same_parent_identity_and_access(a: &[Parent], b: &[Parent]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.path == b.path && a.fingerprint.same_identity_and_access(&b.fingerprint)
        })
}

pub(crate) struct ParentHandle {
    pub(crate) directory: File,
    pub(crate) name: OsString,
    pub(crate) parents: Vec<Parent>,
    pub(crate) missing: bool,
}

pub(crate) fn parent_handle(path: &Path) -> Result<ParentHandle> {
    parent_handle_with(path, |_, _| Ok(()))
}

pub(crate) fn parent_handle_with(
    path: &Path,
    mut check: impl FnMut(&File, &Path) -> Result<()>,
) -> Result<ParentHandle> {
    validate_output_path(path)?;
    let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) else {
        return Err(Error::Invalid("cannot inspect root as a file".into()));
    };
    let name = file_name.to_owned();
    let mut directory = File::from(
        fs::open("/", DIRECTORY_FLAGS, Mode::empty())
            .map_err(|e| io_error("open filesystem root", path, e))?,
    );
    let mut walked = PathBuf::from("/");
    let mut parents = vec![];
    for component in parent.components() {
        let Component::Normal(part) = component else {
            continue;
        };
        check(&directory, &walked)?;
        parents.push(parent_record(&directory, &walked)?);
        walked.push(part);
        match fs::openat(&directory, part, DIRECTORY_FLAGS, Mode::empty()) {
            Ok(fd) => directory = File::from(fd),
            Err(rustix::io::Errno::NOENT) => {
                return Ok(ParentHandle {
                    directory,
                    name,
                    parents,
                    missing: true,
                });
            }
            Err(e) => {
                return Err(io_error(
                    "open parent folder: choose a path whose parent folders are real directories, not symlinks",
                    &walked,
                    e,
                ));
            }
        }
    }
    check(&directory, &walked)?;
    parents.push(parent_record(&directory, &walked)?);
    Ok(ParentHandle {
        directory,
        name,
        parents,
        missing: false,
    })
}

pub(crate) fn checked_parent(path: &Path) -> Result<ParentHandle> {
    #[cfg(target_os = "macos")]
    let handle = parent_handle_with(path, acl::require_no_write_grants)?;
    #[cfg(not(target_os = "macos"))]
    let handle = parent_handle(path)?;
    trusted_parents(&handle.parents)?;
    Ok(handle)
}

pub(crate) fn trusted_parents(parents: &[Parent]) -> Result<()> {
    for (index, parent) in parents.iter().enumerate() {
        let sticky_ancestor = parent.fingerprint.mode & 0o1000 != 0 && index + 1 < parents.len();
        if !trusted_folder(&parent.fingerprint, false, sticky_ancestor) {
            return Err(Error::Invalid(format!(
                "Folder {} is not trusted. Use a folder owned by you or root and not writable by others.",
                parent.path.display()
            )));
        }
    }
    Ok(())
}

pub(crate) fn group_writable_by_us(gid: u32) -> bool {
    rustix::process::getegid().as_raw() == gid
        || rustix::process::getgroups()
            .is_ok_and(|groups| groups.iter().any(|group| group.as_raw() == gid))
}

pub(crate) fn trusted_folder(
    fingerprint: &Fingerprint,
    owner_must_be_user: bool,
    sticky_ancestor: bool,
) -> bool {
    let user = rustix::process::geteuid().as_raw();
    let owned = fingerprint.uid == user || (!owner_must_be_user && fingerprint.uid == 0);
    let group_write =
        fingerprint.mode & 0o020 != 0 && !group_writable_by_us(fingerprint.gid) && !sticky_ancestor;
    let other_write = fingerprint.mode & 0o002 != 0 && !sticky_ancestor;
    owned && !group_write && !other_write
}

pub(crate) fn trusted_file(fingerprint: &Fingerprint) -> bool {
    fingerprint.mode & 0o170000 == 0o100000
        && trusted_folder(fingerprint, true, false)
        && fingerprint.links == 1
        && fingerprint.mode & 0o7000 == 0
}

fn parent_record(file: &File, path: &Path) -> Result<Parent> {
    Ok(Parent {
        path: path.to_owned(),
        fingerprint: Fingerprint::from_stat(
            &fs::fstat(file).map_err(|e| io_error("inspect directory", path, e))?,
        ),
    })
}

pub(crate) struct PrivateDirectorySnapshot {
    directory: File,
    parents: Vec<Parent>,
}

impl PrivateDirectorySnapshot {
    pub(crate) fn open(path: &Path, held: &File) -> Result<Self> {
        let parent = parent_handle(path)?;
        if parent.missing {
            return Err(Error::Invalid("transaction folder is missing".into()));
        }
        let directory = File::from(
            fs::openat(
                &parent.directory,
                &parent.name,
                DIRECTORY_FLAGS,
                Mode::empty(),
            )
            .map_err(|e| io_error("open transaction folder without following links", path, e))?,
        );
        let record = parent_record(&directory, path)?;
        let held =
            fs::fstat(held).map_err(|e| io_error("inspect held transaction folder", path, e))?;
        if !record
            .fingerprint
            .same_identity_and_access(&Fingerprint::from_stat(&held))
            || record.fingerprint.uid != rustix::process::geteuid().as_raw()
            || record.fingerprint.mode & 0o077 != 0
        {
            return Err(Error::Invalid(
                "transaction folder replaced or permissions changed".into(),
            ));
        }
        let mut parents = parent.parents;
        parents.push(record);
        Ok(Self { directory, parents })
    }

    pub(crate) fn verify_named(&self) -> Result<()> {
        let (record, ancestors) = self.parents.split_last().expect("opened directory");
        let parent = parent_handle(&record.path)?;
        if parent.missing || !same_parent_identity_and_access(ancestors, &parent.parents) {
            return Err(Error::Invalid(
                "transaction folder parent replaced or permissions changed".into(),
            ));
        }
        let named = fs::statat(&parent.directory, &parent.name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("recheck named transaction folder", &record.path, e))?;
        if !record
            .fingerprint
            .same_identity_and_access(&Fingerprint::from_stat(&named))
        {
            return Err(Error::Invalid(
                "transaction folder replaced or permissions changed".into(),
            ));
        }
        Ok(())
    }
}

fn with_entry_parent<T>(
    path: &Path,
    snapshot: Option<&PrivateDirectorySnapshot>,
    observe: impl FnOnce(Option<&File>, &std::ffi::OsStr, &[Parent]) -> Result<T>,
) -> Result<T> {
    if let Some(snapshot) = snapshot {
        validate_output_path(path)?;
        let record = snapshot.parents.last().expect("opened directory");
        let name = path
            .file_name()
            .filter(|_| path.parent() == Some(&record.path))
            .ok_or_else(|| Error::Invalid("expected a direct transaction folder entry".into()))?;
        observe(Some(&snapshot.directory), name, &snapshot.parents)
    } else {
        let handle = parent_handle(path)?;
        observe(
            (!handle.missing).then_some(&handle.directory),
            &handle.name,
            &handle.parents,
        )
    }
}

/// Output formats intentionally reject non-UTF-8 paths rather than corrupting their identity.
pub fn validate_output_path(path: &Path) -> Result<()> {
    validate_absolute(path)?;
    if path.to_str().is_none() {
        return Err(Error::Invalid(
            "non-UTF-8 paths cannot be represented in Dort reports".into(),
        ));
    }
    Ok(())
}

/// Hash only owned, single-link regular files. Never read directory/special/link contents.
pub fn inspect(path: &Path, hash: bool) -> Result<Entry> {
    inspect_in(path, hash, None)
}

pub(crate) fn inspect_in(
    path: &Path,
    hash: bool,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<Entry> {
    inspect_inner(path, hash, snapshot, false)
}

pub(crate) fn inspect_link_file(path: &Path, hash: bool) -> Result<Entry> {
    inspect_link_file_in(path, hash, None)
}

pub(crate) fn inspect_apply_destination(path: &Path) -> Result<Entry> {
    inspect_link_file_checked(path, true, true, |_| Ok(()))
}

pub(crate) fn inspect_adoption_source(repository: &Path, path: &Path) -> Result<Entry> {
    let relative = path
        .strip_prefix(repository)
        .map_err(|_| Error::Invalid("adoption source must be inside the repository".into()))?;
    inspect_link_file_checked(path, true, false, |entry| {
        entry.sensitive = sensitive_path(relative);
        Ok(())
    })
}

pub(crate) fn inspect_link_file_checked(
    path: &Path,
    hash: bool,
    review_sensitive_name: bool,
    check: impl FnOnce(&mut Entry) -> Result<()>,
) -> Result<Entry> {
    with_entry_parent(path, None, |directory, name, parents| {
        let mut entry = inspect_at(path, false, directory, name, parents, false)?;
        check(&mut entry)?;
        if hash && let Some(directory) = directory {
            fingerprint_content(&mut entry, directory, name, true, review_sensitive_name)?
        }
        Ok(entry)
    })
}

pub(crate) fn inspect_link_file_in(
    path: &Path,
    hash: bool,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<Entry> {
    inspect_inner(path, hash, snapshot, true)
}

fn inspect_inner(
    path: &Path,
    hash: bool,
    snapshot: Option<&PrivateDirectorySnapshot>,
    fingerprint_warnings: bool,
) -> Result<Entry> {
    with_entry_parent(path, snapshot, |directory, name, parents| {
        inspect_at(path, hash, directory, name, parents, fingerprint_warnings)
    })
}

fn inspect_at(
    path: &Path,
    hash: bool,
    directory: Option<&File>,
    name: &std::ffi::OsStr,
    parents: &[Parent],
    fingerprint_warnings: bool,
) -> Result<Entry> {
    let mut entry = Entry {
        path: path.to_owned(),
        kind: Kind::Missing,
        fingerprint: None,
        parents: parents.to_vec(),
        link_target: None,
        sha256: None,
        sensitive: sensitive_path(path),
    };
    let Some(directory) = directory else {
        return Ok(entry);
    };
    let stat = match fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(entry),
        Err(e) => return Err(io_error("inspect file", path, e)),
    };
    entry.kind = match FileType::from_raw_mode(stat.st_mode) {
        FileType::RegularFile => Kind::Regular,
        FileType::Directory => Kind::Directory,
        FileType::Symlink => Kind::Symlink,
        _ => Kind::Special,
    };
    let fingerprint = Fingerprint::from_stat(&stat);
    if entry.kind == Kind::Symlink {
        let target = fs::readlinkat(directory, name, Vec::new())
            .map_err(|e| io_error("read link", path, e))?;
        let target = PathBuf::from(OsString::from_vec(target.into_bytes()));
        if target.to_str().is_none() {
            return Err(Error::Invalid(
                "non-UTF-8 link targets cannot be represented in Dort reports".into(),
            ));
        }
        entry.link_target = Some(target);
        let after = fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("recheck link", path, e))?;
        if fingerprint != Fingerprint::from_stat(&after) {
            return Err(Error::Invalid("link changed during observation".into()));
        }
    }
    entry.fingerprint = Some(fingerprint);
    if hash {
        fingerprint_content(&mut entry, directory, name, fingerprint_warnings, false)?;
    }
    Ok(entry)
}

fn fingerprint_content(
    entry: &mut Entry,
    directory: &File,
    name: &std::ffi::OsStr,
    fingerprint_warnings: bool,
    review_sensitive_name: bool,
) -> Result<()> {
    let sensitive_name = entry.sensitive;
    if let Some(fingerprint) = &entry.fingerprint
        && entry.kind == Kind::Regular
        && fingerprint.links == 1
        && fingerprint.uid == rustix::process::geteuid().as_raw()
        && (!sensitive_name || (review_sensitive_name && fingerprint.mode & 0o7000 == 0))
    {
        let bytes = read_at_checked(directory, name, &entry.path, fingerprint, MAX_CONTENT)?;
        let finding = content_sensitivity(&bytes);
        entry.sensitive = sensitive_name || finding != ContentSensitivity::Clear;
        if finding == ContentSensitivity::Clear
            || (!sensitive_name && fingerprint_warnings && finding == ContentSensitivity::Ambiguous)
        {
            entry.sha256 = Some(format!("{:x}", Sha256::digest(&bytes)));
        }
    }
    Ok(())
}

use std::os::unix::ffi::OsStringExt;

pub(crate) fn read_checked(
    handle: &ParentHandle,
    path: &Path,
    expected: &Fingerprint,
) -> Result<Vec<u8>> {
    read_checked_bounded(handle, path, expected, MAX_CONTENT)
}

pub(crate) fn read_checked_bounded(
    handle: &ParentHandle,
    path: &Path,
    expected: &Fingerprint,
    limit: u64,
) -> Result<Vec<u8>> {
    read_at_checked(&handle.directory, &handle.name, path, expected, limit)
}

pub(crate) fn read_at_checked(
    directory: &File,
    name: &std::ffi::OsStr,
    path: &Path,
    expected: &Fingerprint,
    limit: u64,
) -> Result<Vec<u8>> {
    if expected.size < 0 || expected.size as u64 > limit {
        return Err(Error::Invalid(
            "file exceeds the observation size limit".into(),
        ));
    }
    let mut file = File::from(
        fs::openat(
            directory,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io_error("open regular file without following links", path, e))?,
    );
    let before = fs::fstat(&file).map_err(|e| io_error("inspect open file", path, e))?;
    if &Fingerprint::from_stat(&before) != expected {
        return Err(Error::Invalid("file changed before observation".into()));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error("read regular file", path, e))?;
    let after = fs::fstat(&file).map_err(|e| io_error("recheck open file", path, e))?;
    let named = fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| io_error("recheck named file", path, e))?;
    if bytes.len() as u64 > limit
        || Fingerprint::from_stat(&after) != *expected
        || Fingerprint::from_stat(&named) != *expected
    {
        return Err(Error::Invalid("file changed during observation".into()));
    }
    Ok(bytes)
}

/// Read a manifest through the same no-follow boundary. Contents are never in snapshots.
pub fn read_manifest(path: &Path) -> Result<(crate::Manifest, Entry)> {
    read_manifest_in(path, None)
}

pub(crate) fn read_manifest_in(
    path: &Path,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<(crate::Manifest, Entry)> {
    let (bytes, entry) = read_manifest_bytes_in(path, snapshot)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        Error::Invalid(format!(
            "Configuration file {path:?} is not UTF-8 text. Save it as UTF-8 and try again."
        ))
    })?;
    Ok((crate::Manifest::parse(text)?, entry))
}

pub fn inspect_manifest(path: &Path) -> Result<Entry> {
    read_manifest_bytes(path).map(|(_, entry)| entry)
}

pub(crate) fn read_manifest_bytes(path: &Path) -> Result<(Vec<u8>, Entry)> {
    read_manifest_bytes_in(path, None)
}

fn read_manifest_bytes_in(
    path: &Path,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<(Vec<u8>, Entry)> {
    let mut entry = inspect_in(path, false, snapshot)?;
    let fp = entry
        .fingerprint
        .as_ref()
        .filter(|f| {
            entry.kind == Kind::Regular
                && f.links == 1
                && f.uid == rustix::process::geteuid().as_raw()
        })
        .ok_or_else(|| {
            Error::Invalid(match entry.kind {
                Kind::Missing => format!(
                    "Configuration file {path:?} is missing. Check that you chose a Dort repository."
                ),
                Kind::Symlink => format!(
                    "Configuration file {path:?} is a symbolic link. Dort only reads a regular file at this path."
                ),
                Kind::Regular => format!(
                    "Dort could not verify that {path:?} is a file you own with no hard links to it. Check its ownership and links."
                ),
                _ => format!(
                    "Configuration file {path:?} is not a regular file. Check that you chose the right repository."
                ),
            })
        })?;
    let bytes = with_entry_parent(path, snapshot, |directory, name, parents| {
        let directory = directory
            .filter(|_| same_parent_identity_and_access(parents, &entry.parents))
            .ok_or_else(|| Error::Invalid(format!(
                "The folder for {path:?} changed while Dort read it. Check the folder before trying again."
            )))?;
        read_at_checked(directory, name, path, fp, MAX_CONTENT)
    })?;
    entry.sha256 = Some(format!("{:x}", Sha256::digest(&bytes)));
    Ok((bytes, entry))
}

/// Normalize a link lexically; this does not grant permission to follow it.
pub fn link_path(entry: &Entry) -> Option<PathBuf> {
    let raw = entry.link_target.as_ref()?;
    let path = if raw.is_absolute() {
        raw.clone()
    } else {
        entry.path.parent()?.join(raw)
    };
    let mut normalized = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(name) => normalized.push(name),
            Component::ParentDir => {
                normalized.pop();
            }
            _ => {}
        }
    }
    Some(normalized)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Regular,
    Directory,
    Special,
    Broken,
    Loop,
    UnsafeParent,
}

/// Resolve terminal symlink chains only. Symlinked parents remain forbidden, not followed.
pub fn link_state(entry: &Entry) -> Result<LinkState> {
    let mut current = entry.clone();
    let mut seen = BTreeSet::new();
    for _ in 0..40 {
        if !seen.insert(current.path.clone()) {
            return Ok(LinkState::Loop);
        }
        let Some(path) = link_path(&current) else {
            return Ok(match current.kind {
                Kind::Missing => LinkState::Broken,
                Kind::Regular => LinkState::Regular,
                Kind::Directory => LinkState::Directory,
                _ => LinkState::Special,
            });
        };
        current = match inspect(&path, false) {
            Ok(entry) => entry,
            Err(_) => return Ok(LinkState::UnsafeParent),
        };
    }
    Ok(LinkState::Loop)
}

/// Conservative filename heuristic, not a proof that other files contain no secrets.
pub fn sensitive_path(path: &Path) -> bool {
    path.components()
        .any(|part| sensitive_name(part.as_os_str()))
}

pub(crate) fn sensitive_name(name: &std::ffi::OsStr) -> bool {
    let bytes = name.as_bytes();
    let lower;
    let bytes = if bytes.iter().any(u8::is_ascii_uppercase) {
        lower = bytes.to_ascii_lowercase();
        lower.as_slice()
    } else {
        bytes
    };
    let name = String::from_utf8_lossy(bytes);
    [
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        ".env",
        "keychains",
        "keyring",
        "keyrings",
        "gh",
        "gcloud",
        "vault",
        "rclone",
        "age",
        "sops",
        "credentials",
        "credential",
        "secrets",
        "secret",
        "privatekeys",
        "passwords",
        "auth",
        "auth.json",
        ".auth.json",
        ".auth",
        ".sessions",
        "authentication",
        "session",
        "sessions",
        "session-store",
        "sessionstore",
        "cookies",
        "cookies.sqlite",
        "login data",
        "1password",
        "bitwarden",
        "keepass",
        "keepassxc",
        "lastpass",
        ".password-store",
    ]
    .contains(&name.as_ref())
        || [
            "auth",
            "authentication",
            "credential",
            "credentials",
            "secret",
            "secrets",
            "session",
            "sessions",
            "cookies",
        ]
        .contains(&name.trim_start_matches('.').split('.').next().unwrap_or(""))
        || name.starts_with(".env.")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || name.starts_with("id_dsa")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.contains("token")
}

#[derive(PartialEq, Eq)]
enum ContentSensitivity {
    Clear,
    Ambiguous,
    Secret,
}

pub(crate) fn sensitive_content(bytes: &[u8]) -> bool {
    content_sensitivity(bytes) != ContentSensitivity::Clear
}

fn content_sensitivity(bytes: &[u8]) -> ContentSensitivity {
    let lower = bytes.to_ascii_lowercase();
    let contains = |needle: &[u8]| lower.windows(needle.len()).any(|part| part == needle);
    if [
        b"private key".as_slice(),
        b"private_key",
        b"age-secret-key-",
    ]
    .into_iter()
    .any(contains)
        || lower
            .split(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'-' | b'_'))
            .any(|word| {
                [b"ghp_".as_slice(), b"github_pat_", b"sk-proj-", b"xoxb-"]
                    .into_iter()
                    .any(|prefix| word.starts_with(prefix) && word.len() >= prefix.len() + 20)
            })
    {
        return ContentSensitivity::Secret;
    }
    if [
        b"\"password\"".as_slice(),
        b"\"token\"",
        b"\"secret\"",
        b"\"credentials\"",
        b"accesstoken",
        b"apikey",
        b"clientsecret",
        b"authorization:",
        b"bearer ",
        b"password=",
        b"password =",
        b"token=",
        b"token =",
        b"secret=",
        b"secret =",
        b"aws_access_key_id",
        b"oauth_token",
        b"access_token",
        b"api_key",
        b"api-key",
        b"client_secret",
        b"secret_access_key",
    ]
    .into_iter()
    .any(contains)
    {
        ContentSensitivity::Ambiguous
    } else {
        ContentSensitivity::Clear
    }
}

pub(crate) struct DiscoveryDirectory {
    directory: File,
    parents: Vec<Parent>,
}

impl DiscoveryDirectory {
    pub(crate) fn open(path: &Path, expected: Option<&Entry>) -> Result<Option<Self>> {
        let handle = parent_handle(path)?;
        if handle.missing {
            return Ok(None);
        }
        let directory = open_discovery_directory(&handle.directory, &handle.name, path)?;
        let record = parent_record(&directory, path)?;
        if let Some(entry) = expected
            && (!same_parent_identity_and_access(&handle.parents, &entry.parents)
                || !entry
                    .fingerprint
                    .as_ref()
                    .is_some_and(|fp| fp.same_identity_and_access(&record.fingerprint)))
        {
            return Err(Self::changed(path));
        }
        let mut parents = handle.parents;
        parents.push(record);
        Ok(Some(Self { directory, parents }))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.parents.last().expect("opened directory").path
    }

    pub(crate) fn names(&self, limit: usize) -> Result<Vec<OsString>> {
        directory_names(&self.directory, self.path(), limit)
    }

    pub(crate) fn inspect_child(&self, path: &Path) -> Result<Entry> {
        let name = path
            .file_name()
            .filter(|_| path.parent() == Some(self.path()))
            .ok_or_else(|| Error::Invalid("expected a direct discovery folder entry".into()))?;
        inspect_at(
            path,
            false,
            Some(&self.directory),
            name,
            &self.parents,
            false,
        )
    }

    pub(crate) fn verify_named(&self) -> Result<()> {
        if Self::open(self.path(), None)?
            .is_none_or(|current| !same_parent_identity_and_access(&self.parents, &current.parents))
        {
            return Err(Self::changed(self.path()));
        }
        Ok(())
    }

    fn changed(path: &Path) -> Error {
        Error::Invalid(format!(
            "Discovery folder or parent replaced or permissions changed: {}",
            path.display()
        ))
    }
}

/// Enumerate names through a retained no-follow directory descriptor, with a hard limit.
pub(crate) fn names(path: &Path, limit: usize) -> Result<Vec<OsString>> {
    names_in(path, limit, None)
}

pub(crate) fn names_in(
    path: &Path,
    limit: usize,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<Vec<OsString>> {
    list_names(path, Some(limit), snapshot)
}

pub(crate) fn all_names(path: &Path) -> Result<Vec<OsString>> {
    list_names(path, None, None)
}

fn list_names(
    path: &Path,
    limit: Option<usize>,
    snapshot: Option<&PrivateDirectorySnapshot>,
) -> Result<Vec<OsString>> {
    with_entry_parent(path, snapshot, |directory, name, _| {
        let Some(directory) = directory else {
            return Ok(vec![]);
        };
        list_directory(
            &open_discovery_directory(directory, name, path)?,
            path,
            limit,
        )
    })
}

fn open_discovery_directory(directory: &File, name: &std::ffi::OsStr, path: &Path) -> Result<File> {
    fs::openat(directory, name, DIRECTORY_FLAGS, Mode::empty())
        .map(File::from)
        .map_err(|e| io_error("open discovery directory without following links", path, e))
}

pub(crate) const ENTRY_LIMIT_ERROR: &str = "discovery entry limit exceeded";

pub(crate) fn directory_names(
    directory: &File,
    path: &Path,
    limit: usize,
) -> Result<Vec<OsString>> {
    list_directory(directory, path, Some(limit))
}

pub(crate) fn all_directory_names(directory: &File, path: &Path) -> Result<Vec<OsString>> {
    list_directory(directory, path, None)
}

fn list_directory(directory: &File, path: &Path, limit: Option<usize>) -> Result<Vec<OsString>> {
    let mut names = vec![];
    let dir =
        fs::Dir::read_from(directory).map_err(|e| io_error("read discovery directory", path, e))?;
    for item in dir {
        let item = item.map_err(|e| io_error("read discovery entry", path, e))?;
        let name = item.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        if limit == Some(names.len()) {
            return Err(Error::Invalid(ENTRY_LIMIT_ERROR.into()));
        }
        names.push(OsString::from_vec(name.to_vec()));
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(mode: u32, uid: u32, gid: u32) -> Fingerprint {
        Fingerprint {
            device: 0,
            inode: 0,
            links: 1,
            mode,
            uid,
            gid,
            size: 0,
            modified: (0, 0),
            changed: (0, 0),
        }
    }

    #[test]
    fn sticky_ancestors_accept_group_and_other_write() {
        let other_gid = u32::MAX;
        let sticky_shared = folder(0o41777, 0, other_gid);
        assert!(trusted_folder(&sticky_shared, false, true));
        assert!(!trusted_folder(&sticky_shared, false, false));
    }

    #[test]
    fn group_write_is_trusted_only_for_our_groups() {
        let user = rustix::process::geteuid().as_raw();
        let gid = rustix::process::getegid().as_raw();
        assert!(trusted_folder(&folder(0o40770, user, gid), true, false));
        assert!(!trusted_folder(
            &folder(0o40770, user, u32::MAX),
            true,
            false
        ));
    }
}
