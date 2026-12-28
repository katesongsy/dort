//! Navigation surface titles.
use super::{
    app::{App, Tab},
    shell::{Form, Overlay},
};

impl App {
    pub(super) fn dialog_title(&self) -> Option<&'static str> {
        if self.draft_exit.is_some() {
            return Some("Discard unsaved changes?");
        }
        if self.help.is_some() {
            return Some("Help");
        }
        if let Some(choice) = &self.choice {
            return Some(choice.title);
        }
        if let Some(menu) = &self.more {
            return Some(menu.title);
        }
        if matches!(self.shell.overlay, Some(Overlay::DraftAbout(_))) {
            return Some("About Dort");
        }
        if self.error.is_some() || self.is_busy() || self.result.visible || self.preview.is_some() {
            return None; // A retained choice is not the currently displayed surface.
        }
        match self.shell.overlay {
            Some(Overlay::Repositories { .. }) => Some("Choose repository"),
            Some(Overlay::Profiles(_)) => Some("Choose standalone profiles"),
            Some(Overlay::Versions { .. }) => Some("Pinned versions"),
            Some(Overlay::About) => Some("About Dort"),
            _ => None,
        }
    }
    pub(super) fn navigation_block(&self) -> Option<&'static str> {
        if self.is_busy() {
            Some("Wait for this action to finish. Quit takes effect afterward.")
        } else if self.error.is_some() || self.result.visible {
            Some("Choose Done before navigating.")
        } else if self.dialog_title().is_some() {
            Some("Dialog open: close or cancel it with Esc before navigating.")
        } else {
            None
        }
    }
    pub(super) fn page_title(&self) -> Option<&'static str> {
        if self.error.is_some() {
            return Some("Could not finish");
        }
        if self.is_busy() && !self.result.visible {
            return Some("In progress");
        }
        if self.result.visible {
            return Some(if self.result.export_review.is_some() {
                "Review private output export"
            } else if self.environment_record_open() {
                "Environment run"
            } else {
                "Results"
            });
        }
        if self.environment_review_open() {
            if let Some(review) = &self.preview
                && let super::actions::Pending::Environment(p) = &review.pending
                && p.has_script_review()
            {
                return Some(review.pending.review_title());
            }
            return Some(if self.tab == Tab::Overview {
                "Overview / Environment"
            } else {
                "Review environment"
            });
        }
        if let Some(review) = &self.preview {
            return Some(review.pending.review_title());
        }
        if let Some(editor) = self.batch_editor.as_ref().filter(|e| e.open) {
            return Some(if editor.details {
                "Files / Adoption details"
            } else if editor.item_form {
                "Files / Adopt / Edit item"
            } else {
                "Files / Adopt marked"
            });
        }
        match self.shell.overlay {
            Some(Overlay::Form(form)) => {
                if self.shell.form_details {
                    return Some("Draft details");
                }
                return Some(match form {
                    Form::Choose => "Session / Exact repository path",
                    Form::Incoming => "Git / Check incoming",
                    Form::Clone => "Session / Clone repository",
                    Form::Repair => "Manifest repair draft",
                    Form::Generated => "Files / Generated file draft",
                    Form::TemplateFile if self.form_page().is_some() => {
                        "Files / Template file draft"
                    }
                    Form::TemplateFile => "Files / Template source",
                    Form::LocalInputs => "Files / Local inputs",
                    Form::Configure => self
                        .shell
                        .configuration
                        .as_ref()
                        .map_or("Edit manifest", |draft| draft.kind.label()),
                    Form::Init => "Session / Create or attach repository",
                    Form::Adopt => "Files / Adoption details",
                    Form::Check => "Manifest / Standalone manifest",
                    Form::BackupCopy => "History / Copy saved copy",
                });
            }
            Some(Overlay::Ignored { .. }) => return Some("Files / Manage ignored paths"),
            Some(Overlay::Generated(_)) => return Some("Files / Generated file preview"),
            Some(Overlay::HostValues(_)) => return Some("Files / Host values"),
            Some(Overlay::Secrets(_)) => return Some("Files / Secrets"),
            Some(Overlay::Scripts(ref page)) => return Some(page.location()),
            _ => (),
        }
        if self.tab == Tab::Files && (self.inventory.details || self.content.focused) {
            return Some(match self.files_page {
                super::inventory::Page::Templates => "Files / Template source",
                _ if self.content.focused => "Files / Selected content",
                _ => "Files / File details",
            });
        }
        if self.tab == Tab::Recovery && self.history.region == super::workspace::Region::Details {
            match self.history.page {
                super::recovery::Page::History => return Some("History / Event details"),
                super::recovery::Page::Interruptions => {
                    return Some("Recovery / Operation details");
                }
                super::recovery::Page::Backups => (),
            }
        }
        if self.tab == Tab::Git && self.git_view.browsing_details() && !self.git_view.editing_root {
            return Some("Git / Details");
        }
        if self.tab == Tab::Overview && self.profiles.open {
            return Some("Overview / Profiles");
        }
        if self.tab == Tab::Tools {
            if let Some(title) = self.tools_view.declared.title() {
                return Some(title);
            }
            let t = &self.tools_view;
            return Some(if t.installed_open {
                "Tools / Installed packages"
            } else if t.declaration_open {
                match t.declaration.change {
                    None => "Tools / Add tool declaration",
                    Some(dort_core::tools::declaration::Change::Edit) => {
                        "Tools / Edit tool declaration"
                    }
                    Some(dort_core::tools::declaration::Change::Remove) => {
                        "Tools / Remove tool declaration"
                    }
                }
            } else if t.settings_open {
                if t.settings.count() == 3 {
                    "Tools / Settings / npm"
                } else {
                    "Tools / Settings / Homebrew"
                }
            } else if t.settings_hub {
                "Tools / Settings"
            } else if t.install_open {
                match t.installation.mode {
                    super::tools_install::Mode::Attempts => {
                        if t.installation.details {
                            "Tools / Install record"
                        } else {
                            "Tools / Installation history"
                        }
                    }
                    super::tools_install::Mode::CloseInputs => "Tools / Close record",
                    super::tools_install::Mode::LoadingClose
                    | super::tools_install::Mode::CloseReview => {
                        "Tools / Close installation record"
                    }
                }
            } else if t.declared_details {
                "Tools / Tool details"
            } else {
                "Tools / Declared tools"
            });
        }
        if self.tab == Tab::Git && self.git_view.editing_root {
            return Some(if self.git_view.root_metadata() {
                "Git / Draft details"
            } else {
                "Git / Choose inspection scope"
            });
        }
        None
    }
    /// Called only after choosing another destination. Retain drafts and
    /// historical metadata, discard one-use approvals.
    pub(super) fn leave_page_for_navigation(&mut self) {
        self.hits.invalidate_review();
        self.more = None;
        self.choice = None;
        self.preview = None;
        self.error = None;
        self.failure = None;
        self.result = Default::default();
        self.status = "".into();
        self.clear_template_form();
        self.shell.overlay = None;
        self.history.copy_draft = None;
        self.shell.return_to_adopt = false;
        self.profiles.open = false;
        self.tools_view.leave();
        self.git_view.leave_page();
        if let Some(editor) = &mut self.batch_editor {
            editor.open = false;
        }
        self.interaction_notice = None;
    }
}
