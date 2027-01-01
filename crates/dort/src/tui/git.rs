//! Read-only Git view. Patch content stays out of reports.
use super::workspace::Region;
use super::{actions::Task, components as ui, input::Target, line_edit::LineEdit};
use dort_core::git::{Git, Status, StatusEntry};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
};
use std::path::PathBuf;

mod metadata;
mod preview;
pub use preview::{Read as PreviewRead, Report as PreviewReport};

fn matches(entry: &StatusEntry, search: &super::inventory::Search) -> bool {
    search.matches(&format!(
        "Kind: {} | XY: {}\nPath: {:?}\nOriginal path: {:?}",
        entry.kind,
        entry.xy.as_deref().unwrap_or("-"),
        entry.path,
        entry.original_path
    ))
}

pub struct Read {
    root: PathBuf,
    executable: PathBuf,
}
impl Read {
    pub fn perform(self) -> dort_core::Result<Status> {
        Git::new(self.executable)?.status(&self.root)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DetailFocus {
    #[default]
    Patch,
    Metadata,
}

#[derive(Default)]
pub struct State {
    pub root: Option<PathBuf>,
    pub follows_files: bool,
    pub status: Option<Status>,
    pub draft: LineEdit,
    pub editing_root: bool,
    root_details: bool,
    pub search: super::inventory::Search,
    selected: usize,
    pub viewport: super::navigation::ListViewport,
    scroll: u16,
    detail_focus: DetailFocus,
    pub region: super::workspace::Region,
    preview: preview::State,
    page_rows: std::cell::Cell<u16>,
    awaiting_summary: bool,
}
impl State {
    pub fn new() -> Self {
        Self {
            follows_files: true,
            ..Self::default()
        }
    }
    pub fn text_entry(&self) -> bool {
        (self.editing_root && !self.root_details) || self.search.editing
    }
    pub fn leave_page(&mut self) {
        self.editing_root = false;
        self.root_details = false;
        self.search.editing = false;
        self.detail_focus = DetailFocus::Patch;
        self.region = Region::Queue;
        self.discard_preview();
    }
    pub fn discard_preview(&mut self) {
        self.preview.sync(None);
    }
    pub fn failed(&mut self) {
        if self.awaiting_summary {
            self.status = None;
        }
        self.awaiting_summary = false;
        self.discard_preview();
    }
    pub fn scope_changed(&mut self) {
        self.discard_preview();
        self.status = None;
        self.selected = 0;
        self.detail_focus = DetailFocus::Patch;
        self.region = Region::Queue;
        self.scroll = 0;
    }
    pub fn accept(&mut self, status: Status) {
        self.awaiting_summary = false;
        let old = self
            .status
            .as_ref()
            .and_then(|s| s.entries.get(self.selected));
        self.selected = old
            .and_then(|old| {
                status
                    .entries
                    .iter()
                    .position(|entry| entry.path == old.path)
            })
            .unwrap_or(self.selected)
            .min(status.entries.len().saturating_sub(1));
        self.status = Some(status);
        self.clamp();
    }
    pub fn request(&mut self, root: PathBuf, executable: PathBuf) -> Task {
        self.discard_preview();
        if self.root.as_ref() != Some(&root) {
            self.scope_changed();
        }
        self.root = Some(root.clone());
        self.awaiting_summary = true;
        Task::Git(Read { root, executable })
    }
    fn selection(&self) -> Option<preview::Selection> {
        if self.awaiting_summary || self.editing_root {
            return None;
        }
        let row = self.status.as_ref()?.entries.get(self.selected)?;
        if !self.search.query.is_empty() && !matches(row, &self.search) {
            return None;
        }
        let [index, worktree] = row.xy.as_ref()?.as_bytes() else {
            return None;
        };
        let change = |code| match code {
            b'.' | b'?' | b'!' => None,
            b'R' => Some(
                row.original_path
                    .clone()
                    .map_or(preview::Change::File, preview::Change::RenameFrom),
            ),
            _ => Some(preview::Change::File),
        };
        let (staged, unstaged) = (change(*index), change(*worktree));
        if staged.is_none() && unstaged.is_none() {
            return None;
        }
        Some(preview::Selection {
            root: self.root.clone()?,
            path: row.path.clone(),
            staged,
            unstaged,
        })
    }
    pub fn sync_preview(&mut self, enabled: bool) {
        if let Some(selection) = enabled.then(|| self.selection()).flatten() {
            self.preview.sync(Some(selection));
        } else {
            self.discard_preview();
        }
    }
    pub fn next_preview(&mut self, executable: PathBuf) -> Option<Task> {
        self.preview.next(executable).map(Task::GitPreview)
    }
    pub fn accept_preview(&mut self, report: PreviewReport) {
        self.preview.accept(report);
    }
    fn visible(&self) -> Vec<usize> {
        self.status
            .as_ref()
            .map(|status| {
                status
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| matches(entry, &self.search).then_some(index))
                    .collect()
            })
            .unwrap_or_default()
    }
    fn clamp(&mut self) {
        let visible = self.visible();
        if !visible.contains(&self.selected) {
            self.selected = visible.first().copied().unwrap_or(0);
        }
    }
    // None means the outer shell handles the key; Some(None) consumes it locally.
    pub fn key(
        &mut self,
        key: KeyEvent,
        paths: super::local_paths::LocalPaths<'_>,
        executable: &Result<PathBuf, String>,
    ) -> Option<Option<Task>> {
        if self.editing_root && self.root_details {
            match key.code {
                KeyCode::Esc | KeyCode::F(3) => self.root_details = false,
                code => {
                    super::components::reader::ScrollKeys::new(1, self.page_rows.get().max(1))
                        .apply(&mut self.scroll, code);
                }
            }
            return Some(None);
        }
        if self.editing_root {
            if key.code == KeyCode::F(3) {
                self.root_details = true;
                self.scroll = 0;
                return Some(None);
            }
            match key.code {
                KeyCode::Esc => self.editing_root = false,
                KeyCode::Enter if !self.draft.is_empty() => {
                    let root = paths.resolve(&self.draft);
                    self.scope_changed();
                    self.root = Some(root.clone());
                    self.follows_files = false;
                    self.editing_root = false;
                    if let Ok(executable) = executable {
                        return Some(Some(self.request(root, executable.clone())));
                    }
                }
                _ => self.draft.key(key),
            }
            return Some(None);
        }
        if self.search.editing {
            self.scroll = 0;
            self.search.key(key);
            self.clamp();
            return Some(None);
        }
        if self.region == Region::Details {
            match key.code {
                KeyCode::Esc => {
                    self.region = Region::Queue;
                    return Some(None);
                }
                KeyCode::Enter => {
                    if self.preview.available() {
                        self.detail_focus = match self.detail_focus {
                            DetailFocus::Patch => DetailFocus::Metadata,
                            DetailFocus::Metadata => DetailFocus::Patch,
                        };
                    }
                    return Some(None);
                }
                code if self.reading_patch() => {
                    if self.preview.scroll(code) || matches!(code, KeyCode::Left | KeyCode::Right) {
                        return Some(None);
                    }
                }
                code if self.scroll_details(code) => return Some(None),
                _ => (),
            }
        }
        match key.code {
            KeyCode::Char('/') => self.edit_filter(),
            KeyCode::Delete => self.clear_filter(),
            KeyCode::Up | KeyCode::Down => self.move_metadata(key.code == KeyCode::Up),
            KeyCode::Enter => {
                if self.status.is_none() {
                    self.editing_root = true;
                } else if self.has_selection() {
                    self.detail_focus = DetailFocus::Patch;
                    self.region = Region::Details;
                }
                self.scroll = 0;
            }
            _ => return None,
        }
        Some(None)
    }
    pub fn root_metadata(&self) -> bool {
        self.editing_root && self.root_details
    }
    pub fn browsing_details(&self) -> bool {
        self.region == Region::Details
    }
    pub(super) fn reading_patch(&self) -> bool {
        self.browsing_details()
            && self.detail_focus == DetailFocus::Patch
            && self.preview.available()
    }
    pub fn browsing_entries(&self) -> bool {
        self.region == Region::Queue && !self.editing_root
    }
    pub fn page_metadata(&mut self, backwards: bool, count: usize) {
        let visible = self.visible();
        let pos = visible
            .iter()
            .position(|&i| i == self.selected)
            .unwrap_or(0);
        let next = if backwards {
            pos.saturating_sub(count)
        } else {
            pos.saturating_add(count)
                .min(visible.len().saturating_sub(1))
        };
        if let Some(&index) = visible.get(next) {
            self.select_metadata(index);
        }
    }
    pub fn has_selection(&self) -> bool {
        self.visible().contains(&self.selected)
    }
    pub fn clear_filter(&mut self) {
        self.search.query.clear();
        self.clamp();
    }
    pub fn edit_filter(&mut self) {
        self.search.editing = true;
        self.detail_focus = DetailFocus::Patch;
        self.region = Region::Queue;
        self.scroll = 0;
    }
    pub fn inspect_metadata(&mut self) {
        if !self.editing_root {
            self.detail_focus = DetailFocus::Metadata;
            self.region = Region::Details;
            self.scroll = 0;
        }
    }
    pub fn select_metadata(&mut self, index: usize) {
        if !self.editing_root && self.visible().contains(&index) {
            self.selected = index;
            self.detail_focus = DetailFocus::Patch;
            self.region = Region::Queue;
            self.scroll = 0;
        }
    }
    pub fn move_metadata(&mut self, backwards: bool) {
        let visible = self.visible();
        let pos = visible
            .iter()
            .position(|&i| i == self.selected)
            .unwrap_or(0);
        let next = if backwards {
            pos.saturating_sub(1)
        } else {
            (pos + 1).min(visible.len().saturating_sub(1))
        };
        if let Some(&index) = visible.get(next) {
            self.select_metadata(index);
        }
    }
    fn scroll_details(&mut self, code: KeyCode) -> bool {
        super::components::reader::ScrollKeys::new(1, self.page_rows.get().max(1))
            .apply(&mut self.scroll, code)
    }
    pub fn scroll_metadata_details(&mut self, code: KeyCode) {
        self.detail_focus = DetailFocus::Metadata;
        super::components::reader::ScrollKeys::DETAILS.apply(&mut self.scroll, code);
    }
    pub fn scroll_patch(&mut self, code: KeyCode) {
        self.detail_focus = DetailFocus::Patch;
        self.preview.scroll(code);
    }
    pub fn draw(&self, frame: &mut Frame, area: Rect, busy: bool, hits: &super::input::Hits) {
        if self.editing_root {
            use ratatui::crossterm::event::KeyModifiers;
            hits.present(ui::ActionButton {
                label: if self.root_details {
                    "Fields"
                } else {
                    "Full draft"
                },
                key: "F3",
                target: Target::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
            });
            if self.root_details {
                self.page_rows.set(ui::reader::titled_pane_rows(area));
                ui::reader::Reader::new(hits).report(frame, area, "Git root draft", vec![ui::metadata("Full root draft", &self.draft), ratatui::text::Line::raw("Relative paths resolve from the launch directory. This draft is not saved and shows no patch content.")].into(), self.scroll, false);
                hits.present(ui::ActionButton {
                    label: "Back",
                    key: "Esc",
                    target: Target::Back,
                });
                return;
            }
            ui::field_page(
                frame,
                area,
                &[("Exact Git root", &self.draft)],
                0,
                hits,
                |_| Target::Key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE)),
                ui::FormActions {
                    cursor: Some(self.draft.cursor()),
                    choices: &[],
                    toggles: &[],
                    buttons: &[
                        ui::ActionButton {
                            label: "Read Git",
                            key: "Enter",
                            target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                        },
                        ui::ActionButton {
                            label: "Back",
                            key: "Esc",
                            target: Target::Back,
                        },
                    ],
                    feedback: Some(ui::Feedback {
                        text: "This selection applies to this session only.",
                        tone: ui::design::Tone::Neutral,
                    }),
                },
            );
        } else {
            let visible = self.visible();
            let rows = metadata::draw(
                frame,
                area,
                metadata::View {
                    hits,
                    root: self.root.as_deref(),
                    follows_files: self.follows_files,
                    status: self.status.as_ref(),
                    search: &self.search,
                    visible: &visible,
                    selected: self.selected,
                    viewport: &self.viewport,
                    detail_focus: self.detail_focus,
                    active: self.region,
                    preview: &self.preview,
                    scroll: self.scroll,
                    busy,
                    reading_status: self.awaiting_summary,
                },
            );
            self.page_rows.set(rows.max(1));
        }
    }
}
