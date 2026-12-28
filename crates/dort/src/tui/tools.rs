//! Tools pages. Package-manager details stay internal.
use super::{
    actions::{Data, Task},
    components as ui,
    input::Target,
    line_edit::LineEdit,
    local_paths::LocalPaths,
};
use crate::services::inspection_defaults::{self, SettingsEditor};
use dort_core::{
    model::Tool,
    tools::{declaration::Change, inspection::Query},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Constraint, Rect},
    widgets::{Cell, Row},
};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    List,
    Details,
    Declaration,
    Settings,
    SettingsHub,
    History,
    Installed,
}
#[derive(Default)]
pub struct Settings {
    pub fields: [LineEdit; 3],
    pub focus: usize,
    pub editor: Option<SettingsEditor>,
    pub error: Option<String>,
    pub(super) manual_paths: bool,
}
impl Settings {
    pub(super) fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            let request = &editor.request;
            self.fields[0].as_str() != request.executable.to_string_lossy()
                || (self.count() == 3
                    && (self.fields[1].as_str()
                        != request.npm_cli.as_ref().map_or_else(
                            || std::borrow::Cow::Borrowed(""),
                            |path| path.to_string_lossy(),
                        )
                        || self.fields[2].as_str()
                            != request.prefix.as_ref().map_or_else(
                                || std::borrow::Cow::Borrowed(""),
                                |path| path.to_string_lossy(),
                            )))
        })
    }
    pub(super) fn picker_label(&self) -> Option<&'static str> {
        (self.count() == 3 && !self.manual_paths).then_some(if self.focus == 2 {
            "Choose install location"
        } else {
            "Choose Node runtime"
        })
    }
    pub fn count(&self) -> usize {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.request.query == Query::NpmGlobals)
        {
            3
        } else {
            1
        }
    }
    pub fn choose_npm_runtime(&mut self, index: usize) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(candidate) = editor.candidates.get(index) else {
            return;
        };
        let request = &candidate.request;
        self.manual_paths = false;
        self.fields[0] = request.executable.display().to_string().into();
        editor.request.search_dirs = request.search_dirs.clone();
        self.fields[1] = request
            .npm_cli
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into();
        self.fields[2] = request
            .prefix
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into();
        self.error = None;
    }
    pub fn choose_npm_location(&mut self, location: &std::path::Path) {
        self.manual_paths = false;
        self.fields[2] = location.display().to_string().into();
        self.error = None;
    }
    pub fn discover_prefix(&mut self, paths: LocalPaths<'_>) -> Option<Task> {
        let mut request = self.editor.as_ref()?.request.clone();
        request.executable = paths.expand_home(&self.fields[0]);
        request.npm_cli = Some(paths.expand_home(&self.fields[1]));
        request.prefix = None;
        request.search_dirs =
            inspection_defaults::settings_execution_path(&request.executable, &request.search_dirs);
        Some(Task::ToolsNpmPrefixDiscover(request))
    }
    pub fn prepare(&self, preview_only: bool, paths: LocalPaths<'_>) -> Option<Task> {
        let mut editor = self.editor.clone()?;
        let request = &mut editor.request;
        request.executable = paths.expand_home(&self.fields[0]);
        if request.query == Query::NpmGlobals {
            request.npm_cli = Some(paths.expand_home(&self.fields[1]));
            request.prefix = Some(paths.expand_home(&self.fields[2]));
        }
        Some(Task::ToolsSettingsSave {
            editor,
            preview_only,
        })
    }
}
#[derive(Default)]
pub struct State {
    parents: Vec<Page>,
    pub declared: super::declared_tools::State,
    pub declared_selected: usize,
    pub declared_details: bool,
    pub declaration_open: bool,
    pub declaration: super::tool_declaration::State,
    declaration_key: Option<String>,
    saved_declarations: BTreeMap<(Option<PathBuf>, String), super::tool_declaration::State>,
    declaration_scope: Option<PathBuf>,
    pub settings_open: bool,
    pub settings_hub: bool,
    pub settings_selected: usize,
    settings_overview: Vec<SettingsEditor>,
    settings_viewport: super::navigation::ListViewport,
    pub settings: Settings,
    settings_key: Option<(PathBuf, String)>,
    settings_drafts: BTreeMap<(PathBuf, String), Settings>,
    pub install_open: bool,
    pub installation: super::tools_install::State,
    pub installed_open: bool,
    pub installed: super::installed_tools::State,
}
impl State {
    pub(super) fn page(&self) -> Page {
        if self.declaration_open {
            Page::Declaration
        } else if self.settings_open {
            Page::Settings
        } else if self.settings_hub {
            Page::SettingsHub
        } else if self.installed_open {
            Page::Installed
        } else if self.install_open {
            Page::History
        } else if self.declared_details {
            Page::Details
        } else {
            Page::List
        }
    }
    fn remember(&mut self) {
        if self.parents.len() == 32 {
            self.parents.remove(0);
        }
        self.parents.push(self.page());
    }
    pub fn landing(&self) -> bool {
        !self.declaration_open
            && !self.settings_open
            && !self.settings_hub
            && !self.install_open
            && !self.installed_open
    }
    pub fn at_root(&self) -> bool {
        self.landing()
            && !self.declared_details
            && self.declared.check_preview.is_none()
            && self.declared.install_preview.is_none()
    }
    pub fn workspace_visible(&self) -> bool {
        self.landing()
            && self.declared.check_preview.is_none()
            && self.declared.install_preview.is_none()
            || self.settings_hub
            || self.installed_open
                && !self.installed.waiting
                && self.installed.preview.is_none()
                && self.installed.error.is_none()
            || self.install_open
                && self.installation.mode == super::tools_install::Mode::Attempts
                && self.installation.close_preview.is_none()
    }
    pub fn text_entry(&self) -> bool {
        (self.landing() && self.declared.search.editing)
            || self.installed_open && self.installed.searching
            || self.settings_open
            || self.declaration_open && self.declaration.change != Some(Change::Remove)
            || self.install_open && self.installation.text_entry()
    }
    pub fn inspection_inputs(&self) -> inspection_defaults::Inputs {
        crate::environment::inspection_inputs()
    }
    pub fn leave(&mut self) {
        self.declared.search.editing = false;
        self.declared.clear_reviews();
        self.declared_details = false;
        self.declaration_open = false;
        self.settings_open = false;
        self.settings_hub = false;
        self.install_open = false;
        self.installation.clear_approvals();
        self.installed.clear_review();
        self.installed_open = false;
    }
    pub fn leave_section(&mut self) {
        self.leave();
        self.parents.clear();
    }
    pub fn back(&mut self) -> Option<Task> {
        let parent = self.parents.pop().unwrap_or(Page::List);
        self.leave();
        match parent {
            Page::Details => self.declared_details = true,
            Page::Declaration => self.declaration_open = true,
            Page::Settings => self.settings_open = true,
            Page::SettingsHub => self.settings_hub = true,
            Page::History => self.install_open = true,
            Page::Installed => self.installed_open = true,
            Page::List => (),
        }
        None
    }
    /// Draft identity includes the actual selected repository, never the session alias.
    pub fn declaration_scope(&mut self, root: Option<PathBuf>) {
        if self.declaration_scope == root {
            return;
        }
        self.retain_declaration();
        self.declaration_scope = root;
        self.declaration_key = None;
        self.declaration = self
            .saved_declarations
            .remove(&(self.declaration_scope.clone(), String::new()))
            .unwrap_or_default();
        self.leave_section();
    }
    fn retain_declaration(&mut self) {
        if self.saved_declarations.len() >= 128 {
            self.saved_declarations.pop_first();
        }
        self.saved_declarations.insert(
            (
                self.declaration_scope.clone(),
                self.declaration_key.take().unwrap_or_default(),
            ),
            std::mem::take(&mut self.declaration),
        );
    }
    fn switch_declaration(&mut self, key: Option<String>) {
        self.remember();
        if self.declaration_key != key {
            self.retain_declaration();
            self.declaration = self
                .saved_declarations
                .remove(&(
                    self.declaration_scope.clone(),
                    key.clone().unwrap_or_default(),
                ))
                .unwrap_or_default();
            self.declaration_key = key;
        }
        self.leave();
        self.declaration_open = true;
    }
    pub(super) fn has_new_declaration_draft(&self) -> bool {
        if self.declaration_key.is_none() {
            self.declaration.dirty()
        } else {
            self.saved_declarations
                .get(&(self.declaration_scope.clone(), String::new()))
                .is_some_and(super::tool_declaration::State::dirty)
        }
    }
    pub fn declare(&mut self) {
        self.switch_declaration(None);
    }
    pub fn change_declaration(&mut self, tool: &Tool, change: Change) {
        let key = format!(
            "{change:?}:{}",
            serde_json::to_string(tool).expect("typed metadata serializes")
        );
        self.switch_declaration(Some(key));
        if self.declaration.change.is_none() {
            self.declaration.seed_tool(tool, change);
        }
    }
    pub fn declaration_finished(&mut self) -> bool {
        let from_installed = self.parents.last() == Some(&Page::Installed);
        if from_installed {
            self.back();
            self.installed.close_details();
        } else {
            self.leave_section();
        }
        self.declaration_saved();
        from_installed
    }
    pub fn declaration_saved(&mut self) {
        self.saved_declarations.remove(&(
            self.declaration_scope.clone(),
            self.declaration_key.clone().unwrap_or_default(),
        ));
        self.declaration = Default::default();
        self.declaration_key = None;
    }
    pub fn open_settings(&mut self) -> Task {
        // This is a numbered destination, not a nested screen.
        self.leave_section();
        self.settings_hub = true;
        self.settings_selected = 0;
        self.settings_overview.clear();
        self.settings_viewport = Default::default();
        Task::ToolsSettingsOverview(self.inspection_inputs())
    }
    pub fn settings_overview_ready(&mut self, editors: Vec<SettingsEditor>) {
        if self.settings_hub {
            self.settings_overview = editors;
        }
    }
    fn select_settings_form(&mut self, manifest: PathBuf, query: Query) {
        self.remember();
        self.leave();
        let key = (
            manifest,
            inspection_defaults::provider_settings_id(query).into(),
        );
        if self.settings_key.as_ref() != Some(&key) {
            if self.settings_drafts.len() >= 128 {
                self.settings_drafts.pop_first();
            }
            let next = self.settings_drafts.remove(&key).unwrap_or_default();
            let previous = std::mem::replace(&mut self.settings, next);
            if let Some(previous_key) = self.settings_key.replace(key) {
                self.settings_drafts.insert(previous_key, previous);
            }
        }
        self.settings_open = true;
    }
    pub fn configure(&mut self, manifest: PathBuf, tool: Tool) -> Option<Task> {
        let query = match tool.install.provider {
            dort_core::model::Provider::Brew => Query::BrewFormulae,
            dort_core::model::Provider::Npm => Query::NpmGlobals,
        };
        self.select_settings_form(manifest, query);
        Some(Task::ToolsSettingsDetect {
            query,
            inputs: self.inspection_inputs(),
        })
    }
    fn edit_selected_settings(&mut self) {
        if let Some(editor) = self.settings_overview.get(self.settings_selected).cloned() {
            self.select_settings_form(editor.manifest.clone(), editor.request.query);
            self.settings_ready(editor);
        }
    }
    pub fn settings_ready(&mut self, editor: SettingsEditor) {
        if !self.settings_open
            || self
                .settings_key
                .as_ref()
                .is_none_or(|(path, id)| path != &editor.manifest || id != editor.settings_id())
        {
            return;
        }
        if self
            .settings
            .editor
            .as_ref()
            .is_none_or(|previous| !previous.matches(&editor))
        {
            let request = &editor.request;
            self.settings.focus = 0;
            self.settings.fields = [
                request.executable.display().to_string(),
                request
                    .npm_cli
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                request
                    .prefix
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ]
            .map(LineEdit::from);
        }
        self.settings.editor = Some(editor);
        self.settings.error = None;
    }
    pub fn settings_saved(&mut self, request: crate::services::tools::Request) {
        // Both provider inventories and declared results may have changed scope.
        self.installed = Default::default();
        if let Some(editor) = self
            .settings_overview
            .iter_mut()
            .find(|e| e.request.query == request.query)
        {
            editor.request = request;
            editor.saved = true;
            editor.legacy_warning = false;
        }
        self.settings = Settings::default();
        if let Some(key) = self.settings_key.take() {
            self.settings_drafts.remove(&key);
        }
        self.declared.invalidate();
        self.back();
    }
    pub fn shrink(&mut self) {
        self.declared.clear_reviews();
        self.installation.clear_approvals();
        self.installed.clear_review();
    }
    pub fn open_installed(&mut self) -> Option<Task> {
        self.remember();
        self.leave();
        self.installed_open = true;
        if self.installed.current.is_none() {
            Some(self.prepare_installed())
        } else {
            None
        }
    }
    pub fn prepare_installed(&mut self) -> Task {
        self.installed.waiting = true;
        Task::ToolsInstalledPrepare(self.inspection_inputs())
    }
    fn declare_installed(&mut self, declarations: &[Tool]) {
        match self.installed.seed(declarations) {
            Ok(seed) => {
                let key = format!(
                    "installed:{:?}:{}:{}:{:?}",
                    seed.query, seed.package, seed.version, seed.runtime
                );
                self.switch_declaration(Some(key));
                if self.declaration.fields.iter().all(|field| field.is_empty()) {
                    self.declaration.seed_installed(seed);
                }
            }
            Err(error) => self.installed_error(error.to_string()),
        }
    }
    fn installed_error(&mut self, error: String) {
        self.installed.error = Some(error);
    }
    pub fn open_attempts(&mut self) -> Task {
        self.remember();
        self.leave();
        self.install_open = true;
        self.installation.open_attempts()
    }
    pub fn key(
        &mut self,
        key: KeyEvent,
        dry_run: bool,
        hits: &super::input::Hits,
        paths: LocalPaths<'_>,
        declarations: &[Tool],
    ) -> Option<Option<Task>> {
        if self.installed_open {
            if !self.installed.searching
                && self.installed.preview.is_none()
                && self.installed.error.is_none()
            {
                match key.code {
                    KeyCode::Char('a') => {
                        self.declare_installed(declarations);
                        return Some(None);
                    }
                    KeyCode::F(5) => return Some(Some(self.prepare_installed())),
                    KeyCode::Esc if !self.installed.details => return Some(self.back()),
                    _ => (),
                }
            }
            return Some(self.installed.key(key, dry_run, hits));
        }
        if self.install_open {
            return match self.installation.key(key, dry_run, hits, paths) {
                Some(super::tools_install::Outcome::Back) => Some(self.back()),
                Some(super::tools_install::Outcome::Task(task)) => Some(Some(*task)),
                None => Some(None),
            };
        }
        if self.declaration_open {
            if key.code == KeyCode::Esc {
                return Some(self.back());
            }
            return Some(self.declaration.key(key));
        }
        if self.settings_hub {
            return Some(match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Up | KeyCode::Home => {
                    self.settings_selected = 0;
                    None
                }
                KeyCode::Down | KeyCode::End => {
                    self.settings_selected = 1;
                    None
                }
                KeyCode::Enter => {
                    self.edit_selected_settings();
                    None
                }
                KeyCode::F(5) => Some(Task::ToolsSettingsOverview(self.inspection_inputs())),
                _ => None,
            });
        }
        if self.settings_open {
            let n = self.settings.count();
            return Some(match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Tab => {
                    self.settings.focus = (self.settings.focus + 1) % n;
                    None
                }
                KeyCode::BackTab => {
                    self.settings.focus = (self.settings.focus + n - 1) % n;
                    None
                }
                KeyCode::F(5) => {
                    self.settings
                        .editor
                        .as_ref()
                        .map(|editor| Task::ToolsSettingsDetect {
                            query: editor.request.query,
                            inputs: self.inspection_inputs(),
                        })
                }
                KeyCode::Enter => self.settings.prepare(dry_run, paths),
                _ => {
                    if self.settings.picker_label().is_some() {
                        return Some(None);
                    }
                    self.settings.error = None;
                    self.settings.fields[self.settings.focus.min(n - 1)].key(key);
                    None
                }
            });
        }
        None
    }
    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &super::app::App) {
        let dry_run = app.dry_run;
        let hits = &app.hits;
        hits.wheel(area, super::input::Wheel::Tools);
        if self.installed_open {
            let declarations = app.data.as_ref().map_or(&[][..], Data::tool_declarations);
            self.installed
                .draw(frame, area, dry_run, hits, declarations);
            return;
        }
        if self.declaration_open {
            self.declaration.draw(frame, area, hits);
            return;
        }
        if self.install_open {
            self.installation.draw(frame, area, dry_run, hits);
            return;
        }
        if self.settings_hub {
            self.draw_settings_hub(frame, area, app);
            return;
        }
        if self.settings_open {
            let labels = [
                if self
                    .settings
                    .editor
                    .as_ref()
                    .is_some_and(|editor| editor.request.query == Query::NpmGlobals)
                {
                    "Node program"
                } else {
                    "Homebrew program"
                },
                if self.settings.manual_paths {
                    "npm CLI script"
                } else {
                    "npm CLI script (paired runtime)"
                },
                "Install location",
            ];
            let fields = labels
                .iter()
                .zip(&self.settings.fields)
                .take(self.settings.count())
                .map(|(a, b)| (*a, b.as_str()))
                .collect::<Vec<_>>();
            let npm = self.settings.count() == 3;
            let note = if dry_run {
                "Dry run validates paths without saving."
            } else if self
                .settings
                .editor
                .as_ref()
                .is_some_and(|e| e.legacy_warning)
            {
                "Save one selection for all packages from this provider, replacing older per-tool settings."
            } else if npm && self.settings.manual_paths {
                "Manual paths. F4/F6 return to runtime/location choices. All npm tools in this repository share these settings."
            } else if npm {
                "Choose runtime/location; all npm tools in this repository share these settings. Enter exact paths from either picker if needed."
            } else {
                "Applies to all Homebrew tools in this repository."
            };
            let mut buttons = vec![ui::ActionButton {
                label: if dry_run {
                    "Validate paths"
                } else {
                    "Save on this host"
                },
                key: "Enter",
                target: Target::ToolsControl(3, true),
            }];
            buttons.push(ui::ActionButton {
                label: if npm {
                    "Refresh candidates"
                } else {
                    "Refresh paths"
                },
                key: "F5",
                target: Target::Key(KeyEvent::new(
                    KeyCode::F(5),
                    ratatui::crossterm::event::KeyModifiers::NONE,
                )),
            });
            if let Some(label) = self.settings.picker_label() {
                buttons.push(ui::ActionButton {
                    label,
                    key: "Space",
                    target: Target::Key(KeyEvent::new(
                        KeyCode::Char(' '),
                        ratatui::crossterm::event::KeyModifiers::NONE,
                    )),
                });
            }
            if npm {
                buttons.extend([
                    ui::ActionButton {
                        label: "Runtime picker",
                        key: "F4",
                        target: Target::Key(KeyEvent::new(
                            KeyCode::F(4),
                            ratatui::crossterm::event::KeyModifiers::NONE,
                        )),
                    },
                    ui::ActionButton {
                        label: "Location picker",
                        key: "F6",
                        target: Target::Key(KeyEvent::new(
                            KeyCode::F(6),
                            ratatui::crossterm::event::KeyModifiers::NONE,
                        )),
                    },
                ]);
            }
            buttons.push(ui::ActionButton {
                label: "Back",
                key: "Esc",
                target: Target::Back,
            });
            ui::field_page(
                frame,
                area,
                &fields,
                self.settings.focus,
                hits,
                |i| Target::ToolsControl(i, false),
                ui::FormActions {
                    cursor: Some(
                        self.settings.fields[self.settings.focus.min(self.settings.count() - 1)]
                            .cursor(),
                    ),
                    choices: if self.settings.picker_label().is_some() {
                        &[0, 1, 2]
                    } else {
                        &[]
                    },
                    toggles: &[],
                    buttons: &buttons,
                    feedback: Some(ui::Feedback {
                        text: self.settings.error.as_deref().unwrap_or(note),
                        tone: if self.settings.error.is_some() {
                            ui::design::Tone::Error
                        } else {
                            ui::design::Tone::Neutral
                        },
                    }),
                },
            );
        }
    }
    fn draw_settings_hub(&self, frame: &mut Frame, area: Rect, app: &super::app::App) {
        use ui::collection::{Collection, Header, RowTargets};
        if !self.settings_overview.is_empty() {
            app.presented(
                "Edit settings",
                "Enter",
                Target::Key(KeyEvent::new(
                    KeyCode::Enter,
                    ratatui::crossterm::event::KeyModifiers::NONE,
                )),
            );
        }
        app.presented(
            "Refresh settings",
            "F5",
            Target::Key(KeyEvent::new(
                KeyCode::F(5),
                ratatui::crossterm::event::KeyModifiers::NONE,
            )),
        );
        let collection = Collection::new(
            [
                Constraint::Length(12),
                Constraint::Length(10),
                Constraint::Min(16),
            ],
            Header::Heading(["PROVIDER", "STATUS", "LOCAL SETTINGS"]),
        )
        .titled("Package managers", true);
        let window = collection.window(
            area,
            &self.settings_viewport,
            2,
            Some(self.settings_selected),
        );
        collection.draw(
            frame,
            area,
            window.range.clone().map(|index| {
                let label = ["Homebrew", "npm"][index];
                let editor = self.settings_overview.get(index);
                let value = match editor {
                    None => "Finding settings…".to_owned(),
                    Some(editor) if editor.request.executable.as_os_str().is_empty() => {
                        "Choose program".to_owned()
                    }
                    Some(editor) if editor.request.query == Query::NpmGlobals => format!(
                        "{} · {}",
                        editor.request.executable.display(),
                        editor
                            .request
                            .prefix
                            .as_deref()
                            .map_or("Choose install location".to_owned(), |p| p
                                .display()
                                .to_string())
                    ),
                    Some(editor) => editor.request.executable.display().to_string(),
                };
                let (status, style) = match editor {
                    None => ("Finding", ui::note()),
                    Some(e) if e.legacy_warning => ("Review", ui::warning()),
                    Some(e) if e.saved => ("Saved", ui::success()),
                    Some(e) if e.request.executable.as_os_str().is_empty() => {
                        ("Choose", ui::warning())
                    }
                    Some(_) => ("Detected", ui::note()),
                };
                (
                    index,
                    Row::new([
                        Cell::from(label),
                        Cell::from(status).style(style),
                        Cell::from(ui::inline(&value)),
                    ]),
                )
            }),
            window.selection,
            RowTargets {
                hits: &app.hits,
                wheel: None,
                target: Target::ToolsRow,
            },
        );
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    #[test]
    fn declaration_drafts_are_isolated_and_reopen_only_in_original_scope() {
        let mut state = State::default();
        state.declaration_scope(Some("/repo-a".into()));
        state.declare();
        state.declaration.fields[0] = "draft-a".into();
        state.declaration_scope(Some("/repo-b".into()));
        state.declare();
        assert!(state.declaration.fields[0].is_empty());
        state.declaration.fields[0] = "draft-b".into();
        state.declaration_scope(Some("/repo-a".into()));
        state.declare();
        assert_eq!(state.declaration.fields[0], "draft-a");
        state.declaration_saved();
        state.declaration_scope(Some("/repo-b".into()));
        state.declare();
        assert_eq!(state.declaration.fields[0], "draft-b");
        state.declaration_scope(Some("/repo-a".into()));
        state.declare();
        assert!(state.declaration.fields[0].is_empty());
    }
}
