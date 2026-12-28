//! Shared visual components. Metadata is escaped before styling.
pub mod approval;
pub mod choice;
pub mod chrome;
pub mod collection;
pub mod dashboard;
pub mod design;
pub mod glyphs;
pub mod help;
pub mod menu;
pub mod motion;
pub mod navigation;
pub mod reader;
pub use design::pane;
pub use reader::{metadata, report, review_text, text_view};

pub fn short_field(label: &str, value: &str, width: u16) -> String {
    let escaped = inline(&format!("{value:?}"));
    let available = usize::from(width.saturating_sub(6))
        .saturating_sub(label.len())
        .max(4);
    let shown = if escaped.width() > available {
        format!("...{}", cell_tail(&escaped, available - 3))
    } else {
        escaped
    };
    format!("{label}: {shown}")
}

use super::appearance::{SELECTION, TextRole};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Status messages distinguish controlled UI decoration from runtime metadata.
/// Owned strings are escaped by default; explicit chrome composition must escape
/// each dynamic metadata fragment first. No global unescape is performed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusText(String);
impl StatusText {
    pub fn chrome(text: String) -> Self {
        Self(text)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl From<String> for StatusText {
    fn from(text: String) -> Self {
        Self(super::views::safe(&text))
    }
}
impl From<&'static str> for StatusText {
    fn from(text: &'static str) -> Self {
        Self(text.into())
    }
}
impl std::ops::Deref for StatusText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl PartialEq<&str> for StatusText {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}
impl std::fmt::Display for StatusText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
pub fn accent() -> Style {
    TextRole::Heading.style()
}
/// Subdued secondary text, such as a directory name in a mixed list.
pub fn note() -> Style {
    crate::tui::appearance::TextRole::Note.style()
}
pub fn muted() -> Style {
    TextRole::Value.style()
}
pub fn selected() -> Style {
    heading().bg(SELECTION)
}
pub fn heading() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}
pub fn warning() -> Style {
    TextRole::Warning.style()
}
pub fn danger() -> Style {
    TextRole::Blocker.style()
}
pub fn success() -> Style {
    design::Tone::Success.style()
}
pub fn state(label: &str) -> Style {
    match label {
        "Damaged" => danger(),
        "Blocked" | "Needs apply" => warning(),
        "Eligible" | "Linked" | "Pinned" => success(),
        "Managed" | "Template" => accent(),
        "Checking..." | "Not eligible" | "Ineligible" | "Not selected" | "No longer selected"
        | "Unknown" => note(),
        _ => {
            debug_assert!(false, "unstyled state label: {label}");
            Style::default()
        }
    }
}
pub fn inline(value: &str) -> String {
    super::views::safe(value).replace('\n', "\\n")
}
/// Chrome text: escape control characters, keep printable Unicode such as
/// spinner frames and box drawing. Titles are app-composed, never provider output.
pub fn chrome_text(value: &str) -> String {
    super::views::safe(value).replace('\n', "\\n")
}
pub fn cell_tail(value: &str, width: usize) -> &str {
    let mut used = 0;
    let mut start = value.len();
    for (index, grapheme) in value.grapheme_indices(true).rev() {
        used += grapheme.width();
        if used > width {
            break;
        }
        start = index;
    }
    &value[start..]
}

pub fn cell_chunks(value: &str, width: usize) -> impl Iterator<Item = &str> {
    let mut remaining = value;
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let mut used = 0;
        let mut end = 0;
        for grapheme in remaining.graphemes(true) {
            used += grapheme.width();
            if end > 0 && used > width {
                break;
            }
            end += grapheme.len();
        }
        let (part, tail) = remaining.split_at(end);
        remaining = tail;
        Some(part)
    })
}

pub fn clip(value: &str, width: u16) -> String {
    chrome_clip(&inline(value), width)
}
/// Preserve the distinguishing tail of a path in a constrained collection.
pub fn clip_path(value: &str, width: u16) -> String {
    let value = inline(value);
    let width = usize::from(width);
    if value.width() <= width {
        value
    } else if width >= 4 {
        format!("...{}", cell_tail(&value, width - 3))
    } else {
        cell_tail(&value, width).to_owned()
    }
}
/// Trusted decoration plus already-escaped metadata only. Never pass raw paths,
/// provider output or user input here. Clip by terminal cells, not UTF-8 bytes.
pub fn chrome_clip(value: &str, width: u16) -> String {
    let max = usize::from(width);
    if Line::raw(value).width() <= max {
        return value.to_owned();
    }
    let budget = max.saturating_sub(if max >= 4 { 3 } else { 0 });
    let mut out = String::new();
    let mut used = 0;
    for grapheme in Span::raw(value).styled_graphemes(Style::default()) {
        let symbol = grapheme.symbol;
        let w = Span::raw(symbol).width();
        if used + w > budget {
            break;
        }
        out.push_str(symbol);
        used += w;
    }
    if max >= 4 {
        out.push_str("...");
    }
    out
}
#[derive(Clone, Copy)]
pub struct ActionButton {
    pub label: &'static str,
    pub key: &'static str,
    pub target: super::input::Target,
}
impl ActionButton {
    /// Match the same declared shortcut that the footer and More display.
    pub fn matches_key(self, code: ratatui::crossterm::event::KeyCode) -> bool {
        use ratatui::crossterm::event::KeyCode;
        match code {
            KeyCode::Char(' ') => self.key == "Space",
            KeyCode::Char(c) => self.key.chars().count() == 1 && self.key.starts_with(c),
            KeyCode::Enter => self.key == "Enter",
            KeyCode::Esc => self.key == "Esc",
            KeyCode::Tab => self.key == "Tab",
            KeyCode::Delete => self.key == "Delete",
            KeyCode::F(number) => {
                self.key.strip_prefix('F').and_then(|n| n.parse().ok()) == Some(number)
            }
            _ => false,
        }
    }
}
pub fn done(hits: &super::input::Hits) {
    hits.present(ActionButton {
        label: "Done",
        key: "Enter",
        target: super::input::Target::Done,
    });
}
pub struct Feedback<'a> {
    pub text: &'a str,
    pub tone: design::Tone,
}
pub struct FormActions<'a> {
    pub cursor: Option<usize>,
    pub choices: &'a [usize],
    /// Field index and on/off state for rows without a text input.
    pub toggles: &'a [(usize, bool)],
    pub buttons: &'a [ActionButton],
    pub feedback: Option<Feedback<'a>>,
}
/// Fields own input focus; the application shell owns the single action strip.
pub fn field_page(
    frame: &mut Frame,
    area: Rect,
    fields: &[(&str, &str)],
    focus: usize,
    hits: &super::input::Hits,
    field_target: impl Fn(usize) -> super::input::Target,
    controls: FormActions<'_>,
) -> u16 {
    let cursor = controls.cursor;
    let choices = controls.choices;
    let toggles = controls.toggles;
    let fields_area = action_bar(frame, area, hits, controls);
    let count = usize::from(fields_area.height / 2).max(1);
    let focus = focus.min(fields.len().saturating_sub(1));
    let start = focus.saturating_sub(count.saturating_sub(1));
    for i in (start..fields.len()).take(count) {
        let y = fields_area.y + (i - start) as u16 * 2;
        if y + 1 >= fields_area.bottom() {
            break;
        }
        let active = i == focus && hits.input_focus_allowed();
        frame.render_widget(
            Paragraph::new(inline(fields[i].0)).style(TextRole::Label.style()),
            Rect::new(fields_area.x, y, fields_area.width, 1),
        );
        let rect = Rect::new(fields_area.x, y + 1, fields_area.width, 1);
        if let Some(on) = toggles
            .iter()
            .find(|(index, _)| *index == i)
            .map(|(_, on)| *on)
        {
            design::toggle(frame, rect, on, active);
        } else if choices.contains(&i) {
            design::choice(frame, rect, fields[i].1, active);
        } else {
            design::filter_cursor(
                frame,
                rect,
                "",
                fields[i].1,
                active.then(|| cursor.unwrap_or(fields[i].1.len())),
            );
        }
        hits.click(
            Rect::new(fields_area.x, y, fields_area.width, 2),
            field_target(i),
        );
    }
    count.min(fields.len().max(1)) as u16
}
/// Register foreground actions, without allocating another toolbar or hint row.
pub fn action_bar(
    frame: &mut Frame,
    area: Rect,
    hits: &super::input::Hits,
    controls: FormActions<'_>,
) -> Rect {
    for action in controls.buttons {
        hits.present(*action);
    }
    let Some(feedback) = controls.feedback else {
        return area;
    };
    let text = super::views::safe(feedback.text);
    // The full diagnostic remains available in contextual Help even when
    // the form has only room for a short preview.
    hits.set_feedback(text.clone());
    let max_height = usize::from(area.height.saturating_sub(4)).min(8);
    if max_height < 2 {
        return area;
    }
    let mut rows = feedback_lines(&text, usize::from(area.width).max(1));
    let mut lines = rows
        .by_ref()
        .take(max_height - 1)
        .map(Line::raw)
        .collect::<Vec<_>>();
    if rows.next().is_some() {
        if lines.len() > 1 {
            lines.pop();
        }
        lines.push(Line::raw(chrome_clip("F1 Help: full details", area.width)));
    }
    let label = match feedback.tone {
        design::Tone::Neutral => "Note",
        design::Tone::Success => "Complete",
        design::Tone::Attention => "Needs attention",
        design::Tone::Error => "Invalid input",
    };
    lines.insert(0, design::badge(label, feedback.tone));
    let height = lines.len() as u16;
    frame.render_widget(
        Paragraph::new(Text::from(lines)),
        Rect::new(area.x, area.bottom() - height, area.width, height),
    );
    Rect::new(area.x, area.y, area.width, area.height - height)
}
/// Wrap escaped text by terminal display cells, never by byte offsets.
/// Long tokens are split only between grapheme clusters. Keep whitespace
/// so the diagnostic reader can show the complete original explanation.
pub(super) fn feedback_lines(text: &str, width: usize) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(move |mut line| {
        let mut empty = line.is_empty();
        std::iter::from_fn(move || {
            if empty {
                empty = false;
                return Some("");
            }
            if line.is_empty() {
                return None;
            }
            let part = cell_chunks(line, width.max(1))
                .next()
                .expect("nonempty line");
            let end = if part.len() < line.len() {
                part.grapheme_indices(true)
                    .rev()
                    .find(|(i, g)| *i > 0 && *g == " ")
                    .map_or(part.len(), |(i, g)| i + g.len())
            } else {
                part.len()
            };
            let (row, rest) = line.split_at(end);
            line = rest;
            Some(row)
        })
    })
}

/// Trusted UI prose composed only with escaped metadata at dynamic boundaries.
pub fn chrome_prose(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(text).style(style).wrap(Wrap { trim: false }),
        area,
    );
}
pub fn prose(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(super::views::safe(text))
            .style(style)
            .wrap(Wrap { trim: false }),
        area,
    );
}

#[cfg(test)]
mod feedback_tests {
    use super::*;

    #[test]
    fn feedback_wraps_unicode_without_losing_graphemes_or_text() {
        for text in [
            "界".repeat(30),
            "👩‍💻".repeat(40),
            "e\u{301}".repeat(90),
            format!("Invalid path: /{}", "界abc/".repeat(60)),
            "a\\x1b".repeat(60),
        ] {
            for width in [1, 2, 48, 49, 80, 140, 180] {
                let rows = feedback_lines(&text, width).collect::<Vec<_>>();
                assert_eq!(rows.concat(), text);
                for row in rows {
                    assert!(row.width() <= width || row.graphemes(true).count() == 1);
                }
            }
        }
        assert_eq!(
            feedback_lines("one\n\nthree", 80).collect::<Vec<_>>(),
            ["one", "", "three"]
        );
    }
}
