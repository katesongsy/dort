use super::{App, DraftExit, Preview, Tab};
use crate::tui::actions::{Data, Pending, Task};
use crate::tui::choice::ControlChoice;
use crate::tui::components::{approval::Approval, reader::ReviewStage};
use crate::tui::input::page_alias;
use crate::tui::inventory::Page as FilesPage;
use crate::tui::shell::{Action, Form, Intent, Overlay};
use crate::tui::workspace::Region;
use dort_core::generated::ArchiveKind;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    pub fn key(&mut self, key: KeyEvent, width: u16, height: u16) -> Option<Task> {
        let key = page_alias(key)
            .filter(|_| !self.key_text_entry() && !self.entering_secret_input())
            .unwrap_or(key);
        self.dispatch_key(key, width, height, true)
    }
    /// A rendered typed control invokes its contextual action, not a section alias.
    /// All normal approval, text ownership and worker guards still run.
    pub(in crate::tui) fn action_key(
        &mut self,
        key: KeyEvent,
        width: u16,
        height: u16,
    ) -> Option<Task> {
        self.dispatch_key(key, width, height, false)
    }
    fn conversion_recovery_pending(&self) -> bool {
        self.data
            .as_ref()
            .and_then(|data| data.conversion_recovery.as_ref())
            .is_some_and(Result::is_ok)
    }
    fn dispatch_key(
        &mut self,
        key: KeyEvent,
        width: u16,
        height: u16,
        section_shortcuts: bool,
    ) -> Option<Task> {
        if width >= 48
            && height >= 14
            && self.entering_script_input()
            && !matches!(key.code, KeyCode::F(1 | 2 | 8))
            && !(key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
        {
            return self.scripts_key(key);
        }
        if width >= 48
            && height >= 14
            && self.entering_secret_input()
            && !matches!(
                key.code,
                KeyCode::F(1 | 2 | 7 | 8) | KeyCode::Tab | KeyCode::Up | KeyCode::Down
            )
            && !(key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
        {
            return self.secrets_key(key);
        }
        let more_actions = (key.code == KeyCode::F(2)).then(|| {
            let mut actions = crate::tui::workbench::actions(self);
            actions.extend(crate::tui::workbench::strip_actions(self, width).1);
            actions
        });
        self.hits.clear();
        self.last_click = None;
        let return_content = self
            .help
            .as_ref()
            .map(|h| (h.content_focus, h.content_scroll));
        let form_before = self.form_page();
        let transient = |app: &Self| {
            app.help.is_some()
                || app.more.is_some()
                || app.choice.is_some()
                || app.draft_exit.is_some()
                || matches!(app.shell.overlay, Some(Overlay::DraftAbout(_)))
        };
        let transient_before = transient(self);
        let task = self.key_inner(key, width, height, more_actions, section_shortcuts);
        self.sync_git_preview();
        let transient_after = transient(self);
        if transient_before != transient_after {
            self.hits.invalidate_review();
        }
        if !transient_before && !transient_after {
            self.focus_on_form_entry(form_before);
        }
        crate::tui::discover_content::sync(self, width, height);
        if self.help.is_none()
            && self.content.available()
            && let Some((focus, scroll)) = return_content
        {
            self.content.focused = focus;
            self.content.scroll = scroll;
        }
        if self.text_entry() {
            self.content.focused = false;
        }
        task
    }
    fn key_inner(
        &mut self,
        key: KeyEvent,
        width: u16,
        height: u16,
        more_actions: Option<Vec<crate::tui::components::ActionButton>>,
        section_shortcuts: bool,
    ) -> Option<Task> {
        if self.draft_exit.is_some() {
            return self.confirm_draft_exit(key);
        }
        let interrupt =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if interrupt
            && self.is_busy()
            && let Some(flag) = &self.script_cancel
        {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            self.status = "Stopping script… Waiting for the process to stop.".into();
            return None;
        }
        if !interrupt && self.archive_confirmation_active() {
            self.resize(width, height);
            if width >= 48 && height >= 14 {
                return self.archive_confirmation_key(key);
            }
            return None;
        }
        if interrupt
            || (key.code == KeyCode::Char('q')
                && self.more.is_none()
                && self.choice.is_none()
                && (self.help.is_some()
                    || (self.error.is_some()
                        || self.result.visible
                        || self.is_busy()
                        || self.preview.is_some()
                        || !self.text_entry())))
        {
            if !self.defer_draft_exit(DraftExit::Quit) {
                self.request_quit();
            }
            return None;
        }
        self.resize(width, height);
        if width >= 48
            && height >= 14
            && key.modifiers == KeyModifiers::CONTROL
            && self.can_switch_scope()
        {
            let action = match key.code {
                KeyCode::Char('p') => Some(Action::Choose),
                KeyCode::Char('t') if self.registered_repository() => Some(Action::ProfilesPage),
                _ => None,
            };
            if let Some(action) = action {
                return self.go_place(crate::tui::navigation::Place::Action(action));
            }
        }
        if key.code == KeyCode::F(8) && key.modifiers.is_empty() && width >= 48 && height >= 14 {
            self.toggle_sections();
            return None;
        }
        if key.modifiers.is_empty()
            && let Some(menu) = self.more.as_ref()
            && menu.title == "Sections"
            && let KeyCode::Char(letter) = key.code
            && let Some(index) = menu
                .items
                .iter()
                .position(|item| item.action.key.starts_with(letter))
        {
            self.more.as_mut().expect("sections open").selected = index;
            return self.more_key(KeyCode::Enter, width, height);
        }
        if section_shortcuts
            && self.more.is_none()
            && key.modifiers == KeyModifiers::NONE
            && !self.context_owns_section_key(key.code)
            && !self.key_text_entry()
            && let KeyCode::Char(letter) = key.code
            && let Some(place) = crate::tui::navigation::section_shortcut(letter)
        {
            if width < 48 || height < 14 {
                return None;
            }
            return self.go_place(place);
        }
        if key.modifiers == KeyModifiers::NONE
            && let KeyCode::Char(digit @ '1'..='9') = key.code
            && width >= 48
            && height >= 14
            && self.dialog_title().is_none()
            && !self.text_entry()
            && crate::tui::navigation::local_available(self)
            && let Some((_, place)) =
                crate::tui::navigation::local_catalog(crate::tui::navigation::group(self))
                    .get((digit as u8 - b'1') as usize)
        {
            return self.go_place(*place);
        }
        if self.dialog_title().is_some()
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
            && self
                .choice
                .as_ref()
                .and_then(|choice| choice.path_picker())
                .is_none()
        {
            let reason = self
                .navigation_block()
                .unwrap_or("Close this dialog with Esc before navigating.");
            self.interaction_notice = Some(reason);
            self.status = reason.into();
            return None;
        }
        self.interaction_notice = None;
        if let Some(help) = &self.help {
            match key.code {
                KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('?') => self.help = None,
                code => help.scroll(code),
            }
            return None;
        }
        if key.code == KeyCode::F(1)
            || (key.code == KeyCode::Char('?') && !crate::tui::help::text_input(self))
        {
            self.open_help();
            return None;
        }
        if let Some(Overlay::DraftAbout(form)) = self.shell.overlay {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.shell.overlay = Some(Overlay::Form(form));
            }
            return None;
        }
        if self.error.is_none() && self.result.visible && !self.is_busy() {
            if self.more.is_some() {
                return self.more_key(key.code, width, height);
            }
            if key.code == KeyCode::F(2) && self.result.export_review.is_none() {
                self.open_more(more_actions.unwrap_or_default());
                return None;
            }
            if self.result.export_review.is_some() {
                if key.code == KeyCode::Esc {
                    self.result.export_review = None;
                    self.hits.invalidate_review();
                } else if Approval::review(
                    &self.hits,
                    ReviewStage::ScriptOutputExport,
                    self.dry_run,
                    false,
                )
                .accepts(key)
                    && width >= 48
                    && height >= 14
                {
                    if let Some((path, text)) = self.script_output_export() {
                        let text = text.into_owned();
                        self.result.export_review = None;
                        self.result.visible = false;
                        return Some(Task::ExportScriptOutput(path, text));
                    }
                } else if let Some(reader) = &self.result.export_review {
                    reader.key(&self.hits, ReviewStage::ScriptOutputExport, key.code);
                }
                return None;
            }
            if key.code == KeyCode::Char('e')
                && key.modifiers.is_empty()
                && !self.dry_run
                && self.result.exported.is_none()
                && self.script_output_export().is_some()
            {
                self.result.export_review = Some(Default::default());
                self.hits.invalidate_review();
                return None;
            }
        }
        if self.error.is_some() || self.result.visible {
            if key.code == KeyCode::Char('i')
                && key.modifiers.is_empty()
                && width >= 48
                && height >= 14
                && self.failure.as_ref().is_some_and(|f| f.recovery.is_some())
            {
                return self.open_blocking_operation();
            }
            if self.error.is_none()
                && !self.is_busy()
                && key.modifiers.is_empty()
                && let Some(action) = self.result_action(key.code)
            {
                return self.activate(action);
            }
            if key.modifiers.is_empty() && matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                return self.dismiss_feedback();
            }
            self.scroll_details(key.code);
            return None;
        }
        if width < 48 || height < 14 {
            if key.code == KeyCode::Esc {
                if self.preview.is_some() {
                    self.preview = None;
                } else if self
                    .choice
                    .as_ref()
                    .and_then(|choice| choice.path_picker())
                    .is_some()
                {
                    self.choice = None;
                } else if self.form_page().is_some()
                    || self.template_form().is_some()
                    || matches!(&self.shell.overlay, Some(Overlay::Scripts(page)) if page.editing())
                {
                    self.status = "Resize to continue editing; draft retained.".into();
                } else if self.shell.overlay.is_some() {
                    self.shell.back();
                } else {
                    self.inventory.search_mut(self.files_page).editing = false;
                    self.inventory.details = false;
                    self.history.search.editing = false;
                    self.history.region = Region::Queue;
                }
            }
            self.status = "Resize to at least 48x14 to review and approve.".into();
            return None;
        }
        if self.choice.is_some() {
            return self.choice_key(key.code);
        }
        if self.more.is_some() {
            if key.modifiers.is_empty() || key.code == KeyCode::BackTab {
                return self.more_key(key.code, width, height);
            }
            return None;
        }
        if key.code == KeyCode::F(2) {
            if self.dialog_title().is_none() {
                self.open_more(more_actions.unwrap_or_default());
            }
            return None;
        }
        if key.code == KeyCode::F(3) && self.preview.is_some() && !self.is_busy() {
            return self.key(
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                width,
                height,
            );
        }
        if self.tab == Tab::Overview
            && self.batch_editor.as_ref().is_none_or(|e| !e.open)
            && self.shell.overlay.is_none()
            && !self.is_busy()
            && self.error.is_none()
            && !self.result.visible
            && self.preview.is_none()
        {
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                if self.profiles.open {
                    return self.profiles_key(key.code);
                }
                if let Some(action) = crate::tui::context::control_action(
                    key.code,
                    crate::tui::observations::overview_controls(self),
                ) {
                    return self.activate(action);
                }
            }
            if self.scroll_details(key.code) {
                return None;
            }
        }
        if self.is_busy() {
            if matches!(
                key.code,
                KeyCode::Esc
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Tab
                    | KeyCode::BackTab
                    | KeyCode::Char('p' | 'n' | 'f' | ';' | '/')
            ) {
                let reason = "Navigation paused while owned work completes; q/Ctrl-C waits joined, not cancellation.";
                self.interaction_notice = Some(reason);
                self.status = reason.into();
            }
            match key.code {
                KeyCode::Home | KeyCode::PageDown | KeyCode::PageUp => {
                    self.scroll_details(key.code);
                }
                _ => (),
            }
            return None;
        }
        if self.preview_approval().accepts(key) {
            if let Some(preview) = &mut self.preview
                && matches!(preview.pending, Pending::GeneratedArchive(_))
            {
                preview.archive_confirmation = Some(String::new());
                self.status = "Enter the exact operation ID.".into();
                return None;
            }
            return self.approve_preview();
        }
        if self.apply_takeover_available()
            && key.code == KeyCode::Char('l')
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && self.action_reason(Action::TakeOverLinks).is_none()
        {
            return self.activate(Action::TakeOverLinks);
        }
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && let Some(action) = self
                .drift_actions()
                .into_iter()
                .chain(self.diff_available().then_some(Action::ViewDiff))
                .find(|action| {
                    KeyCode::Char(
                        crate::tui::workbench::shortcut(*action)
                            .chars()
                            .next()
                            .unwrap_or_default(),
                    ) == key.code
                })
        {
            return self.activate(action);
        }
        if key.code == KeyCode::Char('w')
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && self.file_review_needs_environment()
        {
            return self.activate(Action::EnvironmentPlan);
        }
        if key.code == KeyCode::Char('c')
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && self.environment_can_check()
        {
            return self.activate(Action::EnvironmentCheck);
        }
        if key.modifiers == KeyModifiers::NONE {
            match key.code {
                KeyCode::Char('s') if self.environment_blocked_by_unfinished_run() => {
                    return self.activate(Action::EnvironmentResume);
                }
                KeyCode::Char('x') if self.environment_can_review_abandon() => {
                    return self.activate(Action::EnvironmentAbandon);
                }
                _ => (),
            }
        }
        if let Some(preview) = &mut self.preview {
            if let Some(diff) = &preview.diff {
                if key.code == KeyCode::Esc {
                    preview.diff = None;
                    self.hits.invalidate_review();
                    self.status = "Back to the review.".into();
                } else {
                    diff.reader.key(&self.hits, ReviewStage::Changes, key.code);
                }
                return None;
            }
            if !self.dry_run
                && key.modifiers == KeyModifiers::NONE
                && let Pending::Resolve(review, input) = &mut preview.pending
            {
                match key.code {
                    KeyCode::Char(c @ ('0'..='9' | 'a'..='f'))
                        if input.len() < review.operation_id().len() =>
                    {
                        input.push(c);
                        return None;
                    }
                    KeyCode::Backspace => {
                        input.pop();
                        return None;
                    }
                    _ => (),
                }
            }
            match key.code {
                KeyCode::Esc => {
                    let back = match &preview.pending {
                        Pending::FullCheck(check) => check.cancel(&self.tools_view.declared),
                        _ => None,
                    };
                    self.preview = None;
                    self.hits.invalidate_review();
                    self.status = "".into();
                    return back;
                }
                code => preview.reader.key(&self.hits, ReviewStage::Changes, code),
            }
            return None;
        }
        if key.modifiers.is_empty() && self.handle_path_key(key.code) {
            return None;
        }
        if matches!(self.shell.overlay, Some(Overlay::Scripts(_))) {
            return self.scripts_key(key);
        }
        if matches!(self.shell.overlay, Some(Overlay::Secrets(_))) {
            let key = if self.focused_path().is_some()
                && matches!(key.code, KeyCode::Down | KeyCode::Up)
            {
                KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
            } else {
                key
            };
            return self.secrets_key(key);
        }
        if let Some(owner) = self.form_page() {
            if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) && !self.form_has_focus() {
                self.focus_first_field();
                self.form_focus = Some(owner);
                return None;
            }
            if key.code == KeyCode::Esc {
                if matches!(owner, "configuration" | "manifest repair")
                    && self.defer_draft_exit(DraftExit::Back)
                {
                    return None;
                }
                if matches!(owner, "batch item" | "git scope") && self.form_has_focus() {
                    self.form_focus = None;
                    return None;
                }
            }
            if !self.form_has_focus()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                && matches!(
                    key.code,
                    KeyCode::Char(_)
                        | KeyCode::Backspace
                        | KeyCode::Delete
                        | KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Home
                        | KeyCode::End
                )
            {
                return None;
            }
        }
        let key = if key.modifiers.is_empty()
            && self.focused_path().is_some()
            && self.form_page() != Some("generated file")
        {
            match key.code {
                KeyCode::Down => KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                KeyCode::Up => KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE),
                _ => key,
            }
        } else {
            key
        };
        if let Some(editor) = self.batch_editor.as_mut().filter(|e| e.open) {
            return editor.key(key);
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && !self.text_entry()
            && let Some(workspace) = self.hits.workspace((width, height))
            && workspace.is_split()
            && let Some(active) = self.workspace_region(workspace.scope)
        {
            self.focus_workspace(workspace.scope, active.other());
            return None;
        }
        let control = match key.code {
            KeyCode::Char(' ') => Some(ControlChoice::Field),
            KeyCode::F(4) => Some(ControlChoice::InstallProvider),
            KeyCode::F(6) => Some(ControlChoice::NpmLocation),
            _ => None,
        };
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            && let Some(control) = control
            && self.open_control_choice(control)
        {
            return None;
        }
        if let Some(Overlay::Generated(report)) = &self.shell.overlay {
            if key.code == KeyCode::Enter
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                if report.can_review_deployment() {
                    return Some(Task::ReviewGeneratedDeployment(report.id.clone()));
                }
                if let Some(action) = report.review_action() {
                    let id = report.id.clone();
                    self.shell.back();
                    return Some(Task::ReviewGeneratedUpdate(id, action));
                }
            }
            if key.code == KeyCode::Esc {
                self.shell.back();
            } else {
                report.scroll.key(
                    &self.hits,
                    crate::tui::components::reader::ReviewStage::Generated,
                    key.code,
                );
            }
            return None;
        }
        if let Some(Overlay::HostValues(page)) = &self.shell.overlay {
            if key.code == KeyCode::Esc {
                self.shell.back();
            } else {
                page.scroll.key(
                    &self.hits,
                    crate::tui::components::reader::ReviewStage::HostValues,
                    key.code,
                );
            }
            return None;
        }
        if matches!(self.shell.overlay, Some(Overlay::Form(Form::TemplateFile))) {
            if key.code == KeyCode::Esc {
                self.leave_template_form();
                return None;
            }
            if (key.code == KeyCode::Enter
                && key.modifiers.is_empty()
                && self.draft_continue_key() == "Enter")
                || (key.code == KeyCode::Char('s')
                    && key.modifiers == KeyModifiers::CONTROL
                    && self.form_page().is_some())
            {
                return self.intent(Intent::Submit(Form::TemplateFile));
            }
            if key.code == KeyCode::F(5) && key.modifiers.is_empty() && self.form_has_focus() {
                self.shell
                    .form_action(crate::tui::forms::Command::OpenTemplateEditor);
                return None;
            }
            if key.code == KeyCode::Char('d') && key.modifiers.is_empty() {
                let deletable = self
                    .shell
                    .template_file
                    .as_ref()
                    .and_then(|screen| screen.source())
                    .filter(|source| source.row().editable)
                    .map(|source| source.row().path.clone());
                if let (Some(path), Some(root)) = (deletable, self.template_repository()) {
                    return Some(Task::ReviewTemplateDelete(root, path));
                }
            }
            let focused = self.form_has_focus();
            if let Err(error) = self
                .shell
                .template_file
                .as_mut()?
                .key(key, focused, &self.hits)
            {
                self.shell.form_feedback = Some((Form::TemplateFile, error.to_string()));
            } else if matches!(
                key.code,
                KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
            ) {
                self.shell.form_feedback = None;
            }
            return None;
        }
        if self.shell.overlay.is_some() {
            let report_scroll = !self.shell.form_details
                && !self.shell.picker_details
                && !matches!(
                    self.shell.overlay,
                    Some(Overlay::Profiles(_) | Overlay::Repositories { .. })
                );
            if report_scroll {
                match key.code {
                    KeyCode::Home => self.shell.scroll = 0,
                    KeyCode::PageDown => self.shell.page(true),
                    KeyCode::PageUp => self.shell.page(false),
                    _ => (),
                }
            }
            let count = self.data.as_ref().map_or(0, |data| data.known_roots.len());
            if let Some(intent) = self.shell.key(key, count, self.form_has_focus()) {
                return self.intent(intent);
            }
            if self.shell.overlay.is_none() {
                self.history.copy_draft = None;
            }
            return None;
        }
        if self.tab == Tab::Tools
            && self.tools_view.landing()
            && let Some(task) = crate::tui::declared_tools::key(self, key)
        {
            return task;
        }
        if self.tab == Tab::Tools
            && let Some(task) = self.tools_view.key(
                key,
                self.dry_run,
                &self.hits,
                crate::tui::local_paths::LocalPaths {
                    home: &self.home,
                    launch: &self.launch_directory,
                },
                self.data.as_ref().map_or(&[][..], Data::tool_declarations),
            )
        {
            return task;
        }
        // Tab traverses fields only; explicit readers retain their owned viewport.
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) && !self.text_entry() {
            return None;
        }
        if self.tab == Tab::Files
            && self.discovering()
            && self.content.focused
            && !self.text_entry()
        {
            if key.code == KeyCode::Esc {
                self.content.focused = false;
                self.inventory.details = false;
                return None;
            }
            let page = self.content.page.get().max(1);
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                let backwards = match key.code {
                    KeyCode::Char('d') => false,
                    KeyCode::Char('u') => true,
                    _ => return self.workspace_key(key),
                };
                self.content.scroll_by(backwards, (page / 2).max(1));
                return None;
            } else if !key.modifiers.contains(KeyModifiers::ALT) {
                match key.code {
                    KeyCode::Char('j') | KeyCode::Down => self.content.scroll_by(false, 1),
                    KeyCode::Char('k') | KeyCode::Up => self.content.scroll_by(true, 1),
                    KeyCode::Home => self.content.scroll = 0,
                    KeyCode::End => self.content.scroll = self.content.end.get(),
                    KeyCode::PageDown => self.content.scroll_by(false, page),
                    KeyCode::PageUp => self.content.scroll_by(true, page),
                    _ => return self.workspace_key(key),
                }
                return None;
            }
        }
        self.workspace_key(key)
    }
    fn workspace_key(&mut self, key: KeyEvent) -> Option<Task> {
        if self.tab == Tab::Files && self.files_page == FilesPage::Templates {
            let root = self.template_repository()?;
            if self.inventory.details && !self.text_entry() {
                // The reading pane owns movement. Enter and Delete still act on the row.
                if key.code == KeyCode::Esc {
                    self.inventory.details = false;
                    self.details_scroll = 0;
                    return None;
                }
                let scroll = match key.code {
                    KeyCode::Char('j') => KeyCode::Down,
                    KeyCode::Char('k') => KeyCode::Up,
                    other => other,
                };
                if self.scroll_details(scroll) {
                    return None;
                }
            }
            match key.code {
                KeyCode::Char('n') if key.modifiers.is_empty() => {
                    self.shell.template_file = Some(crate::tui::templates::Screen::Draft(
                        crate::tui::templates::Draft::create(),
                    ));
                    self.shell.overlay = Some(Overlay::Form(Form::TemplateFile));
                    self.form_focus = self.form_page();
                    return None;
                }
                KeyCode::Char('i') if key.modifiers.is_empty() => {
                    return self.activate(Action::HostValues);
                }
                KeyCode::F(5)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    return self.load_templates();
                }
                _ => {
                    return self.templates.key(
                        key,
                        root,
                        self.inventory.viewport(self.files_page).page(),
                    );
                }
            }
        }
        if self.tab == Tab::Recovery
            && key.code == KeyCode::F(6)
            && key.modifiers.is_empty()
            && !self.text_entry()
        {
            use crate::tui::recovery::Page;
            return match self.history.page {
                Page::History => {
                    let after = self.operation_history()?.next.clone()?;
                    Some(match self.history.event_query.clone() {
                        Some(query) => Task::SearchHistory(query, Some(after)),
                        None => Task::OlderHistory(after),
                    })
                }
                Page::Backups => {
                    let backups = &self.history.backups;
                    let after = backups.catalog.as_ref()?.next.clone()?;
                    Some(match backups.query.clone() {
                        Some(query) => Task::SearchBackups(query, Some(after)),
                        None => Task::OlderBackups(after),
                    })
                }
                Page::Interruptions => None,
            };
        }
        if self.tab == Tab::Recovery && self.history.page == crate::tui::recovery::Page::Backups {
            if key.code == KeyCode::Char('d')
                && key.modifiers.is_empty()
                && !self.history.backups.search.editing
            {
                return self.review_backup_version();
            }
            return self.backups_key(key);
        }
        if self.tab == Tab::Recovery
            && self.history.region == Region::Details
            && !self.history.search.editing
        {
            if key.modifiers.is_empty() {
                match key.code {
                    KeyCode::Char('d') if self.backup_to_compare().is_some() => {
                        return self.review_backup_version();
                    }
                    KeyCode::Down if self.move_saved_copy(false) => return None,
                    KeyCode::Up if self.move_saved_copy(true) => return None,
                    KeyCode::Esc => {
                        self.details_scroll = 0;
                        self.focus_history(Region::Queue);
                        return None;
                    }
                    KeyCode::Enter => return None,
                    _ => (),
                }
            }
            if self.scroll_details(key.code) {
                return None;
            }
        }
        if key.modifiers == KeyModifiers::NONE && !self.text_entry() && self.template_selected() {
            match key.code {
                KeyCode::Enter => return self.activate(Action::PreviewGenerated),
                KeyCode::F(3) => return self.activate(Action::Inspect),
                _ => (),
            }
        }
        if self.tab == Tab::Files
            && self.inventory.details
            && !self.content.focused
            && !self.text_entry()
        {
            match key.code {
                KeyCode::PageDown
                | KeyCode::PageUp
                | KeyCode::Down
                | KeyCode::Up
                | KeyCode::Char('j')
                | KeyCode::Char('k')
                | KeyCode::Home => {
                    let code = match key.code {
                        KeyCode::Char('j') => KeyCode::Down,
                        KeyCode::Char('k') => KeyCode::Up,
                        other => other,
                    };
                    self.scroll_details(code);
                    return None;
                }
                KeyCode::Esc => {
                    self.inventory.details = false;
                    self.details_scroll = 0;
                    return None;
                }
                KeyCode::Enter => return None,
                _ => (),
            }
        }
        if !self.text_entry() && !key.modifiers.contains(KeyModifiers::ALT) {
            let movement = |page| match key.code {
                KeyCode::PageDown => Some((false, page)),
                KeyCode::PageUp => Some((true, page)),
                KeyCode::Home => Some((true, usize::MAX)),
                KeyCode::End => Some((false, usize::MAX)),
                _ => None,
            };
            if self.tab == Tab::Files
                && !self.inventory.details
                && !self.content.focused
                && let Some((backwards, count)) =
                    movement(self.inventory.viewport(self.files_page).page())
            {
                self.move_files(backwards, count);
                return None;
            }
            if self.tab == Tab::Recovery
                && self.history.region == Region::Queue
                && self.data.as_ref().is_some_and(|d| {
                    self.history.page != crate::tui::recovery::Page::Interruptions
                        || d.history_error.is_none()
                })
                && let Some((backwards, count)) = movement(self.history.viewport.page())
            {
                self.page_history(backwards, count);
                return None;
            }
            if self.tab == Tab::Git
                && self.git_view.browsing_entries()
                && let Some((backwards, count)) = movement(self.git_view.viewport.page())
            {
                self.git_view.page_metadata(backwards, count);
                return None;
            }
        }
        if self.tab == Tab::Git {
            if self.git_view.editing_root
                && !self.git_view.root_metadata()
                && key.code == KeyCode::Enter
                && let Err(error) = &self.git
            {
                self.failure = None;
                self.failed_write = false;
                self.error = Some(format!(
                    "{error}\nInstall Git separately and restart Dort. Draft retained."
                ));
                return None;
            }
            if let Some(task) = self.git_view.key(
                key,
                crate::tui::local_paths::LocalPaths {
                    home: &self.home,
                    launch: &self.launch_directory,
                },
                &self.git,
            ) {
                return task;
            }
            let action = match key.code {
                KeyCode::Char('w') => Some(Action::GitRoot),
                KeyCode::Char('l') => Some(Action::OpenExternal(super::Tool::Lazygit)),
                KeyCode::Char('i') => Some(Action::GitIncoming),
                KeyCode::Char('v') => Some(Action::GitVersions),
                KeyCode::Char('x') => Some(Action::GitCleanup),
                _ => None,
            };
            if let Some(action) = action {
                return self.activate(action);
            }
        }
        if self.tab == Tab::Recovery && self.history.search.editing {
            if self.history.page == crate::tui::recovery::Page::History {
                return self.history_search_key(key);
            }
            self.history.search.key(key);
            self.clamp_history_selection();
            self.details_scroll = 0;
            return None;
        }
        if self.tab == Tab::Files && self.inventory.search(self.files_page).editing {
            self.inventory.search_mut(self.files_page).key(key);
            self.clamp_file_selection();
            self.details_scroll = 0;
            return None;
        }
        if self.tab == Tab::Files
            && (!self.inventory.details || self.discovering())
            && !self.content.focused
        {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                let page = self.inventory.viewport(self.files_page).page();
                let (backwards, count) = match key.code {
                    KeyCode::Char('d') => (false, (page / 2).max(1)),
                    KeyCode::Char('u') => (true, (page / 2).max(1)),
                    _ => (false, 0),
                };
                if count > 0 {
                    self.move_files(backwards, count);
                    return None;
                }
            }
            match key.code {
                _ if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {}
                KeyCode::Char('j') => {
                    self.move_files(false, 1);
                    return None;
                }
                KeyCode::Char('k') => {
                    self.move_files(true, 1);
                    return None;
                }
                KeyCode::Char('G') if !self.discovering() => {
                    self.move_files(false, usize::MAX);
                    return None;
                }
                _ => (),
            }
        }
        if matches!(key.code, KeyCode::Char(_))
            && key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let opens_overlay = matches!(key.code, KeyCode::Char('?' | '/' | 'p' | 'n'));
        if !matches!(
            key.code,
            KeyCode::PageDown | KeyCode::PageUp | KeyCode::Tab | KeyCode::BackTab
        ) && !opens_overlay
            && !matches!(self.tab, Tab::Files | Tab::Recovery)
        {
            self.details_scroll = 0;
        }
        if self.tab == Tab::Files {
            let action =
                crate::tui::context::control_action(key.code, crate::tui::files::controls(self))
                    .or_else(|| crate::tui::context::file_action(key.code, self));
            if let Some(action) = action {
                return self.activate(action);
            }
        }
        match key.code {
            KeyCode::PageDown | KeyCode::PageUp | KeyCode::Home => {
                self.scroll_details(key.code);
            }
            KeyCode::Left if self.tab == Tab::Files => crate::tui::tree::fold(self, true),
            KeyCode::Char('l') if self.tab == Tab::Files => crate::tui::tree::fold(self, false),
            KeyCode::Right if self.tab == Tab::Files => crate::tui::tree::expand(self),
            KeyCode::Esc => {
                self.inventory.details = false;
                self.result.message = None;
            }
            KeyCode::Char('/') if self.tab == Tab::Files => {
                self.inventory.details = false;
                self.inventory.search_mut(self.files_page).editing = true
            }
            Approval::CODE if self.tab == Tab::Recovery => self.open_backup_copy(),
            KeyCode::Char('/') if self.tab == Tab::Recovery => self.edit_history_filter(),
            KeyCode::Delete if self.tab == Tab::Recovery => return self.apply_history_search(None),
            KeyCode::Enter if self.tab == Tab::Recovery => self.focus_history(Region::Details),
            KeyCode::Down if self.tab == Tab::Recovery => self.move_history_selection(false),
            KeyCode::Up if self.tab == Tab::Recovery => self.move_history_selection(true),
            KeyCode::Char('j') if self.tab == Tab::Checks => {
                return self.activate(Action::Diagnostics);
            }
            KeyCode::Char('e')
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions
                    && self.history.region == Region::Queue =>
            {
                return self.activate(Action::EnvironmentRecord);
            }
            KeyCode::Char('m') if self.tab == Tab::Checks => {
                self.showing_diagnostics = false;
                self.details_scroll = 0;
            }
            KeyCode::Delete if self.tab == Tab::Files => return self.activate(Action::ClearFilter),
            KeyCode::Char('p') => return self.activate(Action::Choose),
            KeyCode::Char('c')
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions
                    && self.conversion_recovery_pending() =>
            {
                return Some(Task::ReviewConversionRecovery);
            }
            KeyCode::Char('c')
                if self.tab == Tab::Files
                    && self.files_page == FilesPage::Managed
                    && self.action_reason(Action::ConvertGenerated).is_none() =>
            {
                return self.activate(Action::ConvertGenerated);
            }
            KeyCode::Char('c') if self.tab == Tab::Checks && !self.showing_diagnostics => {
                return self.activate(Action::CheckCurrent);
            }
            KeyCode::Char('v')
                if !matches!(self.tab, Tab::Tools | Tab::Recovery)
                    && !(self.tab == Tab::Files && self.files_page == FilesPage::Generated) =>
            {
                return self.activate(Action::CheckStandalone);
            }
            KeyCode::Char('?') => return self.activate(Action::Help),
            KeyCode::F(5) => return self.activate(Action::Refresh),
            KeyCode::Char('m') if self.tab != Tab::Files => return self.activate(Action::Adopt),
            KeyCode::Enter if self.tab == Tab::Checks => {
                return self.activate(self.checks_primary());
            }
            KeyCode::Enter if self.tab == Tab::Files => return self.activate(Action::Inspect),
            KeyCode::Down if self.tab == Tab::Files => self.move_file_selection(false),
            KeyCode::Up if self.tab == Tab::Files => self.move_file_selection(true),
            KeyCode::Down => {
                self.selected = self
                    .selected
                    .saturating_add(1)
                    .min(self.row_count().saturating_sub(1))
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('a') if self.tab == Tab::Overview => {
                return self.activate(Action::Apply);
            }
            KeyCode::Char('u')
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions
                    && self
                        .data
                        .as_ref()
                        .and_then(|d| d.generated_recovery.as_ref())
                        .is_some_and(Result::is_ok) =>
            {
                return Some(Task::ReviewGeneratedRecovery);
            }
            KeyCode::Char(letter @ ('a' | 'n'))
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions =>
            {
                let data = self.data.as_ref()?;
                return match letter {
                    'a' if data.generated_recovery.is_some() => {
                        Some(Task::ReviewGeneratedArchive(ArchiveKind::Update))
                    }
                    'n' if data.conversion_recovery.is_some() => {
                        Some(Task::ReviewGeneratedArchive(ArchiveKind::Conversion))
                    }
                    _ => None,
                };
            }
            KeyCode::Char('b') if self.tab == Tab::Recovery => {
                return self.activate(Action::Rollback);
            }
            KeyCode::Char('s') if self.tab == Tab::Recovery => {
                return self.activate(Action::Resume);
            }
            KeyCode::Char('x') if self.tab == Tab::Recovery => {
                return self.activate(Action::Abandon);
            }
            KeyCode::Char('l') if self.tab == Tab::Recovery => {
                return self.activate(Action::ResolveOperation);
            }
            KeyCode::Char('d')
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions
                    && self.write_warning =>
            {
                return self.activate(Action::DismissWarning);
            }
            _ => (),
        }
        self.clamp_file_selection();
        self.clamp_history_selection();
        None
    }
    fn scroll_details(&mut self, code: KeyCode) -> bool {
        let page = self.hits.page_rows();
        self.scroll_details_by(code, 1, page)
    }
    /// A local action or focused reader keeps its key before section navigation.
    fn context_owns_section_key(&self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('r') => {
                self.preview.is_none()
                    && self.navigation_block().is_none()
                    && matches!(&self.shell.overlay, Some(Overlay::Scripts(page))
                        if page.is_destination() && page.kind() == crate::tui::scripts::Kind::Declared)
            }
            KeyCode::Char('k') => {
                self.dialog_title().is_some()
                    || self.preview.is_some()
                    || self.batch_editor.as_ref().is_some_and(|editor| editor.open)
                    || (self.tab == Tab::Files && (self.content.focused || self.inventory.details))
            }
            _ => false,
        }
    }
    fn archive_confirmation_active(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|preview| preview.archive_confirmation.is_some())
    }
    pub(in crate::tui) fn key_text_entry(&self) -> bool {
        if self.draft_exit.is_some() {
            return false;
        }
        if self.archive_confirmation_active() {
            return true;
        }
        self.help.is_none()
            && self.more.is_none()
            && self.choice.is_none()
            && !self.is_busy()
            && self.error.is_none()
            && !self.result.visible
            && self.preview.as_ref().map_or_else(
                || self.text_entry(),
                |preview| {
                    !self.dry_run
                        && preview.diff.is_none()
                        && matches!(preview.pending, Pending::Resolve(..))
                },
            )
    }
    pub(in crate::tui) fn paste_resolution(&mut self, text: &str) -> bool {
        if self.dry_run || !self.key_text_entry() {
            return false;
        }
        let Some(Preview {
            pending: Pending::Resolve(review, input),
            ..
        }) = &mut self.preview
        else {
            return false;
        };
        if text.len() <= review.operation_id().len()
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            *input = text.to_owned();
        }
        true
    }
    fn archive_confirmation_key(&mut self, key: KeyEvent) -> Option<Task> {
        let preview = self.preview.as_mut()?;
        let entered = preview.archive_confirmation.as_mut()?;
        match key.code {
            KeyCode::Esc => {
                preview.archive_confirmation = None;
                self.hits.invalidate_review();
                self.status = "Back to the review.".into();
            }
            KeyCode::Enter if !self.dry_run => {
                if matches!(&preview.pending, Pending::GeneratedArchive(review) if *entered == review.operation_id)
                {
                    return self.approve_preview();
                }
                self.status = "The operation ID does not match the review.".into();
            }
            KeyCode::Backspace => {
                entered.pop();
            }
            KeyCode::Char(c)
                if c.is_ascii()
                    && !c.is_ascii_control()
                    && entered.len() < 40
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                entered.push(c)
            }
            _ => (),
        }
        None
    }

    pub(in crate::tui) fn paste_generated(&mut self, text: &str, width: u16, height: u16) {
        self.resize(width, height);
        if width < 48 || height < 14 {
            return;
        }
        if let Some(entered) = self
            .preview
            .as_mut()
            .and_then(|preview| preview.archive_confirmation.as_mut())
        {
            if text.len() + entered.len() <= 40
                && text.bytes().all(|b| b.is_ascii() && !b.is_ascii_control())
            {
                entered.push_str(text);
            }
            return;
        }
        if !self.form_has_focus() {
            return;
        }
        match self.form_page() {
            Some("generated file") => {
                self.shell.form_feedback = self.shell.generated.as_mut().and_then(|draft| {
                    draft
                        .paste(text)
                        .err()
                        .map(|error| (Form::Generated, error.to_string()))
                });
            }
            Some("template file") => {
                self.shell.form_feedback = self.shell.template_file.as_mut().and_then(|screen| {
                    screen
                        .paste(text)
                        .err()
                        .map(|error| (Form::TemplateFile, error.to_string()))
                });
            }
            Some("local inputs") => {
                self.shell.form_feedback = self.shell.local_inputs.as_mut().and_then(|panel| {
                    panel
                        .paste(text)
                        .err()
                        .map(|error| (Form::LocalInputs, error.to_string()))
                });
            }
            _ => (),
        }
    }
}
