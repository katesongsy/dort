use crate::{
    Error, Result, adoption,
    context::HostContext,
    error::io_error,
    journal,
    local::{LocalConfig, repository_state_path},
    observation::{self, Fingerprint},
    state::{PrivateDir, WriterLock},
};
use rustix::fs::{self, AtFlags, FileType};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const DAY: i64 = 24 * 60 * 60;
const KEEP_DAYS: i64 = 90;
const KEEP_VERSIONS: usize = 5;
const RECORD: &str = "complete.json";
const ORIGIN: &str = "origin.json";
pub(crate) const CIPHERTEXT: &str = "ciphertext.age";
const METADATA_LIMIT: u64 = 16 * 1024;
const READ_BUDGET: u64 = 128 * 1024 * 1024;

pub(super) type Timestamp = (i64, i64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SlotKind {
    Manifest = 0,
    Template = 1,
    Secret = 2,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SlotRecord {
    pub(super) key: VersionKey,
    pub(super) saved: Timestamp,
    pub(super) slot: PathBuf,
}

fn now() -> Timestamp {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| Some((d.as_secs().try_into().ok()?, i64::from(d.subsec_nanos()))))
        .unwrap_or_default()
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SecretVariant {
    Repository,
    Home,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SecretOrigin {
    pub repository: String,
    pub id: String,
    pub target: PathBuf,
    pub variant: SecretVariant,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum VersionKey {
    Manifest(String),
    Template { repository: String, path: PathBuf },
    Secret(SecretOrigin),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    schema: u32,
    saved: Timestamp,
    content: Content,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Content {
    TemplateEdit(PathBuf),
    TemplateDelete(PathBuf),
    Secret(SecretOrigin),
}

fn complete(slot: &PrivateDir, content: Content, sha256: String) -> bool {
    let record = Completion {
        schema: 1,
        saved: now(),
        content,
        sha256,
    };
    serde_json::to_vec(&record).is_ok_and(|bytes| slot.create(RECORD, &bytes).is_ok())
}

pub(crate) fn complete_template(
    slot: &PrivateDir,
    origin: &Path,
    deleted: bool,
    before: &[u8],
) -> bool {
    let content = if deleted {
        Content::TemplateDelete(origin.into())
    } else {
        Content::TemplateEdit(origin.into())
    };
    complete(slot, content, journal::digest(before))
}

pub(crate) fn complete_secret(slot: &PrivateDir, origin: SecretOrigin, sha256: String) -> bool {
    complete(slot, Content::Secret(origin), sha256)
}

fn read_completion(slot: &PrivateDir) -> Option<Completion> {
    let stamp = file_stamp(slot, RECORD, METADATA_LIMIT).ok()?;
    let record: Completion =
        serde_json::from_slice(&read(slot, RECORD, &stamp, METADATA_LIMIT).ok()?).ok()?;
    (record.schema == 1 && valid_timestamp(record.saved) && journal::valid_id(&record.sha256))
        .then_some(record)
}

fn completion_saved(slot: &PrivateDir) -> Option<Timestamp> {
    read_completion(slot).map(|record| record.saved)
}

fn publish_slot(host: &HostContext, record: SlotRecord) {
    let result = super::Store::write(host).and_then(|mut store| store.publish_slot(&record));
    if result.is_err() {
        crate::state::flag_backup_index(host);
    }
}

pub(crate) fn record_template_slot(
    host: &HostContext,
    slot: &PrivateDir,
    repository: &str,
    path: &Path,
) {
    let Some(saved) = completion_saved(slot) else {
        crate::state::flag_backup_index(host);
        return;
    };
    publish_slot(
        host,
        SlotRecord {
            key: VersionKey::Template {
                repository: repository.to_owned(),
                path: path.to_owned(),
            },
            saved,
            slot: slot.path.clone(),
        },
    );
}

pub(crate) fn record_secret_slot(host: &HostContext, slot: &PrivateDir, origin: &SecretOrigin) {
    let Some(saved) = completion_saved(slot) else {
        crate::state::flag_backup_index(host);
        return;
    };
    publish_slot(
        host,
        SlotRecord {
            key: VersionKey::Secret(origin.clone()),
            saved,
            slot: slot.path.clone(),
        },
    );
}

pub(crate) fn record_manifest_slot(host: &HostContext, slot: &PrivateDir, repository: &str) {
    let mut saved: Option<Timestamp> = None;
    for name in ["before.toml", "previous-entry.toml"] {
        let Ok(stamp) = file_stamp(slot, name, super::LIMIT) else {
            crate::state::flag_backup_index(host);
            return;
        };
        saved = saved.max(Some(stamp.modified));
    }
    let Some(saved) = saved.filter(|saved| valid_timestamp(*saved)) else {
        crate::state::flag_backup_index(host);
        return;
    };
    publish_slot(
        host,
        SlotRecord {
            key: VersionKey::Manifest(repository.to_owned()),
            saved,
            slot: slot.path.clone(),
        },
    );
}

#[derive(Clone, Copy)]
enum Store<'a> {
    Manifests(&'a str),
    Templates(&'a str),
    Secrets(&'a LocalConfig),
}

impl<'a> Store<'a> {
    fn slot_kind(self) -> SlotKind {
        match self {
            Self::Manifests(_) => SlotKind::Manifest,
            Self::Templates(_) => SlotKind::Template,
            Self::Secrets(_) => SlotKind::Secret,
        }
    }

    fn slot_repository(self) -> Option<&'a str> {
        match self {
            Self::Manifests(repository) | Self::Templates(repository) => Some(repository),
            Self::Secrets(_) => None,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Version {
    key: VersionKey,
    saved: Timestamp,
    unit: DeletionUnit,
}

#[derive(Debug, Eq, PartialEq)]
struct DeletionUnit {
    slot: PathBuf,
    directory: Fingerprint,
    files: BTreeMap<&'static str, Fingerprint>,
}

fn unsafe_slot() -> Error {
    Error::Invalid("unverified backup slot".into())
}

fn file_stamp(dir: &PrivateDir, name: &str, limit: u64) -> Result<Fingerprint> {
    let stat = fs::statat(&dir.file, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| io_error("inspect backup artifact", dir.path.join(name), e))?;
    let f = Fingerprint::from_stat(&stat);
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || f.uid != rustix::process::geteuid().as_raw()
        || f.links != 1
        || f.mode & 0o7022 != 0
        || f.size < 0
        || f.size as u64 > limit
    {
        return Err(unsafe_slot());
    }
    Ok(f)
}

fn directory_stamp(dir: &PrivateDir) -> Result<Fingerprint> {
    fs::fstat(&dir.file)
        .map(|s| Fingerprint::from_stat(&s))
        .map_err(|e| io_error("inspect backup folder", &dir.path, e))
}

fn read(
    dir: &PrivateDir,
    name: &str,
    stamp: &Fingerprint,
    limit: u64,
) -> Result<Zeroizing<Vec<u8>>> {
    observation::read_at_checked(
        &dir.file,
        OsStr::new(name),
        &dir.path.join(name),
        stamp,
        limit,
    )
    .map(Zeroizing::new)
}

pub(super) fn completed_template_edit(slot: &Path, origin: &Path) -> Option<String> {
    let slot = PrivateDir::open(slot, false).ok()??;
    let record = read_completion(&slot)?;
    matches!(record.content, Content::TemplateEdit(path) if path == origin).then_some(record.sha256)
}

pub(super) fn valid_timestamp((seconds, nanos): Timestamp) -> bool {
    seconds > 0 && (0..1_000_000_000).contains(&nanos)
}

fn verified_version(slot: &PrivateDir, store: Store<'_>, budget: &mut u64) -> Result<Version> {
    let directory = directory_stamp(slot)?;
    let names = observation::directory_names(&slot.file, &slot.path, 4)?;
    let listed = |expected: &[&str]| {
        names.len() == expected.len() && expected.iter().all(|n| names.contains(&(*n).into()))
    };
    let mut files = BTreeMap::new();
    let mut observe = |name, limit| {
        let stamp = file_stamp(slot, name, limit)?;
        files.insert(name, stamp.clone());
        Ok::<_, Error>(stamp)
    };
    let (key, saved, data_files, expected) = match store {
        Store::Manifests(repository) if listed(&["before.toml", "previous-entry.toml"]) => (
            VersionKey::Manifest(repository.to_owned()),
            None,
            &["before.toml", "previous-entry.toml"][..],
            None,
        ),
        Store::Manifests(_) => return Err(unsafe_slot()),
        Store::Templates(_) | Store::Secrets(_) => {
            let stamp = observe(RECORD, METADATA_LIMIT)?;
            let record: Completion =
                serde_json::from_slice(&read(slot, RECORD, &stamp, METADATA_LIMIT)?)
                    .map_err(|_| unsafe_slot())?;
            if record.schema != 1
                || !valid_timestamp(record.saved)
                || !journal::valid_id(&record.sha256)
            {
                return Err(unsafe_slot());
            }
            let (key, data_files) = match (store, record.content) {
                (Store::Templates(repository), Content::TemplateEdit(path))
                    if listed(&[RECORD, ORIGIN, "reviewed-before", "previous-entry"]) =>
                {
                    (
                        VersionKey::Template {
                            repository: repository.into(),
                            path,
                        },
                        &["reviewed-before", "previous-entry"][..],
                    )
                }
                (Store::Templates(repository), Content::TemplateDelete(path))
                    if listed(&[RECORD, ORIGIN, "removed"]) =>
                {
                    (
                        VersionKey::Template {
                            repository: repository.into(),
                            path,
                        },
                        &["removed"][..],
                    )
                }
                (Store::Secrets(local), Content::Secret(origin))
                    if listed(&[RECORD, CIPHERTEXT])
                        && super::secret_slot_id(slot.path.file_name().unwrap())
                            == Some(origin.id.as_str())
                        && local.repositories.contains_key(&origin.repository)
                        && observation::validate_output_path(&origin.target).is_ok() =>
                {
                    (VersionKey::Secret(origin), &[CIPHERTEXT][..])
                }
                _ => return Err(unsafe_slot()),
            };
            if let VersionKey::Template { path, .. } = &key {
                let stamp = observe(ORIGIN, METADATA_LIMIT)?;
                let origin: PathBuf =
                    serde_json::from_slice(&read(slot, ORIGIN, &stamp, METADATA_LIMIT)?)
                        .map_err(|_| unsafe_slot())?;
                if &origin != path || !super::valid_template_origin(path) {
                    return Err(unsafe_slot());
                }
            }
            (key, Some(record.saved), data_files, Some(record.sha256))
        }
    };
    let mut expected = expected;
    let mut saved = saved;
    for &name in data_files {
        let stamp = observe(name, super::LIMIT)?;
        *budget = budget
            .checked_sub(stamp.size as u64)
            .ok_or_else(unsafe_slot)?;
        let bytes = read(slot, name, &stamp, super::LIMIT)?;
        if matches!(key, VersionKey::Manifest(_))
            && name == "before.toml"
            && std::str::from_utf8(&bytes)
                .ok()
                .and_then(|s| crate::Manifest::parse(s).ok())
                .is_none()
        {
            return Err(unsafe_slot());
        }
        if name == CIPHERTEXT && age::Decryptor::new_buffered(bytes.as_slice()).is_err() {
            return Err(unsafe_slot());
        }
        saved = saved.max(Some(stamp.modified));
        let hash = journal::digest(&bytes);
        match &expected {
            Some(expected) if *expected != hash => return Err(unsafe_slot()),
            None => expected = Some(hash),
            _ => (),
        }
    }
    let saved = saved
        .filter(|t| valid_timestamp(*t))
        .ok_or_else(unsafe_slot)?;
    if directory_stamp(slot)? != directory || !same_files(slot, &files) {
        return Err(unsafe_slot());
    }
    Ok(Version {
        key,
        saved,
        unit: DeletionUnit {
            slot: slot.path.clone(),
            directory,
            files,
        },
    })
}

fn same_files(slot: &PrivateDir, files: &BTreeMap<&str, Fingerprint>) -> bool {
    observation::directory_names(&slot.file, &slot.path, files.len())
        .is_ok_and(|names| names.len() == files.len())
        && files.iter().all(|(name, fp)| {
            file_stamp(slot, name, super::LIMIT)
                .as_ref()
                .is_ok_and(|actual| actual == fp)
        })
}

trait SelectionEntry {
    fn key(&self) -> &VersionKey;
    fn saved(&self) -> Timestamp;
    fn slot(&self) -> &Path;
}

impl SelectionEntry for Version {
    fn key(&self) -> &VersionKey {
        &self.key
    }

    fn saved(&self) -> Timestamp {
        self.saved
    }

    fn slot(&self) -> &Path {
        &self.unit.slot
    }
}

impl SelectionEntry for SlotRecord {
    fn key(&self) -> &VersionKey {
        &self.key
    }

    fn saved(&self) -> Timestamp {
        self.saved
    }

    fn slot(&self) -> &Path {
        &self.slot
    }
}

fn select<T: SelectionEntry>(
    items: &mut Vec<T>,
    now: Timestamp,
) -> impl Iterator<Item = (&[T], &[T])> {
    items.retain(|v| v.saved() <= now);
    items.sort_unstable_by(|a, b| {
        a.key()
            .cmp(b.key())
            .then_with(|| b.saved().cmp(&a.saved()))
            .then_with(|| a.slot().cmp(b.slot()))
    });
    let cutoff = (now.0.saturating_sub(KEEP_DAYS * DAY), now.1);
    items
        .chunk_by(|a, b| a.key() == b.key())
        .filter_map(move |group| {
            let first_expired = group
                .partition_point(|v| v.saved() >= cutoff)
                .max(KEEP_VERSIONS);
            (first_expired < group.len())
                .then(|| (&group[..KEEP_VERSIONS], &group[first_expired..]))
        })
}

fn scan(root: &PrivateDir, store: Store<'_>, budget: &mut u64) -> Result<Vec<Version>> {
    let names = observation::directory_names(&root.file, &root.path, super::LIST_LIMIT)?;
    Ok(names
        .into_iter()
        .filter_map(|name| {
            let known = match store {
                Store::Secrets(_) => super::secret_slot_id(&name).is_some(),
                _ => name.to_str().is_some_and(journal::valid_id),
            };
            if !known || *budget == 0 {
                return None;
            }
            let dir = root.child(&name).ok()?;
            verified_version(&dir, store, budget).ok()
        })
        .collect())
}

fn slot_metadata(slot: &PrivateDir, store: Store<'_>) -> Option<(VersionKey, Timestamp)> {
    let names = observation::directory_names(&slot.file, &slot.path, 4).ok()?;
    let listed = |expected: &[&str]| {
        names.len() == expected.len()
            && expected
                .iter()
                .all(|name| names.iter().any(|actual| actual == name))
    };
    match store {
        Store::Manifests(repository) if listed(&["before.toml", "previous-entry.toml"]) => {
            let mut saved: Option<Timestamp> = None;
            for name in ["before.toml", "previous-entry.toml"] {
                let stamp = file_stamp(slot, name, super::LIMIT).ok()?;
                saved = saved.max(Some(stamp.modified));
            }
            let saved = saved.filter(|saved| valid_timestamp(*saved))?;
            Some((VersionKey::Manifest(repository.to_owned()), saved))
        }
        Store::Manifests(_) => None,
        Store::Templates(repository) => {
            let edit = listed(&[RECORD, ORIGIN, "reviewed-before", "previous-entry"]);
            let remove = listed(&[RECORD, ORIGIN, "removed"]);
            if !edit && !remove {
                return None;
            }
            let record = read_completion(slot)?;
            let path = match &record.content {
                Content::TemplateEdit(path) if edit => path,
                Content::TemplateDelete(path) if remove => path,
                _ => return None,
            };
            let stamp = file_stamp(slot, ORIGIN, METADATA_LIMIT).ok()?;
            let origin: PathBuf =
                serde_json::from_slice(&read(slot, ORIGIN, &stamp, METADATA_LIMIT).ok()?).ok()?;
            if &origin != path || !super::valid_template_origin(path) {
                return None;
            }
            let data_files = if edit {
                &["reviewed-before", "previous-entry"][..]
            } else {
                &["removed"][..]
            };
            for name in data_files {
                file_stamp(slot, name, super::LIMIT).ok()?;
            }
            Some((
                VersionKey::Template {
                    repository: repository.to_owned(),
                    path: path.clone(),
                },
                record.saved,
            ))
        }
        Store::Secrets(local) => {
            if !listed(&[RECORD, CIPHERTEXT]) {
                return None;
            }
            let record = read_completion(slot)?;
            let Content::Secret(origin) = record.content else {
                return None;
            };
            let name = slot.path.file_name()?;
            if super::secret_slot_id(name) != Some(origin.id.as_str())
                || !local.repositories.contains_key(&origin.repository)
                || observation::validate_output_path(&origin.target).is_err()
            {
                return None;
            }
            file_stamp(slot, CIPHERTEXT, super::LIMIT).ok()?;
            Some((VersionKey::Secret(origin), record.saved))
        }
    }
}

pub(super) fn scan_slots(host: &HostContext) -> Result<Vec<SlotRecord>> {
    let local = LocalConfig::load(host)?;
    let mut records = vec![];
    for id in local.repositories.keys() {
        let root = repository_state_path(host, id)?;
        collect_slots(
            &root.join("manifest-edits"),
            Store::Manifests(id),
            &mut records,
        );
        collect_slots(
            &root.join("template-edits"),
            Store::Templates(id),
            &mut records,
        );
    }
    collect_slots(
        &host.state_dir.join("secret-backups"),
        Store::Secrets(&local),
        &mut records,
    );
    Ok(records)
}

fn collect_slots(root_path: &Path, store: Store<'_>, records: &mut Vec<SlotRecord>) {
    let Ok(Some(root)) = PrivateDir::open(root_path, false) else {
        return;
    };
    let Ok(names) = observation::directory_names(&root.file, &root.path, super::LIST_LIMIT) else {
        return;
    };
    for name in names {
        let known = match store {
            Store::Secrets(_) => super::secret_slot_id(&name).is_some(),
            _ => name.to_str().is_some_and(journal::valid_id),
        };
        if !known {
            continue;
        }
        let Ok(slot) = root.child(&name) else {
            continue;
        };
        if let Some((key, saved)) = slot_metadata(&slot, store) {
            records.push(SlotRecord {
                key,
                saved,
                slot: slot.path.clone(),
            });
        }
    }
}

fn still_named(dir: &PrivateDir) -> Result<()> {
    let current = PrivateDir::open(&dir.path, false)?.ok_or_else(unsafe_slot)?;
    if !adoption::parent_identity(&directory_stamp(dir)?, &directory_stamp(&current)?) {
        return Err(unsafe_slot());
    }
    #[cfg(target_os = "macos")]
    observation::acl::require_private_stage(&current.file, &current.path)?;
    Ok(())
}

fn checked_slot(root: &PrivateDir, unit: &DeletionUnit) -> Result<PrivateDir> {
    let name = unit.slot.file_name().ok_or_else(unsafe_slot)?;
    let slot = root.child(name)?;
    if directory_stamp(&slot)? != unit.directory || !same_files(&slot, &unit.files) {
        return Err(unsafe_slot());
    }
    Ok(slot)
}

fn retire(
    root: &PrivateDir,
    quarantine: &PrivateDir,
    unit: &DeletionUnit,
    at_detach: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let slot = checked_slot(root, unit)?;
    still_named(root)?;
    still_named(quarantine)?;
    let retired = adoption::transaction_id();
    fs::renameat_with(
        &root.file,
        slot.path.file_name().expect("checked backup slot name"),
        &quarantine.file,
        retired.as_str(),
        fs::RenameFlags::NOREPLACE,
    )
    .map_err(|e| io_error("retire backup folder", &slot.path, e))?;
    // Persist the detach before unlinking anything. Interrupted cleanup can
    // leave a quarantined slot, never a partly removed active backup.
    quarantine.sync()?;
    root.sync()?;
    at_detach()?;
    still_named(quarantine)?;
    let detached = quarantine.child(OsStr::new(&retired))?;
    if !adoption::parent_identity(&unit.directory, &directory_stamp(&detached)?)
        || !same_files(&detached, &unit.files)
    {
        return Err(unsafe_slot());
    }
    for (&file, fp) in &unit.files {
        if &file_stamp(&detached, file, super::LIMIT)? != fp {
            return Err(unsafe_slot());
        }
        fs::unlinkat(&detached.file, file, AtFlags::empty()).map_err(|e| {
            io_error(
                "remove retired backup artifact",
                detached.path.join(file),
                e,
            )
        })?;
    }
    fs::unlinkat(&quarantine.file, retired.as_str(), AtFlags::REMOVEDIR)
        .map_err(|e| io_error("remove retired backup folder", &detached.path, e))?;
    quarantine.sync()
}

fn index_store(host: &HostContext, lock: &WriterLock) -> Option<super::Store> {
    if lock.backup_index_stale(host).unwrap_or(true) {
        return None;
    }
    let store = super::Store::open(host, false).ok().flatten()?;
    (!store.retention_empty().unwrap_or(true)).then_some(store)
}

fn slot_present(path: &Path) -> bool {
    matches!(PrivateDir::open(path, false), Ok(Some(_)))
}

fn retire_version(host: &HostContext, state: &PrivateDir, root: &PrivateDir, version: &Version) {
    let _ = retire(root, state, &version.unit, || {
        let updated = super::Store::open(host, true).and_then(|store| {
            store.map_or(Ok(()), |mut store| {
                store.retire(&version.unit.slot, version.unit.files.keys().copied())
            })
        });
        if updated.is_err() {
            crate::state::flag_backup_index(host);
        }
        Ok(())
    });
}

fn sweep_index(
    host: &HostContext,
    state: &PrivateDir,
    root: &PrivateDir,
    store: Store<'_>,
    rows: &mut Vec<SlotRecord>,
    now: Timestamp,
    budget: &mut u64,
) -> Result<()> {
    for (keep, expired) in select(rows, now) {
        for candidate in expired {
            if keep.iter().any(|record| !slot_present(&record.slot)) {
                break;
            }
            if *budget == 0 {
                break;
            }
            let Ok(Some(slot)) = PrivateDir::open(&candidate.slot, false) else {
                continue;
            };
            let Ok(version) = verified_version(&slot, store, budget) else {
                continue;
            };
            if version.key != candidate.key || version.saved != candidate.saved {
                continue;
            }
            retire_version(host, state, root, &version);
        }
    }
    Ok(())
}

fn sweep_scan(
    host: &HostContext,
    state: &PrivateDir,
    root: &PrivateDir,
    store: Store<'_>,
    now: Timestamp,
    budget: &mut u64,
) -> Result<()> {
    let mut versions = scan(root, store, budget)?;
    for (keep, expired) in select(&mut versions, now) {
        for version in expired {
            if keep.iter().any(|v| checked_slot(root, &v.unit).is_err()) {
                break;
            }
            retire_version(host, state, root, version);
        }
    }
    Ok(())
}

fn sweep(host: &HostContext, lock: &WriterLock, state: &PrivateDir, now: Timestamp) -> Result<()> {
    let local = LocalConfig::load(host)?;
    let mut budget = READ_BUDGET;
    let index = index_store(host, lock);
    let mut visit = |path: &Path, store: Store<'_>| -> Result<()> {
        let Some(root) = PrivateDir::open(path, false)? else {
            return Ok(());
        };
        if let Some(index) = &index {
            match index.slots(store.slot_kind(), store.slot_repository()) {
                Ok(mut rows) => {
                    rows.retain(|record| record.slot.parent() == Some(root.path.as_path()));
                    return sweep_index(host, state, &root, store, &mut rows, now, &mut budget);
                }
                Err(_) => crate::state::flag_backup_index(host),
            }
        }
        sweep_scan(host, state, &root, store, now, &mut budget)
    };
    for id in local.repositories.keys() {
        let root = repository_state_path(host, id)?;
        let _ = visit(&root.join("manifest-edits"), Store::Manifests(id));
        let _ = visit(&root.join("template-edits"), Store::Templates(id));
    }
    let _ = visit(
        &host.state_dir.join("secret-backups"),
        Store::Secrets(&local),
    );
    Ok(())
}

pub(crate) fn after_write(host: &HostContext, lock: &WriterLock) {
    let _ = (|| -> Result<()> {
        lock.check_context(host)?;
        let now = now();
        if !valid_timestamp(now) {
            return Ok(());
        }
        let state = PrivateDir::open(&host.state_dir.join("retired-backups"), true)?
            .ok_or_else(unsafe_slot)?;
        still_named(&state)?;
        match file_stamp(&state, "last-check", 32) {
            Ok(stamp) => {
                let bytes = read(&state, "last-check", &stamp, 32)?;
                let last: i64 = std::str::from_utf8(&bytes)
                    .map_err(|_| unsafe_slot())?
                    .parse()
                    .map_err(|_| unsafe_slot())?;
                if last <= now.0 && now.0.saturating_sub(last) < DAY {
                    return Ok(());
                }
            }
            Err(error) => {
                if !matches!(
                    fs::statat(&state.file, "last-check", AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                ) {
                    return Err(error);
                }
            }
        }
        state.replace("last-check", &now.0.to_string())?;
        sweep(host, lock, &state, now)
    })();
}
