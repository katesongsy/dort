use super::{App, Tab};
use crate::tui::{
    actions::Task,
    components::approval::Approval,
    inventory::Page as FilesPage,
    recovery::{EventCopies, Page},
    shell::{Form, Overlay},
    workspace::Region,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;

impl App {
    pub(in crate::tui) fn go_files_page(&mut self, page: FilesPage) {
        let changed = self.tab != Tab::Files || self.files_page != page;
        self.go_tab(Tab::Files);
        if changed {
            self.files_page = page;
            self.inventory.group = None;
            self.inventory.details = false;
            self.inventory.mark_refusal = None;
            self.content.clear();
            self.details_scroll = 0;
        }
        self.clamp_file_selection();
    }
    pub fn file_selection(&self) -> usize {
        self.inventory.group.unwrap_or(match self.files_page {
            FilesPage::Managed => self.selected,
            FilesPage::Discover => self.candidate_selected,
            FilesPage::Generated => self.inventory.generated_selected,
            FilesPage::Templates => 0,
        })
    }
    pub fn file_rows_empty(&self) -> bool {
        if self.discovering() {
            crate::tui::discovery_tree::snapshot(self)
                .matching
                .is_empty()
        } else {
            self.visible_file_rows().is_empty()
        }
    }
    pub fn visible_file_rows(&self) -> Arc<[usize]> {
        match self.files_page {
            FilesPage::Managed => crate::tui::tree::managed(self).matching.clone(),
            FilesPage::Discover => crate::tui::discovery_tree::snapshot(self).matching.clone(),
            page => {
                let search = self.inventory.search(page);
                let generated = page == FilesPage::Generated;
                self.data
                    .as_ref()
                    .map(|d| {
                        d.files
                            .iter()
                            .enumerate()
                            .filter(|(i, row)| {
                                d.is_template(*i) == generated
                                    && (search.matches(&row.0)
                                        || if generated {
                                            d.managed.get(*i).is_some_and(|file| {
                                                search.matches(&file.target.to_string_lossy())
                                                    || file.source.as_ref().is_some_and(|path| {
                                                        search.matches(&path.to_string_lossy())
                                                    })
                                            })
                                        } else {
                                            search.matches(&row.1)
                                        })
                            })
                            .map(|(i, _)| i)
                            .collect()
                    })
                    .unwrap_or_default()
            }
        }
    }
    pub(super) fn clamp_file_selection(&mut self) {
        if self.tab != Tab::Files {
            return;
        }
        let visible = crate::tui::tree::visible(self);
        let old = self.file_selection();
        let next = if crate::tui::tree::position(self, old).is_some() {
            Some(old)
        } else {
            visible.first().map(|n| n.key)
        };
        self.inventory.group = None;
        if let Some(key) = next {
            crate::tui::tree::select(self, key);
        }
    }
    pub(super) fn move_file_selection(&mut self, backwards: bool) {
        self.move_files(backwards, 1);
    }
    pub(super) fn move_files(&mut self, backwards: bool, count: usize) {
        self.details_scroll = 0;
        let visible = crate::tui::tree::visible(self);
        let position = crate::tui::tree::position(self, self.file_selection()).unwrap_or(0);
        let next = if backwards {
            position.saturating_sub(count)
        } else {
            position
                .saturating_add(count)
                .min(visible.len().saturating_sub(1))
        };
        if let Some(node) = visible.get(next) {
            crate::tui::tree::select(self, node.key);
        }
    }
    pub fn visible_history_rows(&self) -> Vec<usize> {
        match self.history.page {
            Page::History => self
                .data
                .as_ref()
                .and_then(|d| d.operation_history.as_ref())
                .into_iter()
                .flat_map(|log| &log.entries)
                .enumerate()
                .filter(|(_, row)| row.matches(|value| self.history.search.matches(value)))
                .map(|(i, _)| i)
                .collect(),
            Page::Interruptions => self
                .data
                .as_ref()
                .filter(|d| d.history_error.is_none())
                .into_iter()
                .flat_map(|d| &d.history)
                .enumerate()
                .filter(|(_, row)| {
                    row.blocks_writes() && crate::tui::recovery::matches(&self.history.search, row)
                })
                .map(|(i, _)| i)
                .collect(),
        }
    }
    pub fn event_selection(&self) -> Option<&crate::services::history::Entry> {
        if self.history.page != Page::History {
            return None;
        }
        let entry = self
            .data
            .as_ref()?
            .operation_history
            .as_ref()?
            .entries
            .get(self.selected)?;
        entry
            .matches(|value| self.history.search.matches(value))
            .then_some(entry)
    }
    pub fn history_selection(&self) -> Option<&dort_core::journal::Diagnosis> {
        if self.history.finder.is_some() {
            return None;
        }
        let data = self.data.as_ref()?;
        match self.history.page {
            Page::History => {
                let entry = self.event_selection()?;
                let [key] = entry.journals.as_slice() else {
                    return None;
                };
                data.history.iter().find(|r| {
                    r.repository_id == key.repository_id && r.transaction_id == key.transaction_id
                })
            }
            Page::Interruptions if self.visible_history_rows().contains(&self.selected) => {
                data.history.get(self.selected)
            }
            _ => None,
        }
    }
    pub(in crate::tui) fn event_copies(&self) -> Option<&EventCopies> {
        let copies = self.history.copies.as_ref()?;
        (self.tab == Tab::Recovery
            && self.history.region == Region::Details
            && self.event_selection()?.id == copies.id)
            .then_some(copies)
    }

    pub(super) fn focus_history(&mut self, region: Region) -> Option<Task> {
        if self.history.region == region {
            return None;
        }
        if region == Region::Details && !self.visible_history_rows().contains(&self.selected) {
            return None;
        }
        self.history.region = region;
        if region == Region::Details && self.event_copies().is_none() {
            let event = self
                .event_selection()
                .filter(|entry| entry.may_have_copies())?;
            return Some(Task::EventCopies(Box::new(event.clone())));
        }
        None
    }

    pub(super) fn select_saved_copy(&mut self, index: usize) {
        if let Some(finder) = &mut self.history.finder {
            if finder.visible_rows().contains(&index) {
                finder.selected = index;
            }
        } else if self
            .event_copies()
            .is_some_and(|copies| index < copies.read.rows.len())
        {
            self.history.copies.as_mut().unwrap().selected = index;
        }
    }

    pub(super) fn move_saved_copy(&mut self, backwards: bool) -> bool {
        let Some(copies) = self
            .event_copies()
            .filter(|copies| !copies.read.rows.is_empty())
        else {
            return false;
        };
        let index = if backwards {
            copies.selected.saturating_sub(1)
        } else {
            (copies.selected + 1).min(copies.read.rows.len() - 1)
        };
        self.select_saved_copy(index);
        true
    }

    pub(in crate::tui) fn backup_selection(&self) -> Option<&dort_core::backups::Backup> {
        if let Some(finder) = &self.history.finder {
            if finder.search.editing || !finder.visible_rows().contains(&finder.selected) {
                return None;
            }
            return finder.catalog.as_ref()?.rows.get(finder.selected);
        }
        let copies = self.event_copies()?;
        match copies.read.rows.get(copies.selected)? {
            crate::services::history::SavedCopy::Available(backup) => Some(backup),
            crate::services::history::SavedCopy::Unavailable(_) => None,
        }
    }

    pub(super) fn open_backup_copy(&mut self) {
        if let Some(backup) = self.backup_selection().cloned() {
            self.history.copy_draft = Some(backup);
            self.shell.backup_path = Default::default();
            self.shell.form_feedback = None;
            self.shell.overlay = Some(Overlay::Form(Form::BackupCopy));
            self.form_focus = Some("backup copy");
        }
    }

    pub(super) fn saved_copy_finder_key(&mut self, key: KeyEvent) -> Option<Task> {
        let finder = self.history.finder.as_mut()?;
        if finder.search.editing {
            finder.search.key(key);
            finder.clamp_selection();
            return None;
        }
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            match key.code {
                KeyCode::Esc => self.history.finder = None,
                KeyCode::Char('/') => finder.search.editing = true,
                KeyCode::Delete => {
                    finder.search.query.clear();
                    finder.clamp_selection();
                }
                KeyCode::Char('r') => return Some(Task::RebuildBackups),
                Approval::CODE => self.open_backup_copy(),
                KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End => {
                    let visible = finder.visible_rows();
                    let position = visible
                        .iter()
                        .position(|&i| i == finder.selected)
                        .unwrap_or(0);
                    let next = match key.code {
                        KeyCode::Up => position.saturating_sub(1),
                        KeyCode::Down => position + 1,
                        KeyCode::PageUp => position.saturating_sub(finder.viewport.page()),
                        KeyCode::PageDown => position + finder.viewport.page(),
                        KeyCode::Home => 0,
                        _ => usize::MAX,
                    };
                    if let Some(index) = visible.get(next.min(visible.len().saturating_sub(1))) {
                        finder.selected = *index;
                    }
                }
                _ => (),
            }
        }
        None
    }

    pub(in crate::tui) fn open_history_page(&mut self, page: Page) {
        self.history.page = page;
        self.history.search = Default::default();
        self.history.viewport = Default::default();
        self.history.region = Region::Queue;
        self.history.copies = None;
        self.history.finder = None;
        self.history.copy_draft = None;
        self.details_scroll = 0;
        self.selected = self.visible_history_rows().first().copied().unwrap_or(0);
    }

    pub(super) fn clamp_history_selection(&mut self) {
        if self.tab != Tab::Recovery {
            return;
        }
        let visible = self.visible_history_rows();
        if !visible.contains(&self.selected)
            && let Some(index) = visible.iter().min_by_key(|&&i| i.abs_diff(self.selected))
        {
            self.history.copies = None;
            self.selected = *index;
        }
    }
    pub(super) fn move_history_selection(&mut self, backwards: bool) {
        self.page_history(backwards, 1);
    }
    pub(super) fn page_history(&mut self, backwards: bool, count: usize) {
        let visible = self.visible_history_rows();
        let position = visible
            .iter()
            .position(|&i| i == self.selected)
            .unwrap_or(0);
        let next = if backwards {
            position.saturating_sub(count)
        } else {
            position
                .saturating_add(count)
                .min(visible.len().saturating_sub(1))
        };
        if let Some(&index) = visible.get(next)
            && self.selected != index
        {
            self.history.copies = None;
            self.selected = index;
            self.details_scroll = 0;
        }
    }
}
