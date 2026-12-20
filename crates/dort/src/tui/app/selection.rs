use super::{App, Tab};
use crate::tui::{
    actions::Task,
    components::approval::Approval,
    inventory::Page as FilesPage,
    recovery::{CopyRead, EventCopies, Page},
    shell::{Form, Overlay},
    workspace::{Region, Scope},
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
            Page::Backups => Vec::new(),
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
        let data = self.data.as_ref()?;
        match self.history.page {
            Page::History => {
                let entry = self.event_selection()?;
                let [key] = entry.journals.as_slice() else {
                    return None;
                };
                if let Some(row) = self
                    .event_copies()
                    .and_then(|details| details.diagnosis.as_deref())
                {
                    return Some(row);
                }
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
        let CopyRead::Loaded(copies) = &self.history.copy_read else {
            return None;
        };
        (self.tab == Tab::Recovery && self.event_selection()?.id == copies.id).then_some(copies)
    }

    fn event_copies_visible(&self) -> bool {
        self.tab == Tab::Recovery
            && self.history.page == Page::History
            && self.shell.overlay.is_none()
            && self.navigation_block().is_none()
            && self.preview.is_none()
            && self
                .hits
                .workspace(self.viewport())
                .is_some_and(|workspace| {
                    workspace.scope == Scope::Recovery
                        && workspace.details.is_some()
                        && (workspace.is_split() || self.history.region == Region::Details)
                })
    }

    pub(in crate::tui) fn next_event_copies(&mut self) -> Option<Task> {
        if !matches!(self.history.copy_read, CopyRead::Idle) || !self.event_copies_visible() {
            return None;
        }
        let entry = self
            .event_selection()
            .filter(|entry| entry.may_have_copies() || entry.journals.len() == 1)?
            .clone();
        self.history.copy_read = CopyRead::Reading(entry.id.clone());
        Some(Task::EventCopies(Box::new(entry)))
    }

    pub(super) fn accept_event_copies(
        &mut self,
        id: String,
        read: crate::services::history::SavedCopies,
        diagnosis: Option<Box<dort_core::journal::Diagnosis>>,
    ) {
        if matches!(&self.history.copy_read, CopyRead::Reading(pending) if pending == &id) {
            self.history.copy_read = if self.event_copies_visible()
                && self.event_selection().is_some_and(|entry| entry.id == id)
            {
                CopyRead::Loaded(EventCopies {
                    id,
                    read,
                    diagnosis,
                    selected: 0,
                    viewport: Default::default(),
                })
            } else {
                CopyRead::Idle
            };
        }
    }

    pub(super) fn focus_history(&mut self, region: Region) {
        if region == Region::Details && !self.visible_history_rows().contains(&self.selected) {
            return;
        }
        self.history.region = region;
    }

    pub(super) fn edit_history_filter(&mut self) {
        if self.history.page == Page::Backups {
            self.history.backups.search.editing = true;
        } else {
            self.focus_history(Region::Queue);
            self.history.search.editing = true;
        }
    }

    pub(super) fn select_saved_copy(&mut self, index: usize) {
        if self.history.page == Page::Backups {
            let backups = &mut self.history.backups;
            if backups.visible_rows().contains(&index) {
                backups.selected = index;
            }
        } else if self.event_copies().is_some()
            && let CopyRead::Loaded(copies) = &mut self.history.copy_read
            && index < copies.read.rows.len()
        {
            copies.selected = index;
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
        if self.tab != Tab::Recovery {
            return None;
        }
        if self.history.page == Page::Backups {
            let backups = &self.history.backups;
            let backup = backups.catalog.as_ref()?.rows.get(backups.selected)?;
            return (!backups.search.editing
                && crate::tui::recovery::backup_matches(&backups.search, backup))
            .then_some(backup);
        }
        if self.history.region != Region::Details || self.history.search.editing {
            return None;
        }
        let copies = self.event_copies()?;
        match copies.read.rows.get(copies.selected)? {
            crate::services::history::SavedCopy::Indexed(backup) => Some(backup),
            crate::services::history::SavedCopy::Recorded(_) => None,
        }
    }

    pub(in crate::tui) fn backup_to_compare(&self) -> Option<&dort_core::backups::Backup> {
        self.backup_selection()
            .filter(|backup| backup.kind() == dort_core::backups::Kind::OriginalFile)
    }

    pub(super) fn review_backup_version(&self) -> Option<Task> {
        Some(Task::ReviewBackupVersion(Box::new(
            self.backup_to_compare()?.clone(),
        )))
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

    pub(super) fn backups_key(&mut self, key: KeyEvent) {
        let backups = &mut self.history.backups;
        if backups.search.editing {
            backups.search.key(key);
            backups.clamp_selection();
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        }
        match key.code {
            KeyCode::Char('/') => backups.search.editing = true,
            KeyCode::Delete => {
                backups.search.query.clear();
                backups.clamp_selection();
            }
            Approval::CODE => self.open_backup_copy(),
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                let visible = backups.visible_rows();
                let position = visible
                    .iter()
                    .position(|&i| i == backups.selected)
                    .unwrap_or(0);
                let next = match key.code {
                    KeyCode::Up => position.saturating_sub(1),
                    KeyCode::Down => position + 1,
                    KeyCode::PageUp => position.saturating_sub(backups.viewport.page()),
                    KeyCode::PageDown => position + backups.viewport.page(),
                    KeyCode::Home => 0,
                    _ => usize::MAX,
                };
                if let Some(index) = visible.get(next.min(visible.len().saturating_sub(1))) {
                    backups.selected = *index;
                }
            }
            _ => (),
        }
    }

    pub(in crate::tui) fn open_history_page(&mut self, page: Page) {
        self.history.page = page;
        self.history.search = Default::default();
        self.history.viewport = Default::default();
        self.history.region = Region::Queue;
        self.history.copy_read = CopyRead::Idle;
        self.history.backups.search.editing = false;
        self.history.copy_draft = None;
        self.details_scroll = 0;
        self.selected = self.visible_history_rows().first().copied().unwrap_or(0);
    }

    pub(super) fn clamp_history_selection(&mut self) {
        if self.tab != Tab::Recovery {
            return;
        }
        let visible = self.visible_history_rows();
        if !visible.contains(&self.selected) {
            self.history.copy_read = CopyRead::Idle;
            if let Some(index) = visible.iter().min_by_key(|&&i| i.abs_diff(self.selected)) {
                self.selected = *index;
            }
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
            self.history.copy_read = CopyRead::Idle;
            self.selected = index;
            self.details_scroll = 0;
        }
    }
}
