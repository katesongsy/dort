use super::{App, Form, Overlay, PathBuf, Pending, ResultNext, Task};
use crate::services::declared_tools;
use crate::tui::task_surfaces::{Activity, ResultMessage};
use dort_core::{environment, profiles};

impl App {
    pub(super) fn accept_versions(
        &mut self,
        page: dort_core::sync::Versions,
        append: bool,
    ) -> Option<Task> {
        if append && let Some(Overlay::Versions { report, .. }) = &mut self.shell.overlay {
            report.previous.extend(page.previous);
            report.active = page.active;
            report.next = page.next;
        } else {
            self.shell.overlay = Some(Overlay::Versions {
                report: page,
                selected: 0,
            });
        }
        None
    }

    pub(super) fn accept_cleanup(
        &mut self,
        outcome: dort_core::sync::CleanupOutcome,
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.shell.back();
        self.result.receipt = None;
        self.result.activity_failed = outcome.failure.is_some();
        self.result.set_message(outcome.human());
        self.result.activity = activity;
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

    pub(super) fn accept_incoming(
        &mut self,
        incoming: dort_core::sync::Incoming,
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.shell.back();
        match incoming {
            dort_core::sync::Incoming::Available { review } => self.accept_preview(Pending::Sync(
                crate::services::sync::Preview::Change(review),
            )),
            other => {
                let failed = matches!(other, dort_core::sync::Incoming::NeedsAttention { .. });
                self.result.receipt = None;
                self.result.activity_failed = failed;
                self.result.set_message(other.human());
                self.result.activity = activity;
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
        activity: Option<Activity>,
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
        let _ = self.accept_preview(Pending::Environment(preview));
        let operation = "Check environment";
        let mut activity = activity;
        if let Some(activity) = &mut activity {
            activity.operation = operation;
        }
        self.show_result(
            operation,
            activity,
            false,
            Some(vec![crate::tui::task_surfaces::ResultDetail::Note(
                "Environment check complete. Choose Done to review the refreshed plan.".into(),
            )]),
        );
        None
    }

    pub(super) fn accept_environment_record(
        &mut self,
        run: Option<dort_core::environment::Run>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.result.next = run
            .as_ref()
            .filter(|run| !run.abandoned() && !run.complete())
            .map(|_| ResultNext::RecoverRun);
        self.show_environment_result(run, activity, false);
        self.status = "Latest environment run for the selected repository.".into();
        None
    }

    pub(super) fn accept_environment_run(
        &mut self,
        run: dort_core::environment::Run,
        activity: Option<Activity>,
    ) -> Option<Task> {
        let abandoned = run.abandoned();
        let complete = run.complete();
        let awaiting = run.awaiting_script_review();
        if run.script_output().is_some()
            && let Some(summary) = self
                .data
                .as_mut()
                .and_then(|data| data.scripts_summary.as_mut())
        {
            // Foreground work owns the selected scope. A new attempt exists;
            // Overview must not present the old count as current.
            summary.last_attempts = None;
        }
        self.result.next = awaiting.then_some(ResultNext::RecoverRun);
        self.show_environment_result(Some(run), activity, !complete && !abandoned && !awaiting);
        self.status = if abandoned {
            "Environment run abandoned. Completed effects were kept.".into()
        } else if complete {
            "Environment completed.".into()
        } else if awaiting {
            "Scripts pending. Resume to review the next script.".into()
        } else {
            "Environment stopped. Open Environment run in History → 3 Interruptions to review it."
                .into()
        };
        self.tools_view.declared.invalidate();
        None
    }

    fn show_environment_result(
        &mut self,
        run: Option<environment::Run>,
        activity: Option<Activity>,
        failed: bool,
    ) {
        self.result.receipt = None;
        self.result.message = Some(run.map_or_else(
            || ResultMessage::Text("No environment run for this repository.".into()),
            ResultMessage::EnvironmentRun,
        ));
        self.result.activity = activity;
        self.result.activity_failed = failed;
        self.result.visible = true;
        self.details_scroll = 0;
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
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.shell.back();
        self.result.receipt = None;
        self.result.activity = activity;
        self.result.activity_failed = true;
        self.result.set_message(format!(
            "Clone kept at {repository:?}.\n\n{reason}\n\nChoose Done to open the manifest repair draft."
        ));
        self.result.next = Some(ResultNext::Repair(repository));
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = "Cloned. The manifest needs repair.".into();
        None
    }

    pub(super) fn accept_manifest_repaired(
        &mut self,
        backup: PathBuf,
        activity: Option<Activity>,
    ) -> Option<Task> {
        if let Some(draft) = self.shell.repair.take() {
            self.shell.init_draft = draft.repository().to_string_lossy().as_ref().into();
        }
        self.shell.back();
        self.result.receipt = None;
        self.result.activity = activity;
        self.result.activity_failed = false;
        self.result.set_message(format!(
            "Saved repaired manifest. The folder is still unregistered.\n\nPrivate backup: {backup:?}\n\nChoose Done to review attaching this folder."
        ));
        self.result.visible = true;
        self.details_scroll = 0;
        self.status = "Manifest repaired. Review attaching the repository next.".into();
        self.result.next = Some(ResultNext::Attach);
        None
    }
}
