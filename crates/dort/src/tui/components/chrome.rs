//! One shared shell: location, optional destination rail, working area and one strip.
use super::{self as ui, design, glyphs};
use crate::tui::{
    app::Tab,
    input::{Hits, Target},
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};

const RAIL_WIDTH: u16 = 16;
const RAIL_GAP: u16 = 1;

pub struct Areas {
    pub body: Rect,
    pub footer: Rect,
}
pub struct Scope<'a> {
    pub repository: &'a str,
    pub profiles: Option<&'a str>,
    pub switch: bool,
    pub switch_profiles: bool,
}

pub fn shell(
    frame: &mut Frame,
    title: &'static str,
    tab: Tab,
    dry_run: bool,
    blocked: bool,
    hits: &Hits,
    scope: Option<Scope<'_>>,
) -> Areas {
    let area = frame.area();
    let suffix = if dry_run { " [DRY RUN]" } else { "" };
    let title_start = "Dort / ".len()
        + title
            .rsplit_once(" / ")
            .map_or(0, |(section, _)| section.len() + " / ".len());
    let rail_visible = area.width >= crate::tui::workspace::SPLIT_MIN_WIDTH + RAIL_WIDTH + RAIL_GAP;
    // Keep the task title intact whenever it can fit; compact layouts share
    // the second row between the section picker and session scope.
    let sections_width = if rail_visible { 0 } else { 13 };
    let title_required = (title.len() + "Dort / ".len() + suffix.len()) as u16;
    let min_scope = if scope.as_ref().is_some_and(|scope| scope.profiles.is_some()) {
        42
    } else if scope.is_some() {
        24
    } else {
        0
    };
    let sections_on_title =
        !rail_visible && title_required.saturating_add(sections_width) <= area.width;
    let second_row = (!rail_visible && scope.is_some())
        || area.width < title_required.saturating_add(min_scope + sections_width);
    let scope_width = if scope.is_none() {
        0
    } else if second_row {
        area.width
            .saturating_sub(if sections_on_title { 0 } else { sections_width })
    } else {
        area.width
            .saturating_sub(title_required + 1)
            .min(area.width * 2 / 5)
            .max(min_scope)
    };
    let title_width = area.width.saturating_sub(if second_row {
        if sections_on_title { sections_width } else { 0 }
    } else {
        scope_width + sections_width
    });
    let scope_gap = u16::from(scope.is_some() && !second_row);
    let title = ui::chrome_clip(
        &format!("Dort / {title}"),
        title_width.saturating_sub(suffix.len() as u16 + scope_gap),
    );
    let (brand, location) = title.split_at("Dort".len().min(title.len()));
    let (location, title) = location.split_at((title_start - brand.len()).min(location.len()));
    let title = Line::from(vec![
        Span::styled(brand, design::brand()),
        Span::styled(location, design::muted_chrome()),
        Span::styled(title, ui::heading()),
        Span::styled(suffix, ui::heading()),
    ]);
    frame.render_widget(
        Paragraph::new(title).style(design::chrome()),
        Rect::new(area.x, area.y, title_width, 1),
    );
    if let Some(scope) = scope {
        let scope_area = Rect::new(
            area.right() - scope_width,
            area.y + u16::from(second_row),
            scope_width,
            1,
        );
        render_scope(frame, scope_area, scope, hits);
    }
    if !rail_visible {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let sections = Rect::new(
            area.right()
                .saturating_sub(sections_width + if sections_on_title { 0 } else { scope_width }),
            area.y + u16::from(second_row && !sections_on_title),
            sections_width,
            1,
        );
        let style = if blocked {
            design::muted_chrome()
        } else {
            design::secondary_key()
        };
        frame.render_widget(Paragraph::new(" F8 Sections").style(style), sections);
        hits.click(
            sections,
            if blocked {
                Target::NavigationBlocked
            } else {
                Target::Key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE))
            },
        );
    }
    let footer = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
    let mut body = Rect::new(
        area.x,
        area.y + 1 + u16::from(second_row),
        area.width,
        area.height.saturating_sub(2 + u16::from(second_row)),
    );
    if rail_visible {
        let rail = Rect::new(body.x, body.y, RAIL_WIDTH, body.height);
        let choices = crate::tui::navigation::SECTION_ORDER
            .into_iter()
            .filter_map(crate::tui::navigation::section_tab);
        for (index, destination) in choices.enumerate() {
            let (label, key) = crate::tui::navigation::section_hint(destination);
            if index as u16 >= rail.height {
                break;
            }
            let row = Rect::new(rail.x, rail.y + index as u16, rail.width, 1);
            let active = destination == tab;
            let (marker, style) = if active {
                let style = design::active_tab();
                (
                    Span::styled(glyphs::EXPAND, design::focus_marker(style)),
                    style,
                )
            } else {
                (Span::raw(" "), ui::muted())
            };
            let label_width = usize::from(row.width - 4);
            let line = Line::from(vec![
                marker,
                Span::raw(format!(" {label:label_width$}")),
                Span::styled(key.to_string(), if active { style } else { ui::note() }),
            ]);
            frame.render_widget(Paragraph::new(line).style(style), row);
            hits.click(
                row,
                if blocked {
                    Target::NavigationBlocked
                } else {
                    Target::Destination(destination)
                },
            );
        }
        body.x += rail.width + RAIL_GAP;
        body.width = body.width.saturating_sub(rail.width + RAIL_GAP);
    }
    Areas { body, footer }
}

fn render_scope(frame: &mut Frame, area: Rect, scope: Scope<'_>, hits: &Hits) {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut segments = vec![(scope.repository, 'p', scope.switch)];
    if let Some(profiles) = scope.profiles {
        segments.push((profiles, 't', scope.switch_profiles));
    }
    let width = area.width / segments.len() as u16;
    let mut x = area.x;
    for (label, key, switch) in segments {
        let cell = Rect::new(x, area.y, width, 1);
        let style = if switch {
            design::secondary_key()
        } else {
            design::muted_chrome()
        };
        let hint = if switch {
            if width < 23 {
                format!(" ^{}", key.to_ascii_uppercase())
            } else {
                format!(" Ctrl-{}", key.to_ascii_uppercase())
            }
        } else {
            String::new()
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    ui::chrome_clip(label, width.saturating_sub(hint.len() as u16 + 1)),
                    style,
                ),
                Span::styled(hint, design::muted_chrome()),
            ])),
            cell,
        );
        if switch {
            hits.click(
                cell,
                Target::Key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL)),
            );
        }
        x += width;
    }
}
