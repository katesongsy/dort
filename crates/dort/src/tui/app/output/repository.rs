use super::{App, Form, Overlay, PathBuf, Pending, ResultNext, Task};
use crate::services::declared_tools;
use dort_core::{environment, profiles};

impl App {
    pub(super) fn accept_versions(&mut self, report: dort_core::sync::Versions) -> Option<Task> {
        self.shell.overlay = Some(Overlay::Versions {
            report,
            selected: 0,
        });
        None
    }

    pub(super) fn accept_cleanup(
        &mut self,
        outcome: dort_core::sync::CleanupOutcome,
    ) -> Option<Task> {
        self.shell.back();
        self.result.receipt = None;
        self.result.message = Some(outcome.human());
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = if outcome.failure.is_some() {
            "Cleanup stopped"
        } else {
            "Cleanup complete"
        }
        .into();
        None
    }

    pub(super) fn accept_incoming(&mut self, incoming: dort_core::sync::Incoming) -> Option<Task> {
        self.shell.back();
        match incoming {
            dort_core::sync::Incoming::Available { review } => self.accept_preview(Pending::Sync(
                crate::services::sync::Preview::Change(review),
            )),
            other => {
                self.result.message = Some(other.human());
                self.result.visible = true;
                self.details_scroll = 0;
                None
            }
        }
    }

    pub(super) fn accept_environment_checked(
        &mut self,
        preview: Box<environment::Preview>,
        checked: declared_tools::Checked,
    ) -> Option<Task> {
        let (root, active_profiles) = preview.scope();
        let scope = &checked.reconciliation.scope;
        let matches = self.data.as_ref().is_some_and(|data| {
            data.repository.as_deref() == Some(root)
                && declared_tools::manifest(root) == scope.manifest
                && active_profiles == &scope.active_profiles
                && profiles::active(&data.profile_rows) == scope.active_profiles
                && data
                    .tools_source
                    .as_ref()
                    .is_some_and(|source| source.same_manifest(&checked.source))
        });
        if matches {
            self.tools_view.declared.accept_checked(checked);
        } else {
            self.tools_view.declared.invalidate();
        }
        self.accept_preview(Pending::Environment(preview))
    }

    pub(super) fn accept_environment_record(
        &mut self,
        run: Option<dort_core::environment::Run>,
    ) -> Option<Task> {
        self.result.receipt = None;
        self.result.next = run
            .as_ref()
            .filter(|run| !run.abandoned() && !run.complete())
            .map(|_| ResultNext::RecoverRun);
        self.result.message = Some(run.map_or_else(
            || "No environment run for this repository.".into(),
            |run| run.human(),
        ));
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = "Latest environment run for the selected repository.".into();
        None
    }

    pub(super) fn accept_environment_run(
        &mut self,
        run: dort_core::environment::Run,
    ) -> Option<Task> {
        self.result.receipt = None;
        self.result.next = None;
        self.result.message = Some(run.human());
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = if run.abandoned() {
            "Environment run abandoned. Completed effects were kept.".into()
        } else if run.complete() {
            "Environment completed.".into()
        } else {
            "Environment stopped. Open Environment run in Recovery to review it.".into()
        };
        self.tools_view.declared.invalidate();
        None
    }

    pub(super) fn accept_repair_draft(
        &mut self,
        draft: dort_core::manifest_edit::RepairDraft,
    ) -> Option<Task> {
        self.shell.repair = Some(crate::tui::configuration::RepairEditor::new(draft));
        self.shell.overlay = Some(Overlay::Form(Form::Repair));
        self.form_focus = Some("manifest repair");
        self.status = "Edit the draft, then review the diff. Nothing has been saved.".into();
        None
    }

    pub(super) fn accept_clone_needs_repair(
        &mut self,
        repository: PathBuf,
        reason: String,
    ) -> Option<Task> {
        self.shell.back();
        self.result.receipt = None;
        self.result.message = Some(format!(
            "Clone kept at {repository:?}.\n\n{reason}\n\nChoose Done to open the manifest repair draft."
        ));
        self.result.next = Some(ResultNext::Repair(repository));
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = "Cloned. The manifest needs repair.".into();
        None
    }

    pub(super) fn accept_manifest_repaired(&mut self, backup: PathBuf) -> Option<Task> {
        if let Some(draft) = self.shell.repair.take() {
            self.shell.init_draft = draft.repository().display().to_string();
        }
        self.shell.back();
        self.result.receipt = None;
        self.result.message = Some(format!(
            "Saved repaired manifest. The folder is still unregistered.\n\nPrivate backup: {backup:?}\n\nChoose Done to review attaching this folder."
        ));
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = "Manifest repaired. Review attaching the repository next.".into();
        self.result.next = Some(ResultNext::Attach);
        None
    }
}
