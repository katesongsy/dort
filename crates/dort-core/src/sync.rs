use crate::{
    Error, Manifest, Result,
    adoption::Event,
    context::HostContext,
    error::io_error,
    git::{Endpoint, Git, TreeEntry},
    journal,
    local::{LocalConfig, repository_state_path},
    model::FileMode,
    observation::{self, Entry, Kind},
    pin_journal,
    pins::{self, Blob, CommitOid, Inventory, Pin, PinGroup, invalid},
    secrets::protection::ProtectedPaths,
    state::{PrivateDir, WriterLock},
};
use rustix::fs::{self, Mode, OFlags, RenameFlags};
use serde::Serialize;
use std::os::unix::fs::PermissionsExt;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

mod cleanup;
mod forget;
pub use cleanup::{
    CleanupApproval, CleanupFailure, CleanupOutcome, CleanupPreview, CleanupReview, CleanupStore,
    CleanupTarget,
};
pub(crate) use forget::LiveSwitches;

struct Scope {
    id: String,
    config: Entry,
    manifest: Manifest,
    declaration: Entry,
}

fn scope(host: &HostContext, root: &Path) -> Result<Scope> {
    observation::validate_output_path(root)?;
    let (local, config) = LocalConfig::load_bound(host)?;
    let id = local
        .repository_id(root)
        .ok_or_else(|| invalid("Choose a registered repository"))?
        .to_owned();
    let (manifest, declaration) = observation::read_manifest(&root.join("dort.toml"))
        .map_err(|_| invalid("Cannot read the repository manifest. Run dort manifest check."))?;
    Ok(Scope {
        id,
        config: config.stable_parents(),
        manifest,
        declaration: declaration.stable_parents(),
    })
}

fn inbox(host: &HostContext, repo: &str) -> Result<PathBuf> {
    Ok(repository_state_path(host, repo)?.join("inbox"))
}

fn executable(path: &Path) -> Result<Entry> {
    Git::new(path.to_owned())?;
    let value = observation::inspect(path, false)?.stable_parents();
    if value.kind != Kind::Regular
        || value
            .fingerprint
            .as_ref()
            .is_none_or(|f| f.mode & 0o111 == 0)
    {
        return Err(invalid("Sync needs a regular Git executable"));
    }
    Ok(value)
}

#[derive(Serialize)]
pub struct FetchReview {
    pub remote: String,
    pub branch: String,
    pub source: String,
    pub repository: PathBuf,
}

impl FetchReview {
    pub fn human(&self) -> String {
        format!(
            "Check incoming for {:?}.\nRemote: {:?}\nBranch: {}\nSource: {:?}\nFetch into Dort's private inbox. No checkout, branch or Home changes.",
            self.repository, self.remote, self.branch, self.source
        )
    }
}

pub struct FetchPreview {
    host: HostContext,
    repository: PathBuf,
    id: String,
    git: Entry,
    config: Entry,
    endpoint: Endpoint,
    remote: Option<String>,
    branch: Option<String>,
}

pub struct FetchApproval(FetchPreview);

const FETCH_SEED: &str = "inbox-fetch-seed";

fn fetch_seed(state: &PrivateDir, key: &str, inbox: &PrivateDir, git: &Git) -> Option<CommitOid> {
    let value = state.read_bounded(FETCH_SEED, 130).ok()??;
    let (saved_key, commit) = value.strip_suffix('\n')?.split_once(' ')?;
    if saved_key != key {
        return None;
    }
    let commit = CommitOid::parse(commit).ok()?;
    cleanup::validate_fetch_seed(inbox, &commit).ok()?;
    git.verify_inbox(&inbox.path.join(commit.as_str()), &commit)
        .ok()?;
    Some(commit)
}

impl FetchPreview {
    pub fn prepare(
        host: &HostContext,
        repository: &Path,
        git: &Path,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<Self> {
        pin_journal::guard_pending(host)?;
        let scope = scope(host, repository)?;
        if pins::active(host, &scope.id)?.0.is_none() {
            return Err(invalid(
                "Pin a file in this repository before checking incoming",
            ));
        }
        let git_entry = executable(git)?;
        let endpoint = Git::new(git.to_owned())?.endpoint(host, repository, remote, branch)?;
        Ok(Self {
            host: host.clone(),
            repository: repository.to_owned(),
            id: scope.id,
            git: git_entry,
            config: scope.config,
            endpoint,
            remote: remote.map(str::to_owned),
            branch: branch.map(str::to_owned),
        })
    }

    pub fn review(&self) -> FetchReview {
        FetchReview {
            remote: self.endpoint.remote.clone(),
            branch: self.endpoint.branch.clone(),
            source: self.endpoint.source().to_owned(),
            repository: self.repository.clone(),
        }
    }

    pub fn approve(self) -> FetchApproval {
        FetchApproval(self)
    }
}

impl FetchApproval {
    pub fn execute(self) -> Result<Incoming> {
        let p = self.0;
        let _lock = WriterLock::acquire(&p.host)?;
        journal::ensure_writable(&p.host)?;
        let fresh = FetchPreview::prepare(
            &p.host,
            &p.repository,
            &p.git.path,
            p.remote.as_deref(),
            p.branch.as_deref(),
        )?;
        if p.endpoint != fresh.endpoint
            || p.id != fresh.id
            || p.git != fresh.git
            || p.config != fresh.config
        {
            return Err(invalid(
                "Git source or repository changed. Review the fetch again.",
            ));
        }
        let git = Git::new(p.git.path.clone())?;
        let root = inbox(&p.host, &p.id)?;
        let parent = PrivateDir::open(&root, true)?.expect("created inbox");
        let state = PrivateDir::open(root.parent().expect("inbox parent"), false)
            .ok()
            .flatten();
        let seed_record = state.as_ref().zip(p.endpoint.seed_key().ok());
        let seed = seed_record
            .as_ref()
            .and_then(|(state, key)| fetch_seed(state, key, &parent, &git));
        let stage = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .prefix(".fetch-")
            .tempdir_in(&root)
            .map_err(|e| io_error("stage Git fetch", &root, e))?;
        let oid = git.fetch_inbox(&p.host, stage.path(), &p.endpoint, seed.as_ref())?;
        if seed.as_ref() == Some(&oid) {
            git.verify_inbox(&root.join(oid.as_str()), &oid)?;
        } else {
            let source = observation::checked_parent(stage.path())?;
            match fs::renameat_with(
                &source.directory,
                &source.name,
                &parent.file,
                oid.as_str(),
                RenameFlags::NOREPLACE,
            ) {
                Ok(()) => parent.sync()?,
                Err(rustix::io::Errno::EXIST) => {
                    git.verify_inbox(&root.join(oid.as_str()), &oid)?
                }
                Err(e) => return Err(io_error("retain exact fetched commit", &root, e)),
            }
            if let Some((state, key)) = seed_record {
                let _ = state.replace(FETCH_SEED, &format!("{key} {oid}\n"));
            }
        }
        incoming(&p.host, &p.repository, &p.git.path, oid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Pin,
    Activate,
    Repair,
    SwitchToLive,
    RestoreVersion,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PathChange {
    Added,
    Changed,
    Removed,
}

#[derive(Serialize)]
pub struct ChangedPath {
    pub path: String,
    pub change: PathChange,
}

#[derive(Serialize, PartialEq, Eq)]
pub struct LinkChange {
    pub id: String,
    pub target: PathBuf,
    pub before: Option<PathBuf>,
    pub after: PathBuf,
    pub contents_or_mode_change: bool,
}

#[derive(Serialize)]
pub struct RestoredCopy {
    pub source: PathBuf,
    pub destination: PathBuf,
}

#[derive(Serialize)]
pub struct Review {
    pub action: Action,
    pub active: Option<CommitOid>,
    pub candidate: CommitOid,
    pub paths: Vec<ChangedPath>,
    pub live_links: Vec<PathBuf>,
    pub pinned_links: Vec<LinkChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_copy: Option<RestoredCopy>,
}

impl Review {
    pub fn human(&self) -> String {
        let title = match self.action {
            Action::Pin if self.pinned_links.len() > 1 => "Pin marked files",
            Action::Pin => "Pin version",
            Action::Activate => "Activate pinned version",
            Action::Repair => "Repair pin",
            Action::SwitchToLive if self.pinned_links.len() > 1 => "Switch marked files to live",
            Action::SwitchToLive => "Switch to live",
            Action::RestoreVersion => "Restore pinned version",
        };
        let mut lines = if self.action == Action::SwitchToLive {
            vec![format!("{title}\n\nPlanned effects")]
        } else {
            vec![format!(
                "{title}\nActive commit: {}\nExact commit: {}",
                self.active.as_ref().map_or("None", CommitOid::as_str),
                self.candidate
            )]
        };
        if self.action == Action::RestoreVersion {
            lines.push("Only the current pinned links change. Live links, the checkout, and the manifest stay unchanged.".into());
        }
        if self.action == Action::Pin {
            lines.push(
                "Pinning keeps a read-only copy. Choose Switch to live to use the checkout again."
                    .into(),
            );
        }
        if let Some(copy) = &self.restored_copy {
            lines.push(format!(
                "Restore saved copy of {:?} to:\n{:?}",
                copy.source, copy.destination
            ));
            if self.pinned_links.is_empty() {
                lines.push("The Home link stays unchanged.".into());
            }
        }
        lines.extend(
            self.paths
                .iter()
                .map(|p| format!("{:?} {:?}", p.change, p.path)),
        );
        lines.extend(
            self.live_links
                .iter()
                .map(|path| format!("Live link stays in the checkout: {path:?}")),
        );
        lines.extend(self.pinned_links.iter().map(|link| {
            format!(
                "{}: {:?}\n  From: {}\n  To: {:?}{}",
                link.id,
                link.target,
                link.before
                    .as_ref()
                    .map_or_else(|| "Missing link".into(), |path| format!("{path:?}")),
                link.after,
                if link.contents_or_mode_change {
                    " (content or mode changes)"
                } else if self.action == Action::SwitchToLive {
                    ""
                } else {
                    " (same pinned bytes and mode)"
                }
            )
        }));
        if self.action == Action::SwitchToLive {
            lines.push("\nFuture checkout edits appear immediately at this Home path. Other pins, retained files, and the checkout stay unchanged.".into());
        }
        lines.join("\n")
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Incoming {
    AlreadyCurrent {
        active: CommitOid,
    },
    Available {
        review: Box<Preview>,
    },
    NeedsAttention {
        active: CommitOid,
        candidate: CommitOid,
        reason: String,
    },
}

impl Incoming {
    pub fn human(&self) -> String {
        match self {
            Self::AlreadyCurrent { active } => format!("Already current\nActive commit: {active}"),
            Self::Available { review } => {
                format!("New version available\n{}", review.review().human())
            }
            Self::NeedsAttention {
                active,
                candidate,
                reason,
            } => format!(
                "Needs attention\nActive commit: {active}\nIncoming commit: {candidate}\n{reason}"
            ),
        }
    }
}

#[derive(Clone)]
enum Request {
    Pin(Vec<String>),
    Repair(String),
    SwitchToLive(Vec<String>),
    Activate(CommitOid),
    Restore(CommitOid),
}

#[derive(Serialize, PartialEq, Eq)]
struct Facts {
    config: Entry,
    git: Option<Entry>,
    git_config: Option<Entry>,
    manifest: Entry,
    record: Entry,
    watched: Vec<Entry>,
    history_checksums: Vec<String>,
    targets: Vec<(String, Entry)>,
    next: PinGroup,
    transition: pin_journal::Transition,
}

impl Facts {
    fn same(&self, other: &Self) -> bool {
        self.config == other.config
            && self.git == other.git
            && self.git_config == other.git_config
            && self.manifest == other.manifest
            && same_record(&self.record, &other.record)
            && self.watched == other.watched
            && self.history_checksums == other.history_checksums
            && self.targets == other.targets
            && self.next == other.next
            && self.transition == other.transition
    }
}

fn same_record(a: &observation::Entry, b: &observation::Entry) -> bool {
    a.path == b.path
        && a.kind == b.kind
        && a.fingerprint == b.fingerprint
        && a.link_target == b.link_target
        && a.sha256 == b.sha256
        && (a.kind == observation::Kind::Missing || a.parents == b.parents)
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Preview {
    report: Review,
    #[serde(skip)]
    host: HostContext,
    #[serde(skip)]
    repository: PathBuf,
    #[serde(skip)]
    repository_id: String,
    #[serde(skip)]
    git: Option<PathBuf>,
    #[serde(skip)]
    request: Request,
    #[serde(skip)]
    previous: Option<PinGroup>,
    #[serde(skip)]
    facts: Facts,
    #[serde(skip)]
    blobs: Vec<(Blob, Vec<u8>)>,
}

pub struct Approval(Preview);

#[derive(Serialize)]
pub struct Applied {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction_id: Option<String>,
    pub review: Review,
    #[serde(skip)]
    pub history: Vec<journal::Diagnosis>,
    #[serde(skip)]
    pub destinations: Vec<Entry>,
    #[serde(skip)]
    pub manifest: Entry,
    #[serde(skip)]
    pub local_config: Entry,
}

impl Preview {
    pub fn pin(host: &HostContext, repository: &Path, git: &Path, id: &str) -> Result<Self> {
        Self::pin_marked(host, repository, git, vec![id.into()])
    }

    pub fn pin_marked(
        host: &HostContext,
        repository: &Path,
        git: &Path,
        mut ids: Vec<String>,
    ) -> Result<Self> {
        ids.sort();
        ids.dedup();
        if ids.is_empty() || ids.len() > crate::batch::MAX_FILES {
            return Err(invalid("Mark between 1 and 32 files to pin"));
        }
        Self::prepare(host, repository, Some(git), Request::Pin(ids))?
            .ok_or_else(|| invalid("No files to pin"))
    }
    pub fn repair(host: &HostContext, repository: &Path, id: &str) -> Result<Self> {
        Self::repair_with_git(host, repository, None, id)
    }

    pub fn repair_with_git(
        host: &HostContext,
        repository: &Path,
        git: Option<&Path>,
        id: &str,
    ) -> Result<Self> {
        Self::prepare(host, repository, git, Request::Repair(id.into()))?
            .ok_or_else(|| invalid("No pin repair needed"))
    }
    pub fn switch_to_live(host: &HostContext, repository: &Path, id: &str) -> Result<Self> {
        Self::prepare(
            host,
            repository,
            None,
            Request::SwitchToLive(vec![id.into()]),
        )?
        .ok_or_else(|| invalid("Choose a pinned file"))
    }

    pub fn switch_to_live_marked(
        host: &HostContext,
        repository: &Path,
        mut ids: Vec<String>,
    ) -> Result<Self> {
        ids.sort();
        ids.dedup();
        if ids.is_empty() || ids.len() > crate::batch::MAX_FILES {
            return Err(invalid("Mark between 1 and 32 files to switch to live"));
        }
        Self::prepare(host, repository, None, Request::SwitchToLive(ids))?
            .ok_or_else(|| invalid("Choose a pinned file"))
    }
    pub fn restore_version(
        host: &HostContext,
        repository: &Path,
        commit: CommitOid,
    ) -> Result<Self> {
        Self::prepare(host, repository, None, Request::Restore(commit))?
            .ok_or_else(|| invalid("This pinned version is already active"))
    }
    pub fn review(&self) -> &Review {
        &self.report
    }
    pub fn approve(self) -> Approval {
        Approval(self)
    }

    fn prepare(
        host: &HostContext,
        repository: &Path,
        git: Option<&Path>,
        request: Request,
    ) -> Result<Option<Self>> {
        pin_journal::guard_pending(host)?;
        let scope = scope(host, repository)?;
        let inventory = Inventory::load(host)?;
        inventory.verify_manifest(host, repository, Some(&scope.id), &scope.manifest)?;
        let (previous, record) = pins::pin_record(host, &scope.id)?;
        let initial_git = match &request {
            Request::Pin(_) | Request::Activate(_) => git,
            _ => None,
        };
        let mut git_entry = initial_git.map(executable).transpose()?;
        let backend = initial_git
            .map(|path| Git::new(path.to_owned()))
            .transpose()?;
        let mut git_config = backend
            .as_ref()
            .map(|git| git.guard_sync_checkout(repository))
            .transpose()?;
        let mut watched = Vec::new();
        let mut history_checksums = Vec::new();
        let mut targets = Vec::new();
        let mut blobs = Vec::new();
        let mut paths = Vec::new();
        let mut live_links = Vec::new();
        let mut pinned_links = Vec::new();
        let mut restored_copy = None;
        let mut transition = pin_journal::Transition::KeepPinned;
        let action;
        let mut next;
        let protected = ProtectedPaths::load(host, Some(repository))?;
        let local = LocalConfig::load(host)?;
        match &request {
            Request::Pin(ids) => {
                action = Action::Pin;
                let git = backend.as_ref().expect("pin reads Git");
                let (commit, object_root) =
                    match previous.as_ref().filter(|group| !group.pins.is_empty()) {
                        Some(group) => {
                            let inbox = inbox(host, &scope.id)?.join(group.active.as_str());
                            if observation::inspect(&inbox, false)?.kind == Kind::Missing {
                                (group.active.clone(), repository.to_owned())
                            } else {
                                git.verify_inbox(&inbox, &group.active)?;
                                (group.active.clone(), inbox)
                            }
                        }
                        None => (git.sync_head(repository)?, repository.to_owned()),
                    };
                let tree = git.sync_tree(&object_root, &commit)?;
                next = PinGroup {
                    schema: 1,
                    active: commit,
                    pins: previous
                        .as_ref()
                        .map_or_else(BTreeMap::new, |group| group.pins.clone()),
                };
                for id in ids {
                    let check = || {
                        if next.pins.contains_key(id) {
                            return Err(invalid("The file is already pinned"));
                        }
                        let mapping = scope
                            .manifest
                            .files
                            .iter()
                            .find(|file| file.id == *id && file.mode == FileMode::Link)
                            .ok_or_else(|| invalid("Choose an installed live link"))?;
                        let source = mapping
                            .source_for(host.platform)
                            .ok_or_else(|| invalid("This file has no source on this host"))?;
                        let target = host.target_path(&mapping.target, Some(repository))?;
                        inventory.guard_target(&target)?;
                        for file in scope.manifest.files.iter().filter(|file| file.id != *id) {
                            let other = host.target_path(&file.target, Some(repository))?;
                            if pins::overlap(&target, &other) {
                                return Err(invalid(
                                    "Another file mapping overlaps this Home path",
                                ));
                            }
                        }
                        let live = repository.join(source);
                        let entry = target_entry(&target)?;
                        if !pins::owned_link(&entry, &live) {
                            return Err(invalid(
                                "Install the live link before pinning. Dort will not replace a different Home file.",
                            ));
                        }
                        if protected.pin_path(&live) || observation::sensitive_path(&live) {
                            return Err(invalid("Protected or sensitive files cannot be pinned"));
                        }
                        observation::checked_parent(&live)?;
                        let source_entry = observation::inspect(&live, true)?.stable_parents();
                        let (blob, bytes) = read_blob(git, &object_root, &tree, source, id)?;
                        if source_entry.sha256.as_ref() != Some(&blob.sha256)
                            || source_entry.sensitive
                            || source_entry.fingerprint.as_ref().is_none_or(|fp| {
                                (fp.mode & 0o100 != 0) != blob.executable || fp.mode & 0o7000 != 0
                            })
                        {
                            return Err(invalid(
                                "The live source differs from the pinned commit. Reconcile the source before pinning.",
                            ));
                        }
                        Ok((
                            Pin {
                                source: source.to_owned(),
                                target,
                                blob: blob.clone(),
                            },
                            blob,
                            bytes,
                            source_entry,
                            entry,
                        ))
                    };
                    let (pin, blob, bytes, source, target) =
                        check().map_err(|error| invalid(format!("{id}: {error}")))?;
                    next.pins.insert(id.clone(), pin);
                    blobs.push((blob, bytes));
                    watched.push(source);
                    targets.push((id.clone(), target));
                }
            }
            Request::Repair(id) => {
                action = Action::Repair;
                next = previous
                    .clone()
                    .ok_or_else(|| invalid("No pinned files in this repository"))?;
                let pin = next
                    .pins
                    .get(id)
                    .ok_or_else(|| invalid("Choose a pinned file"))?;
                pins::guard_target_scope(&pin.target, &local, &protected)?;
                let entry = target_entry(&pin.target)?;
                let path = next.retained(host, &scope.id, pin)?;
                let link_missing = entry.kind == Kind::Missing;
                if !link_missing && !pins::owned_link(&entry, &path) {
                    return Err(invalid(format!(
                        "Move the changed Home entry to a safe location, then retry.\n{:?}",
                        pin.target
                    )));
                }
                match pins::retained(&path, &pin.blob)? {
                    pins::Retained::Valid(retained) => {
                        if !link_missing {
                            return Ok(None);
                        }
                        watched.push(retained);
                    }
                    pins::Retained::Changed => return Err(pins::changed_retained(&path)),
                    pins::Retained::Missing(retained) => {
                        if protected.pin_path(&repository.join(&pin.source)) {
                            return Err(invalid(
                                "Protected sources cannot be restored as pinned files",
                            ));
                        }
                        let (program, config, bytes) = recover_blob(
                            host, repository, &scope.id, git, &next.active, pin, id,
                        )
                        .map_err(|error| {
                            invalid(format!(
                                "Cannot restore {:?} from pinned commit {}. {error}\nMake that exact commit available locally and retry, or restore the verified saved copy at:\n{path:?}",
                                pin.source, next.active
                            ))
                        })?;
                        git_entry = Some(program);
                        git_config = Some(config);
                        blobs.push((pin.blob.clone(), bytes));
                        restored_copy = Some(RestoredCopy {
                            source: pin.source.clone(),
                            destination: path,
                        });
                        watched.push(retained);
                    }
                }
                if link_missing {
                    targets.push((id.clone(), entry));
                } else {
                    watched.push(entry);
                }
            }
            Request::SwitchToLive(ids) => {
                action = Action::SwitchToLive;
                next = previous
                    .clone()
                    .ok_or_else(|| invalid("Choose a pinned file"))?;
                let mut sources = BTreeMap::new();
                for id in ids {
                    let pin = next
                        .pins
                        .remove(id)
                        .ok_or_else(|| invalid("Choose a pinned file"))?;
                    let entry = target_entry(&pin.target)?;
                    let retained = next.retained(host, &scope.id, &pin)?;
                    if !pins::owned_link(&entry, &retained) {
                        return Err(invalid(
                            "Restore the pinned Home link before switching to live. Dort will not replace a different Home entry.",
                        ));
                    }
                    let source =
                        pins::live_source(repository, &repository.join(&pin.source), &protected)?;
                    sources.insert(id.clone(), Box::new(source));
                    targets.push((id.clone(), entry));
                }
                transition = pin_journal::Transition::SwitchToLive { sources };
            }
            Request::Restore(candidate) => {
                action = Action::RestoreVersion;
                let current = previous
                    .as_ref()
                    .filter(|group| !group.pins.is_empty())
                    .ok_or_else(|| invalid("No pinned files to restore"))?;
                if &current.active == candidate {
                    return Ok(None);
                }
                let history =
                    pin_journal::completed_history(host, &scope.id, repository, candidate)?;
                let records: Vec<_> = history
                    .iter()
                    .filter(|record| &record.group.active == candidate)
                    .collect();
                let restored = restore_group(host, &scope.id, current, candidate, &records)?;
                next = restored.0;
                watched.extend(restored.1);
                history_checksums.extend(records.iter().map(|record| record.checksum.clone()));
                for (id, pin) in &next.pins {
                    targets.push((id.clone(), target_entry(&pin.target)?));
                }
            }
            Request::Activate(candidate) => {
                action = Action::Activate;
                let old = previous
                    .as_ref()
                    .filter(|group| !group.pins.is_empty())
                    .ok_or_else(|| invalid("Pin a file before checking incoming"))?;
                let git = backend.as_ref().expect("activation reads Git");
                let root = inbox(host, &scope.id)?.join(candidate.as_str());
                git.verify_inbox(&root, candidate)?;
                git.require_forward(&root, &old.active, candidate)?;
                let old_tree = git.sync_tree(&root, &old.active)?;
                let new_tree = git.sync_tree(&root, candidate)?;
                let mut changed = BTreeSet::new();
                for path in old_tree
                    .keys()
                    .chain(new_tree.keys())
                    .collect::<BTreeSet<_>>()
                {
                    let change = match (old_tree.get(path), new_tree.get(path)) {
                        (None, Some(_)) => PathChange::Added,
                        (Some(_), None) => PathChange::Removed,
                        (Some(a), Some(b)) if a != b => PathChange::Changed,
                        _ => continue,
                    };
                    changed.insert(Path::new(path));
                    paths.push(ChangedPath {
                        path: path.clone(),
                        change,
                    });
                }
                for mapping in scope.manifest.files.iter().filter(|mapping| {
                    mapping.mode == FileMode::Link && !old.pins.contains_key(&mapping.id)
                }) {
                    if let Some(source) = mapping.source_for(host.platform)
                        && changed.contains(source)
                    {
                        live_links.push(host.target_path(&mapping.target, Some(repository))?);
                    }
                }
                next = old.clone();
                next.active = candidate.clone();
                let mut size = 0;
                for (id, pin) in &mut next.pins {
                    let (blob, bytes) = read_blob(git, &root, &new_tree, &pin.source, id)?;
                    size += blob.size;
                    if size > 32 * 1024 * 1024 {
                        return Err(invalid("Pinned files exceed the total size limit"));
                    }
                    pin.blob = blob.clone();
                    blobs.push((blob, bytes));
                    targets.push((id.clone(), target_entry(&pin.target)?));
                }
            }
        }
        next.validate(host)?;
        for (_, entry) in &targets {
            pins::guard_target_scope(&entry.path, &local, &protected)?;
        }
        if let Some(old) = &previous {
            for (id, pin) in &old.pins {
                if matches!(&request, Request::Repair(_))
                    || matches!(&request, Request::SwitchToLive(selected) if !selected.contains(id))
                {
                    continue;
                }
                watched.extend(check_pin(host, &scope.id, old, id, pin)?);
            }
        }
        if action == Action::Activate
            && previous
                .as_ref()
                .is_some_and(|group| group.active == next.active)
        {
            return Ok(None);
        }
        for (id, entry) in &targets {
            let old = previous.as_ref().and_then(|group| group.pins.get(id));
            let (after, contents_or_mode_change) = match &transition {
                pin_journal::Transition::KeepPinned => {
                    let pin = &next.pins[id];
                    let after = next.retained(host, &scope.id, pin)?;
                    if !matches!(action, Action::Repair | Action::RestoreVersion)
                        && observation::inspect(&after, false)?.kind != Kind::Missing
                    {
                        watched.push(pins::retained_entry(&after, &pin.blob)?);
                    }
                    (
                        after,
                        old.is_some_and(|old| {
                            old.blob.sha256 != pin.blob.sha256
                                || old.blob.executable != pin.blob.executable
                        }),
                    )
                }
                pin_journal::Transition::SwitchToLive { sources } => {
                    let source = sources.get(id).expect("switch source for every marked pin");
                    let blob = &old.expect("switch requires an existing pin").blob;
                    let changed = source.sha256.as_ref() != Some(&blob.sha256)
                        || source
                            .fingerprint
                            .as_ref()
                            .is_some_and(|fp| (fp.mode & 0o100 != 0) != blob.executable);
                    (source.path.clone(), changed)
                }
            };
            pinned_links.push(LinkChange {
                id: id.clone(),
                target: entry.path.clone(),
                before: entry.link_target.clone(),
                after,
                contents_or_mode_change,
            });
        }
        let report = Review {
            action,
            active: previous
                .as_ref()
                .filter(|group| !group.pins.is_empty())
                .map(|g| g.active.clone()),
            candidate: next.active.clone(),
            paths,
            live_links,
            pinned_links,
            restored_copy,
        };
        Ok(Some(Self {
            report,
            host: host.clone(),
            repository: repository.to_owned(),
            repository_id: scope.id,
            git: git.map(Path::to_owned),
            request,
            previous,
            facts: Facts {
                config: scope.config,
                git: git_entry,
                git_config,
                manifest: scope.declaration,
                record,
                watched,
                history_checksums,
                targets,
                next,
                transition,
            },
            blobs,
        }))
    }
}

fn check_pin(
    host: &HostContext,
    repository_id: &str,
    group: &PinGroup,
    id: &str,
    pin: &Pin,
) -> Result<[Entry; 2]> {
    let path = group.retained(host, repository_id, pin)?;
    let retained = pins::retained_entry(&path, &pin.blob)?;
    let entry = target_entry(&pin.target)?;
    if !pins::owned_link(&entry, &path) {
        return Err(invalid(format!(
            "Pinned Home link {id} changed. Move unexpected entries aside and repair the link in Files."
        )));
    }
    Ok([retained, entry])
}

fn restore_group(
    host: &HostContext,
    repository_id: &str,
    current: &PinGroup,
    candidate: &CommitOid,
    records: &[&pin_journal::HistoricalPins],
) -> Result<(PinGroup, Vec<Entry>)> {
    if records.is_empty() {
        return Err(invalid("This commit has no completed pin history"));
    }
    let mut next = current.clone();
    next.active = candidate.clone();
    let mut retained = Vec::new();
    for (id, pin) in &mut next.pins {
        let historical = records
            .iter()
            .find_map(|record| {
                record
                    .group
                    .pins
                    .get(id)
                    .filter(|old| old.source == pin.source && old.target == pin.target)
            })
            .ok_or_else(|| {
                invalid(format!(
                    "No compatible retained source for pinned file {id}"
                ))
            })?;
        pin.blob = historical.blob.clone();
    }
    for (id, pin) in &next.pins {
        let path = next.retained(host, repository_id, pin)?;
        retained.push(pins::retained_entry(&path, &pin.blob).map_err(|_| {
            invalid(format!(
                "The saved copy for {id} is missing or changed. Choose another version."
            ))
        })?);
    }
    Ok((next, retained))
}

#[derive(Serialize)]
pub struct PreviousVersion {
    pub commit: CommitOid,
    pub copies_missing: bool,
}

#[derive(Serialize)]
pub struct Versions {
    pub active: Option<CommitOid>,
    pub previous: Vec<PreviousVersion>,
    pub next: Option<CommitOid>,
}

impl Versions {
    pub fn empty_message(&self) -> Option<&'static str> {
        if self.active.is_none() {
            Some("No pinned files to restore.")
        } else if self.previous.is_empty() {
            Some("No previous pinned versions.")
        } else {
            None
        }
    }

    pub fn human(&self) -> String {
        let mut lines = vec![format!(
            "Active commit: {}",
            self.active.as_ref().map_or("None", CommitOid::as_str)
        )];
        if let Some(message) = self.empty_message() {
            lines.push(message.into());
        }
        lines.extend(self.previous.iter().map(|version| {
            if version.copies_missing {
                format!("{} (saved files missing)", version.commit)
            } else {
                version.commit.to_string()
            }
        }));
        if let Some(next) = &self.next {
            lines.push(format!("Older versions: dort git versions --before {next}"));
        }
        lines.join("\n")
    }
}

pub fn versions(
    host: &HostContext,
    repository: &Path,
    before: Option<&CommitOid>,
) -> Result<Versions> {
    pin_journal::guard_pending(host)?;
    let scope = scope(host, repository)?;
    let (current, _) = pins::active(host, &scope.id)?;
    let active = current.map(|group| group.active);
    let (commits, next) =
        crate::recovery_index::pin_versions(host, &scope.id, active.as_ref(), before)?;
    let versions_root = pins::root(host, &scope.id)?.join("versions");
    Ok(Versions {
        active,
        previous: commits
            .into_iter()
            .map(|commit| PreviousVersion {
                copies_missing: observation::inspect(&versions_root.join(commit.as_str()), false)
                    .is_ok_and(|entry| entry.kind == Kind::Missing),
                commit,
            })
            .collect(),
        next,
    })
}

fn target_entry(path: &Path) -> Result<Entry> {
    let handle = observation::checked_parent(path)?;
    if handle.missing {
        return Err(invalid(
            "Create the missing Home parent folder before retrying",
        ));
    }
    Ok(observation::inspect(path, false)?.stable_parents())
}

fn read_blob(
    git: &Git,
    root: &Path,
    tree: &BTreeMap<String, TreeEntry>,
    source: &Path,
    id: &str,
) -> Result<(Blob, Vec<u8>)> {
    let entry = tree
        .get(source.to_str().unwrap_or_default())
        .ok_or_else(|| {
            invalid(format!(
                "Pinned source for {id} is missing from the exact commit"
            ))
        })?;
    if observation::sensitive_path(source) {
        return Err(invalid(
            "Sensitive sources cannot be retained as pinned files",
        ));
    }
    let bytes = git.sync_blob(root, entry)?;
    if observation::sensitive_content(&bytes) || bytes.len() as u64 > pins::MAX_BLOB {
        return Err(invalid(format!(
            "Pinned source for {id} looks sensitive or is too large"
        )));
    }
    let blob = Blob {
        oid: entry.oid.clone(),
        executable: entry.mode == "100755",
        size: bytes.len() as u64,
        sha256: journal::digest(&bytes),
    };
    Ok((blob, bytes))
}

fn recover_blob(
    host: &HostContext,
    repository: &Path,
    repository_id: &str,
    git: Option<&Path>,
    commit: &CommitOid,
    pin: &Pin,
    id: &str,
) -> Result<(Entry, Entry, Vec<u8>)> {
    let path = git.ok_or_else(|| invalid("Git is required to restore a missing saved copy."))?;
    let program = executable(path)?;
    let git = Git::new(path.to_owned())?;
    let config = git.guard_sync_checkout(repository)?;
    let read = |root: &Path| -> Result<Vec<u8>> {
        let tree = git.sync_tree(root, commit)?;
        let (blob, bytes) = read_blob(&git, root, &tree, &pin.source, id)?;
        if blob != pin.blob {
            return Err(invalid("The exact Git file does not match the pin."));
        }
        Ok(bytes)
    };
    let bytes = match read(repository) {
        Ok(bytes) => bytes,
        Err(error) => {
            let inbox = inbox(host, repository_id)?.join(commit.as_str());
            if observation::inspect(&inbox, false)?.kind == Kind::Missing {
                return Err(error);
            }
            git.verify_inbox(&inbox, commit)?;
            read(&inbox)?
        }
    };
    Ok((program, config, bytes))
}

pub fn incoming(
    host: &HostContext,
    repository: &Path,
    git: &Path,
    candidate: CommitOid,
) -> Result<Incoming> {
    let scope = scope(host, repository)?;
    let active = pins::active(host, &scope.id)?
        .0
        .ok_or_else(|| invalid("Pin a file before checking incoming"))?
        .active;
    Ok(
        match Preview::prepare(
            host,
            repository,
            Some(git),
            Request::Activate(candidate.clone()),
        ) {
            Ok(Some(review)) => Incoming::Available {
                review: Box::new(review),
            },
            Ok(None) => Incoming::AlreadyCurrent { active },
            Err(error) => Incoming::NeedsAttention {
                active,
                candidate,
                reason: error.to_string(),
            },
        },
    )
}

impl Approval {
    pub fn execute(self) -> Result<Applied> {
        self.execute_with_observer(|_| Ok(()))
    }

    pub fn execute_with_observer(
        self,
        observer: impl FnMut(&Event) -> Result<()>,
    ) -> Result<Applied> {
        let p = self.0;
        let lock = WriterLock::acquire(&p.host)?;
        let mut history = journal::writable_history(&p.host)?;
        let fresh = Preview::prepare(&p.host, &p.repository, p.git.as_deref(), p.request)
            .map_err(|error| invalid(format!("Pin review is stale. Review again. {error}")))?
            .ok_or_else(|| invalid("Pin review is stale. Review again."))?;
        if !p.facts.same(&fresh.facts)
            || fresh.repository_id != p.repository_id
            || journal::encode(&fresh.report)? != journal::encode(&p.report)?
        {
            return Err(invalid("Pin review is stale. Review again."));
        }
        let receipt = fresh.apply(&lock, observer)?;
        let (transaction_id, destinations) = if let Some(receipt) = receipt {
            journal::record_completed(
                &mut history,
                p.repository_id,
                &receipt.transaction_id,
                pin_journal::SCHEMA,
                2,
            );
            (Some(receipt.transaction_id), receipt.links)
        } else {
            (None, Vec::new())
        };
        Ok(Applied {
            transaction_id,
            review: p.report,
            destinations,
            history,
            manifest: p.facts.manifest,
            local_config: p.facts.config,
        })
    }
}
impl Preview {
    fn apply(
        self,
        lock: &WriterLock,
        observer: impl FnMut(&Event) -> Result<()>,
    ) -> Result<Option<pin_journal::Applied>> {
        lock.check_context(&self.host)?;
        let mut retained = Vec::new();
        for (blob, bytes) in self.blobs {
            let pin = self
                .facts
                .next
                .pins
                .values()
                .find(|pin| pin.blob == blob)
                .expect("blob belongs to a pin");
            let path = self
                .facts
                .next
                .retained(&self.host, &self.repository_id, pin)?;
            retained.push((path, blob, bytes));
        }
        let mut prepare_retained_files = || -> Result<()> {
            for (path, blob, bytes) in retained.drain(..) {
                retain(&path, &blob, &bytes)?;
            }
            Ok(())
        };
        if self.report.restored_copy.is_some() {
            prepare_retained_files()?;
            crate::history::effect();
            if self.facts.targets.is_empty() {
                return Ok(None);
            }
        }
        pin_journal::execute(
            &self.host,
            pin_journal::Change {
                repository_id: self.repository_id,
                repository: self.repository,
                manifest: self.facts.manifest,
                active: self.facts.record,
                previous: self.previous,
                next: self.facts.next,
                transition: self.facts.transition,
                targets: self.facts.targets,
            },
            prepare_retained_files,
            observer,
        )
        .map(Some)
    }
}

fn retain(path: &Path, blob: &Blob, bytes: &[u8]) -> Result<()> {
    if observation::inspect(path, false)?.kind != Kind::Missing {
        return pins::retained_entry(path, blob).map(|_| ());
    }
    let directory =
        PrivateDir::open(path.parent().unwrap(), true)?.expect("created retained directory");
    let name = path.file_name().unwrap();
    let stage = format!(".retain-{}", crate::adoption::transaction_id());
    directory.create(&stage, bytes)?;
    let file = fs::openat(
        &directory.file,
        stage.as_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| io_error("open retained file stage", path, e))?;
    fs::fchmod(
        &file,
        Mode::from_bits_truncate(if blob.executable { 0o500 } else { 0o400 }),
    )
    .map_err(|e| io_error("set retained file permissions", path, e))?;
    std::fs::File::from(file)
        .sync_all()
        .map_err(|e| io_error("sync retained file", path, e))?;
    fs::renameat_with(
        &directory.file,
        stage.as_str(),
        &directory.file,
        name,
        RenameFlags::NOREPLACE,
    )
    .map_err(|e| io_error("publish retained file", path, e))?;
    directory.sync()?;
    pins::retained_entry(path, blob)?;
    Ok(())
}

#[derive(Serialize)]
pub struct PinStatus {
    pub id: String,
    pub target: PathBuf,
    pub active: CommitOid,
    pub problem: Option<String>,
}

pub fn status(host: &HostContext, repository: &Path) -> Result<Vec<PinStatus>> {
    status_for(host, repository, |_| true)
}

pub fn status_for(
    host: &HostContext,
    repository: &Path,
    include: impl Fn(&str) -> bool,
) -> Result<Vec<PinStatus>> {
    pin_journal::guard_pending(host)?;
    let local = LocalConfig::load(host)?;
    let Some(id) = local.repository_id(repository) else {
        return Ok(vec![]);
    };
    let Some(group) = pins::active(host, id)?.0 else {
        return Ok(vec![]);
    };
    let manifest = observation::read_manifest(&repository.join("dort.toml"))
        .ok()
        .map(|(manifest, _)| manifest);
    group
        .pins
        .iter()
        .filter(|(file, _)| include(file))
        .map(|(file, pin)| {
            let result = (|| {
                if !manifest.as_ref().is_some_and(|manifest| {
                    manifest.files.iter().any(|mapping| {
                        mapping.id == *file && pin.matches(host, repository, mapping)
                    })
                }) {
                    return Err(invalid("Pin no longer matches its file mapping"));
                }
                let path = group.retained(host, id, pin)?;
                pins::retained_entry(&path, &pin.blob)?;
                if !pins::owned_link(&target_entry(&pin.target)?, &path) {
                    return Err(invalid(format!(
                        "Pinned Home link needs repair. {}",
                        pins::REPAIR_PIN
                    )));
                }
                Ok(())
            })();
            Ok(PinStatus {
                id: file.clone(),
                target: pin.target.clone(),
                active: group.active.clone(),
                problem: result.err().map(|e: Error| e.to_string()),
            })
        })
        .collect()
}
