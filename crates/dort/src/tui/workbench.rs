//! Whole-app shell. App owns approvals.
use super::{
    app::{App, Tab},
    components as ui,
    external_tools::Tool,
    input::{Target, Wheel},
    shell::{Action, Overlay},
    views,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span, Text},
    widgets::Paragraph,
};

pub fn shortcut(action: Action) -> &'static str {
    match action {
        Action::ToolsCheck => "c",
        Action::ToolsInstallMissing => "i",
        Action::ToolsConfigure => "s",
        Action::ToolDeclaration => "a",
        Action::Init => "n",
        Action::Choose => "p",
        Action::Discover => "d",
        Action::Apply => "a",
        Action::Inspect => "Enter",
        Action::BatchAdopt => "a",
        Action::ApplyMarked => "a",
        Action::TakeOverLinks => "l",
        Action::KeepLocalCopy => "k",
        Action::UseSourceCopy => "s",
        Action::ViewDiff => "v",
        Action::BackUpAndDelete => "b",
        Action::PinMarked => "p",
        Action::KeepMarked => "u",
        Action::RemoveMarked => "d",
        Action::ToggleMark => "Space",
        Action::IgnoreSelected => "i",
        Action::AdoptSelected => "a",
        Action::Adopt => "m",
        Action::Keep => "u",
        Action::Remove => "d",
        Action::DeleteGenerated => "d",
        Action::Rollback => "b",
        Action::Resume => "s",
        Action::Abandon => "x",
        Action::ResolveOperation => "l",
        Action::DismissWarning => "d",
        Action::CheckCurrent => "c",
        Action::CheckStandalone => "v",
        Action::Diagnostics | Action::Refresh | Action::GitRefresh => "F5",
        Action::GitRoot => "w",
        Action::ExpandAll => "=",
        Action::CollapseAll => "-",
        Action::OpenExternal(tool) => tool.shortcut(),
        Action::GitIncoming => "i",
        Action::GitVersions => "v",
        Action::GitCleanup => "x",
        Action::Pin | Action::RepairPin => "p",
        Action::SwitchToLive | Action::SwitchToLiveMarked => "s",
        Action::ClearMarks => "x",
        Action::ClearFilter => "Delete",
        _ => "",
    }
}
fn short(app: &App, action: Action) -> &'static str {
    match action {
        Action::Init => "Create/attach",
        Action::Choose => "Choose repository",
        Action::Discover => "Discover files",
        Action::Apply
            if app.tab == Tab::Files && app.files_page == super::inventory::Page::Managed =>
        {
            "Apply selected"
        }
        Action::Apply if app.tab == Tab::Overview => "Apply active files",
        Action::Apply => "Apply",
        Action::Inspect => "Details",
        Action::BatchAdopt => "Adopt marked",
        Action::ToggleMark => "Mark/unmark",
        Action::ApplyMarked => "Apply marked",
        Action::Pin => "Pin selected",
        Action::RepairPin => "Repair pin",
        Action::PinMarked => "Pin marked",
        Action::SwitchToLiveMarked => "Switch marked to live",
        Action::KeepMarked => "Unmanage marked",
        Action::RemoveMarked => "Delete marked",
        Action::ClearMarks => "Clear marks",
        Action::ClearFilter => "Clear filter",
        Action::IgnoreSelected => "Ignore",
        Action::ManageIgnored => "Ignored paths",
        Action::AdoptSelected => "Adopt selected",
        Action::Adopt => "Manual adopt",
        Action::Keep => "Unmanage selected",
        Action::Remove => "Delete selected",
        Action::Rollback => "Undo",
        Action::Resume => "Resume",
        Action::Abandon => "Abandon",
        Action::ResolveOperation => "Keep current files",
        Action::DismissWarning => "Dismiss warning",
        Action::CheckCurrent => "Check repository",
        Action::CheckStandalone => "Standalone check",
        Action::Diagnostics => "Diagnostics",
        Action::ExpandAll => "Expand all",
        Action::CollapseAll => "Collapse all",
        Action::GitRefresh => "Refresh Git",
        Action::GitRoot => "Choose Git scope",
        Action::Refresh => "Refresh data and history",
        _ => action.label(),
    }
}
/// Foreground-only metadata; no contents, serialized plans or approvals enter this model.
pub fn actions(app: &App) -> Vec<ui::ActionButton> {
    if app.draft_exit.is_some() {
        return vec![
            ui::ActionButton {
                label: "Keep editing",
                key: "Enter",
                target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            },
            ui::ActionButton {
                label: "Discard",
                key: "d",
                target: Target::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE)),
            },
        ];
    }
    if app.help.is_some() {
        return vec![ui::ActionButton {
            label: "Close Help",
            key: "Esc",
            target: Target::Back,
        }];
    }
    if let Some((picker, selected)) = app.choice.as_ref().and_then(|choice| choice.path_picker()) {
        let action = |label, name, code| ui::ActionButton {
            label,
            key: name,
            target: Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
        };
        let mut actions = Vec::new();
        if let Some(label) = picker.enter_label(selected) {
            actions.push(action(label, "Enter", KeyCode::Enter));
        }
        if let Some(label) = picker.use_folder_label() {
            actions.push(action(label, "Space", KeyCode::Char(' ')));
        }
        actions.push(action("Cancel", "Esc", KeyCode::Esc));
        return actions;
    }
    if let Some(choice) = &app.choice {
        let mut actions = vec![ui::ActionButton {
            label: if choice.details { "Choices" } else { "Back" },
            key: "Esc",
            target: Target::Back,
        }];
        if !choice.details {
            actions.insert(
                0,
                ui::ActionButton {
                    label: if choice.confirms_sensitive_names() {
                        "Apply links"
                    } else if choice.edits_draft() {
                        "Apply to draft"
                    } else {
                        "Choose"
                    },
                    key: "Enter",
                    target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                },
            );
        }
        if !choice.details && choice.can_toggle() {
            actions.push(ui::ActionButton {
                label: "Toggle",
                key: "Space",
                target: Target::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)),
            });
        }
        if !choice.confirms_sensitive_names() {
            actions.push(ui::ActionButton {
                label: if choice.details { "Choices" } else { "Details" },
                key: "F3",
                target: Target::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
            });
        }
        return actions;
    }
    if let Some(menu) = &app.more {
        let mut actions = vec![ui::ActionButton {
            label: "Back",
            key: "Esc",
            target: Target::Back,
        }];
        if menu.details {
            actions.push(ui::ActionButton {
                label: "Actions",
                key: "F3",
                target: Target::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
            });
        } else {
            if menu
                .items
                .get(menu.selected)
                .is_some_and(|item| item.reason.is_none())
            {
                actions.insert(
                    0,
                    ui::ActionButton {
                        label: "Open",
                        key: "Enter",
                        target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                    },
                );
            }
            actions.push(ui::ActionButton {
                label: "Details",
                key: "F3",
                target: Target::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
            });
        }
        return actions;
    }
    let mut result = app.hits.actions();
    if let Some(done) = result
        .iter()
        .find(|action| matches!(action.target, Target::Done))
    {
        return if app
            .failure
            .as_ref()
            .is_some_and(|failure| failure.recovery.is_some())
        {
            result
        } else {
            vec![*done]
        };
    }
    if let Some(field) = app.focused_reference() {
        result.insert(
            0,
            ui::ActionButton {
                label: field.action(),
                key: "Space",
                target: Target::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)),
            },
        );
    }
    if app.preview.is_some() {
        return result;
    }
    if !app.is_busy()
        && (app.page_title().is_some() || app.dialog_title().is_some())
        && !matches!(&app.shell.overlay, Some(Overlay::Secrets(page)) if page.is_destination())
        && !matches!(&app.shell.overlay, Some(Overlay::Scripts(page)) if page.is_destination())
        && !(app.tab == Tab::Overview
            && app.profiles.open
            && super::navigation::local_available(app))
        && !(app.tab == Tab::Tools
            && app.tools_view.at_root()
            && app.error.is_none()
            && !app.result.visible)
        && !result.iter().any(|a| a.key == "Esc")
    {
        result.push(ui::ActionButton {
            label: "Back",
            key: "Esc",
            target: Target::Back,
        });
    }
    if let Some(owner) = app.form_page()
        && app.form_has_focus()
    {
        for action in &mut result {
            if action.key == "Esc" {
                action.label = match owner {
                    "declaration" if app.tools_view.declaration.dirty() => "Keep draft",
                    "tool settings" if app.tools_view.settings.editing_npm_paths() => {
                        "Back to settings"
                    }
                    "tool settings" if app.tools_view.settings.dirty() => "Keep draft",
                    "adopt" => "Keep draft",
                    "batch item" | "git scope" => "Stop editing",
                    _ => "Back",
                };
            }
        }
    }
    if app.focused_path().is_some() {
        result.extend([
            ui::ActionButton {
                label: "Browse paths",
                key: "F7",
                target: Target::Key(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE)),
            },
            ui::ActionButton {
                label: "Complete path",
                key: "Tab",
                target: Target::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
            },
        ]);
    }
    if app.form_page().is_some() && !app.form_has_focus() {
        result.push(ui::ActionButton {
            label: if app.template_form().is_some() {
                "Edit field"
            } else {
                "Edit fields"
            },
            key: "Tab",
            target: Target::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
        });
    }
    if app.shell.overlay.is_none()
        && app.batch_editor.as_ref().is_none_or(|editor| !editor.open)
        && app.dialog_title().is_none()
        && (app.page_title().is_none()
            || matches!(app.tab, Tab::Files | Tab::Recovery)
            || app.tab == Tab::Git && !app.git_view.editing_root)
        && !app.is_busy()
        && app.preview.is_none()
        && app.error.is_none()
        && !app.result.visible
    {
        for entry in super::context::entries(app) {
            if !result
                .iter()
                .any(|action| matches!(action.target, Target::Action(a) if a == entry.action))
            {
                result.push(ui::ActionButton {
                    label: short(app, entry.action),
                    key: shortcut(entry.action),
                    target: Target::Action(entry.action),
                });
            }
        }
    }
    result
}
fn compact(label: &'static str) -> &'static str {
    if matches!(
        label,
        "First tool details" | "Tool details" | "Installation details" | "Package details"
    ) {
        "Details"
    } else if label == "Run inspection" {
        "Inspect"
    } else if label == "Installation history" {
        "History"
    } else if matches!(label, "Edit first declaration" | "Edit declaration") {
        "Edit"
    } else if label == "Add declaration" {
        "Add"
    } else if label == "Remove declaration" {
        "Remove"
    } else if label == "Tool settings" {
        "Settings"
    } else if label == "Create or attach" {
        "Create/attach"
    } else if label == Action::Clone.label() {
        "Clone"
    } else if label == Action::EnvironmentPlan.label() {
        "Env plan"
    } else if label == Action::PreviewGenerated.label() {
        "Preview"
    } else if label == Action::LocalInputs.label() {
        "Inputs"
    } else if label == Action::NewGenerated.label() {
        "New"
    } else if label == Action::EditGenerated.label() {
        "Edit"
    } else if label == Action::DeleteGenerated.label() {
        "Delete"
    } else if label == "Save local input" {
        "Save input"
    } else if label == "Clear local input" {
        "Clear input"
    } else if label == "Open in editor" {
        "Editor"
    } else if label == "Add file mapping" {
        "Add"
    } else if label == "Edit file mapping" {
        "Edit mapping"
    } else if label == Action::SaveProfileChoice.label() {
        "Local choice"
    } else if matches!(
        label,
        "Review deploy"
            | "Review deployment"
            | "Review update"
            | "Review replacement"
            | "Review recreation"
    ) {
        label
    } else if label == "Copy to new path" {
        "Copy to path"
    } else if label == "Review generated recovery" {
        "Generated recovery"
    } else if label == "Review output export" {
        "Export review"
    } else if label == "Review resume" {
        "Resume review"
    } else if label == "Edit profile defaults" {
        "Defaults"
    } else if label == "Rename profile" {
        "Rename"
    } else if label == "Delete profile" {
        "Delete"
    } else if matches!(label, "Choose profiles" | "Choose tools" | "Choose runtime") {
        "Choose"
    } else if label.starts_with("Review") {
        "Review"
    } else if label.starts_with("Install") {
        "Install"
    } else if label.starts_with("Inspect") && label != "Inspect operation" {
        "Inspect"
    } else if label.starts_with("Reconcile") || label.starts_with("Compare") {
        "Compare"
    } else if label.starts_with("Find inspection") {
        "Find sources"
    } else if label.starts_with("Load") {
        "Load"
    } else if label.starts_with("Done") {
        "Done"
    } else if label == "Keep draft" {
        "Keep"
    } else if matches!(label, "Stop editing" | "Leave field") {
        "Unfocus"
    } else if label == "Edit field" {
        "Edit"
    } else if matches!(label, "Review value" | "Review generated file") {
        "Review"
    } else if label.starts_with("Confirm") {
        "Confirm"
    } else if label.starts_with("Continue") {
        "Continue"
    } else if label == "Run checks" || label.starts_with("Check") {
        "Check"
    } else if label.starts_with("Apply")
        && !matches!(
            label,
            "Apply selected" | "Apply marked" | "Apply active files"
        )
    {
        "Apply"
    } else if label.starts_with("Read") {
        "Read"
    } else if label.starts_with("Refresh") {
        "Refresh"
    } else if label.starts_with("Start fresh") {
        "Fresh review"
    } else {
        label
    }
}
/// The same width-aware partition drives the strip and the More dialog.
pub(super) fn strip_actions(
    app: &App,
    width: u16,
) -> (Vec<ui::design::StripAction>, Vec<ui::ActionButton>) {
    use ui::design::StripAction;
    let footer_width = if app.dialog_title().is_some() {
        ui::design::dialog_inner_width(width)
    } else {
        width
    };
    let mut available = actions(app);
    if app.help.is_none() && app.draft_exit.is_none() && !available.iter().any(|a| a.key == "F1") {
        available.push(ui::ActionButton {
            key: "F1",
            label: "Help",
            target: Target::Action(Action::Help),
        });
    }
    let choice_action = app
        .focused_reference()
        .map(|field| field.action())
        .or_else(|| app.script_picker_label())
        .or_else(|| app.npm_settings_picker_label());
    let click_continue = |a: &ui::ActionButton| {
        app.template_form().is_some()
            && a.key.is_empty()
            && matches!(a.target, Target::FormAction(super::forms::Command::Submit))
    };
    let primary = |a: &ui::ActionButton| {
        a.key == "Enter"
            || matches!(
                a.target,
                Target::Continue | Target::FormAction(super::forms::Command::Submit)
            )
            || click_continue(a)
    };
    available.sort_by_key(|a| {
        (
            !primary(a),
            !matches!(a.target, Target::Action(Action::RepairPin)),
        )
    });
    let more_allowed = app.more.is_none()
        && app.choice.is_none()
        && app.help.is_none()
        && app.draft_exit.is_none()
        && !app.is_busy();
    let overview_page = app.tab == Tab::Overview
        && app.shell.overlay.is_none()
        && app.batch_editor.as_ref().is_none_or(|editor| !editor.open)
        && app.error.is_none()
        && !app.result.visible
        && app.dialog_title().is_none()
        && (app.preview.is_none() || app.environment_review_open());
    let overview_more = overview_page && more_allowed;
    let mut anchors: Vec<_> = available
        .iter()
        .copied()
        .filter(|a| matches!(a.key, "Esc" | "F1"))
        .collect();
    anchors.sort_by_key(|a| match a.key {
        "Esc" => 0,
        "F1" => 1,
        _ => 2,
    });
    available.retain(|a| !matches!(a.key, "Esc" | "F1"));
    let anchor_width = |a: &ui::ActionButton| {
        let label = if width < 80 {
            compact(a.label)
        } else {
            a.label
        };
        ratatui::text::Line::raw(format!(" {} {} ", a.key, label)).width() + 1
    };
    let base_reserved: usize = anchors.iter().map(anchor_width).sum();
    let reserved = base_reserved
        + if overview_more {
            ratatui::text::Line::raw(" F2 More ").width() + 1
        } else {
            0
        };
    let mut shown: Vec<ui::ActionButton> = Vec::new();
    let mut hidden: Vec<ui::ActionButton> = Vec::new();
    let mut used = 0usize;
    let mut overflowed = false;
    for action in available {
        if shown.iter().chain(&hidden).any(|a| a.label == action.label) {
            continue;
        }
        let label = if width < 80 {
            compact(action.label)
        } else {
            action.label
        };
        let cells = ratatui::text::Line::raw(format!(" {} {} ", action.key, label)).width()
            + usize::from(!shown.is_empty());
        let enabled = ui::menu::Item::for_action(app, action).reason.is_none();
        if (!action.key.is_empty() || click_continue(&action))
            && !(app.key_text_entry()
                && (action.key.chars().count() == 1 || action.key == "Space")
                && choice_action != Some(action.label)
                && !matches!(
                    action.target,
                    Target::FormAction(
                        super::forms::Command::ToggleGeneratedDeclaration
                            | super::forms::Command::OpenGeneratedContent
                    )
                ))
            && enabled
            && !overflowed
            && shown.len() + anchors.len() + usize::from(overview_more) < 8
            && !shown.iter().any(|a| a.key == action.key)
            && used + cells + reserved <= usize::from(footer_width)
        {
            used += cells;
            shown.push(action);
        } else if more_allowed && super::more::eligible(app, &action) {
            overflowed |= enabled && !action.key.is_empty();
            hidden.push(action);
        }
    }
    if !hidden.is_empty() {
        let more_width = " F2 More ".len();
        while !shown.is_empty()
            && (shown.len() + anchors.len() >= 7
                || used + base_reserved + 1 + more_width > usize::from(footer_width))
        {
            let action = shown.pop().expect("nonempty");
            let label = if width < 80 {
                compact(action.label)
            } else {
                action.label
            };
            used = used.saturating_sub(
                ratatui::text::Line::raw(format!(" {} {} ", action.key, label)).width()
                    + usize::from(!shown.is_empty()),
            );
            if super::more::eligible(app, &action) {
                hidden.insert(0, action);
            }
        }
    }
    let mut output: Vec<_> = shown
        .into_iter()
        .map(|a| StripAction {
            key: a.key,
            label: if width < 80 {
                compact(a.label)
            } else {
                a.label
            },
            target: a.target,
            primary: primary(&a),
        })
        .collect();
    if !hidden.is_empty() || overview_more {
        output.push(StripAction {
            key: "F2",
            label: "More",
            target: Target::More,
            primary: false,
        });
    }
    output.extend(anchors.into_iter().map(|a| StripAction {
        key: a.key,
        label: if width < 80 {
            compact(a.label)
        } else {
            a.label
        },
        target: a.target,
        primary: false,
    }));
    (output, hidden)
}
fn strip(frame: &mut Frame, area: Rect, app: &App) {
    let (output, hidden) = strip_actions(app, frame.area().width);
    let all = actions(app);
    let mut help_actions = Vec::new();
    for action in &output {
        // Keep full labels in Help even where the footer uses compact ones.
        let full = all
            .iter()
            .find(|a| a.key == action.key && a.label == action.label)
            .or_else(|| all.iter().find(|a| a.key == action.key));
        let button = full.copied().unwrap_or(ui::ActionButton {
            label: action.label,
            key: action.key,
            target: action.target,
        });
        help_actions.push(ui::menu::Item::for_action(app, button));
    }
    // Overflowed controls are reached via More, not typed into an active field.
    for mut action in hidden {
        action.key = "";
        help_actions.push(ui::menu::Item::for_action(app, action));
    }
    app.hits.set_help_actions(help_actions);
    ui::design::action_strip(frame, area, &output, &app.hits);
}
fn title(app: &App) -> &'static str {
    if let Some(title) = app.page_title() {
        return title;
    }
    match app.tab {
        Tab::Overview => "Overview",
        Tab::Files => app.files_page.location(),
        Tab::Recovery => super::navigation::location(app),
        Tab::Checks if app.showing_diagnostics => "Manifest / Diagnostics",
        Tab::Checks => "Manifest",
        Tab::Git => super::navigation::location(app),
        Tab::Tools => "Tools",
        Tab::Scripts => super::navigation::location(app),
    }
}
fn document(text: String) -> Text<'static> {
    ui::review_text(&text)
}
fn environment_document(body: &str) -> Text<'static> {
    use super::appearance::TextRole;
    let lines = body
        .split_terminator('\n')
        .enumerate()
        .map(|(index, line)| {
            let style = if index == 0 || line == "Fresh checks before continuing:" {
                TextRole::Heading
            } else if line.trim_start().starts_with("Blocked: ") {
                TextRole::Blocker
            } else if line
                .starts_with("Package managers may change caches and install dependencies.")
            {
                TextRole::Warning
            } else if line.starts_with("Profile ")
                || line.split_once(": ").is_some_and(|(label, _)| {
                    matches!(
                        label.trim_start(),
                        "Repository"
                            | "Manifest"
                            | "Profiles"
                            | "Requires"
                            | "Source"
                            | "Target"
                            | "Destination"
                            | "Version"
                            | "Template"
                            | "HOME"
                            | "Command paths"
                            | "Install location"
                            | "Node"
                            | "npm CLI"
                    )
                })
            {
                TextRole::Note
            } else {
                if let Some((number, item)) = line.split_once(". ")
                    && number.parse::<usize>().is_ok()
                    && let Some((id, status)) = item.split_once(": ")
                {
                    let role = match status {
                        "Already correct" => TextRole::Success,
                        "Blocked" => TextRole::Blocker,
                        "Unknown" => TextRole::Warning,
                        _ => TextRole::Value,
                    };
                    return Line::from(vec![
                        Span::styled(
                            ui::inline(&format!("{number}. {id}: ")),
                            TextRole::Label.style(),
                        ),
                        Span::styled(ui::inline(status), role.style()),
                    ]);
                }
                return ui::reader::review_line(index, line);
            };
            Line::styled(ui::inline(line), style.style())
        });
    Text::from(lines.collect::<Vec<_>>())
}
fn preview(frame: &mut Frame, area: Rect, app: &App) {
    let Some(preview) = &app.preview else {
        return;
    };
    use super::{actions::Pending, full_check::Destination};
    if let (Pending::GeneratedArchive(review), Some(entered)) =
        (&preview.pending, &preview.archive_confirmation)
    {
        frame.render_widget(
            Paragraph::new(vec![
                ui::reader::section("Keep current files"),
                Line::raw("Only the pending record moves to the archive."),
                Line::raw(format!("Operation ID: {}", review.operation_id)),
            ]),
            area,
        );
        if area.height > 4 {
            ui::design::filter_cursor(
                frame,
                Rect::new(area.x, area.y + 4, area.width, 1),
                "ID",
                entered,
                Some(entered.len()),
            );
        }
        if *entered == review.operation_id && !app.dry_run {
            app.presented(
                "Archive record",
                "Enter",
                Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            );
        }
        app.presented("Back to review", "Esc", Target::Back);
        return;
    }
    if let Some(diff) = &preview.diff {
        let text = diff.text.as_deref().unwrap_or("Reading both copies...\n");
        ui::reader::Reader::new(&app.hits)
            .with_wheel(Wheel::Preview)
            .review(
                frame,
                area,
                Some("Compare local and source copies"),
                &ui::review_text(text),
                ui::reader::ReviewStage::Changes,
                &diff.reader,
            );
        for action in app.drift_actions() {
            app.presented(action.label(), shortcut(action), Target::Action(action));
        }
        app.presented("Back to review", "Esc", Target::Back);
        return;
    }
    let environment = app.environment_review_open();
    let document = if environment
        || matches!(&preview.pending, Pending::FullCheck(check) if matches!(check.destination, Destination::Environment { .. }))
    {
        environment_document(&preview.text)
    } else {
        ui::review_text(&preview.text)
    };
    let title = preview.pending.review_title();
    let mut area = area;
    if let Pending::Resolve(review, input) = &preview.pending
        && !app.dry_run
        && area.height >= 4
    {
        area.height -= 2;
        let instruction = if input == review.operation_id() {
            "Operation ID matches."
        } else if input.len() == review.operation_id().len() {
            "ID does not match. Correct it or press Esc."
        } else {
            "Type or paste the exact operation ID."
        };
        let width = area.width.saturating_sub(4) as usize;
        let visible = input
            .chars()
            .rev()
            .take(width)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        frame.render_widget(
            Paragraph::new(vec![Line::raw(instruction), ui::metadata("ID", &visible)]),
            Rect::new(area.x, area.bottom(), area.width, 2),
        );
    }
    ui::reader::Reader::new(&app.hits)
        .with_wheel(Wheel::Preview)
        .review(
            frame,
            area,
            Some(title),
            &document,
            ui::reader::ReviewStage::Changes,
            &preview.reader,
        );
    app.preview_approval()
        .present_key(&app.hits, preview.pending.confirmation_label());
    if frame.area().width >= 64
        && matches!(
            preview.pending,
            Pending::Sync(_)
                | Pending::GeneratedDeployment(_)
                | Pending::GeneratedUpdate(_)
                | Pending::GeneratedRecovery(_)
                | Pending::Conversion(_)
                | Pending::ConversionRecovery(_)
                | Pending::TemplateFile(..)
        )
    {
        app.presented(
            "Last line",
            "End",
            Target::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE)),
        );
    }
    if app.environment_blocked_by_unfinished_run() {
        app.presented(
            "Review resume",
            "s",
            Target::Action(Action::EnvironmentResume),
        );
    }
    if app.environment_can_review_abandon() {
        app.presented(
            "Review abandon",
            "x",
            Target::Action(Action::EnvironmentAbandon),
        );
    }
    if app.environment_can_check() {
        app.presented(
            "Check environment",
            "c",
            Target::Action(Action::EnvironmentCheck),
        );
    }
    if app.file_review_needs_environment() {
        app.presented(
            Action::EnvironmentPlan.label(),
            "w",
            Target::Action(Action::EnvironmentPlan),
        );
    }
    if app.apply_takeover_available() && app.action_reason(Action::TakeOverLinks).is_none() {
        app.presented(
            Action::TakeOverLinks.label(),
            shortcut(Action::TakeOverLinks),
            Target::Action(Action::TakeOverLinks),
        );
    }
    for action in app.drift_actions() {
        app.presented(action.label(), shortcut(action), Target::Action(action));
    }
    if app.diff_available() {
        app.presented(
            Action::ViewDiff.label(),
            shortcut(Action::ViewDiff),
            Target::Action(Action::ViewDiff),
        );
    }
    if !(app.tab == Tab::Overview && environment && super::navigation::local_available(app)) {
        app.presented("Back", "Esc", Target::Back);
    }
}
fn overlay(frame: &mut Frame, inner: Rect, app: &App, overlay: &Overlay) {
    app.hits.wheel(inner, Wheel::Overlay);
    match overlay {
        Overlay::HostValues(page) => page.draw(frame, inner, app),
        Overlay::Scripts(page) => {
            page.draw(frame, inner, app);
            return;
        }
        Overlay::Secrets(page) => {
            page.draw(frame, inner, app);
            return;
        }
        Overlay::Generated(report) => {
            report.draw(frame, inner, app);
            let review = if report.can_review_deployment() {
                Some("Review deployment")
            } else {
                report
                    .review_action()
                    .map(crate::services::generated_update::review_label)
            };
            if let Some(label) = review {
                app.presented(
                    label,
                    "Enter",
                    Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                );
            }
            if frame.area().width >= 64 {
                app.presented(
                    "Last line",
                    "End",
                    Target::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE)),
                );
            }
        }
        Overlay::Ignored { paths, selected } => {
            super::ignored::draw(frame, inner, app, paths, *selected)
        }
        Overlay::Profiles(_) | Overlay::Repositories { .. } | Overlay::Versions { .. } => {
            super::pickers::draw(frame, inner, app, overlay)
        }
        Overlay::Form(form) if app.shell.form_details => {
            let draft = views::overlay_text(app, overlay, inner.height, inner.width);
            let details = match &app.shell.form_feedback {
                Some((owner, text)) if owner == form => format!("{text}\n\n{draft}"),
                _ => draft,
            };
            app.shell
                .page_rows
                .set(ui::reader::titled_pane_rows(inner).max(1));
            ui::reader::Reader::new(&app.hits)
                .with_wheel(Wheel::Overlay)
                .report(
                    frame,
                    inner,
                    "Draft details",
                    document(details),
                    app.shell.scroll,
                    true,
                );
        }
        Overlay::Form(form) => super::forms::draw(frame, inner, app, *form),
        _ => {
            app.shell.page_rows.set(inner.height.max(1));
            ui::text_view(
                frame,
                inner,
                document(views::overlay_text(app, overlay, inner.height, inner.width)),
                app.shell.scroll,
            );
        }
    }
    if app.shell.form_details {
        app.presented(
            "Fields",
            "F3",
            Target::FormAction(super::forms::Command::Details),
        );
    }
    app.presented("Back", "Esc", Target::Back);
}
fn scope_header(app: &App, width: u16) -> Option<(String, Option<String>)> {
    let short_path = |path: &std::path::Path| {
        ui::inline(
            &path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
        )
    };
    let profile_label = |names: Vec<&str>| {
        let names = if names.is_empty() {
            "Unknown".into()
        } else if width < 105 && names.len() > 2 {
            format!("{}, +{}", names[0], names.len() - 1)
        } else {
            names.join(", ")
        };
        format!("Profiles: {names}")
    };
    if app.dialog_title().is_some() || app.error.is_some() || app.is_busy() || app.result.visible {
        return None;
    }
    if let Some(review) = &app.preview {
        use super::actions::Pending;
        let scope = |kind: &str, path: &std::path::Path, profiles: Vec<&str>| {
            (
                format!("{kind}: {}", short_path(path)),
                (!profiles.is_empty()).then(|| profile_label(profiles)),
            )
        };
        return match &review.pending {
            Pending::Environment(plan) => {
                let (path, profiles) = plan.scope();
                Some(scope(
                    "Repo",
                    path,
                    profiles.iter().map(String::as_str).collect(),
                ))
            }
            Pending::Scripts(p) => {
                let (path, mut profiles) = p.scope();
                if profiles.is_empty()
                    && let Some(data) = &app.data
                    && data.repository.as_deref() == Some(path)
                {
                    profiles = data
                        .profile_rows
                        .iter()
                        .filter(|row| row.on)
                        .map(|row| row.name.as_str())
                        .collect();
                }
                Some(scope("Repo", path, profiles))
            }
            Pending::Files(p) => Some(scope(
                "Repo",
                &p.inputs.repository,
                p.inputs
                    .active_profiles
                    .iter()
                    .map(String::as_str)
                    .collect(),
            )),
            Pending::Batch(p) => p.inputs.items.first().map(|item| {
                scope(
                    "Repo",
                    &item.repository,
                    item.active_profiles.iter().map(String::as_str).collect(),
                )
            }),
            Pending::FullCheck(p) => {
                let (path, profiles) = p.scope();
                Some(scope(
                    "Manifest",
                    path,
                    profiles.iter().map(String::as_str).collect(),
                ))
            }
            Pending::GeneratedDeployment(p) => {
                let r = p.review();
                Some(scope(
                    "Repo",
                    r.repository,
                    r.active_profiles.iter().map(String::as_str).collect(),
                ))
            }
            Pending::GeneratedUpdate(p) => {
                let r = p.review();
                Some(scope(
                    "Repo",
                    r.repository,
                    r.active_profiles.iter().map(String::as_str).collect(),
                ))
            }
            Pending::Conversion(p) => {
                let r = p.review();
                Some(scope(
                    "Repo",
                    r.repository,
                    r.active_profiles.iter().map(String::as_str).collect(),
                ))
            }
            Pending::ToolDeclaration(p) => Some(scope(
                "Repo",
                &p.repository,
                p.active_profiles().iter().map(String::as_str).collect(),
            )),
            Pending::LocalInput(p) => Some(scope("Repo", p.review().repository, vec![])),
            Pending::AddSecret(path, _) | Pending::SecretSetup(path, _) => {
                Some(scope("Repo", path, vec![]))
            }
            Pending::DeleteSecret(p) => Some(scope("Repo", p.repository(), vec![])),
            Pending::Clone(p) => Some(scope("Destination", p.destination(), vec![])),
            Pending::Init(p) => Some(scope("Repo", &p.report.repository, vec![])),
            Pending::Bootstrap(p) => Some(scope("Repo", &p.repository, vec![])),
            // These operations are tied to the current session repository. The
            // body still shows exact paths and records from the bound preview.
            Pending::Handoff(_)
            | Pending::ApplyTakeover(_)
            | Pending::Sync(_)
            | Pending::Secret(_) => app.data.as_ref().and_then(|data| {
                let path = data.repository.as_deref()?;
                let profiles = data
                    .profile_rows
                    .iter()
                    .filter(|row| row.on)
                    .map(|row| row.name.as_str())
                    .collect();
                Some(scope("Repo", path, profiles))
            }),
            // Host-level recovery, backup and configuration reviews can target
            // a different repository. Never imply the current repo is the target.
            _ => None,
        };
    }
    if app.tab == Tab::Git && !app.git_view.follows_files {
        return app
            .git_view
            .root
            .as_deref()
            .map(|root| (format!("Git: {}", short_path(root)), None));
    }
    if app.tab == Tab::Checks
        && let Some((report, true)) = &app.check
    {
        return Some((format!("Manifest: {}", short_path(&report.manifest)), None));
    }
    if app.tab == Tab::Recovery {
        return Some(("History: all repositories".into(), None));
    }
    if app.tab == Tab::Tools && app.tools_view.installed_open {
        return Some(("Installed packages: this host".into(), None));
    }
    if app.tab == Tab::Tools && app.tools_view.install_open {
        return Some(("Installs: this host".into(), None));
    }
    let data = app.data.as_ref().filter(|d| d.overview.is_some())?;
    let repository = data.repository.as_deref().map_or_else(
        || "No repository".into(),
        |root| format!("Repo: {}", short_path(root)),
    );
    let profiles = data.repository.as_ref().map(|_| {
        let mut names = data
            .profile_rows
            .iter()
            .filter(|row| row.on)
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>();
        if names.is_empty() {
            names.extend(data.profiles.iter().map(String::as_str));
        }
        profile_label(names)
    });
    Some((repository, profiles))
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    app.hits.begin(area);
    app.shell.page_rows.set(1);
    app.hits.input_focus(
        app.dialog_title().is_none() && (app.form_has_focus() || app.entering_secret_input()),
    );
    if area.width < 48 || area.height < 14 {
        ui::prose(
            frame,
            area,
            "Dort: terminal too small\nResize to 48x14; approval disabled.\nq: exit (waits for worker)",
            ui::warning(),
        );
        if let Some(exit) = app.draft_exit {
            ui::prose(
                frame,
                area,
                &format!("{}\nEnter/Esc keep. d discards.", exit.message()),
                ui::warning(),
            );
        } else if let Some(help) = &app.help {
            let dialog = ui::design::choice_dialog(frame, "Help", &app.hits);
            super::help::draw(frame, dialog.body, app, help);
            strip(frame, dialog.footer, app);
        }
        return;
    }
    let scope = scope_header(app, area.width);
    let areas = ui::chrome::shell(
        frame,
        title(app),
        app.tab,
        app.dry_run,
        app.navigation_block().is_some(),
        &app.hits,
        scope
            .as_ref()
            .map(|(repository, profiles)| ui::chrome::Scope {
                repository,
                profiles: profiles.as_deref(),
                switch: app.can_switch_scope() && app.tab != Tab::Recovery,
                switch_profiles: app.can_switch_scope() && app.registered_repository(),
            }),
    );
    let mut body = super::navigation::local(frame, areas.body, app);
    let draft_about = app
        .shell
        .overlay
        .as_ref()
        .filter(|overlay| matches!(overlay, Overlay::DraftAbout(_)));
    let foreground = app.help.is_some()
        || app.more.is_some()
        || app.choice.is_some()
        || app.draft_exit.is_some()
        || draft_about.is_some();
    if !foreground && !app.is_busy() {
        let bottom_line = |body: &mut Rect| {
            body.height = body.height.saturating_sub(1);
            Rect::new(body.x, body.bottom(), body.width, 1)
        };
        if app.write_warning && body.height > 0 {
            frame.render_widget(
                Paragraph::new(ui::design::badge(
                    "Earlier write failed: Possible partial effects",
                    ui::design::Tone::Error,
                )),
                bottom_line(&mut body),
            );
        }
        if app.error.is_none() && !app.result.visible && body.height > 0 {
            if let Some(notice) = app.interaction_notice {
                let height = (1 + notice.len().div_ceil(usize::from(body.width).max(1)) as u16)
                    .min(3)
                    .min(body.height);
                body.height -= height;
                ui::design::notice(
                    frame,
                    Rect::new(body.x, body.bottom(), body.width, height),
                    "Action unavailable",
                    notice,
                    ui::design::Tone::Attention,
                );
            } else if !app.status.as_str().is_empty() && app.form_page().is_none() {
                let area = bottom_line(&mut body);
                let text = ui::chrome_text(app.status.as_str());
                frame.render_widget(
                    Paragraph::new(ui::chrome_clip(&text, area.width))
                        .style(ui::design::Tone::Neutral.style()),
                    area,
                );
            }
        }
    }
    app.hits.wheel(body, Wheel::Details);
    let (body, footer) = if let Some(title) = app.dialog_title() {
        let dialog = ui::design::choice_dialog(frame, title, &app.hits);
        (dialog.body, dialog.footer)
    } else {
        (body, areas.footer)
    };
    if !foreground {
        if app.error.is_some() || app.is_busy() || app.result.visible {
            super::task_surfaces::draw(frame, body, app);
        } else if app.preview.is_some() {
            preview(frame, body, app);
        } else if let Some(editor) = app.batch_editor.as_ref().filter(|e| e.open) {
            super::batch_ui::draw(frame, body, app, editor);
        } else if let Some(current) = &app.shell.overlay {
            overlay(frame, body, app, current);
        } else if app.loading_history
            && app.tab == Tab::Recovery
            && app.history.page == super::recovery::Page::Interruptions
        {
            ui::prose(frame, body, "Loading recovery history...", ui::muted());
        } else if app.loading_files == Some(super::startup::Loading::List)
            && app.tab == Tab::Files
            && !app.discovering()
        {
            ui::prose(frame, body, "Loading file list...", ui::muted());
        } else if app.loading_repository()
            && match app.tab {
                Tab::Overview => false,
                Tab::Files => !app.discovering(),
                Tab::Git => app.git_view.follows_files && !app.git_view.editing_root,
                Tab::Checks => !app.showing_diagnostics,
                Tab::Tools => app.tools_view.landing(),
                Tab::Scripts => true,
                Tab::Recovery => false,
            }
        {
            if app.tab == Tab::Git {
                app.presented("Choose Git scope", "Enter", Target::Action(Action::GitRoot));
            }
            ui::prose(frame, body, super::app::LOADING_REPOSITORY, ui::muted());
        } else {
            match app.tab {
                Tab::Files if app.files_page == super::inventory::Page::Templates => {
                    app.templates.draw(frame, body, app)
                }
                Tab::Files => super::files::draw(frame, body, app),
                Tab::Git => {
                    app.git_view.draw(frame, body, app.is_busy(), &app.hits);
                    if !app.git_view.text_entry() {
                        for action in [
                            Action::OpenExternal(Tool::Lazygit),
                            Action::GitVersions,
                            Action::GitIncoming,
                            Action::GitCleanup,
                        ] {
                            if app.offers_action(action) && app.action_reason(action).is_none() {
                                app.presented(
                                    action.label(),
                                    shortcut(action),
                                    Target::Action(action),
                                );
                            }
                        }
                    }
                }
                Tab::Tools if app.tools_view.landing() => {
                    super::declared_tools::draw(frame, body, app)
                }
                Tab::Tools => app.tools_view.draw(frame, body, app),
                Tab::Scripts => ui::prose(
                    frame,
                    body,
                    if app.registered_repository() {
                        "Choose Declared, Sources or History."
                    } else {
                        "Choose a registered repository to manage scripts."
                    },
                    ui::muted(),
                ),
                Tab::Overview if app.profiles.open => super::profiles::draw(frame, body, app),
                Tab::Overview => super::observations::overview(frame, body, app),
                Tab::Checks => super::observations::checks(frame, body, app),
                Tab::Recovery => super::recovery::draw(frame, body, app),
            }
        }
    }
    if let Some(exit) = app.draft_exit {
        ui::prose(
            frame,
            body,
            &format!(
                "{}\n\nd discards the changes. Esc keeps them.",
                exit.message()
            ),
            ui::muted(),
        );
    } else if let Some(help) = &app.help {
        super::help::draw(frame, body, app, help);
    } else if let Some(about) = draft_about {
        overlay(frame, body, app, about);
    } else if let Some(choice) = &app.choice {
        choice.draw(
            frame,
            body,
            &app.hits,
            app.interaction_notice.or(app
                .write_warning
                .then_some("Earlier write failed: Possible partial effects")),
        );
    } else if let Some(menu) = &app.more {
        ui::menu::draw(
            frame,
            body,
            &menu.items,
            menu.selected,
            menu.details,
            menu.feedback.or(app.interaction_notice).or(app
                .write_warning
                .then_some("Earlier write failed: Possible partial effects")),
            &app.hits,
        );
    }
    strip(frame, footer, app);
}
