//! Tools pages. Package-manager details stay internal.
use super::{
    actions::{Data, Task},
    components as ui,
    input::Target,
    line_edit::LineEdit,
    local_paths::LocalPaths,
};
use crate::services::{
    inspection_defaults::{self, SettingsEditor},
    tools::Request,
};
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
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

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
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NpmPicker {
    Runtime,
    Location,
}
impl NpmPicker {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Runtime => "Choose Node runtime",
            Self::Location => "Choose install location",
        }
    }
}
#[derive(Clone, Copy)]
pub(super) enum SettingsPath {
    Brew,
    Node,
    NpmCli,
    Location,
}
#[derive(Default)]
enum NpmEdit {
    #[default]
    Choices,
    Runtime,
    Location(LineEdit),
}
enum InstallLocation {
    RuntimeDefault,
    Chosen(String),
}
impl InstallLocation {
    fn from_path(path: Option<&Path>, default: &str) -> Self {
        match path {
            Some(path) if path != Path::new(default) => Self::Chosen(path.display().to_string()),
            _ => Self::RuntimeDefault,
        }
    }
}
struct NpmRuntime {
    node: LineEdit,
    cli: LineEdit,
    default_prefix: String,
}
impl NpmRuntime {
    fn new(request: &Request, editor: &SettingsEditor) -> Self {
        let default_prefix = editor
            .candidates
            .iter()
            .find(|candidate| {
                candidate.detected
                    && candidate.request.executable == request.executable
                    && candidate.request.npm_cli == request.npm_cli
            })
            .and_then(|candidate| candidate.request.prefix.as_deref());
        Self {
            node: request.executable.display().to_string().into(),
            cli: path_text(request.npm_cli.as_deref()).into(),
            default_prefix: path_text(default_prefix),
        }
    }
}
struct NpmDraft {
    runtime: NpmRuntime,
    location: InstallLocation,
    edit: NpmEdit,
}
impl NpmDraft {
    fn new(editor: &SettingsEditor) -> Self {
        let runtime = NpmRuntime::new(&editor.request, editor);
        let location =
            InstallLocation::from_path(editor.request.prefix.as_deref(), &runtime.default_prefix);
        Self {
            runtime,
            location,
            edit: NpmEdit::Choices,
        }
    }
    fn location(&self) -> &str {
        if let NpmEdit::Location(path) = &self.edit {
            return path.as_str();
        }
        match &self.location {
            InstallLocation::RuntimeDefault => &self.runtime.default_prefix,
            InstallLocation::Chosen(path) => path,
        }
    }
}
fn path_text(path: Option<&Path>) -> String {
    path.map(|p| p.display().to_string()).unwrap_or_default()
}
#[derive(Default)]
pub struct Settings {
    pub brew_program: LineEdit,
    pub focus: usize,
    pub editor: Option<SettingsEditor>,
    pub error: Option<String>,
    npm: Option<NpmDraft>,
}
impl Settings {
    pub(super) fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            let request = &editor.request;
            if let Some(npm) = &self.npm {
                npm.runtime.node.as_str() != request.executable.to_string_lossy()
                    || npm.runtime.cli.as_str() != path_text(request.npm_cli.as_deref())
                    || npm.location() != path_text(request.prefix.as_deref())
            } else {
                self.brew_program.as_str() != request.executable.to_string_lossy()
            }
        })
    }
    pub(super) fn is_npm(&self) -> bool {
        self.npm.is_some()
    }
    pub(super) fn focused_picker(&self) -> Option<NpmPicker> {
        matches!(self.npm.as_ref()?.edit, NpmEdit::Choices).then_some(if self.focus == 0 {
            NpmPicker::Runtime
        } else {
            NpmPicker::Location
        })
    }
    pub(super) fn editing_npm_paths(&self) -> bool {
        self.npm
            .as_ref()
            .is_some_and(|npm| !matches!(npm.edit, NpmEdit::Choices))
    }
    pub fn count(&self) -> usize {
        if self
            .npm
            .as_ref()
            .is_some_and(|npm| !matches!(npm.edit, NpmEdit::Location(_)))
        {
            2
        } else {
            1
        }
    }
    pub(super) fn focused_path(&self) -> Option<SettingsPath> {
        match self.npm.as_ref().map(|npm| &npm.edit) {
            None => Some(SettingsPath::Brew),
            Some(NpmEdit::Choices) => None,
            Some(NpmEdit::Runtime) if self.focus == 0 => Some(SettingsPath::Node),
            Some(NpmEdit::Runtime) => Some(SettingsPath::NpmCli),
            Some(NpmEdit::Location(_)) => Some(SettingsPath::Location),
        }
    }
    pub(super) fn path_line_mut(&mut self, path: SettingsPath) -> Option<&mut LineEdit> {
        match path {
            SettingsPath::Brew => Some(&mut self.brew_program),
            SettingsPath::Node => Some(&mut self.npm.as_mut()?.runtime.node),
            SettingsPath::NpmCli => Some(&mut self.npm.as_mut()?.runtime.cli),
            SettingsPath::Location => match &mut self.npm.as_mut()?.edit {
                NpmEdit::Location(path) => Some(path),
                _ => None,
            },
        }
    }
    pub(super) fn update_path(&mut self, path: SettingsPath, edit: impl FnOnce(&mut LineEdit)) {
        let Some(line) = self.path_line_mut(path) else {
            return;
        };
        let before =
            matches!(path, SettingsPath::Node | SettingsPath::NpmCli).then(|| line.clone());
        edit(line);
        if before.is_some_and(|before| before != *line)
            && let Some(npm) = &mut self.npm
        {
            npm.runtime.default_prefix.clear();
            if matches!(path, SettingsPath::Node) {
                npm.runtime.cli.clear();
            }
        }
        self.error = None;
    }
    pub(super) fn npm_paths(&self) -> Option<(&str, &str)> {
        let npm = self.npm.as_ref()?;
        Some((npm.runtime.node.as_str(), npm.runtime.cli.as_str()))
    }
    pub(super) fn npm_default_location(&self) -> &str {
        self.npm
            .as_ref()
            .map_or("", |npm| npm.runtime.default_prefix.as_str())
    }
    pub fn choose_npm_runtime(&mut self, index: usize, paths: LocalPaths<'_>) {
        self.finish_npm_path_edit(paths);
        if let Some(npm) = &mut self.npm
            && let Some(editor) = &mut self.editor
            && let Some(candidate) = editor.candidates.get(index)
        {
            npm.runtime = NpmRuntime::new(&candidate.request, editor);
            editor
                .request
                .search_dirs
                .clone_from(&candidate.request.search_dirs);
            npm.edit = NpmEdit::Choices;
            self.focus = 0;
            self.error = None;
        }
    }
    pub fn choose_npm_location(&mut self, location: Option<&Path>) {
        if let Some(npm) = &mut self.npm {
            npm.location = InstallLocation::from_path(location, &npm.runtime.default_prefix);
            npm.edit = NpmEdit::Choices;
            self.focus = 1;
            self.error = None;
        }
    }
    pub(super) fn edit_npm_paths(&mut self, picker: NpmPicker, paths: LocalPaths<'_>) {
        if matches!(picker, NpmPicker::Runtime) {
            self.finish_npm_path_edit(paths);
        }
        if let Some(npm) = &mut self.npm {
            npm.edit = match picker {
                NpmPicker::Runtime => NpmEdit::Runtime,
                NpmPicker::Location => NpmEdit::Location(npm.location().into()),
            };
            self.focus = 0;
            self.error = None;
        }
    }
    fn finish_npm_path_edit(&mut self, paths: LocalPaths<'_>) {
        if let Some(npm) = &mut self.npm {
            let edit = std::mem::take(&mut npm.edit);
            self.focus = usize::from(matches!(edit, NpmEdit::Location(_)));
            if let NpmEdit::Location(path) = edit
                && path.as_str() != npm.location()
            {
                let prefix = (!path.is_empty()).then(|| paths.expand_home(&path));
                npm.location =
                    InstallLocation::from_path(prefix.as_deref(), &npm.runtime.default_prefix);
            }
        }
    }
    pub fn discover_prefix(&self, paths: LocalPaths<'_>) -> Option<Task> {
        let mut request = self.editor.as_ref()?.request.clone();
        let (node, cli) = self.npm_paths()?;
        request.executable = paths.expand_home(node);
        request.npm_cli = Some(paths.expand_home(cli));
        request.prefix = None;
        request.search_dirs =
            inspection_defaults::settings_execution_path(&request.executable, &request.search_dirs);
        Some(Task::ToolsNpmPrefixDiscover(request))
    }
    pub fn prepare(&self, preview_only: bool, paths: LocalPaths<'_>) -> Option<Task> {
        let mut editor = self.editor.clone()?;
        let request = &mut editor.request;
        if let Some(npm) = &self.npm {
            request.executable = paths.expand_home(&npm.runtime.node);
            request.npm_cli = Some(paths.expand_home(&npm.runtime.cli));
            let location = or_label(npm.location(), &npm.runtime.default_prefix);
            request.prefix = (!location.is_empty()).then(|| paths.expand_home(location));
        } else {
            request.executable = paths.expand_home(&self.brew_program);
        }
        Some(Task::ToolsSettingsSave {
            editor,
            preview_only,
        })
    }
}
fn or_label<'a>(value: &'a str, empty: &'a str) -> &'a str {
    if value.is_empty() { empty } else { value }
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
            self.settings.focus = 0;
            if editor.request.query == Query::NpmGlobals {
                self.settings.npm = Some(NpmDraft::new(&editor));
            } else {
                self.settings.npm = None;
                self.settings.brew_program = editor.request.executable.display().to_string().into();
            }
        }
        self.settings.editor = Some(editor);
        self.settings.error = None;
    }
    pub fn settings_saved(&mut self, request: Request) {
        // Both provider inventories and declared results may have changed scope.
        self.installed = Default::default();
        if let Some(editor) = self
            .settings_overview
            .iter_mut()
            .find(|e| e.request.query == request.query)
        {
            if request.query == Query::NpmGlobals
                && let Some(current) = &self.settings.editor
            {
                editor.candidates.clone_from(&current.candidates);
                editor.locations.clone_from(&current.locations);
            }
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
                KeyCode::Esc if self.settings.editing_npm_paths() => {
                    self.settings.finish_npm_path_edit(paths);
                    None
                }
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
                    if let Some(path) = self.settings.focused_path() {
                        self.settings.update_path(path, |line| line.key(key));
                    }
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
            let (fields, cursor, choices): (_, _, &[usize]) = match &self.settings.npm {
                Some(npm) => match npm.edit {
                    NpmEdit::Choices => (
                        vec![
                            (
                                "Node runtime",
                                or_label(&npm.runtime.node, "Choose a runtime"),
                            ),
                            (
                                "Install location",
                                or_label(npm.location(), "Choose a location"),
                            ),
                        ],
                        None,
                        &[0, 1],
                    ),
                    NpmEdit::Runtime => (
                        vec![
                            ("Node program", npm.runtime.node.as_str()),
                            ("npm CLI script", npm.runtime.cli.as_str()),
                        ],
                        Some(if self.settings.focus == 0 {
                            npm.runtime.node.cursor()
                        } else {
                            npm.runtime.cli.cursor()
                        }),
                        &[],
                    ),
                    NpmEdit::Location(ref path) => (
                        vec![("Install location", path.as_str())],
                        Some(path.cursor()),
                        &[],
                    ),
                },
                None => (
                    vec![("Homebrew program", self.settings.brew_program.as_str())],
                    Some(self.settings.brew_program.cursor()),
                    &[],
                ),
            };
            let npm = self.settings.is_npm();
            let note = if dry_run {
                "Dry run validates paths without saving."
            } else if self
                .settings
                .editor
                .as_ref()
                .is_some_and(|e| e.legacy_warning)
            {
                "Save one selection for all packages from this provider, replacing older per-tool settings."
            } else if self.settings.editing_npm_paths() {
                "Press Esc to return to npm settings and keep your edits."
            } else if npm {
                "All npm tools in this repository share these settings."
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
            if let Some(picker) = self.settings.focused_picker() {
                buttons.push(ui::ActionButton {
                    label: picker.label(),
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
                    cursor,
                    choices,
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
