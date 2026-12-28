//! Contextual action menu.
use super::{
    actions::Task,
    app::App,
    components::{self as ui, menu::Item},
    input::Target,
};
use ratatui::crossterm::event::KeyCode;

pub struct More {
    pub title: &'static str,
    pub items: Vec<Item>,
    pub selected: usize,
    pub details: bool,
    pub feedback: Option<&'static str>,
}
impl More {
    pub fn new(title: &'static str, items: Vec<Item>) -> Self {
        Self {
            title,
            items,
            selected: 0,
            details: false,
            feedback: None,
        }
    }
}
pub(super) fn eligible(app: &App, action: &ui::ActionButton) -> bool {
    !matches!(action.key, "Enter" | "Esc")
        && !(matches!(action.target, Target::ToolInstallControl(_, true))
            && app.tools_view.install_open
            && matches!(
                app.tools_view.installation.mode,
                super::tools_install::Mode::CloseReview
            ))
        && !matches!(action.target, Target::Continue)
}
/// Session controls without their own key; More is their only entry point.
fn session_actions(app: &App) -> Vec<ui::ActionButton> {
    use super::app::Tab;
    use super::shell::Action;
    let mut actions = vec![ui::ActionButton {
        label: "About Dort",
        key: "",
        target: Target::Action(Action::About),
    }];
    use super::configuration::Kind;
    let configurations: &[Kind] = match app.tab {
        Tab::Overview => &[Kind::Startup, Kind::Forget, Kind::Reconnect],
        _ => &[],
    };
    actions.extend(configurations.iter().map(|&kind| ui::ActionButton {
        label: kind.label(),
        key: "",
        target: Target::Action(Action::Configure(kind)),
    }));
    if app.tab == Tab::Overview {
        if app
            .data
            .as_ref()
            .and_then(|data| data.overview.as_ref())
            .is_some_and(|overview| overview.configuration_error.is_some())
        {
            actions.insert(
                0,
                ui::ActionButton {
                    label: Action::ResetLocalConfiguration.label(),
                    key: "",
                    target: Target::Action(Action::ResetLocalConfiguration),
                },
            );
        }
        actions.push(ui::ActionButton {
            label: Action::UnmanageRepository.label(),
            key: "",
            target: Target::Action(Action::UnmanageRepository),
        });
    }
    if app.tab == Tab::Git && !app.git_view.follows_files {
        actions.push(ui::ActionButton {
            label: "Follow selected repository",
            key: "",
            target: Target::Action(Action::GitDefault),
        });
    }
    actions
}
impl App {
    pub(super) fn open_more(&mut self, mut actions: Vec<ui::ActionButton>) {
        if self.is_busy() {
            self.interaction_notice = self.navigation_block();
            return;
        }
        actions.extend(session_actions(self));
        actions.retain(|action| eligible(self, action));
        let mut items = Vec::new();
        for action in actions {
            if items
                .iter()
                .any(|item: &Item| item.action.label == action.label)
            {
                continue;
            }
            items.push(Item::for_action(self, action));
        }
        self.more = Some(More::new("More actions", items));
    }
    pub(super) fn toggle_sections(&mut self) {
        use super::navigation;
        if self
            .more
            .as_ref()
            .is_some_and(|menu| menu.title == "Sections")
        {
            self.more = None;
            return;
        }
        if let Some(reason) = self.navigation_block() {
            self.interaction_notice = Some(reason);
            return;
        }
        let mut selected = 0;
        let items = navigation::SECTION_ORDER
            .into_iter()
            .filter_map(navigation::section_tab)
            .enumerate()
            .map(|(index, tab)| {
                if tab == self.tab {
                    selected = index;
                }
                let (label, key) = navigation::section_hint(tab);
                Item {
                    action: ui::ActionButton {
                        label,
                        key,
                        target: Target::Destination(tab),
                    },
                    reason: None,
                }
            })
            .collect();
        let mut menu = More::new("Sections", items);
        menu.selected = selected;
        self.more = Some(menu);
    }
    pub(super) fn more_key(&mut self, code: KeyCode, width: u16, height: u16) -> Option<Task> {
        let page_rows = usize::from(self.hits.page_rows());
        let menu = self.more.as_mut()?;
        menu.feedback = None;
        if menu.details {
            if matches!(code, KeyCode::Esc | KeyCode::F(3)) {
                menu.details = false;
            }
            return None;
        }
        let count = menu.items.len().max(1);
        // A shortcut shown in the menu selects and activates the same typed
        // action as Enter. Duplicates require an explicit row choice.
        let code = if !matches!(
            code,
            KeyCode::Esc
                | KeyCode::F(2 | 3)
                | KeyCode::Down
                | KeyCode::Up
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::PageDown
                | KeyCode::PageUp
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Enter
        ) {
            let mut matches = menu
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.action.matches_key(code));
            if let Some((index, _)) = matches.next() {
                if matches.next().is_some() {
                    menu.feedback = Some("More than one action uses this key. Choose a row.");
                    return None;
                }
                menu.selected = index;
                KeyCode::Enter
            } else {
                code
            }
        } else {
            code
        };
        match code {
            KeyCode::Esc | KeyCode::F(2) => self.more = None,
            KeyCode::Down | KeyCode::Tab => menu.selected = (menu.selected + 1) % count,
            KeyCode::Up | KeyCode::BackTab => menu.selected = (menu.selected + count - 1) % count,
            KeyCode::PageDown => menu.selected = (menu.selected + page_rows).min(count - 1),
            KeyCode::PageUp => menu.selected = menu.selected.saturating_sub(page_rows),
            KeyCode::Home => menu.selected = 0,
            KeyCode::End => menu.selected = count - 1,
            KeyCode::F(3) => menu.details = true,
            KeyCode::Enter => {
                let item = *menu.items.get(menu.selected)?;
                if let Some(reason) = item.reason {
                    menu.feedback = Some(reason);
                    return None;
                }
                self.more = None;
                self.hits.clear();
                return self.activate_target(item.action.target, width, height);
            }
            _ => (),
        }
        None
    }
    pub(super) fn presented(&self, label: &'static str, key: &'static str, target: Target) {
        self.hits.present(ui::ActionButton { label, key, target });
    }
}
