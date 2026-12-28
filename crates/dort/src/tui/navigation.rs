//! Section destinations and local page catalogs.
use super::{
    app::{App, DraftExit, Tab},
    components as ui,
    input::Target,
    inventory::Page as FilesPage,
    shell::Action,
};
use ratatui::{Frame, layout::Rect};

#[derive(Default)]
pub struct ListViewport {
    first: std::cell::Cell<usize>,
    capacity: std::cell::Cell<usize>,
}
impl ListViewport {
    pub fn start(&self, len: usize, capacity: usize, selected: Option<usize>) -> usize {
        self.capacity.set(capacity);
        let mut first = self.first.get().min(len.saturating_sub(capacity));
        if let Some(selected) = selected.filter(|&row| row < len && capacity > 0) {
            if selected < first {
                first = selected;
            } else if selected - first >= capacity {
                first = selected - (capacity - 1);
            }
        }
        self.first.set(first);
        first
    }
    #[cfg(test)]
    pub fn first(&self) -> usize {
        self.first.get()
    }
    pub fn page(&self) -> usize {
        self.capacity.get().max(1)
    }
}

/// Stable internal IDs are separate from presentation order; rail and keys share this order.
pub const SECTION_ORDER: [usize; 8] = [1, 2, 6, 7, 3, 4, 5, 0];
pub fn section_tab(group: usize) -> Option<Tab> {
    match group {
        1 => Some(Tab::Overview),
        2 => Some(Tab::Files),
        6 => Some(Tab::Tools),
        7 => Some(Tab::Scripts),
        3 => Some(Tab::Recovery),
        4 => Some(Tab::Checks),
        5 => Some(Tab::Git),
        _ => None,
    }
}
const SECTION_HINTS: [(&str, &str); 7] = [
    ("Overview", "o"),
    ("Files", "f"),
    ("History", "h"),
    ("Manifest", "z"),
    ("Git", "g"),
    ("Tools", "t"),
    ("Scripts", "k"),
];
pub fn section_shortcut(key: char) -> Option<Place> {
    if key == 'r' {
        return Some(Place::Destination(Tab::Recovery));
    }
    let group = SECTION_HINTS
        .iter()
        .position(|&(_, shortcut)| shortcut.starts_with(key))?
        + 1;
    section_tab(group).map(section_place)
}
pub fn section_place(tab: Tab) -> Place {
    match tab {
        Tab::Checks => Place::Manifest,
        Tab::Files => Place::Files(FilesPage::Managed),
        Tab::Recovery => Place::History,
        tab => Place::Destination(tab),
    }
}
pub fn section_hint(tab: Tab) -> (&'static str, &'static str) {
    SECTION_HINTS[index(tab)]
}
/// One page or operation reachable from the destination rail and its digit key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Destination(Tab),
    HistoryPage(super::recovery::Page),
    Files(FilesPage),
    Manifest,
    History,
    Action(Action),
}
/// The rail and digit keys share one catalog per section.
pub fn local_catalog(group: usize) -> &'static [(&'static str, Place)] {
    match group {
        1 => &[
            ("1 Repository", Place::Destination(Tab::Overview)),
            ("2 Profiles", Place::Action(Action::ProfilesPage)),
            ("3 Environment", Place::Action(Action::EnvironmentPlan)),
        ],
        2 => &[
            ("1 Managed", Place::Files(FilesPage::Managed)),
            ("2 Discover", Place::Action(Action::Discover)),
            ("3 Ignored paths", Place::Action(Action::ManageIgnored)),
            ("4 Generated", Place::Files(FilesPage::Generated)),
            ("5 Templates", Place::Files(FilesPage::Templates)),
            ("6 Secrets", Place::Action(Action::Secrets)),
        ],
        3 => &[
            ("1 History", Place::History),
            (
                "2 Backups",
                Place::HistoryPage(super::recovery::Page::Backups),
            ),
            (
                "3 Interruptions",
                Place::HistoryPage(super::recovery::Page::Interruptions),
            ),
        ],
        4 => &[
            ("1 Manifest checks", Place::Manifest),
            ("2 Diagnostics", Place::Action(Action::Diagnostics)),
        ],
        7 => &[
            (
                "1 Declared",
                Place::Action(Action::Scripts(super::scripts::Kind::Declared)),
            ),
            (
                "2 Sources",
                Place::Action(Action::Scripts(super::scripts::Kind::Sources)),
            ),
            (
                "3 History",
                Place::Action(Action::Scripts(super::scripts::Kind::History)),
            ),
        ],
        6 => &[
            ("1 Declared", Place::Destination(Tab::Tools)),
            ("2 Installed", Place::Action(Action::ToolsInstalled)),
            ("3 History", Place::Action(Action::ToolAttempts)),
            ("4 Settings", Place::Action(Action::ToolsSettings)),
        ],
        _ => &[],
    }
}
#[derive(Default)]
pub struct State {
    selected: [usize; 7],
    scroll: [u16; 7],
}
impl State {
    pub(super) fn file_cursor<'a>(&'a mut self, tab: Tab, current: &'a mut usize) -> &'a mut usize {
        if tab == Tab::Files {
            current
        } else {
            &mut self.selected[index(Tab::Files)]
        }
    }
}

fn index(tab: Tab) -> usize {
    match tab {
        Tab::Overview => 0,
        Tab::Files => 1,
        Tab::Recovery => 2,
        Tab::Checks => 3,
        Tab::Git => 4,
        Tab::Tools => 5,
        Tab::Scripts => 6,
    }
}
pub fn group(app: &App) -> usize {
    index(app.tab) + 1
}
pub fn location(app: &App) -> &'static str {
    match app.tab {
        Tab::Overview if app.profiles.open => "Overview / Profiles",
        Tab::Overview => "Overview",
        Tab::Tools if app.tools_view.settings_hub || app.tools_view.settings_open => {
            "Tools / Settings"
        }
        Tab::Tools if app.tools_view.installed_open => "Tools / Installed packages",
        Tab::Tools if app.tools_view.install_open => match app.tools_view.installation.mode {
            super::tools_install::Mode::Attempts => "Tools / Installation history",
            super::tools_install::Mode::CloseInputs
            | super::tools_install::Mode::LoadingClose
            | super::tools_install::Mode::CloseReview => "Tools / Close record",
        },
        Tab::Tools => "Tools / Declared tools",
        Tab::Scripts => match &app.shell.overlay {
            Some(super::shell::Overlay::Scripts(page)) => page.location(),
            _ => "Scripts / Declared",
        },
        Tab::Files => app.files_page.location(),
        Tab::Recovery => match app.history.page {
            super::recovery::Page::Interruptions => "History / Interruptions",
            super::recovery::Page::History => "History",
            super::recovery::Page::Backups => "History / Backups",
        },
        Tab::Checks if app.showing_diagnostics => "Manifest / Diagnostics",
        Tab::Checks => "Manifest",
        Tab::Git => "Git / Status",
    }
}
impl App {
    pub(super) fn go_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.status = "".into();
            self.form_focus = None;
            self.profiles.open = false;
            self.tools_view.leave_section();
            if self.tab == Tab::Recovery {
                self.history.copy_read = Default::default();
            }
            self.navigation.selected[index(self.tab)] = self.selected;
            self.navigation.scroll[index(self.tab)] = self.details_scroll;
            self.selected = self.navigation.selected[index(tab)];
            self.details_scroll = self.navigation.scroll[index(tab)];
            self.tab = tab;
        }
    }
    #[cfg(test)]
    pub(super) fn navigation_available(&self) -> bool {
        self.navigation_block().is_none()
    }
    fn go_history_page(&mut self, page: super::recovery::Page) -> Option<super::actions::Task> {
        use super::{actions::Task, recovery::Page};
        self.go_tab(Tab::Recovery);
        self.open_history_page(page);
        match page {
            Page::History => Some(Task::OperationHistory),
            Page::Backups => Some(
                self.history
                    .backups
                    .query
                    .clone()
                    .map_or(Task::Backups, |query| Task::SearchBackups(query, None)),
            ),
            Page::Interruptions => self.interruption_actions(),
        }
    }
    fn active_filter(&self) -> bool {
        use super::shell::Overlay;
        match self.tab {
            Tab::Scripts => {
                matches!(&self.shell.overlay, Some(Overlay::Scripts(page)) if page.filtering())
            }
            Tab::Files => {
                self.shell.overlay.is_none() && self.inventory.search(self.files_page).editing
            }
            Tab::Recovery if self.shell.overlay.is_none() => match self.history.page {
                super::recovery::Page::Backups => self.history.backups.search.editing,
                _ => self.history.search.editing,
            },
            Tab::Tools => {
                self.tools_view.landing() && self.tools_view.declared.search.editing
                    || self.tools_view.installed_open && self.tools_view.installed.searching
            }
            Tab::Git => !self.git_view.editing_root && self.git_view.search.editing,
            _ => false,
        }
    }
    pub(super) fn go_place(&mut self, place: Place) -> Option<super::actions::Task> {
        if self.active_filter() {
            let reason = "Finish the filter with Enter or Esc before navigating.";
            self.interaction_notice = Some(reason);
            self.status = reason.into();
            return None;
        }
        if let Some(reason) = self.navigation_block() {
            self.interaction_notice = Some(reason);
            self.status = reason.into();
            return None;
        }
        if let Place::Action(action) = place
            && let Some(reason) = self.action_reason(action)
        {
            self.status = reason.into();
            return None;
        }
        if self.defer_draft_exit(DraftExit::Navigate(place)) {
            return None;
        }
        if let Place::Action(Action::Scripts(kind)) = place
            && self.preview.is_none()
            && let Some(page) = self.scripts_page()
            && page.is_destination()
        {
            let task = page.switch_task(kind);
            self.status = "".into();
            self.interaction_notice = None;
            return task;
        }
        self.leave_page_for_navigation();
        match place {
            Place::Manifest => {
                self.go_tab(Tab::Checks);
                self.showing_diagnostics = false;
                None
            }
            Place::Files(page) => {
                self.go_files_page(page);
                if page == FilesPage::Templates {
                    return self.load_templates();
                }
                None
            }
            Place::History => self.go_history_page(super::recovery::Page::History),
            Place::HistoryPage(page) => self.go_history_page(page),
            Place::Destination(tab) => self.activate(Action::Destination(tab)),
            Place::Action(action) => self.activate(action),
        }
    }
}

fn current(app: &App, group: usize) -> Place {
    let place = match app.tab {
        Tab::Overview if app.profiles.open => Place::Action(Action::ProfilesPage),
        Tab::Overview if app.environment_review_open() => Place::Action(Action::EnvironmentPlan),
        Tab::Files
            if matches!(
                app.shell.overlay,
                Some(super::shell::Overlay::Ignored { .. })
            ) =>
        {
            Place::Action(Action::ManageIgnored)
        }
        Tab::Files if matches!(app.shell.overlay, Some(super::shell::Overlay::Secrets(_))) => {
            Place::Action(Action::Secrets)
        }
        Tab::Files if app.discovering() => Place::Action(Action::Discover),
        Tab::Files => Place::Files(app.files_page),
        Tab::Recovery => match app.history.page {
            super::recovery::Page::History => Place::History,
            page => Place::HistoryPage(page),
        },
        Tab::Checks if app.showing_diagnostics => Place::Action(Action::Diagnostics),
        Tab::Checks => Place::Manifest,
        Tab::Scripts => Place::Action(Action::Scripts(match &app.shell.overlay {
            Some(super::shell::Overlay::Scripts(page)) => page.kind(),
            _ => super::scripts::Kind::Declared,
        })),
        Tab::Tools if app.tools_view.settings_hub || app.tools_view.settings_open => {
            Place::Action(Action::ToolsSettings)
        }
        Tab::Tools if app.tools_view.installed_open => Place::Action(Action::ToolsInstalled),
        Tab::Tools if app.tools_view.install_open => Place::Action(Action::ToolAttempts),
        tab => Place::Destination(tab),
    };
    if local_catalog(group).iter().any(|(_, item)| *item == place) {
        place
    } else {
        local_catalog(group)
            .first()
            .map_or(place, |(_, item)| *item)
    }
}

/// Stable destinations only: forms, reviews and readers keep their own Back path.
pub fn local_available(app: &App) -> bool {
    use super::shell::Overlay;
    if app.tab == Tab::Files && app.template_form().is_some() {
        return app.navigation_block().is_none();
    }
    let files_page = app.tab == Tab::Files
        && (matches!(app.shell.overlay, Some(Overlay::Ignored { .. }))
            || matches!(&app.shell.overlay, Some(Overlay::Secrets(page)) if page.is_destination()));
    let scripts = app.tab == Tab::Scripts
        && (app.shell.overlay.is_none()
            || matches!(&app.shell.overlay, Some(Overlay::Scripts(page)) if page.is_destination()));
    let overview = app.tab == Tab::Overview && app.registered_repository();
    if app.tab == Tab::Overview && !overview {
        return false;
    }
    if app.is_busy()
        || app.error.is_some()
        || app.preview.is_some() && !(overview && app.environment_review_open())
        || app.result.visible
        || app.batch_editor.as_ref().is_some_and(|editor| editor.open)
        || app.shell.overlay.is_some() && !files_page && !scripts
        || app.tab == Tab::Git && app.git_view.editing_root
        || app.page_title().is_some()
            && !files_page
            && !scripts
            && !(overview && (app.profiles.open || app.environment_review_open()))
            && !matches!(app.tab, Tab::Files | Tab::Git | Tab::Recovery)
            && !(app.tab == Tab::Tools && app.tools_view.workspace_visible())
    {
        return false;
    }
    !local_catalog(group(app)).is_empty()
}
pub fn local(frame: &mut Frame, area: Rect, app: &App) -> Rect {
    if !local_available(app) {
        return area;
    }
    let group = group(app);
    let current = current(app, group);
    let interruptions_label = (app.tab == Tab::Recovery)
        .then_some(app.data.as_ref())
        .flatten()
        .filter(|data| data.history_error.is_none())
        .map(|data| {
            data.history
                .iter()
                .filter(|row| row.blocks_writes())
                .count()
                + usize::from(data.generated_recovery.is_some())
                + usize::from(data.conversion_recovery.is_some())
                + data.environments.len()
        })
        .filter(|count| *count != 0)
        .map(|count| format!("3 Interruptions ({count})"));
    let items: Vec<_> = local_catalog(group)
        .iter()
        .enumerate()
        .map(|(index, (label, place))| ui::navigation::Destination {
            label: if app.tab == Tab::Recovery && index == 2 {
                interruptions_label.as_deref().unwrap_or(label)
            } else {
                label
            },
            target: Target::LocalDestination(group, index),
            selected: current == *place,
        })
        .collect();
    if items.len() < 2 {
        return area;
    }
    let wrap =
        items.iter().map(|item| item.label.len() + 3).sum::<usize>() > usize::from(area.width);
    let per_line = match (wrap, app.tab) {
        (true, Tab::Files) => 3,
        (true, Tab::Tools | Tab::Recovery) => 2,
        _ => items.len(),
    };
    let mut height = 0;
    for row in items.chunks(per_line).take(usize::from(area.height)) {
        ui::navigation::local(
            frame,
            Rect::new(area.x, area.y + height, area.width, 1),
            row,
            None,
            &app.hits,
        );
        height += 1;
    }
    Rect::new(area.x, area.y + height, area.width, area.height - height)
}
