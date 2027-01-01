use super::workspace::{Region, Scope};
use super::{
    actions::{Data, Output, Pending, Task},
    components::{
        approval::Approval,
        reader::{ReviewScroll, ReviewStage},
    },
    external_tools::{Launch, Programs, Tool},
    inventory::Page as FilesPage,
    shell::{Action, Form, Overlay, ProfilePicker, Shell},
    templates::Screen as TemplateScreen,
};
use ratatui::crossterm::event::KeyCode;
use std::path::{Path, PathBuf};

mod action_reason;
mod activation;
mod draft;
mod key;
mod output;
mod pointer;
mod selection;

pub(super) use draft::DraftExit;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Files,
    Recovery,
    Checks,
    Git,
    Tools,
    Scripts,
}
pub struct Preview {
    pub pending: Pending,
    pub takeover: Option<super::actions::ApplyTakeoverSelection>,
    pub text: String,
    pub reader: ReviewScroll,
    pub diff: Option<super::compare::Comparison>,
    pub archive_confirmation: Option<String>,
}
struct RowClick {
    at: std::time::Instant,
    key: usize,
    page: FilesPage,
    size: (u16, u16),
    row: u16,
}
enum ResultNext {
    Repair(PathBuf),
    Attach,
    RecoverRun,
    Discover,
}

#[derive(Default)]
pub(super) struct ResultState {
    pub(super) message: Option<super::task_surfaces::ResultMessage>,
    pub(super) receipt: Option<super::task_surfaces::Receipt>,
    pub(super) activity: Option<super::task_surfaces::Activity>,
    pub(super) activity_failed: bool,
    pub(super) export_review: Option<ReviewScroll>,
    pub(super) exported: Option<PathBuf>,
    pub(super) export_error: Option<String>,
    pub(super) visible: bool,
    next: Option<ResultNext>,
}

impl ResultState {
    pub(super) fn set_message(&mut self, message: String) {
        self.message = Some(super::task_surfaces::ResultMessage::Text(message));
    }

    pub(super) fn message_text(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.message.as_ref().map(|message| message.plain_text())
    }
}

enum WorkState {
    Idle,
    Running { writing: bool, exit_after: bool },
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Startup {
    Idle,
    LoadingRepository,
    OpenSelectedPage,
}

pub(super) const LOADING_REPOSITORY: &str = "Loading repository data...";

pub struct App {
    pub(super) script_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(super) open_secret_editor: Option<(PathBuf, String)>,
    pub(super) external_launch: Option<Launch>,
    pub(super) external_programs: Programs,
    pub appearance: super::appearance::Appearance,
    pub profiles: super::profiles::Page,
    pub more: Option<super::more::More>,
    pub choice: Option<super::choice::Choice>,
    pub motion: super::components::motion::Indicator,
    pub reduced_motion: bool,
    pub tab: Tab,
    pub shell: Shell,
    pub help: Option<super::help::State>,
    pub navigation: super::navigation::State,
    pub repository: Option<PathBuf>,
    pub origin: &'static str,
    pub launch_directory: PathBuf,
    pub home: PathBuf,
    pub git: Result<PathBuf, String>,
    pub git_view: super::git::State,
    pub tools_view: super::tools::State,
    pub form_focus: Option<&'static str>,
    pub(super) draft_exit: Option<DraftExit>,
    pub(super) result: ResultState,
    pub activity: Option<super::task_surfaces::Activity>,
    pub reviewed_activity: Option<super::task_surfaces::Activity>,
    pub failure: Option<super::task_surfaces::Failure>,
    pub write_warning: bool,
    pub data: Option<Data>,
    pub content: super::discover_content::State,
    return_to_discover: bool,
    rediscovering_after_adoption: bool,
    pub files_page: FilesPage,
    pub(super) templates: super::templates::Inventory,
    pub inventory: super::inventory::Inventory,
    pub batch_editor: Option<super::batch_ui::Editor>,
    pub discovery: Option<std::sync::Arc<crate::services::Discovery>>,
    pub candidate_selected: usize,
    pub check: Option<(Box<crate::services::CheckReport>, bool)>,
    pub diagnostics: Option<super::actions::Diagnostics>,
    pub showing_diagnostics: bool,
    pub(super) history: super::recovery::State,
    pub selected: usize,
    pub hits: super::input::Hits,
    last_click: Option<RowClick>,
    pub details_scroll: u16,
    viewport: (u16, u16),
    pub preview: Option<Preview>,
    #[cfg(test)]
    pub confirmation: Option<()>,
    work: WorkState,
    startup: Startup,
    pub(super) loading_files: Option<super::startup::Loading>,
    pub(super) loading_history: bool,
    pub dry_run: bool,
    pub status: super::components::StatusText,
    pub interaction_notice: Option<&'static str>,
    pub error: Option<String>,
    pub failed_write: bool,
}
impl App {
    pub fn mouse(
        &mut self,
        event: ratatui::crossterm::event::MouseEvent,
        width: u16,
        height: u16,
    ) -> Option<Task> {
        let task = self.mouse_at(event, width, height, std::time::Instant::now());
        self.sync_git_preview();
        task
    }

    pub(super) fn registered_repository(&self) -> bool {
        self.data
            .as_ref()
            .and_then(|d| d.overview.as_ref())
            .and_then(|o| o.registered)
            == Some(true)
    }
    pub(in crate::tui) fn viewport(&self) -> (u16, u16) {
        self.viewport
    }
    pub(in crate::tui) fn template_repository(&self) -> Option<PathBuf> {
        self.registered_repository()
            .then(|| self.data.as_ref()?.repository.clone())
            .flatten()
    }
    pub(super) fn load_templates(&mut self) -> Option<Task> {
        let root = self.template_repository()?;
        self.templates.open(&root);
        Some(Task::ListTemplates(root))
    }
    pub(super) fn checks_primary(&self) -> Action {
        if self.showing_diagnostics {
            Action::Diagnostics
        } else if self.check.is_some() {
            Action::Refresh
        } else if self.loading_repository()
            || self
                .data
                .as_ref()
                .and_then(|d| d.repository.as_ref())
                .or(self.repository.as_ref())
                .is_some()
        {
            Action::CheckCurrent
        } else {
            Action::CheckStandalone
        }
    }
    fn external_tool_root(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Lazygit if self.tab == Tab::Git => self.git_view.root.as_deref(),
            Tool::Yazi
                if self.tab == Tab::Overview
                    && !self.profiles.open
                    && self.shell.overlay.is_none()
                    && self.preview.is_none()
                    && !self.loading_repository() =>
            {
                self.data.as_ref()?.repository.as_deref()
            }
            _ => None,
        }
    }

    pub(super) fn offers_action(&self, action: Action) -> bool {
        match action {
            Action::OpenExternal(tool) => {
                self.external_programs.get(tool).is_some()
                    && (tool == Tool::Lazygit || self.external_tool_root(tool).is_some())
            }
            Action::DismissWarning => self.write_warning,
            _ => true,
        }
    }
    pub fn new(dry_run: bool) -> Self {
        Self {
            appearance: Default::default(),
            profiles: Default::default(),
            more: None,
            choice: None,
            motion: Default::default(),
            reduced_motion: false,
            tab: Tab::Overview,
            shell: Shell::new(),
            help: None,
            navigation: Default::default(),
            interaction_notice: None,
            repository: None,
            origin: "registered active",
            launch_directory: PathBuf::from("/"),
            home: PathBuf::from("/"),
            git: Err("Git unavailable; install Git separately and restart Dort".into()),
            git_view: super::git::State::new(),
            tools_view: Default::default(),
            form_focus: None,
            draft_exit: None,
            result: ResultState::default(),
            activity: None,
            reviewed_activity: None,
            failure: None,
            write_warning: false,
            data: None,
            content: Default::default(),
            return_to_discover: false,
            rediscovering_after_adoption: false,
            files_page: FilesPage::Managed,
            script_cancel: None,
            open_secret_editor: None,
            external_launch: None,
            external_programs: Programs::default(),
            templates: Default::default(),
            inventory: Default::default(),
            batch_editor: None,
            discovery: None,
            candidate_selected: 0,
            check: None,
            diagnostics: None,
            showing_diagnostics: false,
            history: Default::default(),
            selected: 0,
            hits: Default::default(),
            last_click: None,
            details_scroll: 0,
            viewport: (48, 14),
            preview: None,
            #[cfg(test)]
            confirmation: None,
            work: WorkState::Idle,
            startup: Startup::Idle,
            loading_files: None,
            loading_history: false,
            dry_run,
            status: "".into(),
            error: None,
            failed_write: false,
        }
    }
    pub(super) fn begin_startup_read(&mut self) {
        self.startup = Startup::LoadingRepository;
        self.loading_history = true;
    }

    pub(super) fn loading_repository(&self) -> bool {
        self.startup == Startup::LoadingRepository
    }

    pub(super) fn startup_pending(&self) -> bool {
        self.loading_repository() || self.loading_files.is_some() || self.loading_history
    }

    pub(super) fn accept_startup(&mut self, update: super::startup::Update) {
        use super::startup::{Loading, Update};
        match update {
            Update::Declarations(mut data) => {
                self.loading_files = data.repository.is_some().then_some(Loading::List);
                if let Some(old) = self.data.take() {
                    data.history = old.history;
                    data.operation_history = old.operation_history;
                    data.environments = old.environments;
                    data.history_error = old.history_error;
                    data.generated_recovery = old.generated_recovery;
                    data.conversion_recovery = old.conversion_recovery;
                }
                self.replace_data(*data);
                self.startup = Startup::OpenSelectedPage;
            }
            Update::History(mut history) => {
                let data = self.data.get_or_insert_with(Data::default);
                history.operation_history =
                    data.operation_history.take().or(history.operation_history);
                data.install_history(*history);
                self.loading_history = false;
                self.clamp_history_selection();
            }
            Update::List(list) => {
                let data = self.data.as_mut().expect("declarations precede file list");
                data.files = list.files;
                data.managed = list.managed;
                self.inventory.managed_projection.get_mut().take();
                self.loading_files = Some(Loading::Status);
                self.clamp_file_selection();
            }
            Update::Files(status) => {
                self.loading_files = None;
                self.update_inventory(|data| {
                    data.install_files(*status);
                    true
                });
            }
        }
        if !self.startup_pending() && !self.is_busy() && self.status.as_str().is_empty() {
            self.status = "Read-only data loaded.".into();
        }
    }

    pub(super) fn next_startup_page(&mut self) -> Option<Task> {
        if self.startup != Startup::OpenSelectedPage
            || self.navigation_block().is_some()
            || self.shell.overlay.is_some()
            || self.preview.is_some()
            || self.git_view.editing_root && self.tab == Tab::Git
            || self.text_entry()
            || self.viewport.0 < 48
            || self.viewport.1 < 14
        {
            return None;
        }
        self.startup = Startup::Idle;
        match self.tab {
            Tab::Git if self.git_view.follows_files && self.git_view.status.is_none() => {
                self.git_task()
            }
            Tab::Files if self.files_page == FilesPage::Templates => self.load_templates(),
            Tab::Scripts if self.registered_repository() => Some(Task::Scripts(Box::new(
                super::scripts::Request::Open(super::scripts::Kind::Declared),
            ))),
            _ => None,
        }
    }

    pub(super) fn can_reload_declarations(&self) -> bool {
        matches!(self.work, WorkState::Idle)
            && !self.startup_pending()
            && self.navigation_block().is_none()
            && self.shell.overlay.is_none()
            && self.preview.is_none()
            && self.batch_editor.as_ref().is_none_or(|editor| !editor.open)
            && (self.tab != Tab::Tools || self.tools_view.workspace_visible())
            && (self.tab != Tab::Git || !self.git_view.editing_root)
            && !self.text_entry()
            && self.external_launch.is_none()
            && self.open_secret_editor.is_none()
            && !self.shell.open_template_editor
    }

    pub(super) fn poll_declarations(&self) -> Option<Task> {
        if !self.can_reload_declarations() {
            return None;
        }
        let sources = self.data.as_ref()?.declaration_sources.clone()?;
        Some(Task::PollDeclarations(Box::new(sources)))
    }

    pub(super) fn is_busy(&self) -> bool {
        matches!(self.work, WorkState::Running { .. })
    }

    pub(super) fn is_writing(&self) -> bool {
        matches!(self.work, WorkState::Running { writing: true, .. })
    }

    pub(super) fn exit_requested(&self) -> bool {
        matches!(
            self.work,
            WorkState::Running {
                exit_after: true,
                ..
            }
        )
    }

    pub(super) fn should_quit(&self) -> bool {
        matches!(self.work, WorkState::Quit)
    }

    pub(super) fn request_quit(&mut self) {
        self.git_view.discard_preview();
        if self.loading_repository() && !self.is_writing() {
            self.work = WorkState::Quit;
        } else if let WorkState::Running { exit_after, .. } = &mut self.work {
            *exit_after = true;
            self.status =
                "Exit requested; waiting for the active worker. Approved writes run to completion."
                    .into();
        } else {
            self.work = WorkState::Quit;
        }
    }

    pub fn start(&mut self, writing: bool) {
        self.hits.invalidate_review();
        self.motion.reset();
        self.last_click = None;
        self.hits.clear();
        self.details_scroll = 0;
        self.failed_write = false;
        self.failure = None;
        self.work = WorkState::Running {
            writing,
            exit_after: self.exit_requested(),
        };
        self.status = if writing {
            "Executing approved operation; quit waits for completion."
        } else {
            "Reading..."
        }
        .into();
        super::discover_content::sync(self, self.viewport.0, self.viewport.1);
    }
    pub(super) fn complete_task(&mut self, result: dort_core::Result<Output>) -> Option<Task> {
        if !self.is_writing()
            && let Err(error) = &result
            && let Some(text) = super::actions::input_problem(error)
            && self.show_input_problem(text)
        {
            return self.complete(Ok(Output::InputRejected));
        }
        self.complete(super::actions::present(result))
    }

    fn show_input_problem(&mut self, text: String) -> bool {
        if let Some(Overlay::Form(form)) = self.shell.overlay {
            if form == Form::TemplateFile
                && matches!(
                    self.shell.template_file,
                    Some(TemplateScreen::Source { .. })
                )
            {
                return false;
            }
            self.shell.form_details = false;
            if let Some(draft) = &mut self.shell.configuration {
                draft.feedback = None;
            }
            self.shell.form_feedback = Some((form, text));
        } else if let Some(Overlay::Profiles(picker)) = &mut self.shell.overlay {
            picker.problem = Some(text);
        } else if let Some(editor) = &mut self.batch_editor
            && editor.open
        {
            editor.problem = Some(text);
        } else if self.tab == Tab::Tools && self.tools_view.declaration_open {
            self.tools_view.declaration.failure = Some(text);
        } else {
            return false;
        }
        true
    }

    pub fn complete(&mut self, result: Result<Output, String>) -> Option<Task> {
        if let Ok(Output::DiscoverContent(report)) = result {
            self.content.accept(report);
            return None;
        }
        if let Ok(Output::EventCopies(id, read, diagnosis)) = result {
            self.accept_event_copies(id, read, diagnosis);
            return None;
        }
        if let Ok(Output::DriftDiff(report)) = result {
            super::compare::accept(self, report);
            return None;
        }
        if let Ok(Output::TemplatePreview(path, source)) = result {
            self.templates
                .accept_preview(path, source.map(|source| *source));
            return None;
        }
        if let Ok(Output::GitPreview(report)) = result {
            self.sync_git_preview();
            self.git_view.accept_preview(report);
            return None;
        }
        self.last_click = None;
        if let Ok(Output::DiscoveryTree(report)) = result {
            if super::discovery_tree::accept(self, report) {
                self.clamp_file_selection();
            }
            return None;
        }
        let previous = self.form_page();
        let task = self.complete_foreground(result);
        self.focus_on_form_entry(previous);
        task
    }

    fn workspace_region(&self, scope: Scope) -> Option<Region> {
        if let Some(overlay) = &self.shell.overlay {
            return match (scope, overlay) {
                (Scope::Scripts, Overlay::Scripts(page)) if page.is_destination() => {
                    Some(page.region())
                }
                (Scope::Ignored, Overlay::Ignored { .. })
                | (Scope::Repositories, Overlay::Repositories { .. })
                | (Scope::Profiles, Overlay::Profiles(_))
                | (Scope::Versions, Overlay::Versions { .. }) => {
                    Some(Region::from_details(self.shell.picker_details))
                }
                _ => None,
            };
        }
        match scope {
            Scope::Recovery if self.tab == Tab::Recovery => Some(self.history.region),
            Scope::Files(page) if self.tab == Tab::Files && self.files_page == page => {
                Some(if self.inventory.details || self.content.focused {
                    Region::Details
                } else {
                    Region::Queue
                })
            }
            Scope::Git if self.tab == Tab::Git && !self.git_view.editing_root => {
                Some(self.git_view.region)
            }
            scope if self.tab == Tab::Tools && self.tools_view.workspace_visible() => match scope {
                Scope::DeclaredTools if self.tools_view.landing() => {
                    Some(Region::from_details(self.tools_view.declared_details))
                }
                Scope::InstalledTools if self.tools_view.installed_open => {
                    Some(Region::from_details(self.tools_view.installed.details))
                }
                Scope::InstallAttempts if self.tools_view.install_open => {
                    Some(Region::from_details(self.tools_view.installation.details))
                }
                _ => None,
            },
            _ => None,
        }
    }
    fn focus_workspace(&mut self, scope: Scope, region: Region) {
        if self.workspace_region(scope).is_some() {
            match scope {
                Scope::Recovery => self.focus_history(region),
                Scope::Scripts => {
                    if let Some(page) = self.scripts_page() {
                        page.set_region(region);
                    }
                }
                Scope::Ignored | Scope::Repositories | Scope::Profiles | Scope::Versions => {
                    self.shell.picker_details = region == Region::Details
                }
                Scope::Files(page) => {
                    self.inventory.details = region == Region::Details;
                    self.content.focused = page == FilesPage::Discover
                        && self.content.available()
                        && self.inventory.details;
                }
                Scope::Git => self.git_view.region = region,
                Scope::DeclaredTools => {
                    self.tools_view.declared_details = region == Region::Details
                }
                Scope::InstalledTools => {
                    self.tools_view.installed.details = region == Region::Details
                }
                Scope::InstallAttempts => {
                    self.tools_view.installation.details = region == Region::Details
                }
            }
        }
    }
    pub fn resize(&mut self, width: u16, height: u16) {
        if self.viewport != (width, height) {
            self.last_click = None;
            self.hits.clear();
        }
        if self.hits.size() != (width, height) {
            self.hits.invalidate_review();
            self.hits.invalidate_workspace();
        }
        self.viewport = (width, height);
        if width < 48 || height < 14 {
            self.more = None;
            self.choice = None;
            self.git_view.discard_preview();
            self.tools_view.shrink();
        }
        super::discover_content::sync(self, width, height);
    }
    fn update_inventory(&mut self, update: impl FnOnce(&mut Data) -> bool) -> bool {
        let Some(data) = &mut self.data else {
            return false;
        };
        let cursor = self.navigation.file_cursor(self.tab, &mut self.selected);
        let selected = data.files.get(*cursor).map(|row| row.0.clone());
        let generated = data
            .files
            .get(self.inventory.generated_selected)
            .map(|row| row.0.clone());
        let complete = update(data);
        let position = |id: Option<String>, previous: usize| {
            id.and_then(|id| data.files.iter().position(|row| row.0 == id))
                .unwrap_or_else(|| previous.min(data.files.len().saturating_sub(1)))
        };
        *cursor = position(selected, *cursor);
        self.inventory.generated_selected = position(generated, self.inventory.generated_selected);
        if !self.inventory.managed_marks.is_empty() {
            let ids: std::collections::HashSet<_> =
                data.files.iter().map(|row| row.0.as_str()).collect();
            self.inventory
                .managed_marks
                .retain(|id| ids.contains(id.as_str()));
        }
        self.inventory.managed_projection.get_mut().take();
        if !self.discovering() || self.return_to_discover {
            self.content.clear();
        }
        self.clamp_file_selection();
        self.clamp_history_selection();
        complete
    }

    fn replace_data(&mut self, data: Data) {
        self.tools_view.declaration_scope(data.repository.clone());
        let saved_template = self.inventory.saved_template.take().and_then(|id| {
            data.files
                .iter()
                .position(|row| row.0 == id)
                .filter(|&i| data.is_template(i))
        });
        let previous_template = self.data.as_ref().and_then(|old| {
            let index = self.inventory.generated_selected;
            let row = old.files.get(index).filter(|_| old.is_template(index))?;
            data.files.iter().position(|next| next.0 == row.0)
        });
        self.inventory.generated_selected = saved_template
            .or(previous_template)
            .unwrap_or(self.inventory.generated_selected);
        let old_id = self.data.as_ref().and_then(|old| match self.tab {
            Tab::Files => old.files.get(self.selected).map(|row| row.0.clone()),
            Tab::Recovery if self.history.page == super::recovery::Page::History => {
                self.event_selection().map(|entry| entry.id.clone())
            }
            Tab::Recovery if self.history.page == super::recovery::Page::Interruptions => old
                .history
                .get(self.selected)
                .map(|row| format!("{}:{}", row.repository_id, row.transaction_id)),
            _ => None,
        });
        let had_selection = old_id.is_some();
        let position = old_id.and_then(|id| match self.tab {
            Tab::Files => data.files.iter().position(|row| row.0 == id),
            Tab::Recovery if self.history.page == super::recovery::Page::History => {
                let history = if self.history.event_query.is_some() {
                    self.history.search_results.as_ref()
                } else {
                    data.operation_history.as_ref()
                }?;
                history.entries.iter().position(|entry| entry.id == id)
            }
            Tab::Recovery if self.history.page == super::recovery::Page::Interruptions => data
                .history
                .iter()
                .position(|row| format!("{}:{}", row.repository_id, row.transaction_id) == id),
            _ => None,
        });
        if had_selection && position.is_none() {
            if self.tab == Tab::Recovery && self.history.page == super::recovery::Page::History {
                self.history.copy_read = Default::default();
                self.focus_history(Region::Queue);
            }
            self.status = "Selected item disappeared; showing the nearest remaining row.".into();
        }
        // Only a successful full inventory establishes that a marked ID is gone.
        // Display filters and unavailable observations must preserve valid marks.
        if data.repository.is_some() && data.files_error.is_none() {
            let ids: std::collections::BTreeSet<_> = data
                .files
                .iter()
                .enumerate()
                .filter(|(i, _)| !data.is_template(*i))
                .map(|(_, (id, _))| id.as_str())
                .collect();
            self.inventory
                .managed_marks
                .retain(|id| ids.contains(id.as_str()));
        }
        let git_default = data.repository.clone().or(self.repository.clone());
        if self.git_view.follows_files && self.git_view.root != git_default {
            self.git_view.scope_changed();
            self.git_view.root = git_default;
        }
        self.profiles.selected = self
            .selected_profile()
            .and_then(|old| {
                data.profile_rows
                    .iter()
                    .position(|row| row.name == old.name)
            })
            .unwrap_or(self.profiles.selected)
            .min(data.profile_rows.len().saturating_sub(1));
        self.data = Some(data);
        self.inventory.managed_projection.get_mut().take();
        if self.tab == Tab::Files
            && self.files_page == FilesPage::Generated
            && let Some(index) = saved_template
            && !self.visible_file_rows().contains(&index)
        {
            self.inventory
                .search_mut(FilesPage::Generated)
                .query
                .clear();
        }
        self.selected = position
            .unwrap_or(self.selected)
            .min(self.row_count().saturating_sub(1));
        self.clamp_file_selection();
        self.clamp_history_selection();
    }
    fn open_help(&mut self) {
        self.help = Some(super::help::State::open(self));
        super::discover_content::sync(self, self.viewport.0, self.viewport.1);
    }
    pub(super) fn environment_record_open(&self) -> bool {
        self.result.visible && matches!(self.result.next, Some(ResultNext::RecoverRun))
    }

    pub(super) fn result_action(&self, code: KeyCode) -> Option<Action> {
        match (&self.result.next, code) {
            (Some(ResultNext::RecoverRun), KeyCode::Char('s')) => Some(Action::EnvironmentResume),
            (Some(ResultNext::RecoverRun), KeyCode::Char('x')) => Some(Action::EnvironmentAbandon),
            _ => None,
        }
    }

    pub(super) fn script_output_export(&self) -> Option<(PathBuf, std::borrow::Cow<'_, str>)> {
        let host = &self.data.as_ref()?.overview.as_ref()?.host;
        let text = self.result.message.as_ref()?.exportable_text()?;
        if text.len() > dort_core::scripts::MAX_EXPORTED_OUTPUT {
            return None;
        }
        let path = dort_core::scripts::output_export_path(host, &text);
        Some((path, text))
    }

    fn dismiss_feedback(&mut self) -> Option<Task> {
        self.details_scroll = 0;
        self.status = "".into();
        self.result.export_review = None;
        self.result.exported = None;
        self.result.export_error = None;
        if self
            .result
            .message
            .as_ref()
            .is_some_and(|message| message.exportable_text().is_some())
        {
            self.result.message = None;
        }
        if self.error.take().is_some() {
            self.failure = None;
            self.failed_write = false;
            self.result.visible = false;
            self.result.next = None;
            return None;
        }
        self.result.visible = false;
        match self.result.next {
            Some(ResultNext::Repair(_)) => self.activate(Action::RepairClone),
            Some(ResultNext::Attach) => self.activate(Action::AttachRepaired),
            Some(ResultNext::Discover) => {
                self.result.next = None;
                Some(Task::Discover)
            }
            _ => {
                self.result.next = None;
                None
            }
        }
    }

    pub(super) fn finish_template_edit(&mut self, result: dort_core::Result<String>) {
        if matches!(self.form_page(), Some("generated file" | "template file")) {
            self.form_focus = self.form_page();
            self.shell.finish_template_edit(result);
        }
    }
    pub(super) fn form_page(&self) -> Option<&'static str> {
        if self.help.is_some()
            || self.more.is_some()
            || self.choice.is_some()
            || self.draft_exit.is_some()
            || self.is_busy()
            || self.error.is_some()
            || self.result.visible
            || self.preview.is_some()
        {
            return None;
        }
        if let Some(Overlay::Form(form)) = self.shell.overlay {
            if self.shell.form_details {
                return None;
            }
            return Some(match form {
                Form::Adopt => "adopt",
                Form::Check => "check",
                Form::Choose => "choose",
                Form::Init => "init",
                Form::Clone => "clone",
                Form::Incoming => "incoming Git settings",
                Form::Configure => "configuration",
                Form::Repair => "manifest repair",
                Form::Generated => "generated file",
                Form::TemplateFile => {
                    self.shell.template_file.as_ref()?.draft()?;
                    "template file"
                }
                Form::LocalInputs if self.shell.local_inputs.as_ref()?.editing() => "local inputs",
                Form::LocalInputs => return None,
                Form::BackupCopy => "backup copy",
            });
        }
        if self
            .batch_editor
            .as_ref()
            .is_some_and(|e| e.open && e.item_form && !e.details)
        {
            return Some("batch item");
        }
        if self.tab == Tab::Git && self.git_view.editing_root && self.git_view.text_entry() {
            return Some("git scope");
        }
        if self.tab != Tab::Tools {
            return None;
        }
        let tools = &self.tools_view;
        if tools.install_open
            && tools.installation.text_entry()
            && matches!(
                tools.installation.mode,
                super::tools_install::Mode::CloseInputs
            )
        {
            return Some("installation");
        }
        if tools.declaration_open
            && tools.declaration.change != Some(dort_core::tools::declaration::Change::Remove)
        {
            return Some("declaration");
        }
        if tools.settings_open {
            return Some("tool settings");
        }
        None
    }
    /// Newly entered forms own field input. Temporary Help/choice/review
    /// overlays retain the field selection rather than restarting the draft.
    pub(super) fn focus_on_form_entry(&mut self, previous: Option<&'static str>) {
        let current = self.form_page();
        if current != previous && current.is_some() {
            self.form_focus = current;
        } else if current.is_none()
            && self.help.is_none()
            && self.more.is_none()
            && self.choice.is_none()
            && self.preview.is_none()
            && self.draft_exit.is_none()
            && !self.is_busy()
            && !self.result.visible
            && self.error.is_none()
            && !self.shell.form_details
        {
            self.form_focus = None;
        }
    }
    pub(super) fn form_has_focus(&self) -> bool {
        self.form_page()
            .is_none_or(|owner| self.form_focus == Some(owner))
    }
    fn focus_first_field(&mut self) {
        self.shell.scroll = 0;
        match self.form_page() {
            Some("choose" | "init" | "clone") => self.shell.path_focused = 0,
            Some("check") => self.shell.manifest_focused = 0,
            Some("adopt") => self.shell.adoption.focused = 0,
            Some("batch item") => {
                if let Some(editor) = &mut self.batch_editor {
                    editor.focused = editor.item * super::shell::AdoptionDraft::FIELDS;
                }
            }
            Some("declaration") => {
                self.tools_view.declaration.focus = self
                    .tools_view
                    .declaration
                    .controls()
                    .first()
                    .copied()
                    .unwrap_or(1)
            }
            Some("installation") => self.tools_view.installation.focus = 0,
            Some("tool settings") => self.tools_view.settings.focus = 0,
            _ => (),
        }
    }
    pub fn text_entry(&self) -> bool {
        self.entering_script_input()
            || self.form_has_focus()
                && (self
                    .batch_editor
                    .as_ref()
                    .is_some_and(|e| e.open && e.item_form && !e.details)
                    || self.shell.text_entry()
                    || (self.tab == Tab::Git && self.git_view.text_entry())
                    || (self.tab == Tab::Tools && self.tools_view.text_entry())
                    || (self.tab == Tab::Recovery
                        && if self.history.page == super::recovery::Page::Backups {
                            self.history.backups.search.editing
                        } else {
                            self.history.search.editing
                        })
                    || (self.shell.overlay.is_none()
                        && self.tab == Tab::Files
                        && self.inventory.search(self.files_page).editing))
    }
    pub fn discovering(&self) -> bool {
        self.files_page == FilesPage::Discover
    }
    pub(super) fn can_switch_scope(&self) -> bool {
        if self.template_form().is_some() {
            return self
                .data
                .as_ref()
                .is_some_and(|data| data.overview.is_some())
                && self.navigation_block().is_none()
                && !self.key_text_entry();
        }
        (self.loading_repository()
            || self
                .data
                .as_ref()
                .is_some_and(|data| data.overview.is_some()))
            && self.dialog_title().is_none()
            && !self.is_busy()
            && self.error.is_none()
            && self.preview.is_none()
            && !self.result.visible
            && (self.shell.overlay.is_none()
                || matches!(&self.shell.overlay, Some(Overlay::Scripts(page)) if page.is_destination()))
            && !self.text_entry()
            && self.batch_editor.as_ref().is_none_or(|editor| !editor.open)
            && (self.tab != Tab::Tools
                || self.tools_view.workspace_visible() && !self.tools_view.installed_open)
            && (self.tab != Tab::Recovery || self.history.region == Region::Queue)
            && (self.tab != Tab::Checks
                || self
                    .check
                    .as_ref()
                    .is_none_or(|(_, standalone)| !standalone))
            && (self.tab != Tab::Git || self.git_view.follows_files && !self.git_view.editing_root)
    }

    pub(super) fn environment_review_open(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|review| matches!(review.pending, Pending::Environment(_)))
    }

    pub(super) fn environment_can_check(&self) -> bool {
        self.preview.as_ref().is_some_and(
            |review| matches!(&review.pending, Pending::Environment(plan) if plan.has_tools()),
        )
    }

    pub(super) fn clamp_details_scroll(&mut self) {
        if let Some(max_scroll) = self.hits.max_scroll() {
            self.details_scroll = self
                .details_scroll
                .min(max_scroll.min(usize::from(u16::MAX)) as u16);
        }
    }
    pub(super) fn scroll_details_by(&mut self, code: KeyCode, line: u16, page: u16) -> bool {
        use crate::tui::components::reader::ScrollKeys;
        if matches!(code, KeyCode::Up | KeyCode::PageUp) {
            self.clamp_details_scroll();
        }
        let old = self.details_scroll;
        let handled = ScrollKeys::new(line, page).apply(&mut self.details_scroll, code);
        if handled
            && matches!(code, KeyCode::Down | KeyCode::PageDown)
            && let Some(max_scroll) = self.hits.max_scroll()
            && usize::from(old) >= max_scroll
        {
            self.details_scroll = max_scroll.min(usize::from(u16::MAX)) as u16;
        }
        handled
    }

    pub(super) fn environment_blocked_by_unfinished_run(&self) -> bool {
        self.preview.as_ref().is_some_and(|review| {
            matches!(
                &review.pending,
                Pending::Environment(plan) if plan.blocked_by_unfinished_run()
            )
        })
    }

    pub(super) fn environment_can_review_abandon(&self) -> bool {
        self.preview.as_ref().is_some_and(
            |review| matches!(&review.pending, Pending::Environment(plan) if plan.can_review_abandon()),
        )
    }
    pub(super) fn invalidate_discovery(&mut self) {
        if self.discovery.take().is_some() {
            super::discovery_tree::snapshot(self);
        }
    }

    pub(super) fn invalidate_discovery_for_write(&mut self, task: &Task) {
        use super::actions::Approved;
        if !self.return_to_discover
            && !matches!(
                task,
                Task::Execute(
                    Approved::ToolDeclaration(_)
                        | Approved::Profile(_)
                        | Approved::LocalInput(_)
                        | Approved::Sync(crate::services::sync::Approval::Change(_))
                ) | Task::ToolsSettingsSave { .. }
                    | Task::ToolClose(_)
            )
        {
            self.invalidate_discovery();
        }
    }

    fn reset_repository_scope(&mut self) {
        self.invalidate_discovery();
        self.profiles = Default::default();
        self.tools_view.declared.invalidate();
        self.tools_view.declared.search = Default::default();
        self.tools_view.declared_selected = 0;
        self.git_view.discard_preview();
        if self.git_view.follows_files {
            self.git_view.scope_changed();
            self.git_view.root = None;
        }
        self.inventory.group = None;
        self.inventory.managed_projection.get_mut().take();
        self.inventory.managed_marks.clear();
        self.inventory.generated_selected = 0;
        self.inventory.saved_template = None;
        // A destination-independent adoption path may be reused deliberately. Repo-specific
        // source IDs/profiles and cached configuration inputs must not cross this boundary.
        self.shell.configuration = None;
        self.shell.generated = None;
        self.shell.template_file = None;
        self.shell.local_inputs = None;
        self.shell.form_feedback = None;
        // Adoption is an intentionally transferable draft; a new repository's
        // review always validates destination-specific target, source and profiles.
        self.form_focus = None;
        if let Some(editor) = &mut self.batch_editor {
            editor.open = false;
        }
        if self
            .check
            .as_ref()
            .is_some_and(|(_, standalone)| !standalone)
        {
            self.check = None;
        }
        self.preview = None;
    }
    pub(super) fn local_paths(&self) -> super::local_paths::LocalPaths<'_> {
        super::local_paths::LocalPaths {
            home: &self.home,
            launch: &self.launch_directory,
        }
    }
    fn standalone_manifest(&mut self) -> Option<std::path::PathBuf> {
        if self.shell.manifest_draft.is_empty() {
            self.shell.overlay = Some(Overlay::Form(Form::Check));
            self.shell.form_feedback =
                Some((Form::Check, "Enter the standalone manifest path.".into()));
            self.status = "Manifest path required; draft retained.".into();
            return None;
        }
        Some(self.local_paths().resolve(&self.shell.manifest_draft))
    }
    pub(super) fn sync_git_preview(&mut self) {
        self.git_view.sync_preview(
            self.tab == Tab::Git
                && self.git.is_ok()
                && !self.is_busy()
                && !self.should_quit()
                && !self.exit_requested()
                && self.error.is_none()
                && self.shell.overlay.is_none()
                && !self.result.visible
                && self.preview.is_none()
                && self.viewport.0 >= 48
                && self.viewport.1 >= 14,
        );
    }
    pub(super) fn next_git_preview(&mut self) -> Option<Task> {
        if self.help.is_some() || self.choice.is_some() || self.more.is_some() {
            return None;
        }
        self.git_view.next_preview(self.git.as_ref().ok()?.clone())
    }
    pub(super) fn git_task(&mut self) -> Option<Task> {
        self.go_tab(Tab::Git);
        let root = if self.git_view.follows_files {
            if self.loading_repository() {
                return None;
            }
            self.data
                .as_ref()
                .and_then(|d| d.repository.clone())
                .or(self.repository.clone())
        } else {
            self.git_view.root.clone()
        };
        let Some(root) = root else {
            self.git_view.editing_root = true;
            self.status = "Choose an independent Git root for this session.".into();
            return None;
        };
        match &self.git {
            Ok(executable) => Some(self.git_view.request(root, executable.clone())),
            Err(error) => {
                self.failure = None;
                self.failed_write = false;
                self.error = Some(format!(
                    "{error}\nInstall Git separately and restart Dort. Git root draft retained."
                ));
                None
            }
        }
    }
    fn refresh_task(&self) -> Option<Task> {
        Some(if self.tab == Tab::Files && self.discovering() {
            Task::Discover
        } else if self.tab == Tab::Recovery {
            match self.history.page {
                super::recovery::Page::History => self
                    .history
                    .event_query
                    .clone()
                    .map_or(Task::OperationHistory, |query| {
                        Task::SearchHistory(query, None)
                    }),
                super::recovery::Page::Backups => return None,
                super::recovery::Page::Interruptions => Task::History,
            }
        } else if self.tab == Tab::Checks && self.showing_diagnostics {
            Task::Diagnostics
        } else if self.tab == Tab::Checks {
            if let Some((report, standalone)) = &self.check {
                Task::Check {
                    manifest: standalone.then(|| report.manifest.clone()),
                    requested: if *standalone {
                        self.shell.check_profiles.clone()
                    } else {
                        vec![]
                    },
                }
            } else {
                Task::Refresh
            }
        } else {
            Task::Refresh
        })
    }
    fn adopt_candidate(&mut self) {
        if !super::discovery_tree::contains(self, self.candidate_selected) {
            return;
        }
        if let Some(candidate) = self
            .discovery
            .as_ref()
            .and_then(|d| d.report.candidates.get(self.candidate_selected))
        {
            if !candidate.supported_for_adoption {
                self.status = "Not eligible for adoption. Only owned regular files with one link can be added.".into();
                return;
            }
            let home = &self.discovery.as_ref().expect("selected discovery").home;
            self.shell.adoption.suggest(&candidate.entry.path, home);
            self.shell.scroll = 0;
            self.shell.overlay = Some(Overlay::Form(Form::Adopt));
        }
    }
    #[cfg(test)]
    pub fn page_actions(&self) -> Vec<Action> {
        super::context::page_actions(self)
    }
    fn row_count(&self) -> usize {
        self.data.as_ref().map_or(0, |data| match self.tab {
            Tab::Files => data.files.len(),
            Tab::Recovery if self.history.page == super::recovery::Page::History => self
                .operation_history()
                .map_or(0, |history| history.entries.len()),
            Tab::Recovery => data.history.len(),
            _ => 0,
        })
    }
    pub(super) fn file_review_needs_environment(&self) -> bool {
        self.tab == Tab::Files
            && self.registered_repository()
            && match self.preview.as_ref().map(|p| &p.pending) {
                Some(Pending::Files(plan)) => {
                    plan.has_blockers()
                        && plan
                            .inputs
                            .files
                            .iter()
                            .any(|file| !file.mapping.requires.is_empty())
                }
                Some(Pending::Batch(plan))
                    if plan.inputs.action == dort_core::batch::Action::Apply =>
                {
                    plan.has_blockers()
                        && plan.items.iter().any(|item| {
                            item.inputs
                                .files
                                .iter()
                                .any(|file| !file.mapping.requires.is_empty())
                        })
                }
                _ => false,
            }
    }
    pub fn batch_removal_ids(&self) -> Vec<String> {
        match self.preview.as_ref().map(|p| &p.pending) {
            Some(Pending::Batch(plan))
                if plan.inputs.action == dort_core::batch::Action::Remove =>
            {
                plan.inputs
                    .items
                    .iter()
                    .flat_map(|s| s.files.iter().map(|f| f.mapping.id.clone()))
                    .collect()
            }
            _ => vec![],
        }
    }
    pub(super) fn preview_approval(&self) -> Approval {
        let blocked = self
            .preview
            .as_ref()
            .is_none_or(|p| p.pending.blocked() || p.diff.is_some());
        if self.preview.as_ref().is_some_and(|p| {
            matches!(
                p.pending,
                super::actions::Pending::Conversion(_)
                    | super::actions::Pending::ConversionRecovery(_)
            )
        }) {
            return Approval::ungated(self.dry_run, blocked);
        }
        let approval = Approval::review(&self.hits, ReviewStage::Changes, self.dry_run, blocked);
        if matches!(approval, Approval::Ready)
            && let Some(Preview {
                pending: Pending::Resolve(review, input),
                ..
            }) = &self.preview
            && input != review.operation_id()
        {
            return Approval::Disabled;
        }
        approval
    }
}
