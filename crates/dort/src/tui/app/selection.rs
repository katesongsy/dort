use super::{App, Tab};
use crate::tui::inventory::Page as FilesPage;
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
        use crate::tui::recovery::{self, Links, Page};
        let log = self
            .data
            .as_ref()
            .and_then(|d| d.operation_history.as_ref());
        match self.history.page {
            Page::Backups => {
                let from = match &self.history.linked {
                    Some(Links::FromEvent { id }) => {
                        log.and_then(|log| log.entries.iter().find(|row| &row.id == id))
                    }
                    _ => None,
                };
                self.history
                    .backups
                    .as_ref()
                    .into_iter()
                    .flat_map(|catalog| catalog.rows.iter())
                    .enumerate()
                    .filter(|(_, row)| {
                        recovery::backup_matches(&self.history.search, row)
                            && (!matches!(self.history.linked, Some(Links::FromEvent { .. }))
                                || from.is_some_and(|entry| entry.related(row)))
                    })
                    .map(|(i, _)| i)
                    .collect()
            }
            Page::History => log
                .into_iter()
                .flat_map(|log| log.entries.iter())
                .enumerate()
                .filter(|(_, row)| {
                    row.matches(|value| self.history.search.matches(value))
                        && match &self.history.linked {
                            Some(Links::FromBackup(copy)) => row.related(copy),
                            _ => true,
                        }
                })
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
                    row.blocks_writes() && recovery::matches(&self.history.search, row)
                })
                .map(|(i, _)| i)
                .collect(),
        }
    }
    pub fn event_selection(&self) -> Option<&crate::services::history::Entry> {
        if self.history.page != crate::tui::recovery::Page::History
            || !self.visible_history_rows().contains(&self.selected)
        {
            return None;
        }
        self.data
            .as_ref()?
            .operation_history
            .as_ref()?
            .entries
            .get(self.selected)
    }
    pub fn history_selection(&self) -> Option<&dort_core::journal::Diagnosis> {
        use crate::tui::recovery::Page;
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
    pub fn backup_selection(&self) -> Option<&dort_core::backups::Backup> {
        if self.history.page == crate::tui::recovery::Page::Backups
            && self.visible_history_rows().contains(&self.selected)
        {
            return self.history.backups.as_ref()?.rows.get(self.selected);
        }
        None
    }
    pub(in crate::tui) fn open_history_page(&mut self, page: crate::tui::recovery::Page) {
        self.history.page = page;
        self.history.search = Default::default();
        self.history.viewport = Default::default();
        self.history.region = crate::tui::workspace::Region::Queue;
        self.details_scroll = 0;
        self.selected = self.visible_history_rows().first().copied().unwrap_or(0);
    }

    pub(super) fn follow_history_link(&mut self) -> Option<super::Task> {
        use crate::tui::recovery::{Links, Page};
        if let Some(event) = self.event_selection() {
            if !crate::tui::recovery::has_copy_links(self, event) {
                return None;
            }
            self.history.linked = Some(Links::FromEvent {
                id: event.id.clone(),
            });
            self.open_history_page(Page::Backups);
            return Some(super::Task::Backups);
        }
        if let Some(backup) = self.backup_selection() {
            self.history.linked = Some(Links::FromBackup(Box::new(backup.clone())));
            self.open_history_page(Page::History);
            return Some(super::Task::History);
        }
        None
    }
    pub(super) fn clamp_history_selection(&mut self) {
        if self.tab != Tab::Recovery {
            return;
        }
        let visible = self.visible_history_rows();
        if !visible.contains(&self.selected)
            && let Some(index) = visible.iter().min_by_key(|&&i| i.abs_diff(self.selected))
        {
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
            self.selected = index;
            self.details_scroll = 0;
        }
    }
}
