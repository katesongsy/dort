use super::{App, RowClick, Tab};
use crate::tui::actions::Task;
use crate::tui::choice::ControlChoice;
use crate::tui::components::approval::Approval;
use crate::tui::input::Target;
use crate::tui::inventory::Page as FilesPage;
use crate::tui::shell::{Action, Form, Overlay};
use crate::tui::workspace::Region;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    pub(in crate::tui) fn mouse_at(
        &mut self,
        event: ratatui::crossterm::event::MouseEvent,
        width: u16,
        height: u16,
        now: std::time::Instant,
    ) -> Option<Task> {
        if self.help.is_some() {
            use ratatui::crossterm::event::MouseEventKind;
            self.resize(width, height);
            let code = match event.kind {
                MouseEventKind::ScrollDown => Some(KeyCode::Down),
                MouseEventKind::ScrollUp => Some(KeyCode::Up),
                MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left)
                    if self.hits.size() == (width, height)
                        && matches!(
                            self.hits.target(event.column, event.row),
                            Some(
                                crate::tui::input::Target::Back
                                    | crate::tui::input::Target::DismissDialog
                            )
                        ) =>
                {
                    Some(KeyCode::Esc)
                }
                _ => None,
            };
            return code
                .and_then(|code| self.key(KeyEvent::new(code, KeyModifiers::NONE), width, height));
        }
        use crate::tui::input::{Target, Wheel};
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        if self.hits.size() != (width, height) {
            self.resize(width, height);
            return None;
        }
        if width < 48 || height < 14 {
            self.resize(width, height);
            return None;
        }
        self.viewport = (width, height);
        let code = match event.kind {
            MouseEventKind::ScrollDown => Some(KeyCode::PageDown),
            MouseEventKind::ScrollUp => Some(KeyCode::PageUp),
            _ => None,
        };
        if let Some(code) = code {
            self.last_click = None;
            let wheel = self.hits.scroll(event.column, event.row)?;
            if let Some(workspace) = self.hits.workspace((width, height))
                && workspace.is_split()
            {
                match workspace.region_at(event.column, event.row) {
                    Some(region) if !self.text_entry() && !self.is_busy() => {
                        self.focus_workspace(workspace.scope, region);
                    }
                    None if matches!(wheel, Wheel::Details | Wheel::Tools) => return None,
                    _ => (),
                }
            }
            if matches!(wheel, Wheel::Choices) {
                let code = if code == KeyCode::PageDown {
                    KeyCode::Down
                } else {
                    KeyCode::Up
                };
                return self.key(KeyEvent::new(code, KeyModifiers::NONE), width, height);
            }
            if matches!(wheel, Wheel::Content) {
                self.content.scroll_by(code == KeyCode::PageUp, 2);
                return None;
            }
            if matches!(wheel, Wheel::GitPatch) {
                self.git_view.scroll_patch(code);
                return None;
            }
            if self.result.export_review.is_some()
                && matches!(wheel, Wheel::Details | Wheel::Preview)
            {
                return self.action_key(KeyEvent::new(code, KeyModifiers::NONE), width, height);
            }
            if matches!(wheel, Wheel::Details) {
                self.hits.clear();
                if self.tab == Tab::Git {
                    self.git_view.scroll_metadata_details(code);
                } else {
                    self.scroll_details_by(code, 1, 2);
                }
                return None;
            }
            if matches!(wheel, Wheel::Preview)
                && (self.preview.is_none()
                    || self.error.is_some()
                    || self.is_busy()
                    || self.result.visible)
            {
                self.hits.clear();
                self.scroll_details_by(code, 1, 2);
                return None;
            }
            if matches!(wheel, Wheel::SavedCopies) && !self.is_busy() {
                self.hits.clear();
                if self.history.page == crate::tui::recovery::Page::Backups {
                    let step = if code == KeyCode::PageUp {
                        KeyCode::Up
                    } else {
                        KeyCode::Down
                    };
                    self.backups_key(KeyEvent::new(step, KeyModifiers::NONE));
                } else {
                    self.move_saved_copy(code == KeyCode::PageUp);
                }
                return None;
            }
            if matches!(wheel, Wheel::Rows) && !self.is_busy() {
                self.hits.clear();
                let backwards = code == KeyCode::PageUp;
                match self.tab {
                    Tab::Files => self.move_file_selection(backwards),
                    Tab::Recovery => self.move_history_selection(backwards),
                    Tab::Git => self.git_view.move_metadata(backwards),
                    _ => (),
                }
                self.details_scroll = 0;
                return None;
            }
            if matches!(wheel, Wheel::Overlay) && self.wheel_overlay(code) {
                return None;
            }
            if matches!(wheel, Wheel::Tools) && self.wheel_tools(code) {
                return None;
            }
            return self.key(KeyEvent::new(code, KeyModifiers::NONE), width, height);
        }
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return None;
        }
        if matches!(
            self.hits.target(event.column, event.row),
            Some(Target::NavigationBlocked)
        ) {
            let reason = self
                .navigation_block()
                .unwrap_or("Close or cancel the dialog with Esc before navigating.");
            self.interaction_notice = Some(reason);
            self.status = reason.into();
            return None;
        }
        let target = self.hits.target(event.column, event.row)?;
        if let Some(workspace) = self.hits.workspace((width, height))
            && workspace.is_split()
            && !self.text_entry()
            && !self.is_busy()
            && let Some(region) = workspace.region_at(event.column, event.row)
        {
            self.focus_workspace(workspace.scope, region);
        }
        if matches!(target, Target::More) {
            let (_, hidden) = crate::tui::workbench::strip_actions(self, width);
            let mut actions = crate::tui::workbench::actions(self);
            self.hits.clear();
            actions.extend(hidden);
            self.open_more(actions);
            return None;
        }
        if self.tab == Tab::Files
            && matches!(
                target,
                Target::Row(_) | Target::TreeFold(_) | Target::TreeMark(_) | Target::Filter
            )
        {
            self.content.focused = false;
        }
        let previous = self.last_click.take();
        let row_click = matches!(target, Target::Row(_))
            && self.tab == Tab::Files
            && matches!(self.files_page, FilesPage::Managed | FilesPage::Discover)
            && !self.is_busy();
        // Row selection does not alter layout: retain render-owned hits for coalesced clicks.
        // Checkbox/chevron hits remain single-click controls, never double-click marks.
        if row_click {
            self.hits.retain_file_rows();
        } else {
            self.hits.clear();
        }
        if row_click && let Target::Row(index) = target {
            if previous.is_some_and(|click| {
                click.key == index
                    && click.page == self.files_page
                    && click.size == (width, height)
                    && click.row == event.row
                    && now.saturating_duration_since(click.at)
                        <= std::time::Duration::from_millis(400)
            }) && crate::tui::tree::position(self, index).is_some()
            {
                crate::tui::tree::select(self, index);
                crate::tui::tree::toggle(self);
                self.hits.clear();
                return None;
            }
            self.last_click = Some(RowClick {
                at: now,
                key: index,
                page: self.files_page,
                size: (width, height),
                row: event.row,
            });
        }
        self.activate_target(target, width, height)
    }
    fn wheel_tools(&mut self, code: KeyCode) -> bool {
        if self.tab != Tab::Tools {
            return false;
        }
        if self.tools_view.installed_open {
            let installed = &mut self.tools_view.installed;
            if installed.details
                && installed.preview.is_none()
                && installed.error.is_none()
                && !installed.searching
            {
                installed.wheel_scroll(code);
                return true;
            }
            return false;
        }
        if self.tools_view.install_open {
            let installation = &mut self.tools_view.installation;
            if installation.mode == crate::tui::tools_install::Mode::Attempts
                && installation.details
                && installation.close_preview.is_none()
            {
                installation.wheel_scroll(code);
                return true;
            }
            return false;
        }
        if self.tools_view.declared_details
            && self.tools_view.declared.check_preview.is_none()
            && self.tools_view.declared.install_preview.is_none()
        {
            self.scroll_details_by(code, 1, 6);
            return true;
        }
        false
    }
    fn wheel_overlay(&mut self, code: KeyCode) -> bool {
        use crate::tui::components::reader::ScrollKeys;
        if self.choice.as_ref().is_some_and(|choice| choice.details) {
            if let Some(choice) = &mut self.choice {
                choice.wheel_scroll(code);
            }
            return true;
        }
        if self.shell.form_details || self.shell.picker_details {
            ScrollKeys::new(1, 2).apply(&mut self.shell.scroll, code);
            return true;
        }
        match &mut self.shell.overlay {
            Some(Overlay::About) => {
                self.shell.scroll = match code {
                    KeyCode::PageDown => self.shell.scroll.saturating_add(1),
                    KeyCode::PageUp => self.shell.scroll.saturating_sub(1),
                    _ => self.shell.scroll,
                };
                true
            }
            Some(Overlay::Secrets(page)) => {
                page.wheel_scroll(code);
                true
            }
            Some(Overlay::Form(Form::Generated)) => {
                let Some(draft) = &mut self.shell.generated else {
                    return true;
                };
                if draft.template_focused() {
                    return false;
                }
                match code {
                    KeyCode::PageDown => draft.focus_at(draft.focus().saturating_add(5)),
                    KeyCode::PageUp => draft.focus_at(draft.focus().saturating_sub(5)),
                    _ => (),
                }
                true
            }
            Some(Overlay::Form(Form::Repair)) => {
                if let Some(editor) = &mut self.shell.repair {
                    match code {
                        KeyCode::PageDown => editor.focus_at(editor.focus.saturating_add(5)),
                        KeyCode::PageUp => editor.focus_at(editor.focus.saturating_sub(5)),
                        _ => (),
                    }
                }
                true
            }
            Some(Overlay::Form(Form::LocalInputs)) => {
                if let Some(panel) = &mut self.shell.local_inputs {
                    panel.wheel_scroll(code);
                }
                true
            }
            _ => false,
        }
    }
    pub(in crate::tui) fn activate_target(
        &mut self,
        target: Target,
        width: u16,
        height: u16,
    ) -> Option<Task> {
        if self.draft_exit.is_some() {
            return match target {
                Target::Key(key) => self.action_key(key, width, height),
                Target::Back | Target::DismissDialog => self.action_key(
                    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                    width,
                    height,
                ),
                _ => None,
            };
        }
        if self.is_busy()
            && !matches!(
                target,
                Target::NavigationBlocked | Target::Action(Action::Help)
            )
            && !matches!(target, Target::Key(key)
                if (key.code == KeyCode::Char('q') && key.modifiers.is_empty())
                    || (key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL
                        && self.script_cancel.is_some()))
        {
            return None;
        }
        if matches!(
            target,
            Target::FormControl(_, false)
                | Target::ToolDeclarationField(_)
                | Target::ToolsControl(_, false)
                | Target::BatchControl(_, false)
                | Target::ToolInstallControl(_, false)
        ) {
            self.form_focus = self.form_page();
        }
        match target {
            Target::Key(key) => self.action_key(key, width, height),
            Target::ChoiceRow(index) => {
                if let Some(choice) = &mut self.choice {
                    choice.click_row(index);
                } else if let Some(page) = self.scripts_page() {
                    page.row(index);
                } else {
                    self.select_secret_row(index);
                }
                None
            }
            Target::More => {
                let (_, hidden) = crate::tui::workbench::strip_actions(self, width);
                let mut actions = crate::tui::workbench::actions(self);
                actions.extend(hidden);
                self.open_more(actions);
                None
            }
            Target::MoreRow(index) => {
                if let Some(menu) = self.more.as_mut() {
                    menu.selected = index.min(menu.items.len().saturating_sub(1));
                }
                None
            }
            Target::Destination(tab) => self.go_place(crate::tui::navigation::section_place(tab)),
            Target::NavigationBlocked => {
                let reason = self
                    .navigation_block()
                    .unwrap_or("Close or cancel the dialog with Esc before navigating.");
                self.interaction_notice = Some(reason);
                self.status = reason.into();
                None
            }
            Target::LocalDestination(group, index) => {
                let (_, place) = *crate::tui::navigation::local_catalog(group).get(index)?;
                self.go_place(place)
            }
            Target::Done => self.action_key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                width,
                height,
            ),
            Target::Continue => self.action_key(Approval::event(), width, height),
            Target::DiscoverFocus(content) => {
                self.content.focused = content && self.content.available();
                self.inventory.details = false;
                None
            }
            Target::BatchDetails => self
                .batch_editor
                .as_mut()
                .filter(|e| e.open)?
                .key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
            Target::BatchEdit => {
                self.batch_editor.as_mut().filter(|e| e.open)?.edit_item();
                None
            }
            Target::BatchControl(index, activate) => {
                let editor = self.batch_editor.as_mut().filter(|e| e.open)?;
                if !activate {
                    let fields = crate::tui::shell::AdoptionDraft::FIELDS;
                    if editor.item_form {
                        editor.focused = editor.item * fields + index % fields;
                    } else if index < editor.drafts.len() * fields {
                        editor.item = index / fields;
                        editor.focused = editor.drafts.len() * fields;
                    }
                }
                if activate {
                    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                } else {
                    None
                }
            }
            Target::TreeFold(index) | Target::TreeMark(index) => {
                crate::tui::tree::select(self, index);
                if matches!(target, Target::TreeFold(_)) {
                    let close = crate::tui::tree::selected(self).is_some_and(|n| {
                        let folded = if self.discovering() {
                            &self.inventory.candidate_folded
                        } else {
                            &self.inventory.managed_folded
                        };
                        !folded.contains(&n.path)
                    });
                    crate::tui::tree::fold(self, close);
                } else {
                    crate::tui::tree::toggle(self);
                }
                self.details_scroll = 0;
                None
            }
            Target::Workspace(scope, region) => {
                if !self.text_entry() {
                    self.focus_workspace(scope, region);
                }
                None
            }
            Target::Action(action) => self.activate(action),
            Target::DismissDialog => {
                self.interaction_notice = None;
                if self.choice.take().is_some() || self.more.take().is_some() {
                    return None;
                }
                self.shell.picker_details = false;
                self.key(
                    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                    width,
                    height,
                )
            }
            Target::Back => self.key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                width,
                height,
            ),
            Target::SavedCopy(index) => {
                if self.tab == Tab::Recovery {
                    self.select_saved_copy(index);
                }
                None
            }
            Target::Row(index) => {
                if self.tab == Tab::Overview && self.profiles.open {
                    self.profiles.selected = index;
                } else if self.tab == Tab::Files && self.files_page == FilesPage::Templates {
                    self.templates.select(index);
                    self.inventory.details = false;
                } else if self.tab == Tab::Files
                    && crate::tui::tree::position(self, index).is_some()
                {
                    crate::tui::tree::select(self, index);
                    self.inventory.details = false;
                } else if self.tab == Tab::Recovery && self.visible_history_rows().contains(&index)
                {
                    self.focus_history(Region::Queue);
                    if self.selected != index {
                        self.history.copy_read = Default::default();
                        self.selected = index;
                    }
                } else if self.tab == Tab::Git {
                    self.git_view.select_metadata(index);
                }
                self.details_scroll = 0;
                None
            }
            Target::Filter => {
                if self.tab == Tab::Files {
                    self.inventory.details = false;
                    self.inventory.search_mut(self.files_page).editing = true;
                }
                if self.tab == Tab::Recovery {
                    self.edit_history_filter();
                }
                if self.tab == Tab::Git {
                    self.git_view.edit_filter();
                }
                if self.tab == Tab::Tools && self.tools_view.landing() {
                    self.tools_view.declared_details = false;
                    self.tools_view.declared.search.editing = true;
                }
                None
            }
            Target::ToolDeclarationField(index) => {
                if self.form_page() != Some("declaration")
                    || !self.tools_view.declaration.controls().contains(&index)
                {
                    return None;
                }
                self.tools_view.declaration.focus = index;
                self.open_control_choice(ControlChoice::Field);
                None
            }
            Target::ToolDeclarationReview => {
                if self.tab != Tab::Tools || !self.tools_view.declaration_open {
                    return None;
                }
                self.tools_view.declaration.prepare()
            }
            Target::ToolAttemptRow(index) => {
                if self.tab == Tab::Tools && self.tools_view.install_open {
                    self.tools_view.installation.selected = index;
                }
                None
            }
            Target::ToolInstallProvider => {
                if self.tab != Tab::Tools
                    || !self.tools_view.install_open
                    || self.tools_view.installation.mode
                        != crate::tui::tools_install::Mode::CloseInputs
                {
                    return None;
                }
                self.key(
                    KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE),
                    width,
                    height,
                )
            }
            Target::ToolInstallControl(index, activate) => {
                if self.tab != Tab::Tools || !self.tools_view.install_open {
                    return None;
                }
                if !activate {
                    let count = match self.tools_view.installation.mode {
                        crate::tui::tools_install::Mode::CloseInputs => {
                            self.tools_view.installation.close_field_count()
                        }
                        _ => 1,
                    };
                    self.tools_view.installation.focus = index.min(count - 1);
                }
                if activate {
                    self.key(
                        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                        width,
                        height,
                    )
                } else {
                    None
                }
            }
            Target::ToolsRow(index) => {
                if self.tools_view.installed_open {
                    self.tools_view.installed.selected = index;
                } else if self.tools_view.settings_hub {
                    self.tools_view.settings_selected = index.min(1);
                } else if self.tools_view.landing() {
                    self.tools_view.declared_selected = index;
                }
                None
            }
            Target::ToolsControl(index, activate) => {
                if self.tab != Tab::Tools || !self.tools_view.settings_open {
                    return None;
                }
                if !activate && self.tools_view.settings_open {
                    self.tools_view.settings.focus =
                        index.min(self.tools_view.settings.count() - 1);
                    self.form_focus = self.form_page();
                    self.open_control_choice(crate::tui::choice::ControlChoice::Field);
                }
                if activate {
                    self.key(
                        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                        width,
                        height,
                    )
                } else {
                    None
                }
            }
            Target::FormAction(command) => {
                if self.template_form().is_some() && !self.template_form_visible() {
                    return None;
                }
                self.shell
                    .form_action(command)
                    .and_then(|intent| self.intent(intent))
            }
            Target::FormControl(index, activate) => {
                if self.entering_script_input() {
                    if let Some(page) = self.scripts_page() {
                        page.focus(index);
                    }
                    self.open_script_picker();
                    return None;
                }
                if self.entering_secret_input() {
                    self.focus_secret_input(index);
                    return None;
                }
                if self.form_page().is_none() && !self.template_form_visible() {
                    return None;
                }
                match self.shell.overlay {
                    Some(Overlay::Form(Form::Adopt)) => {
                        self.shell.adoption.focused =
                            index.min(crate::tui::shell::AdoptionDraft::FIELDS - 1)
                    }
                    Some(Overlay::Form(Form::Check)) => self.shell.manifest_focused = 0,
                    Some(Overlay::Form(Form::Clone | Form::Incoming)) => {
                        self.shell.path_focused = index.min(1)
                    }
                    Some(Overlay::Form(Form::Repair)) => {
                        self.shell.repair.as_mut()?.focus_at(index)
                    }
                    Some(Overlay::Form(Form::LocalInputs)) => {
                        let panel = self.shell.local_inputs.as_mut()?;
                        if !panel.editing() {
                            panel.focus_at(index);
                        }
                    }
                    Some(Overlay::Form(Form::TemplateFile)) => {
                        self.shell.template_file.as_mut()?.focus_at(index);
                    }
                    Some(Overlay::Form(Form::Generated)) => {
                        let (on_content, toggled) = {
                            let draft = self.shell.generated.as_mut()?;
                            draft.focus_at(index);
                            (draft.on_content_row(), draft.toggle_declaration())
                        };
                        if toggled {
                            self.shell.form_feedback = None;
                        }
                        if on_content {
                            self.open_content_choice();
                        }
                    }
                    Some(Overlay::Form(Form::Configure)) => {
                        let draft = self.shell.configuration.as_mut()?;
                        let toggles = draft.is_default_row(index);
                        draft.focus_at(index);
                        if toggles {
                            draft.toggle_default();
                        }
                    }
                    Some(Overlay::Form(Form::Choose | Form::Init)) => self.shell.path_focused = 0,
                    Some(Overlay::Form(Form::BackupCopy)) => (),
                    _ => return None,
                }
                if !self.open_control_choice(ControlChoice::Field) && activate {
                    self.key(
                        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                        width,
                        height,
                    )
                } else {
                    None
                }
            }
            Target::PickerDetails => {
                if !matches!(
                    self.shell.overlay,
                    Some(
                        Overlay::Profiles(_)
                            | Overlay::Repositories { .. }
                            | Overlay::Versions { .. }
                    )
                ) {
                    return None;
                }
                self.key(
                    KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE),
                    width,
                    height,
                )
            }
            Target::Picker(index, activate) => {
                let mut key = KeyCode::Enter;
                let mut modifiers = KeyModifiers::NONE;
                match &mut self.shell.overlay {
                    Some(Overlay::Repositories { selected }) => {
                        let count = self.data.as_ref().map_or(0, |d| d.known_roots.len()) + 2;
                        if index >= count {
                            key = KeyCode::Char('n');
                            modifiers = KeyModifiers::CONTROL;
                        } else {
                            *selected = index;
                        }
                    }
                    Some(Overlay::Profiles(picker)) => {
                        let count = picker.report.choices.known.len();
                        if index < count {
                            picker.selected = index;
                            key = KeyCode::Char(' ');
                        }
                    }
                    Some(Overlay::Versions { report, selected })
                        if index < report.previous.len() =>
                    {
                        *selected = index;
                    }
                    Some(Overlay::Ignored { paths, selected }) if index < paths.len() => {
                        *selected = index
                    }
                    _ => return None,
                }
                self.shell.scroll = 0;
                if activate {
                    self.key(KeyEvent::new(key, modifiers), width, height)
                } else {
                    None
                }
            }
        }
    }
}
