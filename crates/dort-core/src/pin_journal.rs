use crate::{
    Result,
    adoption::{self, Boundary, Event},
    context::HostContext,
    error::io_error,
    journal::{self, Diagnosis, Phase},
    local::LocalConfig,
    observation::{self, Entry, Kind},
    pin_index::{self, Index},
    pins::{self, PinGroup, invalid},
    secrets::protection::ProtectedPaths,
    state::PrivateDir,
};
use rustix::fs::{self, RenameFlags};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub(crate) const SCHEMA: u32 = 9;
const INTENT: &str = "pin-intent.json";
const COMPLETED: &str = "completed";
const REVERSING: &str = "rolling-back";
const RESTORED: &str = "rolled-back";
const RECORD_FILES: &[&str] = &[INTENT, COMPLETED, REVERSING, RESTORED];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: u32,
    sha256: String,
    payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    repository_id: String,
    repository: PathBuf,
    transaction_id: String,
    manifest: Entry,
    previous: Option<PinGroup>,
    next: PinGroup,
    #[serde(default, skip_serializing_if = "Transition::is_keep_pinned")]
    transition: Transition,
    steps: Vec<Step>,
}

#[derive(Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Transition {
    #[default]
    KeepPinned,
    SwitchToLive {
        sources: std::collections::BTreeMap<String, Box<Entry>>,
    },
}

impl Transition {
    fn is_keep_pinned(&self) -> bool {
        matches!(self, Self::KeepPinned)
    }

    pub(super) fn recheck_source(&self, host: &HostContext, repository: &Path) -> Result<()> {
        if let Self::SwitchToLive { sources } = self {
            let protected = ProtectedPaths::load(host, Some(repository))?;
            for source in sources.values() {
                if pins::live_source(repository, &source.path, &protected)
                    .as_ref()
                    .ok()
                    != Some(source.as_ref())
                {
                    return Err(invalid("The checkout source changed. Review again."));
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    id: Option<String>,
    before: Entry,
    stage: Entry,
}

pub(crate) struct Change {
    pub repository_id: String,
    pub repository: PathBuf,
    pub manifest: Entry,
    pub active: Entry,
    pub previous: Option<PinGroup>,
    pub next: PinGroup,
    pub transition: Transition,
    pub targets: Vec<(String, Entry)>,
}

fn stage_name(index: usize) -> String {
    format!("op-{index:04}")
}

fn owned_directory(path: &Path) -> Result<PrivateDir> {
    PrivateDir::open(path, false)?.ok_or_else(|| invalid("Missing private pin operation folder"))
}

pub(crate) fn observe(path: &Path, record_file: bool) -> Result<Entry> {
    let mut entry = observation::inspect(path, false)?.stable_parents();
    if record_file && entry.kind == Kind::Regular {
        let dir = owned_directory(path.parent().unwrap())?;
        let bytes = journal::read_bytes(&dir, path.file_name().unwrap().to_str().unwrap())?;
        if entry != observation::inspect(path, false)?.stable_parents() {
            return Err(invalid("Pin record changed during review"));
        }
        entry.sha256 = Some(journal::digest(&bytes));
    }
    Ok(entry)
}

pub(crate) fn is_pin(directory: &PrivateDir) -> bool {
    !matches!(
        fs::statat(&directory.file, INTENT, fs::AtFlags::SYMLINK_NOFOLLOW),
        Err(rustix::io::Errno::NOENT)
    )
}

fn marker(directory: &PrivateDir, name: &str, digest: &str) -> Result<bool> {
    if observation::inspect(&directory.path.join(name), false)?.kind == Kind::Missing {
        return Ok(false);
    }
    if journal::read_bytes(directory, name)? != digest.as_bytes() {
        return Err(invalid("Pin operation checkpoint checksum mismatch"));
    }
    Ok(true)
}

fn load(
    directory: &PrivateDir,
    repository_id: &str,
    transaction_id: &str,
) -> Result<(Record, String, Phase)> {
    let bytes = journal::read_bytes(directory, INTENT)?;
    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid pin operation record"))?;
    if envelope.schema != SCHEMA || journal::digest(envelope.payload.as_bytes()) != envelope.sha256
    {
        return Err(invalid("Invalid pin operation checksum"));
    }
    let record: Record = serde_json::from_str(&envelope.payload)
        .map_err(|_| invalid("Invalid pin operation record"))?;
    if record.repository_id != repository_id
        || record.transaction_id != transaction_id
        || !(2..=pins::MAX_PINS + 1).contains(&record.steps.len())
    {
        return Err(invalid("Pin operation scope does not match its record"));
    }
    let digest = envelope.sha256;
    let phase = match (
        marker(directory, COMPLETED, &digest)?,
        marker(directory, REVERSING, &digest)?,
        marker(directory, RESTORED, &digest)?,
    ) {
        (true, false, false) => Phase::Completed,
        (false, true, true) => Phase::RolledBack,
        (false, true, false) => Phase::RollingBack,
        (false, false, false) => Phase::Running,
        _ => return Err(invalid("Conflicting pin operation checkpoints")),
    };
    Ok((record, digest, phase))
}

pub(crate) fn diagnose(
    directory: &PrivateDir,
    repository_id: &str,
    transaction_id: &str,
) -> Diagnosis {
    let result = load(directory, repository_id, transaction_id);
    Diagnosis {
        repository_id: repository_id.into(),
        transaction_id: transaction_id.into(),
        phase: result.as_ref().ok().map(|(_, _, phase)| *phase),
        journal_schema: Some(SCHEMA),
        valid_checkpoints: result.as_ref().map_or(0, |(_, _, phase)| match phase {
            Phase::Running => 1,
            Phase::RolledBack => 3,
            _ => 2,
        }),
        summary: result
            .as_ref()
            .ok()
            .map(|(r, _, _)| crate::recovery::Summary {
                updated: directory.file.metadata().and_then(|m| m.modified()).ok(),
                operation: crate::recovery::Operation::Pin {
                    live: !r.transition.is_keep_pinned(),
                },
                repository: r.repository.clone(),
                targets: r
                    .steps
                    .iter()
                    .map(|step| step.before.path.clone())
                    .collect(),
            }),
        actions: Default::default(),
        problem: result.err().map(|err| err.to_string()),
    }
}

pub(crate) struct LiveSwitch {
    pub id: String,
    pub after: Entry,
    pub source: PathBuf,
}

pub(crate) fn switched_links(
    host: &HostContext,
    repository_id: &str,
    repository: &Path,
    transaction_id: &str,
) -> Result<Vec<LiveSwitch>> {
    if !journal::valid_id(transaction_id) {
        return Ok(Vec::new());
    }
    let directory =
        owned_directory(&journal::transactions(host, repository_id)?.join(transaction_id))?;
    let (record, _, phase) = load(&directory, repository_id, transaction_id)?;
    if phase != Phase::Completed || record.repository != repository {
        return Ok(Vec::new());
    }
    validate_record(host, &directory, &record)?;
    let Transition::SwitchToLive { sources } = &record.transition else {
        return Ok(Vec::new());
    };
    let links = record
        .steps
        .iter()
        .filter_map(|step| {
            let id = step.id.clone()?;
            let source = sources.get(&id)?;
            let after = Entry {
                path: step.before.path.clone(),
                parents: step.before.parents.clone(),
                ..step.stage.clone()
            };
            Some(LiveSwitch {
                id,
                after,
                source: source.path.clone(),
            })
        })
        .collect();
    Ok(links)
}

pub(crate) fn terminal_marker(rolled_back: bool) -> &'static str {
    if rolled_back { RESTORED } else { COMPLETED }
}

pub(crate) fn completion_exists(host: &HostContext, id: &str, tx: &str) -> Result<bool> {
    let marker = journal::transactions(host, id)?.join(tx).join(COMPLETED);
    Ok(observation::inspect(&marker, false)?.kind != Kind::Missing)
}

fn validate_record(host: &HostContext, directory: &PrivateDir, r: &Record) -> Result<()> {
    for group in std::iter::once(&r.next).chain(r.previous.as_ref()) {
        group.validate(host)?;
        if group
            .pins
            .values()
            .any(|pin| pins::overlap(&pin.target, &r.repository))
        {
            return Err(invalid("Pin operation targets its repository"));
        }
    }
    if r.manifest.path != r.repository.join("dort.toml")
        || r.manifest.kind != Kind::Regular
        || !r.manifest.sha256.as_deref().is_some_and(journal::valid_id)
    {
        return Err(invalid("Invalid pin operation manifest"));
    }
    let group_path = pins::active_path(host, &r.repository_id)?;
    let digest =
        |group: &PinGroup| journal::encode(group).map(|text| journal::digest(text.as_bytes()));
    let mut seen = std::collections::BTreeSet::new();
    for (index, step) in r.steps.iter().enumerate() {
        if step.stage.path != directory.path.join(stage_name(index)) {
            return Err(invalid("Invalid pin operation staging path"));
        }
        if index == r.steps.len() - 1 {
            if step.id.is_some()
                || step.before.path != group_path
                || step.stage.kind != Kind::Regular
                || step.stage.fingerprint.is_none()
                || step.stage.sha256 != Some(digest(&r.next)?)
                || match &r.previous {
                    Some(group) => {
                        step.before.kind != Kind::Regular
                            || step.before.sha256 != Some(digest(group)?)
                    }
                    None => step.before.kind != Kind::Missing,
                }
            {
                return Err(invalid("Invalid pin operation record replacement"));
            }
            continue;
        }
        let id = step
            .id
            .as_ref()
            .filter(|id| seen.insert(*id))
            .ok_or_else(|| invalid("Duplicate pin operation target"))?;
        let (group, live_source) = match &r.transition {
            Transition::KeepPinned => (&r.next, None),
            Transition::SwitchToLive { sources } => (
                r.previous
                    .as_ref()
                    .ok_or_else(|| invalid("Missing prior pin group"))?,
                Some(
                    sources
                        .get(id)
                        .ok_or_else(|| invalid("Invalid switch to live operation"))?,
                ),
            ),
        };
        let pin = group
            .pins
            .get(id)
            .ok_or_else(|| invalid("Unbound pin operation target"))?;
        let retained = group.retained(host, &r.repository_id, pin)?;
        let after = live_source.map_or(retained.as_path(), |source| source.path.as_path());
        if step.before.path != pin.target || !pins::owned_link(&step.stage, after) {
            return Err(invalid("Invalid pin operation link replacement"));
        }
        if let Some(source) = live_source {
            if !pins::owned_link(&step.before, &retained)
                || source.path != r.repository.join(&pin.source)
                || !pins::is_live_source(source)
            {
                return Err(invalid("Invalid switch to live operation"));
            }
            continue;
        }
        if let Some((group, old)) = r
            .previous
            .as_ref()
            .and_then(|group| Some((group, group.pins.get(id)?)))
        {
            let retained = group.retained(host, &r.repository_id, old)?;
            if old.source != pin.source || old.target != pin.target {
                return Err(invalid("Pin operation does not bind the old link"));
            }
            if step.before.kind != Kind::Missing && !pins::owned_link(&step.before, &retained) {
                return Err(invalid("Pin operation does not bind the old link"));
            }
        } else if !pins::owned_link(&step.before, &r.repository.join(&pin.source)) {
            return Err(invalid(
                "Pin operation does not bind the original live link",
            ));
        }
    }
    if let Transition::SwitchToLive { sources } = &r.transition {
        let previous = r
            .previous
            .as_ref()
            .ok_or_else(|| invalid("Missing prior pin group"))?;
        let mut expected = previous.clone();
        for id in &seen {
            expected
                .pins
                .remove(*id)
                .ok_or_else(|| invalid("Invalid switch to live operation"))?;
        }
        if r.next != expected
            || sources.len() != seen.len()
            || !seen.iter().all(|id| sources.contains_key(*id))
        {
            return Err(invalid("Invalid switch to live operation"));
        }
        return Ok(());
    }
    if !r.transition.is_keep_pinned() {
        return Ok(());
    }
    match &r.previous {
        None if r.next.pins.len() == seen.len() => {}
        Some(old) if old.pins.is_empty() && r.next.pins.len() == seen.len() => {}
        Some(old)
            if old.active != r.next.active
                && old.pins.len() == r.next.pins.len()
                && seen.len() == r.next.pins.len()
                && old.pins.keys().eq(r.next.pins.keys())
                && r.steps[..r.steps.len() - 1]
                    .iter()
                    .all(|step| step.before.kind == Kind::Symlink) => {}
        Some(old)
            if old == &r.next && seen.len() == 1 && r.steps[0].before.kind == Kind::Missing => {}
        Some(old)
            if old.active == r.next.active
                && old.pins.len() + seen.len() == r.next.pins.len()
                && seen.iter().all(|id| !old.pins.contains_key(*id))
                && old
                    .pins
                    .iter()
                    .all(|(id, pin)| r.next.pins.get(id) == Some(pin)) => {}
        _ => {
            return Err(invalid(
                "Pin operation does not match an enrollment, activation or repair",
            ));
        }
    }
    Ok(())
}

fn validate_scope(host: &HostContext, directory: &PrivateDir, r: &Record) -> Result<()> {
    journal::registered_root(host, &r.repository_id, &r.repository)?;
    validate_record(host, directory, r)?;
    let manifest_changed =
        || invalid("Restore the reviewed manifest before recovering this pin change");
    let (manifest, entry) = observation::read_manifest(&r.repository.join("dort.toml"))
        .map_err(|_| manifest_changed())?;
    if entry.sha256 != r.manifest.sha256
        || !observation::same_parent_identity_and_access(&entry.parents, &r.manifest.parents)
    {
        return Err(manifest_changed());
    }
    let local = LocalConfig::load(host)?;
    let protected = ProtectedPaths::load(host, Some(&r.repository))?;
    for step in &r.steps {
        let Some(id) = &step.id else { continue };
        let old = r
            .previous
            .as_ref()
            .and_then(|group| group.pins.get(id).map(|pin| (group, pin)));
        let pin = if r.transition.is_keep_pinned() {
            &r.next.pins[id]
        } else {
            old.expect("validated switch requires an existing pin").1
        };
        if !manifest
            .files
            .iter()
            .any(|file| file.id == *id && pin.matches(host, &r.repository, file))
        {
            return Err(invalid(
                "Pin operation no longer matches its reviewed mapping",
            ));
        }
        pins::guard_target_scope(&pin.target, &local, &protected)?;
        if let Some((group, pin)) = old
            && step.before.kind != Kind::Missing
        {
            pins::retained_entry(&group.retained(host, &r.repository_id, pin)?, &pin.blob)?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(crate) struct HistoricalPins {
    pub group: PinGroup,
    pub checksum: String,
    pub phase: Phase,
}

#[derive(Serialize, Deserialize)]
struct IndexedPin<T> {
    phase: Phase,
    history: Option<T>,
}

#[derive(Serialize, Deserialize)]
struct HistoryRecord {
    repository: PathBuf,
    modified: (i64, i64),
    pins: HistoricalPins,
}

pub(crate) fn historical_commit(
    host: &HostContext,
    id: &str,
    tx: &str,
) -> Result<Option<pins::CommitOid>> {
    let dir = owned_directory(&journal::transactions(host, id)?.join(tx))?;
    let (record, _, _) = load(&dir, id, tx)?;
    Ok((!record.next.pins.is_empty()).then_some(record.next.active))
}

pub(crate) fn completed_history(
    host: &HostContext,
    id: &str,
    repository: &Path,
    commit: &pins::CommitOid,
) -> Result<Vec<HistoricalPins>> {
    indexed_history(host, id, repository, false, Some(commit))
}

pub(crate) fn history(
    host: &HostContext,
    id: &str,
    repository: &Path,
    include_rolled_back: bool,
) -> Result<Vec<HistoricalPins>> {
    indexed_history(host, id, repository, include_rolled_back, None)
}

fn indexed_history(
    host: &HostContext,
    id: &str,
    repository: &Path,
    include_rolled_back: bool,
    commit: Option<&pins::CommitOid>,
) -> Result<Vec<HistoricalPins>> {
    let path = journal::transactions(host, id)?;
    let Some(root) = PrivateDir::open(&path, false)? else {
        return Ok(vec![]);
    };
    journal::registered_root(host, id, repository)?;
    let mut index = Index::open(host);
    let mut records = Vec::new();
    for id_from_index in crate::recovery_index::operation_ids(host, id, SCHEMA, commit)? {
        let txid = id_from_index.as_str();
        if !journal::valid_id(txid) {
            return Err(invalid("Invalid pin operation folder. Open Recovery."));
        }
        let Some(directory) = PrivateDir::open(&root.path.join(txid), false)? else {
            continue;
        };
        let key = pin_index::Record::Pin(id, txid);
        let fingerprint = pin_index::fingerprints(&directory, RECORD_FILES);
        if let Some(cached) = fingerprint
            .as_deref()
            .and_then(|fp| index.get::<IndexedPin<HistoryRecord>>(key, fp))
            .and_then(|cached| cached.history)
            && cached.repository == repository
            && cached.pins.phase.terminal()
            && journal::valid_id(&cached.pins.checksum)
            && cached.pins.group.validate(host).is_ok()
        {
            if cached.pins.phase == Phase::Completed || include_rolled_back {
                records.push((cached.modified, txid.into(), cached.pins));
            }
            continue;
        }
        let (record, checksum, phase) = load(&directory, id, txid)?;
        if !(phase == Phase::Completed || (include_rolled_back && phase == Phase::RolledBack)) {
            continue;
        }
        if record.repository != repository {
            return Err(invalid(
                "Pin operation belongs to a different repository root",
            ));
        }
        validate_record(host, &directory, &record)?;
        if !record.next.pins.is_empty() {
            let staged_record = &record.steps.last().expect("validated record step").stage;
            let modified = staged_record
                .fingerprint
                .as_ref()
                .expect("validated record metadata")
                .modified;
            let verified = HistoryRecord {
                repository: record.repository,
                modified,
                pins: HistoricalPins {
                    group: record.next,
                    checksum,
                    phase,
                },
            };
            if let Some(fingerprint) = fingerprint.as_deref() {
                let cached = IndexedPin {
                    phase,
                    history: Some(&verified),
                };
                index.remember(key, &directory, RECORD_FILES, fingerprint, &cached);
            }
            records.push((modified, record.transaction_id, verified.pins));
        }
    }
    index.flush();
    records.sort_unstable_by(|a, b| (&b.0, &b.1).cmp(&(&a.0, &a.1)));
    Ok(records.into_iter().map(|(_, _, record)| record).collect())
}

fn moved(expected: &Entry, actual: &Entry) -> bool {
    adoption::same(expected, actual, false)
}

fn applied_entry(directory: &PrivateDir, step: &Step, index: usize) -> Result<Option<Entry>> {
    let record_file = step.id.is_none();
    let live = observe(&step.before.path, record_file)?;
    let stage = observe(&directory.path.join(stage_name(index)), record_file)?;
    if !observation::same_parent_identity_and_access(&step.before.parents, &live.parents)
        || !observation::same_parent_identity_and_access(&step.stage.parents, &stage.parents)
    {
        return Err(invalid(format!(
            "Folder changed for {:?}. Restore the reviewed folders before retrying.",
            live.path
        )));
    }
    if moved(&step.before, &live) && moved(&step.stage, &stage) {
        return Ok(None);
    }
    if moved(&step.stage, &live) && moved(&step.before, &stage) {
        return Ok(Some(live));
    }
    Err(invalid(format!(
        "File changed at {:?}. Dort will not replace it.",
        live.path
    )))
}

fn applied_prefix(directory: &PrivateDir, record: &Record) -> Result<usize> {
    let mut count = 0;
    for (index, step) in record.steps.iter().enumerate() {
        if applied_entry(directory, step, index)?.is_some() {
            if count != index {
                return Err(invalid("Pin operation is not in a recoverable order"));
            }
            count += 1;
        }
    }
    Ok(count)
}

fn exchange(directory: &PrivateDir, step: &Step, index: usize, undo: bool) -> Result<()> {
    let live = observation::checked_parent(&step.before.path)?;
    let staged = observation::checked_parent(&directory.path.join(stage_name(index)))?;
    if live.missing
        || staged.missing
        || !observation::same_parent_identity_and_access(&live.parents, &step.before.parents)
        || !observation::same_parent_identity_and_access(&staged.parents, &step.stage.parents)
        || applied_entry(directory, step, index)?.is_some() != undo
    {
        return Err(invalid("Pin operation placement changed. Review again."));
    }
    let flags = if step.before.kind == Kind::Missing {
        RenameFlags::NOREPLACE
    } else {
        RenameFlags::EXCHANGE
    };
    exchange_entries(
        directory,
        &step.before.path,
        &live,
        &staged,
        flags,
        undo && step.before.kind == Kind::Missing,
    )?;
    if applied_entry(directory, step, index)?.is_some() == undo {
        return Err(invalid("Pin operation did not reach its reviewed state"));
    }
    Ok(())
}

pub(crate) fn exchange_entries(
    directory: &PrivateDir,
    path: &Path,
    live: &observation::ParentHandle,
    staged: &observation::ParentHandle,
    flags: RenameFlags,
    withdraw: bool,
) -> Result<()> {
    let (from, to) = if withdraw {
        (live, staged)
    } else {
        (staged, live)
    };
    fs::renameat_with(&from.directory, &from.name, &to.directory, &to.name, flags)
        .map_err(|e| io_error("exchange link or record", path, e))?;
    live.directory
        .sync_all()
        .map_err(|e| io_error("sync target folder", path, e))?;
    directory.sync()
}

fn check_after_sources(host: &HostContext, record: &Record) -> Result<()> {
    match &record.transition {
        Transition::KeepPinned => {
            for id in record.steps.iter().filter_map(|step| step.id.as_ref()) {
                let pin = &record.next.pins[id];
                let path = record.next.retained(host, &record.repository_id, pin)?;
                pins::retained_entry(&path, &pin.blob)?;
            }
            Ok(())
        }
        Transition::SwitchToLive { .. } => {
            record.transition.recheck_source(host, &record.repository)
        }
    }
}

pub(crate) struct Applied {
    pub transaction_id: String,
    pub links: Vec<Entry>,
    pub active: Entry,
}

pub(crate) fn execute(
    host: &HostContext,
    change: Change,
    prepare_retained_files: impl FnOnce() -> Result<()>,
    mut observer: impl FnMut(&Event) -> Result<()>,
) -> Result<Applied> {
    let Change {
        repository_id,
        repository,
        manifest,
        active: reviewed_record,
        previous,
        next,
        transition,
        targets,
    } = change;
    let txid = adoption::transaction_id();
    let journal_root = journal::transactions(host, &repository_id)?;
    let parent = PrivateDir::open(&journal_root, true)?.expect("created transactions folder");
    let pin_root = pins::root(host, &repository_id)?;
    PrivateDir::open(&pin_root, true)?;
    let temporary = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix(".prepare-")
        .tempdir_in(&pin_root)
        .map_err(|e| io_error("stage pin operation", &pin_root, e))?;
    let staging = owned_directory(temporary.path())?;
    let path = parent.path.join(&txid);
    let mut parents = observation::checked_parent(&path.join(INTENT))?.parents;
    if parents.last().is_none_or(|p| p.path != parent.path) {
        return Err(invalid("Could not prepare pin operation parents"));
    }
    let stage_folder = observation::inspect(temporary.path(), false)?
        .fingerprint
        .expect("prepared folder");
    parents.push(observation::Parent {
        path: path.clone(),
        fingerprint: stage_folder,
    });
    observation::stabilize_parents(&mut parents);
    let device = parents.last().unwrap().fingerprint.device;
    let active = observe(&pins::active_path(host, &repository_id)?, true)?;
    if !adoption::same(&reviewed_record, &active, true)
        || !active.parents.starts_with(&reviewed_record.parents)
    {
        return Err(invalid("The pin record changed. Review again."));
    }
    let group_text = journal::encode(&next)?;
    let mut steps = Vec::new();
    for (index, (id, before)) in targets
        .into_iter()
        .map(|(id, entry)| (Some(id), entry))
        .chain([(None, active)])
        .enumerate()
    {
        let handle = observation::checked_parent(&before.path)?;
        if handle.missing
            || handle
                .parents
                .last()
                .is_none_or(|p| p.fingerprint.device != device)
        {
            return Err(invalid(
                "Pin links need existing folders on the same filesystem as Dort state",
            ));
        }
        let name = stage_name(index);
        if let Some(id) = &id {
            let source = match &transition {
                Transition::KeepPinned => next.retained(host, &repository_id, &next.pins[id])?,
                Transition::SwitchToLive { sources } => sources
                    .get(id)
                    .ok_or_else(|| invalid("Invalid switch to live operation"))?
                    .path
                    .clone(),
            };
            fs::symlinkat(source, &staging.file, name.as_str())
                .map_err(|e| io_error("stage reviewed link", &before.path, e))?;
        } else {
            staging.create(&name, group_text.as_bytes())?;
        }
        let mut stage = observe(&staging.path.join(&name), id.is_none())?;
        stage.path = path.join(&name);
        stage.parents = parents.clone();
        steps.push(Step { id, before, stage });
    }
    let record = Record {
        repository_id,
        repository,
        manifest,
        transaction_id: txid.clone(),
        previous,
        next,
        transition,
        steps,
    };
    let payload = journal::encode(&record)?;
    let digest = journal::digest(payload.as_bytes());
    let intent = journal::encode(&Envelope {
        schema: SCHEMA,
        sha256: digest.clone(),
        payload,
    })?;
    if intent.len() as u64 > journal::LIMIT {
        return Err(invalid("Pin operation record is too large"));
    }
    staging.create(INTENT, intent.as_bytes())?;
    let source = observation::checked_parent(temporary.path())?;
    crate::recovery_index::reserve(host, &record.repository_id, &txid)?;
    fs::renameat_with(
        &source.directory,
        &source.name,
        &parent.file,
        txid.as_str(),
        RenameFlags::NOREPLACE,
    )
    .map_err(|e| io_error("publish pin operation intent", &path, e))?;
    staging.sync()?;
    parent.sync()?;
    crate::recovery_index::track(host, &record.repository_id, &txid)?;
    crate::history::journal_created(host, &record.repository_id, &txid);
    source
        .directory
        .sync_all()
        .map_err(|e| io_error("sync pin staging folder", &pin_root, e))?;
    let directory = owned_directory(&path)?;
    observer(&Event {
        transaction_id: txid.clone(),
        boundary: Boundary::Checkpoint,
        sequence: 0,
        action: "Saving pin changes",
        subject: None,
        progress: None,
    })?;
    prepare_retained_files()?;
    validate_scope(host, &directory, &record)?;
    if applied_prefix(&directory, &record)? != 0 {
        return Err(invalid("Pin placement changed. Open Recovery."));
    }
    check_after_sources(host, &record)?;
    let total = record.steps.len();
    for (index, step) in record.steps.iter().enumerate() {
        exchange(&directory, step, index, false)?;
        let subject = step.id.as_ref().map(|_| {
            journal::display_path(&host.home, Some(&record.repository), &step.before.path)
        });
        let action = if step.id.is_none() {
            "Update active pins"
        } else if matches!(record.transition, Transition::SwitchToLive { .. }) {
            "Switch to live file"
        } else {
            "Pin"
        };
        observer(&Event {
            transaction_id: txid.clone(),
            boundary: Boundary::Mutation,
            sequence: index + 1,
            action,
            subject,
            progress: Some(adoption::StepProgress {
                position: index + 1,
                total,
            }),
        })?;
    }
    let mut placements = record
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            applied_entry(&directory, step, index)?
                .ok_or_else(|| invalid("Pin operation did not finish. Open Recovery."))
        })
        .collect::<Result<Vec<_>>>()?;
    let active = placements
        .pop()
        .expect("last pin step writes the active record");
    check_after_sources(host, &record)?;
    directory.replace(COMPLETED, &digest)?;
    Ok(Applied {
        transaction_id: txid,
        links: placements,
        active,
    })
}

fn recovery_open(
    host: &HostContext,
    repo: &str,
    txid: &str,
) -> Result<(PrivateDir, Record, String, Phase)> {
    if !journal::valid_id(txid) {
        return Err(invalid("Invalid pin operation ID"));
    }
    let directory = owned_directory(&journal::transactions(host, repo)?.join(txid))?;
    let (record, digest, phase) = load(&directory, repo, txid)?;
    if phase == Phase::Completed {
        return Err(invalid("Only interrupted pin changes need Recovery"));
    }
    validate_scope(host, &directory, &record)?;
    Ok((directory, record, digest, phase))
}

pub(crate) fn rollback_preview(
    host: &HostContext,
    repo: &str,
    txid: &str,
) -> Result<(String, Vec<crate::recovery::UndoEffect>)> {
    let (directory, record, digest, phase) = recovery_open(host, repo, txid)?;
    let count = applied_prefix(&directory, &record)?;
    let mut facts = Vec::new();
    let mut effects = Vec::new();
    for step in record.steps[..count].iter().rev() {
        facts.push(observe(&step.before.path, step.id.is_none())?);
        effects.push(crate::recovery::UndoEffect::file(&step.before, &step.stage));
    }
    Ok((
        journal::digest(journal::encode(&(digest, phase, facts))?.as_bytes()),
        effects,
    ))
}

pub(crate) fn rollback(
    host: &HostContext,
    repo: &str,
    txid: &str,
    mut observer: impl FnMut(&Event) -> Result<()>,
) -> Result<()> {
    let (directory, record, digest, phase) = recovery_open(host, repo, txid)?;
    if phase == Phase::RolledBack {
        return Ok(());
    }
    let count = applied_prefix(&directory, &record)?;
    crate::recovery_index::track(host, repo, txid)?;
    if phase == Phase::Running {
        directory.replace(REVERSING, &digest)?;
    }
    let total = record.steps.len();
    for index in (0..count).rev() {
        let step = &record.steps[index];
        exchange(&directory, step, index, true)?;
        let subject = step.id.as_ref().map(|_| {
            journal::display_path(&host.home, Some(&record.repository), &step.before.path)
        });
        let action = if step.id.is_none() {
            "Restore active pins"
        } else {
            "Unpin"
        };
        observer(&Event {
            transaction_id: txid.into(),
            boundary: Boundary::Mutation,
            sequence: index,
            action,
            subject,
            progress: Some(adoption::StepProgress {
                position: count - index,
                total,
            }),
        })?;
    }
    if applied_prefix(&directory, &record)? != 0 {
        return Err(invalid("Pin Recovery did not finish"));
    }
    if phase == Phase::RollingBack {
        for step in &record.steps[count..] {
            let handle = observation::checked_parent(&step.before.path)?;
            if !observation::same_parent_identity_and_access(&handle.parents, &step.before.parents)
            {
                return Err(invalid("Pin Recovery folders changed. Review again."));
            }
            handle
                .directory
                .sync_all()
                .map_err(|e| io_error("sync restored pin folder", &step.before.path, e))?;
        }
        directory.sync()?;
    }
    directory.replace(RESTORED, &digest)
}

pub(crate) fn guard_pending(host: &HostContext) -> Result<()> {
    if journal::write_blocker_for(host, SCHEMA)?.is_some() {
        return Err(invalid(
            "A pinned version change did not finish. Open Recovery before using these links.",
        ));
    }
    Ok(())
}
