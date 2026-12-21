use super::{
    app::{App, Tab},
    external_tools::Tool,
    inventory::Page,
    shell::Action,
};
use ratatui::crossterm::event::KeyCode;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Item,
    Marked,
    View,
}
#[derive(Clone, Copy)]
pub struct Entry {
    pub action: Action,
    pub scope: Scope,
    pub primary: Option<usize>,
}
fn item(action: Action, primary: Option<usize>) -> Entry {
    Entry {
        action,
        scope: Scope::Item,
        primary,
    }
}
fn marked(action: Action, primary: Option<usize>) -> Entry {
    Entry {
        action,
        scope: Scope::Marked,
        primary,
    }
}
fn view(action: Action, primary: Option<usize>) -> Entry {
    Entry {
        action,
        scope: Scope::View,
        primary,
    }
}
/// Only operations belonging to this view. Keys and the rail own navigation and session commands.
pub fn entries(app: &App) -> Vec<Entry> {
    use Action::*;
    let managed_marks = !app.inventory.managed_marks.is_empty();
    let candidate_marks = !app.inventory.candidate_marks.is_empty();
    let (primary, other): (Vec<Entry>, Vec<Entry>) = match app.tab {
        Tab::Overview => (vec![view(Apply, Some(0))], vec![view(Refresh, None)]),
        Tab::Files if app.discovering() => {
            let adopt = if candidate_marks {
                marked(BatchAdopt, Some(0))
            } else {
                item(AdoptSelected, Some(0))
            };
            (
                vec![
                    adopt,
                    item(IgnoreSelected, Some(1)),
                    item(ToggleMark, Some(2)),
                ],
                vec![
                    marked(ClearMarks, None),
                    view(ExpandAll, None),
                    view(CollapseAll, None),
                    view(Adopt, None),
                    view(ClearFilter, None),
                    view(Refresh, None),
                ],
            )
        }
        Tab::Files if app.files_page == Page::Templates => (vec![], vec![]),
        Tab::Files if app.files_page == Page::Generated => {
            (vec![], vec![view(ClearFilter, None), view(Refresh, None)])
        }
        Tab::Files => {
            let pin = if managed_marks {
                marked(PinMarked, Some(2))
            } else if app
                .selected_managed_row()
                .is_some_and(|row| row.pinned.is_some())
            {
                item(RepairPin, Some(2))
            } else {
                item(Pin, Some(2))
            };
            let primary = if managed_marks {
                vec![
                    marked(ApplyMarked, Some(0)),
                    marked(KeepMarked, Some(1)),
                    pin,
                    marked(RemoveMarked, Some(3)),
                    item(ToggleMark, Some(4)),
                ]
            } else {
                vec![
                    item(Apply, Some(0)),
                    item(Keep, Some(1)),
                    pin,
                    item(ToggleMark, Some(3)),
                ]
            };
            let mut other = vec![
                view(KeepId, None),
                view(RemoveId, None),
                marked(ClearMarks, None),
                view(ExpandAll, None),
                view(CollapseAll, None),
                view(ClearFilter, None),
                view(Adopt, None),
                view(Refresh, None),
            ];
            if !managed_marks {
                other.insert(0, item(Remove, None));
            }
            (primary, other)
        }
        Tab::Recovery if app.history.page == super::recovery::Page::Backups => (vec![], vec![]),
        Tab::Recovery if app.history.page == super::recovery::Page::Interruptions => (
            vec![
                item(Rollback, Some(0)),
                item(Resume, Some(1)),
                item(Abandon, Some(2)),
                item(ResolveOperation, Some(3)),
            ],
            vec![
                view(ClearFilter, None),
                view(Refresh, None),
                view(DismissWarning, None),
            ],
        ),
        Tab::Recovery => (
            vec![
                item(Rollback, Some(0)),
                item(Resume, Some(1)),
                item(Abandon, Some(2)),
            ],
            vec![view(ClearFilter, None), view(Refresh, None)],
        ),
        Tab::Checks if app.showing_diagnostics => (vec![view(Diagnostics, Some(0))], vec![]),
        Tab::Checks => (
            vec![
                view(CheckCurrent, Some(0)),
                view(CheckStandalone, Some(1)),
                view(Configure(super::configuration::Kind::Repair), Some(2)),
            ],
            vec![view(StandaloneProfiles, None), view(Refresh, None)],
        ),
        Tab::Git => (
            vec![view(GitRefresh, Some(0))],
            vec![
                view(OpenExternal(Tool::Lazygit), None),
                view(GitVersions, None),
                view(GitCleanup, None),
                view(GitRoot, None),
                view(ClearFilter, None),
            ],
        ),
        Tab::Tools => (
            vec![
                view(ToolsCheck, Some(0)),
                view(ToolsInstallMissing, Some(1)),
            ],
            vec![
                view(ToolsStandaloneCheck, None),
                view(ToolDeclaration, None),
                view(ToolsInstalled, None),
                view(ToolAttempts, None),
            ],
        ),
    };
    let mut rows: Vec<_> = primary.into_iter().chain(other).collect();
    rows.retain(|e| app.offers_action(e.action));
    // Diagnostics is a refresh operation only when already in that subview.
    // Section destinations and session commands stay on keys and the rail.
    rows.retain(|e| {
        !matches!(
            e.action,
            Discover | ManageIgnored | Diagnostics | ToolsInstalled | ToolAttempts
        ) || (e.action == Diagnostics && app.tab == Tab::Checks && app.showing_diagnostics)
    });
    rows.sort_by_key(|e| (e.scope, e.primary.unwrap_or(usize::MAX)));
    rows
}
#[cfg(test)]
pub fn page_actions(app: &App) -> Vec<Action> {
    // Primary ordering is independent of the scope sections.
    let mut rows: Vec<_> = entries(app)
        .into_iter()
        .filter(|e| e.primary.is_some())
        .filter(|e| app.tab != Tab::Recovery || app.action_reason(e.action).is_none())
        .collect();
    rows.sort_by_key(|e| e.primary);
    rows.into_iter().map(|e| e.action).collect()
}

pub(super) fn control_action(
    key: KeyCode,
    controls: impl IntoIterator<Item = super::components::ActionButton>,
) -> Option<Action> {
    let KeyCode::Char(c) = key else {
        return None;
    };
    let mut buf = [0; 4];
    let key = c.encode_utf8(&mut buf);
    controls
        .into_iter()
        .find_map(|control| match control.target {
            super::input::Target::Action(action) if control.key == key => Some(action),
            _ => None,
        })
}

fn matches_key(shortcut: &str, key: KeyCode) -> bool {
    match key {
        KeyCode::Char(' ') => shortcut == "Space",
        KeyCode::Char(c) => shortcut.len() == 1 && shortcut.starts_with(c),
        KeyCode::Enter => shortcut == "Enter",
        KeyCode::F(5) => shortcut == "F5",
        _ => false,
    }
}
pub(super) fn file_action(key: KeyCode, app: &App) -> Option<Action> {
    entries(app)
        .into_iter()
        .map(|entry| entry.action)
        .find(|&action| matches_key(super::workbench::shortcut(action), key))
}
