use crate::services::history as action_history;
use crate::services::{
    BootstrapApproval, BootstrapPreview, FileApproval, generated_recovery, generated_update,
    recovery::Status as RecoveryStatus, sync,
};
use dort_core::history::{Action as HistoryAction, Item as HistoryItem};
use dort_core::{
    Error, Result,
    adoption::Event,
    bootstrap,
    context::HostContext,
    generated::{
        ArchiveApproval, ArchiveKind, ArchiveReview, ConversionLocation, Convert, ConvertApproval,
        ConvertOutcome, UpdateAction, UpdateApproval, UpdateLocation, UpdateOutcome,
        pending_conversion, pending_update, preview_archive, recover_reviewed_conversion,
        recover_reviewed_update,
    },
    handoff, journal,
    local::LocalConfig,
    model::FileMode,
    observation::{self, Entry, Fingerprint},
    planner::{self, Plan, Request, UnmanageMode},
    recovery,
    state::WriterLock,
    template_files,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

mod updates;
pub use updates::Update;

#[derive(Clone)]
pub struct ManagedRow {
    pub outcome: Option<planner::Outcome>,
    pub id: String,
    pub mode: FileMode,
    pub source: Option<PathBuf>,
    pub target: PathBuf,
    pub state: &'static str,
    pub source_kind: &'static str,
    pub target_kind: &'static str,
    pub blockers: Vec<String>,
    pub pinned: Option<dort_core::pins::CommitOid>,
}

fn entry_kind(entry: Option<&dort_core::observation::Entry>) -> &'static str {
    use dort_core::observation::Kind;
    match entry.map(|e| &e.kind) {
        Some(Kind::Missing) => "Missing",
        Some(Kind::Regular) => "Regular file",
        Some(Kind::Directory) => "Directory",
        Some(Kind::Symlink) => "Symbolic link",
        Some(Kind::Special) => "Special file",
        None => "Unavailable",
    }
}
/// Read-only summary facts, never reconstructed from human report strings.
pub struct Overview {
    pub host: HostContext,
    pub registered: Option<bool>,
    pub registry_count: Option<usize>,
    pub configuration_error: Option<String>,
    pub files: Option<FileCounts>,
}
#[derive(Default)]
pub struct FileCounts {
    pub linked: usize,
    pub changes: usize,
    pub blocked: usize,
    pub plan_blocked: bool,
}
/// Declaration counts and last indexed observations, never a script run plan.
pub struct ScriptSummary {
    pub active_manual: usize,
    pub active_on_change: usize,
    pub inactive: usize,
    /// Active scripts with a successful, unsuccessful or absent latest record.
    pub last_attempts: Option<(usize, usize, usize)>,
}

impl ScriptSummary {
    fn read(
        host: &HostContext,
        root: &Path,
        registered: bool,
        profile_rows: &[dort_core::profiles::Row],
        declarations: &[dort_core::scripts::Declaration],
    ) -> Option<Self> {
        use dort_core::{profiles, scripts};
        if profile_rows.is_empty() {
            return None;
        }
        let profiles = profiles::active(profile_rows);
        let mut summary = Self {
            active_manual: 0,
            active_on_change: 0,
            inactive: 0,
            last_attempts: None,
        };
        let mut ids = Vec::new();
        for declaration in declarations {
            if !profiles::selected(&declaration.profiles, &profiles) {
                summary.inactive += 1;
            } else {
                match declaration.policy {
                    scripts::Policy::Manual => summary.active_manual += 1,
                    scripts::Policy::OnChange => summary.active_on_change += 1,
                }
                ids.push(declaration.id.clone());
            }
        }
        if registered
            && !ids.is_empty()
            && let Ok(Some(attempts)) =
                scripts::cached_latest_attempts(host, root, ids.iter().cloned())
        {
            let succeeded = attempts
                .values()
                .filter(|a| a.status == scripts::Status::Succeeded)
                .count();
            summary.last_attempts = Some((
                succeeded,
                attempts.len() - succeeded,
                ids.len() - attempts.len(),
            ));
        }
        Some(summary)
    }
}

pub type GeneratedRecovery = Option<std::result::Result<UpdateLocation, String>>;
pub type ConversionRecovery = Option<std::result::Result<ConversionLocation, String>>;

#[derive(Clone, PartialEq, Eq)]
struct DeclarationStamp(Option<Fingerprint>, Option<String>);

impl From<&Entry> for DeclarationStamp {
    fn from(entry: &Entry) -> Self {
        Self(entry.fingerprint.clone(), entry.sha256.clone())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DeclarationSources {
    repository: Option<PathBuf>,
    config: Option<DeclarationStamp>,
    manifest: Option<DeclarationStamp>,
}

impl DeclarationSources {
    fn local_config(host: &HostContext) -> Option<Entry> {
        observation::inspect(&host.local_config_path(), false).ok()
    }

    fn manifest(root: &Path) -> Option<DeclarationStamp> {
        let path = root.join("dort.toml");
        observation::inspect_manifest(&path)
            .or_else(|_| observation::inspect(&path, false))
            .ok()
            .as_ref()
            .map(DeclarationStamp::from)
    }
}

#[derive(Default)]
pub struct Data {
    pub overview: Option<Overview>,
    pub repository: Option<PathBuf>,
    pub known_roots: Vec<PathBuf>,
    pub profiles: Vec<String>,
    pub profile_rows: Vec<dort_core::profiles::Row>,
    pub profile_declarations: Option<dort_core::profiles::Profiles>,
    pub files: Vec<(String, String)>,
    pub managed: Vec<ManagedRow>,
    pub file_declarations: std::sync::Arc<[dort_core::model::ManagedFile]>,
    pub tools: Option<std::result::Result<Vec<dort_core::model::Tool>, String>>,
    pub scripts_summary: Option<ScriptSummary>,
    pub tools_source: Option<crate::services::declared_tools::Source>,
    pub(super) declaration_sources: Option<DeclarationSources>,
    pub files_error: Option<String>,
    pub history: Vec<journal::Diagnosis>,
    pub operation_history: Option<action_history::Snapshot>,
    pub environments: std::collections::BTreeMap<PathBuf, String>,
    pub history_error: Option<String>,
    pub generated_recovery: GeneratedRecovery,
    pub conversion_recovery: ConversionRecovery,
}
impl Data {
    pub fn tool_declarations(&self) -> &[dort_core::model::Tool] {
        self.tools
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map_or(&[], Vec::as_slice)
    }

    pub fn apply_tool_declaration(
        &mut self,
        outcome: dort_core::tools::declaration::Outcome,
    ) -> bool {
        use crate::services::declared_tools::Source;
        if self.repository.as_ref() != Some(&outcome.repository)
            || self.tools_source.as_ref()
                != Some(&Source::from_entries(
                    &outcome.before,
                    &outcome.local_config,
                ))
        {
            return false;
        }
        if let Some(applied) = outcome.applied {
            self.tools = Some(Ok(applied.tools));
            self.record_manifest_write(&applied.manifest, &outcome.local_config);
        }
        self.install_write_history(outcome.history);
        true
    }

    fn record_manifest_write(&mut self, manifest: &Entry, config: &Entry) {
        self.tools_source = Some(crate::services::declared_tools::Source::from_entries(
            manifest, config,
        ));
        if let Some(sources) = &mut self.declaration_sources {
            sources.manifest = Some(manifest.into());
        }
    }

    pub fn is_template(&self, index: usize) -> bool {
        self.managed
            .get(index)
            .is_some_and(|row| row.mode == FileMode::Template)
    }
}

pub fn diagnostic(error: &Error) -> String {
    match error {
        Error::Validation(issues) if !issues.is_empty() => issues.join("\n"),
        _ => error.to_string(),
    }
}

pub fn input_problem(error: &Error) -> Option<String> {
    match error {
        Error::Invalid(_) | Error::Validation(_) | Error::Parse(_) => Some(diagnostic(error)),
        Error::Io { path, source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            Some(format!(
                "Path not found. Check the path and try again.\n{}",
                path.display()
            ))
        }
        Error::Io { path, source, .. } if source.kind() == std::io::ErrorKind::NotADirectory => {
            Some(format!(
                "A folder in this path is a file. Correct the path and try again.\n{}",
                path.display()
            ))
        }
        _ => None,
    }
}

/// Preserve typed write blockers instead of reconstructing them from message text.
pub fn present(result: Result<Output>) -> std::result::Result<Output, String> {
    match result {
        Err(Error::RecoveryRequired(blocker)) => Ok(Output::RecoveryRequired(blocker)),
        other => other.map_err(|error| diagnostic(&error)),
    }
}

#[cfg(test)]
pub fn load(host: &HostContext, repository: Option<&Path>) -> Result<Data> {
    load_scoped(host, repository, &[])
}
#[cfg(test)]
pub fn load_scoped(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
) -> Result<Data> {
    load_scoped_with_progress(host, repository, requested, |_| {})
}

pub(super) fn load_scoped_with_progress(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
    mut progress: impl FnMut(&'static str),
) -> Result<Data> {
    progress("Reading declarations");
    let mut data = declarations(host, repository, requested);
    if let Some(root) = &data.repository {
        progress("Checking files");
        let status = file_status(host, root, requested, &data.file_declarations);
        data.install_files(status);
    }
    let recovery = RecoveryStatus::read_for_tui_with_progress(host, &mut progress);
    data.install_history(recovery);
    Ok(data)
}

pub(super) fn declarations(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
) -> Data {
    let config_source = DeclarationSources::local_config(host);
    let mut manifest_source = None;
    let mut overview = Overview {
        host: host.clone(),
        registered: None,
        registry_count: None,
        configuration_error: None,
        files: None,
    };
    let local = LocalConfig::load(host);
    let mut files_error = None;
    let mut known_roots = vec![];
    let mut profile_rows = vec![];
    let mut profile_declarations = None;
    let mut file_declarations = vec![];
    let mut selected = None;
    let mut tools = None;
    let mut scripts_summary = None;
    let mut tools_source = None;
    match local {
        Err(error) => {
            let error = diagnostic(&error);
            files_error = Some(format!("Configuration unavailable: {error}"));
            overview.configuration_error = Some(error);
        }
        Ok(local) => {
            overview.registry_count = Some(local.repositories.len());
            known_roots = local
                .repositories
                .values()
                .map(|record| record.root.clone())
                .collect();
            match local.select_repository(repository) {
                Err(error) => {
                    let error = diagnostic(&error);
                    files_error = Some(format!(
                        "{error}\nOpen Overview to choose, clone, create or attach a repository."
                    ));
                }
                Ok(root) => {
                    let registered = known_roots.contains(&root);
                    overview.registered = Some(registered);
                    selected = Some(root.clone());
                    manifest_source = DeclarationSources::manifest(&root);
                    tools = Some(
                        observation::read_manifest(&root.join("dort.toml"))
                            .map(|(manifest, entry)| {
                                manifest_source = Some((&entry).into());
                                tools_source = config_source.as_ref().map(|config| {
                                    crate::services::declared_tools::Source::from_entries(
                                        &entry, config,
                                    )
                                });
                                profile_rows = local
                                    .profile_rows(
                                        &manifest.profiles,
                                        host.platform,
                                        Some(&root),
                                        requested,
                                    )
                                    .unwrap_or_default();
                                scripts_summary = ScriptSummary::read(
                                    host,
                                    &root,
                                    registered,
                                    &profile_rows,
                                    &manifest.scripts,
                                );
                                profile_declarations = Some(manifest.profiles);
                                file_declarations = manifest.files;
                                manifest.tools
                            })
                            .map_err(|error| diagnostic(&error)),
                    );
                }
            }
        }
    }
    Data {
        overview: Some(overview),
        declaration_sources: Some(DeclarationSources {
            repository: selected.clone(),
            config: config_source.as_ref().map(DeclarationStamp::from),
            manifest: manifest_source,
        }),
        repository: selected,
        known_roots,
        profiles: dort_core::profiles::active(&profile_rows)
            .into_iter()
            .collect(),
        profile_rows,
        profile_declarations,
        file_declarations: file_declarations.into(),
        tools,
        scripts_summary,
        tools_source,
        files_error,
        ..Default::default()
    }
}

impl Data {
    pub(super) fn install_history(&mut self, recovery: RecoveryStatus) {
        (self.history, self.history_error) = history_rows(recovery.transactions);
        self.operation_history = recovery.operation_history;
        self.environments = recovery.environments;
        self.generated_recovery = recovery_notice(recovery.update);
        self.conversion_recovery = recovery_notice(recovery.conversion);
    }

    pub(super) fn install_files(&mut self, status: FileStatus) {
        self.files = status.files;
        self.managed = status.managed;
        self.files_error = status.error;
        self.profiles = status.profiles;
        if let Some(overview) = &mut self.overview {
            overview.files = status.summary;
        }
    }
}

#[derive(Default)]
pub(super) struct FileList {
    pub files: Vec<(String, String)>,
    pub managed: Vec<ManagedRow>,
}

pub(super) fn file_list(
    host: &HostContext,
    root: &Path,
    mappings: &[dort_core::model::ManagedFile],
) -> FileList {
    let mut list = FileList::default();
    append_unobserved(
        host,
        root,
        mappings,
        &mut list.files,
        &mut list.managed,
        Unobserved::Pending,
    );
    list
}

#[derive(Clone, Copy)]
enum Unobserved {
    Pending,
    Blocked,
    Inactive,
}

pub(super) struct FileStatus {
    files: Vec<(String, String)>,
    managed: Vec<ManagedRow>,
    profiles: Vec<String>,
    error: Option<String>,
    summary: Option<FileCounts>,
}

pub(super) fn file_status(
    host: &HostContext,
    root: &Path,
    requested: &[String],
    file_declarations: &[dort_core::model::ManagedFile],
) -> FileStatus {
    changed_status(
        host,
        root,
        requested,
        file_declarations,
        &Default::default(),
    )
}

fn changed_status(
    host: &HostContext,
    root: &Path,
    requested: &[String],
    file_declarations: &[dort_core::model::ManagedFile],
    unchanged: &std::collections::BTreeSet<String>,
) -> FileStatus {
    let mut files = vec![];
    let mut managed = vec![];
    let mut profiles = vec![];
    let mut files_error = None;
    let mut summary = None;
    match planner::observe_changes(host, root, requested, unchanged) {
        Err(error) => {
            let error = diagnostic(&error);
            files_error = Some(format!("Could not read files: {error}"));
        }
        Ok(snapshot) => {
            profiles = snapshot.active_profiles.iter().cloned().collect();
            let plan = planner::plan(snapshot);
            summary = Some(FileCounts::from_outcomes(
                plan.files.iter().map(|file| &file.outcome),
            ));
            for link in &plan.inputs.inactive_links {
                managed.push(ManagedRow {
                    outcome: None,
                    id: link.id.clone(),
                    mode: FileMode::Link,
                    source: Some(link.source.clone()),
                    target: link.target.clone(),
                    state: "No longer selected",
                    source_kind: "Repository source",
                    target_kind: "Symbolic link",
                    blockers: vec![],
                    pinned: None,
                });
                files.push((
                    link.id.clone(),
                    format!("No longer selected. Profiles: {}", link.profiles.join(", ")),
                ));
            }
            for (file, input) in plan.files.iter().zip(&plan.inputs.files) {
                managed.push(ManagedRow {
                    outcome: Some(file.outcome.clone()),
                    id: file.id.clone(),
                    mode: input.mapping.mode,
                    source: input.source_path.clone(),
                    target: input.target_path.clone(),
                    source_kind: entry_kind(input.source.as_ref()),
                    target_kind: entry_kind(input.destination.as_ref()),
                    state: if input.mapping.mode == dort_core::model::FileMode::Template {
                        "Template"
                    } else {
                        match file.outcome {
                            planner::Outcome::NoOp => "Linked",
                            planner::Outcome::Change => "Needs apply",
                            planner::Outcome::Blocked => "Blocked",
                        }
                    },
                    blockers: file.blockers.clone(),
                    pinned: input.pinned.clone(),
                });
                files.push((
                    file.id.clone(),
                    format!(
                        "{} [{:?}]\nSource: {:?} [{:?}]\nTarget: {:?} [{:?}]\n{}",
                        file.id,
                        file.outcome,
                        input.source_path,
                        input.source.as_ref().map(|e| &e.kind),
                        input.target_path,
                        input.destination.as_ref().map(|e| &e.kind),
                        file.blockers.join("\n")
                    ),
                ));
            }
        }
    }
    append_unobserved(
        host,
        root,
        file_declarations,
        &mut files,
        &mut managed,
        if files_error.is_some() {
            Unobserved::Blocked
        } else {
            Unobserved::Inactive
        },
    );
    if let Ok(pins) = dort_core::sync::status_for(host, root, |id| !unchanged.contains(id)) {
        for pin in pins {
            let index = managed.iter().position(|row| row.id == pin.id);
            let row = match index {
                Some(index) => &mut managed[index],
                None => {
                    files.push((
                        pin.id.clone(),
                        pin.problem.clone().unwrap_or_else(|| {
                            "Dort could not show the file settings for this pin.".into()
                        }),
                    ));
                    managed.push(ManagedRow {
                        outcome: None,
                        id: pin.id.clone(),
                        mode: FileMode::Link,
                        source: None,
                        target: pin.target.clone(),
                        state: "Blocked",
                        source_kind: "Saved copy",
                        target_kind: "Not checked",
                        blockers: vec![],
                        pinned: None,
                    });
                    managed.last_mut().unwrap()
                }
            };
            if row.pinned.is_none() {
                row.source = None;
            }
            row.pinned = Some(pin.active);
            if let Some(problem) = pin.problem {
                row.state = "Blocked";
                if !row.blockers.contains(&problem) {
                    row.blockers.push(problem);
                }
            } else if row.state == "Linked" {
                row.state = "Pinned";
            }
        }
    }

    FileStatus {
        files,
        managed,
        profiles,
        error: files_error,
        summary,
    }
}

fn append_unobserved(
    host: &HostContext,
    root: &Path,
    file_declarations: &[dort_core::model::ManagedFile],
    files: &mut Vec<(String, String)>,
    managed: &mut Vec<ManagedRow>,
    reason: Unobserved,
) {
    let observed: std::collections::HashSet<_> = files.iter().map(|(id, _)| id.as_str()).collect();
    let unobserved: Vec<_> = file_declarations
        .iter()
        .filter(|mapping| !observed.contains(mapping.id.as_str()))
        .collect();
    for mapping in unobserved {
        let source = mapping.source_for(host.platform).map(|p| root.join(p));
        let Ok(target) = host.target_path(&mapping.target, Some(root)) else {
            continue;
        };
        let state = match reason {
            Unobserved::Pending => "Checking...",
            Unobserved::Blocked => "Blocked",
            Unobserved::Inactive => "Not selected",
        };
        files.push((
            mapping.id.clone(),
            format!("{state}. Profiles: {}", mapping.profiles.join(", ")),
        ));
        managed.push(ManagedRow {
            outcome: None,
            id: mapping.id.clone(),
            mode: mapping.mode,
            source: if matches!(reason, Unobserved::Blocked) {
                None
            } else {
                source
            },
            target,
            state,
            source_kind: "Not checked",
            target_kind: "Not checked",
            blockers: vec![],
            pinned: None,
        });
    }
}

fn history_rows(
    result: Result<Vec<journal::Diagnosis>>,
) -> (Vec<journal::Diagnosis>, Option<String>) {
    match result {
        Ok(rows) => (rows, None),
        Err(error) => (vec![], Some(diagnostic(&error))),
    }
}

fn recovery_notice<T>(result: Result<Option<T>>) -> Option<std::result::Result<T, String>> {
    result
        .transpose()
        .map(|result| result.map_err(|error| diagnostic(&error)))
}

pub struct ApplyTakeoverPreview {
    pub handoff: handoff::Preview,
    pub apply: Option<dort_core::batch::Plan>,
}

#[derive(Clone)]
pub struct ApplyTakeoverSelection {
    pub repository: PathBuf,
    profiles: Vec<String>,
    pub blocked: BTreeSet<String>,
    pub remaining: Vec<String>,
}

impl ApplyTakeoverSelection {
    fn from_pending(pending: &Pending) -> Option<Self> {
        use dort_core::{batch, observation::Kind, planner::Outcome};
        let plans = match pending {
            Pending::Files(plan) if matches!(plan.inputs.request, Request::Apply) => {
                std::slice::from_ref(plan.as_ref())
            }
            Pending::Batch(plan)
                if plan.inputs.action == batch::Action::Apply && plan.blockers.is_empty() =>
            {
                &plan.items
            }
            _ => return None,
        };
        let inputs = &plans.first()?.inputs;
        let mut blocked = BTreeSet::new();
        let mut remaining = Vec::new();
        for plan in plans {
            for (file, input) in plan.files.iter().zip(&plan.inputs.files) {
                match file.outcome {
                    Outcome::Blocked => {
                        if input.pinned.is_some()
                            || !input.mapping.requires.is_empty()
                            || !input
                                .source
                                .as_ref()
                                .is_some_and(|s| s.kind == Kind::Regular)
                            || !input
                                .destination
                                .as_ref()
                                .is_some_and(|d| d.kind == Kind::Symlink)
                        {
                            return None;
                        }
                        blocked.insert(file.id.clone());
                    }
                    Outcome::Change => remaining.push(file.id.clone()),
                    Outcome::NoOp => {}
                }
            }
        }
        (!blocked.is_empty()
            && blocked.len() <= batch::MAX_FILES
            && remaining.len() <= batch::MAX_FILES)
            .then(|| Self {
                repository: inputs.repository.clone(),
                profiles: inputs.temporary_profiles.clone(),
                blocked,
                remaining,
            })
    }

    fn handoff(&self, host: &HostContext, local: &LocalConfig) -> Result<handoff::Preview> {
        let id = local
            .repositories
            .iter()
            .find(|(_, record)| {
                record.root == self.repository
                    || std::fs::canonicalize(&record.root).is_ok_and(|path| path == self.repository)
            })
            .map(|(id, _)| id.clone())
            .ok_or_else(|| Error::Invalid("Choose a registered repository.".into()))?;
        handoff::preview(
            host,
            handoff::Request::TakeOver {
                repository: id,
                profiles: self.profiles.clone(),
                ids: self.blocked.clone(),
            },
        )
    }

    fn review(self, host: &HostContext) -> Result<Pending> {
        let local = LocalConfig::load(host)?;
        let handoff = self.handoff(host, &local)?;
        if !handoff.can_approve() {
            return Err(Error::Invalid(
                "Some blocked links can no longer be taken over. Review Apply again.".into(),
            ));
        }
        let apply = if self.remaining.is_empty() {
            None
        } else {
            let snapshot = dort_core::batch::observe(
                host,
                &self.repository,
                &self.profiles,
                dort_core::batch::Request::Apply(self.remaining),
            )?;
            let plan = dort_core::batch::plan(snapshot);
            if plan.has_blockers() {
                return Err(Error::Invalid(
                    "Other Apply blockers remain. Resolve them before forcing takeover.".into(),
                ));
            }
            Some(plan)
        };
        Ok(Pending::ApplyTakeover(Box::new(ApplyTakeoverPreview {
            handoff,
            apply,
        })))
    }
}

fn file_review(host: &HostContext, local: &LocalConfig, pending: Pending) -> Output {
    if let Some(selection) = ApplyTakeoverSelection::from_pending(&pending)
        && selection
            .handoff(host, local)
            .is_ok_and(|p| p.can_approve())
    {
        Output::ApplyReview(pending, selection)
    } else {
        Output::Preview(pending)
    }
}

pub enum Pending {
    Scripts(Box<super::scripts::Review>),
    Sync(sync::Preview),
    Handoff(Box<handoff::Preview>),
    ApplyTakeover(Box<ApplyTakeoverPreview>),
    Secret(crate::services::secrets::Prepared),
    AddSecret(PathBuf, Box<dort_core::manifest_edit::Preview>),
    DeleteSecret(Box<dort_core::secrets::removal::Preview>),
    SecretSetup(PathBuf, super::secrets::Setup),
    FullCheck(Box<super::full_check::Preview>),
    Configuration(super::configuration::Preview),
    Environment(Box<dort_core::environment::Preview>),
    EnvironmentAbandon(Box<dort_core::environment::AbandonPreview>),
    Clone(Box<bootstrap::ClonePreview>),
    Profile(Box<dort_core::local::ProfilePreview>),
    ToolDeclaration(Box<dort_core::tools::declaration::Preview>),
    Ignore(dort_core::discovery_ignore::Preview),
    LocalInput(Box<dort_core::generated::local_inputs::Preview>),
    TemplateFile(Box<template_files::Preview>, PathBuf),
    GeneratedDeployment(Box<dort_core::generated::Deployment>),
    GeneratedUpdate(Box<dort_core::generated::Update>),
    GeneratedRecovery(UpdateLocation),
    GeneratedArchive(Box<ArchiveReview>),
    Conversion(Box<Convert>),
    ConversionRecovery(ConversionLocation),
    GeneratedDelete(Box<dort_core::manifest_edit::Preview>),
    Files(Box<Plan>),
    Batch(Box<dort_core::batch::Plan>),
    Init(Box<BootstrapPreview>),
    Backup(Box<dort_core::backups::Preview>),
    BackupVersion(Box<dort_core::backups::VersionReview>),
    Rollback(recovery::Preview),
    Resolve(Box<recovery::ResolvePreview>, String),
    Bootstrap(bootstrap::RecoveryPreview),
}
impl Pending {
    /// The operation title and confirmation label are deliberately separate: a
    /// review is not permission to execute until its own approval is accepted.
    pub fn review_title(&self) -> &'static str {
        match self {
            Self::Scripts(p) => p.title(),
            Self::Sync(p) => p.label(),
            Self::Handoff(p) => p.action().label(),
            Self::ApplyTakeover(_) => "Review force take over and apply",
            Self::Secret(p) => p.label(),
            Self::AddSecret(..) => "Review secret declaration",
            Self::DeleteSecret(_) => "Review secret deletion",
            Self::SecretSetup(_, p) => p.label(),
            Self::FullCheck(_) => "Review checks",
            Self::Configuration(p) => p.label(),
            Self::Environment(p) if p.has_script_review() => "Review environment script run",
            Self::Environment(_) => "Review environment",
            Self::EnvironmentAbandon(_) => "Review abandon environment run",
            Self::Clone(_) => "Review clone repository",
            Self::Profile(_) => "Review profile choice",
            Self::ToolDeclaration(p) => match p.change {
                None => "Review add tool declaration",
                Some(dort_core::tools::declaration::Change::Edit) => "Review edit tool declaration",
                Some(dort_core::tools::declaration::Change::Remove) => {
                    "Review remove tool declaration"
                }
            },
            Self::Ignore(_) => "Review ignored paths",
            Self::LocalInput(_) => "Review local input",
            Self::TemplateFile(..) => "Review template source change",
            Self::GeneratedDeployment(_) => "Review generated file deployment",
            Self::GeneratedUpdate(p) => match p.action() {
                UpdateAction::Update => "Review generated update",
                UpdateAction::Replace => "Review generated replacement",
                UpdateAction::Recreate => "Review generated recreation",
            },
            Self::GeneratedRecovery(_) => "Review generated recovery",
            Self::GeneratedArchive(_) => "Archive generated record",
            Self::Conversion(_) => "Review file conversion",
            Self::ConversionRecovery(_) => "Review conversion recovery",
            Self::GeneratedDelete(_) => "Review generated file removal",
            Self::Files(p) => super::review::file_action(&p.inputs.request),
            Self::Batch(p) => match p.inputs.action {
                dort_core::batch::Action::Adopt => "Review selected file adoption",
                dort_core::batch::Action::Apply => "Review selected file apply",
                dort_core::batch::Action::Keep => "Review selected file unmanage",
                dort_core::batch::Action::Remove => "Review selected file deletion",
            },
            Self::Init(p) if p.report.create => "Review create repository",
            Self::Init(_) => "Review attach repository",
            Self::Backup(_) => "Review private copy",
            Self::BackupVersion(_) => "Compare saved version",
            Self::Rollback(_) => "Review undo operation",
            Self::Resolve(..) => "Keep current files",
            Self::Bootstrap(_) => "Review repository setup recovery",
        }
    }
    pub fn report(&self) -> Result<String> {
        Ok(match self {
            Self::Scripts(p) => p.human(),
            Self::Sync(preview) => preview.human(),
            Self::Handoff(preview) => super::review::handoff_report(preview),
            Self::ApplyTakeover(preview) => {
                super::review::apply_takeover_report(&preview.handoff, preview.apply.as_ref())
            }
            Self::Secret(prepared) => crate::services::secrets::review(prepared),
            Self::AddSecret(_, preview) => preview.human(),
            Self::DeleteSecret(preview) => crate::services::presentation::safe(&preview.human()),
            Self::SecretSetup(root, setup) => setup.report(root),
            Self::ToolDeclaration(p) => crate::services::declaration::report(p),
            Self::Ignore(preview) => preview.human(),
            Self::LocalInput(p) => crate::services::presentation::local_input_review(p.review()),
            Self::TemplateFile(p, _) => crate::services::template_files::review(p.review()),
            Self::GeneratedDeployment(p) => {
                crate::services::presentation::generated_deployment(p.review())
            }
            Self::GeneratedUpdate(p) => generated_update::review(&p.review())?,
            Self::GeneratedRecovery(location) => generated_update::recovery_review(location),
            Self::GeneratedArchive(review) => generated_recovery::archive_review(review),
            Self::Conversion(p) => crate::services::generated_convert::review(&p.review())?,
            Self::GeneratedDelete(p) => crate::services::presentation::safe(&p.human()),
            Self::ConversionRecovery(location) => {
                crate::services::generated_convert::recovery_review(location)
            }
            Self::Profile(p) => p.human(),
            Self::Configuration(p) => p.human(),
            Self::Environment(p) => p.human(),
            Self::FullCheck(p) => p.human(),
            Self::EnvironmentAbandon(p) => p.human(),
            Self::Clone(p) => p.human(),
            Self::Batch(plan)
                if matches!(
                    plan.inputs.action,
                    dort_core::batch::Action::Keep | dort_core::batch::Action::Remove
                ) =>
            {
                super::review::unmanage_batch_report(plan)
            }
            Self::Batch(plan) => plan.human(),
            Self::Files(plan) => super::review::files_report(plan),
            Self::Init(preview) => format!(
                "{} local repository\nPath: {:?}\nRepository ID: {}\n\nEffects:\n- {}\n\nThe change is saved only after approval.\nA failure keeps private records; open History → 3 Interruptions.\nExisting dotfiles stay in place.",
                if preview.report.create {
                    "Create"
                } else {
                    "Attach"
                },
                preview.report.repository,
                preview.report.repository_id,
                preview.report.effects.join("\n- ")
            ),
            Self::Backup(preview) => format!(
                "Copy {}\nCreate a private file (0600). Existing files stay in place.\n\nNew file: {:?}\nSaved from: {}\nBackup: {:?}{}",
                preview.backup().kind().label().to_lowercase(),
                preview.target(),
                preview.backup().context(),
                preview.backup().source(),
                if preview.backup().kind() == dort_core::backups::Kind::EncryptedSecret {
                    "\nThe copy stays encrypted. Use age and a matching identity to decrypt in a private folder. Keep the identity and plaintext private."
                } else {
                    ""
                }
            ),
            Self::BackupVersion(review) => crate::services::drift_diff::saved_version(review),
            Self::Resolve(preview, _) => preview.changes().join("\n"),
            Self::Rollback(preview) => {
                let mut text = preview.title().to_owned();
                if preview.changes().is_empty() {
                    text.push_str("\nNo live files will change.");
                } else {
                    text.push_str("\n\nChanges to undo if still in place:\n");
                    text.push_str(&preview.changes().join("\n"));
                }
                if matches!(preview.journal_schema, 5 | 6) {
                    text.push_str(
                        "\n\nDort restores the entire previous dort.toml. Installed packages stay.",
                    );
                }
                text.push_str("\nPrivate backups stay.");
                text
            }
            Self::Bootstrap(preview) => format!(
                "{} repository setup\nRepository: {:?}\nRepository ID: {}\nOperation ID: {}\nHistory head: {}\nRepository published: {}\nRegistration published: {}\nEffects:\n- {}\n\nAbandon keeps the published repository, registration and private files.\nResume continues the saved setup; later changes can block it. Finish or abandon it before another create or attach. Existing dotfiles stay in place.",
                match preview.action {
                    bootstrap::RecoveryAction::Resume => "Resume",
                    bootstrap::RecoveryAction::Abandon => "Abandon",
                },
                preview.repository,
                preview.repository_id,
                preview.transaction_id,
                preview.journal_head_sha256,
                preview.repository_published,
                preview.registration_published,
                preview.effects.join("\n- ")
            ),
        })
    }
    pub fn confirmation_label(&self) -> &'static str {
        if !self.sensitive_name_ids().is_empty() {
            return "Review sensitive names";
        }
        match self {
            Self::Scripts(p) => p.label(),
            Self::Sync(preview) => preview.label(),
            Self::Handoff(preview) => preview.action().label(),
            Self::ApplyTakeover(_) => "Force take over and apply",
            Self::Secret(prepared) => prepared.label(),
            Self::AddSecret(..) => "Save name and path",
            Self::DeleteSecret(_) => "Delete secret",
            Self::SecretSetup(_, setup) => setup.label(),
            Self::Clone(_) => "Clone and register",
            Self::Environment(p) if p.has_script_review() => "Run reviewed script",
            Self::Environment(_) => "Run environment",
            Self::FullCheck(_) => "Run checks",
            Self::EnvironmentAbandon(_) => "Abandon environment run",
            Self::Profile(_) => "Save profile choice",
            Self::LocalInput(p) if p.review().proposed.is_none() => "Clear local input",
            Self::LocalInput(_) => "Save local input",
            Self::TemplateFile(p, _) => match p.review().action {
                template_files::Action::Create => "Create template file",
                template_files::Action::Edit => "Save template file",
                template_files::Action::Delete => "Delete template file",
            },
            Self::GeneratedDeployment(_) => "Deploy generated file",
            Self::GeneratedUpdate(p) => generated_update::confirmation_label(p.action()),
            Self::GeneratedRecovery(location) => generated_update::recovery_label(location.action),
            Self::GeneratedArchive(_) => "Enter operation ID",
            Self::Backup(_) => "Create private copy",
            Self::BackupVersion(_) => "Restore this version",
            Self::Rollback(_) => "Undo operation",
            Self::Resolve(..) => "Keep current files",
            Self::Conversion(_) => crate::services::generated_convert::CONFIRMATION_LABEL,
            Self::GeneratedDelete(_) => crate::services::generated_delete::CONFIRMATION_LABEL,
            Self::ConversionRecovery(_) => crate::services::generated_convert::RECOVERY_LABEL,
            Self::Configuration(p) => p.label(),
            Self::ToolDeclaration(p) => match p.change {
                Some(dort_core::tools::declaration::Change::Remove) => "Remove declaration",
                _ => "Save declaration",
            },
            _ if self.requires_plain_text_confirmation() => "Adopt plain text",
            _ if self.adoption() => "Adopt all",
            _ => "Confirm changes",
        }
    }
    pub fn adoption(&self) -> bool {
        match self {
            Self::Files(p) => matches!(p.inputs.request, Request::Adopt { .. }),
            Self::Batch(p) => p.inputs.action == dort_core::batch::Action::Adopt,
            _ => false,
        }
    }
    pub fn requires_plain_text_confirmation(&self) -> bool {
        match self {
            Self::Files(plan) => plan.requires_plain_text_confirmation(),
            Self::Batch(plan) => plan.requires_plain_text_confirmation(),
            _ => false,
        }
    }
    pub fn review_len(&self) -> Option<usize> {
        match self {
            Self::Files(p) => Some(p.files.len()),
            Self::Batch(p) => Some(p.items.iter().map(|i| i.files.len()).sum()),
            _ => None,
        }
    }
    pub fn removal_id(&self) -> Option<&str> {
        match self {
            Self::Files(plan) => match &plan.inputs.request {
                Request::Unmanage {
                    id,
                    mode: UnmanageMode::Remove,
                    ..
                } => Some(id),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn blocked(&self) -> bool {
        match self {
            Self::Sync(preview) => preview.blocked(),
            Self::Handoff(preview) => !preview.can_approve(),
            Self::ApplyTakeover(preview) => {
                !preview.handoff.can_approve()
                    || preview
                        .apply
                        .as_ref()
                        .is_some_and(|plan| plan.has_blockers())
            }
            Self::Files(plan) => plan.has_blockers(),
            Self::Batch(plan) => plan.has_blockers(),
            Self::Environment(p) => p.blocked(),
            Self::BackupVersion(review) => !review.can_restore(),
            Self::Secret(prepared) => {
                prepared.review().action == dort_core::secrets::SecretAction::Unchanged
            }
            _ => false,
        }
    }
    pub fn sensitive_name_ids(&self) -> Vec<String> {
        match self {
            Self::Files(plan) => plan.sensitive_name_ids().map(str::to_owned).collect(),
            Self::Batch(plan) => plan.sensitive_name_ids().map(str::to_owned).collect(),
            Self::ApplyTakeover(preview) => preview
                .apply
                .iter()
                .flat_map(dort_core::batch::Plan::sensitive_name_ids)
                .map(str::to_owned)
                .collect(),
            _ => vec![],
        }
    }

    pub fn approve(self, removal: Option<&str>, confirmed_names: &[String]) -> Result<Approved> {
        match self {
            Self::Scripts(p) => Ok(Approved::Scripts(Box::new(p.approve()))),
            Self::Sync(preview) => preview.approve().map(Approved::Sync),
            Self::Handoff(preview) => handoff::Approval::from_preview(*preview)
                .map(|approval| Approved::Handoff(Box::new(approval))),
            Self::ApplyTakeover(preview) => {
                let ApplyTakeoverPreview { handoff, apply } = *preview;
                let apply = apply
                    .map(|plan| {
                        dort_core::batch::Approval::from_sensitive_name_plan(plan, confirmed_names)
                    })
                    .transpose()?
                    .map(Box::new);
                let handoff = handoff::Approval::from_preview(handoff)?;
                Ok(Approved::ApplyTakeover {
                    handoff: Box::new(handoff),
                    apply,
                })
            }
            Self::Secret(prepared) => Ok(Approved::Secret(prepared.approve())),
            Self::AddSecret(root, preview) => {
                let id = preview
                    .added_secret()
                    .expect("secret declaration")
                    .id
                    .clone();
                Ok(Approved::AddSecret(root, id, Box::new(preview.approve())))
            }
            Self::DeleteSecret(preview) => Ok(Approved::DeleteSecret(
                preview.repository().to_owned(),
                Box::new(preview.approve()),
            )),
            Self::SecretSetup(root, setup) => Ok(Approved::SecretSetup(root, setup)),
            Self::ToolDeclaration(p) => dort_core::tools::declaration::Approval::from_preview(*p)
                .map(|a| Approved::ToolDeclaration(Box::new(a))),
            Self::Ignore(preview) => Ok(Approved::Ignore(preview.approve())),
            Self::LocalInput(p) => Ok(Approved::LocalInput(Box::new(p.approve()))),
            Self::TemplateFile(p, root) => Ok(Approved::TemplateFile(Box::new(p.approve()), root)),
            Self::GeneratedDeployment(p) => {
                Ok(Approved::GeneratedDeployment(Box::new(p.approve())))
            }
            Self::GeneratedUpdate(p) => Ok(Approved::GeneratedUpdate(Box::new(p.approve()))),
            Self::GeneratedRecovery(location) => Ok(Approved::GeneratedRecovery(location)),
            Self::GeneratedArchive(review) => review
                .approve(removal.unwrap_or_default())
                .map(|approval| Approved::GeneratedArchive(Box::new(approval))),
            Self::Conversion(p) => Ok(Approved::Conversion(Box::new(p.approve()))),
            Self::GeneratedDelete(p) => {
                let removal = p.removal().cloned().ok_or_else(|| {
                    Error::Invalid("Dort could not prepare this deletion. Review again.".into())
                })?;
                Ok(Approved::GeneratedDelete(Box::new(p.approve()), removal))
            }
            Self::ConversionRecovery(location) => Ok(Approved::ConversionRecovery(location)),
            Self::Profile(p) => Ok(Approved::Profile(Box::new(p.approve()))),
            Self::Configuration(p) => Ok(Approved::Configuration(p.approve())),
            Self::Environment(p) => Ok(Approved::Environment(Box::new(if p.has_script_review() {
                p.approve_script()?
            } else {
                p.approve()?
            }))),
            Self::FullCheck(p) => Ok(Approved::FullCheck(Box::new(p.approve()))),
            Self::EnvironmentAbandon(p) => Ok(Approved::EnvironmentAbandon(Box::new(p.approve()))),
            Self::Clone(p) => {
                let root = p.destination().to_owned();
                Ok(Approved::Clone(Box::new(p.approve()), root))
            }
            Self::Batch(plan) => {
                let approval = if plan.requires_plain_text_confirmation() {
                    dort_core::batch::Approval::from_plain_text_plan(*plan)
                } else {
                    dort_core::batch::Approval::from_sensitive_name_plan(*plan, confirmed_names)
                };
                approval.map(|a| Approved::Batch(Box::new(a)))
            }
            Self::Files(plan) => {
                let approval = if plan.requires_plain_text_confirmation() {
                    FileApproval::from_plain_text_plan(*plan)
                } else if matches!(plan.inputs.request, Request::Apply) {
                    FileApproval::from_sensitive_name_plan(*plan, confirmed_names)
                } else {
                    FileApproval::from_plan(*plan, removal)
                };
                approval.map(|a| Approved::Files(Box::new(a)))
            }
            Self::Init(preview) => {
                let root = preview.report.repository.clone();
                Ok(Approved::Init(Box::new((*preview).approve()?), root))
            }
            Self::Backup(p) => Ok(Approved::Backup(Box::new(p.approve()))),
            Self::BackupVersion(review) => review
                .approve()
                .map(|approval| Approved::BackupRestore(Box::new(approval))),
            Self::Rollback(p) => {
                let tid = p.transaction_id.clone();
                recovery::Approval::from_preview(p)
                    .map(|approval| Approved::Rollback(approval, tid))
            }
            Self::Resolve(preview, confirmation) => {
                let id = preview.operation_id().to_owned();
                preview
                    .approve(&confirmation)
                    .map(|approval| Approved::Resolve(Box::new(approval), id))
            }
            Self::Bootstrap(p) => {
                let tid = p.transaction_id.clone();
                bootstrap::RecoveryApproval::from_preview(p)
                    .map(|approval| Approved::Bootstrap(approval, tid))
            }
        }
    }
}

pub enum Approved {
    Scripts(Box<super::scripts::Approval>),
    Sync(sync::Approval),
    Handoff(Box<handoff::Approval>),
    ApplyTakeover {
        handoff: Box<handoff::Approval>,
        apply: Option<Box<dort_core::batch::Approval>>,
    },
    Secret(crate::services::secrets::Approval),
    AddSecret(PathBuf, String, Box<dort_core::manifest_edit::Approval>),
    DeleteSecret(PathBuf, Box<dort_core::secrets::removal::Approval>),
    SecretSetup(PathBuf, super::secrets::Setup),
    FullCheck(Box<super::full_check::Approval>),
    Configuration(super::configuration::Approval),
    Environment(Box<dort_core::environment::Approval>),
    EnvironmentAbandon(Box<dort_core::environment::AbandonApproval>),
    Clone(Box<bootstrap::CloneApproval>, PathBuf),
    Profile(Box<dort_core::local::ProfileApproval>),
    ToolDeclaration(Box<dort_core::tools::declaration::Approval>),
    Ignore(dort_core::discovery_ignore::Approval),
    LocalInput(Box<dort_core::generated::local_inputs::Approval>),
    TemplateFile(Box<template_files::Approval>, PathBuf),
    GeneratedDeployment(Box<dort_core::generated::Approval>),
    GeneratedUpdate(Box<UpdateApproval>),
    GeneratedRecovery(UpdateLocation),
    GeneratedArchive(Box<ArchiveApproval>),
    Conversion(Box<ConvertApproval>),
    ConversionRecovery(ConversionLocation),
    GeneratedDelete(
        Box<dort_core::manifest_edit::Approval>,
        dort_core::manifest_edit::FileRemoval,
    ),
    Files(Box<FileApproval>),
    Batch(Box<dort_core::batch::Approval>),
    Init(Box<BootstrapApproval>, PathBuf),
    Backup(Box<dort_core::backups::Approval>),
    BackupRestore(Box<dort_core::backups::RestoreApproval>),
    Rollback(recovery::Approval, String),
    Resolve(Box<recovery::ResolveApproval>, String),
    Bootstrap(bootstrap::RecoveryApproval, String),
}
pub struct Completion {
    pub operation: &'static str,
    pub update: Update,
    pub transaction_id: Option<String>,
    pub repository: Option<PathBuf>,
}
impl Approved {
    fn history_action(
        &self,
        repository: Option<&Path>,
    ) -> Option<(HistoryAction, Option<PathBuf>, Vec<HistoryItem>)> {
        use HistoryAction as A;
        let mut root = None;
        let mut items = vec![];
        let action = match self {
            Self::Scripts(p) => {
                return p
                    .journal_action()
                    .map(|(action, root)| (action, Some(root), vec![]));
            }
            Self::FullCheck(_)
            | Self::Backup(_)
            | Self::BackupRestore(_)
            | Self::Resolve(..)
            | Self::Configuration(super::configuration::Approval::ResetLocal(_)) => return None,
            Self::Sync(_) | Self::Handoff(_) | Self::ApplyTakeover { .. } => A::Sync,
            Self::SecretSetup(_, super::secrets::Setup::Key) => A::SetupKey,
            Self::SecretSetup(path, _) => {
                root = Some(path.clone());
                A::AddRecipient
            }
            Self::AddSecret(path, id, _) => {
                root = Some(path.clone());
                items.push(HistoryItem::Id(id.clone()));
                A::AddSecret
            }
            Self::DeleteSecret(path, _) => {
                root = Some(path.clone());
                A::DeleteSecret
            }
            Self::Secret(_) => A::SecretChange,
            Self::Configuration(super::configuration::Approval::Compose(_)) => A::GeneratedChange,
            Self::Configuration(_) | Self::Profile(_) | Self::Ignore(_) | Self::LocalInput(_) => {
                A::SettingsChange
            }
            Self::ToolDeclaration(_) => A::ToolDeclaration,
            Self::Environment(_) => A::EnvironmentRun,
            Self::Clone(_, path) | Self::Init(_, path) => {
                root = Some(path.clone());
                A::RepositorySetup
            }
            Self::TemplateFile(_, path) => {
                root = Some(path.clone());
                A::TemplateChange
            }
            Self::GeneratedDeployment(_) | Self::GeneratedUpdate(_) | Self::Conversion(_) => {
                A::GeneratedChange
            }
            Self::GeneratedDelete(_, removal) => {
                items.push(HistoryItem::Id(removal.id.clone()));
                A::GeneratedChange
            }
            Self::GeneratedRecovery(location) => {
                items.push(HistoryItem::Path(location.destination.clone()));
                A::Recovery
            }
            Self::ConversionRecovery(location) => {
                items.push(HistoryItem::Path(location.destination.clone()));
                A::Recovery
            }
            Self::EnvironmentAbandon(_) | Self::GeneratedArchive(_) => A::Recovery,
            Self::Rollback(_, id) | Self::Bootstrap(_, id) => {
                items.push(HistoryItem::Id(id.clone()));
                if matches!(self, Self::Rollback(..)) {
                    A::Undo
                } else {
                    A::Recovery
                }
            }
            Self::Files(_) | Self::Batch(_) => A::FileChange,
        };
        if matches!(
            self,
            Self::Files(_)
                | Self::Batch(_)
                | Self::Configuration(super::configuration::Approval::Compose(_))
        ) {
            root = root.or_else(|| repository.map(Path::to_owned));
        }
        Some((action, root, items))
    }
}

fn record_output(output: &Output, action: HistoryAction) {
    use dort_core::history::{Outcome, outcome, unchanged};
    match output {
        Output::ScriptFinished(_, _, true, _) => outcome(Outcome::Partial),
        Output::EnvironmentRun(run) => action_history::environment(run),
        Output::TemplateWritten(result, _) => action_history::template(result),
        Output::SecretSaved(result) => action_history::secret(result),
        Output::GeneratedUpdated(Some(result)) => {
            action_history::updated(result, matches!(action, HistoryAction::Recovery))
        }
        Output::ConversionDone(Some(result)) => action_history::converted(result),
        Output::GeneratedDeployed(Ok(result)) => action_history::deployed(result),
        Output::GeneratedUpdated(None)
        | Output::ConversionDone(None)
        | Output::LocalInputSaved(false)
        | Output::Completed(Completion {
            update: Update::Files(None),
            ..
        }) => unchanged(),
        Output::Completed(Completion {
            update: Update::Tools(change),
            ..
        }) if change.applied.is_none() => unchanged(),
        Output::GeneratedDeployed(Err(_)) => outcome(Outcome::Failed),
        Output::ComposeFinished(result)
            if matches!(
                result.as_ref(),
                dort_core::generated::compose::Outcome::MappingNotWritten { .. }
            ) =>
        {
            outcome(Outcome::Partial)
        }
        Output::CloneNeedsRepair { .. } => outcome(Outcome::Partial),
        Output::Cleanup(result) => action_history::cleanup(result),
        _ => {}
    }
}

impl Approved {
    pub fn needs_terminal(&self) -> bool {
        match self {
            Self::Scripts(p) => p.needs_terminal(),
            Self::Environment(p) => p.needs_terminal(),
            _ => false,
        }
    }
    pub fn execute(
        self,
        host: &HostContext,
        mut observer: impl FnMut(&Event) -> Result<()>,
        step_observer: impl FnMut(&dort_core::environment::StepEvent) -> Result<()>,
        installation_observer: impl FnMut(&str, dort_core::tools::install::Event),
        mut work_observer: impl FnMut(&str, Option<(usize, usize)>),
    ) -> Result<Output> {
        let mut update = Update::Reload;
        let (operation, transaction_id, repository) = match self {
            Self::Scripts(p) => {
                work_observer(p.label(), None);
                return p.execute(host);
            }
            Self::Sync(approval) => match approval {
                sync::Approval::Fetch(approval) => {
                    work_observer("Fetching from remote", None);
                    return approval.execute().map(Output::Incoming);
                }
                sync::Approval::Cleanup(approval) => {
                    work_observer("Cleaning up old versions", None);
                    return approval.execute().map(Output::Cleanup);
                }
                sync::Approval::Change(approval) => {
                    work_observer("Checking pinned version state", None);
                    let result = approval.execute_with_observer(observer)?;
                    let operation = match result.review.action {
                        dort_core::sync::Action::SwitchToLive => "Switch to live",
                        dort_core::sync::Action::RestoreVersion => sync::RESTORE_LABEL,
                        _ => "Pinned version change",
                    };
                    let id = result.transaction_id.clone();
                    if id.is_some() {
                        update = Update::Pins(Box::new(result));
                    }
                    (operation, id, None)
                }
            },
            Self::Handoff(approval) => {
                work_observer("Checking links and pins for handoff", None);
                let lock = WriterLock::acquire(host)?;
                let operation = approval.action().label();
                let transaction = handoff::execute_with_observer(host, &lock, *approval, observer)?;
                (operation, Some(transaction), None)
            }
            Self::ApplyTakeover { handoff, apply } => {
                work_observer("Checking takeover and remaining file changes", None);
                let lock = WriterLock::acquire(host)?;
                let transaction =
                    handoff::execute_with_observer(host, &lock, *handoff, &mut observer)?;
                dort_core::history::effect();
                let applied = apply
                    .map(|approval| {
                        dort_core::batch::execute_with_metadata(
                            host,
                            &lock,
                            *approval,
                            &mut observer,
                        )
                    })
                    .transpose()?
                    .flatten();
                return Ok(Output::Completed(Completion {
                    operation: "Force take over and apply",
                    update: Update::Reload,
                    transaction_id: applied
                        .as_ref()
                        .map(|write| write.transaction_id.clone())
                        .or(Some(transaction)),
                    repository: None,
                }));
            }
            Self::Secret(approval) => {
                return approval
                    .execute_with_progress(|label| work_observer(label, None))
                    .map(Output::SecretSaved);
            }
            Self::AddSecret(root, id, approval) => {
                approval.execute_with_progress(host, |label| work_observer(label, None))?;
                let mut page = super::secrets::Page::load(host, &root)?;
                page.select_id(&id);
                return Ok(Output::Secrets(Box::new(page)));
            }
            Self::DeleteSecret(root, approval) => {
                let backup = approval.execute_with_progress(|label| work_observer(label, None))?;
                let page = super::secrets::Page::load(host, &root)?;
                return Ok(Output::SecretDeleted(Box::new(page), backup));
            }
            Self::SecretSetup(root, setup) => {
                work_observer("Saving secret settings", None);
                return setup.execute(host, &root);
            }
            Self::Configuration(super::configuration::Approval::Registry(p)) => {
                let label = p.label();
                work_observer(label, None);
                (label, None, p.execute(host)?)
            }
            Self::Configuration(super::configuration::Approval::ResetLocal(p)) => {
                work_observer("Saving the original configuration", None);
                return p.execute(host).map(Output::LocalConfigReset);
            }
            Self::Configuration(super::configuration::Approval::Repair(p)) => {
                let backup = p
                    .execute_with_progress(host, |label| work_observer(label, None))?
                    .expect("a repair changes the manifest");
                return Ok(Output::ManifestRepaired(backup));
            }
            Self::Configuration(super::configuration::Approval::Manifest(p)) => {
                let backup = p.execute_with_progress(host, |label| work_observer(label, None))?;
                let id = backup
                    .as_deref()
                    .and_then(Path::parent)
                    .and_then(Path::file_name)
                    .and_then(|id| id.to_str())
                    .map(str::to_owned);
                update = Update::Mappings;
                ("Manifest change", id, None)
            }
            Self::Configuration(super::configuration::Approval::Compose(p)) => {
                work_observer("Saving generated file", None);
                return p
                    .execute(host)
                    .map(|outcome| Output::ComposeFinished(Box::new(outcome)));
            }
            Self::Environment(p) => {
                work_observer("Checking environment inputs", None);
                return p
                    .execute(host, observer, step_observer, installation_observer)
                    .map(Output::EnvironmentRun);
            }
            Self::FullCheck(p) => {
                work_observer("Validating tool declarations", None);
                return p.execute_with_progress(host, work_observer);
            }
            Self::EnvironmentAbandon(p) => {
                work_observer("Abandoning environment run", None);
                return p.execute(host).map(Output::EnvironmentRun);
            }
            Self::ToolDeclaration(a) => {
                work_observer("Checking tool declaration and manifest", None);
                let lock = WriterLock::acquire(host)?;
                let result = dort_core::tools::declaration::execute_with_metadata(
                    host, &lock, *a, observer,
                )?;
                let id = result
                    .applied
                    .as_ref()
                    .map(|edit| edit.transaction_id.clone());
                update = Update::Tools(Box::new(result));
                ("Tool declaration", id, None)
            }
            Self::Clone(p, root) => {
                work_observer("Cloning repository", None);
                match p.execute_with_result(host)? {
                    bootstrap::CloneResult::Registered(_) => {
                        ("Clone and register", None, Some(root))
                    }
                    bootstrap::CloneResult::InvalidManifest { repository, reason } => {
                        return Ok(Output::CloneNeedsRepair { repository, reason });
                    }
                }
            }
            Self::Profile(p) => {
                work_observer("Saving profile choice", None);
                p.execute(host)?;
                update = Update::Mappings;
                ("Save profile choice", None, None)
            }
            Self::Ignore(approval) => {
                work_observer("Saving discovery preferences", None);
                approval.execute(host, false)?;
                ("Discovery preferences", None, None)
            }
            Self::LocalInput(approval) => {
                work_observer("Saving local input", None);
                return approval.execute().map(Output::LocalInputSaved);
            }
            Self::TemplateFile(approval, root) => {
                let outcome =
                    approval.execute_with_progress(host, |label| work_observer(label, None))?;
                let rows = template_files::list(host, &root).map_err(|error| diagnostic(&error));
                return Ok(Output::TemplateWritten(outcome, rows));
            }
            Self::GeneratedDeployment(approval) => {
                work_observer("Deploying generated file", None);
                return match approval.execute() {
                    Err(error @ Error::RecoveryRequired(_)) => Err(error),
                    result => Ok(Output::GeneratedDeployed(
                        result.map_err(|error| diagnostic(&error)),
                    )),
                };
            }
            Self::GeneratedUpdate(approval) => {
                work_observer("Updating generated file", None);
                return approval
                    .execute()
                    .map(|outcome| Output::GeneratedUpdated(Some(outcome)));
            }
            Self::GeneratedRecovery(location) => {
                work_observer("Recovering generated file update", None);
                return recover_reviewed_update(host, &location).map(Output::GeneratedUpdated);
            }
            Self::GeneratedArchive(approval) => {
                work_observer("Archiving generated record", None);
                return approval
                    .execute(host)
                    .map(|review| Output::GeneratedArchived(review.kind, review.archive));
            }
            Self::Conversion(approval) => {
                work_observer("Converting generated file", None);
                return approval
                    .execute()
                    .map(|outcome| Output::ConversionDone(Some(outcome)));
            }
            Self::ConversionRecovery(location) => {
                work_observer("Recovering generated file conversion", None);
                return recover_reviewed_conversion(host, &location).map(Output::ConversionDone);
            }
            Self::GeneratedDelete(approval, removal) => {
                work_observer("Deleting generated file", None);
                return approval
                    .execute(host)
                    .map(|backup| Output::GeneratedDeleted(removal, backup));
            }
            Self::Batch(approval) => {
                work_observer("Checking files and permissions for batch change", None);
                let lock = WriterLock::acquire(host)?;
                let result =
                    dort_core::batch::execute_with_metadata(host, &lock, *approval, observer)?;
                return Ok(Output::Completed(Completion::files(
                    "Batch file operation",
                    result,
                )));
            }
            Self::Files(approval) => {
                work_observer("Checking files and permissions", None);
                let result = (*approval).execute_with_metadata(host, observer)?;
                return Ok(Output::Completed(Completion::files(
                    "File operation",
                    result,
                )));
            }
            Self::Init(approval, root) => {
                work_observer("Checking repository and target folder", None);
                (
                    "Create/attach",
                    Some((*approval).execute(host, observer)?),
                    Some(root),
                )
            }
            Self::Backup(approval) => {
                work_observer("Creating private copy", None);
                let copy =
                    action_history::record(host, HistoryAction::BackupCopy, None, vec![], || {
                        dort_core::backups::copy(host, *approval)
                    })?;
                let history = action_history::Snapshot::read_page(host, None);
                return Ok(Output::BackupCopied(copy, Box::new(history)));
            }
            Self::BackupRestore(approval) => {
                work_observer("Restoring saved version", None);
                let restored = dort_core::backups::restore_version(host, *approval)?;
                let history = action_history::Snapshot::read_page(host, None);
                let catalog = dort_core::backups::page(host, None).ok();
                return Ok(Output::BackupRestored(restored, Box::new(history), catalog));
            }
            Self::Rollback(approval, tid) => {
                work_observer("Checking operation record for undo", None);
                let lock = WriterLock::acquire(host)?;
                recovery::execute_with_observer(host, &lock, approval, observer)?;
                ("Undo operation", Some(tid), None)
            }
            Self::Resolve(approval, id) => {
                work_observer("Archiving the operation record", None);
                let lock = WriterLock::acquire(host)?;
                approval.execute(host, &lock)?;
                (
                    "Kept current files and archived the operation record",
                    Some(id),
                    None,
                )
            }
            Self::Bootstrap(approval, tid) => {
                work_observer("Checking repository setup state", None);
                let lock = WriterLock::acquire(host)?;
                bootstrap::recover(host, &lock, approval, observer)?;
                ("Repository setup recovery", Some(tid), None)
            }
        };
        Ok(Output::Completed(Completion {
            update,
            operation,
            transaction_id,
            repository,
        }))
    }
}

pub struct Diagnostics {
    pub doctor: crate::services::DoctorReport,
    pub history: std::result::Result<(usize, usize), String>,
}

#[derive(Clone)]
pub enum HandoffRequest {
    UnmanageRepository,
}
impl HandoffRequest {
    pub fn review_label(&self) -> &'static str {
        match self {
            Self::UnmanageRepository => "Review unmanage repository",
        }
    }
}

pub enum Task {
    ExportScriptOutput(PathBuf, String),
    Scripts(Box<super::scripts::Request>),
    Secrets(super::secrets::Request),
    ReviewSecretSetup(PathBuf, super::secrets::Setup),
    Configuration(Box<super::configuration::Request>),
    Environment {
        resume: bool,
        check: Option<std::sync::Arc<dort_core::environment::Check>>,
    },
    EnvironmentCheck {
        detection: crate::services::inspection_defaults::Inputs,
        resume: bool,
    },
    EnvironmentAbandon(Option<std::sync::Arc<dort_core::environment::Check>>),
    EnvironmentRecord,
    ToolsInstalledPrepare(crate::services::inspection_defaults::Inputs),
    ToolsInstalledInspect(crate::services::installed_tools::Approval),
    ToolsCheckPrepare(crate::services::inspection_defaults::Inputs),
    ToolsCheck(Box<crate::services::declared_tools::CheckApproval>),
    ToolsInstallMissingPrepare(std::sync::Arc<crate::services::declared_tools::Checked>),
    ToolsInstallMissing(crate::services::declared_tools::InstallApproval),

    ToolAttempts(Option<String>),
    ToolClosePrepare(dort_core::tools::install::CloseRequest),
    ToolClose(Box<dort_core::tools::install::CloseApproval>),
    ToolDeclaration(crate::services::declaration::Request),
    IgnoredPaths,
    Ignore(PathBuf, bool),
    InspectLocalInputs(String),
    ReviewLocalInput(super::local_inputs::Change),
    ListTemplates(PathBuf),
    ListDraftSources(PathBuf),
    ReadDraftSource(PathBuf, PathBuf),
    ShowTemplate(PathBuf, PathBuf),
    PreviewTemplate(PathBuf, PathBuf),
    ReviewTemplate(PathBuf, Box<template_files::Change>, String),
    ReviewTemplateDelete(PathBuf, PathBuf),
    PreviewGenerated(String),
    ReviewGeneratedDeployment(String),
    ReviewGeneratedUpdate(String, UpdateAction),
    ReviewGeneratedRecovery,
    ReviewGeneratedArchive(ArchiveKind),
    ReviewConversion(String),
    ReviewConversionRecovery,
    ReviewGeneratedDelete(String),
    DiscoveryTree(super::discovery_tree::Read),
    DiscoverContent(super::discover_content::Read),
    DriftDiff(super::compare::Read),
    History,
    OperationHistory,
    OlderHistory(dort_core::history::Cursor),
    SearchHistory(dort_core::search::Query, Option<dort_core::history::Cursor>),
    EventCopies(Box<action_history::Entry>),
    Backups,
    OlderBackups(dort_core::backups::Cursor),
    SearchBackups(dort_core::search::Query, Option<dort_core::backups::Cursor>),
    ReviewBackup(Box<dort_core::backups::Backup>, PathBuf),
    ReviewBackupVersion(Box<dort_core::backups::Backup>),
    Diagnostics,
    HostValues,
    Git(super::git::Read),
    Versions(PathBuf, Option<dort_core::pins::CommitOid>),
    ReviewCleanup(PathBuf),
    ReviewRestoreVersion(PathBuf, dort_core::pins::CommitOid),
    ReviewIncoming {
        root: PathBuf,
        remote: String,
        branch: String,
    },
    ReviewMarkedPins {
        ids: Vec<String>,
        action: sync::FileAction,
    },
    ReviewPin {
        id: String,
        action: sync::FileAction,
    },
    GitPreview(super::git::PreviewRead),
    ToolsSettingsOverview(crate::services::inspection_defaults::Inputs),
    ToolsSettingsDetect {
        query: dort_core::tools::inspection::Query,
        inputs: crate::services::inspection_defaults::Inputs,
    },
    ToolsNpmPrefixDiscover(crate::services::tools::Request),
    ToolsSettingsSave {
        editor: crate::services::inspection_defaults::SettingsEditor,
        preview_only: bool,
    },
    Refresh,
    PollDeclarations(Box<DeclarationSources>),
    RefreshMappings(Box<updates::PreviousMappings>),
    Discover,
    Check {
        manifest: Option<PathBuf>,
        requested: Vec<String>,
    },
    Profiles {
        manifest: PathBuf,
        requested: Vec<String>,
        apply: bool,
    },
    Select(Option<PathBuf>),
    Init {
        root: PathBuf,
        git: PathBuf,
    },
    Files(Request),
    Batch(dort_core::batch::Request),
    Rollback(String, String),
    Resolve(String, String),
    ReviewHandoff(HandoffRequest),
    ReviewApplyTakeover(ApplyTakeoverSelection),
    Bootstrap(String, String, bootstrap::RecoveryAction),
    Clone {
        source: String,
        root: PathBuf,
        git: PathBuf,
    },
    Profile(PathBuf, String, dort_core::profiles::Choice),
    Execute(Approved),
}
pub enum Output {
    ApplyReview(Pending, ApplyTakeoverSelection),
    ApplyTakeoverUnavailable(String),
    ScriptOutputExported(std::result::Result<PathBuf, String>),
    Scripts(Box<super::scripts::Page>),
    ScriptHistoryPage(dort_core::scripts::HistoryPage),
    ScriptDeclarationDraft(
        Vec<dort_core::template_files::Row>,
        Option<String>,
        Option<dort_core::scripts::Declaration>,
    ),
    ScriptSource(Box<dort_core::template_files::Source>, bool),
    ScriptFinished(
        Box<super::scripts::Page>,
        String,
        bool,
        Option<(
            dort_core::scripts::Status,
            dort_core::scripts::ExecutionMode,
        )>,
    ),
    Secrets(Box<super::secrets::Page>),
    SecretSaved(dort_core::secrets::SecretResult),
    SecretDeleted(Box<super::secrets::Page>, Option<PathBuf>),
    MappingUnchanged,
    InputRejected,
    EnvironmentChecked {
        preview: Box<dort_core::environment::Preview>,
        checked: crate::services::declared_tools::Checked,
    },
    EnvironmentRun(dort_core::environment::Run),
    EnvironmentRecord(Option<dort_core::environment::Run>),
    RecoveryRequired(Box<journal::WriteBlocker>),
    ToolsInstalledPreview(crate::services::installed_tools::Preview),
    ToolsInstalled(crate::services::installed_tools::Current),
    ToolsCheckPreview(crate::services::declared_tools::CheckPreview),
    ToolsChecked(crate::services::declared_tools::Checked),
    ToolsMissingPreview(crate::services::declared_tools::InstallPreview),
    ToolsMissingInstalled(crate::services::declared_tools::Installed),

    ToolAttempts(
        std::result::Result<dort_core::tools::install::AttemptPage, String>,
        bool,
    ),
    ToolClosePreview(Box<dort_core::tools::install::ClosePreview>),
    ToolClosed(std::result::Result<dort_core::tools::install::Attempt, String>),
    IgnoredPaths(Vec<PathBuf>),
    LocalInputs(String, Vec<dort_core::generated::local_inputs::Row>),
    LocalInputSaved(bool),
    TemplateList(Vec<template_files::Row>),
    DraftSources(Vec<template_files::Row>),
    DraftSource(PathBuf, Box<template_files::Source>),
    TemplateSource(Box<template_files::Source>),
    TemplatePreview(
        PathBuf,
        std::result::Result<Box<template_files::Source>, String>,
    ),
    TemplateWritten(
        template_files::Outcome,
        std::result::Result<Vec<template_files::Row>, String>,
    ),
    Generated(Box<dort_core::generated::Preview>),
    ComposeFinished(Box<dort_core::generated::compose::Outcome>),
    GeneratedDeployed(std::result::Result<dort_core::generated::Published, String>),
    GeneratedUpdated(Option<UpdateOutcome>),
    GeneratedArchived(ArchiveKind, PathBuf),
    ConversionDone(Option<ConvertOutcome>),
    /// Manifest backup kept after one generated mapping left dort.toml.
    GeneratedDeleted(dort_core::manifest_edit::FileRemoval, Option<PathBuf>),
    DiscoveryTree(super::discovery_tree::Report),
    DiscoverContent(super::discover_content::Report),
    DriftDiff(super::compare::Report),
    Backups(dort_core::backups::Catalog),
    OlderBackups(dort_core::backups::Catalog),
    OperationHistory(Box<action_history::Snapshot>),
    OlderHistory(Box<action_history::Snapshot>),
    EventCopies(
        String,
        action_history::SavedCopies,
        Option<Box<journal::Diagnosis>>,
    ),
    BackupCopied(PathBuf, Box<action_history::Snapshot>),
    BackupRestored(
        dort_core::backups::RestoredVersion,
        Box<action_history::Snapshot>,
        Option<dort_core::backups::Catalog>,
    ),
    History {
        operation_history: Option<action_history::Snapshot>,
        rows: Vec<journal::Diagnosis>,
        environments: std::collections::BTreeMap<PathBuf, String>,
        error: Option<String>,
        generated_recovery: GeneratedRecovery,
        conversion_recovery: ConversionRecovery,
    },
    Diagnostics(Diagnostics),
    HostValues(Vec<dort_core::generated::HostValue>),
    Git(dort_core::git::Status),
    Versions(dort_core::sync::Versions, bool),
    Cleanup(dort_core::sync::CleanupOutcome),
    Incoming(dort_core::sync::Incoming),
    GitPreview(super::git::PreviewReport),
    ToolsSettingsOverview(Vec<crate::services::inspection_defaults::SettingsEditor>),
    ToolsSettingsDetected(crate::services::inspection_defaults::SettingsEditor),
    ToolsNpmPrefixDiscovered {
        manifest: PathBuf,
        node: PathBuf,
        cli: PathBuf,
        prefix: PathBuf,
    },
    ToolsSettingsSaved {
        preview_only: bool,
        request: crate::services::tools::Request,
    },
    ToolSettingsRejected(String),
    Data(Data),
    DeclarationsUnchanged,
    DeclarationsReloaded(Box<DeclarationSources>, Box<Data>),
    Mappings(Data, std::collections::BTreeSet<String>),
    Discovery(crate::services::Discovery),
    Checked {
        report: Box<crate::services::CheckReport>,
        standalone: bool,
    },
    Profiles {
        report: Box<crate::services::CheckReport>,
        requested: Vec<String>,
        apply: bool,
    },
    Selected(Option<PathBuf>, Data),
    Preview(Pending),
    RepairDraft(Box<dort_core::manifest_edit::RepairDraft>),
    ManifestRepaired(PathBuf),
    LocalConfigReset(PathBuf),
    CloneNeedsRepair {
        repository: PathBuf,
        reason: String,
    },
    Completed(Completion),
}
#[cfg(test)]
pub fn perform(
    task: Task,
    host: &HostContext,
    repository: Option<PathBuf>,
    observer: impl FnMut(&Event) -> Result<()>,
) -> Result<Output> {
    perform_scoped(task, host, repository, &[], observer)
}
pub fn perform_scoped(
    task: Task,
    host: &HostContext,
    repository: Option<PathBuf>,
    requested: &[String],
    observer: impl FnMut(&Event) -> Result<()>,
) -> Result<Output> {
    perform_scoped_with_install_progress(
        task,
        host,
        repository,
        requested,
        ProgressObservers {
            event: observer,
            install: |_: &str, _: dort_core::tools::install::Event| {},
            step: |_: &dort_core::environment::StepEvent| Ok(()),
            work: |_: &str, _: Option<(usize, usize)>| {},
        },
    )
}
pub struct ProgressObservers<A, I, S, W> {
    pub event: A,
    pub install: I,
    pub step: S,
    pub work: W,
}
pub fn perform_scoped_with_install_progress(
    task: Task,
    host: &HostContext,
    repository: Option<PathBuf>,
    requested: &[String],
    observers: ProgressObservers<
        impl FnMut(&Event) -> Result<()>,
        impl FnMut(&str, dort_core::tools::install::Event),
        impl FnMut(&dort_core::environment::StepEvent) -> Result<()>,
        impl FnMut(&str, Option<(usize, usize)>),
    >,
) -> Result<Output> {
    let ProgressObservers {
        event: observer,
        install: installation_observer,
        step: step_observer,
        work: mut work_observer,
    } = observers;
    match task {
        Task::ExportScriptOutput(path, text) => Ok(Output::ScriptOutputExported(
            dort_core::scripts::export_output(host, &path, &text).map_err(|e| diagnostic(&e)),
        )),
        Task::Scripts(request) => {
            super::scripts::dispatch(host, repository.as_deref(), requested, *request)
        }
        Task::Secrets(super::secrets::Request::Open) => {
            work_observer("Reading secrets", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            super::secrets::Page::load(host, &root).map(|page| Output::Secrets(Box::new(page)))
        }
        Task::Secrets(super::secrets::Request::Add(root, entry)) => {
            work_observer("Reviewing secret change", None);
            use dort_core::manifest_edit::{Change, Preview};
            let preview = Preview::prepare(host, &root, &Change::AddSecret(entry))?;
            Ok(Output::Preview(Pending::AddSecret(root, Box::new(preview))))
        }
        Task::Secrets(super::secrets::Request::Import(root, id)) => {
            work_observer("Preparing encrypted copy", None);
            let prepared =
                dort_core::secrets::PreparedSecretEdit::prepare_import(host, &root, &id)?;
            Ok(Output::Preview(Pending::Secret(
                crate::services::secrets::Prepared::Edit(Box::new(prepared)),
            )))
        }
        Task::Secrets(super::secrets::Request::Deploy(root, id)) => {
            work_observer("Preparing secret deployment", None);
            let prepared = dort_core::secrets::PreparedSecretDeployment::prepare(host, &root, &id)?;
            Ok(Output::Preview(Pending::Secret(
                crate::services::secrets::Prepared::Deploy(Box::new(prepared)),
            )))
        }
        Task::Secrets(super::secrets::Request::Delete(root, id)) => {
            work_observer("Reviewing secret deletion", None);
            let preview = dort_core::secrets::removal::Preview::prepare(host, &root, &id)?;
            Ok(Output::Preview(Pending::DeleteSecret(Box::new(preview))))
        }
        Task::ReviewSecretSetup(root, setup) => {
            work_observer("Reviewing secret setup", None);
            Ok(Output::Preview(Pending::SecretSetup(root, setup)))
        }
        Task::ToolsInstalledPrepare(input) => {
            work_observer("Finding package managers", None);
            let manifest = LocalConfig::load(host)
                .ok()
                .and_then(|local| local.select_repository(repository.as_deref()).ok())
                .map(|root| root.join("dort.toml"));
            crate::services::installed_tools::prepare_for_repository(
                host,
                input,
                manifest.as_deref(),
            )
            .map(Output::ToolsInstalledPreview)
        }
        Task::ToolsInstalledInspect(approval) => {
            work_observer("Checking package manager queries", None);
            approval
                .inspect_with_progress(|label, position, total| {
                    work_observer(label, Some((position, total)))
                })
                .map(Output::ToolsInstalled)
        }
        Task::EnvironmentRecord => {
            work_observer("Reading environment run", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::Run::latest(host, &root).map(Output::EnvironmentRecord)
        }
        Task::EnvironmentAbandon(check) => {
            work_observer("Reviewing environment abandonment", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::AbandonPreview::prepare(host, &root, check.as_deref())
                .map(|p| Output::Preview(Pending::EnvironmentAbandon(Box::new(p))))
        }
        Task::Environment { resume, check } => {
            work_observer("Reviewing environment plan", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::Preview::prepare_with_scripts(
                host,
                &root,
                requested,
                resume,
                check.as_deref(),
                Some(&crate::environment::script_context()),
            )
            .map(|p| Output::Preview(Pending::Environment(Box::new(p))))
        }
        Task::EnvironmentCheck { detection, resume } => {
            work_observer("Preparing environment check", None);
            let local = LocalConfig::load(host)?;
            let root = local.select_repository(repository.as_deref())?;
            if !local.repositories.values().any(|r| r.root == root) {
                return Err(Error::Invalid(
                    "Choose a registered repository to check the environment.".into(),
                ));
            }
            let profiles = requested.to_vec();
            let tools = crate::services::declared_tools::Input {
                manifest: root.join("dort.toml"),
                profiles: profiles.clone(),
                detection,
            }
            .prepare_for_tools(host, false)?
            .for_environment();
            super::full_check::Preview {
                tools,
                destination: super::full_check::Destination::Environment {
                    root,
                    profiles,
                    resume,
                },
            }
            .finish_or_review()
        }
        Task::ToolsCheckPrepare(detection) => {
            work_observer("Preparing tool check", None);
            let local = LocalConfig::load(host)?;
            let root = local.select_repository(repository.as_deref())?;
            let input = crate::services::declared_tools::Input {
                manifest: root.join("dort.toml"),
                profiles: requested.to_vec(),
                detection,
            };
            input
                .prepare_for_tools(host, false)
                .map(Output::ToolsCheckPreview)
        }
        Task::ToolsCheck(approval) => {
            work_observer("Validating tool declarations", None);
            approval
                .check_with_progress(host, |label, position, total| {
                    work_observer(label, Some((position, total)))
                })
                .map(Output::ToolsChecked)
        }
        Task::ToolsInstallMissingPrepare(checked) => {
            work_observer("Validating tool declarations", None);
            checked
                .prepare_missing_with_progress(host, |label, position, total| {
                    work_observer(label, Some((position, total)))
                })
                .map(Output::ToolsMissingPreview)
        }
        Task::ToolsInstallMissing(approval) => {
            work_observer("Checking tool state before install", None);
            let lock = dort_core::state::WriterLock::acquire(host)?;
            let manifest = approval.scope().0.to_owned();
            let items = approval
                .tools()
                .into_iter()
                .map(|id| HistoryItem::Id(id.into()))
                .collect();
            action_history::record(
                host,
                HistoryAction::ToolInstall,
                manifest.parent(),
                items,
                || {
                    let result = approval.execute(host, &lock, installation_observer);
                    action_history::installed(&result);
                    Ok(Output::ToolsMissingInstalled(result))
                },
            )
        }

        Task::ToolAttempts(before) => {
            work_observer("Reading install records", None);
            Ok(Output::ToolAttempts(
                dort_core::tools::install::attempt_page(host, before.as_deref())
                    .map_err(|e| diagnostic(&e)),
                before.is_some(),
            ))
        }
        Task::ToolClosePrepare(request) => {
            work_observer("Reading install record", None);
            dort_core::tools::install::prepare_close(host, request)
                .map(|p| Output::ToolClosePreview(Box::new(p)))
        }
        Task::ToolClose(approval) => {
            work_observer("Checking package manager", None);
            Ok(Output::ToolClosed(
                (|| {
                    let lock = dort_core::state::WriterLock::acquire(host)?;
                    action_history::record(host, HistoryAction::ToolRecovery, None, vec![], || {
                        dort_core::tools::install::close(host, &lock, *approval)
                    })
                })()
                .map_err(|e| diagnostic(&e)),
            ))
        }
        Task::ToolDeclaration(request) => {
            work_observer("Preparing declaration change", None);
            let repository = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            request
                .prepare(host, &repository, requested)
                .map(|p| Output::Preview(Pending::ToolDeclaration(Box::new(p))))
        }
        Task::ToolsSettingsOverview(inputs) => {
            use dort_core::tools::inspection::Query;
            work_observer("Finding tool settings", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            let editors = [Query::BrewFormulae, Query::NpmGlobals]
                .into_iter()
                .map(|query| {
                    crate::services::inspection_defaults::edit_provider(
                        host,
                        root.join("dort.toml"),
                        query,
                        inputs.clone(),
                    )
                })
                .collect::<dort_core::Result<Vec<_>>>()?;
            Ok(Output::ToolsSettingsOverview(editors))
        }
        Task::ToolsSettingsDetect { query, inputs } => {
            work_observer("Finding tool settings", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            crate::services::inspection_defaults::edit_provider(
                host,
                root.join("dort.toml"),
                query,
                inputs,
            )
            .map(Output::ToolsSettingsDetected)
        }
        Task::ToolsNpmPrefixDiscover(request) => {
            work_observer("Discovering npm install location", None);
            let manifest = request.manifest.ok_or_else(|| {
                dort_core::Error::Invalid("Choose a registered repository.".into())
            })?;
            let cli = request
                .npm_cli
                .ok_or_else(|| dort_core::Error::Invalid("Choose npm CLI.".into()))?;
            let node = request.executable;
            let prefix = dort_core::tools::inspection::PrefixPreview::new(
                node.clone(),
                cli.clone(),
                host.home.clone(),
                request.search_dirs,
            )
            .and_then(|p| p.approve().discover())
            .map_err(|e| dort_core::Error::Invalid(e.to_string()))?;
            Ok(Output::ToolsNpmPrefixDiscovered {
                manifest,
                node,
                cli,
                prefix,
            })
        }
        Task::ToolsSettingsSave {
            editor,
            preview_only,
        } => {
            work_observer("Checking tool settings", None);
            use crate::services::inspection_defaults::SettingsSave;
            let save = || {
                Ok(
                    match editor.save(host, repository.as_deref(), preview_only)? {
                        SettingsSave::Saved(request) => Output::ToolsSettingsSaved {
                            preview_only,
                            request,
                        },
                        SettingsSave::InvalidInput(error) => {
                            dort_core::history::unchanged();
                            Output::ToolSettingsRejected(diagnostic(&error))
                        }
                    },
                )
            };
            if preview_only {
                save()
            } else {
                action_history::record(
                    host,
                    HistoryAction::SettingsChange,
                    repository.as_deref(),
                    vec![],
                    save,
                )
            }
        }
        Task::IgnoredPaths => {
            work_observer("Reading ignored paths", None);
            Ok(Output::IgnoredPaths(
                dort_core::discovery_ignore::Rules::load(host)?
                    .paths()
                    .cloned()
                    .collect(),
            ))
        }
        Task::Ignore(path, ignored) => {
            work_observer("Reviewing discovery preferences", None);
            let relative = if ignored {
                path.strip_prefix(&host.home)
                    .map_err(|_| Error::Invalid("ignore selection must be under HOME".into()))?
            } else {
                &path
            };
            dort_core::discovery_ignore::Preview::prepare(host, relative, ignored)
                .map(|p| Output::Preview(Pending::Ignore(p)))
        }
        Task::InspectLocalInputs(id) => {
            work_observer("Reading local inputs", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::generated::local_inputs::inspect(host, &root, &id)
                .map(|rows| Output::LocalInputs(id, rows))
        }
        Task::ReviewLocalInput(change) => {
            work_observer("Reviewing local input", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::generated::local_inputs::Preview::prepare(
                host,
                &root,
                &change.id,
                &change.name,
                change.value.as_deref(),
            )
            .map(|p| Output::Preview(Pending::LocalInput(Box::new(p))))
        }
        Task::ListTemplates(root) => {
            work_observer("Reading template files", None);
            template_files::list(host, &root).map(Output::TemplateList)
        }
        Task::ListDraftSources(root) => {
            work_observer("Reading template files for this draft", None);
            template_files::list(host, &root).map(Output::DraftSources)
        }
        Task::ReadDraftSource(root, path) => {
            work_observer("Reading template file for this draft", None);
            template_files::show(host, &root, &path)
                .map(|source| Output::DraftSource(path, Box::new(source)))
        }
        Task::ShowTemplate(root, path) => {
            work_observer("Reading template source", None);
            template_files::show(host, &root, &path)
                .map(|source| Output::TemplateSource(Box::new(source)))
        }
        Task::PreviewTemplate(root, path) => {
            let read = template_files::show(host, &root, &path)
                .map(Box::new)
                .map_err(|error| error.to_string());
            Ok(Output::TemplatePreview(path, read))
        }
        Task::ReviewTemplate(root, change, text) => {
            work_observer("Reviewing template file", None);
            template_files::Preview::prepare(host, &root, *change, text)
                .map(|p| Output::Preview(Pending::TemplateFile(Box::new(p), root)))
        }
        Task::ReviewTemplateDelete(root, path) => {
            work_observer("Reviewing template file deletion", None);
            template_files::Preview::prepare(
                host,
                &root,
                template_files::Change::Delete(template_files::show(host, &root, &path)?),
                String::new(),
            )
            .map(|p| Output::Preview(Pending::TemplateFile(Box::new(p), root)))
        }
        Task::PreviewGenerated(id) => {
            work_observer("Reading generated file", None);
            crate::services::preview_generated(
                host,
                &LocalConfig::load(host)?,
                repository.as_deref(),
                &id,
            )
            .map(|preview| Output::Generated(Box::new(preview)))
        }
        Task::ReviewGeneratedDeployment(id) => {
            work_observer("Reviewing deployment", None);
            crate::services::review_generated_deployment(
                host,
                repository.as_deref(),
                &id,
                requested,
            )
            .map(|p| Output::Preview(Pending::GeneratedDeployment(Box::new(p))))
        }
        Task::ReviewGeneratedUpdate(id, action) => {
            work_observer("Reviewing generated file update", None);
            crate::services::review_generated_update(
                host,
                repository.as_deref(),
                &id,
                requested,
                action,
            )
            .map(|p| Output::Preview(Pending::GeneratedUpdate(Box::new(p))))
        }
        Task::ReviewGeneratedRecovery => {
            work_observer("Reviewing generated file recovery", None);
            Ok(match pending_update(host)? {
                Some(location) => Output::Preview(Pending::GeneratedRecovery(location)),
                None => Output::GeneratedUpdated(None),
            })
        }
        Task::ReviewGeneratedArchive(kind) => {
            work_observer(generated_recovery::archive_label(kind), None);
            let review = preview_archive(host, kind)?.ok_or_else(|| {
                Error::Invalid(
                    "This generated operation is no longer pending. Refresh Recovery.".into(),
                )
            })?;
            Ok(Output::Preview(Pending::GeneratedArchive(Box::new(review))))
        }
        Task::ReviewConversion(id) => {
            work_observer("Reviewing conversion", None);
            crate::services::review_generated_conversion(
                host,
                repository.as_deref(),
                &id,
                requested,
            )
            .map(|p| Output::Preview(Pending::Conversion(Box::new(p))))
        }
        Task::ReviewGeneratedDelete(id) => {
            work_observer("Reviewing generated file deletion", None);
            crate::services::generated_delete::review(host, repository.as_deref(), &id)
                .map(|review| Output::Preview(Pending::GeneratedDelete(Box::new(review.preview))))
        }
        Task::ReviewConversionRecovery => {
            work_observer("Reviewing conversion recovery", None);
            Ok(match pending_conversion(host)? {
                Some(location) => Output::Preview(Pending::ConversionRecovery(location)),
                None => Output::ConversionDone(None),
            })
        }
        Task::DiscoveryTree(read) => Ok(Output::DiscoveryTree(read.perform())),
        Task::DiscoverContent(read) => Ok(Output::DiscoverContent(read.perform(host))),
        Task::DriftDiff(read) => Ok(Output::DriftDiff(read.perform(host))),
        Task::Backups => {
            work_observer("Reading saved copies", None);
            dort_core::backups::page(host, None).map(Output::Backups)
        }
        Task::OlderBackups(after) => {
            work_observer("Reading older saved copies", None);
            dort_core::backups::page(host, Some(&after)).map(Output::OlderBackups)
        }
        Task::SearchBackups(query, after) => {
            work_observer("Searching saved copies", None);
            let page = dort_core::backups::search(host, &query, after.as_ref())?;
            Ok(if after.is_some() {
                Output::OlderBackups(page)
            } else {
                Output::Backups(page)
            })
        }
        Task::EventCopies(entry) => {
            let copies = entry.read_copies(host);
            let diagnosis = match entry.journals.as_slice() {
                [key] => recovery::details(host, &key.repository_id, &key.transaction_id)
                    .ok()
                    .map(Box::new),
                _ => None,
            };
            Ok(Output::EventCopies(entry.id, copies, diagnosis))
        }
        Task::OperationHistory => {
            work_observer("Reading action history", None);
            Ok(Output::OperationHistory(Box::new(
                action_history::Snapshot::read_page(host, None),
            )))
        }
        Task::OlderHistory(after) => {
            work_observer("Reading older history", None);
            Ok(Output::OlderHistory(Box::new(
                action_history::Snapshot::read_page(host, Some(&after)),
            )))
        }
        Task::SearchHistory(query, after) => {
            work_observer("Searching history", None);
            let page = Box::new(action_history::Snapshot::read_search(
                host,
                &query,
                after.as_ref(),
            ));
            Ok(if after.is_some() {
                Output::OlderHistory(page)
            } else {
                Output::OperationHistory(page)
            })
        }
        Task::ReviewBackupVersion(backup) => {
            work_observer("Comparing saved and current files", None);
            dort_core::backups::review_version(host, *backup)
                .map(|review| Output::Preview(Pending::BackupVersion(Box::new(review))))
        }
        Task::ReviewBackup(backup, path) => {
            work_observer("Reviewing saved copy", None);
            dort_core::backups::preview(host, *backup, &path)
                .map(|p| Output::Preview(Pending::Backup(Box::new(p))))
        }
        Task::History => {
            let status = RecoveryStatus::read_for_recovery_with_progress(host, |label| {
                work_observer(label, None)
            });
            let (rows, error) = history_rows(status.transactions);
            Ok(Output::History {
                operation_history: status.operation_history,
                rows,
                environments: status.environments,
                error,
                generated_recovery: recovery_notice(status.update),
                conversion_recovery: recovery_notice(status.conversion),
            })
        }
        Task::Diagnostics => {
            work_observer("Checking Dort setup", None);
            let doctor = crate::services::doctor(host);
            work_observer("Checking operation history", None);
            let history = journal::operation_counts(host).map_err(|e| diagnostic(&e));
            Ok(Output::Diagnostics(Diagnostics { doctor, history }))
        }
        Task::HostValues => {
            work_observer("Reading host values", None);
            Ok(Output::HostValues(dort_core::generated::host_values(host)))
        }
        Task::Git(read) => {
            work_observer("Reading Git status", None);
            read.perform().map(Output::Git)
        }
        Task::Versions(root, before) => {
            work_observer("Reading pinned versions", None);
            dort_core::sync::versions(host, &root, before.as_ref())
                .map(|page| Output::Versions(page, before.is_some()))
        }
        Task::ReviewCleanup(root) => {
            work_observer("Reviewing old versions", None);
            let preview = dort_core::sync::CleanupPreview::prepare(host, &root)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Cleanup(
                Box::new(preview),
            ))))
        }
        Task::ReviewRestoreVersion(root, commit) => {
            work_observer("Preparing version restore", None);
            let preview = dort_core::sync::Preview::restore_version(host, &root, commit)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Change(
                Box::new(preview),
            ))))
        }
        Task::ReviewIncoming {
            root,
            remote,
            branch,
        } => {
            work_observer("Fetching from remote", None);
            let preview = sync::fetch(
                host,
                &root,
                (!remote.is_empty()).then_some(remote.as_str()),
                (!branch.is_empty()).then_some(branch.as_str()),
            )?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Fetch(
                Box::new(preview),
            ))))
        }
        Task::ReviewMarkedPins { ids, action } => {
            work_observer("Preparing pin review", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            let preview = action.review_marked(host, &root, ids)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Change(
                Box::new(preview),
            ))))
        }
        Task::ReviewPin { id, action } => {
            work_observer("Preparing pin review", None);
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            let preview = action.review(host, &root, &id)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Change(
                Box::new(preview),
            ))))
        }
        Task::GitPreview(read) => Ok(Output::GitPreview(read.perform())),
        Task::Refresh => {
            load_scoped_with_progress(host, repository.as_deref(), requested, |label| {
                work_observer(label, None)
            })
            .map(Output::Data)
        }
        Task::PollDeclarations(previous) => {
            if previous.config
                == DeclarationSources::local_config(host)
                    .as_ref()
                    .map(DeclarationStamp::from)
                && previous.manifest
                    == previous
                        .repository
                        .as_deref()
                        .and_then(DeclarationSources::manifest)
            {
                return Ok(Output::DeclarationsUnchanged);
            }
            let data = load_scoped_with_progress(host, repository.as_deref(), requested, |_| {})?;
            Ok(Output::DeclarationsReloaded(previous, Box::new(data)))
        }
        Task::RefreshMappings(previous) => {
            previous.refresh_with_progress(host, repository.as_deref(), requested, |label| {
                work_observer(label, None)
            })
        }
        Task::Check {
            manifest,
            requested,
        } => {
            work_observer("Checking manifest", None);
            let local = LocalConfig::load(host)?;
            let standalone = manifest.is_some();
            let path = match manifest {
                Some(path) => path,
                None => local
                    .select_repository(repository.as_deref())?
                    .join("dort.toml"),
            };
            let report = Box::new(crate::services::check_manifest(
                host, &local, path, &requested,
            )?);
            Ok(Output::Checked { report, standalone })
        }
        Task::Profiles {
            manifest,
            requested,
            apply,
        } => {
            work_observer("Reading profile selection", None);
            let local = LocalConfig::load(host)?;
            let report = Box::new(if apply {
                crate::services::check_manifest(host, &local, manifest, &requested)?
            } else {
                crate::services::profile_picker(host, &local, manifest, &requested)?
            });
            Ok(Output::Profiles {
                report,
                requested,
                apply,
            })
        }
        Task::Discover => {
            work_observer("Discovering files", None);
            let local = LocalConfig::load(host)?;
            crate::services::discover(host, &local, repository.as_deref()).map(Output::Discovery)
        }
        Task::Select(explicit) => {
            let registered_config = explicit
                .is_none()
                .then(|| DeclarationSources::local_config(host));
            let local = LocalConfig::load(host)?;
            let root = local.select_repository(explicit.as_deref())?;
            dort_core::observation::validate_output_path(&root)?;
            if !root.is_dir() {
                return Err(Error::Invalid(
                    "repository selection must be an existing directory".into(),
                ));
            }
            let mut data = load_scoped_with_progress(host, Some(&root), &[], |label| {
                work_observer(label, None)
            })?;
            if let Some(config) = registered_config
                && let Some(sources) = &mut data.declaration_sources
            {
                sources.config = config.as_ref().map(DeclarationStamp::from);
            }
            Ok(Output::Selected(explicit.map(|_| root), data))
        }
        Task::Configuration(request) => {
            work_observer(
                match request.as_ref() {
                    super::configuration::Request::OpenRepair(..) => {
                        "Reading manifest repair draft"
                    }
                    super::configuration::Request::Repair(..) => "Preparing manifest diff",
                    super::configuration::Request::Registry(..) => {
                        "Preparing repository registration"
                    }
                    _ => "Preparing configuration change",
                },
                None,
            );
            use super::configuration::{Preview, Request};
            let preview = match *request {
                Request::Manifest(change) => {
                    let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
                    let preview = dort_core::manifest_edit::Preview::prepare(host, &root, &change)?;
                    if matches!(change, dort_core::manifest_edit::Change::File(_))
                        && preview.unchanged()
                    {
                        return Ok(Output::MappingUnchanged);
                    }
                    Preview::Manifest(Box::new(preview))
                }
                Request::Compose { mapping, text } => {
                    let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
                    Preview::Compose(Box::new(dort_core::generated::compose::Preview::prepare(
                        host, &root, *mapping, text,
                    )?))
                }
                Request::OpenRepair(root, git) => {
                    return dort_core::manifest_edit::RepairDraft::open(host, &root, &git)
                        .map(|draft| Output::RepairDraft(Box::new(draft)));
                }
                Request::Repair(draft, replacement) => {
                    Preview::Repair(Box::new(draft.review(host, replacement)?))
                }
                Request::ResetLocal => {
                    Preview::ResetLocal(Box::new(dort_core::local::repair::Preview::prepare(host)?))
                }
                Request::Registry(change) => Preview::Registry(Box::new(
                    dort_core::local::registry_edit::Preview::prepare(host, change)?,
                )),
            };
            Ok(Output::Preview(Pending::Configuration(preview)))
        }
        Task::Profile(root, name, choice) => {
            work_observer("Reviewing profile choice", None);
            dort_core::local::ProfilePreview::prepare(host, &root, &name, choice)
                .map(|p| Output::Preview(Pending::Profile(Box::new(p))))
        }
        Task::Clone { source, root, git } => {
            work_observer("Inspecting clone source", None);
            bootstrap::ClonePreview::prepare(host, &source, &root, &git)
                .map(|p| Output::Preview(Pending::Clone(Box::new(p))))
        }
        Task::Init { root, git } => {
            work_observer("Inspecting repository setup", None);
            match BootstrapPreview::prepare(host, &root, &git) {
                Ok(preview) => Ok(Output::Preview(Pending::Init(Box::new(preview)))),
                Err(Error::Parse(_) | Error::Validation(_)) => {
                    dort_core::manifest_edit::RepairDraft::open(host, &root, &git)
                        .map(|draft| Output::RepairDraft(Box::new(draft)))
                }
                Err(error) => Err(error),
            }
        }
        Task::Batch(request) => {
            work_observer("Checking files for batch review", None);
            let local = LocalConfig::load(host)?;
            crate::services::batch_plan(host, &local, repository.as_deref(), requested, request)
                .map(|p| file_review(host, &local, Pending::Batch(Box::new(p))))
        }
        Task::Files(request) => {
            work_observer("Checking files", None);
            let local = LocalConfig::load(host)?;
            let snapshot =
                crate::services::observe(host, &local, repository.as_deref(), requested, request)?;
            Ok(file_review(
                host,
                &local,
                Pending::Files(Box::new(planner::plan(snapshot))),
            ))
        }
        Task::Rollback(r, t) => {
            work_observer("Reviewing undo", None);
            recovery::preview(host, &r, &t).map(|p| Output::Preview(Pending::Rollback(p)))
        }
        Task::Resolve(repository, id) => {
            work_observer("Reviewing the saved operation", None);
            recovery::resolve_preview(host, &repository, &id)
                .map(|preview| Output::Preview(Pending::Resolve(Box::new(preview), String::new())))
        }
        Task::ReviewHandoff(request) => {
            work_observer("Reviewing repository handoff", None);
            let local = LocalConfig::load(host)?;
            let root = local.select_repository(repository.as_deref())?;
            let id = local
                .repositories
                .iter()
                .find(|(_, record)| {
                    record.root == root
                        || std::fs::canonicalize(&record.root).is_ok_and(|path| path == root)
                })
                .map(|(id, _)| id.clone())
                .ok_or_else(|| Error::Invalid("Choose a registered repository.".into()))?;
            let request = match request {
                HandoffRequest::UnmanageRepository => handoff::Request::Unmanage { repository: id },
            };
            handoff::preview(host, request)
                .map(|preview| Output::Preview(Pending::Handoff(Box::new(preview))))
        }
        Task::ReviewApplyTakeover(selection) => {
            work_observer("Reviewing takeover and apply", None);
            match selection.review(host) {
                Ok(pending) => Ok(Output::Preview(pending)),
                Err(error @ Error::RecoveryRequired(_)) => Err(error),
                Err(error) => Ok(Output::ApplyTakeoverUnavailable(diagnostic(&error))),
            }
        }
        Task::Bootstrap(r, t, action) => {
            work_observer("Reviewing setup recovery", None);
            bootstrap::recovery_preview(host, &r, &t, action)
                .map(|p| Output::Preview(Pending::Bootstrap(p)))
        }
        Task::Execute(approval) => {
            let descriptor = approval.history_action(repository.as_deref());
            let run = || {
                approval.execute(
                    host,
                    observer,
                    step_observer,
                    installation_observer,
                    work_observer,
                )
            };
            if let Some((action, root, items)) = descriptor {
                action_history::record(host, action, root.as_deref(), items, || {
                    let output = run()?;
                    record_output(&output, action);
                    Ok(output)
                })
            } else {
                run()
            }
        }
    }
}
