use crate::services::{
    BootstrapApproval, BootstrapPreview, FileApproval, generated_update,
    recovery::Status as RecoveryStatus, sync,
};
use dort_core::{
    Error, Result,
    adoption::Event,
    bootstrap,
    context::HostContext,
    generated::{
        ConversionLocation, Convert, ConvertApproval, ConvertOutcome, UpdateAction, UpdateApproval,
        UpdateLocation, UpdateOutcome, pending_conversion, pending_update,
        recover_reviewed_conversion, recover_reviewed_update,
    },
    journal,
    local::LocalConfig,
    model::FileMode,
    planner::{self, Plan, Request, UnmanageMode},
    recovery,
    state::WriterLock,
    template_files,
};
use std::path::{Path, PathBuf};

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
pub type GeneratedRecovery = Option<std::result::Result<UpdateLocation, String>>;
pub type ConversionRecovery = Option<std::result::Result<ConversionLocation, String>>;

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
    pub tools_source: Option<crate::services::declared_tools::Source>,
    pub files_error: Option<String>,
    pub history: Vec<journal::Diagnosis>,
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
            self.tools_source = Some(Source::from_entries(
                &applied.manifest,
                &outcome.local_config,
            ));
        }
        self.install_write_history(outcome.history);
        true
    }

    pub fn is_template(&self, index: usize) -> bool {
        self.managed
            .get(index)
            .is_some_and(|row| row.mode == FileMode::Template)
    }
}

// TOML parser Display includes source lines. Ordinary TUI errors are metadata only.
pub fn diagnostic(error: &Error) -> String {
    match error {
        Error::Parse(_) => {
            "Invalid TOML. Fix the manifest syntax or choose another manifest.".into()
        }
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

/// Deferred quit returns through CLI error presentation after terminal restoration.
pub fn exit_error(error: Error) -> Error {
    if matches!(error, Error::Parse(_)) {
        Error::Invalid(diagnostic(&error))
    } else {
        error
    }
}

#[cfg(test)]
pub fn load(host: &HostContext, repository: Option<&Path>) -> Result<Data> {
    load_scoped(host, repository, &[])
}
pub fn load_scoped(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
) -> Result<Data> {
    let mut data = declarations(host, repository, requested);
    if let Some(root) = &data.repository {
        let status = file_status(host, root, requested, &data.file_declarations);
        data.install_files(status);
    }
    data.install_history(RecoveryStatus::read(host));
    Ok(data)
}

pub(super) fn declarations(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
) -> Data {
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
                    tools = Some(
                        dort_core::observation::read_manifest(&root.join("dort.toml"))
                            .map(|(manifest, entry)| {
                                tools_source =
                                    crate::services::declared_tools::Source::capture(host, &entry)
                                        .ok();
                                profile_rows = local
                                    .profile_rows(
                                        &manifest.profiles,
                                        host.platform,
                                        Some(&root),
                                        requested,
                                    )
                                    .unwrap_or_default();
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
        repository: selected,
        known_roots,
        profiles: dort_core::profiles::active(&profile_rows)
            .into_iter()
            .collect(),
        profile_rows,
        profile_declarations,
        file_declarations: file_declarations.into(),
        tools,
        tools_source,
        files_error,
        ..Default::default()
    }
}

impl Data {
    pub(super) fn install_history(&mut self, recovery: RecoveryStatus) {
        (self.history, self.history_error) = history_rows(recovery.transactions);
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
                        "Pin no longer matches its file mapping.".into(),
                    ));
                    managed.push(ManagedRow {
                        outcome: None,
                        id: pin.id.clone(),
                        mode: FileMode::Link,
                        source: None,
                        target: pin.target.clone(),
                        state: "Blocked",
                        source_kind: "Retained file",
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

pub enum Pending {
    Sync(sync::Preview),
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
    Conversion(Box<Convert>),
    ConversionRecovery(ConversionLocation),
    GeneratedDelete(Box<dort_core::manifest_edit::Preview>),
    Files(Box<Plan>),
    Batch(Box<dort_core::batch::Plan>),
    Init(Box<BootstrapPreview>),
    Rollback(recovery::Preview),
    Bootstrap(bootstrap::RecoveryPreview),
}
impl Pending {
    pub fn report(&self) -> Result<String> {
        Ok(match self {
            Self::Sync(preview) => preview.human(),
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
            Self::Batch(plan) => plan.human(),
            Self::Files(plan) => super::review::files_report(plan),
            Self::Init(preview) => format!(
                "{} local repository\nPath: {:?}\nRepository ID: {}\n\nEffects:\n- {}\n\nThe change is saved only after approval.\nA failure keeps private records; open Recovery.\nExisting dotfiles stay in place.",
                if preview.report.create {
                    "Create"
                } else {
                    "Attach"
                },
                preview.report.repository,
                preview.report.repository_id,
                preview.report.effects.join("\n- ")
            ),
            Self::Rollback(preview) => format!(
                "Roll back operation\nRepository ID: {}\nOperation ID: {}\nHistory head: {}\nPaths:\n{}\n\nThis reverses the recorded changes if they still match. Later edits can block it. Private backups stay.",
                preview.repository_id,
                preview.transaction_id,
                preview.journal_head_sha256,
                preview
                    .effects
                    .iter()
                    .map(|p| format!("- {p:?}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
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
        match self {
            Self::Sync(preview) => preview.label(),
            Self::Secret(prepared) => prepared.label(),
            Self::AddSecret(..) => "Save name and path",
            Self::DeleteSecret(_) => "Delete secret",
            Self::SecretSetup(_, setup) => setup.label(),
            Self::Clone(_) => "Clone and register",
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
            Self::Conversion(_) => crate::services::generated_convert::CONFIRMATION_LABEL,
            Self::GeneratedDelete(_) => crate::services::generated_delete::CONFIRMATION_LABEL,
            Self::ConversionRecovery(_) => crate::services::generated_convert::RECOVERY_LABEL,
            Self::Configuration(p) => p.label(),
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
                } => Some(id),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn blocked(&self) -> bool {
        match self {
            Self::Sync(preview) => preview.blocked(),
            Self::Files(plan) => plan.has_blockers(),
            Self::Batch(plan) => plan.has_blockers(),
            Self::Environment(p) => p.blocked(),
            Self::Secret(prepared) => {
                prepared.review().action == dort_core::secrets::SecretAction::Unchanged
            }
            _ => false,
        }
    }
    pub fn approve(self, removal: Option<&str>) -> Result<Approved> {
        match self {
            Self::Sync(preview) => preview.approve().map(Approved::Sync),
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
            Self::Environment(p) => Ok(Approved::Environment(Box::new(p.approve()?))),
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
                    dort_core::batch::Approval::from_plan(*plan)
                };
                approval.map(|a| Approved::Batch(Box::new(a)))
            }
            Self::Files(plan) => {
                let approval = if plan.requires_plain_text_confirmation() {
                    FileApproval::from_plain_text_plan(*plan)
                } else {
                    FileApproval::from_plan(*plan, removal)
                };
                approval.map(|a| Approved::Files(Box::new(a)))
            }
            Self::Init(preview) => {
                let root = preview.report.repository.clone();
                Ok(Approved::Init(Box::new((*preview).approve()?), root))
            }
            Self::Rollback(p) => {
                let tid = p.transaction_id.clone();
                recovery::Approval::from_preview(p)
                    .map(|approval| Approved::Rollback(approval, tid))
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
    Sync(sync::Approval),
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
    Conversion(Box<ConvertApproval>),
    ConversionRecovery(ConversionLocation),
    GeneratedDelete(
        Box<dort_core::manifest_edit::Approval>,
        dort_core::manifest_edit::FileRemoval,
    ),
    Files(Box<FileApproval>),
    Batch(Box<dort_core::batch::Approval>),
    Init(Box<BootstrapApproval>, PathBuf),
    Rollback(recovery::Approval, String),
    Bootstrap(bootstrap::RecoveryApproval, String),
}
pub struct Completion {
    pub operation: &'static str,
    pub update: Update,
    pub transaction_id: Option<String>,
    pub repository: Option<PathBuf>,
}
impl Approved {
    pub fn execute(
        self,
        host: &HostContext,
        observer: impl FnMut(&Event) -> Result<()>,
    ) -> Result<Output> {
        let mut update = Update::Reload;
        let (operation, transaction_id, repository) = match self {
            Self::Sync(approval) => match approval {
                sync::Approval::Fetch(approval) => return approval.execute().map(Output::Incoming),
                sync::Approval::Cleanup(approval) => {
                    return approval.execute().map(Output::Cleanup);
                }
                sync::Approval::Change(approval) => {
                    let result = approval.execute_with_observer(observer)?;
                    let operation = match result.review.action {
                        dort_core::sync::Action::SwitchToLive => "Switch to live",
                        dort_core::sync::Action::RestoreVersion => sync::RESTORE_LABEL,
                        _ => "Pinned version change",
                    };
                    let id = result.transaction_id.clone();
                    update = Update::Pins(Box::new(result));
                    (operation, Some(id), None)
                }
            },
            Self::Secret(approval) => return approval.execute().map(Output::SecretSaved),
            Self::AddSecret(root, id, approval) => {
                approval.execute(host)?;
                let mut page = super::secrets::Page::load(host, &root)?;
                page.select_id(&id);
                return Ok(Output::Secrets(Box::new(page)));
            }
            Self::DeleteSecret(root, approval) => {
                let backup = approval.execute()?;
                let page = super::secrets::Page::load(host, &root)?;
                return Ok(Output::SecretDeleted(Box::new(page), backup));
            }
            Self::SecretSetup(root, setup) => return setup.execute(host, &root),
            Self::Configuration(super::configuration::Approval::Registry(p)) => {
                ("Repository registration", None, p.execute(host)?)
            }
            Self::Configuration(super::configuration::Approval::Repair(p)) => {
                let backup = p.execute(host)?.expect("a repair changes the manifest");
                return Ok(Output::ManifestRepaired(backup));
            }
            Self::Configuration(super::configuration::Approval::Manifest(p)) => {
                let backup = p.execute(host)?;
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
                return p
                    .execute(host)
                    .map(|outcome| Output::ComposeFinished(Box::new(outcome)));
            }
            Self::Environment(p) => return p.execute(host, observer).map(Output::EnvironmentRun),
            Self::FullCheck(p) => return p.execute(host),
            Self::EnvironmentAbandon(p) => return p.execute(host).map(Output::EnvironmentRun),
            Self::ToolDeclaration(a) => {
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
            Self::Clone(p, root) => match p.execute_with_result(host)? {
                bootstrap::CloneResult::Registered(_) => ("Clone and register", None, Some(root)),
                bootstrap::CloneResult::InvalidManifest { repository, reason } => {
                    return Ok(Output::CloneNeedsRepair { repository, reason });
                }
            },
            Self::Profile(p) => {
                p.execute(host)?;
                update = Update::Mappings;
                ("Save profile choice", None, None)
            }
            Self::Ignore(approval) => {
                approval.execute(host, false)?;
                ("Discovery preferences", None, None)
            }
            Self::LocalInput(approval) => return approval.execute().map(Output::LocalInputSaved),
            Self::TemplateFile(approval, root) => {
                let outcome = approval.execute(host)?;
                let rows = template_files::list(host, &root).map_err(|error| diagnostic(&error));
                return Ok(Output::TemplateWritten(outcome, rows));
            }
            Self::GeneratedDeployment(approval) => {
                return match approval.execute() {
                    Err(error @ Error::RecoveryRequired(_)) => Err(error),
                    result => Ok(Output::GeneratedDeployed(
                        result.map_err(|error| diagnostic(&error)),
                    )),
                };
            }
            Self::GeneratedUpdate(approval) => {
                return approval
                    .execute()
                    .map(|outcome| Output::GeneratedUpdated(Some(outcome)));
            }
            Self::GeneratedRecovery(location) => {
                return recover_reviewed_update(host, &location).map(Output::GeneratedUpdated);
            }
            Self::Conversion(approval) => {
                return approval
                    .execute()
                    .map(|outcome| Output::ConversionDone(Some(outcome)));
            }
            Self::ConversionRecovery(location) => {
                return recover_reviewed_conversion(host, &location).map(Output::ConversionDone);
            }
            Self::GeneratedDelete(approval, removal) => {
                return approval
                    .execute(host)
                    .map(|backup| Output::GeneratedDeleted(removal, backup));
            }
            Self::Batch(approval) => {
                let lock = WriterLock::acquire(host)?;
                let result =
                    dort_core::batch::execute_with_metadata(host, &lock, *approval, observer)?;
                return Ok(Output::Completed(Completion::files(
                    "Batch file operation",
                    result,
                )));
            }
            Self::Files(approval) => {
                let result = (*approval).execute_with_metadata(host, observer)?;
                return Ok(Output::Completed(Completion::files(
                    "File operation",
                    result,
                )));
            }
            Self::Init(approval, root) => (
                "Create/attach",
                Some((*approval).execute(host, observer)?),
                Some(root),
            ),
            Self::Rollback(approval, tid) => {
                let lock = WriterLock::acquire(host)?;
                recovery::execute_with_observer(host, &lock, approval, observer)?;
                ("Rollback", Some(tid), None)
            }
            Self::Bootstrap(approval, tid) => {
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
    pub host: HostContext,
    pub registry: std::result::Result<crate::services::DoctorReport, String>,
    pub history: std::result::Result<(usize, usize), String>,
}

pub enum Task {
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
    ToolsStandaloneCheckPrepare(crate::services::declared_tools::Input),
    ToolsCheck(Box<crate::services::declared_tools::CheckApproval>),
    ToolsInstallMissingPrepare(std::sync::Arc<crate::services::declared_tools::Checked>),
    ToolsInstallMissing(crate::services::declared_tools::InstallApproval),

    ToolAttempts,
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
    ReviewConversion(String),
    ReviewConversionRecovery,
    ReviewGeneratedDelete(String),
    DiscoveryTree(super::discovery_tree::Read),
    DiscoverContent(super::discover_content::Read),
    History,
    Diagnostics,
    HostValues,
    Git(super::git::Read),
    Versions(PathBuf),
    ReviewCleanup(PathBuf),
    ReviewRestoreVersion(PathBuf, dort_core::pins::CommitOid),
    ReviewIncoming {
        root: PathBuf,
        remote: String,
        branch: String,
    },
    ReviewMarkedPins(Vec<String>),
    ReviewPin {
        id: String,
        action: sync::FileAction,
    },
    GitPreview(super::git::PreviewRead),
    ToolsSettingsDetect {
        tool: dort_core::model::Tool,
        inputs: crate::services::inspection_defaults::Inputs,
    },
    ToolsSettingsSave {
        editor: crate::services::inspection_defaults::SettingsEditor,
        preview_only: bool,
    },
    Refresh,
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
    Secrets(Box<super::secrets::Page>),
    SecretSaved(dort_core::secrets::SecretResult),
    SecretDeleted(Box<super::secrets::Page>, Option<PathBuf>),
    ManifestChecked {
        report: Box<crate::services::CheckReport>,
        standalone: bool,
        tools: Vec<(String, &'static str)>,
    },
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

    ToolAttempts(std::result::Result<Vec<dort_core::tools::install::Attempt>, String>),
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
    ConversionDone(Option<ConvertOutcome>),
    /// Manifest backup kept after one generated mapping left dort.toml.
    GeneratedDeleted(dort_core::manifest_edit::FileRemoval, Option<PathBuf>),
    DiscoveryTree(super::discovery_tree::Report),
    DiscoverContent(super::discover_content::Report),
    History {
        rows: Vec<journal::Diagnosis>,
        error: Option<String>,
        generated_recovery: GeneratedRecovery,
        conversion_recovery: ConversionRecovery,
    },
    Diagnostics(Diagnostics),
    HostValues(Vec<dort_core::generated::HostValue>),
    Git(dort_core::git::Status),
    Versions(dort_core::sync::Versions),
    Cleanup(dort_core::sync::CleanupOutcome),
    Incoming(dort_core::sync::Incoming),
    GitPreview(super::git::PreviewReport),
    ToolsSettingsDetected(crate::services::inspection_defaults::SettingsEditor),
    ToolsSettingsSaved {
        preview_only: bool,
    },
    ToolSettingsRejected(String),
    Data(Data),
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
#[cfg(test)]
pub fn perform_scoped(
    task: Task,
    host: &HostContext,
    repository: Option<PathBuf>,
    requested: &[String],
    observer: impl FnMut(&Event) -> Result<()>,
) -> Result<Output> {
    perform_scoped_with_install_progress(task, host, repository, requested, observer, |_| {})
}
pub fn perform_scoped_with_install_progress(
    task: Task,
    host: &HostContext,
    repository: Option<PathBuf>,
    requested: &[String],
    observer: impl FnMut(&Event) -> Result<()>,
    installation_observer: impl FnMut(dort_core::tools::install::Event),
) -> Result<Output> {
    match task {
        Task::Secrets(super::secrets::Request::Open) => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            super::secrets::Page::load(host, &root).map(|page| Output::Secrets(Box::new(page)))
        }
        Task::Secrets(super::secrets::Request::Add(root, entry)) => {
            use dort_core::manifest_edit::{Change, Preview};
            let preview = Preview::prepare(host, &root, &Change::AddSecret(entry))?;
            Ok(Output::Preview(Pending::AddSecret(root, Box::new(preview))))
        }
        Task::Secrets(super::secrets::Request::Import(root, id)) => {
            let prepared =
                dort_core::secrets::PreparedSecretEdit::prepare_import(host, &root, &id)?;
            Ok(Output::Preview(Pending::Secret(
                crate::services::secrets::Prepared::Edit(Box::new(prepared)),
            )))
        }
        Task::Secrets(super::secrets::Request::Deploy(root, id)) => {
            let prepared = dort_core::secrets::PreparedSecretDeployment::prepare(host, &root, &id)?;
            Ok(Output::Preview(Pending::Secret(
                crate::services::secrets::Prepared::Deploy(Box::new(prepared)),
            )))
        }
        Task::Secrets(super::secrets::Request::Delete(root, id)) => {
            let preview = dort_core::secrets::removal::Preview::prepare(host, &root, &id)?;
            Ok(Output::Preview(Pending::DeleteSecret(Box::new(preview))))
        }
        Task::ReviewSecretSetup(root, setup) => {
            Ok(Output::Preview(Pending::SecretSetup(root, setup)))
        }
        Task::ToolsInstalledPrepare(input) => {
            crate::services::installed_tools::prepare(host, input)
                .map(Output::ToolsInstalledPreview)
        }
        Task::ToolsInstalledInspect(approval) => approval.inspect().map(Output::ToolsInstalled),
        Task::EnvironmentRecord => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::Run::latest(host, &root).map(Output::EnvironmentRecord)
        }
        Task::EnvironmentAbandon(check) => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::AbandonPreview::prepare(host, &root, check.as_deref())
                .map(|p| Output::Preview(Pending::EnvironmentAbandon(Box::new(p))))
        }
        Task::Environment { resume, check } => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::environment::Preview::prepare(
                host,
                &root,
                requested,
                resume,
                check.as_deref(),
            )
            .map(|p| Output::Preview(Pending::Environment(Box::new(p))))
        }
        Task::EnvironmentCheck { detection, resume } => {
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
            .finish_or_review(host)
        }
        Task::ToolsCheckPrepare(detection) => {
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
        Task::ToolsStandaloneCheckPrepare(input) => input
            .prepare_for_tools(host, true)
            .map(Output::ToolsCheckPreview),
        Task::ToolsCheck(approval) => approval.check(host).map(Output::ToolsChecked),
        Task::ToolsInstallMissingPrepare(checked) => checked
            .prepare_missing(host)
            .map(Output::ToolsMissingPreview),
        Task::ToolsInstallMissing(approval) => {
            let lock = dort_core::state::WriterLock::acquire(host)?;
            Ok(Output::ToolsMissingInstalled(approval.execute(
                host,
                &lock,
                installation_observer,
            )))
        }

        Task::ToolAttempts => Ok(Output::ToolAttempts(
            dort_core::tools::install::diagnose(host).map_err(|e| diagnostic(&e)),
        )),
        Task::ToolClosePrepare(request) => dort_core::tools::install::prepare_close(host, request)
            .map(|p| Output::ToolClosePreview(Box::new(p))),
        Task::ToolClose(approval) => Ok(Output::ToolClosed(
            (|| {
                let lock = dort_core::state::WriterLock::acquire(host)?;
                dort_core::tools::install::close(host, &lock, *approval)
            })()
            .map_err(|e| diagnostic(&e)),
        )),
        Task::ToolDeclaration(request) => {
            let repository = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            request
                .prepare(host, &repository, requested)
                .map(|p| Output::Preview(Pending::ToolDeclaration(Box::new(p))))
        }
        Task::ToolsSettingsDetect { tool, inputs } => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            crate::services::inspection_defaults::edit(
                host,
                root.join("dort.toml"),
                tool.id,
                inputs,
            )
            .map(Output::ToolsSettingsDetected)
        }
        Task::ToolsSettingsSave {
            editor,
            preview_only,
        } => {
            use crate::services::inspection_defaults::SettingsSave;
            Ok(
                match editor.save(host, repository.as_deref(), preview_only)? {
                    SettingsSave::Saved => Output::ToolsSettingsSaved { preview_only },
                    SettingsSave::InvalidInput(error) => {
                        Output::ToolSettingsRejected(diagnostic(&error))
                    }
                },
            )
        }
        Task::IgnoredPaths => Ok(Output::IgnoredPaths(
            dort_core::discovery_ignore::Rules::load(host)?
                .paths()
                .cloned()
                .collect(),
        )),
        Task::Ignore(path, ignored) => {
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
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            dort_core::generated::local_inputs::inspect(host, &root, &id)
                .map(|rows| Output::LocalInputs(id, rows))
        }
        Task::ReviewLocalInput(change) => {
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
        Task::ListTemplates(root) => template_files::list(host, &root).map(Output::TemplateList),
        Task::ListDraftSources(root) => template_files::list(host, &root).map(Output::DraftSources),
        Task::ReadDraftSource(root, path) => template_files::show(host, &root, &path)
            .map(|source| Output::DraftSource(path, Box::new(source))),
        Task::ShowTemplate(root, path) => template_files::show(host, &root, &path)
            .map(|source| Output::TemplateSource(Box::new(source))),
        Task::PreviewTemplate(root, path) => {
            let read = template_files::show(host, &root, &path)
                .map(Box::new)
                .map_err(|error| error.to_string());
            Ok(Output::TemplatePreview(path, read))
        }
        Task::ReviewTemplate(root, change, text) => {
            template_files::Preview::prepare(host, &root, *change, text)
                .map(|p| Output::Preview(Pending::TemplateFile(Box::new(p), root)))
        }
        Task::ReviewTemplateDelete(root, path) => template_files::Preview::prepare(
            host,
            &root,
            template_files::Change::Delete(template_files::show(host, &root, &path)?),
            String::new(),
        )
        .map(|p| Output::Preview(Pending::TemplateFile(Box::new(p), root))),
        Task::PreviewGenerated(id) => crate::services::preview_generated(
            host,
            &LocalConfig::load(host)?,
            repository.as_deref(),
            &id,
        )
        .map(|preview| Output::Generated(Box::new(preview))),
        Task::ReviewGeneratedDeployment(id) => crate::services::review_generated_deployment(
            host,
            repository.as_deref(),
            &id,
            requested,
        )
        .map(|p| Output::Preview(Pending::GeneratedDeployment(Box::new(p)))),
        Task::ReviewGeneratedUpdate(id, action) => crate::services::review_generated_update(
            host,
            repository.as_deref(),
            &id,
            requested,
            action,
        )
        .map(|p| Output::Preview(Pending::GeneratedUpdate(Box::new(p)))),
        Task::ReviewGeneratedRecovery => Ok(match pending_update(host)? {
            Some(location) => Output::Preview(Pending::GeneratedRecovery(location)),
            None => Output::GeneratedUpdated(None),
        }),
        Task::ReviewConversion(id) => crate::services::review_generated_conversion(
            host,
            repository.as_deref(),
            &id,
            requested,
        )
        .map(|p| Output::Preview(Pending::Conversion(Box::new(p)))),
        Task::ReviewGeneratedDelete(id) => {
            crate::services::generated_delete::review(host, repository.as_deref(), &id)
                .map(|review| Output::Preview(Pending::GeneratedDelete(Box::new(review.preview))))
        }
        Task::ReviewConversionRecovery => Ok(match pending_conversion(host)? {
            Some(location) => Output::Preview(Pending::ConversionRecovery(location)),
            None => Output::ConversionDone(None),
        }),
        Task::DiscoveryTree(read) => Ok(Output::DiscoveryTree(read.perform())),
        Task::DiscoverContent(read) => Ok(Output::DiscoverContent(read.perform(host))),
        Task::History => {
            let status = RecoveryStatus::read(host);
            let (rows, error) = history_rows(status.transactions);
            Ok(Output::History {
                rows,
                error,
                generated_recovery: recovery_notice(status.update),
                conversion_recovery: recovery_notice(status.conversion),
            })
        }
        Task::Diagnostics => Ok(Output::Diagnostics(Diagnostics {
            host: host.clone(),
            registry: LocalConfig::load(host)
                .map(|local| crate::services::doctor(host, &local))
                .map_err(|e| diagnostic(&e)),
            history: journal::diagnose(host)
                .map(|rows| {
                    (
                        rows.len(),
                        rows.iter().filter(|r| r.blocks_writes()).count(),
                    )
                })
                .map_err(|e| diagnostic(&e)),
        })),
        Task::HostValues => Ok(Output::HostValues(dort_core::generated::host_values(host))),
        Task::Git(read) => read.perform().map(Output::Git),
        Task::Versions(root) => dort_core::sync::versions(host, &root).map(Output::Versions),
        Task::ReviewCleanup(root) => {
            let preview = dort_core::sync::CleanupPreview::prepare(host, &root)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Cleanup(
                Box::new(preview),
            ))))
        }
        Task::ReviewRestoreVersion(root, commit) => {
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
        Task::ReviewMarkedPins(ids) => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            let git = crate::environment::resolve_git()?;
            let preview = dort_core::sync::Preview::pin_marked(host, &root, &git, ids)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Change(
                Box::new(preview),
            ))))
        }
        Task::ReviewPin { id, action } => {
            let root = LocalConfig::load(host)?.select_repository(repository.as_deref())?;
            let preview = action.review(host, &root, &id)?;
            Ok(Output::Preview(Pending::Sync(sync::Preview::Change(
                Box::new(preview),
            ))))
        }
        Task::GitPreview(read) => Ok(Output::GitPreview(read.perform())),
        Task::Refresh => load_scoped(host, repository.as_deref(), requested).map(Output::Data),
        Task::RefreshMappings(previous) => previous.refresh(host, repository.as_deref(), requested),
        Task::Check {
            manifest,
            requested,
        } => {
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
            if report.selected_tools == 0 {
                return Ok(Output::Checked { report, standalone });
            }
            let tools = crate::services::declared_tools::Input {
                manifest: report.manifest.clone(),
                profiles: requested,
                detection: crate::environment::inspection_inputs(),
            }
            .prepare_for_tools(host, true)?;
            super::full_check::Preview {
                tools,
                destination: super::full_check::Destination::Manifest(report, standalone),
            }
            .finish_or_review(host)
        }
        Task::Profiles {
            manifest,
            requested,
            apply,
        } => {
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
            let local = LocalConfig::load(host)?;
            crate::services::discover(host, &local, repository.as_deref()).map(Output::Discovery)
        }
        Task::Select(explicit) => {
            let local = LocalConfig::load(host)?;
            let root = local.select_repository(explicit.as_deref())?;
            dort_core::observation::validate_output_path(&root)?;
            if !root.is_dir() {
                return Err(Error::Invalid(
                    "repository selection must be an existing directory".into(),
                ));
            }
            let data = load_scoped(host, Some(&root), &[])?;
            Ok(Output::Selected(explicit.map(|_| root), data))
        }
        Task::Configuration(request) => {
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
                Request::Registry(change) => Preview::Registry(Box::new(
                    dort_core::local::registry_edit::Preview::prepare(host, change)?,
                )),
            };
            Ok(Output::Preview(Pending::Configuration(preview)))
        }
        Task::Profile(root, name, choice) => {
            dort_core::local::ProfilePreview::prepare(host, &root, &name, choice)
                .map(|p| Output::Preview(Pending::Profile(Box::new(p))))
        }
        Task::Clone { source, root, git } => {
            bootstrap::ClonePreview::prepare(host, &source, &root, &git)
                .map(|p| Output::Preview(Pending::Clone(Box::new(p))))
        }
        Task::Init { root, git } => BootstrapPreview::prepare(host, &root, &git)
            .map(|p| Output::Preview(Pending::Init(Box::new(p)))),
        Task::Batch(request) => {
            let local = LocalConfig::load(host)?;
            crate::services::batch_plan(host, &local, repository.as_deref(), requested, request)
                .map(|p| Output::Preview(Pending::Batch(Box::new(p))))
        }
        Task::Files(request) => {
            let local = LocalConfig::load(host)?;
            let snapshot =
                crate::services::observe(host, &local, repository.as_deref(), requested, request)?;
            Ok(Output::Preview(Pending::Files(Box::new(planner::plan(
                snapshot,
            )))))
        }
        Task::Rollback(r, t) => {
            recovery::preview(host, &r, &t).map(|p| Output::Preview(Pending::Rollback(p)))
        }
        Task::Bootstrap(r, t, action) => bootstrap::recovery_preview(host, &r, &t, action)
            .map(|p| Output::Preview(Pending::Bootstrap(p))),
        Task::Execute(approval) => approval.execute(host, observer),
    }
}
