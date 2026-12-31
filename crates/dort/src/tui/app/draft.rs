use super::{Action, App, Form, Overlay, Task};
use crate::tui::navigation::Place;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

#[derive(Clone, Copy)]
pub(in crate::tui) enum DraftExit {
    Back,
    Navigate(Place),
    InspectBlocker,
    Open(Action),
    Quit,
}

impl DraftExit {
    pub fn message(self) -> String {
        let destination = match self {
            Self::Back => return "Discard your changes and go back?".into(),
            Self::Quit => return "Discard your changes and quit Dort?".into(),
            Self::Navigate(Place::Manifest) => "Manifest",
            Self::Navigate(Place::History) => "History",
            Self::Navigate(Place::HistoryPage(_)) => "History",
            Self::InspectBlocker => "Interruptions",
            Self::Navigate(Place::Files(page)) => page.location(),
            Self::Navigate(Place::Destination(tab)) => Action::Destination(tab).label(),
            Self::Navigate(Place::Action(action)) | Self::Open(action) => action.label(),
        };
        format!("Discard your changes?\nDestination: {destination}")
    }
}

impl App {
    pub(in crate::tui) fn template_form(&self) -> Option<Form> {
        match self.shell.overlay {
            Some(Overlay::Form(
                form @ (Form::Generated | Form::LocalInputs | Form::TemplateFile),
            ))
            | Some(Overlay::DraftAbout(form)) => Some(form),
            _ => None,
        }
    }

    pub(super) fn template_form_visible(&self) -> bool {
        matches!(
            self.shell.overlay,
            Some(Overlay::Form(
                Form::Generated | Form::LocalInputs | Form::TemplateFile
            ))
        ) && self.dialog_title().is_none()
            && !self.is_busy()
            && self.error.is_none()
            && !self.result.visible
            && self.preview.is_none()
    }

    pub(in crate::tui) fn draft_continue_key(&self) -> &'static str {
        let focused = self.form_has_focus();
        let continues = match (&self.shell.overlay, &self.shell.generated) {
            (Some(Overlay::Form(Form::Generated)), Some(draft)) => draft.enter_continues(focused),
            (Some(Overlay::Form(Form::TemplateFile)), _) => {
                !focused
                    || !self
                        .shell
                        .template_file
                        .as_ref()
                        .and_then(|screen| screen.draft())
                        .is_some_and(|draft| draft.editing_content())
            }
            _ => true,
        };
        if continues { "Enter" } else { "Ctrl-S" }
    }

    pub(in crate::tui) fn defer_draft_exit(&mut self, exit: DraftExit) -> bool {
        if self.draft_exit.is_some() {
            return true;
        }
        let dirty = match self.template_form() {
            Some(Form::Generated) => self
                .shell
                .generated
                .as_ref()
                .is_some_and(|draft| draft.dirty()),
            Some(Form::TemplateFile) => self
                .shell
                .template_file
                .as_ref()
                .and_then(|screen| screen.draft())
                .is_some_and(|draft| draft.dirty()),
            Some(Form::LocalInputs) => self
                .shell
                .local_inputs
                .as_ref()
                .is_some_and(|panel| panel.dirty()),
            _ => false,
        } || match self.shell.overlay {
            Some(Overlay::Form(Form::Configure)) => self
                .shell
                .configuration
                .as_ref()
                .is_some_and(|draft| draft.dirty()),
            Some(Overlay::Form(Form::Repair)) => self
                .shell
                .repair
                .as_ref()
                .is_some_and(|draft| draft.dirty()),
            _ => false,
        };
        let dirty = dirty
            || matches!(&self.shell.overlay, Some(Overlay::Scripts(page))
                if if matches!(exit, DraftExit::Back) { page.dirty() } else { page.any_dirty() });
        let dirty = dirty
            || matches!(exit, DraftExit::Quit)
                && self.tab == super::Tab::Tools
                && (self.tools_view.declaration_open && self.tools_view.declaration.dirty()
                    || self.tools_view.settings_open && self.tools_view.settings.dirty());
        if dirty {
            self.draft_exit = Some(exit);
            self.hits.invalidate_review();
            self.hits.clear();
        }
        dirty
    }

    pub(in crate::tui) fn clear_template_form(&mut self) {
        if self.template_form().is_some() {
            self.shell.generated = None;
            self.shell.template_file = None;
            self.shell.local_inputs = None;
            self.shell.form_feedback = None;
            self.shell.open_template_editor = false;
            self.form_focus = None;
        }
    }

    pub(super) fn leave_template_form(&mut self) {
        if self.defer_draft_exit(DraftExit::Back) {
            return;
        }
        self.back_from_template_form();
    }

    fn back_from_template_form(&mut self) {
        self.shell.form_feedback = None;
        if self
            .shell
            .local_inputs
            .as_mut()
            .is_some_and(|panel| panel.back())
        {
            return;
        }
        self.clear_template_form();
        self.shell.back();
    }

    pub(super) fn confirm_draft_exit(&mut self, key: KeyEvent) -> Option<Task> {
        if !key.modifiers.is_empty() {
            return None;
        }
        let exit = match key.code {
            KeyCode::Enter | KeyCode::Esc => {
                self.draft_exit = None;
                return None;
            }
            KeyCode::Char('d') => self.draft_exit.take()?,
            _ => return None,
        };
        if matches!(
            self.shell.overlay,
            Some(Overlay::Form(Form::Configure | Form::Repair))
        ) {
            self.shell.configuration = None;
            self.shell.repair = None;
            self.form_focus = None;
        }
        if let Some(page) = self.scripts_page() {
            if matches!(exit, DraftExit::Back) {
                page.back_from_edit();
            } else {
                page.back();
            }
        }
        match exit {
            DraftExit::Back if self.scripts_page().is_some() => None,
            DraftExit::Back => {
                self.back_from_template_form();
                None
            }
            DraftExit::Navigate(place) => {
                self.clear_template_form();
                self.go_place(place)
            }
            DraftExit::InspectBlocker => {
                self.clear_template_form();
                self.open_blocking_operation()
            }
            DraftExit::Open(action) => {
                self.leave_page_for_navigation();
                self.activate(action)
            }
            DraftExit::Quit => {
                self.clear_template_form();
                self.request_quit();
                None
            }
        }
    }
}
