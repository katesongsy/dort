use crate::{
    Error, Result,
    adoption::{self, Boundary, Event},
    context::HostContext,
    error::io_error,
    handoff::{self, Action, Ownership, Prepared, Replacement, Repository},
    journal::{self, Diagnosis, Phase},
    local::{LocalConfig, repository_state_path},
    observation::{self, Entry, Kind},
    pin_index::{self, Index},
    pins::{self, PinGroup},
    recovery::UndoEffect,
    secrets::protection::ProtectedPaths,
    state::PrivateDir,
};
use rustix::fs::{self, Mode, OFlags, RenameFlags};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs::File, os::unix::fs::PermissionsExt, path::Path};

pub(crate) const SCHEMA: u32 = 8;
const INTENT: &str = "handoff-intent.json";
const DONE: &str = "handoff-complete";
const UNDO: &str = "handoff-reversing";
const RESTORED: &str = "handoff-restored";
const RECORD_FILES: &[&str] = &[INTENT, DONE, UNDO, RESTORED];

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
    transaction: String,
    old: Repository,
    new: Option<Repository>,
    steps: Vec<LinkStep>,
    pins: Option<PinStep>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkStep {
    ownership: Ownership,
    new_mapping: Option<crate::model::ManagedFile>,
    source: Entry,
    placement: Placement,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinStep {
    previous: PinGroup,
    placement: Placement,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Placement {
    before: Entry,
    staged: Entry,
}

impl Record {
    fn action(&self) -> Action {
        if self.new.is_some() {
            Action::TakeOver
        } else {
            Action::Unmanage
        }
    }
    fn placements(&self) -> impl DoubleEndedIterator<Item = (&Placement, bool)> {
        self.steps
            .iter()
            .map(|step| (&step.placement, false))
            .chain(self.pins.iter().map(|pins| (&pins.placement, true)))
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
fn open(path: &Path) -> Result<PrivateDir> {
    PrivateDir::open(path, false)?.ok_or_else(|| invalid("Missing repository handoff folder."))
}
fn name(index: usize) -> String {
    format!("op-{index:04}")
}

pub(crate) fn is_handoff(dir: &PrivateDir) -> bool {
    !matches!(
        fs::statat(&dir.file, INTENT, fs::AtFlags::SYMLINK_NOFOLLOW),
        Err(rustix::io::Errno::NOENT)
    )
}

fn marker(dir: &PrivateDir, name: &str, digest: &str) -> Result<bool> {
    if observation::inspect(&dir.path.join(name), false)?.kind == Kind::Missing {
        return Ok(false);
    }
    if journal::read_bytes(dir, name)? != digest.as_bytes() {
        return Err(invalid("Invalid handoff checkpoint."));
    }
    Ok(true)
}

fn load(dir: &PrivateDir, id: &str, tx: &str) -> Result<(Record, String, Phase)> {
    let bytes = journal::read_bytes(dir, INTENT)?;
    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Unreadable handoff record."))?;
    if envelope.schema != SCHEMA || journal::digest(envelope.payload.as_bytes()) != envelope.sha256
    {
        return Err(invalid("Invalid handoff checksum."));
    }
    let r: Record =
        serde_json::from_str(&envelope.payload).map_err(|_| invalid("Invalid handoff record."))?;
    if r.old.id != id || r.transaction != tx || r.steps.is_empty() {
        return Err(invalid("Handoff record does not match its folder."));
    }
    let digest = envelope.sha256;
    let done = marker(dir, DONE, &digest)?;
    let phase = match (marker(dir, UNDO, &digest)?, marker(dir, RESTORED, &digest)?) {
        (true, true) => Phase::RolledBack,
        (true, false) => Phase::RollingBack,
        (false, false) if done => Phase::Completed,
        (false, false) => Phase::Running,
        (false, true) => return Err(invalid("Invalid handoff rollback checkpoint.")),
    };
    Ok((r, digest, phase))
}

pub(crate) fn diagnose(dir: &PrivateDir, id: &str, tx: &str) -> Diagnosis {
    let result = load(dir, id, tx);
    Diagnosis {
        repository_id: id.into(),
        transaction_id: tx.into(),
        journal_schema: Some(SCHEMA),
        phase: result.as_ref().ok().map(|(_, _, phase)| *phase),
        valid_checkpoints: result.as_ref().map_or(0, |(_, _, phase)| match phase {
            Phase::Running => 1,
            Phase::RolledBack => 3,
            _ => 2,
        }),
        summary: result
            .as_ref()
            .ok()
            .map(|(r, _, _)| crate::recovery::Summary {
                updated: dir.file.metadata().and_then(|m| m.modified()).ok(),
                operation: crate::recovery::Operation::Handoff(r.action()),
                repository: r.new.as_ref().unwrap_or(&r.old).path.clone(),
                targets: r
                    .steps
                    .iter()
                    .map(|s| s.placement.before.path.clone())
                    .collect(),
            }),
        actions: Default::default(),
        problem: result.err().map(|e| e.to_string()),
    }
}

pub(crate) fn terminal_marker(rolled_back: bool) -> &'static str {
    if rolled_back { RESTORED } else { DONE }
}

pub(crate) fn retain_pins(host: &HostContext, id: &str) -> Result<Vec<PinGroup>> {
    let Some(root) = PrivateDir::open(&journal::transactions(host, id)?, false)? else {
        return Ok(Vec::new());
    };
    let mut index = Index::open(host);
    let mut groups = Vec::new();
    for id_from_index in crate::recovery_index::operation_ids(host, id, SCHEMA, None)? {
        let tx = id_from_index.as_str();
        if !journal::valid_id(tx) {
            return Err(invalid("Invalid handoff folder."));
        }
        let Some(dir) = PrivateDir::open(&root.path.join(tx), false)? else {
            continue;
        };
        let key = pin_index::Record::Handoff(id, tx);
        let fingerprint = pin_index::fingerprints(&dir, RECORD_FILES);
        if let Some(cached) = fingerprint
            .as_deref()
            .and_then(|fp| index.get::<Option<PinGroup>>(key, fp))
            && cached
                .as_ref()
                .is_none_or(|group| group.validate(host).is_ok())
        {
            groups.extend(cached);
            continue;
        }
        let (record, _, phase) = load(&dir, id, tx)?;
        let retained = record
            .pins
            .filter(|_| phase != Phase::RolledBack)
            .map(|step| step.previous);
        if let Some(group) = &retained {
            group.validate(host)?;
        }
        if phase.terminal()
            && let Some(fingerprint) = fingerprint.as_deref()
        {
            index.remember(key, &dir, RECORD_FILES, fingerprint, &retained);
        }
        groups.extend(retained);
    }
    index.flush();
    Ok(groups)
}

fn next_group(previous: &PinGroup, ids: &BTreeSet<String>) -> PinGroup {
    let mut next = previous.clone();
    next.pins.retain(|id, _| !ids.contains(id));
    next
}

fn group_hash(group: &PinGroup) -> Result<String> {
    Ok(journal::digest(journal::encode(group)?.as_bytes()))
}
fn is_record(entry: &Entry, group: &PinGroup) -> Result<bool> {
    Ok(entry.kind == Kind::Regular
        && entry.fingerprint.as_ref().is_some_and(|fp| {
            fp.uid == rustix::process::geteuid().as_raw()
                && fp.links == 1
                && fp.mode & 0o7777 == 0o600
        })
        && entry.sha256.as_ref() == Some(&group_hash(group)?))
}

fn validate(host: &HostContext, path: &Path, r: &Record) -> Result<()> {
    let local = LocalConfig::load(host)?;
    let registered = |repo: &Repository| -> Result<()> {
        if local
            .repositories
            .get(&repo.id)
            .is_none_or(|record| record.root != repo.path)
        {
            return Err(invalid("Handoff repository registration changed."));
        }
        crate::context::validate_absolute(&repo.path)
    };
    registered(&r.old)?;
    if let Some(repo) = &r.new {
        registered(repo)?;
        if repo.id == r.old.id {
            return Err(invalid("Invalid handoff repository pair."));
        }
    }
    let protected = ProtectedPaths::load_with_config(host, &local, None)?;
    let mut targets: Vec<&Path> = Vec::new();
    let mut releases = BTreeSet::new();
    if let Some(step) = &r.pins {
        step.previous.validate(host)?;
    }
    for step in &r.steps {
        let Placement { before, staged } = &step.placement;
        let target = before.path.as_path();
        host.target_path(target, None)?;
        handoff::guard_target(target, &local, &protected)?;
        if targets.iter().any(|other| pins::overlap(target, other)) {
            return Err(invalid("Overlapping handoff links."));
        }
        targets.push(target);
        let old = match &step.ownership {
            Ownership::Pin(id) => {
                let group = &r
                    .pins
                    .as_ref()
                    .ok_or_else(|| invalid("Missing released pin group."))?
                    .previous;
                let pin = group
                    .pins
                    .get(id)
                    .filter(|pin| pin.target == target && releases.insert(id.clone()))
                    .ok_or_else(|| invalid("Invalid released pin binding."))?;
                let retained = group.retained(host, &r.old.id, pin)?;
                let retained_entry = pins::retained_entry(&retained, &pin.blob)?;
                if r.new.is_none() && !adoption::same(&step.source, &retained_entry, true) {
                    return Err(invalid("Retained file for the handoff changed."));
                }
                retained
            }
            Ownership::PinHistory { id, transaction } => {
                let link =
                    crate::pin_journal::switched_links(host, &r.old.id, &r.old.path, transaction)?
                        .into_iter()
                        .find(|link| {
                            link.id == *id
                                && link.after.path == target
                                && adoption::same(&link.after, before, false)
                                && observation::same_parent_identity_and_access(
                                    &link.after.parents,
                                    &before.parents,
                                )
                        })
                        .ok_or_else(|| {
                            invalid("The installed link is no longer backed by verified history.")
                        })?;
                handoff::guard_source_path(&link.source, &protected)?;
                link.source
            }
            Ownership::Mapping(mapping) | Ownership::History { mapping, .. } => {
                let path = handoff::mapping_source(host, &r.old.path, mapping, target)?;
                handoff::guard_source_path(&path, &protected)?;
                if let Ownership::History { transaction, .. } = &step.ownership
                    && !handoff::history_matches(host, &r.old, transaction, mapping, before)?
                {
                    return Err(invalid(
                        "The installed link is no longer backed by verified history.",
                    ));
                }
                path
            }
        };
        if !pins::owned_link(before, &old) {
            return Err(invalid("Invalid previous Home link."));
        }
        match (&r.new, &step.new_mapping) {
            (Some(repo), Some(mapping)) => {
                let next = handoff::mapping_source(host, &repo.path, mapping, target)?;
                handoff::guard_source_path(&next, &protected)?;
                if !mapping.requires.is_empty()
                    || step.source.path != next
                    || !pins::owned_link(staged, &next)
                {
                    return Err(invalid("Invalid proposed Home link."));
                }
            }
            (None, None)
                if step.source.path == old
                    && step.source.kind == Kind::Regular
                    && staged.kind == Kind::Regular
                    && staged.sha256 == step.source.sha256
                    && staged.sha256.as_deref().is_some_and(journal::valid_id)
                    && staged.fingerprint.as_ref().is_some_and(|fp| {
                        fp.uid == rustix::process::geteuid().as_raw()
                            && fp.links == 1
                            && fp.mode & 0o7777 == copy_mode(&step.source)
                    }) => {}
            _ => return Err(invalid("Invalid handoff replacement.")),
        }
    }
    if let Some(step) = &r.pins {
        if releases.is_empty()
            || step.placement.before.path != pins::active_path(host, &r.old.id)?
            || !is_record(&step.placement.before, &step.previous)?
            || !is_record(
                &step.placement.staged,
                &next_group(&step.previous, &releases),
            )?
        {
            return Err(invalid("Invalid active pin record exchange."));
        }
        let inventory = pins::Inventory::load(host)?;
        for target in &targets {
            if inventory
                .reservation(target)
                .is_some_and(|(repo, id)| repo != r.old.id || !releases.contains(id))
            {
                return Err(invalid("A different pin now reserves a handoff path."));
            }
        }
    } else {
        let inventory = pins::Inventory::load(host)?;
        for target in targets {
            inventory.guard_target(target)?;
        }
    }
    for (i, (p, _)) in r.placements().enumerate() {
        if p.staged.path != path.join(name(i)) {
            return Err(invalid("Invalid handoff staging path."));
        }
    }
    Ok(())
}

fn observe(path: &Path, record: bool) -> Result<Entry> {
    crate::pin_journal::observe(path, record).and_then(|e| {
        if !record && e.kind == Kind::Regular {
            observation::inspect_link_file(path, true).map(Entry::stable_parents)
        } else {
            Ok(e)
        }
    })
}

fn layout(p: &Placement, record: bool) -> Result<(bool, Entry, Entry)> {
    let live = observe(&p.before.path, record)?;
    let stage = observe(&p.staged.path, record)?;
    let placed = if adoption::same(&p.before, &live, false)
        && adoption::same(&p.staged, &stage, false)
    {
        false
    } else if adoption::same(&p.staged, &live, false) && adoption::same(&p.before, &stage, false) {
        true
    } else {
        return Err(invalid(format!(
            "{} or its saved entry changed. Dort will not replace it.",
            live.path.display()
        )));
    };
    if !observation::same_parent_identity_and_access(&p.before.parents, &live.parents)
        || !observation::same_parent_identity_and_access(&p.staged.parents, &stage.parents)
    {
        return Err(invalid(format!(
            "Folder changed for {}.",
            live.path.display()
        )));
    }
    Ok((placed, live, stage))
}

fn exchange(dir: &PrivateDir, p: &Placement, record: bool, undo: bool) -> Result<()> {
    let live = observation::checked_parent(&p.before.path)?;
    let stage = observation::checked_parent(&p.staged.path)?;
    if live.missing
        || stage.missing
        || !observation::same_parent_identity_and_access(&live.parents, &p.before.parents)
        || !observation::same_parent_identity_and_access(&stage.parents, &p.staged.parents)
        || layout(p, record)?.0 != undo
    {
        return Err(invalid("Handoff placement changed. Open Recovery."));
    }
    crate::pin_journal::exchange_entries(
        dir,
        &p.before.path,
        &live,
        &stage,
        RenameFlags::EXCHANGE,
        false,
    )?;
    if layout(p, record)?.0 == undo {
        return Err(invalid("Handoff placement did not finish. Open Recovery."));
    }
    Ok(())
}

fn layout_prefix(r: &Record) -> Result<(usize, Vec<(Entry, Entry)>)> {
    let mut count = 0;
    let mut facts = Vec::new();
    for (p, pin) in r.placements() {
        let (placed, live, stage) = layout(p, pin)?;
        if placed {
            if count != facts.len() {
                return Err(invalid("Handoff changes are out of order."));
            }
            count += 1;
        }
        facts.push((live, stage));
    }
    Ok((count, facts))
}

fn rollback_prefix(r: &Record) -> Result<(usize, Vec<(Entry, Entry)>)> {
    let mut count = 0;
    let mut facts = Vec::new();
    let mut unplaced_seen = false;
    for (p, pin) in r.placements() {
        let live = observe(&p.before.path, pin)?;
        let stage = observe(&p.staged.path, pin)?;
        if !observation::same_parent_identity_and_access(&p.staged.parents, &stage.parents) {
            return Err(invalid(format!(
                "Saved handoff entry changed for {}.",
                p.before.path.display()
            )));
        }
        let placed =
            adoption::same(&p.staged, &live, false) && adoption::same(&p.before, &stage, false);
        let unplaced =
            adoption::same(&p.before, &live, false) && adoption::same(&p.staged, &stage, false);
        if placed {
            if unplaced_seen {
                return Err(invalid("Handoff changes are out of order."));
            }
            if !observation::same_parent_identity_and_access(&p.before.parents, &live.parents) {
                return Err(invalid(format!(
                    "Folder changed for {}.",
                    p.before.path.display()
                )));
            }
            count += 1;
            facts.push((live, stage));
        } else if unplaced || adoption::same(&p.staged, &stage, false) {
            unplaced_seen = true;
        } else {
            return Err(invalid(format!(
                "{} or its saved entry changed. Dort will not replace it.",
                live.path.display()
            )));
        }
    }
    Ok((count, facts))
}

fn copy_mode(source: &Entry) -> u32 {
    let bits = source.fingerprint.as_ref().map_or(0, |fp| fp.mode);
    0o600 | bits & 0o155
}

pub(crate) fn execute(
    host: &HostContext,
    prepared: Prepared,
    mut observer: impl FnMut(&Event) -> Result<()>,
) -> Result<String> {
    let Prepared {
        old,
        new,
        edits,
        pins,
    } = prepared;
    let tx = adoption::transaction_id();
    let parent = PrivateDir::open(&journal::transactions(host, &old.id)?, true)?
        .expect("created transaction parent");
    let staging_root = repository_state_path(host, &old.id)?;
    let temporary = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix(".handoff-")
        .tempdir_in(&staging_root)
        .map_err(|e| io_error("prepare handoff", &staging_root, e))?;
    let staging = open(temporary.path())?;
    let path = parent.path.join(&tx);
    let mut parents = observation::checked_parent(&path.join(INTENT))?.parents;
    let fingerprint = observation::inspect(&staging.path, false)?
        .fingerprint
        .expect("created staging folder");
    let device = fingerprint.device;
    if parents
        .last()
        .is_none_or(|p| p.path != parent.path || p.fingerprint.device != device)
    {
        return Err(invalid(
            "Handoff folders need the same filesystem as Dort state.",
        ));
    }
    parents.push(observation::Parent {
        path: path.clone(),
        fingerprint,
    });
    observation::stabilize_parents(&mut parents);
    let slot = |index, before: Entry, record| -> Result<Placement> {
        let live = observe(&before.path, record)?;
        if before != live
            || live
                .parents
                .last()
                .is_none_or(|p| p.fingerprint.device != device)
        {
            return Err(invalid(
                "Handoff path changed or needs the same filesystem as Dort state.",
            ));
        }
        let name = name(index);
        let mut staged = observe(&staging.path.join(&name), record)?;
        staged.path = path.join(&name);
        staged.parents.clone_from(&parents);
        Ok(Placement { before, staged })
    };
    let mut steps = Vec::new();
    let mut releases = BTreeSet::new();
    let mut reviewed_sources = Vec::new();
    for (i, edit) in edits.into_iter().enumerate() {
        let name = name(i);
        let (new_mapping, source) = match edit.replacement {
            Replacement::Link { mapping, source } => {
                fs::symlinkat(&source.path, &staging.file, name.as_str())
                    .map_err(|e| io_error("prepare Home link", &edit.before.path, e))?;
                (Some(*mapping), *source)
            }
            Replacement::Copy => {
                let source = &edit.old_source;
                let bytes = adoption::checked_bytes(source)?;
                staging.create(&name, &bytes)?;
                let file = File::from(
                    fs::openat(
                        &staging.file,
                        name.as_str(),
                        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                        Mode::empty(),
                    )
                    .map_err(|e| io_error("open prepared Home file", &edit.before.path, e))?,
                );
                fs::fchmod(&file, Mode::from_bits_truncate(copy_mode(source) as _))
                    .map_err(|e| io_error("set Home file permissions", &edit.before.path, e))?;
                file.sync_all()
                    .map_err(|e| io_error("sync Home file", &edit.before.path, e))?;
                (None, source.clone())
            }
        };
        if let Ownership::Pin(id) = &edit.owner {
            releases.insert(id.clone());
        }
        reviewed_sources.push(edit.old_source);
        steps.push(LinkStep {
            ownership: edit.owner,
            new_mapping,
            source,
            placement: slot(i, edit.before, false)?,
        });
    }
    let pins = pins
        .map(|(previous, before)| -> Result<_> {
            let index = steps.len();
            staging.create(
                &name(index),
                journal::encode(&next_group(&previous, &releases))?.as_bytes(),
            )?;
            Ok(PinStep {
                previous,
                placement: slot(index, before, true)?,
            })
        })
        .transpose()?;
    let record = Record {
        transaction: tx.clone(),
        old,
        new,
        steps,
        pins,
    };
    validate(host, &path, &record)?;
    let check_sources = |entries: &[Entry]| -> Result<()> {
        for entry in entries {
            let current = observation::inspect_link_file(&entry.path, true)?.stable_parents();
            if &current != entry {
                return Err(invalid(
                    "A reviewed source changed. Review again or open Recovery.",
                ));
            }
        }
        Ok(())
    };
    check_sources(&reviewed_sources)?;
    let proposed: Vec<_> = record
        .steps
        .iter()
        .filter(|step| step.new_mapping.is_some())
        .map(|step| step.source.clone())
        .collect();
    check_sources(&proposed)?;
    let payload = journal::encode(&record)?;
    let digest = journal::digest(payload.as_bytes());
    let content = journal::encode(&Envelope {
        schema: SCHEMA,
        sha256: digest.clone(),
        payload,
    })?;
    if content.len() as u64 > journal::LIMIT {
        return Err(invalid("Too many links to record in one handoff."));
    }
    staging.create(INTENT, content.as_bytes())?;
    staging.sync()?;
    let source = observation::checked_parent(temporary.path())?;
    crate::recovery_index::reserve(host, &record.old.id, &tx)?;
    fs::renameat_with(
        &source.directory,
        &source.name,
        &parent.file,
        tx.as_str(),
        RenameFlags::NOREPLACE,
    )
    .map_err(|e| io_error("publish handoff intent", &path, e))?;
    parent.sync()?;
    crate::recovery_index::track(host, &record.old.id, &tx)?;
    crate::history::journal_created(host, &record.old.id, &tx);
    source
        .directory
        .sync_all()
        .map_err(|e| io_error("sync handoff staging folder", &staging_root, e))?;
    let dir = open(&path)?;
    observer(&Event {
        transaction_id: tx.clone(),
        boundary: Boundary::Checkpoint,
        sequence: 0,
        action: "Saving repository handoff plan",
        subject: None,
        progress: None,
    })?;
    validate(host, &dir.path, &record)?;
    let (_, facts) = layout_prefix(&record)?;
    for ((p, _), (live, stage)) in record.placements().zip(facts) {
        if p.before != live || p.staged != stage {
            return Err(invalid("Handoff paths changed. Open Recovery."));
        }
    }
    check_sources(&reviewed_sources)?;
    check_sources(&proposed)?;
    let total = record.placements().count();
    for (i, (p, pin)) in record.placements().enumerate() {
        exchange(&dir, p, pin, false)?;
        let (action, subject) = if pin {
            ("Update active pins", None)
        } else {
            let action = if record
                .steps
                .get(i)
                .is_some_and(|step| step.new_mapping.is_some())
            {
                "Create link"
            } else {
                "Restore local file"
            };
            (
                action,
                Some(journal::display_path(&host.home, None, &p.before.path)),
            )
        };
        observer(&Event {
            transaction_id: tx.clone(),
            boundary: Boundary::Mutation,
            sequence: i,
            action,
            subject,
            progress: Some(adoption::StepProgress {
                position: i + 1,
                total,
            }),
        })?;
    }
    if layout_prefix(&record)?.0 != record.placements().count() {
        return Err(invalid("Handoff did not finish. Open Recovery."));
    }
    check_sources(&proposed)?;
    dir.replace(DONE, &digest)?;
    Ok(tx)
}

fn recovery_open(
    host: &HostContext,
    id: &str,
    tx: &str,
) -> Result<(PrivateDir, Record, String, Phase)> {
    if !journal::valid_id(tx) {
        return Err(invalid("Invalid handoff operation ID."));
    }
    let dir = open(&journal::transactions(host, id)?.join(tx))?;
    let (record, digest, phase) = load(&dir, id, tx)?;
    validate(host, &dir.path, &record)?;
    Ok((dir, record, digest, phase))
}

pub(crate) fn rollback_preview(
    host: &HostContext,
    id: &str,
    tx: &str,
) -> Result<(String, Vec<UndoEffect>)> {
    let (_, record, digest, phase) = recovery_open(host, id, tx)?;
    let (count, facts) = rollback_prefix(&record)?;
    if phase == Phase::RolledBack
        || phase == Phase::Completed && count != record.placements().count()
    {
        return Err(invalid("Handoff placement has changed."));
    }
    let effects = record
        .placements()
        .take(count)
        .map(|(p, pin)| {
            if pin {
                UndoEffect::pins(&p.before.path)
            } else {
                UndoEffect::file(&p.before, &p.staged)
            }
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok((
        journal::digest(journal::encode(&(digest, phase, facts))?.as_bytes()),
        effects,
    ))
}

pub(crate) fn rollback(
    host: &HostContext,
    id: &str,
    tx: &str,
    mut observer: impl FnMut(&Event) -> Result<()>,
) -> Result<()> {
    let (dir, record, digest, phase) = recovery_open(host, id, tx)?;
    let (count, _) = rollback_prefix(&record)?;
    if phase == Phase::RolledBack
        || phase == Phase::Completed && count != record.placements().count()
    {
        return Err(invalid("Handoff placement has changed."));
    }
    crate::recovery_index::track(host, id, tx)?;
    dir.replace(UNDO, &digest)?;
    let total = record.placements().count();
    let remaining: Vec<_> = record.placements().enumerate().take(count).collect();
    for (i, (p, pin)) in remaining.into_iter().rev() {
        exchange(&dir, p, pin, true)?;
        let (action, subject) = if pin {
            ("Restore active pins", None)
        } else {
            (
                "Undo change to",
                Some(journal::display_path(&host.home, None, &p.before.path)),
            )
        };
        observer(&Event {
            transaction_id: tx.into(),
            boundary: Boundary::Mutation,
            sequence: i,
            action,
            subject,
            progress: Some(adoption::StepProgress {
                position: count - i,
                total,
            }),
        })?;
    }
    if rollback_prefix(&record)?.0 != 0 {
        return Err(invalid("Handoff rollback did not finish."));
    }
    for (p, _) in record.placements().take(count) {
        let handle = observation::checked_parent(&p.before.path)?;
        if !observation::same_parent_identity_and_access(&handle.parents, &p.before.parents) {
            return Err(invalid("Handoff folder changed."));
        }
        handle
            .directory
            .sync_all()
            .map_err(|e| io_error("sync restored Home folder", &p.before.path, e))?;
    }
    dir.sync()?;
    dir.replace(RESTORED, &digest)
}
