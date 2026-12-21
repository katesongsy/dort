use super::{Reader, preview};
use crate::tui::input::{Target, Wheel};
use crate::tui::workspace::{Region, Scope, Workspace};
use crate::tui::{components as ui, inventory::Search};
use dort_core::git::Status;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span, Text},
    widgets::{Cell, Paragraph, Row},
};
use std::path::Path;
use ui::collection::{Collection, Header, RowTargets};
use ui::design::Tone;
use ui::reader::{field, section};

pub(super) struct View<'a> {
    pub hits: &'a crate::tui::input::Hits,
    pub root: Option<&'a Path>,
    pub follows_files: bool,
    pub status: Option<&'a Status>,
    pub search: &'a Search,
    pub visible: &'a [usize],
    pub selected: usize,
    pub viewport: &'a crate::tui::navigation::ListViewport,
    pub reader: Reader,
    pub active: Region,
    pub preview: &'a preview::State,
    pub scroll: u16,
    pub busy: bool,
}
fn status_tone(kind: &str) -> Tone {
    match kind {
        "ordinary" => Tone::Neutral,
        "unmerged" => Tone::Error,
        "rename_or_copy" | "untracked" => Tone::Attention,
        _ => Tone::Attention,
    }
}

fn xy_tone(xy: &str) -> Tone {
    if xy == "??" {
        Tone::Attention
    } else if xy.contains('U') || xy == "AA" || xy == "DD" {
        Tone::Error
    } else {
        Tone::Neutral
    }
}
fn details(view: &View<'_>, fallback: Option<&str>) -> Text<'static> {
    let mut lines = Vec::new();
    let mut entry_facts = Vec::new();
    if view.visible.contains(&view.selected) {
        if let Some(entry) = view
            .status
            .and_then(|status| status.entries.get(view.selected))
        {
            lines.push(field("Path", &format!("{:?}", entry.path), Tone::Neutral));
            lines.push(field("Status", &entry.kind, status_tone(&entry.kind)));
            if let Some(original) = &entry.original_path {
                lines.push(field(
                    "Original path",
                    &format!("{original:?}"),
                    Tone::Neutral,
                ));
            }
            if let Some(xy) = &entry.xy {
                entry_facts.push(field("Staged / unstaged", xy, xy_tone(xy)));
            }
        }
    } else {
        lines.push(Line::raw(match view.status {
            None => "Status unavailable. Choose a Git repository, then refresh.",
            Some(status) if status.entries.is_empty() => "No changes.",
            Some(_) => "No entry selected. Clear the filter or refresh.",
        }));
    }
    if let Some(reason) = fallback {
        lines.push(Line::styled(ui::inline(reason), Tone::Attention.style()));
    }
    lines.push(Line::raw("Status is read-only."));
    lines.push(Line::default());
    lines.push(section("Git scope | read-only"));
    lines.push(field(
        "Git-only root",
        &view
            .root
            .map_or_else(|| "Not selected".into(), |root| format!("{root:?}")),
        Tone::Neutral,
    ));
    lines.push(field(
        "Selection",
        if view.follows_files {
            "current file repository"
        } else {
            "independent session choice"
        },
        Tone::Neutral,
    ));
    lines.extend(entry_facts);
    if let Some(status) = view.status {
        lines.push(field(
            "Entries",
            &status.entries.len().to_string(),
            Tone::Neutral,
        ));
        if !status.branch.is_empty() {
            lines.push(Line::default());
            lines.push(section("Branch headers"));
            lines.extend(
                status
                    .branch
                    .iter()
                    .map(|header| Line::raw(ui::inline(header))),
            );
        }
    } else {
        lines.push(field("Entries", "Unknown", Tone::Neutral));
    }
    lines.push(Line::default());
    lines.push(Line::raw("Git needs a trusted executable and an exact non-bare root. No manifest or registration needed."));
    Text::from(lines)
}
fn filter(frame: &mut Frame, area: Rect, view: &View<'_>) {
    ui::design::filter_cursor(
        frame,
        area,
        "Filter changes",
        &view.search.query,
        (view.search.editing && view.hits.input_focus_allowed() && !view.busy)
            .then(|| view.search.query.cursor()),
    );
}

pub(super) fn draw(frame: &mut Frame, area: Rect, view: View<'_>) {
    let branch = view
        .status
        .filter(|_| area.height >= 12)
        .map(|status| status.branch.join(" | "));
    let sections = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(u16::from(branch.is_some())),
        Constraint::Min(3),
    ])
    .split(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                if view.status.is_some() {
                    format!("{} displayed | ", view.visible.len())
                } else {
                    "Not loaded | ".into()
                },
                ui::muted(),
            ),
            Span::raw(ui::short_field(
                "Root",
                view.root.and_then(|p| p.to_str()).unwrap_or("not selected"),
                area.width.saturating_sub(24),
            )),
        ])),
        sections[0],
    );
    filter(frame, sections[1], &view);
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let content = sections[3];
    let workspace = Workspace::new(Scope::Git, content, view.active, !view.visible.is_empty());
    let wide = workspace.is_split();
    workspace.bind(view.hits);
    let action = if view.search.editing {
        Some((
            "Done",
            "Enter",
            crate::tui::input::Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        ))
    } else if view.active == Region::Details {
        Some(("Back", "Esc", crate::tui::input::Target::Back))
    } else if !view.visible.is_empty() {
        Some((
            match (view.preview.available(), wide) {
                (true, true) => "Focus patch",
                (true, false) => "Open patch",
                _ => "Details",
            },
            "Enter",
            crate::tui::input::Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        ))
    } else if view.status.is_none() {
        Some((
            "Choose Git scope",
            "Enter",
            crate::tui::input::Target::Action(crate::tui::shell::Action::GitRoot),
        ))
    } else {
        None
    };
    if let Some((label, key, target)) = action {
        view.hits.present(ui::ActionButton { label, key, target });
    }
    view.hits.present(ui::ActionButton {
        label: if view.reader == Reader::Metadata && view.active == Region::Details {
            "Entries"
        } else {
            "Scope details"
        },
        key: "F3",
        target: crate::tui::input::Target::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
    });
    view.hits
        .click(sections[1], crate::tui::input::Target::Filter);
    if let Some(branch) = branch {
        frame.render_widget(
            Paragraph::new(ui::clip(&branch, area.width)).style(ui::muted()),
            sections[2],
        );
    }
    if let Some(pane) = workspace.details {
        let focused = workspace.active == Region::Details;
        if view.reader == Reader::Metadata || !view.preview.draw(frame, pane, view.hits, focused) {
            draw_details(frame, pane, &view, view.preview.fallback(), focused);
        }
    }
    let Some(list) = workspace.queue else { return };
    let title = view
        .status
        .map(|status| format!("Details | {} entries", status.entries.len()))
        .unwrap_or_else(|| "Details | Unknown".into());
    let focused = view.active == Region::Queue;
    if view.visible.is_empty() {
        let block = ui::pane(&title, focused);
        let inner = block.inner(list);
        frame.render_widget(block, list);
        let text = match view.status {
            None => "Status unavailable. Choose a Git repository, then refresh.",
            Some(status) if status.entries.is_empty() => "No changes.",
            Some(_) => "No matches. Clear the filter.",
        };
        ui::text_view(frame, inner, Text::raw(text), 0);
    } else if let Some(status) = view.status {
        let kind_width = 14;
        let xy_width = 2;
        let path_width = list.width.saturating_sub(kind_width + xy_width + 4);
        let widths = [
            Constraint::Min(8),
            Constraint::Length(kind_width),
            Constraint::Length(xy_width),
        ];
        let collection = Collection::new(widths, Header::Heading(["PATH", "KIND", "XY"]))
            .titled(&title, focused);
        let selected = view.visible.iter().position(|&i| i == view.selected);
        let window = collection.window(list, view.viewport, view.visible.len(), selected);
        let rows = view.visible[window.range].iter().map(|&index| {
            let entry = &status.entries[index];
            (
                index,
                Row::new([
                    Cell::from(ui::clip(&entry.path, path_width)),
                    Cell::from(ui::inline(&entry.kind)).style(status_tone(&entry.kind).style()),
                    Cell::from(ui::inline(entry.xy.as_deref().unwrap_or("-")))
                        .style(xy_tone(entry.xy.as_deref().unwrap_or("-")).style()),
                ]),
            )
        });
        collection.draw(
            frame,
            list,
            rows,
            window.selection,
            RowTargets {
                hits: view.hits,
                wheel: Some(Wheel::Rows),
                target: Target::Row,
            },
        );
    }
}
fn draw_details(
    frame: &mut Frame,
    area: Rect,
    view: &View<'_>,
    fallback: Option<&str>,
    focused: bool,
) {
    ui::reader::Reader::new(view.hits).report(
        frame,
        area,
        "Git details",
        details(view, fallback),
        view.scroll,
        focused,
    );
}
