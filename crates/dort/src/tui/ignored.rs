//! Ignore picker. Enter opens details; Unignore is a separate key.
use super::{
    components as ui,
    input::{Target, Wheel},
    workspace::{Region, Scope, Workspace},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::{Paragraph, Row},
};
use std::path::PathBuf;
use ui::collection::{Collection, Header, RowTargets};
use ui::design::Tone;
use ui::reader::field;

fn unignore_target() -> Target {
    Target::Key(ratatui::crossterm::event::KeyEvent::new(
        ratatui::crossterm::event::KeyCode::Char('u'),
        ratatui::crossterm::event::KeyModifiers::NONE,
    ))
}

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    app: &super::app::App,
    paths: &[PathBuf],
    selected: usize,
) {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let details = |frame: &mut Frame, area, focused| {
        let path = paths
            .get(selected)
            .and_then(|p| p.to_str())
            .unwrap_or("No selection");
        let lines = vec![
            field("Saved ignored path", path, Tone::Neutral),
            Line::raw("Discovery hides this path and its descendants on this machine."),
            Line::raw("Unignore opens a review. Parent rules and safety limits still apply."),
        ];
        app.shell
            .page_rows
            .set(ui::reader::titled_pane_rows(area).max(1));
        ui::reader::Reader::new(&app.hits)
            .with_wheel(Wheel::Overlay)
            .report(
                frame,
                area,
                "Ignored path details",
                lines.into(),
                app.shell.scroll,
                focused,
            );
    };
    let [heading, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(area);
    frame.render_widget(
        Paragraph::new("Local HOME discovery preferences").style(ui::muted()),
        heading,
    );
    let active = Region::from_details(app.shell.picker_details);
    let workspace = Workspace::new(Scope::Ignored, body, active, paths.get(selected).is_some());
    workspace.bind(&app.hits);
    if let Some(pane) = workspace.details {
        details(frame, pane, active == Region::Details);
    }
    if active == Region::Details {
        app.presented("Back", "Esc", Target::Back);
        if paths.get(selected).is_some() {
            app.presented("Unignore", "u", unignore_target());
        }
    } else if paths.get(selected).is_some() {
        app.presented(
            "Details",
            "Enter",
            Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        );
        app.presented("Unignore", "u", unignore_target());
    }
    let Some(list) = workspace.queue else { return };
    if paths.is_empty() {
        let block = ui::pane("Ignored paths", true);
        let inner = block.inner(list);
        frame.render_widget(block, list);
        ui::text_view(
            frame,
            inner,
            "No ignored paths. Ignore a path in Discover.".into(),
            0,
        );
        return;
    }
    let collection = Collection::new([Constraint::Percentage(100)], Header::None)
        .titled("Ignored paths", active == Region::Queue);
    let current = paths.get(selected).map(|_| selected);
    let window = collection.window(list, &app.shell.ignored_viewport, paths.len(), current);
    let rows = window.range.map(|index| {
        (
            index,
            Row::new([ui::inline(
                paths[index].to_str().expect("validated ignore path"),
            )]),
        )
    });
    collection.draw(
        frame,
        list,
        rows,
        window.selection,
        RowTargets {
            hits: &app.hits,
            wheel: Some(Wheel::Choices),
            target: |index| Target::Picker(index, false),
        },
    );
}
