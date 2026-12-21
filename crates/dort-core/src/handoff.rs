use crate::{
    Error, Manifest, Result,
    adoption::{self, Event},
    context::HostContext,
    journal::{self, Diagnosis, Phase},
    local::{LocalConfig, RepositoryRecord},
    model::{FileMode, ManagedFile},
    observation::{self, Entry, Kind},
    pins::{self, CommitOid, Inventory, PinGroup},
    secrets::protection::ProtectedPaths,
    state::WriterLock,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub enum Request {
    Unmanage {
        repository: String,
    },
    TakeOver {
        repository: String,
        profiles: Vec<String>,
        ids: BTreeSet<String>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Unmanage,
    TakeOver,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unmanage => "Unmanage repository",
            Self::TakeOver => "Take over links",
        }
    }
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub enum Comparison {
    Same,
    Different,
    Unavailable,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub id: String,
    pub target: Option<PathBuf>,
    pub previous: Option<PathBuf>,
    pub proposed: Option<PathBuf>,
    pub owner: Option<PathBuf>,
    pub release: Option<CommitOid>,
    pub comparison: Option<Comparison>,
    pub blocker: Option<String>,
}

pub struct Preview {
    request: Request,
    action: Action,
    rows: Vec<Row>,
    blockers: Vec<String>,
    prepared: Option<Prepared>,
    binding: String,
}

impl Preview {
    pub fn action(&self) -> Action {
        self.action
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn blockers(&self) -> &[String] {
        &self.blockers
    }
    pub fn can_approve(&self) -> bool {
        self.prepared.is_some() && self.blockers.is_empty()
    }
}

pub struct Approval(Preview);
impl Approval {
    pub fn from_preview(preview: Preview) -> Result<Self> {
        if !preview.can_approve() {
            return Err(invalid(
                "Review the blocked or skipped links before continuing.",
            ));
        }
        Ok(Self(preview))
    }

    pub fn action(&self) -> Action {
        self.0.action()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repository {
    pub id: String,
    pub path: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Ownership {
    Mapping(ManagedFile),
    History {
        mapping: ManagedFile,
        transaction: String,
    },
    PinHistory {
        id: String,
        transaction: String,
    },
    Pin(String),
}

#[derive(Serialize)]
pub(crate) enum Replacement {
    Copy,
    Link {
        mapping: Box<ManagedFile>,
        source: Box<Entry>,
    },
}

#[derive(Serialize)]
pub(crate) struct Edit {
    pub before: Entry,
    pub owner: Ownership,
    pub old_source: Entry,
    pub replacement: Replacement,
}

#[derive(Serialize)]
pub(crate) struct Prepared {
    pub old: Repository,
    pub new: Option<Repository>,
    pub edits: Vec<Edit>,
    pub pins: Option<(PinGroup, Entry)>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn repository(id: &str, local: &LocalConfig) -> Result<Repository> {
    let record = local
        .repositories
        .get(id)
        .ok_or_else(|| invalid("Repository is not registered."))?;
    Ok(Repository {
        id: id.into(),
        path: record.root.clone(),
    })
}

pub(crate) fn mapping_source(
    host: &HostContext,
    repo: &Path,
    mapping: &ManagedFile,
    target: &Path,
) -> Result<PathBuf> {
    if mapping.mode != FileMode::Link
        || !crate::manifest::identifier(&mapping.id)
        || host.target_path(&mapping.target, Some(repo))? != target
    {
        return Err(invalid("File mapping does not match this Home link."));
    }
    let source = mapping
        .source_for(host.platform)
        .filter(|p| crate::manifest::valid_source(&pins::fold_path(p)))
        .ok_or_else(|| invalid("No safe checkout source for this platform."))?;
    Ok(repo.join(source))
}

fn manifest(repo: &Path) -> Result<Option<(Manifest, Entry)>> {
    let path = repo.join("dort.toml");
    let entry = observation::inspect(&path, false)?;
    if entry.kind == Kind::Missing {
        return Ok(None);
    }
    observation::read_manifest(&path).map(Some)
}

fn source_entry(path: &Path, protected: &ProtectedPaths) -> Result<Entry> {
    guard_source_path(path, protected)?;
    let parent = observation::checked_parent(path)?;
    let entry = observation::inspect_link_file_checked(path, true, false, |entry| {
        if protected.entry(entry) || (entry.kind != Kind::Regular && entry.kind != Kind::Missing) {
            return Err(invalid("Checkout source must be a safe regular file."));
        }
        Ok(())
    })?
    .stable_parents();
    if !observation::same_parent_identity_and_access(&parent.parents, &entry.parents) {
        return Err(invalid("Checkout source folder changed. Review again."));
    }
    if entry.kind != Kind::Missing {
        let mut blockers = Vec::new();
        crate::planner::regular(
            &entry,
            "Checkout source",
            rustix::process::geteuid().as_raw(),
            &mut blockers,
        );
        if let Some(blocker) = blockers.into_iter().next() {
            return Err(invalid(blocker));
        }
    }
    Ok(entry)
}

pub(crate) fn guard_source_path(path: &Path, protected: &ProtectedPaths) -> Result<()> {
    if protected.pin_path(path) || observation::sensitive_path(path) {
        return Err(invalid("Checkout source overlaps a protected path."));
    }
    Ok(())
}

pub(crate) fn history_matches(
    host: &HostContext,
    repo: &Repository,
    tx: &str,
    mapping: &ManagedFile,
    link: &Entry,
) -> Result<bool> {
    Ok(history_links(host, repo, tx)?
        .iter()
        .any(|(saved_mapping, saved_link)| {
            journal::encode(saved_mapping).ok() == journal::encode(mapping).ok()
                && saved_link.path == link.path
                && adoption::same(saved_link, link, true)
                && observation::same_parent_identity_and_access(&saved_link.parents, &link.parents)
        }))
}

struct Completed {
    transaction: String,
    schema: u32,
}

struct HistoricalLink {
    id: String,
    mapping: Option<ManagedFile>,
    after: Entry,
    source: PathBuf,
}

fn historical_links(
    host: &HostContext,
    repo: &Repository,
    completed: &Completed,
) -> Result<Vec<HistoricalLink>> {
    if completed.schema == crate::pin_journal::SCHEMA {
        return Ok(crate::pin_journal::switched_links(
            host,
            &repo.id,
            &repo.path,
            &completed.transaction,
        )?
        .into_iter()
        .map(|link| HistoricalLink {
            id: link.id,
            mapping: None,
            after: link.after,
            source: link.source,
        })
        .collect());
    }
    if completed.schema != 4 {
        return Ok(Vec::new());
    }
    Ok(history_links(host, repo, &completed.transaction)?
        .into_iter()
        .map(|(mapping, after)| HistoricalLink {
            id: mapping.id.clone(),
            source: after.link_target.clone().unwrap_or_default(),
            mapping: Some(mapping),
            after,
        })
        .collect())
}

fn history_links(
    host: &HostContext,
    repo: &Repository,
    tx: &str,
) -> Result<Vec<(ManagedFile, Entry)>> {
    use crate::batch_journal::{Journal, Role};
    let journal = Journal::open(host, &repo.id, tx)?;
    let record = journal.record;
    if record.phase != Phase::Completed
        || record.header.repository != repo.path
        || record.header.manifest.path != repo.path.join("dort.toml")
        || record.header.local_config.path != host.local_config_path()
        || !matches!(
            record.header.action,
            crate::batch::Action::Apply | crate::batch::Action::Adopt
        )
    {
        return Ok(Vec::new());
    }
    let mut links = Vec::new();
    for op in record
        .operations
        .iter()
        .filter(|op| op.role == Role::Destination)
    {
        let Some(after) = &op.after else { continue };
        let Some(watch) = record
            .header
            .watches
            .iter()
            .find(|w| w.destination.path == after.path)
        else {
            continue;
        };
        if mapping_source(host, &repo.path, &watch.mapping, &after.path)
            .as_ref()
            .ok()
            == Some(&watch.source.path)
            && pins::owned_link(after, &watch.source.path)
            && adoption::same(&op.staged, after, false)
        {
            links.push((watch.mapping.clone(), after.clone()));
        }
    }
    Ok(links)
}

struct Old {
    repo: Repository,
    manifest: Option<(Manifest, Entry)>,
    completed: Vec<Completed>,
}

impl Old {
    fn authorities(
        &self,
        host: &HostContext,
        target: &Path,
        link: &Entry,
    ) -> Result<Vec<Ownership>> {
        let mut claims = Vec::new();
        if let Some((manifest, _)) = &self.manifest {
            for mapping in &manifest.files {
                if mapping_source(host, &self.repo.path, mapping, target)
                    .is_ok_and(|p| pins::owned_link(link, &p))
                {
                    claims.push(Ownership::Mapping(mapping.clone()));
                }
            }
        }
        for completed in &self.completed {
            for history in historical_links(host, &self.repo, completed)? {
                if history.after.path == target
                    && adoption::same(&history.after, link, history.mapping.is_some())
                    && observation::same_parent_identity_and_access(
                        &history.after.parents,
                        &link.parents,
                    )
                    && pins::owned_link(link, &history.source)
                {
                    claims.push(match history.mapping {
                        Some(mapping) => Ownership::History {
                            mapping,
                            transaction: completed.transaction.clone(),
                        },
                        None => Ownership::PinHistory {
                            id: history.id,
                            transaction: completed.transaction.clone(),
                        },
                    });
                    return Ok(claims);
                }
            }
        }
        Ok(claims)
    }
}

pub(crate) fn guard_target(
    target: &Path,
    local: &LocalConfig,
    protected: &ProtectedPaths,
) -> Result<()> {
    pins::guard_target_scope(target, local, protected)
        .map_err(|_| invalid("Home path overlaps a protected path or registered repository."))
}

fn same_filesystem(target: &Path, parents: &[observation::Parent], state: &Entry) -> Result<()> {
    if parents.last().is_none_or(|p| {
        Some(p.fingerprint.device)
            != state
                .fingerprint
                .as_ref()
                .or_else(|| state.parents.last().map(|p| &p.fingerprint))
                .map(|fp| fp.device)
    }) {
        return Err(invalid(format!(
            "{} needs to be on the same filesystem as Dort state.",
            target.display()
        )));
    }
    Ok(())
}

struct Scope<'a> {
    host: &'a HostContext,
    local: &'a LocalConfig,
    protected: &'a ProtectedPaths,
    inventory: Inventory,
    state: Entry,
}

impl Scope<'_> {
    fn before(&self, target: &Path) -> Result<Entry> {
        guard_target(target, self.local, self.protected)?;
        self.host.target_path(target, None)?;
        let parent = observation::checked_parent(target)?;
        let link = observation::inspect(target, false)?.stable_parents();
        if link.kind != Kind::Symlink {
            return Err(invalid(match link.kind {
                Kind::Missing => "No installed Home link.",
                Kind::Regular => "Home path is a regular file. It will not be replaced.",
                _ => "Home path is not a safe link.",
            }));
        }
        if parent.missing
            || !observation::same_parent_identity_and_access(&parent.parents, &link.parents)
        {
            return Err(invalid("Home link folder changed. Review again."));
        }
        same_filesystem(target, &link.parents, &self.state)?;
        Ok(link)
    }

    fn authority(
        &self,
        olds: &[Old],
        link: &Entry,
        selected: Option<&str>,
    ) -> Result<(Repository, Ownership, Entry, Option<CommitOid>)> {
        let target = &link.path;
        if let Some((repo, id)) = self.inventory.reservation(target) {
            let group = self
                .inventory
                .group(Some(repo))
                .expect("reservation has a group");
            let pin = &group.pins[id];
            let retained = group.retained(self.host, repo, pin)?;
            if pin.target != *target
                || !pins::owned_link(link, &retained)
                || selected.is_some_and(|chosen| chosen != id)
            {
                return Err(invalid("Home link does not match its reserved pin."));
            }
            let old = olds
                .iter()
                .find(|old| old.repo.id == repo)
                .ok_or_else(|| invalid("Pin belongs to a different repository."))?;
            return Ok((
                old.repo.clone(),
                Ownership::Pin(id.into()),
                pins::retained_entry(&retained, &pin.blob)?,
                Some(group.active.clone()),
            ));
        }
        if self.protected.entry(link) {
            return Err(invalid("Home link points to a protected path."));
        }
        let mut owners = Vec::new();
        for old in olds {
            let authority = old
                .authorities(self.host, target, link)?
                .into_iter()
                .find(|proof| match proof {
                    Ownership::Mapping(m) | Ownership::History { mapping: m, .. } => {
                        selected.is_none_or(|id| m.id == id)
                    }
                    Ownership::PinHistory { id, .. } => selected.is_none_or(|chosen| id == chosen),
                    Ownership::Pin(_) => false,
                });
            if let Some(proof) = authority {
                owners.push((&old.repo, proof));
            }
        }
        if owners.len() != 1 {
            return Err(invalid(if owners.is_empty() {
                "No verified repository owns this Home link."
            } else {
                "More than one repository claims this Home link."
            }));
        }
        let (repo, proof) = owners.pop().unwrap();
        let raw = link.link_target.as_ref().expect("verified link");
        Ok((
            repo.clone(),
            proof,
            source_entry(raw, self.protected)?,
            None,
        ))
    }
}

fn completed(history: &[Diagnosis], id: &str) -> Vec<Completed> {
    history
        .iter()
        .filter(|row| {
            row.repository_id == id
                && matches!(row.journal_schema, Some(4 | crate::pin_journal::SCHEMA))
                && row.phase == Some(Phase::Completed)
        })
        .map(|row| Completed {
            transaction: row.transaction_id.clone(),
            schema: row.journal_schema.unwrap_or(0),
        })
        .collect()
}

struct Candidate {
    target: Option<PathBuf>,
    mapping: Option<ManagedFile>,
    historical: bool,
}

pub fn preview(host: &HostContext, request: Request) -> Result<Preview> {
    let history = journal::writable_history(host)?;
    let (local, config) = LocalConfig::load_bound(host)?;
    let (action, id, new_selection) = match &request {
        Request::Unmanage { repository } => (Action::Unmanage, repository, None),
        Request::TakeOver {
            repository,
            profiles,
            ids,
        } => (Action::TakeOver, repository, Some((profiles, ids))),
    };
    let selected_repo = repository(id, &local)?;
    let mut manifests = BTreeMap::new();
    for (repo_id, registered) in &local.repositories {
        manifests.insert(repo_id.clone(), manifest(&registered.root)?);
    }
    let chosen = manifests.get(id).and_then(Option::as_ref);
    let protected = ProtectedPaths::load_with_config(host, &local, None)?;
    let scope = Scope {
        host,
        local: &local,
        protected: &protected,
        inventory: Inventory::load(host)?,
        state: observation::inspect(&host.state_dir, false)?.stable_parents(),
    };
    let olds: Vec<_> = local
        .repositories
        .iter()
        .filter(|(repo_id, _)| (*repo_id == id) == new_selection.is_none())
        .map(|(repo_id, RepositoryRecord { root, .. })| Old {
            repo: Repository {
                id: repo_id.clone(),
                path: root.clone(),
            },
            manifest: manifests.get(repo_id).and_then(Option::as_ref).cloned(),
            completed: completed(&history, repo_id),
        })
        .collect();
    let mut candidates = BTreeMap::<String, Candidate>::new();
    let mut blockers = Vec::new();
    let mut profile_rows = Vec::new();
    if let Some((profiles, ids)) = new_selection {
        if ids.is_empty() || ids.len() > crate::batch::MAX_FILES {
            return Err(invalid("Select 1–32 file mappings to take over."));
        }
        observation::validate_output_path(&selected_repo.path)?;
        let (manifest, _) =
            chosen.ok_or_else(|| invalid("Restore this repository before taking over links."))?;
        profile_rows = manifest.profile_rows(host, Some(&selected_repo.path), profiles)?;
        let active = crate::profiles::active(&profile_rows);
        manifest.validate_selection(host, &active, Some(&selected_repo.path))?;
        for id in ids {
            let mapping = manifest
                .files
                .iter()
                .find(|m| m.id == *id && crate::profiles::selected(&m.profiles, &active));
            let path = mapping
                .map(|m| host.target_path(&m.target, Some(&selected_repo.path)))
                .transpose()?;
            candidates.insert(
                id.clone(),
                Candidate {
                    target: path,
                    mapping: mapping.cloned(),
                    historical: false,
                },
            );
        }
    } else {
        if let Some((manifest, _)) = chosen {
            for mapping in &manifest.files {
                let path = host
                    .target_path(&mapping.target, Some(&selected_repo.path))
                    .ok();
                candidates.insert(
                    mapping.id.clone(),
                    Candidate {
                        target: path,
                        mapping: Some(mapping.clone()),
                        historical: false,
                    },
                );
            }
            for secret in &manifest.secrets {
                candidates.insert(
                    secret.id.clone(),
                    Candidate {
                        target: host
                            .target_path(&secret.target, Some(&selected_repo.path))
                            .ok(),
                        mapping: None,
                        historical: false,
                    },
                );
            }
        }
        for completed in &olds[0].completed {
            for link in historical_links(host, &selected_repo, completed)? {
                candidates.entry(link.id).or_insert(Candidate {
                    target: Some(link.after.path),
                    mapping: link.mapping,
                    historical: true,
                });
            }
        }
        if let Some(group) = scope.inventory.group(Some(id)) {
            for (pin_id, pin) in &group.pins {
                candidates.insert(
                    pin_id.clone(),
                    Candidate {
                        target: Some(pin.target.clone()),
                        mapping: None,
                        historical: false,
                    },
                );
            }
        }
    }
    let mut rows = Vec::new();
    let mut edits = Vec::new();
    let mut owners = BTreeMap::new();
    let mut edit_targets: Vec<PathBuf> = Vec::new();
    for (
        id,
        Candidate {
            target,
            mapping,
            historical,
        },
    ) in candidates
    {
        let mut row = Row {
            id,
            target: target.clone(),
            previous: None,
            proposed: None,
            owner: None,
            release: None,
            comparison: None,
            blocker: None,
        };
        let result: Result<Edit> = (|| {
            let target = target
                .as_ref()
                .ok_or_else(|| invalid("No active mapping with a valid Home path."))?;
            let new_source = if new_selection.is_some() {
                let mapping = mapping
                    .as_ref()
                    .ok_or_else(|| invalid("Select an active file mapping."))?;
                let path = mapping_source(host, &selected_repo.path, mapping, target)?;
                row.proposed = Some(path.clone());
                if !mapping.requires.is_empty() {
                    return Err(invalid(format!(
                        "Requires {}. Review environment before applying this mapping.",
                        mapping.requires.join(", ")
                    )));
                }
                let entry = source_entry(&path, &protected)?;
                if entry.kind != Kind::Regular {
                    return Err(invalid("Checkout source is missing."));
                }
                Some((mapping.clone(), entry))
            } else {
                if mapping.as_ref().is_some_and(|m| m.mode != FileMode::Link)
                    || chosen.is_some()
                        && mapping.is_none()
                        && !historical
                        && scope.inventory.reservation(target).is_none()
                {
                    return Err(invalid("Secret and generated files are left as they are."));
                }
                None
            };
            let before = scope.before(target)?;
            row.previous.clone_from(&before.link_target);
            let (owner, proof, old_source, release) = scope.authority(
                &olds,
                &before,
                new_selection.is_none().then_some(row.id.as_str()),
            )?;
            row.owner = Some(owner.path.clone());
            let replacement = if let Some((mapping, source)) = new_source {
                row.comparison = Some(if old_source.kind == Kind::Missing {
                    Comparison::Unavailable
                } else if old_source.sha256 == source.sha256 {
                    Comparison::Same
                } else {
                    Comparison::Different
                });
                Replacement::Link {
                    mapping: Box::new(mapping),
                    source: Box::new(source),
                }
            } else {
                if old_source.kind != Kind::Regular {
                    return Err(invalid("Installed link points to a missing checkout file."));
                }
                Replacement::Copy
            };
            if edit_targets
                .iter()
                .any(|other| pins::overlap(target, other))
            {
                return Err(invalid("Another reviewed mapping overlaps this Home link."));
            }
            row.release = release;
            edit_targets.push(target.clone());
            owners.insert(owner.id.clone(), owner);
            Ok(Edit {
                before,
                owner: proof,
                old_source,
                replacement,
            })
        })();
        match result {
            Ok(edit) => edits.push(edit),
            Err(error) => row.blocker = Some(error.to_string()),
        }
        rows.push(row);
    }
    if owners.len() > 1 {
        blockers.push("Selected links belong to different repositories. Review each previous repository separately.".into());
    }
    if new_selection.is_some() && rows.iter().any(|row| row.blocker.is_some()) {
        blockers.push(
            "Some selected links cannot be taken over. Change the selection and review again."
                .into(),
        );
    }
    if edits.is_empty() {
        blockers.push("No verified installed links to change.".into());
    }
    let prepared = if owners.len() == 1 {
        let old = owners.into_values().next().unwrap();
        let pins = if edits
            .iter()
            .any(|edit| matches!(edit.owner, Ownership::Pin(_)))
        {
            let (group, entry) = pins::pin_record(host, &old.id)?;
            let group = group
                .filter(|group| Some(group) == scope.inventory.group(Some(&old.id)))
                .ok_or_else(|| invalid("Active pins changed. Review again."))?;
            same_filesystem(&entry.path, &entry.parents, &scope.state)?;
            Some((group, entry))
        } else {
            None
        };
        Some(Prepared {
            old,
            new: new_selection.is_some().then_some(selected_repo),
            edits,
            pins,
        })
    } else {
        None
    };
    let declarations: Vec<_> = manifests
        .iter()
        .map(|(id, manifest)| (id, manifest.as_ref().map(|(_, entry)| entry)))
        .collect();
    let binding = adoption::canonical(&(
        host,
        config,
        declarations,
        profile_rows,
        &rows,
        &blockers,
        &prepared,
    ))?;
    Ok(Preview {
        request,
        action,
        rows,
        blockers,
        prepared,
        binding,
    })
}

pub fn execute(host: &HostContext, lock: &WriterLock, approval: Approval) -> Result<String> {
    execute_with_observer(host, lock, approval, |_| Ok(()))
}

pub fn execute_with_observer(
    host: &HostContext,
    lock: &WriterLock,
    approval: Approval,
    observer: impl FnMut(&Event) -> Result<()>,
) -> Result<String> {
    lock.check_context(host)?;
    let fresh = preview(host, approval.0.request)?;
    if fresh.binding != approval.0.binding || !fresh.can_approve() {
        return Err(invalid("The reviewed links changed. Review again."));
    }
    crate::handoff_journal::execute(host, fresh.prepared.expect("approved preview"), observer)
}
