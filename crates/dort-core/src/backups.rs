//! Inventory and export of retained copies. Export never runs a recovery action.
use crate::{
    Error, Result, adoption, batch_journal,
    context::HostContext,
    error::io_error,
    journal, lifecycle_journal,
    local::{LocalConfig, repository_state_path},
    observation::{self, Fingerprint, Parent, ParentHandle},
    state::PrivateDir,
    tool_journal,
};
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(crate) mod retention;

const LIMIT: u64 = 16 * 1024 * 1024 + 64 * 1024;
const LIST_LIMIT: usize = 4096;
const WARN_AT: usize = LIST_LIMIT * 9 / 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capacity {
    #[default]
    Normal,
    NearLimit,
    AtLimit,
}

fn limited_names(path: &Path, capacity: &mut Capacity) -> Result<Vec<std::ffi::OsString>> {
    let listed = observation::names(path, LIST_LIMIT);
    let usage = match &listed {
        Ok(names) if names.len() >= LIST_LIMIT => Capacity::AtLimit,
        Ok(names) if names.len() >= WARN_AT => Capacity::NearLimit,
        Err(Error::Invalid(reason)) if reason == observation::ENTRY_LIMIT_ERROR => {
            Capacity::AtLimit
        }
        _ => Capacity::Normal,
    };
    *capacity = (*capacity).max(usage);
    listed
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    OriginalFile,
    Manifest,
    Template,
    Generated,
    EncryptedSecret,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OriginalFile => "Original file",
            Self::Manifest => "Previous manifest",
            Self::Template => "Previous template",
            Self::Generated => "Previous generated file",
            Self::EncryptedSecret => "Encrypted secret",
        }
    }
}

/// Identity of a specific saved file, not a destination to restore.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub kind: Kind,
    pub path: PathBuf,
    pub id: String,
}

impl Reference {
    fn new(kind: Kind, path: &Path, fp: &Fingerprint) -> Self {
        let id = journal::digest(
            format!(
                "{}:{}:{:?}:{:?}",
                fp.device, fp.inode, fp.modified, fp.changed
            )
            .as_bytes(),
        );
        Self {
            kind,
            path: path.to_owned(),
            id,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.path.to_str().is_some_and(|p| p.len() <= 4096)
            && crate::context::validate_absolute(&self.path).is_ok()
            && journal::valid_id(&self.id)
    }
}

pub(crate) fn record_saved_copy(kind: Kind, path: &Path) {
    if crate::history::has_active()
        && let Ok(parent) = observation::checked_parent(path)
        && !parent.missing
        && let Ok(Some(fp)) = private_source(&parent, path)
    {
        let reference = Reference::new(kind, path, &fp);
        if reference.valid() {
            crate::history::backup(reference);
        }
    }
}

pub struct Catalog {
    pub rows: Vec<Backup>,
    pub skipped: usize,
    pub capacity: Capacity,
    host_state: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Backup {
    kind: Kind,
    host_state: PathBuf,
    source: PathBuf,
    context: String,
    fingerprint: Fingerprint,
    parents: Vec<Parent>,
    expected: Option<String>,
    journal: Option<crate::history::JournalRef>,
}

impl Backup {
    pub fn reference(&self) -> Reference {
        Reference::new(self.kind, &self.source, &self.fingerprint)
    }
    pub fn journal(&self) -> Option<&crate::history::JournalRef> {
        self.journal.as_ref()
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn source(&self) -> &Path {
        &self.source
    }
    pub fn context(&self) -> &str {
        &self.context
    }
    pub fn modified_unix_seconds(&self) -> i64 {
        self.fingerprint.modified.0
    }
}

impl Catalog {
    fn note(&mut self, source: PathBuf, kind: Kind, context: String, expected: Option<String>) {
        let result = (|| {
            let parent = observation::checked_parent(&source)?;
            if parent.missing {
                return Ok(None);
            }
            let Some(fp) = private_source(&parent, &source)? else {
                return Ok(None);
            };
            Ok::<_, Error>(Some(Backup {
                kind,
                host_state: self.host_state.clone(),
                source,
                context,
                fingerprint: fp,
                parents: parent.parents,
                expected,
                journal: None,
            }))
        })();
        match result {
            Ok(Some(row)) => self.rows.push(row),
            Err(_) => self.skipped += 1,
            Ok(None) => {}
        }
    }
}

fn private_source(parent: &ParentHandle, path: &Path) -> Result<Option<Fingerprint>> {
    let stat = match fs::statat(&parent.directory, &parent.name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Ok(None),
        Err(error) => return Err(io_error("inspect saved copy", path, error)),
    };
    let fp = Fingerprint::from_stat(&stat);
    let folder = &parent
        .parents
        .last()
        .ok_or_else(|| invalid("Saved copy folder is missing."))?
        .fingerprint;
    let uid = rustix::process::geteuid().as_raw();
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || fp.uid != uid
        || fp.links != 1
        || folder.uid != uid
        || folder.mode & 0o077 != 0
        || fp.size < 0
        || fp.size as u64 > LIMIT
    {
        return Err(invalid(
            "The saved copy is not a private, owned regular file.",
        ));
    }
    #[cfg(target_os = "macos")]
    observation::acl::require_private_stage(
        &parent.directory,
        path.parent().expect("backup folder"),
    )?;
    Ok(Some(fp))
}

fn private_names(path: &Path, capacity: &mut Capacity) -> Result<Vec<std::ffi::OsString>> {
    if PrivateDir::open(path, false)?.is_none() {
        return Ok(Vec::new());
    }
    limited_names(path, capacity)
}

fn folders(catalog: &mut Catalog, root: &Path, mut add: impl FnMut(&mut Catalog, PathBuf)) {
    match private_names(root, &mut catalog.capacity) {
        Ok(names) => {
            for name in names {
                if name.to_str().is_some_and(journal::valid_id) {
                    add(catalog, root.join(name));
                }
            }
        }
        Err(_) => catalog.skipped += 1,
    }
}

fn template_origin(slot: &Path) -> Option<PathBuf> {
    let dir = PrivateDir::open(slot, false).ok()??;
    let bytes = journal::read_bytes(&dir, "origin.json").ok()?;
    let path: PathBuf = serde_json::from_slice(&bytes).ok()?;
    valid_template_origin(&path).then_some(path)
}

fn valid_template_origin(path: &Path) -> bool {
    path.starts_with("templates")
        && path.components().count() > 1
        && path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

fn secret_slot_id(name: &std::ffi::OsStr) -> Option<&str> {
    let (id, tx) = name.to_str()?.rsplit_once('-')?;
    (journal::valid_id(tx) && crate::manifest::valid_secret_id(id)).then_some(id)
}

pub fn catalog(host: &HostContext) -> Result<Catalog> {
    let mut catalog = Catalog {
        rows: Vec::new(),
        skipped: 0,
        capacity: Capacity::Normal,
        host_state: host.state_dir.clone(),
    };
    let local = LocalConfig::load(host)?;
    for (id, repo) in &local.repositories {
        let root = repository_state_path(host, id)?;
        folders(
            &mut catalog,
            &root.join("manifest-edits"),
            |catalog, slot| {
                catalog.note(
                    slot.join("before.toml"),
                    Kind::Manifest,
                    repo.root.join("dort.toml").display().to_string(),
                    None,
                );
            },
        );
        folders(
            &mut catalog,
            &root.join("template-edits"),
            |catalog, slot| {
                let context = template_origin(&slot).map_or_else(
                    || format!("Templates in {}", repo.root.display()),
                    |path| repo.root.join(path).display().to_string(),
                );
                for name in ["previous-entry", "removed", "reviewed-before"] {
                    let count = catalog.rows.len();
                    catalog.note(slot.join(name), Kind::Template, context.clone(), None);
                    if catalog.rows.len() != count {
                        break;
                    }
                }
            },
        );
        match crate::generated::retained_copies(host, id, &repo.root, |path| {
            limited_names(path, &mut catalog.capacity)
        }) {
            Ok((copies, skipped)) => {
                catalog.skipped += skipped;
                for (source, target) in copies {
                    catalog.note(source, Kind::Generated, target.display().to_string(), None);
                }
            }
            Err(_) => catalog.skipped += 1,
        }
    }
    folders(
        &mut catalog,
        &host.state_dir.join("manifest-repairs"),
        |catalog, slot| {
            catalog.note(
                slot.join("before.toml"),
                Kind::Manifest,
                "Manifest repaired in Checks".into(),
                None,
            );
        },
    );
    let secrets = host.state_dir.join("secret-backups");
    match private_names(&secrets, &mut catalog.capacity) {
        Ok(names) => {
            for name in names {
                let found = if let Some(id) = secret_slot_id(&name) {
                    Some((id, secrets.join(&name).join(retention::CIPHERTEXT)))
                } else {
                    name.to_str()
                        .and_then(|n| n.strip_suffix(".age"))
                        .and_then(|n| secret_slot_id(n.as_ref()))
                        .map(|id| (id, secrets.join(&name)))
                };
                if let Some((id, source)) = found {
                    catalog.note(source, Kind::EncryptedSecret, format!("Secret {id}"), None);
                }
            }
        }
        Err(_) => catalog.skipped += 1,
    }
    match journal::diagnose_with_names(host, |path| limited_names(path, &mut catalog.capacity)) {
        Ok(rows) => {
            for row in rows {
                if row.problem.is_some() || journal_copies(&mut catalog, host, &row).is_err() {
                    catalog.skipped += 1;
                }
            }
        }
        Err(_) => catalog.skipped += 1,
    }
    catalog.rows.sort_by(|a, b| {
        b.fingerprint
            .modified
            .cmp(&a.fingerprint.modified)
            .then_with(|| a.source.cmp(&b.source))
    });
    Ok(catalog)
}

fn journal_copies(
    catalog: &mut Catalog,
    host: &HostContext,
    row: &journal::Diagnosis,
) -> Result<()> {
    let (id, tx) = (row.repository_id.as_str(), row.transaction_id.as_str());
    let before = catalog.rows.len();
    let mut add = |dir: &PrivateDir, name: &str, path: &Path, kind, hash| {
        catalog.note(
            dir.path.join(name),
            kind,
            path.display().to_string(),
            Some(hash),
        );
    };
    match row.journal_schema {
        Some(1) => {
            let j = journal::Journal::open(host, id, tx)?;
            let h = j.record.header;
            add(
                &j.directory,
                "manifest.backup",
                &h.manifest.path,
                Kind::Manifest,
                h.manifest_backup_sha256,
            );
            add(
                &j.directory,
                "destination.backup",
                &h.destination.path,
                Kind::OriginalFile,
                h.destination_backup_sha256,
            );
        }
        Some(2) => {
            let j = lifecycle_journal::Journal::open(host, id, tx)?;
            for b in j.record.header.backups {
                let kind = if b.path == j.record.header.manifest.path {
                    Kind::Manifest
                } else {
                    if !j.record.header.watches.iter().any(|w| {
                        w.destination.path == b.path
                            && w.destination.kind == observation::Kind::Regular
                    }) {
                        continue;
                    }
                    Kind::OriginalFile
                };
                add(&j.directory, &b.name, &b.path, kind, b.sha256);
            }
        }
        Some(4) => {
            let j = batch_journal::Journal::open(host, id, tx)?;
            for b in j.record.header.backups {
                let kind = if b.path == j.record.header.manifest.path {
                    Kind::Manifest
                } else {
                    if !j.record.header.removed_sources.contains(&b.path)
                        && !j.record.header.watches.iter().any(|w| {
                            w.destination.path == b.path
                                && w.destination.kind == observation::Kind::Regular
                        })
                    {
                        continue;
                    }
                    Kind::OriginalFile
                };
                add(&j.directory, &b.name, &b.path, kind, b.sha256);
            }
        }
        Some(5 | 6) => {
            let j = tool_journal::Journal::open(host, id, tx)?;
            let header = j.record.header;
            if let Some(hash) = header.manifest.sha256 {
                let change = match header.change {
                    None => "adding",
                    Some(crate::tools::declaration::Change::Edit) => "editing",
                    Some(crate::tools::declaration::Change::Remove) => "removing",
                };
                catalog.note(
                    j.directory.path.join("manifest.backup"),
                    Kind::Manifest,
                    format!(
                        "Before {change} {} in {}",
                        header.tool.id,
                        header.manifest.path.display()
                    ),
                    Some(hash),
                );
            }
        }
        _ => {}
    }
    for copy in &mut catalog.rows[before..] {
        copy.journal = Some(crate::history::JournalRef {
            repository_id: id.into(),
            transaction_id: tx.into(),
        });
    }
    Ok(())
}

pub(crate) fn transaction_copies(
    host: &HostContext,
    key: &crate::history::JournalRef,
) -> Vec<Reference> {
    let mut catalog = Catalog {
        rows: Vec::new(),
        skipped: 0,
        capacity: Capacity::Normal,
        host_state: host.state_dir.clone(),
    };
    if let Ok(row) = journal::diagnose_transaction(host, &key.repository_id, &key.transaction_id)
        && row.problem.is_none()
    {
        let _ = journal_copies(&mut catalog, host, &row);
    }
    catalog.rows.iter().map(Backup::reference).collect()
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
fn stale() -> Error {
    invalid("The saved copy or destination folder changed. Refresh Backups and review again.")
}

fn source_parent(backup: &Backup) -> Result<ParentHandle> {
    let parent = observation::checked_parent(&backup.source)?;
    if parent.missing
        || !observation::same_parent_identity_and_access(&parent.parents, &backup.parents)
        || private_source(&parent, &backup.source)?.as_ref() != Some(&backup.fingerprint)
    {
        return Err(stale());
    }
    Ok(parent)
}

fn contents(backup: &Backup) -> Result<Zeroizing<Vec<u8>>> {
    let parent = source_parent(backup)?;
    let bytes = Zeroizing::new(observation::read_at_checked(
        &parent.directory,
        &parent.name,
        &backup.source,
        &backup.fingerprint,
        LIMIT,
    )?);
    if backup
        .expected
        .as_ref()
        .is_some_and(|hash| *hash != journal::digest(&bytes))
    {
        return Err(invalid(
            "The saved copy no longer matches its record. Choose a different backup.",
        ));
    }
    if backup.kind == Kind::EncryptedSecret
        && age::Decryptor::new_buffered(bytes.as_slice()).is_err()
    {
        return Err(invalid("This backup is not an encrypted age file."));
    }
    Ok(bytes)
}

pub struct Preview {
    backup: Backup,
    target: PathBuf,
    parents: Vec<Parent>,
    hash: String,
}

impl Preview {
    pub fn backup(&self) -> &Backup {
        &self.backup
    }
    pub fn target(&self) -> &Path {
        &self.target
    }
    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

pub struct Approval(Preview);

fn target_parent(host: &HostContext, path: &Path) -> Result<ParentHandle> {
    observation::validate_output_path(path)?;
    let local = LocalConfig::load(host)?;
    let protected = [&host.state_dir, &host.config_dir]
        .into_iter()
        .chain(local.repositories.values().map(|r| &r.root));
    let handle = observation::checked_parent(path)?;
    if handle.missing {
        return Err(invalid("Choose a new file in an existing folder."));
    }
    for root in protected {
        let existing = observation::inspect(root, false)?;
        if crate::pins::overlap(path, root)
            || existing.fingerprint.is_some_and(|fp| {
                handle
                    .parents
                    .iter()
                    .any(|p| p.fingerprint.device == fp.device && p.fingerprint.inode == fp.inode)
            })
        {
            return Err(invalid(
                "Choose a path outside Dort state, configuration and registered repositories.",
            ));
        }
    }
    if path.components().any(|part| {
        let name = part.as_os_str().to_string_lossy();
        name.eq_ignore_ascii_case(".git") || name.to_ascii_lowercase().starts_with(".dort-")
    }) {
        return Err(invalid(
            "Choose a path outside Git and Dort's private folders.",
        ));
    }
    match fs::statat(&handle.directory, &handle.name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => return Err(invalid("That path already exists. Choose a new file name.")),
        Err(Errno::NOENT) => {}
        Err(error) => return Err(io_error("check copy destination", path, error)),
    }
    for repo in local.repositories.values() {
        let manifest_path = repo.root.join("dort.toml");
        if observation::inspect(&manifest_path, false)?.kind == observation::Kind::Missing {
            continue;
        }
        let (manifest, _) = observation::read_manifest(&manifest_path)?;
        let targets = manifest
            .files
            .iter()
            .map(|f| &f.target)
            .chain(manifest.secrets.iter().map(|s| &s.target));
        for target in targets {
            if crate::pins::overlap(path, &host.target_path(target, Some(&repo.root))?) {
                return Err(invalid(
                    "Dort manages this path. Choose a separate file for the copy.",
                ));
            }
        }
    }
    Ok(handle)
}

pub fn preview(host: &HostContext, backup: Backup, target: &Path) -> Result<Preview> {
    if backup.host_state != host.state_dir {
        return Err(stale());
    }
    let target = target
        .strip_prefix("~")
        .map_or_else(|_| target.to_owned(), |suffix| host.home.join(suffix));
    let handle = target_parent(host, &target)?;
    let hash = journal::digest(&contents(&backup)?);
    Ok(Preview {
        backup,
        target,
        parents: handle.parents,
        hash,
    })
}

pub fn copy(host: &HostContext, approval: Approval) -> Result<PathBuf> {
    let Preview {
        backup,
        target,
        parents,
        hash,
    } = approval.0;
    crate::history::affected(crate::history::Item::Path(target.clone()));
    crate::history::affected(crate::history::Item::Id(backup.reference().id));
    if backup.host_state != host.state_dir {
        return Err(stale());
    }
    let _lock = crate::state::WriterLock::acquire(host)?;
    let bytes = contents(&backup)?;
    if journal::digest(&bytes) != hash {
        return Err(stale());
    }
    let handle = target_parent(host, &target)?;
    if !observation::same_parent_identity_and_access(&handle.parents, &parents) {
        return Err(stale());
    }
    let temporary = format!(".dort-backup-copy-{}", adoption::transaction_id());
    let mut file = File::from(
        fs::openat(
            &handle.directory,
            temporary.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|e| io_error("stage private copy", &target, e))?,
    );
    let result = (|| {
        #[cfg(target_os = "macos")]
        observation::acl::require_private_stage(&file, &target)?;
        fs::fchmod(&file, Mode::RUSR | Mode::WUSR)
            .map_err(|e| io_error("set private copy permissions", &target, e))?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| io_error("write private copy", &target, e))?;
        source_parent(&backup)?;
        let fresh = target_parent(host, &target)?;
        if !observation::same_parent_identity_and_access(&fresh.parents, &parents) {
            return Err(stale());
        }
        fs::linkat(
            &handle.directory,
            temporary.as_str(),
            &fresh.directory,
            &fresh.name,
            AtFlags::empty(),
        )
        .map_err(|e| {
            if e == Errno::EXIST {
                invalid("That path already exists. Choose a new file name.")
            } else {
                io_error("publish private copy", &target, e)
            }
        })?;
        Ok(())
    })();
    let removed = fs::unlinkat(&handle.directory, temporary.as_str(), AtFlags::empty());
    result?;
    removed.map_err(|e| io_error("remove private copy staging file", &target, e))?;
    handle
        .directory
        .sync_all()
        .map_err(|e| io_error("sync copy folder", &target, e))?;
    Ok(target)
}
