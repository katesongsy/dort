use super::{accent, heading, note, reader};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Text},
};

pub struct Section {
    pub label: &'static str,
    pub text: &'static str,
}

pub struct Guide {
    pub title: &'static str,
    pub intro: &'static str,
    pub sections: &'static [Section],
}

fn paragraph(text: &str, width: u16, lines: &mut Vec<Line<'static>>) {
    lines.extend(
        super::feedback_lines(text, usize::from(width).max(1))
            .map(|line| Line::raw(line.to_owned())),
    );
}
#[cfg(test)]
pub fn draw(
    frame: &mut Frame,
    area: Rect,
    guide: &'static Guide,
    offset: usize,
) -> reader::VisibleRows {
    draw_context(frame, area, guide, offset, None, &[])
}

pub fn draw_context(
    frame: &mut Frame,
    area: Rect,
    guide: &'static Guide,
    offset: usize,
    feedback: Option<&str>,
    actions: &[super::menu::Item],
) -> reader::VisibleRows {
    let inset = u16::from(area.width >= 4);
    let mut body = Rect::new(area.x + inset, area.y, area.width - 2 * inset, area.height);
    let mut lines = vec![Line::styled(guide.title, accent())];
    paragraph(guide.intro, body.width, &mut lines);
    if let Some(feedback) = feedback {
        lines.push(Line::default());
        lines.push(Line::styled("Current form feedback", heading()));
        paragraph(feedback, body.width, &mut lines);
    }
    if !actions.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled("Actions on this screen", heading()));
        for item in actions {
            let key = if item.action.key.is_empty() {
                "More"
            } else {
                item.action.key
            };
            let description = match item.reason {
                Some(reason) => format!("{key}  {} · Unavailable: {reason}", item.action.label),
                None => format!("{key}  {}", item.action.label),
            };
            paragraph(&description, body.width, &mut lines);
        }
    }
    for section in guide.sections {
        lines.push(Line::default());
        lines.push(Line::styled(section.label, heading()));
        paragraph(section.text, body.width, &mut lines);
    }
    let has_progress = body.height > 1 && lines.len() > usize::from(body.height);
    if has_progress {
        body.height -= 1;
    }
    let rows = reader::text_view_at(frame, body, &Text::from(lines), offset);
    if has_progress {
        let height = usize::from(body.height);
        let progress = format!(
            "Lines {}-{} of {}  PgUp/PgDn",
            rows.start + 1,
            rows.start + height,
            rows.max_scroll + height
        );
        frame.render_widget(
            Line::styled(progress, note()),
            Rect::new(body.x, body.bottom(), body.width, 1),
        );
    }
    rows
}
