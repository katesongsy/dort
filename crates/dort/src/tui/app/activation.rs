use super::{App, DraftExit, ResultNext, Tab};
use crate::tui::actions::{Pending, Task};
use crate::tui::inventory::Page as FilesPage;
use crate::tui::shell::{Action, Form, Intent, Overlay};
use crate::tui::workspace::Region;
use dort_core::bootstrap::RecoveryAction;
use dort_core::planner::{DriftPolicy, FilePlan, Request, UnmanageMode};
use std::path::PathBuf;

type ApplyTakeoverContext = (
    PathBuf,
    Vec<String>,
    std::collections::BTreeSet<String>,
    Vec<String>,
);

impl App {
    pub(super) fn intent(&mut self, intent: Intent) -> Option<Task> {
        if matches!(&intent, Intent::Submit(_)) {
            self.shell.form_feedback = None;
        }
        match intent {
            Intent::Unignore(path) => Some(Task::Ignore(path, false)),
            Intent::Action(action) => self.activate(action),
            Intent::OpenGeneratedContent => {
                self.open_content_choice();
                None
            }
            Intent::Active => Some(Task::Select(None)),
            Intent::ApplyProfiles {
                manifest,
                requested,
            } => Some(Task::Profiles {
                manifest,
                requested,
                apply: true,
            }),
            Intent::Submit(Form::Check) => Some(Task::Check {
                manifest: Some(self.standalone_manifest()?),
                requested: self.shell.check_profiles.clone(),
            }),
            Intent::Submit(Form::BackupCopy) => {
                let backup = self.history.copy_draft.clone()?;
                if self.shell.backup_path.is_empty() {
                    self.shell.form_feedback =
                        Some((Form::BackupCopy, "Enter a new file path.".into()));
                    return None;
                }
                Some(Task::ReviewBackup(
                    Box::new(backup),
                    PathBuf::from(self.shell.backup_path.as_str()),
                ))
            }
            Intent::Submit(form @ (Form::KeepId | Form::RemoveId)) => {
                if self.shell.unmanage_id.is_empty() {
                    self.shell.form_feedback =
                        Some((form, "Enter the exact mapping ID to review.".into()));
                    self.status = "Exact mapping ID required.".into();
                    return None;
                }
                Some(Task::Files(Request::Unmanage {
                    id: self.shell.unmanage_id.to_string(),
                    mode: if form == Form::KeepId {
                        UnmanageMode::Keep
                    } else {
                        UnmanageMode::Remove
                    },
                    drift: DriftPolicy::Refuse,
                }))
            }
            Intent::Known(index) => self
                .data
                .as_ref()?
                .known_roots
                .get(index)
                .map(|root| Task::Select(Some(root.clone()))),
            Intent::Submit(Form::Adopt) => {
                let draft = &self.shell.adoption;
                if let Some(i) = [&draft.target, &draft.id, &draft.source]
                    .iter()
                    .position(|s| s.is_empty())
                {
                    self.shell.adoption.focused = i;
                    self.shell.form_feedback = Some((
                        Form::Adopt,
                        "Complete TARGET, ID and repository-relative SOURCE.".into(),
                    ));
                    self.status = "Adoption fields are incomplete; draft retained.".into();
                    return None;
                }
                // The core owns all path/kind/sensitivity/mapping policy.
                Some(Task::Files(Request::Adopt {
                    mapping: draft.mapping(),
                }))
            }
            Intent::Submit(Form::Repair) => Some(Task::Configuration(Box::new(
                self.shell.repair.as_ref()?.change(),
            ))),
            Intent::LeaveDraft => {
                self.leave_template_form();
                None
            }
            Intent::Submit(Form::LocalInputs) => {
                let panel = self.shell.local_inputs.as_mut()?;
                self.shell.form_feedback = None;
                if panel.editing() {
                    self.form_focus = None;
                    panel.change(false).map(Task::ReviewLocalInput)
                } else {
                    panel.begin_set();
                    self.form_focus = self.form_page();
                    None
                }
            }
            Intent::ClearLocalInput => self
                .shell
                .local_inputs
                .as_ref()?
                .change(true)
                .map(Task::ReviewLocalInput),
            Intent::Submit(Form::TemplateFile) => {
                let root = self.template_repository()?;
                let screen = self.shell.template_file.as_mut()?;
                let editing = screen.draft().is_some();
                self.shell.form_feedback = None;
                let task = screen.submit(root);
                self.form_focus = if editing { None } else { self.form_page() };
                task
            }
            Intent::Submit(Form::Generated) => {
                use crate::tui::configuration::Request;
                self.shell.form_feedback = None;
                match self.shell.generated.as_mut()?.submit() {
                    Ok(Some(crate::tui::generated::Submission::Edit(change))) => {
                        self.form_focus = None;
                        Some(Task::Configuration(Box::new(Request::Manifest(change))))
                    }
                    Ok(Some(crate::tui::generated::Submission::Compose { mapping, text })) => {
                        self.form_focus = None;
                        Some(Task::Configuration(Box::new(Request::Compose {
                            mapping,
                            text,
                        })))
                    }
                    Ok(None) => {
                        self.form_focus = self.form_page();
                        None
                    }
                    Err(error) => {
                        self.show_input_problem(crate::tui::actions::diagnostic(&error));
                        None
                    }
                }
            }
            Intent::Submit(Form::Configure) => match self
                .shell
                .configuration
                .as_ref()?
                .change(self.local_paths())
            {
                Ok(change) => Some(Task::Configuration(Box::new(change))),
                Err(error) => {
                    self.show_input_problem(crate::tui::actions::diagnostic(&error));
                    None
                }
            },
            Intent::LoadOlderVersions(before) => {
                Some(Task::Versions(self.git_view.root.clone()?, Some(before)))
            }
            Intent::RestoreVersion(commit) => Some(Task::ReviewRestoreVersion(
                self.git_view.root.clone()?,
                commit,
            )),
            Intent::Submit(Form::Incoming) => {
                let root = self.git_view.root.clone()?;
                Some(Task::ReviewIncoming {
                    remote: super::super::local_paths::LocalPaths {
                        home: &self.home,
                        launch: &root,
                    }
                    .git(self.shell.incoming_fields[0].trim(), true),
                    root,
                    branch: self.shell.incoming_fields[1].trim().into(),
                })
            }
            Intent::Submit(form) => {
                let draft = self.shell.draft(form);
                if draft.is_empty() {
                    self.shell.form_feedback = Some((form, "Enter an exact path.".into()));
                    self.status = "Exact path required.".into();
                    return None;
                }
                let root = self.local_paths().resolve(draft);
                match form {
                    Form::Incoming
                    | Form::Configure
                    | Form::Generated
                    | Form::LocalInputs
                    | Form::TemplateFile
                    | Form::Repair
                    | Form::Adopt
                    | Form::Check
                    | Form::KeepId
                    | Form::RemoveId
                    | Form::BackupCopy => {
                        unreachable!()
                    }
                    Form::Choose => Some(Task::Select(Some(root))),
                    Form::Clone => match &self.git {
                        Ok(git) if !self.shell.clone_fields[0].is_empty() => Some(Task::Clone {
                            source: self.local_paths().git(&self.shell.clone_fields[0], false),
                            root,
                            git: git.clone(),
                        }),
                        Ok(_) => {
                            self.shell.form_feedback = Some((form, "Enter a Git source.".into()));
                            None
                        }
                        Err(error) => {
                            self.error = Some(error.to_string());
                            None
                        }
                    },
                    Form::Init => match &self.git {
                        Ok(git) => Some(Task::Init {
                            root,
                            git: git.clone(),
                        }),
                        Err(error) => {
                            self.details_scroll = 0;
                            self.failure = None;
                            self.failed_write = false;
                            self.error = Some(format!(
                                "{error}\nInstall Git separately, then restart Dort to resolve its executable. Draft retained for this session."
                            ));
                            None
                        }
                    },
                }
            }
        }
    }
    pub(in crate::tui) fn apply_takeover_context(&self) -> Option<ApplyTakeoverContext> {
        let pending = &self.preview.as_ref()?.pending;
        match pending {
            Pending::Files(plan) if matches!(plan.inputs.request, Request::Apply) => {
                let blocked = plan
                    .files
                    .iter()
                    .filter(|file| matches!(file.outcome, dort_core::planner::Outcome::Blocked))
                    .map(|file| file.id.clone())
                    .collect();
                let remaining = plan
                    .files
                    .iter()
                    .filter(|file| matches!(file.outcome, dort_core::planner::Outcome::Change))
                    .map(|file| file.id.clone())
                    .collect();
                let blocked: std::collections::BTreeSet<_> = blocked;
                (!blocked.is_empty()).then(|| {
                    (
                        plan.inputs.repository.clone(),
                        plan.inputs.temporary_profiles.clone(),
                        blocked,
                        remaining,
                    )
                })
            }
            Pending::Batch(plan)
                if plan.inputs.action == dort_core::batch::Action::Apply
                    && plan.blockers.is_empty() =>
            {
                let first = plan.items.first()?;
                let mut blocked = std::collections::BTreeSet::new();
                let mut remaining = Vec::new();
                for item in &plan.items {
                    for file in &item.files {
                        if matches!(file.outcome, dort_core::planner::Outcome::Blocked) {
                            blocked.insert(file.id.clone());
                        } else if matches!(file.outcome, dort_core::planner::Outcome::Change) {
                            remaining.push(file.id.clone());
                        }
                    }
                }
                (!blocked.is_empty()).then(|| {
                    (
                        first.inputs.repository.clone(),
                        first.inputs.temporary_profiles.clone(),
                        blocked,
                        remaining,
                    )
                })
            }
            _ => None,
        }
    }

    pub(in crate::tui) fn apply_takeover_available(&self) -> bool {
        self.apply_takeover_context().is_some()
    }

    pub(in crate::tui) fn drift_actions(&self) -> Vec<Action> {
        use dort_core::batch::Action as Batch;
        let (keep, files): (bool, Vec<&FilePlan>) = match self.preview.as_ref().map(|p| &p.pending)
        {
            Some(Pending::Files(plan)) => match plan.inputs.request {
                Request::Unmanage { mode, .. } => {
                    (mode == UnmanageMode::Keep, plan.files.iter().collect())
                }
                _ => return vec![],
            },
            Some(Pending::Batch(plan))
                if plan.blockers.is_empty()
                    && matches!(plan.inputs.action, Batch::Keep | Batch::Remove) =>
            {
                (
                    plan.inputs.action == Batch::Keep,
                    plan.items.iter().flat_map(|item| &item.files).collect(),
                )
            }
            _ => return vec![],
        };
        let blocked: Vec<_> = files
            .into_iter()
            .filter(|f| !f.blockers.is_empty())
            .collect();
        if blocked.is_empty() {
            return vec![];
        }
        [DriftPolicy::KeepLocal, DriftPolicy::Replace]
            .into_iter()
            .filter(|choice| blocked.iter().all(|f| f.drift_choices().contains(choice)))
            .map(|choice| match (choice, keep) {
                (DriftPolicy::KeepLocal, _) => Action::KeepLocalCopy,
                (_, true) => Action::UseSourceCopy,
                _ => Action::BackUpAndDelete,
            })
            .collect()
    }

    pub(in crate::tui) fn diff_available(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|p| p.diff.is_none() && crate::tui::compare::available(&p.pending))
    }

    fn drift_review(&self, drift: DriftPolicy) -> Option<Task> {
        use dort_core::batch::{Action as Batch, Request as BatchRequest};
        Some(match &self.preview.as_ref()?.pending {
            Pending::Files(plan) => match &plan.inputs.request {
                Request::Unmanage { id, mode, .. } => Task::Files(Request::Unmanage {
                    id: id.clone(),
                    mode: *mode,
                    drift,
                }),
                _ => return None,
            },
            Pending::Batch(plan) => {
                let ids = plan
                    .inputs
                    .items
                    .iter()
                    .flat_map(|item| item.files.iter().map(|f| f.mapping.id.clone()))
                    .collect();
                Task::Batch(match plan.inputs.action {
                    Batch::Keep => BatchRequest::Keep(ids, drift),
                    Batch::Remove => BatchRequest::Remove(ids, drift),
                    _ => return None,
                })
            }
            _ => return None,
        })
    }

    pub(in crate::tui) fn activate(&mut self, action: Action) -> Option<Task> {
        if !self.offers_action(action) {
            return None;
        }
        if action == Action::Help {
            self.open_help();
            return None;
        }
        if let Some(reason) = self.action_reason(action) {
            self.interaction_notice = Some(reason);
            self.status = reason.into();
            return None;
        }
        if let Some(form) = self.template_form() {
            match action {
                Action::About => {
                    self.hits.invalidate_review();
                    self.shell.overlay = Some(Overlay::DraftAbout(form));
                    return None;
                }
                Action::PreviewOnly => {
                    self.hits.invalidate_review();
                    self.preview = None;
                    self.toggle_preview_only();
                    return None;
                }
                _ => (),
            }
        }
        if self.defer_draft_exit(DraftExit::Open(action)) {
            return None;
        }
        if self.template_form().is_some() {
            self.leave_page_for_navigation();
        }
        self.status = "".into();
        self.interaction_notice = None;
        self.form_focus = None;
        self.failed_write = false;
        self.result.visible = false;
        self.shell.scroll = 0;
        self.shell.form_details = false;
        self.shell.picker_details = false;
        if matches!(self.shell.overlay, Some(Overlay::Form(Form::Adopt)))
            && matches!(action, Action::Choose | Action::Init)
        {
            self.shell.return_to_adopt = true;
        }
        self.shell.overlay = None;
        self.shell.local_inputs = None;
        match action {
            Action::LocalInputs => {
                return Some(Task::InspectLocalInputs(
                    self.selected_mapping()?.id.clone(),
                ));
            }
            Action::PreviewGenerated => {
                return Some(Task::PreviewGenerated(self.selected_mapping()?.id.clone()));
            }
            Action::HostValues => return Some(Task::HostValues),
            Action::ConvertGenerated => {
                return Some(Task::ReviewConversion(self.selected_mapping()?.id.clone()));
            }
            Action::DeleteGenerated => {
                return Some(Task::ReviewGeneratedDelete(
                    self.selected_mapping()?.id.clone(),
                ));
            }
            Action::NewGenerated | Action::EditGenerated => {
                let before = if action == Action::EditGenerated {
                    Some(self.selected_mapping()?.clone())
                } else {
                    None
                };
                self.shell.generated = Some(crate::tui::generated::Draft::new(before));
                self.shell.form_feedback = None;
                self.shell.overlay = Some(Overlay::Form(Form::Generated));
                self.form_focus = self.form_page();
            }
            Action::ProfilesPage => {
                self.go_tab(Tab::Overview);
                self.profiles.open = true;
            }
            Action::SaveProfileChoice => self.open_profile_choice(self.selected_profile()?.clone()),
            Action::Configure(kind) if kind.edits_profile() => {
                use crate::tui::configuration::{Draft, Kind, Request};
                use dort_core::manifest_edit::{Change, Profile};
                let name = self.selected_profile()?.name.clone();
                if kind == Kind::DeleteProfile {
                    return Some(Task::Configuration(Box::new(Request::Manifest(
                        Change::Profile {
                            old: Some(name),
                            new: None,
                        },
                    ))));
                }
                let profiles = self.data.as_ref()?.profile_declarations.as_ref()?;
                let profile = Profile::from_declaration(profiles, name);
                self.shell.configuration = Some(Draft::for_profile(kind, profile));
                self.shell.overlay = Some(Overlay::Form(Form::Configure));
                self.form_focus = self.form_page();
            }
            Action::Configure(kind) => {
                use crate::tui::configuration::{Draft, Kind};
                let mapping = if kind == Kind::EditFile {
                    Some(self.selected_mapping()?.clone())
                } else {
                    None
                };
                let root = self
                    .data
                    .as_ref()
                    .and_then(|data| data.repository.as_deref())
                    .or(self.repository.as_deref());
                self.shell.configuration = Some(Draft::new(kind, mapping, root));
                self.shell.overlay = Some(Overlay::Form(Form::Configure));
            }
            Action::RepairClone => {
                if let Some(ResultNext::Repair(root)) = self.result.next.take() {
                    let git = self.git.as_ref().ok()?.clone();
                    return Some(Task::Configuration(Box::new(
                        crate::tui::configuration::Request::OpenRepair(root, git),
                    )));
                }
            }
            Action::AttachRepaired => {
                if !matches!(self.result.next.take(), Some(ResultNext::Attach)) {
                    return None;
                }
                let git = self.git.as_ref().ok()?.clone();
                return Some(Task::Init {
                    root: PathBuf::from(self.shell.init_draft.as_str()),
                    git,
                });
            }
            Action::EnvironmentRecord => return Some(Task::EnvironmentRecord),
            Action::EnvironmentAbandon => {
                self.result.next = None;
                return Some(Task::EnvironmentAbandon(
                    self.tools_view.declared.environment_check(),
                ));
            }
            Action::EnvironmentPlan | Action::EnvironmentResume => {
                self.result.next = None;
                self.preview = None;
                self.hits.invalidate_review();
                return Some(Task::Environment {
                    resume: action == Action::EnvironmentResume,
                    check: self.tools_view.declared.environment_check(),
                });
            }
            Action::ToggleMark => crate::tui::tree::toggle(self),
            Action::ClearMarks => {
                if self.discovering() {
                    self.inventory.candidate_marks.clear();
                    self.inventory.candidate_mark_revision =
                        self.inventory.candidate_mark_revision.wrapping_add(1);
                } else {
                    self.inventory.managed_marks.clear();
                }
            }
            Action::ExpandAll | Action::CollapseAll => {
                let folds = crate::tui::visibility::Folds::all(action == Action::CollapseAll);
                let folded = if self.discovering() {
                    &mut self.inventory.candidate_folded
                } else {
                    &mut self.inventory.managed_folded
                };
                *folded = std::sync::Arc::new(folds);
                self.clamp_file_selection();
            }
            Action::BatchAdopt => {
                let Some(discovery) = &self.discovery else {
                    return None;
                };
                if let Some(editor) = self.batch_editor.as_mut() {
                    editor.sync(&self.inventory.candidate_marks, &discovery.home);
                } else {
                    self.batch_editor = Some(crate::tui::batch_ui::Editor::new(
                        &self.inventory.candidate_marks,
                        &discovery.home,
                    ));
                }
            }
            Action::PinMarked | Action::SwitchToLiveMarked => {
                use crate::services::sync::FileAction;
                return Some(Task::ReviewMarkedPins {
                    ids: self.inventory.managed_marks.iter().cloned().collect(),
                    action: if action == Action::PinMarked {
                        FileAction::Pin
                    } else {
                        FileAction::SwitchToLive
                    },
                });
            }
            Action::ApplyMarked | Action::KeepMarked | Action::RemoveMarked => {
                let ids = self.inventory.managed_marks.iter().cloned().collect();
                return Some(Task::Batch(match action {
                    Action::ApplyMarked => dort_core::batch::Request::Apply(ids),
                    Action::KeepMarked => dort_core::batch::Request::Keep(ids, DriftPolicy::Refuse),
                    _ => dort_core::batch::Request::Remove(ids, DriftPolicy::Refuse),
                }));
            }
            Action::GitRoot => {
                self.go_tab(Tab::Git);

                self.git_view.editing_root = true;
            }
            Action::GitDefault => {
                self.git_view.scope_changed();
                self.git_view.root = None;
                self.git_view.follows_files = true;
                return self.git_task();
            }
            Action::OpenExternal(tool) => {
                let program = self.external_programs.get(tool)?.to_owned();
                let root = self.external_tool_root(tool)?.to_owned();
                if tool == super::Tool::Lazygit {
                    self.git_view.discard_preview();
                }
                self.external_launch = Some(super::Launch {
                    tool,
                    program,
                    root,
                });
            }
            Action::GitRefresh => return self.git_task(),
            Action::GitVersions => {
                return self
                    .git_view
                    .root
                    .clone()
                    .map(|root| Task::Versions(root, None));
            }
            Action::GitCleanup => return self.git_view.root.clone().map(Task::ReviewCleanup),
            Action::GitIncoming => {
                self.shell.path_focused = 0;
                self.shell.overlay = Some(Overlay::Form(Form::Incoming));
            }
            Action::Pin | Action::RepairPin | Action::SwitchToLive => {
                use crate::services::sync::FileAction;
                let row = self.selected_managed_row()?;
                let action = match action {
                    Action::Pin => FileAction::Pin,
                    Action::RepairPin => FileAction::Repair,
                    _ => FileAction::SwitchToLive,
                };
                return Some(Task::ReviewPin {
                    id: row.id.clone(),
                    action,
                });
            }
            Action::Destination(Tab::Git) => return self.git_task(),
            Action::Destination(tab) => {
                let entering_recovery = tab == Tab::Recovery
                    && (self.tab != Tab::Recovery
                        || self.history.page != crate::tui::recovery::Page::Interruptions);
                if tab == Tab::Files {
                    self.go_files_page(FilesPage::Managed);
                } else {
                    self.go_tab(tab);
                }
                if entering_recovery {
                    self.open_history_page(crate::tui::recovery::Page::Interruptions);
                    return self.interruption_actions();
                }
                if tab == Tab::Tools {
                    self.tools_view.leave_section();
                }
            }
            Action::ToolDeclaration => {
                self.go_tab(Tab::Tools);
                self.tools_view.declare();
            }
            Action::ToolsConfigure => {
                let data = self.data.as_ref()?;
                let manifest = data.repository.as_ref()?.join("dort.toml");
                let tool = data
                    .tools
                    .as_ref()?
                    .as_ref()
                    .ok()?
                    .get(self.tools_view.declared_selected)?
                    .clone();
                self.go_tab(Tab::Tools);
                return self.tools_view.configure(manifest, tool);
            }
            Action::ToolsInstalled => {
                self.go_tab(Tab::Tools);
                return self.tools_view.open_installed();
            }
            Action::EnvironmentCheck => {
                let resume = self.preview.take().is_some_and(|review| matches!(review.pending, Pending::Environment(plan) if plan.is_resume()));
                self.hits.invalidate_review();
                return Some(Task::EnvironmentCheck {
                    detection: self.tools_view.inspection_inputs(),
                    resume,
                });
            }
            Action::ToolsCheck => {
                self.go_tab(Tab::Tools);
                let details = self.tools_view.declared_details;
                self.tools_view.leave_section();
                self.tools_view.declared_details = details;
                self.tools_view.declared.check_waiting = true;
                return Some(Task::ToolsCheckPrepare(self.tools_view.inspection_inputs()));
            }
            Action::ToolsInstallMissing => {
                self.go_tab(Tab::Tools);
                let checked = self.tools_view.declared.checked.clone()?;
                let details = self.tools_view.declared_details;
                self.tools_view.leave_section();
                self.tools_view.declared_details = details;
                self.tools_view.declared.install_waiting = true;
                return Some(Task::ToolsInstallMissingPrepare(checked));
            }
            Action::ToolAttempts => {
                self.go_tab(Tab::Tools);
                return Some(self.tools_view.open_attempts());
            }
            Action::Choose => self.shell.overlay = Some(Overlay::Repositories { selected: 0 }),
            Action::Clone => {
                self.shell.path_focused = 0;
                self.shell.overlay = Some(Overlay::Form(Form::Clone));
            }
            Action::Init => {
                self.shell.path_focused = 0;
                self.shell.overlay = Some(Overlay::Form(Form::Init));
            }
            Action::ManageIgnored => return Some(Task::IgnoredPaths),
            Action::IgnoreSelected => {
                if let Some(node) = crate::tui::tree::selected(self) {
                    return Some(Task::Ignore(node.path, true));
                }
            }
            Action::Discover => {
                self.go_files_page(FilesPage::Discover);
                return self.discovery.is_none().then_some(Task::Discover);
            }
            Action::Adopt => {
                self.tab = Tab::Files;
                self.shell.overlay = Some(Overlay::Form(Form::Adopt));
            }
            Action::AdoptSelected => {
                if self.tab == Tab::Files && self.discovering() {
                    self.adopt_candidate();
                } else {
                    self.status =
                        "Open Files > Discover and select an eligible regular file.".into();
                }
            }
            Action::KeepId | Action::RemoveId => {
                self.go_files_page(FilesPage::Managed);
                self.shell.unmanage_focused = 0;
                self.shell.overlay = Some(Overlay::Form(if matches!(action, Action::KeepId) {
                    Form::KeepId
                } else {
                    Form::RemoveId
                }));
            }
            Action::ClearFilter if self.tab == Tab::Recovery => {
                return self.apply_history_search(None);
            }
            Action::ClearFilter if self.tab == Tab::Git => self.git_view.clear_filter(),
            Action::ClearFilter => {
                self.inventory.search_mut(self.files_page).query.clear();
                self.clamp_file_selection();
                self.status = if self.files_page == FilesPage::Managed {
                    "File display filter cleared; Apply uses the full active scope."
                } else {
                    "File display filter cleared."
                }
                .into();
            }
            Action::Inspect if self.tab == Tab::Git => self.git_view.inspect_metadata(),
            Action::Inspect if self.tab == Tab::Recovery => {
                self.focus_history(Region::Details);
            }
            Action::Inspect if self.tab == Tab::Files => {
                self.inventory.details = true;
                self.details_scroll = 0;
            }
            Action::CheckCurrent => {
                return Some(Task::Check {
                    manifest: None,
                    requested: vec![],
                });
            }
            Action::CheckStandalone => {
                self.tab = Tab::Checks;
                self.shell.overlay = Some(Overlay::Form(Form::Check));
            }
            Action::StandaloneProfiles => {
                self.shell.overlay = Some(Overlay::Form(Form::Check));
                return Some(Task::Profiles {
                    manifest: self.standalone_manifest()?,
                    requested: self.shell.check_profiles.clone(),
                    apply: false,
                });
            }
            Action::Refresh if self.tab == Tab::Git => return self.git_task(),
            Action::Refresh => {
                let task = self.refresh_task()?;
                if matches!(task, Task::Refresh) {
                    self.invalidate_discovery();
                }
                return Some(task);
            }
            Action::PreviewOnly => self.toggle_preview_only(),
            Action::ResetLocalConfiguration => {
                return Some(Task::Configuration(Box::new(
                    super::super::configuration::Request::ResetLocal,
                )));
            }
            Action::Diagnostics => {
                self.go_tab(Tab::Checks);
                self.showing_diagnostics = true;
                return Some(Task::Diagnostics);
            }
            Action::Secrets => return Some(Task::Secrets(crate::tui::secrets::Request::Open)),
            Action::About => self.shell.overlay = Some(Overlay::About),
            Action::Help => unreachable!("Help preserves the underlying surface"),
            Action::Apply if self.tab == Tab::Files && self.files_page == FilesPage::Managed => {
                let id = self.selected_managed_id()?.to_owned();
                return Some(Task::Batch(dort_core::batch::Request::Apply(vec![id])));
            }
            Action::Apply
                if self
                    .data
                    .as_ref()
                    .and_then(|d| d.repository.as_ref())
                    .is_some() =>
            {
                return Some(Task::Files(Request::Apply));
            }
            Action::UnmanageRepository => {
                return Some(Task::ReviewHandoff(
                    crate::tui::actions::HandoffRequest::UnmanageRepository,
                ));
            }
            Action::ViewDiff => {
                crate::tui::compare::open(self);
                self.status = "Read only. Compare the copies, then choose or press Esc.".into();
                return None;
            }
            Action::KeepLocalCopy | Action::UseSourceCopy | Action::BackUpAndDelete => {
                let task = self.drift_review(if action == Action::KeepLocalCopy {
                    DriftPolicy::KeepLocal
                } else {
                    DriftPolicy::Replace
                })?;
                self.preview = None;
                self.hits.invalidate_review();
                return Some(task);
            }
            Action::TakeOverLinks => {
                let (repository, profiles, blocked, remaining) = self.apply_takeover_context()?;
                self.preview = None;
                self.hits.invalidate_review();
                return Some(Task::ReviewApplyTakeover {
                    repository,
                    profiles,
                    blocked,
                    remaining,
                });
            }
            Action::Keep | Action::Remove
                if self.tab == Tab::Files && self.files_page == FilesPage::Managed =>
            {
                if !self.visible_file_rows().contains(&self.selected) {
                    self.status =
                        "No displayed mapping selected. Use Enter exact mapping ID in Actions."
                            .into();
                    return None;
                }
                if let Some((id, _)) = self
                    .data
                    .as_ref()
                    .and_then(|data| data.files.get(self.selected))
                {
                    return Some(Task::Files(Request::Unmanage {
                        id: id.clone(),
                        mode: if matches!(action, Action::Keep) {
                            UnmanageMode::Keep
                        } else {
                            UnmanageMode::Remove
                        },
                        drift: DriftPolicy::Refuse,
                    }));
                }
                self.status = "Choose a managed mapping in Files first.".into();
            }
            Action::Rollback | Action::Resume | Action::Abandon | Action::ResolveOperation
                if self.tab == Tab::Recovery =>
            {
                if let Some(row) = self.history_selection() {
                    let eligible = match action {
                        Action::Rollback => crate::tui::recovery::rollback(row),
                        Action::Resume => crate::tui::recovery::resume(row),
                        Action::ResolveOperation => row.actions.resolve.available(),
                        _ => crate::tui::recovery::abandon(row),
                    };
                    if !eligible {
                        self.history.region = Region::Details;
                        self.status =
                            "This action is unavailable. Refresh and check the operation details."
                                .into();
                        return None;
                    }
                    let (r, t) = (row.repository_id.clone(), row.transaction_id.clone());
                    return Some(match action {
                        Action::Rollback => Task::Rollback(r, t),
                        Action::Resume => Task::Bootstrap(r, t, RecoveryAction::Resume),
                        Action::ResolveOperation => Task::Resolve(r, t),
                        _ => Task::Bootstrap(r, t, RecoveryAction::Abandon),
                    });
                }
                self.status = "Choose an operation in Recovery first.".into();
            }
            Action::DismissWarning
                if self.tab == Tab::Recovery
                    && self.history.page == crate::tui::recovery::Page::Interruptions
                    && self.write_warning =>
            {
                self.write_warning = false;
                self.status = "Write warning dismissed.".into();
            }
            _ => {
                self.status =
                    "Action unavailable. Choose a repository, file or operation as labeled.".into()
            }
        }
        self.clamp_file_selection();
        self.clamp_history_selection();
        None
    }
    fn toggle_preview_only(&mut self) {
        if self.preview_only_locked {
            self.status = "--dry-run locks this session to preview-only.".into();
        } else {
            self.dry_run = !self.dry_run;
            self.status =
                "Preview-only mode changed; approval always requires a fresh preview.".into();
        }
    }
    pub(super) fn approve_preview(&mut self) -> Option<Task> {
        let ids = self.preview.as_ref()?.pending.sensitive_name_ids();
        if !ids.is_empty() {
            self.open_sensitive_name_choice(ids);
            return None;
        }
        self.approve_preview_with_names(&[])
    }

    pub(in crate::tui) fn approve_preview_with_names(
        &mut self,
        confirmed_names: &[String],
    ) -> Option<Task> {
        let removal_ids = self.batch_removal_ids();
        let preview = self.preview.take()?;
        let pending = preview.pending;
        let adopting = pending.adoption();
        let approval = match pending {
            Pending::Batch(plan) if plan.inputs.action == dort_core::batch::Action::Remove => {
                dort_core::batch::Approval::from_removal_plan(
                    *plan,
                    dort_core::batch::RemovalAcknowledgements::confirm(removal_ids),
                )
                .map(|approval| crate::tui::actions::Approved::Batch(Box::new(approval)))
            }
            pending => {
                let id = pending.removal_id().map(str::to_owned);
                pending.approve(
                    preview.archive_confirmation.as_deref().or(id.as_deref()),
                    confirmed_names,
                )
            }
        };
        match approval {
            Ok(approval) => {
                if matches!(self.shell.overlay, Some(Overlay::Versions { .. })) {
                    self.shell.back();
                }
                self.return_to_discover = adopting;
                Some(Task::Execute(approval))
            }
            Err(error) => {
                self.error = Some(format!(
                    "Approval refused: {}",
                    crate::tui::actions::diagnostic(&error)
                ));
                self.failure = None;
                self.failed_write = false;
                self.status = "Approval refused; a fresh review is required.".into();
                None
            }
        }
    }
}
