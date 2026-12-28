use std::cell::Cell;

use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::Rect,
    text::{Line, Span, Text},
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

use super::{
    design::{PaneFocus, Tone, pane},
    glyphs, inline,
};
use crate::tui::{
    appearance::TextRole,
    input::{Hits, Wheel},
};

pub fn section(title: &str) -> Line<'static> {
    Line::styled(inline(title), TextRole::Heading.style())
}

pub fn field(label: &str, value: &str, tone: Tone) -> Line<'static> {
    padded_field(inline(label), value, tone, 0)
}

pub fn field_styled(label: &str, value: &str, style: ratatui::style::Style) -> Line<'static> {
    field_line(format!("{label}: "), value, style)
}

pub fn fields(rows: Vec<(&str, String, Tone)>, align: bool) -> impl Iterator<Item = Line<'static>> {
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(label, value, tone)| (inline(label), value, tone))
        .collect();
    let width = if align {
        rows.iter()
            .map(|(label, ..)| label.width())
            .max()
            .unwrap_or(0)
    } else {
        0
    };
    rows.into_iter()
        .map(move |(label, value, tone)| padded_field(label, &value, tone, width))
}

fn padded_field(label: String, value: &str, tone: Tone, width: usize) -> Line<'static> {
    let padding = 1 + width.saturating_sub(label.width());
    field_line(format!("{label}:{:padding$}", ""), value, tone.style())
}

pub fn metadata(label: &str, value: &str) -> Line<'static> {
    metadata_styled(label, value, Tone::Neutral.style())
}

pub fn metadata_styled(label: &str, value: &str, style: ratatui::style::Style) -> Line<'static> {
    field_line(format!("{:<13} ", inline(label)), value, style)
}

fn field_line(label: String, value: &str, style: ratatui::style::Style) -> Line<'static> {
    Line::from(vec![
        Span::styled(label, TextRole::Label.style()),
        Span::styled(inline(value), style),
    ])
}

fn metadata_lines(
    value: &serde_json::Value,
    label: &str,
    depth: usize,
    lines: &mut Vec<Line<'static>>,
) {
    match value {
        serde_json::Value::Object(values) if depth < 24 => {
            if !label.is_empty() {
                lines.push(section(&format!("{}{label}", "  ".repeat(depth.min(6)))));
            }
            if values.is_empty() {
                lines.push(metadata(label, "None recorded"));
            }
            for (key, value) in values {
                metadata_lines(value, key, depth + 1, lines);
            }
        }
        serde_json::Value::Array(values) if depth < 24 => {
            lines.push(section(&format!(
                "{}{label} ({})",
                "  ".repeat(depth.min(6)),
                values.len()
            )));
            if values.is_empty() {
                lines.push(Line::raw("None recorded"));
            }
            for (index, value) in values.iter().enumerate() {
                metadata_lines(value, &(index + 1).to_string(), depth + 1, lines);
            }
        }
        serde_json::Value::String(value) => lines.push(metadata(label, value)),
        serde_json::Value::Null => lines.push(metadata(label, "Not recorded")),
        value => lines.push(metadata(label, &value.to_string())),
    }
}

/// Display an existing text or JSON report. Use section and field for typed data.
pub fn review_text(body: &str) -> Text<'static> {
    if body.trim_start().starts_with(['{', '['])
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(body)
    {
        let mut lines = Vec::new();
        metadata_lines(&value, "", 0, &mut lines);
        return Text::from(lines);
    }
    let lines = body
        .split_terminator('\n')
        .enumerate()
        .map(|(index, line)| review_line(index, line));
    Text::from(lines.collect::<Vec<_>>())
}

pub(crate) fn review_line(index: usize, line: &str) -> Line<'static> {
    let trimmed = line.trim_start_matches(' ');
    if let Some((label, value)) = line.split_once(" | ")
        && let Some((role, text)) = match label.trim() {
            "OLD" => Some((TextRole::Blocker, TextRole::Blocker)),
            "NEW" => Some((TextRole::Success, TextRole::Success)),
            "SAME" | "Same" => Some((TextRole::Note, TextRole::Note)),
            "Source" | "Local" => Some((TextRole::Label, TextRole::Value)),
            _ => None,
        }
    {
        return Line::from(vec![
            Span::styled(format!("{label} "), role.style()),
            Span::styled(inline(value), text.style()),
        ]);
    }
    let label = trimmed.split_once(':').map_or(trimmed, |(label, _)| label);
    let status = match label {
        "BLOCKED" | "Blocked" | "Blocker" => Some(TextRole::Blocker),
        "Warning" => Some(TextRole::Warning),
        _ => None,
    };
    if let Some(role) = status {
        Line::styled(inline(line), role.style())
    } else if index != 0
        && let Some(effect) = trimmed.strip_prefix("- ")
    {
        let indent = &line[..line.len() - trimmed.len()];
        Line::from(vec![
            Span::styled(
                format!("{indent}{} ", glyphs::PENDING),
                TextRole::Heading.style(),
            ),
            Span::raw(inline(effect)),
        ])
    } else if let Some((label, value)) = line.split_once(": ") {
        field(label, value, Tone::Neutral)
    } else if trimmed.ends_with(':') || index == 0 {
        section(line)
    } else {
        Line::raw(inline(line))
    }
}

pub struct Reader<'a> {
    hits: &'a Hits,
    wheel: Wheel,
}
impl<'a> Reader<'a> {
    pub fn new(hits: &'a Hits) -> Self {
        Self {
            hits,
            wheel: Wheel::Details,
        }
    }

    pub fn with_wheel(mut self, wheel: Wheel) -> Self {
        self.wheel = wheel;
        self
    }

    pub fn report(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: &str,
        body: Text<'static>,
        offset: u16,
        focus: impl Into<PaneFocus>,
    ) {
        self.hits.wheel(area, self.wheel);
        self.hits.set_page_rows(titled_pane_rows(area));
        let rows = report(frame, area, title, body, offset, focus);
        self.hits.observe_render(rows);
    }

    pub fn wrapped(&self, frame: &mut Frame, area: Rect, body: Text<'static>, offset: u16) {
        self.hits.wheel(area, self.wheel);
        self.hits.set_page_rows(area.height);
        let rows = text_view(frame, area, body, offset);
        self.hits.observe_render(rows);
    }

    pub fn review(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: Option<&str>,
        body: &Text<'static>,
        stage: ReviewStage,
        scroll: &ReviewScroll,
    ) {
        self.hits.wheel(area, self.wheel);
        let inner = if let Some(title) = title {
            let block = pane(title, false);
            let inner = block.inner(area);
            frame.render_widget(block, area);
            inner
        } else {
            area
        };
        let rows = text_view_at(frame, inner, body, scroll.offset.get());
        scroll.offset.set(rows.start);
        scroll.page.set(inner.height.max(1));
        self.hits.observe_review(stage, rows);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReviewStage {
    Changes,
    Generated,
    HostValues,
    TemplateSource,
    DeclaredCheck,
    InstallMissing,
    InstalledInspect,
    CloseRecord,
    ScriptOutputExport,
}

#[derive(Clone, Copy)]
pub struct VisibleRows {
    pub area: Rect,
    pub start: usize,
    pub max_scroll: usize,
}
impl VisibleRows {
    pub fn shows_tail(self) -> bool {
        !self.area.is_empty() && self.start == self.max_scroll
    }
}

pub struct ReviewScroll {
    offset: Cell<usize>,
    page: Cell<u16>,
}
impl Default for ReviewScroll {
    fn default() -> Self {
        Self {
            offset: Cell::new(0),
            page: Cell::new(4),
        }
    }
}
impl ReviewScroll {
    pub fn key(&self, hits: &Hits, stage: ReviewStage, code: KeyCode) {
        let old = self.offset.get();
        let mut offset = old;
        if !ScrollKeys::new(1, self.page.get())
            .with_end()
            .apply_at(&mut offset, code)
        {
            return;
        }
        if code != KeyCode::End
            && let Some(end) = hits.review_end(stage)
        {
            offset = offset.min(end);
        }
        if offset != old {
            self.offset.set(offset);
            hits.hide_review_tail();
        }
    }
}

pub struct ScrollKeys {
    line: u16,
    page: u16,
    end: bool,
}
impl ScrollKeys {
    pub const DETAILS: Self = Self::new(1, 2);

    pub const fn new(line: u16, page: u16) -> Self {
        Self {
            line,
            page,
            end: false,
        }
    }

    pub fn with_end(mut self) -> Self {
        self.end = true;
        self
    }

    pub fn apply(self, offset: &mut u16, code: KeyCode) -> bool {
        let mut rows = usize::from(*offset);
        let handled = self.apply_at(&mut rows, code);
        *offset = rows.min(usize::from(u16::MAX)) as u16;
        handled
    }
    fn apply_at(self, offset: &mut usize, code: KeyCode) -> bool {
        *offset = match code {
            KeyCode::Down => offset.saturating_add(usize::from(self.line)),
            KeyCode::Up => offset.saturating_sub(usize::from(self.line)),
            KeyCode::PageDown => offset.saturating_add(usize::from(self.page)),
            KeyCode::PageUp => offset.saturating_sub(usize::from(self.page)),
            KeyCode::Home => 0,
            KeyCode::End if self.end => usize::MAX,
            _ => return false,
        };
        true
    }
}

pub fn titled_pane_rows(area: Rect) -> u16 {
    area.height.saturating_sub(1).max(1)
}

/// Scroll a report by wrapped terminal rows.
pub fn report(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    body: Text<'static>,
    offset: u16,
    focus: impl Into<PaneFocus>,
) -> VisibleRows {
    let block = pane(title, focus);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    text_view(frame, inner, body, offset)
}
pub fn text_view(frame: &mut Frame, inner: Rect, body: Text<'static>, offset: u16) -> VisibleRows {
    text_view_at(frame, inner, &body, usize::from(offset))
}
fn row_prefix(mut pieces: impl Iterator<Item = (usize, bool)>, width: usize) -> usize {
    let mut len = 0;
    let mut used = 0;
    let mut break_len = 0;
    let mut break_cells = 0;
    while let Some((cells, space)) = pieces.next() {
        if len > 0 && used + cells > width {
            if !space && break_len != 0 {
                let mut word_cells = used - break_cells + cells;
                while word_cells <= width {
                    match pieces.next() {
                        Some((cells, false)) => word_cells += cells,
                        _ => return break_len,
                    }
                }
            }
            return len;
        }
        len += 1;
        used += cells;
        if space {
            break_len = len;
            break_cells = used;
        }
    }
    len
}

fn visual_rows<'a>(body: &'a Text<'_>, width: usize) -> Vec<Line<'a>> {
    let mut rows = Vec::new();
    for line in &body.lines {
        if let [span] = line.spans.as_slice()
            && span.content.bytes().all(|byte| matches!(byte, b' '..=b'~'))
            && !span.content.is_empty()
        {
            let style = body.style.patch(line.style).patch(span.style);
            let mut text = span.content.as_ref();
            while text.len() > width {
                let end = row_prefix(text.bytes().map(|byte| (1, byte == b' ')), width);
                let (row, rest) = text.split_at(end);
                rows.push(Line::styled(row, style));
                text = rest;
            }
            rows.push(Line::styled(text, style));
            continue;
        }
        let graphemes: Vec<_> = line.styled_graphemes(body.style).collect();
        let mut remaining = graphemes.as_slice();
        loop {
            let end = row_prefix(
                remaining
                    .iter()
                    .map(|g| (g.symbol.width(), g.symbol == " ")),
                width,
            );
            let (row, rest) = remaining.split_at(end);
            rows.push(Line::from(
                row.iter()
                    .map(|g| Span::styled(g.symbol, g.style))
                    .collect::<Vec<_>>(),
            ));
            if rest.is_empty() {
                break;
            }
            remaining = rest;
        }
    }
    rows
}

pub fn text_view_at(
    frame: &mut Frame,
    inner: Rect,
    body: &Text<'static>,
    offset: usize,
) -> VisibleRows {
    let lines = visual_rows(body, usize::from(inner.width).max(1));
    let max_scroll = lines.len().saturating_sub(usize::from(inner.height));
    let start = offset.min(max_scroll);
    frame.render_widget(
        Paragraph::new(Text::from(
            lines
                .into_iter()
                .skip(start)
                .take(usize::from(inner.height))
                .collect::<Vec<_>>(),
        )),
        inner,
    );
    VisibleRows {
        area: inner,
        start,
        max_scroll,
    }
}
