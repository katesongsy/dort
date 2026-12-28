//! Retained declaration form. The saved manifest is the source of truth.
use super::{
    actions::Task, choice::ReferenceField, components as ui, input::Target, line_edit::LineEdit,
};
use crate::services::declaration::Request;
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::Line,
};
use std::collections::BTreeMap;

pub(super) const PROVIDER_FIELD: usize = 3;
const LABELS: [&str; 6] = [
    "Tool ID",
    "Profiles (blank = base)",
    "Required tools",
    "Package manager",
    "Package",
    "Version (blank = default)",
];
#[derive(Default)]
pub struct State {
    pub fields: [LineEdit; 6],
    pub focus: usize,
    pub failure: Option<String>,
    pub(super) change: Option<dort_core::tools::declaration::Change>,
    advanced: bool,
    legacy_runtime: Option<String>,
    provider_drafts: BTreeMap<(usize, String), [LineEdit; 3]>,
    initial_fields: [String; 6],
}
fn list(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn tool_id_suggestion(package: &str) -> String {
    package
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_owned()
}
impl State {
    pub(super) fn dirty(&self) -> bool {
        self.fields
            .iter()
            .zip(&self.initial_fields)
            .any(|(field, original)| field.as_str() != original)
    }
    fn seed_baseline(&mut self) {
        self.initial_fields = self
            .fields
            .each_ref()
            .map(|field| field.as_str().to_owned());
    }
    pub(super) fn seed_installed(&mut self, seed: crate::services::installed_tools::Seed) {
        use dort_core::tools::inspection::Query;
        self.fields[0] = tool_id_suggestion(&seed.package).into();
        let i = PROVIDER_FIELD;
        self.fields[i] = match seed.query {
            Query::BrewFormulae => "brew",
            Query::NpmGlobals => "npm",
        }
        .into();
        self.fields[i + 1] = seed.package.into();
        if seed.query == Query::NpmGlobals {
            self.fields[i + 2] = seed.version.into();
        }
        self.seed_baseline();
    }
    pub(super) fn seed_tool(
        &mut self,
        tool: &dort_core::model::Tool,
        change: dort_core::tools::declaration::Change,
    ) {
        self.change = Some(change);
        self.focus = 1;
        self.fields[0] = tool.id.clone().into();
        self.fields[1] = tool.profiles.join(", ").into();
        self.fields[2] = tool.requires.join(", ").into();
        self.legacy_runtime = tool.install.runtime_tool.clone();
        if self.legacy_runtime.is_some() {
            self.advanced = true;
        }
        {
            let install = &tool.install;
            let i = PROVIDER_FIELD;
            self.fields[i] = match install.provider {
                dort_core::model::Provider::Brew => "brew",
                dort_core::model::Provider::Npm => "npm",
            }
            .into();
            self.fields[i + 1] = install.package.clone().into();
            self.fields[i + 2] = install.version.clone().unwrap_or_default().into();
        }
        self.seed_baseline();
    }
    pub fn controls(&self) -> Vec<usize> {
        let mut controls = if self.change.is_some() {
            vec![1]
        } else {
            vec![0, 1]
        };
        if self.advanced {
            controls.push(2);
        }
        controls.push(PROVIDER_FIELD);
        if self.fields[PROVIDER_FIELD..].iter().any(|s| !s.is_empty()) {
            controls.extend([4, 5]);
        }
        controls
    }
    const REFERENCES: [(usize, ReferenceField); 2] = [
        (1, ReferenceField::DeclarationProfiles),
        (2, ReferenceField::DeclarationTools),
    ];
    pub(super) fn reference_field(index: usize) -> Option<ReferenceField> {
        Self::REFERENCES
            .iter()
            .find_map(|&(row, field)| (row == index).then_some(field))
    }
    fn reference_index(field: ReferenceField) -> Option<usize> {
        Self::REFERENCES
            .iter()
            .find_map(|&(row, candidate)| (candidate == field).then_some(row))
    }
    pub(super) fn reference_value(&self, field: ReferenceField) -> Option<&str> {
        self.fields
            .get(Self::reference_index(field)?)
            .map(LineEdit::as_str)
    }
    pub(super) fn set_reference(&mut self, field: ReferenceField, value: String) {
        if let Some(row) = Self::reference_index(field)
            && self.fields[row] != value.as_str()
        {
            self.fields[row] = value.into();
            self.failure = None;
        }
    }
    pub(super) fn choose_provider(&mut self, field: usize, value: &'static str) {
        if field != PROVIDER_FIELD || self.fields[field] == value {
            return;
        }
        let current = std::array::from_fn(|i| self.fields[field + i].clone());
        self.provider_drafts
            .insert((field, self.fields[field].to_string()), current);
        let next = self
            .provider_drafts
            .get(&(field, value.into()))
            .cloned()
            .unwrap_or_else(|| [value.into(), LineEdit::default(), LineEdit::default()]);
        for (i, value) in next.into_iter().enumerate() {
            self.fields[field + i] = value;
        }
        self.focus = field;
        self.failure = None;
    }
    pub fn request(&self) -> dort_core::Result<Request> {
        if self.fields[0].trim().is_empty() {
            return Err(dort_core::Error::Invalid(
                "Enter a tool ID before reviewing.".into(),
            ));
        }
        let f = self.fields.each_ref().map(LineEdit::as_str);
        let install = serde_json::json!({
            "provider": f[PROVIDER_FIELD],
            "package": f[4],
            "version": (!f[5].is_empty()).then_some(&f[5])
        });
        let profiles = if self.fields[1].is_empty() {
            vec!["base".into()]
        } else {
            list(&self.fields[1])
        };
        let mut request = Request::parse(&serde_json::json!({"id":f[0], "profiles":profiles, "requires":list(&self.fields[2]), "install":install}).to_string())?;
        request.change = self.change;
        Ok(request)
    }
    pub fn prepare(&mut self) -> Option<Task> {
        match self.request() {
            Ok(r) => {
                self.failure = None;
                Some(Task::ToolDeclaration(r))
            }
            Err(e) => {
                self.focus = [0, 4]
                    .into_iter()
                    .find(|&i| {
                        self.fields[i].is_empty() && (i < 2 || !self.fields[i - 1].is_empty())
                    })
                    .unwrap_or(self.focus.min(5));
                self.failure = Some(super::actions::diagnostic(&e));
                None
            }
        }
    }
    pub fn key(&mut self, key: KeyEvent) -> Option<Task> {
        if self.change == Some(dort_core::tools::declaration::Change::Remove) {
            return if key.code == KeyCode::Enter {
                self.prepare()
            } else {
                None
            };
        }
        if key.code == KeyCode::F(4) {
            self.advanced = !self.advanced;
            if !self.advanced && self.focus == 2 {
                self.focus = 1;
            }
            return None;
        }
        let controls = self.controls();
        let position = controls.iter().position(|&i| i == self.focus).unwrap_or(0);
        match key.code {
            KeyCode::Tab | KeyCode::Down => self.focus = controls[(position + 1) % controls.len()],
            KeyCode::BackTab | KeyCode::Up => {
                self.focus = controls[(position + controls.len() - 1) % controls.len()]
            }
            KeyCode::Enter => return self.prepare(),
            _ if self.focus < 7
                && self.focus != PROVIDER_FIELD
                && Self::reference_field(self.focus).is_none()
                && !(self.focus == 0 && self.change.is_some()) =>
            {
                self.fields[self.focus].key(key);
                self.failure = None;
            }
            _ => (),
        }
        None
    }
    pub fn draw(&self, frame: &mut Frame, area: Rect, hits: &super::input::Hits) {
        use ratatui::crossterm::event::KeyModifiers;
        let key = |code| Target::Key(KeyEvent::new(code, KeyModifiers::NONE));
        if self.change == Some(dort_core::tools::declaration::Change::Remove) {
            let mut lines = vec![
                ui::metadata("Remove declaration", &self.fields[0]),
                Line::raw(
                    "Installed packages stay untouched. Review the exact manifest change before confirming.",
                ),
            ];
            if let Some(failure) = &self.failure {
                lines.push(ui::metadata("Problem", failure));
            }
            ui::reader::Reader::new(hits)
                .with_wheel(super::input::Wheel::Tools)
                .report(frame, area, "Remove declaration", lines.into(), 0, false);
            hits.present(ui::ActionButton {
                label: "Review removal",
                key: "Enter",
                target: Target::ToolDeclarationReview,
            });
            hits.present(ui::ActionButton {
                label: "Back",
                key: "Esc",
                target: Target::Back,
            });
            return;
        }
        let controls = self.controls();
        let fields: Vec<_> = controls
            .iter()
            .map(|&i| {
                let value = if i == PROVIDER_FIELD {
                    match self.fields[i].as_str() {
                        "" => "Choose package manager",
                        "brew" => "Homebrew",
                        "npm" => "npm",
                        other => other,
                    }
                } else {
                    &self.fields[i]
                };
                (LABELS[i], value)
            })
            .collect();
        let choices: Vec<_> = controls
            .iter()
            .enumerate()
            .filter_map(|(position, &i)| {
                (i == PROVIDER_FIELD || Self::reference_field(i).is_some()).then_some(position)
            })
            .collect();
        let editing = self.change.map(|_| {
            format!(
                "Tool {}: ID fixed; packages stay installed.{}",
                ui::inline(&self.fields[0]),
                self.legacy_runtime.as_ref().map(|id| format!(" Legacy runtime {} is ignored. Choose Required tools to retain its ordering.", ui::inline(id))).unwrap_or_default()
            )
        });
        let feedback = self
            .failure
            .as_deref()
            .map(|text| ui::Feedback {
                text,
                tone: ui::design::Tone::Error,
            })
            .or_else(|| {
                editing.as_deref().map(|text| ui::Feedback {
                    text,
                    tone: ui::design::Tone::Neutral,
                })
            })
            .or_else(|| {
                (!self.advanced && !self.fields[2].is_empty()).then_some(ui::Feedback {
                    text: "Dependencies are configured and included in review.",
                    tone: ui::design::Tone::Neutral,
                })
            })
            .or_else(|| self.dirty().then_some(ui::Feedback {
                text: "Unsaved declaration. Back retains it in this repository; reopen using Continue draft.",
                tone: ui::design::Tone::Neutral,
            }));
        ui::field_page(
            frame,
            area,
            &fields,
            controls.iter().position(|&i| i == self.focus).unwrap_or(0),
            hits,
            |i| Target::ToolDeclarationField(controls[i]),
            ui::FormActions {
                cursor: Some(self.fields[self.focus].cursor()),
                choices: &choices,
                toggles: &[],
                buttons: &[
                    ui::ActionButton {
                        label: "Review declaration",
                        key: "Enter",
                        target: Target::ToolDeclarationReview,
                    },
                    ui::ActionButton {
                        label: if self.advanced {
                            "Hide dependencies"
                        } else {
                            "Dependencies"
                        },
                        key: "F4",
                        target: key(KeyCode::F(4)),
                    },
                    ui::ActionButton {
                        label: "Back",
                        key: "Esc",
                        target: Target::Back,
                    },
                ],
                feedback,
            },
        );
    }
}
