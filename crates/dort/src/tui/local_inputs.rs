use super::{
    app::App,
    components as ui,
    forms::Command,
    input::{Target, Wheel},
    line_edit::LineEdit,
    navigation::ListViewport,
};
use crate::services::presentation::local_input_value;
use dort_core::{
    Error, Result,
    generated::{VALUE_LIMIT, local_inputs::Row},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    text::Text,
    widgets::{Cell, Row as TableRow},
};

use ui::collection::{Collection, Header, RowTargets};

pub(super) struct Panel {
    id: String,
    rows: Vec<Row>,
    selected: usize,
    viewport: ListViewport,
    scroll: u16,
    edit: Option<LineEdit>,
}

pub(super) struct Change {
    pub id: String,
    pub name: String,
    pub value: Option<String>,
}

impl Panel {
    pub fn new(id: String, rows: Vec<Row>) -> Self {
        Self {
            id,
            rows,
            selected: 0,
            viewport: ListViewport::default(),
            scroll: 0,
            edit: None,
        }
    }

    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    pub fn dirty(&self) -> bool {
        self.edit.as_deref().is_some_and(|edit| {
            self.rows[self.selected]
                .value
                .as_deref()
                .unwrap_or_default()
                != edit
        })
    }

    pub fn focus_at(&mut self, index: usize) {
        self.selected = index.min(self.rows.len().saturating_sub(1));
        self.scroll = 0;
    }

    pub fn begin_set(&mut self) {
        if let Some(row) = self.rows.get(self.selected) {
            self.edit = Some(row.value.clone().unwrap_or_default().into());
        }
    }

    pub fn back(&mut self) -> bool {
        self.edit.take().is_some()
    }

    pub fn change(&self, clear: bool) -> Option<Change> {
        let row = self.rows.get(self.selected)?;
        let value = if clear {
            if self.editing() || row.value.is_none() {
                return None;
            }
            None
        } else {
            Some(self.edit.as_ref()?.to_string())
        };
        Some(Change {
            id: self.id.clone(),
            name: row.name.clone(),
            value,
        })
    }

    pub fn key(&mut self, key: KeyEvent, page_rows: u16) -> Result<()> {
        if let Some(edit) = &mut self.edit {
            match key.code {
                KeyCode::Char(c)
                    if !c.is_control()
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.paste(c.encode_utf8(&mut [0; 4]))?;
                }
                _ => {
                    edit.key_limited(key, VALUE_LIMIT);
                }
            }
        } else {
            match key.code {
                KeyCode::Down | KeyCode::Tab => self.focus_at(self.selected.saturating_add(1)),
                KeyCode::Up | KeyCode::BackTab => self.focus_at(self.selected.saturating_sub(1)),
                KeyCode::Home => self.focus_at(0),
                KeyCode::End => self.focus_at(usize::MAX),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(page_rows.max(1)),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page_rows.max(1)),
                _ => (),
            }
        }
        Ok(())
    }

    pub(in crate::tui) fn wheel_scroll(&mut self, code: KeyCode) {
        if self.edit.is_some() {
            return;
        }
        match code {
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(3),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(3),
            _ => (),
        }
    }

    pub fn paste(&mut self, text: &str) -> Result<()> {
        let Some(edit) = &mut self.edit else {
            return Ok(());
        };
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(Error::Invalid("Use plain text for local inputs.".into()));
        }
        if text.len() > VALUE_LIMIT.saturating_sub(edit.len()) {
            return Err(Error::Invalid("Input exceeds 16 KiB.".into()));
        }
        edit.insert(text);
        Ok(())
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        let [heading, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        ui::prose(
            frame,
            heading,
            &format!("Local inputs: {}", self.id),
            ui::heading(),
        );
        let Some(row) = self.rows.get(self.selected) else {
            ui::prose(
                frame,
                body,
                "No local inputs declared. Edit the generated file to declare local names.",
                ui::muted(),
            );
            return;
        };
        let feedback = app
            .shell
            .form_feedback
            .as_ref()
            .map(|(_, text)| ui::Feedback {
                text,
                tone: ui::design::Tone::Attention,
            });
        if let Some(edit) = &self.edit {
            let [note, field] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(body);
            ui::prose(
                frame,
                note,
                "Blank sets an empty value. Stored on this machine. No secrets.",
                ui::muted(),
            );
            ui::field_page(
                frame,
                field,
                &[(&format!("local.{}", row.name), edit)],
                0,
                &app.hits,
                |i| Target::FormControl(i, false),
                ui::FormActions {
                    cursor: Some(edit.cursor()),
                    choices: &[],
                    toggles: &[],
                    buttons: &[ui::ActionButton {
                        label: "Review value",
                        key: app.draft_continue_key(),
                        target: Target::FormAction(Command::Submit),
                    }],
                    feedback,
                },
            );
        } else {
            app.presented("Set value", "Enter", Target::FormAction(Command::Submit));
            if row.value.is_some() {
                app.presented("Clear", "F6", Target::FormAction(Command::ClearLocalInput));
            }
            let list_height =
                (self.rows.len().saturating_add(1)).min(usize::from(body.height / 2).max(2)) as u16;
            let [list, details] =
                Layout::vertical([Constraint::Length(list_height), Constraint::Min(0)]).areas(body);
            app.shell.page_rows.set(details.height.max(1));
            let collection = Collection::new(
                [Constraint::Min(1), Constraint::Length(8)],
                Header::Heading(["Declared name", "Value"]),
            );
            let window =
                collection.window(list, &self.viewport, self.rows.len(), Some(self.selected));
            let rows = window.range.map(|i| {
                let row = &self.rows[i];
                let (status, style) = match row.value.as_deref() {
                    None => ("Unset", ui::note()),
                    Some("") => ("Empty", ui::warning()),
                    Some(_) => ("Set", ui::success()),
                };
                let name = ui::inline(&format!("local.{}", row.name));
                (
                    i,
                    TableRow::new([Cell::from(name), Cell::from(status).style(style)]),
                )
            });
            collection.draw(
                frame,
                list,
                rows,
                window.selection,
                RowTargets {
                    hits: &app.hits,
                    wheel: Some(Wheel::Choices),
                    target: |i| Target::FormControl(i, false),
                },
            );
            let style = match row.value.as_deref() {
                None => ui::note(),
                Some("") => ui::warning(),
                Some(_) => ui::success(),
            };
            let value = local_input_value(row.value.as_deref());
            let lines = Text::from(vec![
                ui::reader::section(&format!("local.{} on this machine", row.name)),
                ui::reader::field_styled("Value", &value, style),
            ]);
            ui::reader::Reader::new(&app.hits)
                .with_wheel(Wheel::Overlay)
                .wrapped(frame, details, lines, self.scroll);
        }
    }
}
