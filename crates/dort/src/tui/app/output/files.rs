use super::{App, Form, Overlay, Task};
use dort_core::template_files;

impl App {
    pub(super) fn accept_secrets(
        &mut self,
        mut page: Box<crate::tui::secrets::Page>,
    ) -> Option<Task> {
        if let Some(Overlay::Secrets(previous)) = &self.shell.overlay {
            page.restore_selection(previous);
        }
        self.preview = None;
        self.result = Default::default();
        self.details_scroll = 0;
        self.shell.overlay = Some(Overlay::Secrets(page));
        self.status = "".into();
        None
    }

    pub(super) fn accept_secret_saved(
        &mut self,
        result: dort_core::secrets::SecretResult,
        activity: Option<crate::tui::task_surfaces::Activity>,
    ) -> Option<Task> {
        if result.action != dort_core::secrets::SecretAction::Unchanged
            && matches!(
                result.operation,
                dort_core::secrets::SecretOperation::Edit
                    | dort_core::secrets::SecretOperation::Import
            )
            && let Some(Overlay::Secrets(page)) = &mut self.shell.overlay
        {
            page.mark_selected_saved();
        }
        self.result.receipt = None;
        self.result.activity_failed = !result.directory_synced;
        self.result
            .set_message(crate::services::secrets::receipt(&result));
        self.result.activity = activity;
        self.status = "".into();
        self.result.visible = true;
        None
    }

    pub(super) fn accept_local_inputs(
        &mut self,
        id: String,
        rows: Vec<dort_core::generated::local_inputs::Row>,
    ) -> Option<Task> {
        self.shell.local_inputs = Some(crate::tui::local_inputs::Panel::new(id, rows));
        self.shell.form_feedback = None;
        self.shell.overlay = Some(Overlay::Form(Form::LocalInputs));
        self.status = "".into();
        None
    }

    pub(super) fn accept_local_input_saved(
        &mut self,
        changed: bool,
        activity: Option<crate::tui::task_surfaces::Activity>,
    ) -> Option<Task> {
        self.draft_exit = None;
        self.shell.back();
        self.result.receipt = None;
        self.result.activity = activity;
        self.result.activity_failed = false;
        self.result.visible = true;
        self.details_scroll = 0;
        self.result.set_message(format!(
            "{}\nPreview the generated file to see its output.",
            if changed {
                "Local settings saved on this machine."
            } else {
                "Local input unchanged."
            },
        ));
        self.status = "".into();
        None
    }

    pub(super) fn accept_template_source(
        &mut self,
        source: template_files::Source,
    ) -> Option<Task> {
        self.shell.template_file = Some(crate::tui::templates::Screen::view(source));
        self.shell.overlay = Some(Overlay::Form(Form::TemplateFile));
        self.status = "".into();
        None
    }

    pub(super) fn accept_template_written(
        &mut self,
        outcome: template_files::Outcome,
        rows: Result<Vec<template_files::Row>, String>,
        activity: Option<crate::tui::task_surfaces::Activity>,
    ) -> Option<Task> {
        self.clear_template_form();
        self.shell.back();
        self.result.receipt = None;
        self.result.activity = activity;
        self.result.activity_failed =
            matches!(outcome, template_files::Outcome::NeedsAttention { .. });
        self.result.visible = true;
        self.details_scroll = 0;
        let mut text = crate::services::template_files::outcome(&outcome);
        match rows {
            Ok(rows) => self.templates.replace(rows),
            Err(error) => {
                self.templates.replace(Vec::new());
                text.push_str(&format!("\nCould not refresh template files: {error}\n"));
            }
        }
        self.result.set_message(text);
        self.status = match &outcome {
            dort_core::template_files::Outcome::NeedsAttention { .. } => {
                "Template change needs attention"
            }
            dort_core::template_files::Outcome::Deleted(_) => "Template file deleted",
            _ => "Template change finished",
        }
        .into();
        None
    }

    pub(super) fn accept_generated(
        &mut self,
        preview: dort_core::generated::Preview,
    ) -> Option<Task> {
        self.shell.overlay = Some(Overlay::Generated(Box::new(
            crate::tui::generated::Report::new(&preview),
        )));
        self.status = "".into();
        None
    }

    pub(super) fn accept_mapping_unchanged(&mut self) -> Option<Task> {
        if matches!(self.shell.overlay, Some(Overlay::Form(Form::Generated))) {
            self.shell.form_feedback = Some((
                Form::Generated,
                "No changes. Press Esc to return, or edit the template or its inputs.".into(),
            ));
        } else if let Some(draft) = &mut self.shell.configuration {
            draft.feedback = Some(("No changes to this mapping.".into(), false));
        }
        self.status = "".into();
        None
    }
}
