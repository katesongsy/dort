//! Inventory, export, and review of retained copies.
use crate::{
    Error, Result, adoption, batch_journal,
    context::HostContext,
    error::io_error,
    journal, lifecycle_journal,
    local::LocalConfig,
    model::FileMode,
    observation::{self, Fingerprint, Parent, ParentHandle},
    state::{PrivateDir, WriterLock},
    tool_journal,
};
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(crate) mod retention;
mod review;
mod store;
pub(crate) mod work;

pub use review::{
    RestoreApproval, RestoredVersion, VersionDestination, VersionReview, restore_version,
    review_version,
};
use store::Store;

const LIMIT: u64 = 16 * 1024 * 1024 + 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capacity {
    #[default]
    Normal,
    NearLimit,
    AtLimit,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    OriginalFile = 0,
    Manifest = 1,
    Template = 2,
    Generated = 3,
    EncryptedSecret = 4,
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

pub(crate) fn record_saved_copy(host: &HostContext, kind: Kind, path: &Path, context: String) {
    if let Ok(Some(row)) = Backup::observe(host, kind, path, context, None) {
        let _ = Store::write(host).and_then(|store| store.publish_copy(&row));
        crate::history::backup(row.reference);
    }
}

pub struct Catalog {
    pub rows: Vec<Backup>,
    pub skipped: usize,
    pub stale: bool,
    /// Always `Capacity::Normal`. Catalogs no longer limit the number of folder entries.
    pub capacity: Capacity,
    pub next: Option<Cursor>,
}

#[derive(Clone, Debug)]
pub struct Cursor {
    modified: (i64, i64),
    path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Backup {
    reference: Reference,
    host_state: PathBuf,
    context: String,
    fingerprint: Fingerprint,
    parents: Vec<Parent>,
    expected: Option<String>,
    journal: Option<crate::history::JournalRef>,
    original: Option<review::Origin>,
}

impl Backup {
    pub fn reference(&self) -> Reference {
        self.reference.clone()
    }
    pub fn journal(&self) -> Option<&crate::history::JournalRef> {
        self.journal.as_ref()
    }
    pub fn kind(&self) -> Kind {
        self.reference.kind
    }
    pub fn source(&self) -> &Path {
        &self.reference.path
    }
    pub fn context(&self) -> &str {
        &self.context
    }
    pub fn modified_unix_seconds(&self) -> i64 {
        self.fingerprint.modified.0
    }

    fn observe(
        host: &HostContext,
        kind: Kind,
        path: &Path,
        context: String,
        expected: Option<String>,
    ) -> Result<Option<Self>> {
        let parent = observation::checked_parent(path)?;
        if parent.missing {
            return Ok(None);
        }
        let Some(fingerprint) = private_source(&parent, path)? else {
            return Ok(None);
        };
        let reference = Reference::new(kind, path, &fingerprint);
        if !reference.valid() {
            return Err(invalid("The saved copy path is invalid."));
        }
        let mut parents = parent.parents;
        observation::stabilize_parents(&mut parents);
        Ok(Some(Self {
            reference,
            host_state: host.state_dir.clone(),
            context,
            fingerprint,
            parents,
            expected,
            journal: None,
            original: None,
        }))
    }
}

impl Catalog {
    fn empty() -> Self {
        Self {
            rows: Vec::new(),
            skipped: 0,
            stale: false,
            capacity: Capacity::Normal,
            next: None,
        }
    }

    fn note(
        &mut self,
        host: &HostContext,
        source: PathBuf,
        kind: Kind,
        context: String,
        expected: Option<String>,
    ) {
        match Backup::observe(host, kind, &source, context, expected) {
            Ok(Some(row)) => self.rows.push(row),
            Err(_) => self.skipped += 1,
            Ok(None) => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Available = 0,
    Missing = 1,
    Unreadable = 2,
}

pub struct Index<'a> {
    host: &'a HostContext,
    store: Option<Store>,
}

impl<'a> Index<'a> {
    pub fn open_existing(host: &'a HostContext) -> Result<Option<Self>> {
        Ok(Store::open(host, false)?.map(|store| Self {
            host,
            store: Some(store),
        }))
    }

    pub fn open(host: &'a HostContext) -> Result<Self> {
        let mut ready = None;
        if let Some(store) = Store::open(host, false)?
            && store.summary()?.is_some()
        {
            ready = Some(store);
        }
        if let Some(store) = &ready
            && !store.has_work()?
        {
            return Ok(Self { host, store: ready });
        }
        if crate::state_db::directory(host, false)?.is_none() {
            return Ok(Self { host, store: None });
        }
        let lock = match WriterLock::for_backup_index(host) {
            Ok(lock) => lock,
            Err(Error::Locked(_)) if ready.is_some() => return Ok(Self { host, store: ready }),
            Err(error) => return Err(error),
        };
        let mut store = Store::write(host)?;
        if store.summary()?.is_none() {
            rebuild_store(host, &mut store, false)?;
            lock.backup_index_repaired(host)?;
        }
        work::drain(host, &mut store)?;
        Ok(Self {
            host,
            store: Some(store),
        })
    }

    pub fn is_stale(&self) -> Result<bool> {
        Ok(crate::state::backup_index_pending(self.host)?
            || self
                .store
                .as_ref()
                .map(Store::has_work)
                .transpose()?
                .unwrap_or(false))
    }

    pub fn journal_references(&self, key: &crate::history::JournalRef) -> Result<Vec<Reference>> {
        self.store
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), |store| store.references(key))
    }

    pub fn references_by_id(&self, id: &str) -> Result<Vec<Reference>> {
        self.store
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), |store| store.references_by_id(id))
    }

    /// Probe the indexed file's identity. Export also verifies its contents.
    pub fn status(&self, reference: &Reference) -> Result<Availability> {
        self.checked(reference).map(|(status, _)| status)
    }

    pub fn indexed_backup(&self, reference: &Reference) -> Result<Option<Backup>> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        Ok(store
            .lookup(self.host, reference)?
            .and_then(|(backup, status)| (status == Availability::Available).then_some(backup)))
    }

    pub fn lookup(&self, reference: &Reference) -> Result<Option<Backup>> {
        let (_, row) = self.checked(reference)?;
        if let Some(row) = &row
            && verify_association(self.host, row).is_err()
        {
            mark(self.host, row, Availability::Unreadable);
            return Ok(None);
        }
        Ok(row)
    }

    fn checked(&self, reference: &Reference) -> Result<(Availability, Option<Backup>)> {
        let Some(store) = &self.store else {
            return Ok((Availability::Missing, None));
        };
        let Some((row, status)) = store.lookup(self.host, reference)? else {
            return Ok((Availability::Missing, None));
        };
        if status != Availability::Available {
            return Ok((status, None));
        }
        let status = match current_source(&row) {
            Ok(Some(_)) => return Ok((Availability::Available, Some(row))),
            Ok(None) => Availability::Missing,
            Err(_) => Availability::Unreadable,
        };
        mark(self.host, &row, status);
        Ok((status, None))
    }
}

pub fn catalog(host: &HostContext) -> Result<Catalog> {
    let index = Index::open(host)?;
    let mut catalog = index
        .store
        .as_ref()
        .map_or_else(|| Ok(Catalog::empty()), |store| store.catalog(host))?;
    catalog.stale = index.is_stale()?;
    Ok(catalog)
}

pub fn page(host: &HostContext, after: Option<&Cursor>) -> Result<Catalog> {
    read_page(host, None, after)
}

pub fn search(
    host: &HostContext,
    query: &crate::search::Query,
    after: Option<&Cursor>,
) -> Result<Catalog> {
    read_page(host, Some(query), after)
}

fn read_page(
    host: &HostContext,
    query: Option<&crate::search::Query>,
    after: Option<&Cursor>,
) -> Result<Catalog> {
    let index = Index::open(host)?;
    let mut catalog = index.store.as_ref().map_or_else(
        || Ok(Catalog::empty()),
        |store| store.page(host, query, after),
    )?;
    catalog.stale = index.is_stale()?;
    Ok(catalog)
}

pub fn rebuild(host: &HostContext) -> Result<Catalog> {
    let lock = WriterLock::for_backup_index(host)?;
    let mut store = Store::write(host)?;
    rebuild_store(host, &mut store, true)?;
    lock.backup_index_repaired(host)?;
    store.catalog(host)
}

fn rebuild_store(host: &HostContext, store: &mut Store, repair: bool) -> Result<()> {
    let (scan, slots) = scan(host)?;
    store.replace(&scan, &slots, repair)
}

fn mark(host: &HostContext, backup: &Backup, status: Availability) {
    let _ = Store::open(host, true)
        .and_then(|store| store.map_or(Ok(()), |store| store.mark(backup, status)));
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

fn scan_directory(
    catalog: &mut Catalog,
    path: &Path,
    mut visit: impl FnMut(&mut Catalog, &PrivateDir, &OsStr),
) {
    let dir = match PrivateDir::open(path, false) {
        Ok(Some(dir)) => dir,
        Ok(None) => return,
        Err(_) => {
            catalog.skipped += 1;
            return;
        }
    };
    match observation::all_directory_names(&dir.file, path) {
        Ok(names) => {
            for name in &names {
                visit(catalog, &dir, name);
            }
        }
        Err(_) => catalog.skipped += 1,
    }
}

fn folders(
    catalog: &mut Catalog,
    path: &Path,
    mut visit: impl FnMut(&mut Catalog, &PrivateDir, &OsStr),
) {
    scan_directory(catalog, path, |catalog, dir, name| {
        if name.to_str().is_some_and(journal::valid_id) {
            visit(catalog, dir, name);
        }
    });
}

fn template_origin(slot: &Path) -> Option<PathBuf> {
    let dir = PrivateDir::open(slot, false).ok()??;
    let bytes = journal::read_bytes(&dir, "origin.json").ok()?;
    let path: PathBuf = serde_json::from_slice(&bytes).ok()?;
    valid_template_origin(&path).then_some(path)
}

fn valid_template_origin(path: &Path) -> bool {
    crate::scripts::valid_script_path(path)
        || (path.starts_with("templates")
            && path.components().count() > 1
            && path
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))))
}

fn secret_slot_id(name: &std::ffi::OsStr) -> Option<&str> {
    let (id, tx) = name.to_str()?.rsplit_once('-')?;
    (journal::valid_id(tx) && crate::manifest::valid_secret_id(id)).then_some(id)
}

fn direct_location(host: &HostContext, reference: &Reference, context: &str) -> bool {
    let path = &reference.path;
    if reference.kind == Kind::Generated {
        let destination = Path::new(context);
        return observation::validate_output_path(destination).is_ok()
            && crate::generated::retained_artifact(path, destination).is_some();
    }
    let Some(parts) = path.strip_prefix(&host.state_dir).ok().map(|relative| {
        relative
            .iter()
            .map(|part| part.to_str().unwrap_or_default())
            .collect::<Vec<_>>()
    }) else {
        return false;
    };
    match (reference.kind, parts.as_slice()) {
        (Kind::OriginalFile, ["backup-restores", slot, review::BEFORE])
        | (Kind::Manifest, ["manifest-repairs", slot, "before.toml"]) => journal::valid_id(slot),
        (Kind::Manifest, ["repositories", repo, "manifest-edits", slot, "before.toml"])
        | (
            Kind::Template,
            [
                "repositories",
                repo,
                "template-edits",
                slot,
                "previous-entry" | "removed" | "reviewed-before",
            ],
        ) => journal::valid_id(repo) && journal::valid_id(slot),
        (Kind::EncryptedSecret, ["secret-backups", slot, retention::CIPHERTEXT]) => {
            secret_slot_id(slot.as_ref()).is_some()
        }
        (Kind::EncryptedSecret, ["secret-backups", file]) => file
            .strip_suffix(".age")
            .and_then(|name| secret_slot_id(name.as_ref()))
            .is_some(),
        _ => false,
    }
}

fn scan(host: &HostContext) -> Result<(Catalog, Vec<retention::SlotRecord>)> {
    let mut catalog = Catalog::empty();
    let mut slots = vec![];
    let local = LocalConfig::load(host)?;
    folders(
        &mut catalog,
        &host.state_dir.join("repositories"),
        |catalog, dir, name| {
            let id = name.to_str().expect("validated repository state ID");
            let Ok(state) = dir.child(name) else {
                catalog.skipped += 1;
                return;
            };
            let checkout = local.repositories.get(id).map(|repo| repo.root.as_path());
            scan_repository(catalog, &mut slots, host, id, &state.path, checkout);
        },
    );
    folders(
        &mut catalog,
        &host.state_dir.join("manifest-repairs"),
        |catalog, dir, name| {
            catalog.note(
                host,
                dir.path.join(name).join("before.toml"),
                Kind::Manifest,
                "Manifest repaired".into(),
                None,
            );
        },
    );
    folders(
        &mut catalog,
        &review::root(host),
        |catalog, dir, name| match review::receipt_backup(host, &dir.path.join(name)) {
            Ok(Some(row)) => catalog.rows.push(row),
            Ok(None) => {}
            Err(_) => catalog.skipped += 1,
        },
    );
    scan_directory(
        &mut catalog,
        &host.state_dir.join("secret-backups"),
        |catalog, dir, name| {
            slots.extend(scan_secret_slot(catalog, host, dir, name, &local));
        },
    );
    let (before_journals, skipped_before_journals) = (catalog.rows.len(), catalog.skipped);
    if journal::visit_diagnoses(host, |row| {
        if row.problem.is_some()
            || journal_copies(
                &mut catalog,
                host,
                &row.repository_id,
                &row.transaction_id,
                row.journal_schema,
            )
            .is_err()
        {
            catalog.skipped += 1;
        }
        Ok(())
    })
    .is_err()
    {
        catalog.rows.truncate(before_journals);
        catalog.skipped = skipped_before_journals + 1;
    }
    Ok((catalog, slots))
}

fn scan_repository(
    catalog: &mut Catalog,
    slots: &mut Vec<retention::SlotRecord>,
    host: &HostContext,
    id: &str,
    state: &Path,
    checkout: Option<&Path>,
) {
    folders(
        catalog,
        &state.join("manifest-edits"),
        |catalog, dir, name| {
            slots.extend(scan_repo_slot(
                catalog,
                host,
                dir,
                name,
                retention::Store::Manifests(id),
                checkout,
            ));
        },
    );
    folders(
        catalog,
        &state.join("template-edits"),
        |catalog, dir, name| {
            slots.extend(scan_repo_slot(
                catalog,
                host,
                dir,
                name,
                retention::Store::Templates(id),
                checkout,
            ));
        },
    );
    match crate::generated::retained_copies(host, id, checkout) {
        Ok((copies, skipped)) => {
            catalog.skipped += skipped;
            for (source, target) in copies {
                catalog.note(
                    host,
                    source,
                    Kind::Generated,
                    target.display().to_string(),
                    None,
                );
            }
        }
        Err(_) => catalog.skipped += 1,
    }
}

fn scan_secret_slot(
    catalog: &mut Catalog,
    host: &HostContext,
    root: &PrivateDir,
    name: &OsStr,
    local: &LocalConfig,
) -> Option<retention::SlotRecord> {
    let path = root.path.join(name);
    let (source, id, slot) = if let Some(id) = secret_slot_id(name) {
        (
            path.join(retention::CIPHERTEXT),
            id,
            retention::index_slot(root, name, retention::Store::Secrets(local)),
        )
    } else {
        let id = secret_slot_id(name.to_str()?.strip_suffix(".age")?.as_ref())?;
        (path, id, None)
    };
    catalog.note(
        host,
        source,
        Kind::EncryptedSecret,
        format!("Secret {id}"),
        None,
    );
    slot
}

fn scan_repo_slot(
    catalog: &mut Catalog,
    host: &HostContext,
    root: &PrivateDir,
    name: &OsStr,
    store: retention::Store<'_>,
    checkout: Option<&Path>,
) -> Option<retention::SlotRecord> {
    let slot = root.path.join(name);
    match store {
        retention::Store::Manifests(id) => {
            let context = checkout.map_or_else(
                || format!("dort.toml (repository {id})"),
                |root| root.join("dort.toml").display().to_string(),
            );
            catalog.note(
                host,
                slot.join("before.toml"),
                Kind::Manifest,
                context,
                None,
            );
        }
        retention::Store::Templates(id) => {
            let origin = template_origin(&slot);
            let context = match (checkout, &origin) {
                (Some(root), Some(path)) => root.join(path).display().to_string(),
                (Some(root), None) => format!("Templates in {}", root.display()),
                (None, Some(path)) => format!("{} (repository {id})", path.display()),
                (None, None) => format!("Templates (repository {id})"),
            };
            let expected = origin
                .as_deref()
                .and_then(|path| retention::completed_template_edit(&slot, path));
            let before = slot.join("reviewed-before");
            let legacy = observation::inspect(&before, false)
                .is_ok_and(|entry| entry.kind == observation::Kind::Missing);
            let count = catalog.rows.len();
            if expected.is_some() || legacy {
                catalog.note(
                    host,
                    slot.join("previous-entry"),
                    Kind::Template,
                    context.clone(),
                    expected,
                );
            }
            if catalog.rows.len() == count {
                catalog.note(
                    host,
                    slot.join("removed"),
                    Kind::Template,
                    context.clone(),
                    None,
                );
            }
            if catalog.rows.len() == count {
                catalog.note(host, before, Kind::Template, context, None);
            }
        }
        retention::Store::Secrets(_) => return None,
    }
    checkout.and_then(|_| retention::index_slot(root, name, store))
}

fn journal_copies(
    catalog: &mut Catalog,
    host: &HostContext,
    id: &str,
    tx: &str,
    schema: Option<u32>,
) -> Result<()> {
    let before = catalog.rows.len();
    let mut add = |dir: &PrivateDir,
                   name: &str,
                   path: &Path,
                   kind,
                   hash,
                   original: Option<&observation::Entry>| {
        let count = catalog.rows.len();
        catalog.note(
            host,
            dir.path.join(name),
            kind,
            path.display().to_string(),
            Some(hash),
        );
        if let Some(row) = catalog.rows.get_mut(count)
            && let Some(entry) = original
            && entry.kind == observation::Kind::Regular
            && !entry.sensitive
            && entry
                .fingerprint
                .as_ref()
                .is_some_and(|fp| fp.links == 1 && fp.mode & 0o7000 == 0)
        {
            row.original = Some(review::Origin::RecordedHome(entry.path.clone()));
        }
    };
    match schema {
        Some(1) => {
            let j = journal::Journal::open(host, id, tx)?;
            let h = j.record.header;
            add(
                &j.directory,
                "manifest.backup",
                &h.manifest.path,
                Kind::Manifest,
                h.manifest_backup_sha256,
                None,
            );
            add(
                &j.directory,
                "destination.backup",
                &h.destination.path,
                Kind::OriginalFile,
                h.destination_backup_sha256,
                (h.mapping.mode == FileMode::Link).then_some(&h.destination),
            );
        }
        Some(2) => {
            let j = lifecycle_journal::Journal::open(host, id, tx)?;
            for b in j.record.header.backups {
                let (kind, original) = if b.path == j.record.header.manifest.path {
                    (Kind::Manifest, None)
                } else {
                    let Some(watch) = j.record.header.watches.iter().find(|w| {
                        w.destination.path == b.path
                            && w.destination.kind == observation::Kind::Regular
                    }) else {
                        continue;
                    };
                    (
                        Kind::OriginalFile,
                        (watch.mapping.mode == FileMode::Link).then_some(&watch.destination),
                    )
                };
                add(&j.directory, &b.name, &b.path, kind, b.sha256, original);
            }
        }
        Some(4) => {
            let j = batch_journal::Journal::open(host, id, tx)?;
            for b in &j.record.header.backups {
                let (kind, original) = if b.path == j.record.header.manifest.path {
                    (Kind::Manifest, None)
                } else {
                    let watch = j.record.header.watches.iter().find(|w| {
                        w.destination.path == b.path
                            && w.destination.kind == observation::Kind::Regular
                    });
                    if watch.is_none() && !j.record.header.removed_sources.contains(&b.path) {
                        continue;
                    }
                    (
                        Kind::OriginalFile,
                        watch
                            .filter(|w| w.mapping.mode == FileMode::Link)
                            .map(|w| &w.destination),
                    )
                };
                add(
                    &j.directory,
                    &b.name,
                    &b.path,
                    kind,
                    b.sha256.clone(),
                    original,
                );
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
                    host,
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

pub(crate) fn publish_transaction(host: &HostContext, id: &str, tx: &str, schema: u32) {
    let _ = work::Work::publish_journal(host, id, tx, schema);
}

pub(crate) fn transaction_copies(
    host: &HostContext,
    key: &crate::history::JournalRef,
) -> Vec<Reference> {
    if let Ok(Some(store)) = Store::open(host, false)
        && let Ok(references) = store.references(key)
        && !references.is_empty()
    {
        return references;
    }
    canonical_copies(host, key).map_or_else(
        |_| Vec::new(),
        |rows| rows.into_iter().map(|row| row.reference).collect(),
    )
}

fn canonical_copies(host: &HostContext, key: &crate::history::JournalRef) -> Result<Vec<Backup>> {
    let row = journal::diagnose_transaction(host, &key.repository_id, &key.transaction_id)?;
    if row.problem.is_some() {
        return Err(invalid(
            "The saved copy's operation record could not be verified.",
        ));
    }
    let mut catalog = Catalog::empty();
    journal_copies(
        &mut catalog,
        host,
        &key.repository_id,
        &key.transaction_id,
        row.journal_schema,
    )?;
    Ok(catalog.rows)
}

fn verify_association(host: &HostContext, backup: &Backup) -> Result<()> {
    if let Some(key) = &backup.journal {
        if !canonical_copies(host, key)?
            .into_iter()
            .any(|row| row.reference == backup.reference && row.expected == backup.expected)
        {
            return Err(stale());
        }
    } else if backup.kind() == Kind::OriginalFile {
        review::verified_receipt_backup(host, backup)?;
    }
    Ok(())
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
fn stale() -> Error {
    invalid("The saved copy or destination folder changed. Refresh Backups and review again.")
}

fn current_source(backup: &Backup) -> Result<Option<ParentHandle>> {
    let parent = observation::checked_parent(backup.source())?;
    if parent.missing {
        return Ok(None);
    }
    let Some(fingerprint) = private_source(&parent, backup.source())? else {
        return Ok(None);
    };
    if !observation::same_parent_identity_and_access(&parent.parents, &backup.parents)
        || fingerprint != backup.fingerprint
    {
        return Err(stale());
    }
    let file = match fs::openat(
        &parent.directory,
        &parent.name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(file) => file,
        Err(Errno::NOENT) => return Ok(None),
        Err(error) => return Err(io_error("open saved copy", backup.source(), error)),
    };
    let stat =
        fs::fstat(&file).map_err(|error| io_error("inspect saved copy", backup.source(), error))?;
    if Fingerprint::from_stat(&stat) != backup.fingerprint {
        return Err(stale());
    }
    Ok(Some(parent))
}

fn source_parent(host: &HostContext, backup: &Backup) -> Result<ParentHandle> {
    match current_source(backup) {
        Ok(Some(parent)) => Ok(parent),
        Ok(None) => {
            mark(host, backup, Availability::Missing);
            Err(stale())
        }
        Err(error) => {
            mark(host, backup, Availability::Unreadable);
            Err(error)
        }
    }
}

fn contents(host: &HostContext, backup: &Backup) -> Result<Zeroizing<Vec<u8>>> {
    let parent = source_parent(host, backup)?;
    let content = (|| {
        verify_association(host, backup)?;
        let bytes = Zeroizing::new(observation::read_at_checked(
            &parent.directory,
            &parent.name,
            backup.source(),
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
        if backup.kind() == Kind::EncryptedSecret
            && age::Decryptor::new_buffered(bytes.as_slice()).is_err()
        {
            return Err(invalid("This backup is not an encrypted age file."));
        }
        Ok(bytes)
    })();
    if content.is_err() {
        mark(host, backup, Availability::Unreadable);
    }
    content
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
    let hash = journal::digest(&contents(host, &backup)?);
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
    let bytes = contents(host, &backup)?;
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
        source_parent(host, &backup)?;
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
