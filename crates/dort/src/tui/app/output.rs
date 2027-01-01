use super::*;
use crate::tui::{
    actions::{ApplyTakeoverSelection, Completion, Data, Diagnostics, Pending, Task},
    task_surfaces::{Activity, ResultDetail},
};
use dort_core::journal;
use std::path::PathBuf;

mod files;
mod repository;

impl App {
    fn show_result(
        &mut self,
        operation: &'static str,
        activity: Option<Activity>,
        failed: bool,
        details: Option<Vec<ResultDetail>>,
    ) {
        self.result.receipt = Some(crate::tui::task_surfaces::Receipt {
            operation,
            transaction_id: None,
            activity,
            failed,
            details,
        });
        self.result.message = None;
        self.script_cancel = None;
        self.result.activity = None;
        self.result.activity_failed = false;
        self.result.visible = true;
        self.details_scroll = 0;
    }

    fn backup_result(
        &mut self,
        history: crate::services::history::Snapshot,
        message: String,
        activity: Option<Activity>,
    ) {
        let selected = self.event_selection().map(|entry| entry.id.clone());
        self.data
            .get_or_insert_with(Default::default)
            .operation_history = Some(history);
        self.restore_history_selection(selected.as_deref());
        self.status = message.clone().into();
        self.result.receipt = None;
        self.result.set_message(message);
        self.result.activity = activity;
        self.result.activity_failed = false;
        self.result.visible = true;
    }

    fn update_script_summary(&mut self, page: &crate::tui::scripts::Page) {
        if let Some((root, summary)) = page.overview_summary()
            && let Some(data) = &mut self.data
            && data.repository.as_deref() == Some(root)
        {
            data.scripts_summary = Some(summary);
        }
    }

    pub(super) fn complete_foreground(&mut self, result: Result<Output, String>) -> Option<Task> {
        if let Ok(Output::ScriptOutputExported(export)) = result {
            // Export is a separate local write. Preserve the script receipt and
            // any Resume/Abandon action for the environment run.
            self.activity = None;
            self.work = if self.exit_requested() {
                WorkState::Quit
            } else {
                WorkState::Idle
            };
            self.hits.invalidate_review();
            self.result.export_review = None;
            self.result.visible = true;
            self.details_scroll = 0;
            match export {
                Ok(path) => {
                    self.result.exported = Some(path);
                    self.result.export_error = None;
                    self.status =
                        "Private script output saved. Remove it when no longer needed.".into();
                }
                Err(error) => {
                    self.result.export_error = Some(error);
                    self.status =
                        "Private output export failed. Original script result retained.".into();
                }
            }
            return None;
        }
        let (result, recovery) = match result {
            Ok(Output::RecoveryRequired(blocker)) => (Err(blocker.to_string()), Some(blocker)),
            other => (other, None),
        };
        let blocked = recovery.is_some();
        self.result.activity = None;
        self.result.activity_failed = false;
        self.result.export_review = None;
        self.result.exported = None;
        self.result.export_error = None;
        self.hits.invalidate_review();
        let writing = self.is_writing();
        let cancelled = self
            .script_cancel
            .take()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed));
        if cancelled {
            self.status = "".into();
        }
        let activity = self.activity.take();
        self.failed_write = (writing || blocked) && result.is_err();
        self.work = if self.exit_requested() || self.should_quit() {
            WorkState::Quit
        } else {
            WorkState::Idle
        };
        if !matches!(
            &result,
            Ok(Output::Data(_) | Output::Mappings(..) | Output::History { .. })
        ) {
            self.result.next = None;
        }
        let task = match result {
            Ok(Output::ScriptOutputExported(_)) => unreachable!(),
            Ok(Output::ToolsInstalledPreview(preview)) => {
                self.accept_tools_installed_preview(preview)
            }
            Ok(Output::ToolsInstalled(current)) => self.accept_tools_installed(current, activity),
            Ok(Output::ToolsCheckPreview(preview)) => self.accept_tools_check_preview(preview),
            Ok(Output::ToolsChecked(checked)) => self.accept_tools_checked(checked, activity),
            Ok(Output::ToolsMissingPreview(preview)) => self.accept_tools_missing_preview(preview),
            Ok(Output::ToolsMissingInstalled(installed)) => {
                self.accept_tools_missing_installed(installed, activity)
            }
            Err(error) => self.accept_failure(error, activity, recovery, writing),
            Ok(
                Output::DiscoverContent(_)
                | Output::DriftDiff(_)
                | Output::EventCopies(..)
                | Output::DiscoveryTree(_)
                | Output::GitPreview(_)
                | Output::TemplatePreview(..)
                | Output::DeclarationsUnchanged
                | Output::DeclarationsReloaded(..)
                | Output::RecoveryRequired(_),
            ) => unreachable!(),
            Ok(Output::Scripts(mut page)) => {
                if let Some(Overlay::Scripts(old)) = &self.shell.overlay {
                    page.restore(old);
                }
                self.update_script_summary(&page);
                self.preview = None;
                self.result = Default::default();
                self.shell.overlay = Some(Overlay::Scripts(page));
                self.status = "".into();
                None
            }
            Ok(Output::ScriptDeclarationDraft(sources, error, before)) => {
                if let Some(page) = self.scripts_page() {
                    page.open_declaration(sources, error, before);
                }
                None
            }
            Ok(Output::ScriptHistoryPage(history)) => {
                if let Some(page) = self.scripts_page() {
                    page.append_history(history);
                }
                self.status = "".into();
                None
            }
            Ok(Output::ScriptSource(source, edit)) => {
                if let Some(page) = self.scripts_page() {
                    page.source(*source, edit);
                }
                None
            }
            Ok(Output::ScriptFinished(mut page, text, failed, status)) => {
                if let Some(Overlay::Scripts(old)) = &self.shell.overlay {
                    page.restore(old);
                    page.restore_declaration_after_source(old, failed);
                }
                self.update_script_summary(&page);
                self.shell.overlay = Some(Overlay::Scripts(page));
                self.result.receipt = None;
                self.status = match status {
                    Some((dort_core::scripts::Status::Succeeded, _)) => "Script succeeded.".into(),
                    Some((status, _)) => {
                        format!("{}. Review effects in Scripts / History.", status.label()).into()
                    }
                    None if failed => "Finished with a problem. Review the result.".into(),
                    None => "Finished.".into(),
                };
                self.result.message = Some(
                    if matches!(
                        status,
                        Some((_, dort_core::scripts::ExecutionMode::Captured))
                    ) {
                        crate::tui::task_surfaces::ResultMessage::ScriptRun(text)
                    } else {
                        crate::tui::task_surfaces::ResultMessage::Text(text)
                    },
                );
                self.result.activity = activity;
                self.result.activity_failed = failed;
                self.result.visible = true;
                self.details_scroll = 0;
                None
            }
            Ok(Output::Secrets(page)) => self.accept_secrets(page),
            Ok(Output::SecretSaved(result)) => self.accept_secret_saved(result, activity),
            Ok(Output::SecretDeleted(page, backup)) => {
                self.accept_secrets(page);
                let mut receipt = "Secret deleted. Local file unchanged.".to_owned();
                if let Some(path) = backup {
                    receipt.push_str(&format!("\nEncrypted backup: {path:?}"));
                }
                self.result.set_message(receipt);
                self.result.activity = activity;
                self.result.activity_failed = false;
                self.result.visible = true;
                None
            }
            Ok(Output::LocalInputs(id, rows)) => self.accept_local_inputs(id, rows),
            Ok(Output::LocalInputSaved(changed)) => {
                self.accept_local_input_saved(changed, activity)
            }
            Ok(Output::TemplateList(rows)) => {
                self.templates.replace(rows);
                self.status = "".into();
                None
            }
            Ok(Output::DraftSources(rows)) => {
                self.open_source_choice(rows);
                self.status = "".into();
                None
            }
            Ok(Output::DraftSource(path, source)) => {
                let draft = self.shell.generated.as_mut()?;
                if draft.set_source_text(&path.display().to_string(), source.text().to_owned()) {
                    self.shell.form_feedback = None;
                }
                self.status = "".into();
                None
            }
            Ok(Output::TemplateSource(source)) => self.accept_template_source(*source),
            Ok(Output::TemplateWritten(outcome, rows)) => {
                self.accept_template_written(outcome, rows, activity)
            }
            Ok(Output::Generated(preview)) => self.accept_generated(*preview),
            Ok(Output::ComposeFinished(outcome)) => self.accept_compose(*outcome, activity),
            Ok(Output::GeneratedDeployed(result)) => {
                self.accept_generated_deployment(result, activity)
            }
            Ok(Output::GeneratedUpdated(outcome)) => {
                self.accept_generated_update(outcome, activity)
            }
            Ok(Output::ConversionDone(outcome)) => self.accept_conversion(outcome, activity),
            Ok(Output::GeneratedArchived(kind, archive)) => {
                let data = self.data.get_or_insert_with(Default::default);
                match kind {
                    dort_core::generated::ArchiveKind::Update => data.generated_recovery = None,
                    dort_core::generated::ArchiveKind::Conversion => {
                        data.conversion_recovery = None
                    }
                }
                self.result.receipt = None;
                self.result.activity = activity;
                self.result.set_message(format!(
                    "Current files kept. Record archived at {archive:?}."
                ));
                self.result.visible = true;
                self.failure = None;
                self.details_scroll = 0;
                self.status = "Generated record archived.".into();
                None
            }
            Ok(Output::GeneratedDeleted(removal, backup)) => {
                self.accept_generated_delete(removal, backup, activity)
            }
            Ok(Output::Backups(catalog)) => {
                self.history.backups.catalog = Some(catalog);
                self.history.backups.clamp_selection();
                self.status = "".into();
                None
            }
            Ok(Output::OlderBackups(page)) => {
                if let Some(catalog) = &mut self.history.backups.catalog {
                    catalog.rows.extend(page.rows);
                    catalog.skipped = page.skipped;
                    catalog.stale |= page.stale;
                    catalog.next = page.next;
                    self.history.backups.clamp_selection();
                    self.status = "Older saved copies loaded.".into();
                }
                None
            }
            Ok(Output::OlderHistory(page)) => {
                if page.events_unavailable || page.legacy_unavailable {
                    self.status = "Older history could not be read.".into();
                } else if let Some(history) = if self.history.event_query.is_some() {
                    self.history.search_results.as_mut()
                } else {
                    self.data
                        .as_mut()
                        .and_then(|data| data.operation_history.as_mut())
                } {
                    history.entries.extend(page.entries);
                    history.skipped = page.skipped;
                    history.next = page.next;
                    self.status = "Older history loaded.".into();
                }
                None
            }
            Ok(Output::OperationHistory(history)) => {
                let selected = self.event_selection().map(|entry| entry.id.clone());
                let incomplete = history.events_unavailable || history.legacy_unavailable;
                if self.history.event_query.is_some() {
                    self.history.search_results = Some(*history);
                } else {
                    self.data
                        .get_or_insert_with(Default::default)
                        .operation_history = Some(*history);
                }
                self.restore_history_selection(selected.as_deref());
                self.status = if incomplete {
                    "Some history could not be read."
                } else {
                    "History refreshed."
                }
                .into();
                None
            }
            Ok(Output::BackupCopied(path, history)) => {
                self.history.copy_draft = None;
                self.shell.overlay = None;
                self.shell.backup_path = Default::default();
                self.form_focus = None;
                self.backup_result(
                    *history,
                    format!("Private copy created at {}", path.display()),
                    activity,
                );
                None
            }
            Ok(Output::BackupRestored(restored, history, catalog)) => {
                if let Some(catalog) = catalog
                    && self.history.backups.query.is_none()
                {
                    let selected = self
                        .backup_selection()
                        .map(dort_core::backups::Backup::reference);
                    let backups = &mut self.history.backups;
                    if let Some(index) = selected.and_then(|reference| {
                        catalog
                            .rows
                            .iter()
                            .position(|row| row.reference() == reference)
                    }) {
                        backups.selected = index;
                    }
                    backups.catalog = Some(catalog);
                    backups.clamp_selection();
                }
                self.backup_result(
                    *history,
                    format!(
                        "Restored {}. Previous contents saved at {}",
                        restored.target.display(),
                        restored.saved_current.display()
                    ),
                    activity,
                );
                None
            }
            Ok(Output::History {
                operation_history,
                rows,
                environments,
                error,
                generated_recovery,
                conversion_recovery,
            }) => {
                let selected_event = self.event_selection().map(|entry| entry.id.clone());
                let data = self.data.get_or_insert_with(Default::default);
                if operation_history.is_some() {
                    data.operation_history = operation_history;
                }
                data.environments = environments;
                let task =
                    self.accept_history(rows, error, generated_recovery, conversion_recovery);
                self.restore_history_selection(selected_event.as_deref());
                task
            }
            Ok(Output::Diagnostics(report)) => self.accept_diagnostics(report),
            Ok(Output::HostValues(values)) => self.accept_host_values(values),
            Ok(Output::ToolAttempts(result, append)) => self.accept_tool_attempts(result, append),
            Ok(Output::ToolClosePreview(preview)) => self.accept_tool_close_preview(preview),
            Ok(Output::ToolClosed(result)) => self.accept_tool_closed(result, activity),
            Ok(Output::ToolsSettingsOverview(editors)) => {
                if self.tab == Tab::Tools
                    && !self.should_quit()
                    && self
                        .data
                        .as_ref()
                        .and_then(|d| d.repository.as_ref())
                        .is_some_and(|root| {
                            editors
                                .iter()
                                .all(|editor| editor.manifest == root.join("dort.toml"))
                        })
                {
                    self.tools_view.settings_overview_ready(editors);
                }
                None
            }
            Ok(Output::ToolsSettingsDetected(editor)) => {
                self.accept_tools_settings_detected(editor)
            }
            Ok(Output::ToolsNpmPrefixDiscovered {
                manifest,
                node,
                cli,
                prefix,
            }) => {
                let settings = &mut self.tools_view.settings;
                if self.tab == Tab::Tools
                    && self.tools_view.settings_open
                    && settings
                        .editor
                        .as_ref()
                        .is_some_and(|e| e.manifest == manifest)
                    && settings.npm_paths().is_some_and(|(node_path, cli_path)| {
                        crate::services::expand_home(std::path::Path::new(node_path), &self.home)
                            == node
                            && crate::services::expand_home(
                                std::path::Path::new(cli_path),
                                &self.home,
                            ) == cli
                    })
                {
                    settings.choose_npm_location(Some(&prefix));
                    self.status =
                        "Native install location found. Review settings before saving.".into();
                }
                None
            }
            Ok(Output::ToolsSettingsSaved {
                preview_only,
                request,
            }) => self.accept_tools_settings_saved(preview_only, request, activity),
            Ok(Output::ToolSettingsRejected(text)) => {
                self.tools_view.settings.error = Some(text);
                self.status = "".into();
                None
            }
            Ok(Output::Git(report)) => self.accept_git(report),
            Ok(Output::Versions(report, append)) => self.accept_versions(report, append),
            Ok(Output::Cleanup(outcome)) => self.accept_cleanup(outcome, activity),
            Ok(Output::Incoming(incoming)) => self.accept_incoming(incoming, activity),
            Ok(Output::Data(data)) => self.accept_data(data),
            Ok(Output::Mappings(mut data, unchanged)) => {
                let Some(previous) = self
                    .data
                    .as_mut()
                    .filter(|old| old.repository == data.repository)
                else {
                    return Some(Task::Refresh);
                };
                data.reuse_unchanged(previous, &unchanged);
                self.accept_data(data)
            }
            Ok(Output::Checked { report, standalone }) => self.accept_checked(report, standalone),
            Ok(Output::Profiles {
                report,
                requested,
                apply,
            }) => self.accept_profiles(report, requested, apply),
            Ok(Output::Discovery(discovery)) => self.accept_discovery(discovery),
            Ok(Output::Selected(repository, data)) => self.accept_selected(repository, data),
            Ok(Output::IgnoredPaths(paths)) => self.accept_ignored_paths(paths),
            Ok(Output::Preview(Pending::ToolDeclaration(_)))
                if self.tab != Tab::Tools
                    || !self.tools_view.declaration_open
                    || self.should_quit() =>
            {
                None
            }
            Ok(Output::Preview(pending)) => self.accept_preview(pending, None),
            Ok(Output::ApplyReview(pending, takeover)) => {
                self.accept_preview(pending, Some(takeover))
            }
            Ok(Output::ApplyTakeoverUnavailable(error)) => {
                if let Some(preview) = &mut self.preview {
                    preview.takeover = None;
                }
                self.status = "Takeover review unavailable.".into();
                self.error = Some(format!("{error}\nEsc returns to the Apply review."));
                None
            }
            Ok(Output::MappingUnchanged) => self.accept_mapping_unchanged(),
            Ok(Output::InputRejected) => {
                self.status = "".into();
                None
            }
            Ok(Output::EnvironmentChecked { preview, checked }) => {
                self.accept_environment_checked(preview, checked, activity)
            }
            Ok(Output::EnvironmentRecord(run)) => self.accept_environment_record(run, activity),
            Ok(Output::EnvironmentRun(run)) => self.accept_environment_run(run, activity),
            Ok(Output::RepairDraft(draft)) => self.accept_repair_draft(*draft),
            Ok(Output::CloneNeedsRepair { repository, reason }) => {
                self.accept_clone_needs_repair(repository, reason, activity)
            }
            Ok(Output::ManifestRepaired(backup)) => self.accept_manifest_repaired(backup, activity),
            Ok(Output::LocalConfigReset(saved)) => {
                self.result.set_message(format!(
                    "Local configuration reset.\n\nOriginal saved at {}\n\nAttach your existing repositories again to continue.",
                    crate::services::presentation::inline(&saved.display().to_string()),
                ));
                self.result.receipt = None;
                self.result.next = None;
                self.result.activity = activity;
                self.result.activity_failed = false;
                self.result.visible = true;
                self.details_scroll = 0;
                self.status = "Completed. Local configuration reset.".into();
                Some(Task::Refresh)
            }
            Ok(Output::Completed(completion)) => self.accept_completed(completion, activity),
        };
        if task.is_none() {
            self.hits.clear();
        }
        task
    }

    fn accept_failure(
        &mut self,
        error: String,
        activity: Option<Activity>,
        recovery: Option<Box<journal::WriteBlocker>>,
        writing: bool,
    ) -> Option<Task> {
        let blocked = recovery.is_some();
        if self.tools_view.install_open
            && matches!(
                self.tools_view.installation.mode,
                crate::tui::tools_install::Mode::LoadingClose
            )
        {
            self.tools_view.installation.preparation_failed(&error);
        }
        if writing || self.return_to_discover || self.rediscovering_after_adoption {
            self.invalidate_discovery();
        }
        self.return_to_discover = false;
        self.rediscovering_after_adoption = false;
        self.failure = Some(crate::tui::task_surfaces::Failure {
            cause: error.clone(),
            activity,
            recovery,
        });
        self.write_warning |= writing && !blocked;
        self.result.visible = false;
        self.git_view.failed();
        self.details_scroll = 0;
        self.status = if blocked {
            error.clone().into()
        } else if writing {
            format!(
                "Error: {error}\nA failed write may leave partial effects. Inspect Recovery; nothing is automatically undone."
            ).into()
        } else {
            format!("Not completed: {error}\nEsc returns to the previous screen.").into()
        };
        self.preview = None;
        self.error = Some(self.status.to_string());
        None
    }

    pub(super) fn accept_tools_installed_preview(
        &mut self,
        preview: crate::services::installed_tools::Preview,
    ) -> Option<Task> {
        if self.tab == Tab::Tools
            && self.tools_view.installed_open
            && self.tools_view.installed.waiting
            && !self.should_quit()
        {
            self.tools_view.installed.waiting = false;
            self.tools_view.installed.reader = ReviewScroll::default();
            self.tools_view.installed.preview = Some(preview);
        }

        None
    }

    pub(super) fn accept_tools_installed(
        &mut self,
        current: crate::services::installed_tools::Current,
        activity: Option<Activity>,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.installed_open && !self.should_quit() {
            self.tools_view.installed.completed(current);
            let operation = activity
                .as_ref()
                .map_or("Inspect installed packages", |a| a.operation);
            self.status = "Installed packages read.".into();
            self.show_result(operation, activity, false, None);
        }

        None
    }

    pub(super) fn accept_tools_check_preview(
        &mut self,
        preview: crate::services::declared_tools::CheckPreview,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.declared.check_waiting {
            self.tools_view.declared.check_waiting = false;
            self.tools_view.declared.reader = ReviewScroll::default();
            self.tools_view.declared.check_preview = Some(preview);
            self.details_scroll = 0;
        }

        None
    }

    pub(super) fn accept_tools_checked(
        &mut self,
        checked: crate::services::declared_tools::Checked,
        activity: Option<Activity>,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.landing() {
            let operation = activity
                .as_ref()
                .map_or("Check declared tools", |a| a.operation);
            self.tools_view.declared.accept_checked(checked);
            self.status =
                "Declared tools checked. Select a tool for details, or Install missing.".into();
            self.show_result(operation, activity, false, None);
        }

        None
    }

    pub(super) fn accept_tools_missing_preview(
        &mut self,
        preview: crate::services::declared_tools::InstallPreview,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.declared.install_waiting {
            self.tools_view.declared.install_waiting = false;
            self.tools_view.declared.reader = ReviewScroll::default();
            self.tools_view.declared.install_preview = Some(preview);
            self.details_scroll = 0;
        }

        None
    }

    pub(super) fn accept_tools_missing_installed(
        &mut self,
        installed: crate::services::declared_tools::Installed,
        activity: Option<Activity>,
    ) -> Option<Task> {
        let failed = !installed.succeeded();
        let details = install_details(&installed);
        let operation = activity
            .as_ref()
            .map_or("Install missing tools", |a| a.operation);
        self.write_warning |= failed && installed.possible_partial_effects();
        self.status = if failed {
            "Stopped. Earlier installs may remain. No rollback."
        } else {
            "Reviewed installations finished. Check installed again before another install."
        }
        .into();
        self.tools_view.declared.installed = Some(installed);
        self.tools_view.declared.stale = true;
        self.details_scroll = 0;
        self.show_result(operation, activity, failed, Some(details));

        None
    }

    fn restore_history_selection(&mut self, id: Option<&str>) {
        if self.tab == Tab::Recovery && self.history.page == crate::tui::recovery::Page::History {
            let position = self
                .operation_history()
                .and_then(|history| {
                    history
                        .entries
                        .iter()
                        .position(|entry| id == Some(entry.id.as_str()))
                })
                .filter(|index| self.visible_history_rows().contains(index));
            if position.is_none() {
                self.history.copy_read = Default::default();
                self.focus_history(crate::tui::workspace::Region::Queue);
            }
            self.selected = position
                .or_else(|| self.visible_history_rows().first().copied())
                .unwrap_or(0);
        }
    }

    pub(super) fn accept_history(
        &mut self,
        rows: Vec<journal::Diagnosis>,
        error: Option<String>,
        generated_recovery: super::super::actions::GeneratedRecovery,
        conversion_recovery: super::super::actions::ConversionRecovery,
    ) -> Option<Task> {
        let target = self.history.interruption_target.take();
        let opening_blocker = target.is_some();
        let identity = target.or_else(|| {
            let row = self.data.as_ref()?.history.get(self.selected)?;
            Some(dort_core::history::JournalRef {
                repository_id: row.repository_id.clone(),
                transaction_id: row.transaction_id.clone(),
            })
        });
        let data = self.data.get_or_insert_with(Default::default);
        data.history = rows;
        data.history_error = error;
        data.generated_recovery = generated_recovery;
        data.conversion_recovery = conversion_recovery;
        let position = identity.as_ref().and_then(|key| {
            data.history.iter().position(|row| {
                row.repository_id == key.repository_id
                    && row.transaction_id == key.transaction_id
                    && (!opening_blocker || row.blocks_writes())
            })
        });
        let unavailable = data.history_error.is_some();
        self.status = if unavailable {
            "Recovery unavailable. Write status unknown. Press F5 to refresh."
        } else if opening_blocker && position.is_none() {
            "That operation no longer appears in Interruptions."
        } else if identity.is_some() && position.is_none() {
            "Operation gone. Showing the nearest row."
        } else if self.history.page == crate::tui::recovery::Page::History {
            "History refreshed."
        } else {
            "Recovery refreshed. Previews recheck files."
        }
        .into();
        let fallback = if opening_blocker { 0 } else { self.selected };
        self.selected = position
            .unwrap_or(fallback)
            .min(data.history.len().saturating_sub(1));
        self.clamp_history_selection();
        if opening_blocker && !unavailable && position.is_some() {
            self.focus_history(crate::tui::workspace::Region::Details);
        }

        None
    }

    pub(super) fn accept_diagnostics(&mut self, report: Diagnostics) -> Option<Task> {
        self.diagnostics = Some(report);
        self.showing_diagnostics = true;
        self.tab = Tab::Checks;
        self.shell.overlay = None;
        self.details_scroll = 0;
        self.result.visible = false;
        self.status = "Diagnostics loaded. Unavailable items show why.".into();

        None
    }

    pub(super) fn accept_host_values(
        &mut self,
        values: Vec<dort_core::generated::HostValue>,
    ) -> Option<Task> {
        self.shell.overlay = Some(crate::tui::shell::Overlay::HostValues(Box::new(
            crate::tui::host_values::Page::new(&values),
        )));
        self.status = if self.files_page == crate::tui::inventory::Page::Templates {
            "Host values loaded. Esc returns to Templates."
        } else {
            "Host values loaded. Esc returns to Generated."
        }
        .into();

        None
    }

    pub(super) fn accept_tool_attempts(
        &mut self,
        result: std::result::Result<dort_core::tools::install::AttemptPage, String>,
        append: bool,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.install_open && !self.should_quit() {
            self.status = match &result {
                Err(error) => error.clone().into(),
                Ok(_) if append => "Older install records loaded.".into(),
                Ok(_) => "Install records loaded.".into(),
            };
            self.tools_view.installation.attempts_ready(result, append);
        }

        None
    }

    pub(super) fn accept_tool_close_preview(
        &mut self,
        preview: Box<dort_core::tools::install::ClosePreview>,
    ) -> Option<Task> {
        if self.tab == Tab::Tools
            && self.tools_view.install_open
            && !self.should_quit()
            && self.tools_view.installation.mode == crate::tui::tools_install::Mode::LoadingClose
        {
            self.tools_view.installation.close_reviewed(*preview);
            self.status = "Review the fresh check and record close. Approval applies once.".into();
        }

        None
    }

    pub(super) fn accept_tool_closed(
        &mut self,
        result: std::result::Result<dort_core::tools::install::Attempt, String>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        let failed = result.is_err();
        self.tools_view.installation.closed(result);
        self.status =
            "Record checked. Closing does not retry, repair or roll back an install.".into();
        let operation = activity
            .as_ref()
            .map_or("Check package manager and close an unchanged record", |a| {
                a.operation
            });
        self.show_result(operation, activity, failed, None);

        None
    }

    pub(super) fn accept_tools_settings_detected(
        &mut self,
        editor: crate::services::inspection_defaults::SettingsEditor,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && !self.should_quit() {
            self.tools_view.settings_ready(editor);
        }

        None
    }

    pub(super) fn accept_tools_settings_saved(
        &mut self,
        preview_only: bool,
        request: crate::services::tools::Request,
        activity: Option<Activity>,
    ) -> Option<Task> {
        if self.tab == Tab::Tools && self.tools_view.settings_open && !self.should_quit() {
            let summary = if preview_only {
                "Paths validated. Dry run did not save settings."
            } else {
                self.tools_view.settings_saved(request);
                "Host settings saved. Run Check installed."
            };
            self.status = summary.into();
            let operation = activity
                .as_ref()
                .map_or("Save host-local tool settings (no execution)", |a| {
                    a.operation
                });
            self.show_result(operation, activity, false, None);
        }
        None
    }

    pub(super) fn accept_git(&mut self, report: dort_core::git::Status) -> Option<Task> {
        self.git_view.accept(report);
        self.sync_git_preview();
        self.status = "Git summary read.".into();
        None
    }
    pub(in crate::tui) fn accept_declaration_reload(
        &mut self,
        previous: &crate::tui::actions::DeclarationSources,
        data: Data,
    ) -> bool {
        if !self.can_reload_declarations()
            || !self
                .data
                .as_ref()
                .is_some_and(|current| current.declaration_sources.as_ref() == Some(previous))
        {
            return false;
        }
        if self
            .data
            .as_ref()
            .and_then(|current| current.repository.as_ref())
            != data.repository.as_ref()
        {
            self.reset_repository_scope();
            self.data = None;
            self.selected = 0;
            self.candidate_selected = 0;
        }
        self.install_data(data);
        self.hits.clear();
        self.last_click = None;
        self.status = "Reloaded after a change on disk.".into();
        true
    }

    fn install_data(&mut self, data: Data) {
        if self
            .tools_view
            .declared
            .checked
            .as_ref()
            .is_some_and(|c| data.tools_source.as_ref() != Some(&c.source))
        {
            self.tools_view.declared.invalidate();
        }
        if self.discovery.as_ref().is_some_and(|report| {
            report.repository != data.repository
                || self
                    .data
                    .as_ref()
                    .is_some_and(|old| old.known_roots != data.known_roots)
                || data
                    .overview
                    .as_ref()
                    .is_some_and(|overview| overview.configuration_error.is_some())
        }) {
            self.invalidate_discovery();
        }
        self.replace_data(data);
    }

    pub(super) fn accept_data(&mut self, data: Data) -> Option<Task> {
        self.tools_view
            .installed
            .invalidate_bound_npm(data.repository.as_deref(), false);
        self.install_data(data);
        // Adoption must refresh managed/history observations as well as
        // Discover, so immediately opening Recovery sees the new receipt.
        if self.rediscovering_after_adoption && !self.should_quit() {
            return Some(Task::Discover);
        }
        // Preserve execution errors/completion until the next explicit action.
        if self.status == "Reading..." {
            self.status = "Read-only data loaded.".into();
        } else if self.status.starts_with("Completed.") {
            self.status = "Completed. Refreshed.".into();
        }

        None
    }

    pub(super) fn accept_checked(
        &mut self,
        report: Box<crate::services::CheckReport>,
        standalone: bool,
    ) -> Option<Task> {
        self.check = Some((report, standalone));
        self.showing_diagnostics = false;
        self.tab = Tab::Checks;
        self.shell.overlay = None;
        self.details_scroll = 0;
        self.result.receipt = None;
        self.result.message = None;
        self.result.visible = false;
        self.status = "Manifest check complete.".into();

        None
    }

    pub(super) fn accept_profiles(
        &mut self,
        report: Box<crate::services::CheckReport>,
        requested: Vec<String>,
        apply: bool,
    ) -> Option<Task> {
        self.preview = None;
        if apply {
            self.shell.check_profiles = requested;
            self.check = Some((report, true));
            self.shell.overlay = Some(Overlay::Form(Form::Check));
            self.status = "Standalone profile additions validated; configuration unchanged.".into();
        } else {
            self.shell.scroll = 0;
            self.shell.overlay = Some(Overlay::Profiles(Box::new(ProfilePicker {
                problem: None,
                report,
                requested,
                selected: 0,
            })));
        }

        None
    }

    pub(super) fn accept_discovery(
        &mut self,
        discovery: crate::services::Discovery,
    ) -> Option<Task> {
        let old_path = self
            .discovery
            .as_ref()
            .and_then(|d| d.report.candidates.get(self.candidate_selected))
            .map(|c| &c.entry.path);
        let position = old_path.and_then(|path| {
            discovery
                .report
                .candidates
                .iter()
                .position(|c| &c.entry.path == path)
        });
        if old_path.is_some() && position.is_none() {
            self.status = "Candidate disappeared. Showing nearest row.".into();
        } else {
            self.status = "Discovery loaded; review before adoption.".into();
        }
        self.candidate_selected = position
            .unwrap_or(self.candidate_selected)
            .min(discovery.report.candidates.len().saturating_sub(1));
        self.discovery = Some(std::sync::Arc::new(discovery));
        self.clamp_file_selection();
        if std::mem::take(&mut self.rediscovering_after_adoption) {
            self.status = "Adoption completed. Discover refreshed.".into();
        }

        None
    }

    pub(super) fn accept_selected(
        &mut self,
        repository: Option<PathBuf>,
        data: Data,
    ) -> Option<Task> {
        self.origin = if repository.is_some() {
            "session choice"
        } else {
            "registered active"
        };
        self.repository = repository;
        self.reset_repository_scope();
        self.candidate_selected = 0;
        self.result.message = None;
        self.result.receipt = None;
        self.result.visible = false;
        self.data = None;
        self.selected = 0;
        self.details_scroll = 0;
        self.preview = None;
        self.shell.back();
        self.replace_data(data);
        self.status = if !self.shell.adoption.target.is_empty() {
            "Repository selected. Transferable adoption draft retained; review the new destination."
        } else {
            "Repository selected for this session only; configuration unchanged."
        }
        .into();
        if self.tab == Tab::Scripts && self.registered_repository() {
            return Some(Task::Scripts(Box::new(crate::tui::scripts::Request::Open(
                crate::tui::scripts::Kind::Declared,
            ))));
        }

        None
    }

    pub(super) fn accept_ignored_paths(&mut self, paths: Vec<PathBuf>) -> Option<Task> {
        self.shell.overlay = Some(Overlay::Ignored { paths, selected: 0 });
        self.shell.ignored_viewport = Default::default();
        self.shell.picker_details = false;
        self.shell.scroll = 0;
        self.status =
            "Select an exact ignored path to review Unignore. Ancestor rules still apply.".into();

        None
    }

    pub(super) fn accept_preview(
        &mut self,
        pending: Pending,
        takeover: Option<ApplyTakeoverSelection>,
    ) -> Option<Task> {
        match pending.report() {
            Ok(text) => {
                let text = if pending.review_len().is_some() {
                    crate::tui::review::effects_report(&text)
                } else {
                    text
                };
                self.reviewed_activity =
                    Some(crate::tui::task_surfaces::Activity::for_pending(&pending));
                self.status = match &pending {
                    Pending::Sync(preview) if preview.blocked() => "No unused copies to remove.",
                    Pending::Handoff(preview) if !preview.can_approve() => {
                        "Blocked. Resolve the listed reasons and review again."
                    }
                    Pending::Handoff(_) => "Review the links and released pins before confirming.",
                    Pending::ApplyTakeover(_) => {
                        "Review the takeover and remaining file changes before confirming."
                    }
                    _ if pending.requires_plain_text_confirmation() => {
                        "Possible secret. Review before copying into the repository as plain text."
                    }
                    _ if pending.adoption() => {
                        "Review all mappings; Adopt all approves this exact set once."
                    }
                    _ => "Review effects before confirming.",
                }
                .into();
                self.preview = Some(Preview {
                    pending,
                    takeover,
                    text,
                    reader: ReviewScroll::default(),
                    diff: None,
                    archive_confirmation: None,
                });
            }
            Err(error) => {
                let text = crate::tui::actions::diagnostic(&error);
                self.status = "".into();
                if !self.show_input_problem(text.clone()) {
                    self.error = Some(text);
                }
            }
        }
        None
    }

    /// One request wrote the template file and the mapping. A missing mapping keeps the draft so
    /// another approval writes it alone.
    fn refresh_mappings(&self) -> Task {
        self.data
            .as_ref()
            .map_or(Task::Refresh, Data::refresh_mappings)
    }

    pub(super) fn accept_compose(
        &mut self,
        outcome: dort_core::generated::compose::Outcome,
        activity: Option<Activity>,
    ) -> Option<Task> {
        use dort_core::generated::compose::Outcome;
        self.result.receipt = None;
        self.failure = None;
        self.details_scroll = 0;
        let saved = !matches!(outcome, Outcome::MappingNotWritten { .. });
        if saved {
            self.draft_exit = None;
            if let Some(draft) = self.shell.generated.take() {
                self.inventory.saved_template = Some(draft.id().into());
                self.inventory.details = false;
            }
            self.clear_template_form();
            self.shell.back();
        }
        self.result.activity_failed = matches!(outcome, Outcome::MappingNotWritten { .. });
        self.result
            .set_message(crate::services::compose::outcome(&outcome));
        self.result.activity = activity;
        self.result.visible = true;
        self.status = if saved {
            "Template file and mapping saved."
        } else {
            "Template file is in place. Mapping not written."
        }
        .into();
        (!self.should_quit() && saved).then(|| self.refresh_mappings())
    }

    pub(super) fn accept_generated_deployment(
        &mut self,
        result: Result<dort_core::generated::Published, String>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.result.receipt = None;
        self.failure = None;
        self.details_scroll = 0;
        match result {
            Ok(published) => {
                self.shell.back();
                self.result.activity = activity;
                self.result.activity_failed =
                    !published.directory_synced || published.record_warning.is_some();
                self.result
                    .set_message(crate::services::presentation::generated_published(
                        &published,
                    ));
                self.result.visible = true;
                self.status = if !published.directory_synced {
                    "Generated file deployed. Destination sync failed."
                } else if published.record_warning.is_some() {
                    "Generated file deployed. Deployment record could not be confirmed."
                } else {
                    "Generated file deployed."
                }
                .into();
            }
            Err(error) => {
                self.error = Some(format!("Deployment stopped: {error}"));
                self.status = "Open a new review to try again.".into();
            }
        }
        None
    }

    pub(super) fn accept_generated_update(
        &mut self,
        outcome: Option<dort_core::generated::UpdateOutcome>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        use dort_core::generated::UpdateOutcome;
        self.result.receipt = None;
        self.failure = None;
        self.details_scroll = 0;
        self.result.activity_failed = outcome
            .as_ref()
            .is_some_and(|outcome| !matches!(outcome, UpdateOutcome::Updated { .. }));
        self.result.activity = activity;
        self.status = outcome
            .as_ref()
            .map_or(
                "No generated update needs recovery.",
                crate::services::generated_update::status,
            )
            .into();
        self.result.set_message(outcome.as_ref().map_or_else(
            || "No generated update needs recovery.".into(),
            crate::services::generated_update::outcome,
        ));
        self.result.visible = true;
        self.data
            .get_or_insert_with(Default::default)
            .generated_recovery = match outcome {
            Some(UpdateOutcome::NeedsRecovery { location, .. }) => Some(Ok(location)),
            _ => None,
        };
        None
    }
    pub(super) fn accept_conversion(
        &mut self,
        outcome: Option<dort_core::generated::ConvertOutcome>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        use dort_core::generated::ConvertOutcome;
        self.result.receipt = None;
        self.failure = None;
        self.details_scroll = 0;
        self.result.activity_failed = matches!(outcome, Some(ConvertOutcome::NeedsRecovery { .. }));
        self.result.activity = activity;
        self.status = outcome
            .as_ref()
            .map_or(
                "No conversion needs recovery.",
                crate::services::generated_convert::status,
            )
            .into();
        self.result.set_message(outcome.as_ref().map_or_else(
            || "No conversion needs recovery.".into(),
            crate::services::generated_convert::outcome,
        ));
        self.result.visible = true;
        self.data
            .get_or_insert_with(Default::default)
            .conversion_recovery = match outcome {
            Some(ConvertOutcome::NeedsRecovery { location, .. }) => Some(Ok(location)),
            _ => None,
        };
        if self
            .data
            .as_ref()
            .and_then(|data| data.conversion_recovery.as_ref())
            .is_none()
        {
            return Some(self.refresh_mappings());
        }
        None
    }
    /// One generated mapping left dort.toml. Both files and the record stay.
    pub(super) fn accept_generated_delete(
        &mut self,
        removal: dort_core::manifest_edit::FileRemoval,
        backup: Option<PathBuf>,
        activity: Option<Activity>,
    ) -> Option<Task> {
        self.result.receipt = None;
        self.failure = None;
        self.details_scroll = 0;
        self.inventory.details = false;
        self.result.activity = activity;
        self.result.activity_failed = false;
        self.result.set_message(match backup {
            Some(backup) => crate::services::generated_delete::outcome(&removal, &backup),
            None => format!("{:?} already left dort.toml.", removal.id),
        });
        self.result.visible = true;
        self.status = "Generated mapping deleted.".into();
        if !self.should_quit() {
            return Some(self.refresh_mappings());
        }
        None
    }
    pub(super) fn accept_completed(
        &mut self,
        completion: Completion,
        activity: Option<crate::tui::task_surfaces::Activity>,
    ) -> Option<Task> {
        use crate::tui::actions::Update;
        let mut discovery_updated = false;
        let mappings_changed = matches!(completion.update, Update::Mappings);
        let updated = match completion.update {
            Update::Reload | Update::Mappings => false,
            Update::Files(None) => true,
            Update::Files(Some(mut write)) => {
                if self.return_to_discover
                    && write.action == dort_core::batch::Action::Adopt
                    && write.destinations.len() == write.mappings.len()
                {
                    discovery_updated = crate::tui::discovery_tree::replace_links(
                        self,
                        std::mem::take(&mut write.destinations),
                    );
                }
                let changed_manifest = write.updated_manifest.is_some();
                let applied = self.update_inventory(|data| data.apply_files(*write));
                if changed_manifest {
                    self.tools_view.declared.invalidate();
                }
                applied
            }
            Update::Pins(mut applied) => {
                let links = std::mem::take(&mut applied.destinations);
                let updated = self.update_inventory(|data| data.apply_pins(*applied));
                if !updated || !crate::tui::discovery_tree::replace_links(self, links) {
                    self.invalidate_discovery();
                }
                updated
            }
            Update::Tools(outcome) => {
                self.form_focus = None;
                self.tools_view.declaration_finished();
                if outcome.applied.is_some() {
                    self.tools_view.declared.invalidate();
                }
                self.data
                    .as_mut()
                    .is_some_and(|data| data.apply_tool_declaration(*outcome))
            }
        };
        if completion.operation == "Discovery preferences" {
            self.content.clear();
            self.invalidate_discovery();
            self.inventory.candidate_marks.clear();
            self.inventory.candidate_mark_revision =
                self.inventory.candidate_mark_revision.wrapping_add(1);
            self.shell.back();
            self.tab = Tab::Files;
            self.files_page = FilesPage::Discover;
            self.inventory.details = false;
            self.status = "Discovery preferences saved. Refreshing discovery; undo in Actions > Manage ignored paths.".into();
            self.show_result(
                "Discovery preferences",
                activity.or_else(|| self.reviewed_activity.clone()),
                false,
                None,
            );
            self.result.next = Some(ResultNext::Discover);
            return None;
        }
        let mut local_input_note = "";
        if completion.operation == "Manifest change"
            && matches!(self.shell.overlay, Some(Overlay::Form(Form::Generated)))
            && let Some(draft) = self.shell.generated.take()
        {
            self.draft_exit = None;
            if draft.has_local_inputs() {
                local_input_note = "\nReturn to Generated and open Local inputs (l) to set values on this machine.";
            }
            self.inventory.saved_template = Some(draft.id().into());
            self.inventory.details = false;
        }
        self.result.receipt = Some(crate::tui::task_surfaces::Receipt {
            operation: completion.operation,
            transaction_id: completion.transaction_id.clone(),
            activity: activity.or_else(|| self.reviewed_activity.clone()),
            failed: false,
            details: None,
        });
        self.result.visible = true;
        self.details_scroll = 0;
        if let Some(editor) = &mut self.batch_editor {
            editor.open = false;
        }
        let adopted = std::mem::take(&mut self.return_to_discover);
        if completion.operation == "Repository registration" && completion.repository.is_none() {
            self.repository = None;
            self.reset_repository_scope();
            self.origin = "registered active";
            self.data = None;
            self.tab = Tab::Overview;
        }
        if let Some(root) = completion.repository {
            self.repository = Some(root);
            self.reset_repository_scope();
            self.origin = match completion.operation {
                "Clone and register" => "approved clone",
                "Repository registration" => "approved registration",
                _ => "approved create/attach",
            };
            self.tab = if self.shell.return_to_adopt {
                Tab::Files
            } else {
                Tab::Overview
            };
            self.data = None;
            self.selected = 0;
            self.details_scroll = 0;
        }
        self.shell.back();
        self.result.set_message(format!(
            "{} completed.\n{}{local_input_note}",
            completion.operation,
            completion
                .transaction_id
                .as_deref()
                .map(|id| format!("Operation ID: {id}"))
                .unwrap_or_else(|| "Everything is up to date.".into())
        ));
        self.status = if !updated {
            "Completed. Refreshing..."
        } else if completion.operation == "Tool declaration" {
            if completion.transaction_id.is_some() {
                "Tool declaration saved."
            } else {
                "Tool declaration already up to date."
            }
        } else {
            "Completed."
        }
        .into();
        if adopted {
            self.rediscovering_after_adoption = true;
            self.tab = Tab::Files;
            self.files_page = FilesPage::Discover;
            self.inventory.details = false;
            self.inventory.candidate_marks.clear();
            self.inventory.candidate_mark_revision =
                self.inventory.candidate_mark_revision.wrapping_add(1);
        }
        if self.should_quit() {
            None
        } else if mappings_changed {
            Some(self.refresh_mappings())
        } else if !updated {
            Some(Task::Refresh)
        } else if adopted && discovery_updated {
            self.rediscovering_after_adoption = false;
            self.status = "Adoption completed. Discover refreshed.".into();
            None
        } else if adopted {
            self.result.next = Some(ResultNext::Discover);
            None
        } else {
            None
        }
    }
}

fn field(label: &str, value: impl Into<String>) -> ResultDetail {
    ResultDetail::Field {
        label: label.into(),
        value: value.into(),
    }
}

fn install_details(installed: &crate::services::declared_tools::Installed) -> Vec<ResultDetail> {
    let mut details = vec![ResultDetail::Note(if installed.succeeded() {
        "Reviewed installations finished.".to_owned()
    } else {
        "Stopped. Earlier installs may remain. No rollback.".to_owned()
    })];
    for result in &installed.results {
        details.push(field("Tool", result.tool.clone()));
        if let Some(error) = &result.error {
            details.push(field("Problem", error.clone()));
        }
        if let Some(report) = &result.report {
            let summary = report.summary();
            details.push(field("Outcome", summary.status.label()));
            details.push(field("Package", summary.package_note()));
            if let Some(id) = &report.attempt_id {
                details.push(field("Record", id.clone()));
            }
        }
    }
    if !installed.not_started.is_empty() {
        details.push(field("Not started", installed.not_started.join(", ")));
    }
    details.push(ResultDetail::Note(
        "Check installed again before another install.".into(),
    ));
    details
}
