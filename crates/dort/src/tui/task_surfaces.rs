//! Task progress and result views.
use super::{
    actions::{Approved, Pending, Task},
    app::App,
    components as ui,
    input::{Target, Wheel},
};
use dort_core::{
    adoption::{Boundary, Event},
    planner::Request,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Text},
    widgets::Paragraph,
};

#[derive(Clone)]
pub struct Progress {
    pub installation: bool,
    pub transaction_id: String,
    pub boundary: &'static str,
    pub sequence: usize,
}
impl Progress {
    pub fn from_install(event: dort_core::tools::install::Event) -> Self {
        use dort_core::tools::install::Event::*;
        let (boundary, sequence) = match event {
            FreshValidation => ("Checking the selected tools", 1),
            FreshInspection => ("Checking package managers", 2),
            IntentDurable => ("Saving install record", 3),
            Installing => ("Installing package · 10-minute limit", 4),
            PostInspection => ("Checking package and command details", 5),
            OutcomeDurable => ("Saving result", 6),
        };
        Self {
            installation: true,
            transaction_id: String::new(),
            boundary,
            sequence,
        }
    }
    pub fn from_event(event: &Event) -> Self {
        Self {
            installation: false,
            transaction_id: event.transaction_id.clone(),
            boundary: match event.boundary {
                Boundary::Checkpoint => "Saving recovery information",
                Boundary::Mutation => "Making changes",
            },
            sequence: event.sequence,
        }
    }
}
#[derive(Clone)]
pub struct Activity {
    pub operation: &'static str,
    pub scope: Vec<(&'static str, String)>,
    pub progress: Option<Progress>,
    pub provider_inspection: bool,
}
pub struct Failure {
    pub cause: String,
    pub activity: Option<Activity>,
    pub recovery: Option<Box<dort_core::journal::WriteBlocker>>,
}
pub struct Receipt {
    pub operation: &'static str,
    pub transaction_id: Option<String>,
    pub activity: Option<Activity>,
}
fn batch_label(action: dort_core::batch::Action) -> &'static str {
    match action {
        dort_core::batch::Action::Adopt => "Adopt selected files",
        dort_core::batch::Action::Apply => "Apply selected file links",
        dort_core::batch::Action::Keep => "Keep selected local files",
        dort_core::batch::Action::Remove => "Delete selected managed links",
    }
}
impl Activity {
    pub fn for_task(task: &Task, app: &App) -> Self {
        let operation = match task {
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
            Task::ToolsStandaloneCheckPrepare(_) => "Review standalone checks",
            Task::ToolsCheckPrepare(_) => "Review declared tool checks",
            Task::ToolsCheck(_) => "Check declared tools",
            Task::ToolsInstallMissingPrepare(_) => "Review missing tools",
            Task::ToolsInstallMissing(_) => "Install missing tools",
            Task::DiscoverContent(_)
            | Task::DiscoveryTree(_)
            | Task::GitPreview(_)
            | Task::PreviewTemplate(..) => {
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
            Task::ReviewConversion(_) => crate::services::generated_convert::REVIEW_LABEL,
            Task::ReviewGeneratedDelete(_) => "Review generated file deletion",
            Task::ReviewConversionRecovery => "Review conversion recovery",
            Task::IgnoredPaths => "Manage ignored paths",
            Task::Ignore(..) => "Preview discovery preferences",
            Task::Refresh => "Refresh repository",
            Task::RefreshMappings(_) => "Update file mappings",
            Task::History => "Load recovery history",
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
            Task::Rollback(..) => "Preview guarded rollback",
            Task::Bootstrap(..) => "Preview repository setup recovery",
            Task::Git(_) => "Check Git status",
            Task::Versions(_) => "Read pinned versions",
            Task::ReviewCleanup(_) => "Review old versions to remove",
            Task::ReviewRestoreVersion(..) => "Review pinned version restore",
            Task::ReviewIncoming { .. } => "Review incoming fetch",
            Task::ReviewMarkedPins(_) => "Review pin for marked files",
            Task::ReviewPin { action, .. } => match action {
                crate::services::sync::FileAction::Pin => "Review pin",
                crate::services::sync::FileAction::Repair => "Review pin repair",
                crate::services::sync::FileAction::SwitchToLive => "Review switch to live",
            },
            Task::ToolAttempts => "Read install records (no execution)",
            Task::ToolClosePrepare(_) => "Review fresh check and record close",
            Task::ToolClose(_) => "Check package manager and close an unchanged record",
            Task::ToolDeclaration(_) => "Preview declaration change (manifest only)",
            Task::ToolsSettingsDetect { .. } => "Find tool settings (no execution)",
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
                    Approved::Sync(_) => "Pinned version change",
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
                    Approved::Rollback(..) => "Rollback",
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
            Task::ToolAttempts => scope.push(("Scope", "All install records on this host".into())),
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
            Task::Versions(root)
            | Task::ReviewRestoreVersion(root, _)
            | Task::ReviewCleanup(root) => {
                scope.push(("Git repository", root.display().to_string()));
            }
            Task::History | Task::Diagnostics => {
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
            | Task::Bootstrap(repository, transaction, _) => {
                scope.push(("Repository ID", repository.clone()));
                scope.push(("Operation ID", transaction.clone()));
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
                    | dort_core::batch::Request::Keep(ids)
                    | dort_core::batch::Request::Remove(ids) => ids.clone(),
                };
                scope.push(("Mapping IDs", ids.join(", ")));
            }
            _ => (),
        }
        Self {
            operation,
            scope,
            progress: None,
            provider_inspection: matches!(
                task,
                Task::ToolsCheck(_) | Task::ToolsInstalledInspect(_)
            ),
        }
    }
    pub fn for_pending(pending: &Pending) -> Self {
        let (operation, scope) = match pending {
            Pending::Sync(preview) => (preview.label(), vec![]),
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
            Pending::Rollback(preview) => (
                "Rollback",
                vec![
                    ("Repository ID", preview.repository_id.clone()),
                    ("Operation ID", preview.transaction_id.clone()),
                ],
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
            progress: None,
            provider_inspection: matches!(pending, Pending::FullCheck(_)),
        }
    }
}
fn scope(lines: &mut Vec<Line<'static>>, activity: Option<&Activity>) {
    if let Some(activity) = activity {
        for (label, value) in &activity.scope {
            lines.push(ui::metadata(label, value));
        }
    }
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
    ui::text_view(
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
                Line::raw(""),
                Line::raw("Open Recovery to inspect it and review the available actions."),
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
            ui::done(&app.hits);
            return;
        }
        let activity = app
            .failure
            .as_ref()
            .and_then(|failure| failure.activity.as_ref());
        let mut lines = vec![ui::reader::section("What happened")];
        let cause = app
            .failure
            .as_ref()
            .map(|f| f.cause.as_str())
            .unwrap_or(error);
        lines.extend(
            super::views::safe(cause)
                .lines()
                .map(|l| Line::raw(l.to_owned())),
        );
        lines.push(Line::raw(""));
        scope(&mut lines, activity);
        lines.push(Line::raw(if app.failed_write {
            "Open Recovery before trying another write."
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
        if let Some(id) = &receipt.transaction_id {
            lines.push(ui::metadata("Operation ID", id));
        } else {
            lines.push(Line::raw("Everything is up to date."));
        }
        scope(&mut lines, receipt.activity.as_ref());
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
            "Finished",
            false,
            lines,
        );
        ui::done(&app.hits);
    } else if app.result.visible
        && let Some(result) = &app.result.message
    {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let is_record = app.environment_record_open();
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
            result
                .lines()
                .map(|line| Line::raw(line.to_owned()))
                .collect(),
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
        } else {
            ui::done(&app.hits);
        }
    } else if app.is_busy() {
        let mut lines = vec![];
        let progress = app.activity.as_ref().and_then(|a| a.progress.as_ref());
        if let Some(progress) = progress.filter(|p| p.installation) {
            lines.push(ui::metadata("Step", progress.boundary));
        }
        scope(&mut lines, app.activity.as_ref());
        if let Some(progress) = progress.filter(|p| !p.installation) {
            lines.push(ui::metadata("Operation ID", &progress.transaction_id));
            lines.push(ui::metadata("Step", progress.boundary));
            lines.push(ui::metadata("Step number", &progress.sequence.to_string()));
        }
        let title = format!(
            "{} {}",
            app.motion.symbol(app.appearance.ascii()),
            app.activity
                .as_ref()
                .map_or("Getting ready", |activity| activity.operation),
        );
        panel(
            frame,
            area,
            app,
            &title,
            if app.exit_requested() {
                "Dort will quit when this finishes."
            } else if app.activity.as_ref().is_some_and(|a| a.provider_inspection) {
                "This package-manager check can change caches."
            } else {
                ""
            },
            false,
            lines,
        );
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
