//! Declared tools, approved automatic checks and serial missing-package reviews.
use super::input::Hits;
use super::{actions::Task, app::App, components as ui, input::Target, shell::Action};
use crate::services::declared_tools as workflow;
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    text::Line,
};
use std::sync::Arc;
use ui::design::Tone;
use ui::reader::{ReviewScroll, ReviewStage};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowStatus {
    Installed,
    InstallFailed,
    InactiveProfile,
    CheckNeeded,
    NotChecked,
    Missing,
    VersionDiffers,
    CouldNotCheck,
    NeedsAttention,
}
impl RowStatus {
    fn from_check(status: workflow::Status) -> Self {
        match status {
            workflow::Status::Installed => Self::Installed,
            workflow::Status::Missing => Self::Missing,
            workflow::Status::VersionDiffers => Self::VersionDiffers,
            workflow::Status::CouldNotCheck => Self::CouldNotCheck,
            workflow::Status::NeedsAttention => Self::NeedsAttention,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Installed => "Installed",
            Self::InstallFailed => "Install failed",
            Self::InactiveProfile => "Inactive profile",
            Self::CheckNeeded => "Check needed",
            Self::NotChecked => "Not checked",
            Self::Missing => "Missing",
            Self::VersionDiffers => "Version differs",
            Self::CouldNotCheck => "Couldn't check",
            Self::NeedsAttention => "Needs attention",
        }
    }
    pub fn tone(self) -> Tone {
        match self {
            Self::Installed => Tone::Success,
            Self::InstallFailed => Tone::Error,
            Self::Missing
            | Self::VersionDiffers
            | Self::CouldNotCheck
            | Self::NeedsAttention
            | Self::CheckNeeded => Tone::Attention,
            Self::InactiveProfile | Self::NotChecked => Tone::Neutral,
        }
    }
}

#[derive(Default)]
pub struct State {
    pub check_waiting: bool,
    pub install_waiting: bool,
    pub check_preview: Option<workflow::CheckPreview>,
    pub checked: Option<Arc<workflow::Checked>>,
    pub install_preview: Option<workflow::InstallPreview>,
    pub installed: Option<workflow::Installed>,
    pub stale: bool,
    pub reader: ReviewScroll,
    viewport: super::navigation::ListViewport,
    pub search: super::inventory::Search,
}
impl State {
    fn stage(&self) -> ReviewStage {
        if self.check_preview.is_some() {
            ReviewStage::DeclaredCheck
        } else {
            ReviewStage::InstallMissing
        }
    }
    fn approval(&self, dry_run: bool, hits: &Hits) -> ui::approval::Approval {
        ui::approval::Approval::review(
            hits,
            self.stage(),
            dry_run,
            self.check_preview.is_none()
                && self.install_preview.as_ref().is_none_or(|p| p.is_empty()),
        )
    }
    pub fn clear_reviews(&mut self) {
        self.check_waiting = false;
        self.install_waiting = false;
        self.reader = ReviewScroll::default();
        self.check_preview = None;
        self.install_preview = None;
    }
    pub fn accept_checked(&mut self, checked: workflow::Checked) {
        self.checked = Some(Arc::new(checked));
        self.installed = None;
        self.stale = false;
    }
    pub fn environment_check(&self) -> Option<Arc<dort_core::environment::Check>> {
        if self.stale {
            return None;
        }
        self.checked.as_ref()?.environment.clone()
    }
    pub fn invalidate(&mut self) {
        self.clear_reviews();
        self.checked = None;
        self.installed = None;
        self.stale = false;
    }
    pub fn title(&self) -> Option<&'static str> {
        if let Some(preview) = &self.check_preview {
            Some(if preview.is_environment_check() {
                "Environment / Review check"
            } else {
                "Tools / Review installed checks"
            })
        } else if let Some(preview) = &self.install_preview {
            Some(if preview.is_empty() {
                "Tools / Installation needs attention"
            } else {
                "Tools / Review missing installs"
            })
        } else {
            None
        }
    }
    pub fn row_status(&self, id: &str) -> RowStatus {
        if let Some(result) = self
            .installed
            .as_ref()
            .and_then(|r| r.results.iter().find(|r| r.tool == id))
        {
            return if result
                .report
                .as_ref()
                .is_some_and(crate::services::installation::succeeded)
            {
                RowStatus::Installed
            } else {
                RowStatus::InstallFailed
            };
        }
        if self.stale {
            return if self
                .checked
                .as_ref()
                .is_some_and(|c| !c.reconciliation.plan.rows.iter().any(|r| r.id == id))
            {
                RowStatus::InactiveProfile
            } else {
                RowStatus::CheckNeeded
            };
        }
        match &self.checked {
            None => RowStatus::NotChecked,
            Some(checked) => checked
                .reconciliation
                .plan
                .rows
                .iter()
                .find(|r| r.id == id)
                .map_or(RowStatus::InactiveProfile, |r| {
                    RowStatus::from_check(workflow::status(r))
                }),
        }
    }
}
fn declarations(app: &App) -> &[dort_core::model::Tool] {
    app.data
        .as_ref()
        .and_then(|d| d.tools.as_ref()?.as_ref().ok())
        .map_or(&[], Vec::as_slice)
}

fn visible(app: &App) -> Vec<usize> {
    let search = &app.tools_view.declared.search;
    declarations(app)
        .iter()
        .enumerate()
        .filter_map(|(index, tool)| {
            (search.matches(&tool.id)
                || search.matches(&tool.install.package)
                || search.matches(app.tools_view.declared.row_status(&tool.id).label())
                || search.matches(workflow::provider_label(tool.install.provider)))
            .then_some(index)
        })
        .collect()
}

fn selected_visible(app: &App, rows: &[usize]) -> Option<usize> {
    rows.iter()
        .copied()
        .find(|&index| index == app.tools_view.declared_selected)
        .or_else(|| rows.first().copied())
}

fn clamp_filter_selection(app: &mut App) {
    let rows = visible(app);
    app.tools_view.declared_selected = selected_visible(app, &rows).unwrap_or(0);
    app.details_scroll = 0;
}

fn scroll(app: &mut App, code: KeyCode) {
    let page = app.hits.page_rows();
    if code == KeyCode::End {
        ui::reader::ScrollKeys::new(1, page)
            .with_end()
            .apply(&mut app.details_scroll, code);
    } else {
        app.scroll_details_by(code, 1, page);
    }
}
pub fn key(app: &mut App, key: KeyEvent) -> Option<Option<Task>> {
    let code = key.code;
    let state = &mut app.tools_view.declared;
    if state.install_preview.as_ref().is_some_and(|p| p.is_empty())
        && matches!(code, KeyCode::Enter | KeyCode::Char('e'))
    {
        let Some(id) = state
            .install_preview
            .as_ref()?
            .deferred
            .first()
            .map(|i| i.tool.clone())
        else {
            state.clear_reviews();
            return Some(None);
        };
        let tools = app.data.as_ref()?.tools.as_ref()?.as_ref().ok()?;
        if let Some(index) = tools.iter().position(|t| t.id == id) {
            let tool = tools[index].clone();
            app.tools_view.declared_selected = index;
            app.tools_view.declared.clear_reviews();
            app.details_scroll = 0;
            if code == KeyCode::Char('e') {
                app.tools_view
                    .change_declaration(&tool, dort_core::tools::declaration::Change::Edit);
                app.form_focus = None;
            } else {
                app.tools_view.declared_details = true;
            }
        }
        return Some(None);
    }
    if state.check_preview.is_some() || state.install_preview.is_some() {
        match code {
            KeyCode::Esc => {
                app.hits.invalidate_review();
                state.clear_reviews();
            }
            _ if state.approval(app.dry_run, &app.hits).accepts(key) => {
                if let Some(preview) = state.check_preview.take() {
                    return Some(Some(Task::ToolsCheck(Box::new(preview.approve()))));
                }
                if state
                    .install_preview
                    .as_ref()
                    .is_some_and(|p| !p.is_empty())
                {
                    return Some(
                        state
                            .install_preview
                            .take()
                            .and_then(|p| p.approve().ok())
                            .map(Task::ToolsInstallMissing),
                    );
                }
            }
            _ => state.reader.key(&app.hits, state.stage(), code),
        }
        return Some(None);
    }
    if app.tools_view.declared.search.editing {
        app.tools_view.declared.search.key(key);
        clamp_filter_selection(app);
        return Some(None);
    }
    if !app.tools_view.declared_details {
        match code {
            KeyCode::Char('/') => {
                app.tools_view.declared.search.editing = true;
                return Some(None);
            }
            KeyCode::Delete => {
                app.tools_view.declared.search.query.clear();
                clamp_filter_selection(app);
                return Some(None);
            }
            _ => {}
        }
    }
    let rows = visible(app);
    let selected = selected_visible(app, &rows);
    app.tools_view.declared_selected = selected.unwrap_or(0);
    let named = match code {
        KeyCode::Char('c') => Some(Action::ToolsCheck),
        KeyCode::Char('i') => Some(Action::ToolsInstallMissing),
        KeyCode::Char('a') => Some(Action::ToolDeclaration),
        KeyCode::Char('s') if app.tools_view.declared_details => Some(Action::ToolsConfigure),
        _ => None,
    };
    if let Some(action) = named {
        return Some(app.activate(action));
    }
    if matches!(code, KeyCode::Char('e') | KeyCode::Char('d')) {
        let Some(selected) = selected else {
            return Some(None);
        };
        let tool = app
            .data
            .as_ref()?
            .tools
            .as_ref()?
            .as_ref()
            .ok()?
            .get(selected)?
            .clone();
        let change = if code == KeyCode::Char('e') {
            dort_core::tools::declaration::Change::Edit
        } else {
            dort_core::tools::declaration::Change::Remove
        };
        app.tools_view.change_declaration(&tool, change);
        app.form_focus = None;
        app.details_scroll = 0;
        return Some(if change == dort_core::tools::declaration::Change::Remove {
            app.tools_view.declaration.prepare()
        } else {
            None
        });
    }
    if app.tools_view.declared_details {
        match code {
            KeyCode::Esc => app.tools_view.declared_details = false,
            _ => scroll(app, code),
        }
        return Some(None);
    }
    let count = rows.len();
    let position = selected
        .and_then(|index| rows.iter().position(|row| *row == index))
        .unwrap_or(0);
    let state = &mut app.tools_view;
    let next = match code {
        KeyCode::Enter if count > 0 => {
            state.declared_details = true;
            app.details_scroll = 0;
            None
        }
        KeyCode::Enter | KeyCode::F(3) | KeyCode::F(4) => None,
        KeyCode::Down | KeyCode::PageDown => {
            let n = if code == KeyCode::Down {
                1
            } else {
                state.declared.viewport.page()
            };
            Some((position + n).min(count.saturating_sub(1)))
        }
        KeyCode::Up | KeyCode::PageUp => {
            let n = if code == KeyCode::Up {
                1
            } else {
                state.declared.viewport.page()
            };
            Some(position.saturating_sub(n))
        }
        KeyCode::Home => Some(0),
        KeyCode::End => Some(count.saturating_sub(1)),
        _ => return None,
    };
    if let Some(next) = next.and_then(|position| rows.get(position)) {
        state.declared_selected = *next;
        app.details_scroll = 0;
    }
    Some(None)
}
fn action(app: &App, label: &'static str, key: &'static str, code: KeyCode) {
    app.presented(
        label,
        key,
        Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
    );
}
fn commands(app: &App) {
    let tools = declarations(app);
    let rows = visible(app);
    let tool = selected_visible(app, &rows).and_then(|index| tools.get(index));
    let settings = app.tools_view.declared_details;
    let needs_settings = settings
        && (app.tools_view.declared.check_waiting
            || tool.is_some_and(|t| {
                app.tools_view.declared.checked.as_ref().is_some_and(|c| {
                    c.needs_setup.iter().any(|i| i.tool == t.id)
                        || c.reconciliation.plan.rows.iter().any(|r| {
                            r.id == t.id && workflow::status(r) == workflow::Status::CouldNotCheck
                        })
                })
            }));
    if needs_settings {
        app.presented("Tool settings", "s", Target::Action(Action::ToolsConfigure));
    }
    if tool.is_some()
        && app
            .tools_view
            .declared
            .checked
            .as_ref()
            .is_some_and(|c| c.missing() > 0)
        && !app.tools_view.declared.stale
    {
        app.presented(
            "Install missing",
            "i",
            Target::Action(Action::ToolsInstallMissing),
        );
    }
    if !tools.is_empty() {
        app.presented("Check installed", "c", Target::Action(Action::ToolsCheck));
    }
    if tool.is_some() {
        action(app, "Edit declaration", "e", KeyCode::Char('e'));
    }
    app.presented(
        if app.tools_view.has_new_declaration_draft() {
            "Continue draft"
        } else {
            "Add declaration"
        },
        "a",
        Target::Action(Action::ToolDeclaration),
    );
    if tool.is_some() {
        action(app, "Remove declaration", "d", KeyCode::Char('d'));
    }
    if settings && !needs_settings {
        app.presented("Tool settings", "s", Target::Action(Action::ToolsConfigure));
    }
    if !settings {
        action(app, "Filter", "/", KeyCode::Char('/'));
        if !app.tools_view.declared.search.query.is_empty() {
            action(app, "Clear filter", "Delete", KeyCode::Delete);
        }
    }
}
fn inspection_lines(body: &mut Vec<Line<'static>>, d: &dort_core::tools::inspection::Description) {
    body.push(ui::metadata("Program", &d.executable.display().to_string()));
    body.push(ui::metadata("Arguments", &d.arguments.join(" ")));
    body.push(ui::metadata("HOME", &d.home.display().to_string()));
    body.push(ui::metadata(
        "Search path",
        &d.trusted_search_path
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":"),
    ));
    if d.npm_location_not_created {
        body.push(ui::metadata("Install location status", "Not created yet"));
    }
    if let Some(writable) = d.npm_install_writable {
        body.push(ui::metadata(
            "Install access",
            if writable {
                "Writable"
            } else {
                "Check only. Choose writable location in Tools / Settings."
            },
        ));
    }
    if let Some(b) = &d.npm_binding {
        body.push(ui::metadata("Node", &b.node.display().to_string()));
        body.push(ui::metadata("npm CLI", &b.npm_cli.display().to_string()));
        body.push(ui::metadata(
            "Install location",
            &b.prefix.display().to_string(),
        ));
        body.push(ui::metadata(
            "Command folder",
            &b.prefix.join("bin").display().to_string(),
        ));
        body.push(ui::metadata(
            "Package folder",
            &b.prefix.join("lib/node_modules").display().to_string(),
        ));
    }
}
fn review(frame: &mut Frame, area: Rect, app: &App) -> bool {
    let state = &app.tools_view.declared;
    let (heading, warning, primary, empty, body) = if let Some(preview) = &state.check_preview {
        let review = preview.review();
        let mut body = vec![
            Line::raw("Check the tools declared for your active profiles."),
            ui::metadata("Manifest", &review.scope.manifest.display().to_string()),
        ];
        if review.inspections.is_empty() && review.needs_setup.is_empty() {
            body.push(Line::raw("No package-manager checks are ready. Review the active profiles and the package-manager paths in Tools / Settings."));
        }
        for scope in &review.inspections {
            body.push(ui::metadata("Tools", &scope.tools.join(", ")));
            body.push(ui::metadata(
                "Package manager",
                crate::services::installed_tools::label(scope.query.provider.query),
            ));
            inspection_lines(&mut body, scope.query.provider);
            if let Some(binding) = &scope.query.provider.npm_binding
                && let Some(hint) = dort_core::tools::npm_runtime::command_path_hint(
                    &binding.prefix,
                    &review.scope.tool_search_dirs,
                )
            {
                body.push(ui::metadata("PATH", &hint));
            }
        }
        for note in review.notes {
            body.push(Line::raw(ui::inline(note)));
        }
        for issue in review.needs_setup {
            body.push(ui::metadata(&issue.tool, &issue.reason));
            body.push(ui::metadata("Next", &issue.next_step));
        }
        (
            if preview.is_environment_check() {
                "Environment check"
            } else {
                "Check installed"
            },
            if preview.is_environment_check() {
                review.warning
            } else {
                "Checks can run package-manager configuration and plugins, and change caches. No packages are installed."
            },
            "Run checks",
            false,
            body,
        )
    } else if let Some(preview) = &state.install_preview {
        let review = preview.review();
        let mut body = vec![Line::raw(format!(
            "{} ready to install in this review:",
            preview.len()
        ))];
        for (tool, install) in &review.installations {
            body.push(ui::metadata(
                tool,
                &format!(
                    "{} {}",
                    install.scope.package,
                    crate::services::presentation::install_version_label(&install.scope.version)
                ),
            ));
            body.push(ui::metadata(
                "Package manager",
                &install.scope.executable.display().to_string(),
            ));
            body.push(ui::metadata(
                "Installer",
                &install.installer.display().to_string(),
            ));
            body.push(ui::metadata("Arguments", &install.arguments.join(" ")));
            body.push(ui::metadata(
                "Repository",
                &install.scope.repository.display().to_string(),
            ));
            body.push(ui::metadata(
                "Tool search directories",
                &install
                    .scope
                    .tool_search_dirs
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(":"),
            ));
            body.push(ui::metadata("Effects", install.warning));
            if let Some(hint) = &install.command_path_hint {
                body.push(ui::metadata("PATH", hint));
            }
            if let Some(b) = &install.scope.brew {
                body.push(ui::metadata(
                    "Homebrew prefix",
                    &b.prefix.display().to_string(),
                ));
                body.push(ui::metadata(
                    "Homebrew repository",
                    &b.repository.display().to_string(),
                ));
                body.push(ui::metadata("Cellar", &b.cellar.display().to_string()));
            }
            for query in &install.fresh_inspections {
                inspection_lines(&mut body, query);
            }
            for args in &install.fresh_probes {
                body.push(ui::metadata("Fresh probe arguments", &args.join(" ")));
            }
        }
        if !review.deferred.is_empty() {
            body.push(Line::raw("Needs attention (not included):"));
        } else if preview.is_empty() {
            body.push(Line::raw(
                "No packages were confirmed missing. Open a tool to see any version or check problems.",
            ));
        }
        for issue in review.deferred {
            body.push(ui::metadata("Tool", &issue.tool));
            body.push(ui::metadata("Why", &issue.reason));
            body.push(ui::metadata("Next", &issue.next_step));
        }
        (
            if preview.is_empty() {
                "Installation needs attention"
            } else {
                "Install missing tools"
            },
            if preview.is_empty() {
                ""
            } else {
                review.warning
            },
            "Install missing",
            preview.is_empty(),
            body,
        )
    } else {
        return false;
    };
    let top = if warning.is_empty() {
        0
    } else {
        4.min(area.height)
    };
    ui::chrome_prose(
        frame,
        Rect::new(area.x, area.y, area.width, top),
        warning,
        ui::warning(),
    );
    ui::reader::Reader::new(&app.hits)
        .with_wheel(super::input::Wheel::Tools)
        .review(
            frame,
            Rect::new(
                area.x,
                area.y + top,
                area.width,
                area.height.saturating_sub(top),
            ),
            Some(heading),
            &body.into(),
            state.stage(),
            &state.reader,
        );
    state
        .approval(app.dry_run, &app.hits)
        .present_key(&app.hits, primary);
    if empty
        && state
            .install_preview
            .as_ref()
            .is_some_and(|p| !p.deferred.is_empty())
    {
        action(app, "First tool details", "Enter", KeyCode::Enter);
        action(app, "Edit first declaration", "e", KeyCode::Char('e'));
    } else if empty {
        action(app, "Declared tools", "Enter", KeyCode::Enter);
    }
    action(app, "Back", "Esc", KeyCode::Esc);
    true
}
fn draw_tool(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    tool: &dort_core::model::Tool,
    focused: bool,
) {
    let status = app.tools_view.declared.row_status(&tool.id);
    let mut lines = vec![
        ui::metadata("Tool ID", &tool.id),
        ui::reader::metadata_styled("Status", status.label(), status.tone().style()),
        ui::metadata("Profiles", &tool.profiles.join(", ")),
        ui::metadata("Requires", &tool.requires.join(", ")),
    ];
    if let Some(result) = app
        .tools_view
        .declared
        .installed
        .as_ref()
        .and_then(|r| r.results.iter().find(|r| r.tool == tool.id))
    {
        if let Some(report) = &result.report {
            let summary = report.summary();
            lines.push(ui::metadata("Latest install", summary.status.label()));
            lines.push(ui::metadata("Package", summary.package_note()));
        }
        if let Some(error) = &result.error {
            lines.push(ui::metadata("Problem", error));
        }
    }
    if let Some(checked) = &app.tools_view.declared.checked
        && !app.tools_view.declared.stale
    {
        for issue in checked.needs_setup.iter().filter(|i| i.tool == tool.id) {
            lines.push(ui::metadata("Setup", &issue.reason));
        }
        if let Some(row) = checked
            .reconciliation
            .plan
            .rows
            .iter()
            .find(|r| r.id == tool.id)
        {
            if matches!(
                row.package,
                dort_core::tools::planning::PackageFinding::Absent
            ) && !crate::services::installation::eligible(row)
            {
                for issue in workflow::install_issues(row) {
                    lines.push(ui::metadata("Why", &issue.reason));
                    lines.push(ui::metadata("Next", &issue.next_step));
                }
            }
            use dort_core::tools::planning::{Blocker, PackageFinding};
            if let PackageFinding::Present { versions } = &row.package {
                lines.push(ui::metadata(
                    "Reported versions",
                    &versions
                        .iter()
                        .map(|v| v.version.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
            }
            for blocker in &row.blockers {
                let reason = match blocker {
                    Blocker::DependencyNeedsReview { tool } => {
                        format!("Install {tool} first, then check again")
                    }
                    Blocker::DependencyBlocked { tool } => format!("Resolve {tool} first"),
                    Blocker::DependencyInactive { tool } => {
                        format!("Select the profile containing {tool}")
                    }
                    Blocker::VersionMismatch => {
                        "Installed version differs. Dort does not upgrade automatically.".into()
                    }
                    Blocker::VersionUnverifiable => {
                        "Dort could not verify the installed version. Review the version set for this tool, then choose Check installed again.".into()
                    }
                    _ => "Dort could not verify this package. Review Tools / Settings, then choose Check installed again.".into(),
                };
                lines.push(ui::metadata("Needs attention", &reason));
            }
        }
    }
    {
        let install = &tool.install;
        lines.push(ui::metadata(
            "Package manager",
            workflow::provider_label(install.provider),
        ));
        lines.push(ui::metadata("Package", &install.package));
        lines.push(ui::metadata(
            "Version",
            install.version.as_deref().unwrap_or("Default"),
        ));
        if let Some(runtime) = &install.runtime_tool {
            lines.push(ui::metadata("Legacy runtime tool (ignored)", runtime));
            lines.push(Line::raw("Use Required tools to keep dependency ordering."));
        }
    }
    ui::reader::Reader::new(&app.hits)
        .with_wheel(super::input::Wheel::Tools)
        .report(
            frame,
            area,
            "Declared tool",
            lines.into(),
            app.details_scroll,
            focused,
        );
}
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    app.hits.wheel(area, super::input::Wheel::Tools);
    if review(frame, area, app) {
        return;
    }
    let filtered = visible(app);
    if !app.tools_view.declared_details {
        if !filtered.is_empty() {
            action(app, "Tool details", "Enter", KeyCode::Enter);
        }
        commands(app);
    }
    let Some(data) = &app.data else {
        return;
    };
    let Some(declarations) = &data.tools else {
        ui::prose(
            frame,
            area,
            "Press m to check a manifest file, or choose a repository to view its declared tools.",
            ui::muted(),
        );
        return;
    };
    let tools = match declarations {
        Ok(tools) => tools,
        Err(error) => {
            ui::design::notice(
                frame,
                area,
                "Could not read tools from the manifest",
                error,
                ui::design::Tone::Attention,
            );
            return;
        }
    };
    let selected = selected_visible(app, &filtered);
    let intro = if app.tools_view.declared.stale {
        "Reviewed installation results are shown.\nCheck installed again to refresh other tools."
            .to_owned()
    } else {
        app.tools_view.declared.checked.as_ref().map_or_else(
        || "Check declared tools; install what is missing.\nInstalled means the package manager reports the package.".to_owned(),
        |c| format!("{} missing; {} ready to install.\nInstalled means the package manager reports the package.\nReview missing tools to see install issues.", c.missing(), c.installable()),
    )
    };
    let top = (intro.lines().count() as u16).min(area.height);
    ui::chrome_prose(
        frame,
        Rect::new(area.x, area.y, area.width, top),
        &intro,
        ui::muted(),
    );
    let rows = Rect::new(
        area.x,
        area.y + top,
        area.width,
        area.height.saturating_sub(top),
    );
    if tools.is_empty() {
        ui::design::notice(
            frame,
            rows,
            "No declared tools",
            "Choose Add declaration to set up a tool. Saving it does not install packages.",
            ui::design::Tone::Neutral,
        );
        return;
    }
    let search = &app.tools_view.declared.search;
    let filter = Rect::new(rows.x, rows.y, rows.width, rows.height.min(1));
    ui::design::filter_cursor(
        frame,
        filter,
        "Filter",
        &search.query,
        search.editing.then(|| search.query.cursor()),
    );
    app.hits.click(filter, Target::Filter);
    let rows = Rect::new(
        rows.x,
        rows.y + filter.height,
        rows.width,
        rows.height.saturating_sub(filter.height),
    );
    if filtered.is_empty() {
        ui::design::notice(
            frame,
            rows,
            "No tools match this filter",
            "Press Delete to clear the filter.",
            Tone::Neutral,
        );
        return;
    }
    use super::workspace::{Region, Scope, Workspace};
    let active = Region::from_details(app.tools_view.declared_details);
    let workspace = Workspace::new(Scope::DeclaredTools, rows, active, true);
    workspace.bind(&app.hits);
    if let (Some(area), Some(tool)) = (
        workspace.details,
        selected.and_then(|index| tools.get(index)),
    ) {
        draw_tool(frame, area, app, tool, active == Region::Details);
    }
    if active == Region::Details {
        commands(app);
        action(app, "Back", "Esc", KeyCode::Esc);
    }
    let Some(list) = workspace.queue_content(frame, "Declared tools") else {
        return;
    };
    let capacity = ui::design::pair_capacity(list);
    let first = app.tools_view.declared.viewport.start(
        filtered.len(),
        capacity,
        selected.and_then(|index| filtered.iter().position(|row| *row == index)),
    );
    let visible: Vec<_> = filtered
        .iter()
        .copied()
        .skip(first)
        .take(capacity)
        .map(|identity| {
            let tool = &tools[identity];
            let status = app.tools_view.declared.row_status(&tool.id);
            ui::design::PairRow {
                identity,
                values: [tool.id.as_str(), status.label()],
            }
        })
        .collect();
    let right = visible
        .iter()
        .map(|row| row.values[1].chars().count() as u16)
        .max()
        .unwrap_or(0)
        .max("STATUS".len() as u16)
        .min((list.width / 2).max(6));
    ui::design::styled_pairs(
        frame,
        list,
        ui::design::PairTable {
            headers: ["TOOL", "STATUS"],
            rows: &visible,
            selected: selected.unwrap_or(0),
        },
        &app.hits,
        Target::ToolsRow,
        right,
        |index| app.tools_view.declared.row_status(&tools[index].id).tone(),
    );
}
