use super::{
    actions::Task,
    app::{App, Tab},
    components as ui,
    forms::Command,
    input::{Target, Wheel},
    inventory::Page,
    shell::Action,
    template_buffer::TemplateBuffer,
    workspace::{Region, Scope, Workspace},
};
use crate::services::template_files as report;
use dort_core::{
    Error, Result,
    template_files::{Change, Row, Source},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    text::Text,
    widgets::Row as TableRow,
};
use std::path::{Path, PathBuf};
use ui::{
    collection::{Collection, Header, RowTargets},
    reader::{Reader, ReviewScroll, ReviewStage},
};

#[derive(Default)]
pub(super) struct Inventory {
    rows: Vec<Row>,
    selected: usize,
    root: Option<PathBuf>,
    /// Selected template text for the split preview: path and escaped report.
    preview: Option<(PathBuf, Text<'static>)>,
    reading: Option<PathBuf>,
}

impl Inventory {
    pub fn open(&mut self, root: &Path) {
        if self.root.as_deref() != Some(root) {
            self.replace(Vec::new());
            self.root = Some(root.to_owned());
        }
    }

    pub fn replace(&mut self, rows: Vec<Row>) {
        self.selected = self
            .rows
            .get(self.selected)
            .and_then(|selected| rows.iter().position(|row| row.path == selected.path))
            .unwrap_or(0);
        self.rows = rows;
        // A written file invalidates the pane; the next read replaces it.
        self.preview = None;
        self.reading = None;
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows.len().saturating_sub(1));
    }

    #[cfg(test)]
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    fn selected_row(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    /// Path the split preview shows, if the selected row loads.
    fn preview_path(&self) -> Option<&Path> {
        self.rows.get(self.selected).map(|row| row.path.as_path())
    }

    fn holds(&self, path: &Path) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|(selected, _)| selected == path)
    }

    /// Accept one preview read. Late reads for another row are kept and ignored.
    pub fn accept_preview(&mut self, path: PathBuf, source: std::result::Result<Source, String>) {
        if self.reading.as_deref() == Some(path.as_path()) {
            self.reading = None;
        }
        let text = match source {
            Ok(source) => ui::review_text(&report::show(&source)),
            Err(error) => Text::from(super::views::safe(&error)),
        };
        self.preview = Some((path, text));
    }

    pub fn key(&mut self, key: KeyEvent, root: PathBuf, page: usize) -> Option<Task> {
        if !key.modifiers.is_empty() && key.modifiers != KeyModifiers::SHIFT {
            return None;
        }
        let index = match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.selected.saturating_add(1),
            KeyCode::Char('k') | KeyCode::Up => self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected.saturating_add(page),
            KeyCode::PageUp => self.selected.saturating_sub(page),
            KeyCode::Home => 0,
            KeyCode::End | KeyCode::Char('G') => usize::MAX,
            KeyCode::Enter => {
                return self
                    .selected_row()
                    .map(|r| Task::ShowTemplate(root, r.path.clone()));
            }
            KeyCode::Char('d') => {
                return self
                    .selected_row()
                    .filter(|r| r.editable)
                    .map(|r| Task::ReviewTemplateDelete(root, r.path.clone()));
            }
            _ => return None,
        };
        self.select(index);
        None
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        if !app.registered_repository() {
            ui::prose(
                frame,
                area,
                "Choose a registered repository to open templates.",
                ui::muted(),
            );
            return;
        }
        app.presented("New template file", "s", key_target(KeyCode::Char('s')));
        app.presented("Refresh", "F5", key_target(KeyCode::F(5)));
        if self.rows.is_empty() {
            app.presented(
                Action::HostValues.label(),
                "i",
                Target::Action(Action::HostValues),
            );
            ui::prose(
                frame,
                area,
                "No template files to show. To create and use one, choose New template file in a generated file draft.",
                ui::muted(),
            );
            return;
        }
        app.presented("View source", "Enter", key_target(KeyCode::Enter));
        if self.selected_row().is_some_and(|row| row.editable) {
            app.presented("Delete", "d", key_target(KeyCode::Char('d')));
        }
        app.presented(
            Action::HostValues.label(),
            "i",
            Target::Action(Action::HostValues),
        );
        let active = Region::from_details(app.inventory.details);
        let workspace = Workspace::new(
            Scope::Files(Page::Templates),
            area,
            active,
            self.selected_row().is_some(),
        );
        workspace.bind(&app.hits);
        if let Some(pane) = workspace.details {
            self.draw_preview(frame, pane, active == Region::Details, app);
        }
        if active == Region::Details {
            app.presented("Back", "Esc", Target::Back);
        }
        let Some(area) = workspace.queue else {
            return;
        };
        let collection = Collection::new(
            [
                Constraint::Min(12),
                Constraint::Length(8),
                Constraint::Length(10),
            ],
            Header::Heading(["Template path", "Mappings", "Access"]),
        );
        let window = collection.window(
            area,
            app.inventory.viewport(app.files_page),
            self.rows.len(),
            Some(self.selected),
        );
        let rows = window.range.map(|i| {
            let row = &self.rows[i];
            (
                i,
                TableRow::new([
                    ui::inline(&row.path.display().to_string()),
                    row.mappings.to_string(),
                    if row.editable {
                        "Editable"
                    } else {
                        "Read only"
                    }
                    .into(),
                ]),
            )
        });
        collection.draw(
            frame,
            area,
            rows,
            window.selection,
            RowTargets {
                hits: &app.hits,
                wheel: Some(Wheel::Choices),
                target: Target::Row,
            },
        );
    }
}

fn key_target(code: KeyCode) -> Target {
    Target::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

impl Inventory {
    /// Split reader for the selected template. Narrow terminals keep Enter-then-view.
    fn draw_preview(&self, frame: &mut Frame, area: Rect, focused: bool, app: &App) {
        let body = self
            .preview
            .as_ref()
            .filter(|(path, _)| Some(path.as_path()) == self.preview_path())
            .map(|(_, text)| text.clone())
            .unwrap_or_else(|| Text::from("Reading selected template..."));
        Reader::new(&app.hits).with_wheel(Wheel::Overlay).report(
            frame,
            area,
            "Template source",
            body,
            app.details_scroll,
            focused,
        );
    }
}

/// Read the selected template for the split preview when the row changes.
pub fn next(app: &mut App) -> Option<Task> {
    let quiet = app.tab == Tab::Files
        && app.files_page == Page::Templates
        && app.shell.overlay.is_none()
        && app.help.is_none()
        && app.more.is_none()
        && app.choice.is_none()
        && app.preview.is_none()
        && app.error.is_none()
        && !app.is_busy()
        && !app.result.visible
        && !app.should_quit();
    let (width, height) = app.viewport();
    if !quiet || !super::workspace::splits(Rect::new(0, 0, width, height)) {
        return None;
    }
    let path = app.templates.preview_path()?.to_owned();
    if app.templates.holds(&path) || app.templates.reading.as_deref() == Some(path.as_path()) {
        return None;
    }
    let root = app.template_repository()?;
    app.templates.reading = Some(path.clone());
    app.details_scroll = 0;
    Some(Task::PreviewTemplate(root, path))
}

pub(super) enum Screen {
    Source {
        source: Source,
        text: Text<'static>,
        scroll: ReviewScroll,
    },
    Draft(Draft),
}

impl Screen {
    pub fn view(source: Source) -> Self {
        let text = super::template_syntax::source(&report::show(&source));
        Self::Source {
            source,
            text,
            scroll: ReviewScroll::default(),
        }
    }

    pub fn draft(&self) -> Option<&Draft> {
        match self {
            Self::Draft(draft) => Some(draft),
            _ => None,
        }
    }

    pub fn draft_mut(&mut self) -> Option<&mut Draft> {
        match self {
            Self::Draft(draft) => Some(draft),
            _ => None,
        }
    }

    pub fn source(&self) -> Option<&Source> {
        match self {
            Self::Source { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn submit(&mut self, root: PathBuf) -> Option<Task> {
        match self {
            Self::Source { source, .. } if source.row().editable => {
                *self = Self::Draft(Draft::new(Change::Edit(source.clone())));
                None
            }
            Self::Draft(draft) => Some(Task::ReviewTemplate(
                root,
                Box::new(match &draft.change {
                    Change::Create(path) => Change::Create(path.clone()),
                    Change::Edit(source) | Change::Delete(source) => Change::Edit(source.clone()),
                }),
                draft.buffer.text().to_owned(),
            )),
            _ => None,
        }
    }

    pub fn key(&mut self, key: KeyEvent, focused: bool, hits: &super::input::Hits) -> Result<()> {
        match self {
            Self::Source { scroll, .. } => scroll.key(hits, ReviewStage::TemplateSource, key.code),
            Self::Draft(draft) if focused => draft.key(key)?,
            _ => (),
        }
        Ok(())
    }

    pub fn focus_at(&mut self, index: usize) {
        if let Self::Draft(draft) = self {
            draft.content = index != 0 || matches!(draft.change, Change::Edit(_));
        }
    }

    pub fn paste(&mut self, text: &str) -> Result<()> {
        match self {
            Self::Draft(draft) if draft.content => draft.buffer.paste(text),
            Self::Draft(draft) => {
                if text.chars().any(char::is_control) {
                    return Err(Error::Invalid(
                        "Use a single line for the template path.".into(),
                    ));
                }
                draft.append_path(text)
            }
            _ => Ok(()),
        }
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        match self {
            Self::Source {
                source,
                text,
                scroll,
            } => {
                if source.row().editable {
                    app.presented(
                        "Edit template file",
                        "Enter",
                        Target::FormAction(Command::Submit),
                    );
                    app.presented("Delete template file", "d", key_target(KeyCode::Char('d')));
                }
                Reader::new(&app.hits).with_wheel(Wheel::Overlay).review(
                    frame,
                    area,
                    Some("Template source"),
                    text,
                    ReviewStage::TemplateSource,
                    scroll,
                );
            }
            Self::Draft(draft) => draft.draw(frame, area, app),
        }
    }
}

const NEW_PATH: &str = "templates/";

pub(super) struct Draft {
    change: Change,
    buffer: TemplateBuffer,
    path_cursor: super::line_edit::Cursor,
    content: bool,
}

impl Draft {
    pub fn create() -> Self {
        Self::new(Change::Create(NEW_PATH.into()))
    }

    fn new(change: Change) -> Self {
        let (text, content) = match &change {
            Change::Create(_) => (String::new(), false),
            Change::Edit(source) | Change::Delete(source) => (source.text().to_owned(), true),
        };
        Self {
            change,
            buffer: TemplateBuffer::new(text),
            path_cursor: Default::default(),
            content,
        }
    }

    pub fn dirty(&self) -> bool {
        match &self.change {
            Change::Create(path) => path.as_os_str() != NEW_PATH || !self.buffer.text().is_empty(),
            Change::Edit(source) | Change::Delete(source) => source.text() != self.buffer.text(),
        }
    }

    /// The template text field owns the keys, so an external editor can run.
    pub fn editing_content(&self) -> bool {
        self.content
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn replace(&mut self, text: String) {
        self.buffer.replace(text);
        self.content = true;
    }

    pub(super) fn path_input(&self) -> Option<(&str, usize)> {
        if self.content {
            return None;
        }
        let Change::Create(path) = &self.change else {
            return None;
        };
        let text = path.to_str()?;
        Some((text, self.path_cursor.at(text)))
    }

    pub(super) fn apply_path(&mut self, patch: super::path_picker::Patch) {
        if let Change::Create(path) = &mut self.change {
            let mut value = path.to_string_lossy().into_owned();
            self.path_cursor
                .replace(&mut value, patch.range, &patch.text);
            *path = value.into();
        }
    }

    fn append_path(&mut self, suffix: &str) -> Result<()> {
        if let Change::Create(path) = &mut self.change {
            let mut value = path.to_string_lossy().into_owned();
            if value.len() + suffix.len() > 4096 {
                return Err(Error::Invalid("Template path is too long.".into()));
            }
            self.path_cursor.insert(&mut value, suffix);
            *path = value.into();
        }
        Ok(())
    }

    fn key(&mut self, key: KeyEvent) -> Result<()> {
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            if matches!(self.change, Change::Create(_)) {
                self.content = !self.content;
            }
        } else if self.content {
            self.buffer.key(key)?;
        } else if let Change::Create(path) = &mut self.change {
            let mut value = path.to_string_lossy().into_owned();
            self.path_cursor.key(&mut value, key, 4096);
            *path = value.into();
        }
        Ok(())
    }

    fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        let mut buttons = vec![ui::ActionButton {
            label: "Review template file",
            key: app.draft_continue_key(),
            target: Target::FormAction(Command::Submit),
        }];
        if self.editing_content() {
            buttons.push(ui::ActionButton {
                label: "Open in editor",
                key: "F5",
                target: Target::FormAction(Command::OpenTemplateEditor),
            });
        }
        let controls = ui::FormActions {
            cursor: None,
            choices: &[],
            toggles: &[],
            buttons: &buttons,
            feedback: app
                .shell
                .form_feedback
                .as_ref()
                .map(|(_, text)| ui::Feedback {
                    text,
                    tone: ui::design::Tone::Attention,
                }),
        };
        let area = ui::action_bar(frame, area, &app.hits, controls);
        let [path_area, content] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        let focused = app.form_has_focus();
        match &self.change {
            Change::Create(path) => {
                let value = path.to_string_lossy();
                ui::design::filter_cursor(
                    frame,
                    path_area,
                    "Path",
                    &value,
                    (focused && !self.content).then(|| self.path_cursor.at(&value)),
                );
                app.hits.click(path_area, Target::FormControl(0, false));
            }
            Change::Edit(source) => ui::prose(
                frame,
                path_area,
                &format!(
                    "Edit {}",
                    ui::inline(&source.row().path.display().to_string())
                ),
                ui::heading(),
            ),
            Change::Delete(_) => (),
        }
        let block = ui::pane("Template", focused && self.content);
        let inner = if content.height >= 3 {
            let inner = block.inner(content);
            frame.render_widget(block, content);
            inner
        } else {
            content
        };
        if !content.is_empty() {
            app.hits.click(content, Target::FormControl(1, false));
            self.buffer.draw(frame, inner, focused && self.content);
        }
    }
}
