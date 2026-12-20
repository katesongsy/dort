use super::{check_pin, inbox, restore_group, scope};
use crate::{
    Result,
    context::HostContext,
    error::io_error,
    journal,
    local::LocalConfig,
    observation::{Entry, Fingerprint},
    pin_journal,
    pins::{self, Blob, CommitOid, Inventory, PinGroup, invalid},
    secrets::protection::ProtectedPaths,
    state::{PrivateDir, WriterLock},
};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupStore {
    RetainedFiles,
    Inbox,
}

impl CleanupStore {
    fn label(self) -> &'static str {
        match self {
            Self::RetainedFiles => "Saved pinned files",
            Self::Inbox => "Fetched Git copy",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CleanupTarget {
    pub commit: CommitOid,
    pub store: CleanupStore,
    pub path: PathBuf,
}

impl CleanupTarget {
    fn human(&self) -> String {
        format!("{}  {}  {:?}", self.commit, self.store.label(), self.path)
    }
}

#[derive(PartialEq, Eq, Serialize)]
pub struct CleanupReview {
    pub repository: PathBuf,
    pub active: Option<CommitOid>,
    pub previous: Option<CommitOid>,
    pub protected: BTreeSet<CommitOid>,
    pub keep: Vec<CleanupTarget>,
    pub remove: Vec<CleanupTarget>,
}

impl CleanupReview {
    pub fn human(&self) -> String {
        let mut lines = vec![
            format!("Clean up old versions for {:?}.", self.repository),
            format!(
                "Keep active version: {}",
                self.active.as_ref().map_or("None", CommitOid::as_str)
            ),
            format!(
                "Keep most recent restorable version: {}",
                self.previous.as_ref().map_or("None", CommitOid::as_str)
            ),
        ];
        lines.extend(
            self.keep
                .iter()
                .map(|target| format!("Keep {}", target.human())),
        );
        if self.remove.is_empty() {
            lines.push("No unused copies to remove.".into());
        } else {
            lines.push("Permanently remove:".into());
            lines.extend(self.remove.iter().map(CleanupTarget::human));
            lines.push("Removed pinned versions can no longer be restored from these files. You can fetch Git commits again.".into());
        }
        lines.join("\n")
    }
}

pub struct CleanupPreview {
    host: HostContext,
    review: CleanupReview,
    facts: Facts,
}

pub struct CleanupApproval(CleanupPreview);

#[derive(Serialize)]
pub struct CleanupFailure {
    pub target: CleanupTarget,
    pub removed_entries: Vec<PathBuf>,
    pub problem: String,
}

#[derive(Serialize)]
pub struct CleanupOutcome {
    pub removed: Vec<CleanupTarget>,
    pub failure: Option<CleanupFailure>,
    pub remaining: Vec<CleanupTarget>,
}

impl CleanupOutcome {
    pub fn human(&self) -> String {
        if self.failure.is_none() && self.removed.is_empty() {
            return "No unused copies to remove.".into();
        }
        let mut lines = Vec::new();
        if let Some(failure) = &self.failure {
            lines.push(format!("Cleanup stopped at {}.", failure.target.human()));
            lines.push(failure.problem.clone());
            if self.removed.is_empty() && failure.removed_entries.is_empty() {
                lines.push("No copies or files removed.".into());
            }
            lines.extend(
                failure
                    .removed_entries
                    .iter()
                    .map(|path| format!("Removed {:?}", path)),
            );
            lines.push(
                "Resolve the error, then review cleanup again to remove what remains.".into(),
            );
        } else {
            lines.push("Cleanup complete.".into());
        }
        lines.extend(
            self.removed
                .iter()
                .map(|target| format!("Removed {}", target.human())),
        );
        lines.extend(
            self.remaining
                .iter()
                .map(|target| format!("Still present (not attempted): {}", target.human())),
        );
        lines.join("\n")
    }
}

#[derive(PartialEq, Eq)]
struct Facts {
    config: Entry,
    declaration: Entry,
    record: Entry,
    history: Vec<(journal::Phase, String)>,
    roots: Roots,
    copies: BTreeMap<(CleanupStore, CommitOid), Tree>,
}

#[derive(PartialEq, Eq)]
struct Tree {
    fingerprint: Fingerprint,
    children: Option<BTreeMap<String, Tree>>,
}

type Stores = BTreeMap<CleanupStore, PrivateDir>;
type Roots = BTreeMap<PathBuf, Fingerprint>;

impl CleanupPreview {
    pub fn prepare(host: &HostContext, repository: &Path) -> Result<Self> {
        Self::load(host, repository).map(|(preview, _)| preview)
    }

    fn load(host: &HostContext, repository: &Path) -> Result<(Self, Stores)> {
        ensure_writable(host)?;
        let scope = scope(host, repository)?;
        let (group, record) = pins::pin_record(host, &scope.id)?;
        let history = pin_journal::history(host, &scope.id, repository, true)?;
        let current = group.as_ref().filter(|group| !group.pins.is_empty());
        let previous = if let Some(current) = current {
            validate_current(host, repository, &scope, current)?;
            most_recent_restorable(host, &scope.id, current, &history)
        } else {
            None
        };
        let active = current.map(|group| group.active.clone());
        let handoffs = crate::handoff_journal::retain_pins(host, &scope.id)?;
        let protected: BTreeSet<_> = active
            .iter()
            .chain(previous.iter())
            .cloned()
            .chain(handoffs.iter().map(|group| group.active.clone()))
            .collect();
        let known: BTreeMap<_, BTreeMap<_, _>> = {
            let mut known: BTreeMap<CommitOid, BTreeMap<String, &Blob>> = BTreeMap::new();
            for group in history
                .iter()
                .map(|record| &record.group)
                .chain(current)
                .chain(&handoffs)
            {
                let blobs = known.entry(group.active.clone()).or_default();
                for pin in group.pins.values() {
                    let name = pins::retained_name(&pin.blob);
                    if blobs
                        .insert(name, &pin.blob)
                        .is_some_and(|old| old != &pin.blob)
                    {
                        return Err(invalid(
                            "Conflicting pin history. Open Recovery before cleaning up.",
                        ));
                    }
                }
            }
            known
        };
        let (stores, roots) = stores(host, &scope.id)?;
        let mut review = CleanupReview {
            repository: repository.to_owned(),
            active,
            previous,
            protected,
            keep: Vec::new(),
            remove: Vec::new(),
        };
        let mut left = MAX_ENTRIES;
        let mut copies = BTreeMap::new();
        for (&store, directory) in &stores {
            for name in names(&directory.file, &directory.path, &mut left)? {
                if store == CleanupStore::Inbox && name.starts_with(".fetch-") {
                    continue;
                }
                let path = directory.path.join(&name);
                let commit = CommitOid::parse(&name).map_err(|_| unexpected(&path))?;
                let (file, fingerprint) = open(&directory.file, &path, true, true)?;
                let contents = match store {
                    CleanupStore::RetainedFiles => retained(
                        &file,
                        &path,
                        known.get(&commit).ok_or_else(|| unexpected(&path))?,
                        &mut left,
                    )?,
                    CleanupStore::Inbox => fetched(&file, &path, &commit, &mut left)?,
                };
                let target = CleanupTarget {
                    commit: commit.clone(),
                    store,
                    path,
                };
                if review.protected.contains(&commit) {
                    review.keep.push(target);
                } else {
                    review.remove.push(target);
                }
                copies.insert(
                    (store, commit),
                    Tree {
                        fingerprint,
                        children: Some(contents),
                    },
                );
            }
        }
        let facts = Facts {
            config: scope.config,
            declaration: scope.declaration,
            record,
            history: history
                .into_iter()
                .map(|record| (record.phase, record.checksum))
                .collect(),
            roots,
            copies,
        };
        Ok((
            Self {
                host: host.clone(),
                review,
                facts,
            },
            stores,
        ))
    }

    pub fn review(&self) -> &CleanupReview {
        &self.review
    }

    pub fn approve(self) -> Option<CleanupApproval> {
        (!self.review.remove.is_empty()).then_some(CleanupApproval(self))
    }
}

impl CleanupApproval {
    pub fn execute(self) -> Result<CleanupOutcome> {
        let preview = self.0;
        let _lock = WriterLock::acquire(&preview.host)?;
        let (fresh, stores) = CleanupPreview::load(&preview.host, &preview.review.repository)?;
        if fresh.review != preview.review || fresh.facts != preview.facts {
            return Err(invalid(
                "Stored Git copies or pin history changed. Review cleanup again.",
            ));
        }
        let mut outcome = CleanupOutcome {
            removed: Vec::new(),
            failure: None,
            remaining: Vec::new(),
        };
        let mut targets = fresh.review.remove.into_iter();
        while let Some(target) = targets.next() {
            let parent = &stores[&target.store];
            let tree = &fresh.facts.copies[&(target.store, target.commit.clone())];
            let mut removed_entries = Vec::new();
            let result = remove(&parent.file, &target.path, tree, &mut removed_entries);
            let result = if result.is_ok() {
                outcome.removed.push(target.clone());
                removed_entries.clear();
                parent.sync()
            } else {
                result
            };
            if let Err(error) = result {
                outcome.failure = Some(CleanupFailure {
                    target,
                    removed_entries,
                    problem: error.to_string(),
                });
                outcome.remaining.extend(targets);
                break;
            }
        }
        Ok(outcome)
    }
}

fn validate_current(
    host: &HostContext,
    repository: &Path,
    scope: &super::Scope,
    current: &PinGroup,
) -> Result<()> {
    Inventory::load(host)?.verify_manifest(host, repository, Some(&scope.id), &scope.manifest)?;
    let local = LocalConfig::load(host)?;
    let protected = ProtectedPaths::load(host, Some(repository))?;
    for (id, pin) in &current.pins {
        pins::guard_target_scope(&pin.target, &local, &protected)?;
        check_pin(host, &scope.id, current, id, pin)?;
    }
    Ok(())
}

fn most_recent_restorable(
    host: &HostContext,
    repository: &str,
    current: &PinGroup,
    history: &[pin_journal::HistoricalPins],
) -> Option<CommitOid> {
    let mut versions = BTreeMap::<&CommitOid, Vec<_>>::new();
    let mut order = Vec::new();
    for record in history {
        let commit = &record.group.active;
        if record.phase != journal::Phase::Completed || commit == &current.active {
            continue;
        }
        versions
            .entry(commit)
            .or_insert_with(|| {
                order.push(commit);
                Vec::new()
            })
            .push(record);
    }
    order
        .into_iter()
        .find(|commit| restore_group(host, repository, current, commit, &versions[commit]).is_ok())
        .cloned()
}

fn ensure_writable(host: &HostContext) -> Result<()> {
    journal::ensure_writable(host)?;
    if crate::generated::pending_conversion(host)?.is_some() {
        return Err(invalid(
            "A generated file conversion did not finish. Open Recovery before cleaning up.",
        ));
    }
    for (id, record) in LocalConfig::load_bound(host)?.0.repositories {
        if crate::environment::Run::for_repository(host, &id)?
            .is_some_and(|run| !run.complete() && !run.abandoned())
        {
            return Err(invalid(format!(
                "An environment run for {:?} did not finish. Resume or abandon it before cleaning up.",
                record.root
            )));
        }
    }
    Ok(())
}

fn stores(host: &HostContext, id: &str) -> Result<(Stores, Roots)> {
    let mut stores = Stores::new();
    let mut roots = Roots::new();
    let Some(state) = PrivateDir::open(&host.state_dir, false)? else {
        return Ok((stores, roots));
    };
    #[cfg(target_os = "macos")]
    crate::observation::acl::require_private_stage(&state.file, &state.path)?;
    let state_fp = fingerprint(&state.file, &state.path)?;
    roots.insert(state.path.clone(), identity(&state_fp));
    let repo_path = state.path.join("repositories");
    let Some(repositories) = optional_dir(&state, &repo_path, &mut roots)? else {
        return Ok((stores, roots));
    };
    let Some(repository) = optional_dir(&repositories, &repo_path.join(id), &mut roots)? else {
        return Ok((stores, roots));
    };
    if let Some(pins) = optional_dir(&repository, &pins::root(host, id)?, &mut roots)?
        && let Some(versions) = optional_dir(&pins, &pins.path.join("versions"), &mut roots)?
    {
        stores.insert(CleanupStore::RetainedFiles, versions);
    }
    if let Some(inbox) = optional_dir(&repository, &inbox(host, id)?, &mut roots)? {
        stores.insert(CleanupStore::Inbox, inbox);
    }
    Ok((stores, roots))
}

fn optional_dir(parent: &PrivateDir, path: &Path, roots: &mut Roots) -> Result<Option<PrivateDir>> {
    match open(&parent.file, path, true, true) {
        Ok((file, fp)) => {
            roots.insert(path.to_owned(), identity(&fp));
            Ok(Some(PrivateDir {
                file,
                path: path.to_owned(),
            }))
        }
        Err(crate::Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn unexpected(path: &Path) -> crate::Error {
    invalid(format!(
        "Unrecognized or unsafe stored Git entry at {path:?}. Nothing there can be approved for cleanup."
    ))
}

fn fingerprint(file: &File, path: &Path) -> Result<Fingerprint> {
    fs::fstat(file)
        .map(|stat| Fingerprint::from_stat(&stat))
        .map_err(|error| io_error("inspect stored Git copy", path, error))
}

fn identity(fp: &Fingerprint) -> Fingerprint {
    Fingerprint {
        links: 0,
        size: 0,
        modified: (0, 0),
        changed: (0, 0),
        ..fp.clone()
    }
}

fn open(parent: &File, path: &Path, directory: bool, private: bool) -> Result<(File, Fingerprint)> {
    let name = path.file_name().expect("child path");
    let before = fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|error| io_error("inspect stored Git entry", path, error))?;
    let expected_kind = if directory {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    if FileType::from_raw_mode(before.st_mode) != expected_kind {
        return Err(unexpected(path));
    }
    let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY;
    }
    #[cfg(target_os = "linux")]
    let opened = fs::openat2(
        parent,
        name,
        flags,
        Mode::empty(),
        fs::ResolveFlags::NO_XDEV | fs::ResolveFlags::NO_SYMLINKS,
    );
    #[cfg(not(target_os = "linux"))]
    let opened = fs::openat(parent, name, flags, Mode::empty());
    let file = File::from(
        opened.map_err(|error| io_error("open stored Git entry without redirects", path, error))?,
    );
    let fp = fingerprint(&file, path)?;
    let mask = if private { 0o7077 } else { 0o7022 };
    if fp != Fingerprint::from_stat(&before)
        || fp.device != fingerprint(parent, path)?.device
        || fp.uid != rustix::process::geteuid().as_raw()
        || fp.mode & mask != 0
        || (!directory && fp.links != 1)
    {
        return Err(unexpected(path));
    }
    #[cfg(target_os = "macos")]
    crate::observation::acl::require_private_stage(&file, path)?;
    Ok((file, fp))
}

fn names(file: &File, path: &Path, left: &mut usize) -> Result<Vec<String>> {
    let mut names = BTreeSet::new();
    for entry in
        fs::Dir::read_from(file).map_err(|error| io_error("read stored Git folder", path, error))?
    {
        let entry = entry.map_err(|error| io_error("read stored Git entry", path, error))?;
        let name = entry.file_name().to_str().map_err(|_| unexpected(path))?;
        if matches!(name, "." | "..") {
            continue;
        }
        *left = left.checked_sub(1).ok_or_else(|| {
            invalid("Too many stored Git entries to review safely. Cleanup did not start.")
        })?;
        if !names.insert(name.to_owned()) {
            return Err(unexpected(&path.join(name)));
        }
    }
    Ok(names.into_iter().collect())
}

fn read(file: &File, path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error("read stored Git entry", path, error))?;
    if bytes.len() as u64 > max {
        return Err(unexpected(path));
    }
    Ok(bytes)
}

fn retained(
    parent: &File,
    path: &Path,
    known: &BTreeMap<String, &Blob>,
    left: &mut usize,
) -> Result<BTreeMap<String, Tree>> {
    let mut entries = BTreeMap::new();
    for name in names(parent, path, left)? {
        let path = path.join(&name);
        let blob = known.get(&name).ok_or_else(|| unexpected(&path))?;
        let (file, fp) = open(parent, &path, false, true)?;
        if fp.size != blob.size as i64
            || fp.mode & 0o7777 != if blob.executable { 0o500 } else { 0o400 }
            || journal::digest(&read(&file, &path, blob.size)?) != blob.sha256
        {
            return Err(unexpected(&path));
        }
        entries.insert(
            name,
            Tree {
                fingerprint: fp,
                children: None,
            },
        );
    }
    Ok(entries)
}

#[derive(Clone, Copy)]
enum InboxPart {
    Root,
    Objects,
    Loose,
    Pack,
    Refs,
    Dort,
    Empty,
}

fn hex(name: &str, len: usize) -> bool {
    name.len() == len
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl InboxPart {
    fn child(self, name: &str, hash_len: usize) -> Option<Option<Self>> {
        use InboxPart::*;
        match (self, name) {
            (Root, "HEAD" | "config") | (Dort, "incoming") => Some(None),
            (Root, "objects") => Some(Some(Objects)),
            (Root, "refs") => Some(Some(Refs)),
            (Objects, "info") | (Refs, "heads" | "tags") => Some(Some(Empty)),
            (Objects, "pack") => Some(Some(Pack)),
            (Refs, "dort") => Some(Some(Dort)),
            (Objects, name) if hex(name, 2) => Some(Some(Loose)),
            (Loose, name) if hex(name, hash_len - 2) => Some(None),
            (Pack, name)
                if name
                    .strip_prefix("pack-")
                    .and_then(|n| n.split_once('.'))
                    .is_some_and(|(hash, ext)| {
                        hex(hash, hash_len) && matches!(ext, "pack" | "idx" | "rev")
                    }) =>
            {
                Some(None)
            }
            _ => None,
        }
    }

    fn inventory(
        self,
        file: &File,
        path: &Path,
        commit: &CommitOid,
        left: &mut usize,
        has_ref: &mut bool,
    ) -> Result<BTreeMap<String, Tree>> {
        let mut entries = BTreeMap::new();
        for name in names(file, path, left)? {
            let path = path.join(&name);
            let part = self
                .child(&name, commit.as_str().len())
                .ok_or_else(|| unexpected(&path))?;
            let (child, fp) = open(file, &path, part.is_some(), false)?;
            if matches!(self, Self::Dort) {
                if read(&child, &path, 65)? != format!("{commit}\n").as_bytes() {
                    return Err(unexpected(&path));
                }
                *has_ref = true;
            }
            let children = part
                .map(|part| part.inventory(&child, &path, commit, left, has_ref))
                .transpose()?;
            entries.insert(
                name,
                Tree {
                    fingerprint: fp,
                    children,
                },
            );
        }
        Ok(entries)
    }
}

pub(super) fn validate_fetch_seed(inbox: &PrivateDir, commit: &CommitOid) -> Result<()> {
    let path = inbox.path.join(commit.as_str());
    let (file, _) = open(&inbox.file, &path, true, true)?;
    let mut left = MAX_ENTRIES;
    fetched(&file, &path, commit, &mut left).map(|_| ())
}

fn fetched(
    file: &File,
    path: &Path,
    commit: &CommitOid,
    left: &mut usize,
) -> Result<BTreeMap<String, Tree>> {
    let mut has_ref = false;
    let entries = InboxPart::Root.inventory(file, path, commit, left, &mut has_ref)?;
    if !has_ref && !empty_tail(&entries, &["refs", "dort"]) {
        return Err(unexpected(path));
    }
    Ok(entries)
}

fn empty_tail(entries: &BTreeMap<String, Tree>, names: &[&str]) -> bool {
    entries.is_empty()
        || (entries.len() == 1
            && names.split_first().is_some_and(|(name, rest)| {
                entries
                    .get(*name)
                    .and_then(|entry| entry.children.as_ref())
                    .is_some_and(|entries| empty_tail(entries, rest))
            }))
}

fn remove(parent: &File, path: &Path, expected: &Tree, removed: &mut Vec<PathBuf>) -> Result<()> {
    let directory = expected.children.is_some();
    let (file, fp) = open(parent, path, directory, false)?;
    if fp != expected.fingerprint {
        return Err(invalid(format!(
            "Stored Git entry changed at {path:?}. Review cleanup again."
        )));
    }
    if let Some(children) = &expected.children {
        for (name, tree) in children
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "refs" | "dort"))
        {
            remove(&file, &path.join(name), tree, removed)?;
        }
        for (name, tree) in children
            .iter()
            .filter(|(name, _)| matches!(name.as_str(), "refs" | "dort"))
        {
            file.sync_all()
                .map_err(|error| io_error("sync removed Git entries", path, error))?;
            remove(&file, &path.join(name), tree, removed)?;
        }
    }
    let name = path.file_name().expect("child path");
    let actual = fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
        .map(|stat| Fingerprint::from_stat(&stat))
        .map_err(|error| io_error("recheck stored Git entry", path, error))?;
    if if directory {
        identity(&actual) != identity(&fp)
    } else {
        actual != fp
    } {
        return Err(invalid(format!(
            "Stored Git entry moved at {path:?}. Review cleanup again."
        )));
    }
    fs::unlinkat(
        parent,
        name,
        if directory {
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        },
    )
    .map_err(|error| io_error("remove reviewed Git entry", path, error))?;
    removed.push(path.to_owned());
    Ok(())
}
