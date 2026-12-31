//! Task progress and result views.
use super::{
    actions::{Approved, Pending, Task},
    app::App,
    components as ui,
    input::{Target, Wheel},
};
use dort_core::{
    adoption::{Boundary, Event, StepProgress},
    environment::{Item, Run, StepEvent},
    planner::Request,
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    text::{Line, Span, Text},
    widgets::Paragraph,
};
use std::borrow::Cow;

const INSTALL_TOTAL: usize = 6;
const INSTALL_STEPS: [&str; INSTALL_TOTAL] = [
    "Checking the selected tools",
    "Checking package managers",
    "Saving install record",
    "Installing package · 10-minute limit",
    "Checking package details",
    "Saving result",
];
fn install_step_label(tool: &str, position: usize) -> String {
    let label = INSTALL_STEPS[position - 1];
    if position == 4 {
        format!("Installing package {tool} · 10-minute limit")
    } else {
        format!("{label} for {tool}")
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKey {
    InstallStep {
        tool: String,
        position: usize,
    },
    Transaction {
        transaction_id: String,
        sequence: usize,
        boundary: Boundary,
    },
    EnvironmentToolCheck,
    EnvironmentStep(usize),
    Work {
        label: String,
        position: usize,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub key: EventKey,
    pub label: String,
    pub progress: Option<StepProgress>,
}
impl LogEntry {
    pub fn from_install(tool: &str, event: dort_core::tools::install::Event) -> Self {
        use dort_core::tools::install::Event::*;
        let position = match event {
            FreshValidation => 1,
            FreshInspection => 2,
            IntentDurable => 3,
            Installing => 4,
            PostInspection => 5,
            OutcomeDurable => 6,
        };
        Self {
            key: EventKey::InstallStep {
                tool: tool.to_owned(),
                position,
            },
            label: install_step_label(tool, position),
            progress: Some(StepProgress {
                position,
                total: INSTALL_TOTAL,
            }),
        }
    }
    pub fn from_event(event: &Event) -> Self {
        let label = match event.subject.as_deref() {
            Some(subject) if !subject.is_empty() => format!("{} {subject}", event.action),
            _ => event.action.to_owned(),
        };
        Self {
            key: EventKey::Transaction {
                transaction_id: event.transaction_id.clone(),
                sequence: event.sequence,
                boundary: event.boundary,
            },
            label,
            progress: event.progress,
        }
    }
    pub fn from_step(event: &StepEvent) -> Self {
        match event {
            StepEvent::CheckingInstalledTools => Self {
                key: EventKey::EnvironmentToolCheck,
                label: "Checking installed tools".to_owned(),
                progress: None,
            },
            StepEvent::Applying {
                item,
                position,
                total,
            } => Self {
                key: EventKey::EnvironmentStep(*position),
                label: match item {
                    Item::Tool(id) => format!("Install tool {id}"),
                    Item::File(id) => format!("Apply file change {id}"),
                    Item::Script(id) => format!("Run script {id}"),
                },
                progress: Some(StepProgress {
                    position: *position,
                    total: *total,
                }),
            },
        }
    }
    pub fn from_work(label: &str, progress: Option<StepProgress>) -> Self {
        Self {
            key: EventKey::Work {
                label: label.to_owned(),
                position: progress.map_or(0, |progress| progress.position),
            },
            label: label.to_owned(),
            progress,
        }
    }
}
#[derive(Clone)]
pub struct Activity {
    pub operation: &'static str,
    pub scope: Vec<(&'static str, String)>,
    pub log: Vec<LogEntry>,
    pub provider_inspection: bool,
}
pub struct Failure {
    pub cause: String,
    pub activity: Option<Activity>,
    pub recovery: Option<Box<dort_core::journal::WriteBlocker>>,
}
pub(super) enum ResultMessage {
    Text(String),
    ScriptRun(String),
    EnvironmentRun(Run),
}
impl ResultMessage {
    pub(super) fn exportable_text(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::ScriptRun(text) => Some(Cow::Borrowed(text)),
            Self::EnvironmentRun(run) => run.script_output().map(Cow::Borrowed),
            Self::Text(_) => None,
        }
    }
    pub(super) fn plain_text(&self) -> Cow<'_, str> {
        match self {
            Self::Text(text) | Self::ScriptRun(text) => Cow::Borrowed(text),
            Self::EnvironmentRun(run) => Cow::Owned(run.human()),
        }
    }

    fn styled_lines(&self) -> Vec<Line<'static>> {
        match self {
            Self::Text(text) | Self::ScriptRun(text) => styled_detail_lines(text),
            Self::EnvironmentRun(run) => {
                let mut lines = vec![detail_line(&ResultDetail::Note(run.heading()))];
                lines.extend(
                    run.display_rows()
                        .map(|row| ui::metadata(row.id, row.status)),
                );
                if let Some(output) = run.script_output() {
                    lines.extend(styled_detail_lines(output));
                }
                lines
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultDetail {
    Note(String),
    Field { label: String, value: String },
}
pub struct Receipt {
    pub operation: &'static str,
    pub transaction_id: Option<String>,
    pub activity: Option<Activity>,
    pub failed: bool,
    pub details: Option<Vec<ResultDetail>>,
}
fn batch_label(action: dort_core::batch::Action) -> &'static str {
    match action {
        dort_core::batch::Action::Adopt => "Adopt selected files",
        dort_core::batch::Action::Apply => "Apply selected file links",
        dort_core::batch::Action::Keep => "Unmanage selected files",
        dort_core::batch::Action::Remove => "Delete selected files",
    }
}
impl Activity {
    pub fn record(&mut self, entry: LogEntry) {
        if let Some(index) = self.log.iter().position(|item| item.key == entry.key) {
            self.log.remove(index);
        }
        self.log.push(entry);
    }
    pub fn for_task(task: &Task, app: &App) -> Self {
        let operation = match task {
            Task::ExportScriptOutput(..) => "Save private script output",
            Task::Scripts(_) => "Prepare script workflow",
            Task::Secrets(super::secrets::Request::Add(..)) => "Check secret settings",
            Task::Secrets(super::secrets::Request::Import(..)) => "Prepare encrypted copy",
            Task::Secrets(super::secrets::Request::Delete(..)) => "Review secret deletion",
            Task::Secrets(_) => "Read secrets",
            Task::ReviewSecretSetup(_, setup) => setup.label(),
            Task::ToolsInstalledPrepare(_) => "Review package inspection",
            Task::ToolsInstalledInspect(_) => "Inspect installed packages",
            Task::Environment { resume: true, .. } => "Review environment resume",
            Task::Environment { resume: false, .. } => "Review environment plan",
            Task::EnvironmentCheck { .. } => "Review environment check",
            Task::ToolsCheckPrepare(_) => "Review declared tool checks",
            Task::ToolsCheck(_) => "Check declared tools",
            Task::ToolsInstallMissingPrepare(_) => "Review missing tools",
            Task::ToolsInstallMissing(_) => "Install missing tools",
            Task::DiscoverContent(_)
            | Task::DriftDiff(_)
            | Task::DiscoveryTree(_)
            | Task::GitPreview(_)
            | Task::PreviewTemplate(..)
            | Task::PollDeclarations(_) => {
                unreachable!("private passive reads have no activity surface")
            }
            Task::InspectLocalInputs(_) => "Read local inputs",
            Task::ReviewLocalInput(_) => "Review local input",
            Task::ListTemplates(_) => "List template files",
            Task::ListDraftSources(_) => "List template files for this draft",
            Task::ReadDraftSource(..) => "Read template file for this draft",
            Task::ShowTemplate(..) => "Read template source",
            Task::ReviewTemplate(..) => "Review template file",
            Task::ReviewTemplateDelete(..) => "Review template file deletion",
            Task::PreviewGenerated(_) => "Preview generated file",
            Task::ReviewGeneratedDeployment(_) => "Review deployment",
            Task::ReviewGeneratedUpdate(_, action) => {
                crate::services::generated_update::review_label(*action)
            }
            Task::ReviewGeneratedRecovery => "Review generated recovery",
            Task::ReviewGeneratedArchive(kind) => {
                crate::services::generated_recovery::archive_label(*kind)
            }
            Task::ReviewConversion(_) => crate::services::generated_convert::REVIEW_LABEL,
            Task::ReviewGeneratedDelete(_) => "Review generated file deletion",
            Task::ReviewConversionRecovery => "Review conversion recovery",
            Task::IgnoredPaths => "Manage ignored paths",
            Task::Ignore(..) => "Preview discovery preferences",
            Task::Refresh => "Refresh repository",
            Task::RefreshMappings(_) => "Update file mappings",
            Task::History => "Load recovery history",
            Task::OperationHistory | Task::OlderHistory(_) => "Load history",
            Task::SearchHistory(..) => "Search history",
            Task::Backups | Task::OlderBackups(_) => "Load saved copies",
            Task::SearchBackups(..) => "Search saved copies",
            Task::EventCopies(_) => "Load event details",
            Task::ReviewBackup(..) => "Review private copy",
            Task::ReviewBackupVersion(_) => "Compare saved version",
            Task::Diagnostics => "Check Dort setup",
            Task::HostValues => "Read host values",
            Task::Discover => "Discover files",
            Task::Check { .. } => "Check manifest",
            Task::Profile(..) => "Review profile choice",
            Task::Profiles { .. } => "Read profile selection",
            Task::Select(_) => "Select session repository",
            Task::Configuration(request) => match request.as_ref() {
                super::configuration::Request::OpenRepair(..) => "Open manifest repair draft",
                super::configuration::Request::Repair(..) => "Review manifest diff",
                _ => "Preview configuration change",
            },
            Task::EnvironmentAbandon(_) => "Review environment abandonment",
            Task::EnvironmentRecord => "Read environment run",
            Task::Clone { .. } => "Preview clone and registration",
            Task::Init { .. } => "Preview create/attach",
            Task::Files(_) => "Prepare file review",
            Task::Batch(request) => batch_label(request.action()),
            Task::Rollback(..) => "Review undo",
            Task::Resolve(..) => "Review keeping current files",
            Task::ReviewHandoff(request) => request.review_label(),
            Task::ReviewApplyTakeover(_) => "Review force take over and apply",
            Task::Bootstrap(..) => "Preview repository setup recovery",
            Task::Git(_) => "Check Git status",
            Task::Versions(..) => "Read pinned versions",
            Task::ReviewCleanup(_) => "Review old versions to remove",
            Task::ReviewRestoreVersion(..) => "Review pinned version restore",
            Task::ReviewIncoming { .. } => "Review incoming fetch",
            Task::ReviewMarkedPins { action, .. } => match action {
                crate::services::sync::FileAction::Pin => "Review pin for marked files",
                crate::services::sync::FileAction::SwitchToLive => {
                    "Review switch to live for marked files"
                }
                crate::services::sync::FileAction::Repair => "Review pin repair for marked files",
            },
            Task::ReviewPin { action, .. } => match action {
                crate::services::sync::FileAction::Pin => "Review pin",
                crate::services::sync::FileAction::Repair => "Review pin repair",
                crate::services::sync::FileAction::SwitchToLive => "Review switch to live",
            },
            Task::ToolAttempts(_) => "Read install records",
            Task::ToolClosePrepare(_) => "Review fresh check and record close",
            Task::ToolClose(_) => "Check package manager and close an unchanged record",
            Task::ToolDeclaration(_) => "Preview declaration change (manifest only)",
            Task::ToolsNpmPrefixDiscover(_) => "Discover native npm install location",
            Task::ToolsSettingsOverview(_) | Task::ToolsSettingsDetect { .. } => {
                "Find tool settings (no execution)"
            }
            Task::ToolsSettingsSave {
                preview_only: true, ..
            } => "Validate tool settings (no execution)",
            Task::ToolsSettingsSave {
                preview_only: false,
                ..
            } => "Save host-local tool settings (no execution)",
            Task::Execute(approved) => {
                if let Some(reviewed) = &app.reviewed_activity {
                    return reviewed.clone();
                }
                match approved {
                    Approved::Scripts(p) => p.label(),
                    Approved::Sync(_) => "Pinned version change",
                    Approved::Handoff(_) => "Repository handoff",
                    Approved::ApplyTakeover { .. } => "Force take over and apply",
                    Approved::Secret(_) => "Write secret",
                    Approved::AddSecret(..) => "Save secret settings",
                    Approved::DeleteSecret(..) => "Delete secret",
                    Approved::SecretSetup(_, setup) => setup.label(),
                    Approved::ToolDeclaration(_) => "Tool declaration",
                    Approved::Environment(_) => "Run environment",
                    Approved::FullCheck(_) => "Run checks",
                    Approved::EnvironmentAbandon(_) => "Abandon environment run",
                    Approved::Profile(_) => "Save profile choice",
                    Approved::LocalInput(_) => "Save local settings",
                    Approved::TemplateFile(..) => "Save template file",
                    Approved::GeneratedDeployment(_) => "Deploy generated file",
                    Approved::GeneratedUpdate(p) => {
                        crate::services::generated_update::confirmation_label(p.action())
                    }
                    Approved::GeneratedRecovery(location) => {
                        crate::services::generated_update::recovery_label(location.action)
                    }
                    Approved::Conversion(_) => {
                        crate::services::generated_convert::CONFIRMATION_LABEL
                    }
                    Approved::GeneratedArchive(_) => "Archive generated record",
                    Approved::ConversionRecovery(_) => {
                        crate::services::generated_convert::RECOVERY_LABEL
                    }
                    Approved::GeneratedDelete(..) => {
                        crate::services::generated_delete::CONFIRMATION_LABEL
                    }
                    Approved::Configuration(_) => "Save configuration change",
                    Approved::Ignore(_) => "Discovery preferences",
                    Approved::Files(_) => "File operation",
                    Approved::Batch(_) => "Batch file operation",
                    Approved::Clone(..) => "Clone and register",
                    Approved::Init(..) => "Create/attach",
                    Approved::Rollback(..) => "Undo operation",
                    Approved::Resolve(..) => "Keep current files",
                    Approved::Backup(..) => "Create private copy",
                    Approved::BackupRestore(_) => "Restore this version",
                    Approved::Bootstrap(..) => "Repository setup recovery",
                }
            }
        };
        let mut scope = vec![];
        match task {
            Task::ToolsInstallMissing(approval) => {
                scope.push(("Manifest", approval.scope().0.display().to_string()));
                scope.push((
                    "Profiles",
                    approval
                        .scope()
                        .1
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                scope.push(("Reviewed tools", approval.tools().join(", ")));
                scope.push((
                    "Install order",
                    "One tool at a time. If one fails, some changes may remain.".into(),
                ));
            }
            Task::ToolsInstallMissingPrepare(checked) => scope.push((
                "Manifest",
                checked.reconciliation.scope.manifest.display().to_string(),
            )),
            Task::ToolAttempts(_) => scope.push(("Scope", "Install records on this host".into())),
            Task::ToolClosePrepare(request) => scope.push(("Record", request.id.clone())),
            Task::ToolClose(_) => scope.push((
                "Scope",
                "Fresh package-manager check; closes an unchanged record only".into(),
            )),
            Task::ToolsInstalledInspect(approval) => {
                scope.push((
                    "Programs",
                    approval
                        .review()
                        .inspections
                        .iter()
                        .map(|q| q.provider.executable.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                scope.push((
                    "Scope",
                    "Approved package-manager queries; no installation".into(),
                ));
            }
            Task::ToolsCheck(approval) => {
                let review = approval.review();
                scope.push(("Manifest", review.scope.manifest.display().to_string()));
                scope.push((
                    "Reviewed tools",
                    review
                        .bindings
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                scope.push((
                    "Scope",
                    "Approved package-manager checks; no installs".into(),
                ));
            }
            // Only public scope metadata; never inspect Read, disclosure state or Diff.patch.
            Task::Git(_) => {
                scope.push((
                    "Git repository",
                    app.git_view
                        .root
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Unavailable".into()),
                ));
            }
            Task::Versions(root, _)
            | Task::ReviewRestoreVersion(root, _)
            | Task::ReviewCleanup(root) => {
                scope.push(("Git repository", root.display().to_string()));
            }
            Task::History | Task::OperationHistory | Task::Diagnostics => {
                scope.push(("Scope", "All local repositories".into()))
            }
            Task::Check {
                manifest: Some(path),
                requested,
            }
            | Task::Profiles {
                manifest: path,
                requested,
                ..
            } => {
                scope.push(("Manifest", path.display().to_string()));
                scope.push(("Additions", requested.join(", ")));
            }
            Task::Rollback(repository, transaction)
            | Task::Resolve(repository, transaction)
            | Task::Bootstrap(repository, transaction, _) => {
                scope.push(("Repository ID", repository.clone()));
                scope.push(("Operation ID", transaction.clone()));
            }
            Task::ReviewHandoff(request) => {
                if let Some(root) = app
                    .repository
                    .as_ref()
                    .or_else(|| app.data.as_ref().and_then(|data| data.repository.as_ref()))
                {
                    scope.push(("Repository", root.display().to_string()));
                }
                match request {
                    super::actions::HandoffRequest::UnmanageRepository => scope.push((
                        "Scope",
                        "All verified installed links and active pins".into(),
                    )),
                }
            }
            Task::ReviewApplyTakeover(selection) => {
                scope.push(("Repository", selection.repository.display().to_string()));
                scope.push((
                    "Take over links",
                    selection
                        .blocked
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                if !selection.remaining.is_empty() {
                    scope.push(("Then apply", selection.remaining.join(", ")));
                }
            }
            _ => {
                let root = match task {
                    Task::Init { root, .. } => Some(root),
                    Task::Select(root) => root.as_ref(),
                    _ => app.repository.as_ref(),
                };
                if let Some(root) = root {
                    scope.push(("Repository", root.display().to_string()));
                } else {
                    scope.push((
                        "Selection",
                        "Registered active (or none); resolved afresh by service".into(),
                    ));
                    if !matches!(task, Task::Select(_))
                        && let Some(root) = app.data.as_ref().and_then(|d| d.repository.as_ref())
                    {
                        scope.push(("Prior root", root.display().to_string()));
                    }
                }
            }
        }
        match task {
            Task::Files(Request::Adopt { mapping }) => {
                scope.push(("Mapping ID", mapping.id.clone()))
            }
            Task::Files(Request::Unmanage { id, .. }) => scope.push(("Mapping ID", id.clone())),
            Task::Files(Request::Apply) => scope.push((
                "Scope",
                "Full active profile union; reviewed execution scope".into(),
            )),
            Task::Batch(request) => {
                let ids = match request {
                    dort_core::batch::Request::Adopt(items) => {
                        items.iter().map(|m| m.id.clone()).collect::<Vec<_>>()
                    }
                    dort_core::batch::Request::Apply(ids)
                    | dort_core::batch::Request::Keep(ids, _)
                    | dort_core::batch::Request::Remove(ids, _) => ids.clone(),
                };
                scope.push(("Mapping IDs", ids.join(", ")));
            }
            _ => (),
        }
        Self {
            operation,
            scope,
            log: vec![],
            provider_inspection: matches!(
                task,
                Task::ToolsCheck(_) | Task::ToolsInstalledInspect(_)
            ),
        }
    }
    pub fn for_pending(pending: &Pending) -> Self {
        let (operation, scope) = match pending {
            Pending::Scripts(p) => {
                let (path, profiles) = p.scope();
                let mut scope = vec![("Repository", path.display().to_string())];
                if !profiles.is_empty() {
                    scope.push(("Active profiles", profiles.join(", ")));
                }
                (p.label(), scope)
            }
            Pending::Sync(preview) => (preview.label(), vec![]),
            Pending::Handoff(preview) => {
                let verified = preview
                    .rows()
                    .iter()
                    .filter(|row| row.blocker.is_none())
                    .collect::<Vec<_>>();
                let skipped = preview.rows().len().saturating_sub(verified.len());
                let ids = verified
                    .iter()
                    .map(|row| row.id.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                let releases = verified
                    .iter()
                    .filter_map(|row| {
                        row.release
                            .as_ref()
                            .map(|commit| format!("{} at {}", row.id, commit.as_str()))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut scope = vec![("Links", if ids.is_empty() { "None".into() } else { ids })];
                if skipped > 0 {
                    scope.push(("Skipped entries", skipped.to_string()));
                }
                scope.push((
                    "Released pins",
                    if releases.is_empty() {
                        "None".into()
                    } else {
                        releases
                    },
                ));
                (preview.action().label(), scope)
            }
            Pending::ApplyTakeover(preview) => (
                "Review force take over and apply",
                vec![
                    (
                        "Take over links",
                        preview
                            .handoff
                            .rows()
                            .iter()
                            .map(|row| row.id.clone())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    (
                        "Then apply",
                        preview
                            .apply
                            .as_ref()
                            .map(|plan| {
                                plan.items
                                    .iter()
                                    .flat_map(|item| {
                                        item.files
                                            .iter()
                                            .filter(|file| {
                                                matches!(
                                                    file.outcome,
                                                    dort_core::planner::Outcome::Change
                                                )
                                            })
                                            .map(|file| file.id.clone())
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_else(|| "None".into()),
                    ),
                ],
            ),
            Pending::Secret(prepared) => (prepared.label(), vec![]),
            Pending::AddSecret(..) | Pending::DeleteSecret(_) => {
                (pending.confirmation_label(), vec![])
            }
            Pending::SecretSetup(_, setup) => (setup.label(), vec![]),
            Pending::Configuration(super::configuration::Preview::Repair(p)) => (
                "Save repaired manifest",
                vec![("Repository", p.repository().display().to_string())],
            ),
            Pending::Configuration(change) => (change.label(), vec![]),
            Pending::ToolDeclaration(p) => (
                match p.change {
                    Some(dort_core::tools::declaration::Change::Remove) => {
                        "Remove tool declaration"
                    }
                    _ => "Save tool declaration",
                },
                vec![
                    ("Repository", p.repository.display().to_string()),
                    ("Tool", p.tool.id.clone()),
                ],
            ),
            Pending::FullCheck(_) => ("Check files and tools", vec![]),
            Pending::EnvironmentAbandon(p) => (
                "Abandon environment run",
                vec![("Repository", p.repository().display().to_string())],
            ),
            Pending::Clone(p) => (
                "Clone and register",
                vec![("New folder", p.destination().display().to_string())],
            ),
            Pending::Environment(_) => ("Run environment setup", vec![]),
            Pending::Profile(_) => ("Save profile choice", vec![]),
            Pending::LocalInput(p) => (
                pending.confirmation_label(),
                vec![("Generated file", p.review().id.to_owned())],
            ),
            Pending::TemplateFile(p, root) => (
                pending.confirmation_label(),
                vec![
                    ("Repository", root.display().to_string()),
                    ("Template", p.review().path.display().to_string()),
                ],
            ),
            Pending::GeneratedDeployment(p) => (
                "Deploy generated file",
                vec![("Destination", p.review().destination.display().to_string())],
            ),
            Pending::GeneratedUpdate(p) => (
                crate::services::generated_update::confirmation_label(p.action()),
                vec![("Destination", p.review().destination.display().to_string())],
            ),
            Pending::GeneratedRecovery(location) => (
                crate::services::generated_update::recovery_label(location.action),
                vec![("Destination", location.destination.display().to_string())],
            ),
            Pending::Conversion(p) => (
                crate::services::generated_convert::CONFIRMATION_LABEL,
                vec![
                    ("Destination", p.review().destination.display().to_string()),
                    ("Template file", p.review().template.display().to_string()),
                ],
            ),
            Pending::GeneratedDelete(p) => (
                crate::services::generated_delete::CONFIRMATION_LABEL,
                p.removal().map_or_else(Vec::new, |removal| {
                    vec![
                        ("Destination", removal.destination.display().to_string()),
                        (
                            "Template",
                            removal.template.as_ref().map_or_else(
                                || "In dort.toml".into(),
                                |path| path.display().to_string(),
                            ),
                        ),
                    ]
                }),
            ),
            Pending::ConversionRecovery(location) => (
                crate::services::generated_convert::RECOVERY_LABEL,
                vec![("Destination", location.destination.display().to_string())],
            ),
            Pending::GeneratedArchive(review) => (
                "Archive generated record",
                vec![("Operation ID", review.operation_id.clone())],
            ),
            Pending::Ignore(_) => (
                "Discovery preferences",
                vec![("Scope", "Local HOME discovery only".into())],
            ),
            Pending::Files(plan) => (
                super::review::file_action(&plan.inputs.request),
                vec![
                    ("Repository", plan.inputs.repository.display().to_string()),
                    (
                        "Profiles",
                        plan.inputs
                            .active_profiles
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    (
                        "Mapping IDs",
                        plan.files
                            .iter()
                            .map(|f| f.id.clone())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                ],
            ),
            Pending::Batch(plan) => {
                let operation = batch_label(plan.inputs.action);
                let mut scope = plan
                    .items
                    .first()
                    .map(|p| {
                        vec![
                            ("Repository", p.inputs.repository.display().to_string()),
                            (
                                "Profiles",
                                p.inputs
                                    .active_profiles
                                    .iter()
                                    .cloned()
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            ),
                        ]
                    })
                    .unwrap_or_default();
                scope.push((
                    "Mapping IDs",
                    plan.items
                        .iter()
                        .flat_map(|p| p.files.iter().map(|f| f.id.clone()))
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                (operation, scope)
            }
            Pending::Init(preview) => (
                if preview.report.create {
                    "Create local repository"
                } else {
                    "Attach local repository"
                },
                vec![(
                    "Repository",
                    preview.report.repository.display().to_string(),
                )],
            ),
            Pending::Backup(preview) => (
                "Copy backup",
                vec![("New file", preview.target().display().to_string())],
            ),
            Pending::BackupVersion(review) => (
                "Compare saved version",
                vec![("File to replace", review.target().display().to_string())],
            ),
            Pending::Rollback(preview) => (
                "Undo operation",
                vec![("Action", preview.title().to_owned())],
            ),
            Pending::Resolve(preview, _) => (
                "Keep current files",
                vec![("Operation ID", preview.operation_id().to_owned())],
            ),
            Pending::Bootstrap(preview) => (
                match preview.action {
                    dort_core::bootstrap::RecoveryAction::Resume => "Resume setup",
                    dort_core::bootstrap::RecoveryAction::Abandon => "Abandon setup",
                },
                vec![
                    ("Repository", preview.repository.display().to_string()),
                    ("Operation ID", preview.transaction_id.clone()),
                ],
            ),
        };
        Self {
            operation,
            scope,
            log: vec![],
            provider_inspection: matches!(pending, Pending::FullCheck(_)),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RenderState {
    Running,
    Completed,
    Failed,
}
#[derive(Clone, Copy)]
enum EntryState {
    Done,
    Active,
    Failed,
    Pending,
}
fn line_is_empty(line: &Line<'_>) -> bool {
    line.spans.iter().all(|span| span.content.is_empty())
}
fn transaction_id(activity: Option<&Activity>) -> Option<&str> {
    activity?
        .log
        .iter()
        .rev()
        .find_map(|entry| match &entry.key {
            EventKey::Transaction { transaction_id, .. } => Some(transaction_id.as_str()),
            _ => None,
        })
}
fn progress_bar(position: usize, total: usize, available: usize) -> Line<'static> {
    let width = available.min(40);
    let position = position.min(total);
    let filled = if position == 0 {
        0
    } else {
        (position * width).div_ceil(total).min(width)
    };
    Line::from(vec![
        Span::styled(ui::glyphs::BAR_FULL.repeat(filled), ui::accent()),
        Span::styled(ui::glyphs::BAR_EMPTY.repeat(width - filled), ui::muted()),
    ])
}
fn indeterminate_bar(motion: &ui::motion::Indicator, available: usize) -> Line<'static> {
    let width = available.min(40);
    let filled = ui::motion::sweep_segment(width);
    let start = motion.sweep(width);
    Line::from(vec![
        Span::styled(ui::glyphs::BAR_EMPTY.repeat(start), ui::muted()),
        Span::styled(ui::glyphs::BAR_FULL.repeat(filled), ui::accent()),
        Span::styled(
            ui::glyphs::BAR_EMPTY.repeat(width - filled - start),
            ui::muted(),
        ),
    ])
}
fn completed_bar(available: usize) -> Line<'static> {
    let width = available.min(40);
    if width == 0 {
        return Line::raw("");
    }
    Line::from(Span::styled(
        ui::glyphs::BAR_FULL.repeat(width),
        ui::accent(),
    ))
}
fn latest_progress(activity: Option<&Activity>) -> Option<StepProgress> {
    activity?.log.iter().rev().find_map(|entry| entry.progress)
}
fn append_band(lines: &mut Vec<Line<'static>>, bar: Line<'static>, progress: Option<StepProgress>) {
    lines.push(bar);
    match progress {
        Some(StepProgress { position, total }) if total > 1 => lines.push(Line::styled(
            format!("Step {position} of {total}"),
            ui::note(),
        )),
        _ => lines.push(Line::raw("")),
    }
}
fn append_running_progress(
    lines: &mut Vec<Line<'static>>,
    activity: Option<&Activity>,
    motion: &ui::motion::Indicator,
    available: usize,
) {
    let checking_tools = activity
        .and_then(|activity| activity.log.last())
        .is_some_and(|entry| entry.key == EventKey::EnvironmentToolCheck);
    let progress =
        latest_progress(activity).filter(|progress| !checking_tools && progress.total > 1);
    let bar = match progress {
        Some(StepProgress { position, total }) => progress_bar(position, total, available),
        None => indeterminate_bar(motion, available),
    };
    append_band(lines, bar, progress);
}
pub(super) fn append_finished_progress(
    lines: &mut Vec<Line<'static>>,
    activity: Option<&Activity>,
    state: RenderState,
    available: usize,
) {
    if state == RenderState::Running {
        append_running_progress(
            lines,
            activity,
            &ui::motion::Indicator::default(),
            available,
        );
        return;
    }
    let progress = activity
        .filter(|activity| !activity.log.is_empty())
        .and_then(|activity| latest_progress(Some(activity)))
        .filter(|progress| progress.total > 1)
        .map(|progress| StepProgress {
            position: if state == RenderState::Completed {
                progress.total
            } else {
                progress.position.min(progress.total)
            },
            total: progress.total,
        });
    let bar = match progress {
        Some(StepProgress { position, total }) => progress_bar(position, total, available),
        None => completed_bar(available),
    };
    append_band(lines, bar, progress);
}
fn append_operation_id(lines: &mut Vec<Line<'static>>, id: Option<&str>) {
    if let Some(id) = id {
        lines.push(ui::metadata("Operation ID", id));
    }
}
fn starting_line(symbol: &str, label: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{symbol} "), ui::accent()),
        Span::styled(ui::inline(label), ui::accent()),
    ])
}
fn action_line(label: &str, progress: Option<StepProgress>, state: EntryState) -> Line<'static> {
    let (symbol, symbol_style, label_style) = match state {
        EntryState::Done => (ui::glyphs::COMPLETE, ui::success(), ui::muted()),
        EntryState::Active => (ui::glyphs::EXPAND, ui::accent(), ui::accent()),
        EntryState::Failed => (ui::glyphs::FAILED, ui::danger(), ui::danger()),
        EntryState::Pending => (ui::glyphs::PENDING, ui::muted(), ui::muted()),
    };
    let mut spans = vec![
        Span::styled(format!("{symbol} "), symbol_style),
        Span::styled(ui::inline(label), label_style),
    ];
    if let Some(StepProgress { position, total }) = progress
        && total > 1
    {
        spans.push(Span::styled(
            format!(" · {position} of {total}"),
            ui::muted(),
        ));
    }
    Line::from(spans)
}
pub(super) fn append_actions(
    lines: &mut Vec<Line<'static>>,
    activity: Option<&Activity>,
    state: RenderState,
) -> bool {
    let Some(activity) = activity.filter(|activity| !activity.log.is_empty()) else {
        return false;
    };
    if !lines.is_empty() && !lines.last().is_some_and(line_is_empty) {
        lines.push(Line::raw(""));
    }
    lines.push(ui::reader::section("Actions"));
    let install_only = activity
        .log
        .iter()
        .all(|entry| matches!(entry.key, EventKey::InstallStep { .. }));
    if install_only {
        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for entry in &activity.log {
            let EventKey::InstallStep { tool, position } = &entry.key else {
                unreachable!("install-only log contains an install step")
            };
            let tool = tool.as_str();
            if let Some((_, positions)) = groups.iter_mut().find(|(id, _)| *id == tool) {
                positions.push(*position);
            } else {
                groups.push((tool, vec![*position]));
            }
        }
        let multiple = groups.len() > 1;
        let last_group = groups.len().saturating_sub(1);
        for (index, (tool, positions)) in groups.iter().enumerate() {
            if multiple {
                lines.push(ui::reader::section(&ui::inline(tool)));
            }
            let active = positions.last().copied();
            let all_done = state == RenderState::Completed || index != last_group;
            for (step, label) in INSTALL_STEPS.iter().enumerate() {
                let position = step + 1;
                let entry_state = if all_done {
                    EntryState::Done
                } else {
                    match active {
                        Some(active) if position < active => EntryState::Done,
                        Some(active) if position == active => {
                            if state == RenderState::Failed {
                                EntryState::Failed
                            } else {
                                EntryState::Active
                            }
                        }
                        _ => EntryState::Pending,
                    }
                };
                let progress = Some(StepProgress {
                    position,
                    total: INSTALL_TOTAL,
                });
                lines.push(action_line(label, progress, entry_state));
            }
        }
        return true;
    }
    let last = activity.log.len() - 1;
    for (index, entry) in activity.log.iter().enumerate() {
        let entry_state = match state {
            RenderState::Completed => EntryState::Done,
            RenderState::Failed if index == last => EntryState::Failed,
            RenderState::Failed => EntryState::Done,
            RenderState::Running if index == last => EntryState::Active,
            RenderState::Running => EntryState::Done,
        };
        lines.push(action_line(&entry.label, entry.progress, entry_state));
    }
    if state == RenderState::Running
        && let Some(tool) = activity
            .log
            .iter()
            .rev()
            .find_map(|entry| match &entry.key {
                EventKey::InstallStep { tool, .. } => Some(tool.as_str()),
                _ => None,
            })
    {
        let max = activity
            .log
            .iter()
            .filter_map(|entry| match &entry.key {
                EventKey::InstallStep {
                    tool: current,
                    position,
                } if current == tool => Some(*position),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        for position in max + 1..=INSTALL_TOTAL {
            let label = install_step_label(tool, position);
            let progress = Some(StepProgress {
                position,
                total: INSTALL_TOTAL,
            });
            lines.push(action_line(&label, progress, EntryState::Pending));
        }
    }
    true
}
fn scope(lines: &mut Vec<Line<'static>>, activity: Option<&Activity>) {
    if let Some(activity) = activity {
        for (label, value) in &activity.scope {
            lines.push(ui::metadata(label, value));
        }
    }
}
fn detail_line(detail: &ResultDetail) -> Line<'static> {
    match detail {
        ResultDetail::Note(text) => Line::styled(ui::inline(text), ui::note()),
        ResultDetail::Field { label, value } => ui::metadata(label, value),
    }
}
fn styled_detail_lines(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                return Line::raw("");
            }
            if let Some((label, value)) = line.split_once(": ")
                && !label.is_empty()
                && label.chars().count() <= 24
                && label.chars().next().is_some_and(char::is_alphabetic)
            {
                return ui::metadata(label, value);
            }
            Line::styled(ui::inline(line), ui::note())
        })
        .collect()
}
fn panel(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    title: &str,
    banner: &str,
    danger: bool,
    lines: Vec<Line<'static>>,
) {
    let block = ui::pane(title, false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let banner_height = u16::from(!banner.is_empty()).min(inner.height);
    if banner_height != 0 {
        frame.render_widget(
            Paragraph::new(ui::chrome_clip(banner, inner.width)).style(if danger {
                ui::danger()
            } else {
                ui::muted()
            }),
            Rect::new(inner.x, inner.y, inner.width, banner_height),
        );
    }
    ui::reader::Reader::new(&app.hits)
        .with_wheel(Wheel::Preview)
        .wrapped(
            frame,
            Rect::new(
                inner.x,
                inner.y + banner_height,
                inner.width,
                inner.height - banner_height,
            ),
            Text::from(lines),
            app.details_scroll,
        );
    app.hits.wheel(area, Wheel::Preview);
}
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width.min(88);
    let area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y,
        width,
        area.height,
    );
    if app.result.visible
        && let Some(reader) = &app.result.export_review
        && let Some((path, text)) = app.script_output_export()
    {
        use super::components::{approval::Approval, reader::ReviewStage};
        let stage = ReviewStage::ScriptOutputExport;
        let lines = Text::from(vec![
            Line::styled(
                "Sensitive output may contain credentials or personal data.",
                ui::danger(),
            ),
            Line::raw("Save a local plaintext copy of the current bounded output only."),
            Line::raw(
                "The copy is private (0600), not part of history or the repository. Delete it when no longer needed.",
            ),
            Line::raw("Existing files are never overwritten."),
            ui::metadata("Bytes", &text.len().to_string()),
            ui::metadata("Destination", &path.display().to_string()),
        ]);
        ui::reader::Reader::new(&app.hits)
            .with_wheel(Wheel::Details)
            .review(
                frame,
                area,
                Some("Review private output export"),
                &lines,
                stage,
                reader,
            );
        Approval::review(&app.hits, stage, app.dry_run, false)
            .present_key(&app.hits, "Save private copy");
        app.presented("Back", "Esc", Target::Back);
        return;
    }
    if let Some(error) = &app.error {
        if let Some(blocker) = app.failure.as_ref().and_then(|f| f.recovery.as_ref()) {
            let mut lines = vec![
                Line::raw(blocker.reason()),
                Line::raw("New changes are paused to protect your files."),
                Line::raw(""),
                ui::metadata("Operation", blocker.operation()),
            ];
            if let Some(root) = &blocker.repository_root {
                lines.push(ui::metadata("Repository", &root.display().to_string()));
            }
            lines.extend([
                ui::metadata("Repository ID", &blocker.transaction.repository_id),
                ui::metadata("Operation ID", &blocker.transaction.transaction_id),
            ]);
            panel(
                frame,
                area,
                app,
                "Changes blocked",
                "An earlier change needs attention",
                true,
                lines,
            );
            app.presented(
                "Inspect operation",
                "i",
                Target::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)),
            );
            ui::done(&app.hits);
            return;
        }
        let activity = app
            .failure
            .as_ref()
            .and_then(|failure| failure.activity.as_ref());
        let mut lines = Vec::new();
        append_finished_progress(
            &mut lines,
            activity,
            RenderState::Failed,
            usize::from(area.width),
        );
        lines.push(ui::reader::section("What happened"));
        let cause = app
            .failure
            .as_ref()
            .map(|f| f.cause.as_str())
            .unwrap_or(error);
        lines.extend(
            super::views::safe(cause)
                .lines()
                .map(|l| Line::styled(l.to_owned(), ui::danger())),
        );
        lines.push(Line::raw(""));
        scope(&mut lines, activity);
        let actions = append_actions(&mut lines, activity, RenderState::Failed);
        append_operation_id(&mut lines, transaction_id(activity));
        if actions {
            lines.push(Line::raw(""));
        }
        lines.push(Line::raw(if app.failed_write {
            "Open History → 3 Interruptions before trying another write."
        } else {
            "Choose Done, correct the problem, then start the action again."
        }));
        panel(
            frame,
            area,
            app,
            activity.map_or("Could not finish", |activity| activity.operation),
            if app.failed_write {
                "Some changes may have been made"
            } else {
                "No changes were made"
            },
            app.failed_write,
            lines,
        );
        ui::done(&app.hits);
    } else if app.result.visible
        && let Some(receipt) = &app.result.receipt
    {
        let mut lines = Vec::new();
        append_finished_progress(
            &mut lines,
            receipt.activity.as_ref(),
            if receipt.failed {
                RenderState::Failed
            } else {
                RenderState::Completed
            },
            usize::from(area.width),
        );
        scope(&mut lines, receipt.activity.as_ref());
        append_actions(
            &mut lines,
            receipt.activity.as_ref(),
            if receipt.failed {
                RenderState::Failed
            } else {
                RenderState::Completed
            },
        );
        append_operation_id(&mut lines, receipt.transaction_id.as_deref());
        if let Some(details) = receipt.details.as_deref()
            && !details.is_empty()
        {
            if !lines.is_empty() && !lines.last().is_some_and(line_is_empty) {
                lines.push(Line::raw(""));
            }
            lines.extend(details.iter().map(detail_line));
        }
        if app.is_busy() {
            lines.push(Line::raw("Refreshing the repository view."));
        }
        panel(
            frame,
            area,
            app,
            receipt
                .activity
                .as_ref()
                .map_or(receipt.operation, |activity| activity.operation),
            if receipt.failed {
                "Finished with a problem"
            } else {
                "Finished"
            },
            receipt.failed,
            lines,
        );
        ui::done(&app.hits);
    } else if app.result.visible
        && let Some(result) = &app.result.message
    {
        let is_record = app.environment_record_open();
        let state = if app.result.activity_failed {
            RenderState::Failed
        } else {
            RenderState::Completed
        };
        let activity = app.result.activity.as_ref();
        let mut lines = Vec::new();
        if let ResultMessage::EnvironmentRun(run) = result
            && let Some(problem) = run.problem()
        {
            lines.extend(
                problem
                    .lines()
                    .map(|line| Line::styled(ui::inline(line), ui::danger())),
            );
            lines.push(Line::raw(""));
        }
        if activity.is_some_and(|activity| !activity.log.is_empty()) {
            append_finished_progress(&mut lines, activity, state, usize::from(area.width));
            scope(&mut lines, activity);
            append_actions(&mut lines, activity, state);
            append_operation_id(&mut lines, transaction_id(activity));
            lines.push(Line::raw(""));
        }
        if let Some(error) = &app.result.export_error {
            lines.extend(styled_detail_lines(error));
        }
        if let Some(path) = &app.result.exported {
            lines.push(ui::metadata("Saved copy", &path.display().to_string()));
        }
        lines.extend(result.styled_lines());
        panel(
            frame,
            area,
            app,
            if is_record {
                "Environment run"
            } else {
                "Results"
            },
            &app.status,
            false,
            lines,
        );
        if is_record {
            app.presented(
                "Review resume",
                "s",
                Target::Action(super::shell::Action::EnvironmentResume),
            );
            app.presented(
                "Review abandon",
                "x",
                Target::Action(super::shell::Action::EnvironmentAbandon),
            );
            app.presented(
                "Done",
                "Enter",
                Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            );
        } else if !app.dry_run
            && app.result.exported.is_none()
            && app.script_output_export().is_some()
        {
            app.presented(
                "Done",
                "Enter",
                Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            );
        } else {
            ui::done(&app.hits);
        }
        if !app.dry_run && app.result.exported.is_none() && app.script_output_export().is_some() {
            app.presented(
                "Review output export",
                "e",
                Target::Key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE)),
            );
        }
    } else if app.is_busy() {
        let activity = app.activity.as_ref();
        let mut lines = vec![];
        append_running_progress(&mut lines, activity, &app.motion, usize::from(area.width));
        scope(&mut lines, activity);
        if activity.is_none_or(|activity| activity.log.is_empty()) {
            if !lines.is_empty() && !lines.last().is_some_and(line_is_empty) {
                lines.push(Line::raw(""));
            }
            lines.push(ui::reader::section("Actions"));
            lines.push(starting_line(
                app.motion.symbol(app.appearance.ascii()),
                app.activity
                    .as_ref()
                    .map_or("Starting", |activity| activity.operation),
            ));
        } else {
            append_actions(&mut lines, activity, RenderState::Running);
        }
        append_operation_id(&mut lines, transaction_id(activity));
        let title = format!(
            "{} {}",
            app.motion.symbol(app.appearance.ascii()),
            app.activity
                .as_ref()
                .map_or("Starting", |activity| activity.operation),
        );
        panel(
            frame,
            area,
            app,
            &title,
            if app
                .script_cancel
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
            {
                "Stopping script… Waiting for the process to stop."
            } else if app.exit_requested() {
                "Dort will quit when this finishes."
            } else if app.activity.as_ref().is_some_and(|a| a.provider_inspection) {
                "This package-manager check can change caches."
            } else if app.script_cancel.is_some() {
                "In progress. Cancellation stops the process, not its effects."
            } else {
                "In progress. This worker cannot be cancelled safely."
            },
            false,
            lines,
        );
        if app
            .script_cancel
            .as_ref()
            .is_some_and(|flag| !flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            app.presented(
                "Cancel script",
                "Ctrl-C",
                super::input::Target::Key(ratatui::crossterm::event::KeyEvent::new(
                    ratatui::crossterm::event::KeyCode::Char('c'),
                    ratatui::crossterm::event::KeyModifiers::CONTROL,
                )),
            );
        }
        app.presented(
            "Quit after finish",
            "q",
            super::input::Target::Key(ratatui::crossterm::event::KeyEvent::new(
                ratatui::crossterm::event::KeyCode::Char('q'),
                ratatui::crossterm::event::KeyModifiers::NONE,
            )),
        );
    }
}
