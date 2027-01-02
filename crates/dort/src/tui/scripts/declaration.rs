//! Script declaration draft and the catalog of valid picker values.
use super::super::line_edit::LineEdit;
use dort_core::{
    Error, Manifest, Result,
    model::FileMode,
    scripts::{Declaration, ExecutionMode, Interpreter, Policy},
    template_files,
};
use ratatui::crossterm::event::KeyEvent;
use std::{collections::BTreeSet, path::PathBuf};

pub(super) const LABELS: [&str; 13] = [
    "Script ID (required)",
    "Source (required)",
    "Description (optional)",
    "Shell",
    "Policy",
    "Profiles (base by default)",
    "Required tools (optional)",
    "Required files (optional)",
    "Arguments",
    "Input files (optional)",
    "After (optional)",
    "Timeout seconds",
    "Execution",
];
pub(super) const PICKER_ROWS: &[usize] = &[1, 3, 4, 5, 6, 7, 9, 10, 12];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Source,
    Shell,
    Policy,
    Profiles,
    Tools,
    Files,
    Inputs,
    After,
    Execution,
}
impl Field {
    fn at(index: usize) -> Option<Self> {
        Some(match index {
            1 => Self::Source,
            3 => Self::Shell,
            4 => Self::Policy,
            5 => Self::Profiles,
            6 => Self::Tools,
            7 => Self::Files,
            9 => Self::Inputs,
            10 => Self::After,
            12 => Self::Execution,
            _ => return None,
        })
    }
    fn title(self) -> &'static str {
        match self {
            Self::Source => "Choose script source",
            Self::Shell => "Choose shell",
            Self::Policy => "Choose policy",
            Self::Profiles => "Choose profiles",
            Self::Tools => "Choose required tools",
            Self::Files => "Choose required files",
            Self::Inputs => "Choose input files",
            Self::After => "Choose preceding scripts",
            Self::Execution => "Choose script execution",
        }
    }
    fn multiple(self) -> bool {
        !matches!(
            self,
            Self::Source | Self::Shell | Self::Policy | Self::Execution
        )
    }
    fn current(self, d: &Declaration) -> Vec<String> {
        let paths = |p: &[PathBuf]| p.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        match self {
            Self::Execution => vec![match d.execution {
                ExecutionMode::Captured => "captured".into(),
                ExecutionMode::Terminal => "interactive terminal".into(),
            }],
            Self::Source => (!d.source.as_os_str().is_empty())
                .then(|| d.source.to_string_lossy().into_owned())
                .into_iter()
                .collect(),
            Self::Shell => vec![
                match d.interpreter {
                    Interpreter::Sh => "sh",
                    Interpreter::Bash => "bash",
                }
                .into(),
            ],
            Self::Policy => vec![
                match d.policy {
                    Policy::Manual => "manual",
                    Policy::OnChange => "on-change",
                }
                .into(),
            ],
            Self::Profiles => d.profiles.clone(),
            Self::Tools => d.requires.clone(),
            Self::Files => d.requires_files.clone(),
            Self::Inputs => paths(&d.inputs),
            Self::After => d.after.clone(),
        }
    }
    fn apply(self, d: &mut Declaration, values: Vec<String>) {
        match self {
            Self::Execution => {
                d.execution = if values.first().is_some_and(|v| v == "interactive terminal") {
                    ExecutionMode::Terminal
                } else {
                    ExecutionMode::Captured
                }
            }
            Self::Source => d.source = values.first().map(PathBuf::from).unwrap_or_default(),
            Self::Shell => {
                d.interpreter = if values.first().is_some_and(|v| v == "bash") {
                    Interpreter::Bash
                } else {
                    Interpreter::Sh
                }
            }
            Self::Policy => {
                d.policy = if values.first().is_some_and(|v| v == "on-change") {
                    Policy::OnChange
                } else {
                    Policy::Manual
                }
            }
            Self::Profiles => d.profiles = values,
            Self::Tools => d.requires = values,
            Self::Files => d.requires_files = values,
            Self::Inputs => d.inputs = values.into_iter().map(PathBuf::from).collect(),
            Self::After => d.after = values,
        }
    }
}

#[derive(Clone)]
pub(super) struct Catalog {
    profiles: Vec<String>,
    tools: Vec<String>,
    files: Vec<String>,
    scripts: Vec<Declaration>,
}
impl Catalog {
    pub(super) fn new(manifest: Manifest) -> Self {
        let mut tools = manifest.tools.into_iter().map(|t| t.id).collect::<Vec<_>>();
        tools.sort();
        let mut files = manifest
            .files
            .into_iter()
            .filter(|f| f.mode != FileMode::Secret)
            .map(|f| f.id)
            .collect::<Vec<_>>();
        files.sort();
        Self {
            profiles: manifest.profiles.known().into_iter().collect(),
            tools,
            files,
            scripts: manifest.scripts,
        }
    }

    fn choices(&self, field: Field, draft: &Draft, sources: &[template_files::Row]) -> Vec<String> {
        let d = &draft.values;
        let source_paths = || {
            sources
                .iter()
                .filter(|row| match field {
                    Field::Source => !d.inputs.contains(&row.path),
                    Field::Inputs => row.path != d.source,
                    _ => false,
                })
                .filter_map(|row| row.path.to_str().map(str::to_owned))
                .collect()
        };
        match field {
            Field::Source | Field::Inputs => source_paths(),
            Field::Shell => vec!["sh".into(), "bash".into()],
            Field::Execution => vec!["captured".into(), "interactive terminal".into()],
            Field::Policy if d.after.is_empty() => vec!["manual".into(), "on-change".into()],
            Field::Policy => vec!["on-change".into()],
            Field::Profiles => self.profiles.clone(),
            Field::Tools => self.tools.clone(),
            Field::Files => self.files.clone(),
            Field::After if d.policy == Policy::OnChange => {
                let id = draft.id.as_str();
                let mut options = self
                    .scripts
                    .iter()
                    .filter(|s| {
                        s.policy == Policy::OnChange && s.id != id && !self.depends_on(&s.id, id)
                    })
                    .map(|s| s.id.clone())
                    .collect::<Vec<_>>();
                options.sort();
                options
            }
            Field::After => vec![],
        }
    }

    /// Exclude a predecessor which already depends on this script.
    fn depends_on(&self, start: &str, target: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![start];
        while let Some(id) = pending.pop() {
            if id == target {
                return true;
            }
            if !seen.insert(id) {
                continue;
            }
            if let Some(script) = self.scripts.iter().find(|s| s.id == id) {
                pending.extend(script.after.iter().map(String::as_str));
            }
        }
        false
    }
}

/// Choice dialog payload. Exact paths and IDs are retained, not parsed from display text.
pub(in crate::tui) struct Picker {
    field: Field,
    options: Vec<String>,
    unavailable_start: usize,
    pending: Vec<String>,
    note: &'static str,
}
impl Picker {
    pub(in crate::tui) fn title(&self) -> &'static str {
        self.field.title()
    }
    pub(in crate::tui) fn count(&self) -> usize {
        self.options.len() + usize::from(self.field == Field::Source)
    }
    pub(super) fn creates_source(&self, index: usize) -> bool {
        self.field == Field::Source && index == self.options.len()
    }
    pub(in crate::tui) fn multiple(&self) -> bool {
        self.field.multiple()
    }
    pub(in crate::tui) fn selected(&self) -> usize {
        self.pending
            .first()
            .and_then(|v| self.options.iter().position(|o| o == v))
            .unwrap_or(0)
    }
    pub(in crate::tui) fn note(&self) -> &'static str {
        self.note
    }
    pub(in crate::tui) fn rows(&self) -> Vec<(&str, &str)> {
        let mut rows = self
            .options
            .iter()
            .enumerate()
            .map(|(i, option)| {
                let selected = self.pending.contains(option);
                let status = match (selected, i >= self.unavailable_start) {
                    (true, true) => "Selected · unavailable",
                    (false, true) => "Unavailable",
                    (true, false) if self.multiple() => "Selected",
                    (true, false) => "Current",
                    (false, false) => "",
                };
                (option.as_str(), status)
            })
            .collect::<Vec<_>>();
        if self.field == Field::Source {
            rows.push(("Create source…", "New file"));
        }
        rows
    }
    pub(in crate::tui) fn toggle(&mut self, index: usize) {
        if !self.multiple() {
            return;
        }
        if let Some(value) = self.options.get(index) {
            if self.pending.contains(value) {
                self.pending.retain(|v| v != value);
            } else if index < self.unavailable_start {
                self.pending.push(value.clone());
            }
        }
    }
    pub(in crate::tui) fn validation_error(&self, index: usize) -> Option<&'static str> {
        if self.creates_source(index) {
            None
        } else if self.field == Field::Inputs && self.pending.len() > 16 {
            Some("Choose up to 16 input files.")
        } else if !self.multiple() && index >= self.unavailable_start {
            Some("Choose an available value or press Esc.")
        } else {
            None
        }
    }

    pub(in crate::tui) fn can_apply(&self, index: usize) -> bool {
        self.validation_error(index).is_none()
    }
    pub(super) fn apply(&self, draft: &mut Draft, index: usize) {
        if self.creates_source(index) || !self.can_apply(index) {
            return;
        }
        let values = if self.multiple() {
            self.pending.clone()
        } else {
            vec![self.options[index].clone()]
        };
        self.field.apply(&mut draft.values, values);
    }
}

#[derive(Clone)]
pub(super) struct Draft {
    pub(super) before: Option<Declaration>,
    values: Declaration,
    id: LineEdit,
    description: LineEdit,
    args: Vec<LineEdit>,
    argument: usize,
    timeout: LineEdit,
    pub(super) focus: usize,
}
impl Draft {
    pub(super) fn new(before: Option<Declaration>) -> Self {
        let values = before.clone().unwrap_or(Declaration {
            id: String::new(),
            source: PathBuf::new(),
            description: None,
            interpreter: Interpreter::Sh,
            policy: Policy::Manual,
            execution: ExecutionMode::Captured,
            profiles: vec!["base".into()],
            requires: vec![],
            requires_files: vec![],
            args: vec![],
            inputs: vec![],
            after: vec![],
            timeout_seconds: 300,
        });
        Self {
            id: values.id.clone().into(),
            description: values.description.clone().unwrap_or_default().into(),
            args: values.args.iter().cloned().map(LineEdit::from).collect(),
            argument: 0,
            timeout: values.timeout_seconds.to_string().into(),
            focus: usize::from(before.is_some()),
            before,
            values,
        }
    }
    pub(super) fn picker(
        &self,
        catalog: &Catalog,
        sources: &[template_files::Row],
    ) -> Option<Picker> {
        let field = Field::at(self.focus)?;
        let pending = field.current(&self.values);
        let mut options = catalog.choices(field, self, sources);
        let note = match field {
            Field::Execution => {
                "Interactive terminal supports prompts. Terminal output is not captured or exported."
            }
            Field::Source if options.is_empty() => {
                "Choose Create source to add a file, then return to this declaration."
            }
            Field::Policy if !self.values.after.is_empty() => {
                "Clear preceding scripts before choosing manual."
            }
            Field::Profiles => "Blank uses base. Space toggles a profile; Enter applies.",
            Field::Inputs if !options.is_empty() => {
                "Choose up to 16 input files. Space toggles; Enter applies."
            }
            Field::After if self.values.policy != Policy::OnChange => {
                "Choose the on-change policy to add predecessors. Space removes existing choices."
            }
            Field::Inputs if options.is_empty() => "No other source files are available.",
            Field::Files if options.is_empty() => "No eligible files are declared.",
            Field::Tools if options.is_empty() => "No tools are declared.",
            Field::After if options.is_empty() => "No eligible preceding scripts.",
            _ if field.multiple() => {
                "Space toggles a choice. Enter applies the selection to the draft."
            }
            _ => "Enter applies the choice to the draft.",
        };
        let unavailable_start = options.len();
        for value in &pending {
            if !options.contains(value) {
                options.push(value.clone());
            }
        }
        Some(Picker {
            field,
            options,
            unavailable_start,
            pending,
            note,
        })
    }
    pub(super) fn picker_title(&self) -> Option<&'static str> {
        Field::at(self.focus).map(Field::title)
    }

    pub(super) fn focus_at(&mut self, index: usize) {
        self.focus = index.clamp(usize::from(self.before.is_some()), LABELS.len() - 1);
    }

    pub(super) fn move_focus(&mut self, forward: bool) {
        let first = usize::from(self.before.is_some());
        let count = LABELS.len() - first;
        let step = if forward { 1 } else { count - 1 };
        self.focus = first + (self.focus - first + step) % count;
    }
    fn text_field(&self) -> Option<&LineEdit> {
        match self.focus {
            0 => Some(&self.id),
            2 => Some(&self.description),
            8 => self.args.get(self.argument),
            11 => Some(&self.timeout),
            _ => None,
        }
    }
    fn text_field_mut(&mut self) -> Option<&mut LineEdit> {
        match self.focus {
            0 if self.before.is_none() => Some(&mut self.id),
            2 => Some(&mut self.description),
            8 => self.args.get_mut(self.argument),
            11 => Some(&mut self.timeout),
            _ => None,
        }
    }
    pub(super) fn cursor(&self) -> Option<usize> {
        self.text_field().map(LineEdit::cursor)
    }
    pub(super) fn edit(&mut self, key: KeyEvent) {
        if let Some(field) = self.text_field_mut() {
            field.key_limited(key, 4096);
        }
    }
    pub(super) fn paste(&mut self, text: &str) -> Result<()> {
        let Some(field) = self.text_field_mut() else {
            return Err(Error::Invalid(
                "Choose a value rather than typing here.".into(),
            ));
        };
        super::paste_field(field, text)
    }
    pub(super) fn display(&self) -> Vec<String> {
        (0..LABELS.len())
            .map(|index| {
                if let Some(field) = Field::at(index) {
                    let values = field.current(&self.values);
                    if values.is_empty() {
                        match field {
                            Field::Source => "Choose a source".into(),
                            Field::Profiles => "base (default)".into(),
                            _ => "None".into(),
                        }
                    } else {
                        values.join(", ")
                    }
                } else {
                    match index {
                        0 => self.id.as_str(),
                        2 => self.description.as_str(),
                        8 => self
                            .args
                            .get(self.argument)
                            .map_or("None · F3 adds an argument", LineEdit::as_str),
                        _ => self.timeout.as_str(),
                    }
                    .to_owned()
                }
            })
            .collect()
    }
    pub(super) fn dirty(&self) -> bool {
        let initial = Self::new(self.before.clone());
        self.values != initial.values
            || self.id.as_str() != initial.id.as_str()
            || self.description.as_str() != initial.description.as_str()
            || self.timeout.as_str() != initial.timeout.as_str()
            || self
                .args
                .iter()
                .map(LineEdit::as_str)
                .ne(initial.args.iter().map(LineEdit::as_str))
    }
    pub(super) fn set_source(&mut self, path: PathBuf) {
        self.values.source = path;
        self.focus = 1;
    }
    pub(super) fn group(&self) -> (usize, usize, &'static str) {
        if self.focus < 6 {
            (0, 6, "Basic")
        } else {
            (6, LABELS.len(), "Advanced · dependencies")
        }
    }
    pub(super) fn toggle_group(&mut self) {
        self.focus = if self.focus < 6 {
            6
        } else {
            usize::from(self.before.is_some())
        };
    }
    pub(super) fn argument_label(&self) -> String {
        if self.args.is_empty() {
            "Arguments (optional)".into()
        } else {
            format!(
                "Argument {} of {} (exact text)",
                self.argument + 1,
                self.args.len()
            )
        }
    }
    pub(super) fn argument_count(&self) -> usize {
        self.args.len()
    }
    pub(super) fn argument_key(&mut self, key: KeyEvent) -> bool {
        if self.focus != 8 {
            return false;
        }
        match key.code {
            ratatui::crossterm::event::KeyCode::F(3) if self.args.len() < 64 => {
                let index = self
                    .args
                    .len()
                    .min(self.argument + usize::from(!self.args.is_empty()));
                self.args.insert(index, LineEdit::default());
                self.argument = index;
            }
            ratatui::crossterm::event::KeyCode::F(5) if !self.args.is_empty() => {
                self.args.remove(self.argument);
                self.argument = self.argument.min(self.args.len().saturating_sub(1));
            }
            ratatui::crossterm::event::KeyCode::F(6) if !self.args.is_empty() => {
                self.argument = (self.argument + 1) % self.args.len();
            }
            _ => return false,
        }
        true
    }
    pub(super) fn invalid_field(&self) -> Option<(usize, &'static str)> {
        let id = self.id.as_str().trim();
        if id.len() > 128
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            Some((
                0,
                "Enter a script ID starting with a letter or digit (letters, digits, ., _, -).",
            ))
        } else if self.values.source.as_os_str().is_empty() {
            Some((1, "Choose a source file."))
        } else if !self
            .timeout
            .as_str()
            .parse::<u64>()
            .is_ok_and(|v| (1..=3600).contains(&v))
        {
            Some((11, "Enter a timeout from 1 to 3600 seconds."))
        } else {
            None
        }
    }
    pub(super) fn parse(&self) -> Result<Declaration> {
        if let Some((_, message)) = self.invalid_field() {
            return Err(Error::Invalid(message.into()));
        }
        let mut d = self.values.clone();
        d.id = self.id.as_str().trim().into();
        let description = self.description.as_str().trim();
        d.description = (!description.is_empty()).then(|| description.to_owned());
        d.args = self
            .args
            .iter()
            .map(|arg| arg.as_str().to_owned())
            .collect();
        d.timeout_seconds = self.timeout.as_str().parse().expect("validated timeout");
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Catalog, Vec<template_files::Row>) {
        let manifest = Manifest::parse(
            r#"
schema = 1
[profiles]
available = ["dev"]
[[tools]]
id = "editor"
[tools.install]
provider = "brew"
package = "neovim"
[[files]]
id = "config"
mode = "link"
source = "files/config"
target = "~/.config/example"
[[scripts]]
id = "first"
source = "scripts/first.sh"
policy = "on-change"
[[scripts]]
id = "dependent"
source = "scripts/dependent.sh"
policy = "on-change"
after = ["first"]
[[scripts]]
id = "manual"
source = "scripts/manual.sh"
"#,
        )
        .unwrap();
        let sources = [
            "scripts/input with spaces.txt",
            "scripts/new.sh",
            "scripts/first.sh",
        ]
        .into_iter()
        .map(|path| template_files::Row {
            path: path.into(),
            mappings: 0,
            editable: true,
        })
        .collect();
        (Catalog::new(manifest), sources)
    }

    fn choose(
        draft: &mut Draft,
        catalog: &Catalog,
        sources: &[template_files::Row],
        index: usize,
        value: &str,
    ) {
        draft.focus = index;
        let mut picker = draft.picker(catalog, sources).unwrap();
        let row = picker.options.iter().position(|v| v == value).unwrap();
        if picker.multiple() {
            picker.toggle(row);
        }
        picker.apply(draft, row);
    }

    #[test]
    fn execution_picker_is_opt_in_and_independent_of_policy() {
        let (catalog, sources) = fixture();
        let mut draft = Draft::new(None);
        assert_eq!(draft.values.execution, ExecutionMode::Captured);
        choose(&mut draft, &catalog, &sources, 12, "interactive terminal");
        assert_eq!(draft.values.execution, ExecutionMode::Terminal);
        assert_eq!(draft.values.policy, Policy::Manual);
        choose(&mut draft, &catalog, &sources, 4, "on-change");
        assert_eq!(draft.values.execution, ExecutionMode::Terminal);
        draft.focus = 12;
        assert!(draft.paste("arbitrary mode").is_err());
        choose(&mut draft, &catalog, &sources, 12, "captured");
        assert_eq!(draft.values.execution, ExecutionMode::Captured);
        assert_eq!(draft.values.policy, Policy::OnChange);
    }
    #[test]
    fn pickers_preserve_exact_paths_and_multiple_references() {
        let (catalog, sources) = fixture();
        let mut draft = Draft::new(None);
        draft.id = "new".into();
        draft.focus = 1;
        assert!(draft.parse().is_err());
        assert!(draft.paste("scripts/invalid.sh").is_err());
        choose(&mut draft, &catalog, &sources, 1, "scripts/new.sh");
        choose(&mut draft, &catalog, &sources, 3, "bash");
        choose(&mut draft, &catalog, &sources, 4, "on-change");
        choose(&mut draft, &catalog, &sources, 5, "dev");
        choose(&mut draft, &catalog, &sources, 6, "editor");
        choose(&mut draft, &catalog, &sources, 7, "config");
        choose(
            &mut draft,
            &catalog,
            &sources,
            9,
            "scripts/input with spaces.txt",
        );
        choose(&mut draft, &catalog, &sources, 10, "first");
        let saved = draft.parse().unwrap();
        assert_eq!(saved.source, PathBuf::from("scripts/new.sh"));
        assert_eq!(saved.interpreter, Interpreter::Bash);
        assert_eq!(saved.policy, Policy::OnChange);
        assert_eq!(saved.profiles, ["base", "dev"]);
        assert_eq!(saved.requires, ["editor"]);
        assert_eq!(saved.requires_files, ["config"]);
        assert_eq!(
            saved.inputs,
            [PathBuf::from("scripts/input with spaces.txt")]
        );
        assert_eq!(saved.after, ["first"]);
        draft.focus = 4;
        assert_eq!(
            draft.picker(&catalog, &sources).unwrap().options,
            ["on-change"]
        );
        draft.focus = 9;
        assert!(
            !draft
                .picker(&catalog, &sources)
                .unwrap()
                .options
                .contains(&"scripts/new.sh".into())
        );
    }

    #[test]
    fn predecessors_exclude_self_manual_and_cycle_and_cancel_is_local() {
        let (catalog, sources) = fixture();
        let first = catalog
            .scripts
            .iter()
            .find(|s| s.id == "first")
            .unwrap()
            .clone();
        let mut draft = Draft::new(Some(first));
        draft.focus = 10;
        assert_eq!(draft.picker(&catalog, &sources).unwrap().count(), 0);
        draft.focus = 5;
        let mut picker = draft.picker(&catalog, &sources).unwrap();
        let row = picker
            .options
            .iter()
            .position(|option| option == "dev")
            .unwrap();
        picker.toggle(row);
        drop(picker);
        assert_eq!(draft.parse().unwrap().profiles, ["base"]);
    }

    #[test]
    fn dirty_and_argument_list_are_exact() {
        let mut draft = Draft::new(None);
        assert!(!draft.dirty());
        draft.id = "new".into();
        draft.set_source("scripts/new.sh".into());
        draft.focus = 8;
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        draft.argument_key(key(KeyCode::F(3)));
        draft.paste("one two").unwrap();
        draft.argument_key(key(KeyCode::F(3)));
        draft.paste(r#"literal "quote""#).unwrap();
        draft.argument_key(key(KeyCode::F(3)));
        assert_eq!(
            draft.parse().unwrap().args,
            ["one two", r#"literal "quote""#, ""]
        );
        assert!(draft.dirty());
        let existing = Draft::new(Some(draft.parse().unwrap()));
        assert!(!existing.dirty());
    }

    #[test]
    fn missing_source_is_visible_but_not_selectable_as_new_value() {
        let (catalog, sources) = fixture();
        let existing = catalog
            .scripts
            .iter()
            .find(|s| s.id == "dependent")
            .unwrap()
            .clone();
        let mut draft = Draft::new(Some(existing));
        draft.focus = 1;
        let picker = draft.picker(&catalog, &sources).unwrap();
        assert_eq!(
            picker.rows().get(picker.count() - 2).copied(),
            Some(("scripts/dependent.sh", "Selected · unavailable"))
        );
        assert!(!picker.can_apply(picker.count() - 2));
        assert!(picker.creates_source(picker.count() - 1));
        assert_eq!(
            draft.parse().unwrap().source,
            PathBuf::from("scripts/dependent.sh")
        );
    }
}
