//! Choice selection for explicit options. Selecting a value runs nothing.
use super::{
    app::{App, Tab},
    components as ui,
    help::Topic,
    shell::{AdoptionDraft, Form, Overlay},
    tool_declaration::{self, PROVIDER_FIELD},
    tools::NpmPicker,
    tools_install,
};
use ratatui::{Frame, crossterm::event::KeyCode};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ControlChoice {
    Field,
    InstallProvider,
    NpmLocation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReferenceField {
    AdoptionProfiles,
    MappingProfiles,
    MappingTools,
    DeclarationProfiles,
    DeclarationTools,
}
impl ReferenceField {
    fn profiles(self) -> bool {
        matches!(
            self,
            Self::AdoptionProfiles | Self::MappingProfiles | Self::DeclarationProfiles
        )
    }
    fn multiple(self) -> bool {
        true
    }
    pub(super) fn action(self) -> &'static str {
        if self.profiles() {
            "Choose profiles"
        } else if self.multiple() {
            "Choose tools"
        } else {
            "Choose runtime"
        }
    }
    fn ids(self, draft: &str) -> Vec<String> {
        if self.multiple() {
            super::configuration::list(draft)
        } else {
            (!draft.is_empty())
                .then(|| draft.to_owned())
                .into_iter()
                .collect()
        }
    }
    fn draft(self, app: &App) -> Option<&str> {
        match self {
            Self::AdoptionProfiles => Some(app.shell.adoption.profiles.as_str()),
            Self::MappingProfiles | Self::MappingTools => {
                app.shell.configuration.as_ref()?.reference_value(self)
            }
            _ => app.tools_view.declaration.reference_value(self),
        }
    }
    fn apply(self, app: &mut App, value: String) {
        match self {
            Self::AdoptionProfiles
                if matches!(app.shell.overlay, Some(Overlay::Form(Form::Adopt))) =>
            {
                if app.shell.adoption.profiles != value.as_str() {
                    app.shell.adoption.profiles = value.into();
                    app.shell.form_feedback = None;
                }
            }
            Self::MappingProfiles | Self::MappingTools
                if matches!(app.shell.overlay, Some(Overlay::Form(Form::Configure))) =>
            {
                if let Some(draft) = &mut app.shell.configuration {
                    draft.set_reference(self, value);
                }
            }
            Self::DeclarationProfiles | Self::DeclarationTools
                if app.tab == Tab::Tools && app.tools_view.declaration_open =>
            {
                app.tools_view.declaration.set_reference(self, value);
            }
            _ => (),
        }
    }
    fn options(self, app: &App) -> Option<Vec<String>> {
        let data = app.data.as_ref()?;
        if self.profiles() {
            return Some(
                data.profile_declarations
                    .as_ref()?
                    .known()
                    .into_iter()
                    .collect(),
            );
        }
        let mut ids: Vec<_> = data
            .tools
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .map(|tool| tool.id.clone())
            .filter(|id| !self.is_self(app, id))
            .collect();
        ids.sort();
        Some(ids)
    }
    fn is_self(self, app: &App, id: &str) -> bool {
        self == Self::DeclarationTools && id == app.tools_view.declaration.fields[0].as_str()
    }
}
struct References {
    field: ReferenceField,
    options: Vec<String>,
    missing_start: usize,
    pending: Vec<String>,
    note: Option<&'static str>,
}
impl References {
    fn new(field: ReferenceField, app: &App) -> Option<Self> {
        let pending = field.ids(field.draft(app)?);
        let options = field.options(app);
        let note = match options.as_deref() {
            None if field.profiles() => Some("Profiles unavailable. Blank uses base."),
            None => Some("Tools unavailable. Open a repository with a readable manifest."),
            Some([]) if field == ReferenceField::MappingTools => {
                Some("No tools declared in this repository.")
            }
            Some([]) => Some("No other tools declared in this repository."),
            Some(_) if field.profiles() => Some("Blank uses base. Space toggles a profile."),
            Some(_) if field.multiple() => Some("Space toggles a tool."),
            _ => None,
        };
        let mut options = options.unwrap_or_default();
        let missing_start = options.len();
        for id in &pending {
            if !field.is_self(app, id) && !options.contains(id) {
                options.push(id.clone());
            }
        }
        Some(Self {
            field,
            options,
            missing_start,
            pending,
            note,
        })
    }
    fn toggle(&mut self, index: usize) {
        if let Some(id) = self.options.get(index) {
            if self.pending.contains(id) {
                self.pending.retain(|selected| selected != id);
            } else {
                self.pending.push(id.clone());
            }
        }
    }
    fn value(&self, index: usize) -> String {
        if !self.field.multiple()
            && let Some(id) = self.options.get(index)
        {
            id.clone()
        } else {
            self.pending.join(", ")
        }
    }
    fn rows(&self) -> Vec<(&str, &str)> {
        self.options
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let selected = self.pending.contains(id);
                let missing = index >= self.missing_start;
                let status = match (selected, missing) {
                    (true, true) => "Kept: missing",
                    (true, false) if !self.field.multiple() => "Current",
                    (true, false) => "Selected",
                    (false, true) => "Missing",
                    (false, false) => "",
                };
                (id.as_str(), status)
            })
            .collect()
    }
}
#[derive(Clone)]
enum Value {
    ClosureProvider(usize),
    NpmCandidate(usize),
    NpmLocation(std::path::PathBuf),
    NpmDefaultLocation,
    NpmCustomPaths(NpmPicker),
    NpmDiscoverPrefix,
    SaveProfile(String, dort_core::profiles::Choice),
    DeclarationProvider {
        field: usize,
        provider: &'static str,
    },
    ContentSource(ContentKind),
}

#[derive(Clone, Copy)]
enum ContentKind {
    Inline,
    File,
    New,
}
/// Template files the generated draft can reference. Dort reads only these paths.
struct Sources {
    rows: Vec<dort_core::template_files::Row>,
    current: Option<String>,
}

impl Sources {
    fn rows(&self) -> Vec<(String, String)> {
        self.rows
            .iter()
            .map(|row| {
                let mappings = match row.mappings {
                    1 => "1 mapping".to_string(),
                    count => format!("{count} mappings"),
                };
                (row.path.display().to_string(), mappings)
            })
            .collect()
    }

    fn note(&self) -> Option<&'static str> {
        if self.rows.is_empty() {
            Some("No template files to choose. Go back and choose New template file.")
        } else {
            Some("Enter reads the file into this draft. Esc keeps the draft unchanged.")
        }
    }

    fn selected(&self) -> usize {
        self.current
            .as_deref()
            .and_then(|current| {
                self.rows
                    .iter()
                    .position(|row| row.path.to_str() == Some(current))
            })
            .unwrap_or(0)
    }

    fn path(&self, index: usize) -> Option<String> {
        self.rows
            .get(index)
            .map(|row| row.path.display().to_string())
    }
}

struct Item {
    label: String,
    scope: String,
    value: Value,
}
enum Choices {
    Commands(Vec<Item>),
    Content(Vec<Item>),
    References(References),
    Sources(Sources),
    ScriptPicker(super::scripts::Picker),
    Paths(super::path_fields::Field, super::path_picker::Picker),
    SensitiveNames {
        ids: Vec<String>,
        confirmed: Vec<String>,
    },
}
pub(super) struct Choice {
    pub title: &'static str,
    pub topic: Topic,
    selected: usize,
    pub details: bool,
    scroll: u16,
    feedback: Option<&'static str>,
    choices: Choices,
}
impl Choice {
    fn new(title: &'static str, topic: Topic, choices: Choices, selected: usize) -> Self {
        Self {
            title,
            topic,
            selected,
            details: false,
            scroll: 0,
            feedback: None,
            choices,
        }
    }
    pub(super) fn script_picker(picker: super::scripts::Picker) -> Self {
        let selected = picker.selected();
        Self::new(
            picker.title(),
            Topic::Scripts,
            Choices::ScriptPicker(picker),
            selected,
        )
    }

    pub(super) fn paths(
        field: super::path_fields::Field,
        picker: super::path_picker::Picker,
    ) -> Self {
        Self::new(
            if picker.browser() {
                "Browse paths"
            } else {
                "Complete path"
            },
            Topic::PathPicker,
            Choices::Paths(field, picker),
            0,
        )
    }

    pub(in crate::tui) fn wheel_scroll(&mut self, code: KeyCode) {
        if self.details {
            match code {
                KeyCode::Down | KeyCode::PageDown => self.scroll = self.scroll.saturating_add(2),
                KeyCode::Up | KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(2),
                KeyCode::Home => self.scroll = 0,
                _ => (),
            }
            return;
        }
        let count = self.count();
        match code {
            KeyCode::PageDown | KeyCode::Down => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1))
            }
            KeyCode::PageUp | KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            _ => (),
        }
    }

    pub(super) fn path_picker(&self) -> Option<(&super::path_picker::Picker, usize)> {
        let Choices::Paths(_, picker) = &self.choices else {
            return None;
        };
        Some((picker, self.selected))
    }

    fn count(&self) -> usize {
        match &self.choices {
            Choices::Commands(items) => items.len(),
            Choices::Content(items) => items.len(),
            Choices::References(references) => references.options.len(),
            Choices::Sources(sources) => sources.rows.len(),
            Choices::ScriptPicker(picker) => picker.count(),
            Choices::Paths(_, picker) => picker.count(),
            Choices::SensitiveNames { ids, .. } => ids.len(),
        }
    }
    pub(super) fn edits_draft(&self) -> bool {
        matches!(
            &self.choices,
            Choices::Content(_)
                | Choices::References(_)
                | Choices::Sources(_)
                | Choices::ScriptPicker(_)
        )
    }
    pub(super) fn can_toggle(&self) -> bool {
        self.confirms_sensitive_names()
            || matches!(&self.choices, Choices::References(r) if r.field.multiple() && !r.options.is_empty())
            || matches!(&self.choices, Choices::ScriptPicker(picker) if picker.multiple() && picker.count() > 0)
    }
    pub(super) fn confirms_sensitive_names(&self) -> bool {
        matches!(self.choices, Choices::SensitiveNames { .. })
    }
    fn toggle(&mut self) {
        match &mut self.choices {
            Choices::References(references) if references.field.multiple() => {
                references.toggle(self.selected);
            }
            Choices::ScriptPicker(picker) => picker.toggle(self.selected),
            Choices::SensitiveNames { ids, confirmed } => {
                if let Some(id) = ids.get(self.selected) {
                    if confirmed.contains(id) {
                        confirmed.retain(|value| value != id);
                    } else {
                        confirmed.push(id.clone());
                    }
                }
                self.feedback = None;
            }
            _ => (),
        }
    }
    pub(super) fn click_row(&mut self, index: usize) {
        if !self.details && index < self.count() {
            self.selected = index;
            self.toggle();
        }
    }
    pub fn draw(
        &self,
        frame: &mut Frame,
        area: ratatui::layout::Rect,
        hits: &super::input::Hits,
        feedback: Option<&'static str>,
    ) {
        let mut area = area;
        if let Some((picker, _)) = self.path_picker() {
            let path = ui::inline(&picker.location().display().to_string());
            let width = usize::from(area.width);
            let location = if ui::cell_tail(&path, width).len() < path.len() {
                format!("...{}", ui::cell_tail(&path, width.saturating_sub(3)))
            } else {
                path
            };
            ui::chrome_prose(
                frame,
                ratatui::layout::Rect {
                    height: area.height.min(1),
                    ..area
                },
                &location,
                ui::heading(),
            );
            let heading = area.height.min(1);
            area.y += heading;
            area.height -= heading;
        }
        let source_rows = match &self.choices {
            Choices::Sources(sources) => sources.rows(),
            _ => Vec::new(),
        };
        let (rows, column, note): (Vec<(&str, &str)>, &'static str, Option<&'static str>) =
            match &self.choices {
                Choices::Commands(items) => (
                    items
                        .iter()
                        .map(|item| (item.label.as_str(), item.scope.as_str()))
                        .collect(),
                    "SCOPE",
                    None,
                ),
                Choices::Content(items) => (
                    items
                        .iter()
                        .map(|item| (item.label.as_str(), item.scope.as_str()))
                        .collect(),
                    "USE",
                    None,
                ),
                Choices::References(references) => (references.rows(), "STATUS", references.note),
                Choices::ScriptPicker(picker) => (picker.rows(), "STATUS", Some(picker.note())),
                Choices::SensitiveNames { ids, confirmed } => (
                    ids.iter()
                        .map(|id| {
                            (
                                id.as_str(),
                                if confirmed.contains(id) {
                                    "Confirmed"
                                } else {
                                    "Not confirmed"
                                },
                            )
                        })
                        .collect(),
                    "STATUS",
                    Some(
                        "Confirm each mapping only if it is safe to link. Space toggles confirmation.",
                    ),
                ),
                Choices::Paths(_, picker) => (picker.rows(), "TYPE", picker.note()),
                Choices::Sources(sources) => (
                    source_rows
                        .iter()
                        .map(|(path, mappings)| (path.as_str(), mappings.as_str()))
                        .collect(),
                    "MAPPINGS",
                    sources.note(),
                ),
            };
        ui::choice::draw(
            frame,
            area,
            hits,
            ui::choice::View {
                rows: &rows,
                column,
                described: matches!(self.choices, Choices::Content(_)),
                selected: self.selected,
                details: self.details,
                scroll: self.scroll,
                note,
                feedback: self.feedback.or(feedback),
            },
        );
    }
}
impl App {
    pub(in crate::tui) fn open_sensitive_name_choice(&mut self, ids: Vec<String>) {
        self.choice = Some(Choice::new(
            "Confirm sensitive-looking destination names",
            Topic::Managed,
            Choices::SensitiveNames {
                ids,
                confirmed: vec![],
            },
            0,
        ));
        self.hits.clear();
    }

    /// Explicit list of where a generated draft's template text comes from.
    pub(super) fn open_content_choice(&mut self) {
        let Some(draft) = &self.shell.generated else {
            return;
        };
        let selected = draft.content_index();
        self.choice = Some(Choice::new(
            "Template content",
            super::help::Topic::GeneratedContent,
            Choices::Content(vec![
                Item {
                    label: "In dort.toml".into(),
                    scope: "Short template stored with the mapping".into(),
                    value: Value::ContentSource(ContentKind::Inline),
                },
                Item {
                    label: "Existing template file".into(),
                    scope: "Use a file in templates/".into(),
                    value: Value::ContentSource(ContentKind::File),
                },
                Item {
                    label: "New template file".into(),
                    scope: "Create a file in templates/ and its mapping in one review".into(),
                    value: Value::ContentSource(ContentKind::New),
                },
            ]),
            selected,
        ));
        self.hits.clear();
    }

    /// Picker over the repository template files a generated draft can reference.
    pub(super) fn open_source_choice(&mut self, rows: Vec<dort_core::template_files::Row>) {
        let current = self
            .shell
            .generated
            .as_ref()
            .and_then(|draft| draft.source_path())
            .map(str::to_owned);
        let sources = Sources { rows, current };
        let selected = sources.selected();
        self.choice = Some(Choice::new(
            "Choose a template file",
            super::help::Topic::ChooseTemplateFile,
            Choices::Sources(sources),
            selected,
        ));
        self.hits.clear();
    }

    pub(super) fn open_profile_choice(&mut self, row: dort_core::profiles::Row) {
        use dort_core::profiles::Choice as P;
        let values = [P::Defaults, P::On, P::Off];
        self.choice = Some(Choice::new(
            "Choose saved profile setting",
            super::help::Topic::ProfileChoice,
            Choices::Commands(
                values
                    .into_iter()
                    .map(|value| Item {
                        label: value.label().into(),
                        scope: row.name.clone(),
                        value: Value::SaveProfile(row.name.clone(), value),
                    })
                    .collect(),
            ),
            values.iter().position(|v| *v == row.choice).unwrap_or(0),
        ));
    }

    pub(super) fn focused_reference(&self) -> Option<ReferenceField> {
        if !self.form_has_focus() {
            return None;
        }
        match self.form_page()? {
            "adopt" if self.shell.adoption.focused == AdoptionDraft::PROFILES_FIELD => {
                Some(ReferenceField::AdoptionProfiles)
            }
            "configuration" => self
                .shell
                .configuration
                .as_ref()
                .and_then(|d| d.reference_field(d.focus)),
            "declaration" => {
                let draft = &self.tools_view.declaration;
                if !draft.controls().contains(&draft.focus) {
                    return None;
                }
                tool_declaration::State::reference_field(draft.focus)
            }
            _ => None,
        }
    }
    fn focused_npm_settings_picker(&self) -> Option<NpmPicker> {
        if self.form_page() == Some("tool settings") && self.form_has_focus() {
            self.tools_view.settings.focused_picker()
        } else {
            None
        }
    }
    pub(super) fn npm_settings_picker_label(&self) -> Option<&'static str> {
        self.focused_npm_settings_picker().map(NpmPicker::label)
    }
    pub(super) fn open_control_choice(&mut self, control: ControlChoice) -> bool {
        if self.is_busy() || self.help.is_some() || self.more.is_some() || self.choice.is_some() {
            return false;
        }
        let control = if control == ControlChoice::Field {
            match self.focused_npm_settings_picker() {
                Some(NpmPicker::Runtime) => ControlChoice::InstallProvider,
                Some(NpmPicker::Location) => ControlChoice::NpmLocation,
                None => control,
            }
        } else {
            control
        };
        if control == ControlChoice::Field
            && let Some(field) = self.focused_reference()
        {
            if let Some(references) = References::new(field, self) {
                let selected = references
                    .pending
                    .first()
                    .and_then(|id| references.options.iter().position(|option| option == id))
                    .unwrap_or(0);
                self.choice = Some(Choice::new(
                    field.action(),
                    Topic::DraftReferences,
                    Choices::References(references),
                    selected,
                ));
                self.hits.clear();
            }
            return true;
        }
        if self.tab != Tab::Tools || self.shell.overlay.is_some() {
            return false;
        }
        let tools = &self.tools_view;
        let choice = if tools.settings_open
            && let Some((node, cli)) = tools.settings.npm_paths()
            && let Some(picker) = match control {
                ControlChoice::InstallProvider => Some(NpmPicker::Runtime),
                ControlChoice::NpmLocation => Some(NpmPicker::Location),
                ControlChoice::Field => None,
            } {
            let editor = tools.settings.editor.as_ref().expect("npm settings");
            let items = match picker {
                NpmPicker::Runtime => editor
                    .candidates
                    .iter()
                    .enumerate()
                    .map(|(index, candidate)| Item {
                        label: candidate.request.executable.display().to_string(),
                        scope: candidate.label.clone(),
                        value: Value::NpmCandidate(index),
                    })
                    .chain(std::iter::once(Item {
                        label: "Enter custom runtime".into(),
                        scope: "Edit the Node and npm CLI paths together".into(),
                        value: Value::NpmCustomPaths(picker),
                    }))
                    .collect(),
                NpmPicker::Location => {
                    let default = tools.settings.npm_default_location();
                    let mut items = vec![Item {
                        label: "Use runtime default".into(),
                        scope: if default.is_empty() {
                            "Follow the next detected runtime".into()
                        } else {
                            default.into()
                        },
                        value: Value::NpmDefaultLocation,
                    }];
                    items.extend(
                        editor
                            .locations
                            .iter()
                            .filter(|(path, _)| path != std::path::Path::new(default))
                            .map(|(path, status)| Item {
                                label: path.display().to_string(),
                                scope: status.clone(),
                                value: Value::NpmLocation(path.clone()),
                            }),
                    );
                    if !self.dry_run && !node.is_empty() && !cli.is_empty() {
                        items.push(Item {
                            label: "Run npm prefix discovery".into(),
                            scope: format!("{node} {cli} prefix --global (reads native default)"),
                            value: Value::NpmDiscoverPrefix,
                        });
                    }
                    items.push(Item {
                        label: "Enter custom location".into(),
                        scope: "Edit the install folder".into(),
                        value: Value::NpmCustomPaths(picker),
                    });
                    items
                }
            };
            Some(Choice::new(
                picker.label(),
                Topic::NpmSettings,
                Choices::Commands(items),
                0,
            ))
        } else if tools.install_open
            && tools.installation.mode == tools_install::Mode::CloseInputs
            && control == ControlChoice::InstallProvider
        {
            Some(Choice::new(
                "Choose package manager",
                super::help::Topic::CloseRecordProvider,
                Choices::Commands(
                    ["npm", "Homebrew"]
                        .iter()
                        .enumerate()
                        .map(|(index, label)| Item {
                            label: (*label).into(),
                            scope: "Saved inputs; nothing is retried.".into(),
                            value: Value::ClosureProvider(index),
                        })
                        .collect(),
                ),
                tools.installation.closure_provider(),
            ))
        } else if self.form_page() == Some("declaration")
            && self.form_has_focus()
            && tools.declaration.focus == PROVIDER_FIELD
            && control == ControlChoice::Field
        {
            let field = PROVIDER_FIELD;
            let options = [("Homebrew", "brew"), ("npm", "npm")];
            let selected = options
                .iter()
                .position(|(_, value)| *value == tools.declaration.fields[field].as_str())
                .unwrap_or(0);
            Some(Choice::new(
                "Package manager",
                super::help::Topic::DeclarationProvider,
                Choices::Commands(
                    options
                        .into_iter()
                        .map(|(label, provider)| Item {
                            label: label.into(),
                            scope: "Declaration only; no install".into(),
                            value: Value::DeclarationProvider { field, provider },
                        })
                        .collect(),
                ),
                selected,
            ))
        } else {
            None
        };
        if let Some(choice) = choice {
            self.choice = Some(choice);
            self.hits.clear();
            true
        } else {
            false
        }
    }
    pub(super) fn choice_key(&mut self, code: KeyCode) -> Option<super::actions::Task> {
        let page_rows = usize::from(self.hits.page_rows());
        let Some(choice) = &mut self.choice else {
            return None;
        };
        if let Choices::Paths(field, picker) = &mut choice.choices {
            if matches!(
                code,
                KeyCode::Enter
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Backspace
                    | KeyCode::Char(' ')
            ) {
                let field = *field;
                if let Some(patch) = picker.key(code, &mut choice.selected) {
                    self.choice = None;
                    self.hits.clear();
                    field.apply(self, patch);
                }
                return None;
            }
            if code == KeyCode::F(3) {
                return None;
            }
        }
        if code == KeyCode::F(3) {
            if choice.confirms_sensitive_names() {
                return None;
            }
            choice.details = !choice.details;
            choice.scroll = 0;
            return None;
        }
        if choice.details {
            match code {
                KeyCode::Esc => choice.details = false,
                KeyCode::Down => choice.scroll = choice.scroll.saturating_add(1),
                KeyCode::PageDown => {
                    choice.scroll = choice
                        .scroll
                        .saturating_add(page_rows.min(usize::from(u16::MAX)) as u16)
                }
                KeyCode::Up => choice.scroll = choice.scroll.saturating_sub(1),
                KeyCode::PageUp => {
                    choice.scroll = choice
                        .scroll
                        .saturating_sub(page_rows.min(usize::from(u16::MAX)) as u16)
                }
                KeyCode::Home => choice.scroll = 0,
                _ => (),
            }
            return None;
        }
        let count = choice.count();
        match code {
            KeyCode::Esc => self.choice = None,
            KeyCode::Char(' ') => choice.toggle(),
            KeyCode::Down | KeyCode::Tab => choice.selected = (choice.selected + 1) % count.max(1),
            KeyCode::Up | KeyCode::BackTab => {
                choice.selected = (choice.selected + count.saturating_sub(1)) % count.max(1)
            }
            KeyCode::Home => choice.selected = 0,
            KeyCode::End => choice.selected = count.saturating_sub(1),
            KeyCode::PageDown => {
                choice.selected = (choice.selected + page_rows).min(count.saturating_sub(1))
            }
            KeyCode::PageUp => choice.selected = choice.selected.saturating_sub(page_rows),
            KeyCode::F(2) | KeyCode::Char('k') => {
                choice.feedback = Some("Choose a value or cancel before opening another menu.")
            }
            KeyCode::Enter => {
                if let Choices::SensitiveNames { ids, confirmed } = &choice.choices
                    && ids.len() != confirmed.len()
                {
                    choice.feedback =
                        Some("Confirm every listed mapping, or press Esc to go back.");
                    return None;
                }
                if matches!(&choice.choices, Choices::Sources(sources) if sources.rows.is_empty()) {
                    choice.feedback = Some("Press Esc, then choose New template file.");
                    return None;
                }
                if let Choices::ScriptPicker(picker) = &choice.choices
                    && let Some(error) = picker.validation_error(choice.selected)
                {
                    choice.feedback = Some(error);
                    return None;
                }
                let choice = self.choice.take()?;
                self.hits.clear();
                let value = match choice.choices {
                    Choices::Commands(items) => items.get(choice.selected)?.value.clone(),
                    Choices::Paths(..) => unreachable!("path picker handles Enter"),
                    Choices::SensitiveNames { confirmed, .. } => {
                        return self.approve_preview_with_names(&confirmed);
                    }
                    Choices::Content(items) => {
                        let Some(Item {
                            value: Value::ContentSource(kind),
                            ..
                        }) = items.into_iter().nth(choice.selected)
                        else {
                            return None;
                        };
                        match kind {
                            ContentKind::Inline => {
                                self.shell.generated.as_mut()?.choose_inline_content();
                            }
                            ContentKind::New => {
                                self.shell.generated.as_mut()?.choose_new_content();
                            }
                            ContentKind::File => {
                                let Some(root) = self.template_repository() else {
                                    self.shell.form_feedback = Some((
                                        Form::Generated,
                                        "Open a registered repository to choose a template file."
                                            .into(),
                                    ));
                                    return None;
                                };
                                return Some(super::actions::Task::ListDraftSources(root));
                            }
                        }
                        return None;
                    }
                    Choices::ScriptPicker(picker) => {
                        self.scripts_page()?.apply_picker(&picker, choice.selected);
                        return None;
                    }
                    Choices::References(references) => {
                        references
                            .field
                            .apply(self, references.value(choice.selected));
                        return None;
                    }
                    Choices::Sources(sources) => {
                        let path = sources.path(choice.selected)?;
                        self.shell.generated.as_mut()?.choose_source(path.clone());
                        self.shell.form_feedback = None;
                        let root = self.template_repository()?;
                        return Some(super::actions::Task::ReadDraftSource(root, path.into()));
                    }
                };
                let paths = super::local_paths::LocalPaths {
                    home: &self.home,
                    launch: &self.launch_directory,
                };
                match value {
                    Value::SaveProfile(name, value) => {
                        let root = self.data.as_ref()?.repository.clone()?;
                        return Some(super::actions::Task::Profile(root, name, value));
                    }
                    Value::NpmCandidate(index) if self.tools_view.settings_open => {
                        self.tools_view.settings.choose_npm_runtime(index, paths);
                    }
                    Value::NpmLocation(path) if self.tools_view.settings_open => {
                        self.tools_view.settings.choose_npm_location(Some(&path));
                    }
                    Value::NpmDiscoverPrefix if self.tools_view.settings_open && !self.dry_run => {
                        return self.tools_view.settings.discover_prefix(paths);
                    }
                    Value::NpmDefaultLocation => {
                        self.tools_view.settings.choose_npm_location(None);
                    }
                    Value::NpmCustomPaths(picker) => {
                        self.tools_view.settings.edit_npm_paths(picker, paths);
                    }
                    Value::ClosureProvider(index) => {
                        self.tools_view.installation.choose_closure_provider(index)
                    }
                    Value::DeclarationProvider { field, provider }
                        if self.tools_view.declaration_open =>
                    {
                        self.tools_view.declaration.choose_provider(field, provider)
                    }
                    _ => (),
                }
            }
            _ => (),
        }
        None
    }
}
