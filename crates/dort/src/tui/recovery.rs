use super::input::{Target, Wheel};
use super::workspace::{Region, Scope, Workspace};
use super::{app::App, components as ui, shell::Action};
use crate::services::{
    generated_recovery::archive_label,
    history::{SavedCopies, SavedCopy},
};
use dort_core::{
    backups,
    generated::ArchiveKind,
    history::Outcome,
    journal::{Diagnosis, Phase},
    recovery::{Eligibility, Operation},
    search::Query,
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    text::{Line, Span, Text},
    widgets::{Cell, Paragraph, Row},
};
use ui::approval::Approval;
use ui::collection::{Collection, Header, RowTargets};
use ui::design::Tone;
use ui::reader::{field, section};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Interruptions,
    History,
    Backups,
}
impl Page {
    const TABS: [(Self, &str, char); 3] = [
        (Self::History, "1 History", '1'),
        (Self::Backups, "2 Backups", '2'),
        (Self::Interruptions, "3 Interruptions", '3'),
    ];

    pub(super) fn from_shortcut(key: char) -> Option<Self> {
        Self::TABS
            .into_iter()
            .find_map(|(page, _, shortcut)| (shortcut == key).then_some(page))
    }
}

pub(super) struct State {
    pub(super) page: Page,
    pub(super) search: super::inventory::Search,
    pub(super) event_query: Option<Query>,
    pub(super) search_results: Option<crate::services::history::Snapshot>,
    pub(super) region: Region,
    pub(super) viewport: super::navigation::ListViewport,
    pub(super) copy_read: CopyRead,
    pub(super) backups: BackupsPage,
    pub(super) copy_draft: Option<backups::Backup>,
}

#[derive(Default)]
pub(super) enum CopyRead {
    #[default]
    Idle,
    Reading(String),
    Loaded(EventCopies),
}

pub(super) struct EventCopies {
    pub(super) id: String,
    pub(super) read: SavedCopies,
    pub(super) diagnosis: Option<Box<Diagnosis>>,
    pub(super) selected: usize,
    pub(super) viewport: super::navigation::ListViewport,
}

#[derive(Default)]
pub(super) struct BackupsPage {
    pub(super) catalog: Option<backups::Catalog>,
    pub(super) search: super::inventory::Search,
    pub(super) query: Option<Query>,
    pub(super) selected: usize,
    pub(super) viewport: super::navigation::ListViewport,
}

impl BackupsPage {
    pub(super) fn visible_rows(&self) -> Vec<usize> {
        (0..self
            .catalog
            .as_ref()
            .map_or(0, |catalog| catalog.rows.len()))
            .collect()
    }

    pub(super) fn clamp_selection(&mut self) {
        let visible = self.visible_rows();
        if !visible.contains(&self.selected) {
            self.selected = visible.first().copied().unwrap_or(0);
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            page: Page::Interruptions,
            search: Default::default(),
            event_query: None,
            search_results: None,
            region: Region::Queue,
            viewport: Default::default(),
            copy_read: CopyRead::Idle,
            backups: BackupsPage::default(),
            copy_draft: None,
        }
    }
}

pub fn rollback(row: &Diagnosis) -> bool {
    row.actions.undo.available()
}
pub fn abandon(row: &Diagnosis) -> bool {
    row.actions.abandon.available()
}
pub fn resume(row: &Diagnosis) -> bool {
    row.actions.resume.available()
}

pub fn matches(search: &super::inventory::Search, row: &Diagnosis) -> bool {
    search.matches(kind(row))
        || search.matches(status(row).0)
        || row
            .phase
            .is_some_and(|phase| search.matches(phase_label(phase)))
        || search.matches(&row.repository_id)
        || search.matches(&row.transaction_id)
        || row
            .problem
            .as_ref()
            .is_some_and(|reason| search.matches(reason))
        || row.summary.as_ref().is_some_and(|s| {
            search.matches(&s.repository.to_string_lossy())
                || s.targets
                    .iter()
                    .any(|p| search.matches(&p.to_string_lossy()))
                || matches!(&s.operation, Operation::Tool { id, .. } if search.matches(id))
        })
        || [&row.actions.undo, &row.actions.resume, &row.actions.abandon]
            .into_iter()
            .any(|action| match action {
                Eligibility::Available { effects } => {
                    effects.iter().any(|effect| search.matches(effect))
                }
                Eligibility::Unavailable(reason) => search.matches(reason),
                Eligibility::NotChecked => false,
            })
}

fn kind(row: &Diagnosis) -> &'static str {
    row.summary
        .as_ref()
        .map_or("Operation", |summary| summary.operation.label())
}

fn queue_path(path: &str) -> String {
    if path.len() > 24 {
        let path = std::path::Path::new(path);
        if path.is_absolute()
            && let Some(name) = path.file_name()
        {
            if let Some(parent) = path.parent().and_then(std::path::Path::file_name) {
                return format!("{}/{}", parent.to_string_lossy(), name.to_string_lossy());
            }
            return name.to_string_lossy().into_owned();
        }
    }
    path.into()
}

fn target(row: &Diagnosis) -> String {
    let Some(s) = &row.summary else {
        return "Details unavailable".into();
    };
    if let Operation::Tool { id, .. } = &s.operation {
        return id.clone();
    }
    match s.targets.as_slice() {
        [path] => queue_path(&path.to_string_lossy()),
        [path, rest @ ..] => format!("{} (+{})", queue_path(&path.to_string_lossy()), rest.len()),
        [] => queue_path(&s.repository.to_string_lossy()),
    }
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Preparing => "Preparing",
        Phase::Running => "Running",
        Phase::Verifying => "Verifying",
        Phase::RollingBack => "Undoing",
        Phase::Completed => "Completed",
        Phase::RolledBack => "Undone",
    }
}

fn status(row: &Diagnosis) -> (&'static str, Tone) {
    if row.problem.is_some() {
        return ("Damaged", Tone::Error);
    }
    match row.phase {
        Some(Phase::RolledBack) => ("Undone", Tone::Neutral),
        Some(Phase::Completed) => ("Completed", Tone::Success),
        _ => ("Unfinished", Tone::Error),
    }
}

fn outcome_tone(outcome: Outcome) -> Tone {
    match outcome {
        Outcome::Succeeded => Tone::Success,
        Outcome::Failed => Tone::Error,
        Outcome::Partial | Outcome::Interrupted => Tone::Attention,
        Outcome::RolledBack => Tone::Neutral,
    }
}

fn event_details(app: &App) -> Text<'static> {
    let Some(entry) = app.event_selection() else {
        return Text::raw("No event selected.");
    };
    let mut lines = vec![
        section(entry.operation),
        field(
            "Outcome",
            entry.outcome.label(),
            outcome_tone(entry.outcome),
        ),
    ];
    lines.push(field("When", &entry.timestamp(), Tone::Neutral));
    if let Some(root) = &entry.repository {
        lines.push(field(
            "Repository",
            &root.display().to_string(),
            Tone::Neutral,
        ));
    }
    for item in &entry.items {
        lines.push(field(
            "Affected",
            &crate::services::history::item_label(item),
            Tone::Neutral,
        ));
    }
    lines.push(field("Event ID", &entry.id, Tone::Neutral));
    if entry.legacy {
        lines.push(Line::raw("Earlier recovery record"));
    }
    if let Some(row) = app.history_selection() {
        recovery_options(app, row, &mut lines, true);
    }
    if !entry.journals.is_empty() {
        lines.extend([Line::default(), section("Recovery records")]);
        for journal in &entry.journals {
            lines.push(field(
                "Repository ID",
                &journal.repository_id,
                Tone::Neutral,
            ));
            lines.push(field(
                "Operation ID",
                &journal.transaction_id,
                Tone::Neutral,
            ));
        }
    }
    Text::from(lines)
}

fn details(app: &App) -> Text<'static> {
    let Some(row) = app.history_selection() else {
        return Text::raw("No operation record selected.");
    };
    let (status, tone) = status(row);
    let mut lines = vec![
        section(kind(row)),
        field("Status", &format!("[{status}]"), tone),
    ];
    if let Some(summary) = &row.summary {
        if let Some(seconds) = summary
            .updated
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        {
            lines.push(field(
                "Updated",
                &age(seconds.as_secs() as i64),
                Tone::Neutral,
            ));
        }
        lines.push(field(
            "Repository",
            &summary.repository.display().to_string(),
            Tone::Neutral,
        ));
        if let Operation::Tool { id, .. } = &summary.operation {
            lines.push(field("Tool", id, Tone::Neutral));
        }
        lines.extend(
            summary
                .targets
                .iter()
                .map(|path| field("Target", &path.display().to_string(), Tone::Neutral)),
        );
    }
    recovery_options(app, row, &mut lines, false);
    lines.extend([
        Line::default(),
        section("Operation record"),
        field("Operation ID", &row.transaction_id, Tone::Neutral),
        field("Repository ID", &row.repository_id, Tone::Neutral),
        field(
            "Saved steps",
            &row.valid_checkpoints.to_string(),
            Tone::Neutral,
        ),
    ]);
    Text::from(lines)
}

fn recovery_options(app: &App, row: &Diagnosis, lines: &mut Vec<Line<'static>>, undo_only: bool) {
    if undo_only && !row.actions.undo.available() {
        return;
    }
    lines.extend([
        Line::default(),
        section(if undo_only {
            "Undo"
        } else {
            "Recovery options"
        }),
    ]);
    let options = [
        (&row.actions.undo, "Undo", "b", Action::Rollback),
        (&row.actions.resume, "Resume", "s", Action::Resume),
        (&row.actions.abandon, "Abandon", "x", Action::Abandon),
        (
            &row.actions.resolve,
            "Keep current files",
            "k",
            Action::ResolveOperation,
        ),
    ];
    if let Some(reason) = &row.problem {
        lines.push(field("Blocked", reason, Tone::Error));
        if !row.actions.resolve.available() {
            lines.push(Line::raw(
                "Keep the saved files. Refresh to check recovery options.",
            ));
        }
    } else if options
        .iter()
        .all(|(eligibility, ..)| matches!(eligibility, Eligibility::NotChecked))
    {
        lines.push(Line::raw(
            match row.summary.as_ref().map(|s| &s.operation) {
                _ if row.phase == Some(Phase::RolledBack) => {
                    "This operation was already undone or abandoned."
                }
                Some(Operation::Setup) => "Setup is complete.",
                Some(Operation::Pin { .. }) if !row.blocks_writes() => {
                    "Choose another version in Git to change the pin."
                }
                _ => "Refresh Recovery to check available actions.",
            },
        ));
    }
    for (eligibility, label, key, action) in options
        .into_iter()
        .filter(|(_, _, _, action)| !undo_only || *action == Action::Rollback)
    {
        match eligibility {
            Eligibility::NotChecked => {}
            Eligibility::Unavailable(reason) => lines.push(field(label, reason, Tone::Attention)),
            Eligibility::Available { effects } => {
                if !app.history.search.editing {
                    app.presented(label, key, Target::Action(action));
                }
                lines.push(field(label, "Available for review", Tone::Neutral));
                if effects.is_empty() {
                    lines.push(Line::raw("No live file changes."));
                }
                lines.extend(
                    effects
                        .iter()
                        .map(|effect| field("Effect", effect, Tone::Neutral)),
                );
                if action == Action::Rollback
                    && matches!(
                        row.summary.as_ref().map(|s| &s.operation),
                        Some(Operation::Tool { .. })
                    )
                {
                    lines.push(Line::raw(
                        "Undo restores dort.toml to its previous version. Installed packages stay.",
                    ));
                }
            }
        }
    }
}

fn event_noun(count: usize) -> &'static str {
    if count == 1 { "event" } else { "events" }
}
fn age(modified: i64) -> String {
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let seconds = now.saturating_sub(modified);
    if modified <= 0 || seconds < 0 {
        "Unknown".into()
    } else if seconds < 60 {
        "Just now".into()
    } else if seconds < 3600 {
        format!("{} min ago", seconds / 60)
    } else if seconds < 86400 {
        format!("{} hr ago", seconds / 3600)
    } else if seconds < 172800 {
        "1 day ago".into()
    } else {
        format!("{} days ago", seconds / 86400)
    }
}

fn key(character: char) -> Target {
    Target::Key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE))
}

fn navigation(frame: &mut Frame, area: Rect, app: &App) {
    let mut x = area.x;
    let mut tabs = Vec::new();
    for (page, label, shortcut) in Page::TABS {
        let active = page == app.history.page;
        let width = label.len() as u16;
        if !app.text_entry() {
            app.hits.click(
                Rect::new(x, area.y, width.min(area.right().saturating_sub(x)), 1),
                key(shortcut),
            );
        }
        tabs.push(Span::styled(label, ui::tab_label(active)));
        tabs.push(Span::raw("  "));
        x += width + 2;
    }
    frame.render_widget(Paragraph::new(Line::from(tabs)), area);
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if app.history.page == Page::Backups {
        draw_backups(frame, area, app);
        return;
    }
    let data = app.data.as_ref();
    let page = app.history.page;
    let generated = data
        .and_then(|d| d.generated_recovery.as_ref())
        .filter(|_| page == Page::Interruptions);
    let conversion = data
        .and_then(|d| d.conversion_recovery.as_ref())
        .filter(|_| page == Page::Interruptions);
    let environments = data
        .filter(|_| page == Page::Interruptions)
        .map(|d| &d.environments);
    let environment = data
        .and_then(|d| d.repository.as_ref())
        .and_then(|repo| environments?.get(repo));
    let other_run = environments.is_some_and(|rows| !rows.is_empty()) && environment.is_none();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(u16::from(generated.is_some())),
        Constraint::Length(u16::from(conversion.is_some())),
        Constraint::Length(u16::from(environment.is_some() || other_run)),
        Constraint::Length(1),
        Constraint::Min(3),
    ])
    .split(area);
    navigation(frame, rows[0], app);
    let visible = app.visible_history_rows();
    let writes = if data.is_none_or(|d| {
        d.history_error.is_some()
            || d.generated_recovery.as_ref().is_some_and(Result::is_err)
            || d.conversion_recovery.as_ref().is_some_and(Result::is_err)
    }) {
        "Unknown".into()
    } else {
        let data = data.expect("recovery loaded");
        (data.history.iter().filter(|r| r.blocks_writes()).count()
            + usize::from(data.generated_recovery.is_some())
            + usize::from(data.conversion_recovery.is_some()))
        .to_string()
    };
    let topline = if page == Page::History {
        let mut status = format!("{} {}", visible.len(), event_noun(visible.len()));
        if let Some(history) = app.operation_history() {
            if history.skipped != 0 {
                status.push_str(&format!(" | {} unreadable", history.skipped));
            }
            if history.next.is_some() {
                status.push_str(" | Older events available");
                if !app.history.search.editing && app.history.region == Region::Queue {
                    app.presented(
                        "Load older",
                        "F6",
                        Target::Key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE)),
                    );
                }
            }
            if history.events_unavailable && !history.legacy_unavailable {
                status.push_str(" | Saved records only. See Diagnostics.");
            } else if history.events_unavailable || history.legacy_unavailable {
                status.push_str(" | Some history unavailable. See Diagnostics.");
            }
        }
        if writes != "0" {
            status.push_str(&format!(" | Blocked writes: {writes}"));
        }
        status
    } else {
        format!("{} shown | Blocked writes: {writes}", visible.len())
    };
    frame.render_widget(
        Paragraph::new(Line::styled(topline, ui::heading())),
        rows[1],
    );
    let announce = |frame: &mut Frame, area, title: &str, path: &str| {
        frame.render_widget(
            Paragraph::new(Line::styled(
                ui::inline(&format!("{title}: {path}")),
                ui::danger(),
            )),
            area,
        );
    };
    if let Some(pending) = generated {
        if let Ok(location) = pending {
            let label = "Review generated recovery";
            if !app.history.search.editing {
                app.presented(label, "u", key('u'));
                app.hits.click(rows[2], key('u'));
            }
            announce(
                frame,
                rows[2],
                crate::services::generated_update::recovery_status(location.action),
                &location.destination.display().to_string(),
            );
        } else {
            announce(
                frame,
                rows[2],
                "Generated update record unreadable",
                "Review archive",
            );
            if !app.history.search.editing {
                app.hits.click(rows[2], key('U'));
            }
        }
        if !app.history.search.editing {
            app.presented(archive_label(ArchiveKind::Update), "U", key('U'));
        }
    }
    if let Some(pending) = conversion {
        if let Ok(location) = pending {
            if !app.history.search.editing {
                app.presented(
                    crate::services::generated_convert::RECOVERY_LABEL,
                    "c",
                    key('c'),
                );
                app.hits.click(rows[3], key('c'));
            }
            announce(
                frame,
                rows[3],
                crate::services::generated_convert::recovery_status(),
                &location.destination.display().to_string(),
            );
        } else {
            announce(
                frame,
                rows[3],
                "Conversion record unreadable",
                "Review archive",
            );
            if !app.history.search.editing {
                app.hits.click(rows[3], key('C'));
            }
        }
        if !app.history.search.editing {
            app.presented(archive_label(ArchiveKind::Conversion), "C", key('C'));
        }
    }
    if let Some(reason) = environment {
        announce(frame, rows[4], "Environment", reason);
    } else if other_run {
        announce(
            frame,
            rows[4],
            "Environment",
            &environments
                .and_then(|rows| rows.keys().next())
                .map_or_else(String::new, |root| {
                    format!("Choose {} to review the run.", root.display())
                }),
        );
    }
    if page == Page::Interruptions
        && !app.history.search.editing
        && app.history.region == Region::Queue
        && data
            .and_then(|d| d.overview.as_ref())
            .and_then(|o| o.registered)
            == Some(true)
    {
        app.presented(
            "Environment run",
            "e",
            Target::Action(Action::EnvironmentRecord),
        );
        if environment.is_some() {
            app.hits
                .click(rows[4], Target::Action(Action::EnvironmentRecord));
        }
    }
    ui::design::filter_cursor(
        frame,
        rows[5],
        if page == Page::History {
            "Search history"
        } else {
            "Filter operations"
        },
        &app.history.search.query,
        (app.history.search.editing && app.hits.input_focus_allowed() && !app.is_busy())
            .then(|| app.history.search.query.cursor()),
    );
    app.hits.click(rows[5], Target::Filter);
    if app.history.search.editing {
        app.presented(
            if page == Page::History {
                "Search"
            } else {
                "Done"
            },
            "Enter",
            Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        );
    } else if app.history.region == Region::Details {
        app.presented("Back", "Esc", Target::Back);
    } else if !visible.is_empty() {
        app.presented("Details", "Enter", Target::Action(Action::Inspect));
    }
    if page == Page::Interruptions
        && let Some(error) = data.and_then(|d| d.history_error.as_ref())
    {
        ui::reader::Reader::new(&app.hits).report(
            frame,
            rows[6],
            "Recovery unavailable",
            Text::from(vec![
                field("Problem", error, Tone::Error),
                Line::raw("Refresh Recovery to check which operations need attention."),
            ]),
            app.details_scroll,
            true,
        );
        return;
    }
    let active = if app.history.search.editing {
        Region::Queue
    } else {
        app.history.region
    };
    let workspace = Workspace::new(Scope::Recovery, rows[6], active, !visible.is_empty());
    workspace.bind(&app.hits);
    if let Some(pane) = workspace.details {
        if page == Page::History {
            draw_event_details(frame, pane, app, active == Region::Details);
        } else {
            ui::reader::Reader::new(&app.hits).report(
                frame,
                pane,
                "Operation details",
                details(app),
                app.details_scroll,
                active == Region::Details,
            );
        }
    }
    let Some(list) = workspace.queue else {
        return;
    };
    let title = if page == Page::History {
        "History"
    } else {
        "Operations"
    };
    let focused = active == Region::Queue;
    if visible.is_empty() {
        let block = ui::pane(title, focused);
        let inner = block.inner(list);
        frame.render_widget(block, list);
        let empty = match page {
            Page::History if app.is_busy() => "Loading history…",
            Page::History if app.history.event_query.is_some() => "No matches. Clear the search.",
            Page::History => "No saved events.",
            _ if !app.history.search.query.is_empty() => "No matches. Clear the filter.",
            _ => "No interrupted file or setup operations. Open History for earlier changes.",
        };
        ui::text_view(frame, inner, Text::raw(empty), 0);
        return;
    }
    let show_time = page == Page::History && list.width >= 64;
    let widths = match (page, list.width) {
        (Page::History, ..=44) => [
            Constraint::Length(11),
            Constraint::Min(6),
            Constraint::Length(11),
            Constraint::Length(0),
        ],
        (_, ..=38) => [
            Constraint::Length(8),
            Constraint::Min(6),
            Constraint::Length(10),
            Constraint::Length(0),
        ],
        _ => [
            Constraint::Length(20),
            Constraint::Min(9),
            Constraint::Length(11),
            Constraint::Length(if show_time { 12 } else { 0 }),
        ],
    };
    let collection = Collection::new(
        widths,
        Header::Heading(if page == Page::History {
            ["ACTION", "TARGET", "OUTCOME", "WHEN"]
        } else {
            ["ACTION", "TARGET", "STATUS", ""]
        }),
    )
    .titled(title, focused);
    let selected = visible.iter().position(|&i| i == app.selected);
    let window = collection.window(list, &app.history.viewport, visible.len(), selected);
    let rows = visible[window.range].iter().map(|&i| {
        let cells = if page == Page::History {
            let entry = &app.operation_history().expect("loaded history").entries[i];
            let target = entry
                .items
                .first()
                .map(crate::services::history::item_label)
                .or_else(|| {
                    entry
                        .repository
                        .as_deref()
                        .map(std::path::Path::to_string_lossy)
                });
            [
                Cell::from(entry.operation),
                Cell::from(
                    target.map_or_else(|| "—".into(), |target| ui::inline(&queue_path(&target))),
                ),
                Cell::from(entry.outcome.label()).style(outcome_tone(entry.outcome).style()),
                Cell::from(
                    entry
                        .started_unix_millis
                        .map_or_else(String::new, |ms| age((ms / 1000) as i64)),
                ),
            ]
        } else {
            let row = &data.expect("loaded recovery").history[i];
            let (label, tone) = status(row);
            [
                Cell::from(kind(row)),
                Cell::from(ui::inline(&target(row))),
                Cell::from(label).style(tone.style()),
                Cell::from(""),
            ]
        };
        (i, Row::new(cells))
    });
    collection.draw(
        frame,
        list,
        rows,
        window.selection,
        RowTargets {
            hits: &app.hits,
            wheel: Some(Wheel::Rows),
            target: Target::Row,
        },
    );
}

fn backup_actions(app: &App) {
    if app.backup_selection().is_some() {
        app.presented(
            "Copy to new path",
            Approval::KEY,
            Target::Key(Approval::event()),
        );
    }
    if app.backup_to_compare().is_some() {
        app.presented("View diff", "d", key('d'));
    }
}

fn draw_event_details(frame: &mut Frame, area: Rect, app: &App, focused: bool) {
    let reader = ui::reader::Reader::new(&app.hits);
    backup_actions(app);
    let mut report = event_details(app);
    let copies = app.event_copies();
    if let Some(entry) = app.event_selection() {
        let notice = match copies {
            Some(copies) if copies.read.incomplete => {
                Some(("Some records could not be read", Tone::Attention))
            }
            Some(copies) if !copies.read.rows.is_empty() => None,
            None if entry.may_have_copies() => Some(("Loading…", Tone::Neutral)),
            _ => Some(("None recorded", Tone::Neutral)),
        };
        if let Some((message, tone)) = notice {
            report.lines.insert(1, field("Saved copies", message, tone));
        }
    }
    let Some(copies) = copies.filter(|copies| !copies.read.rows.is_empty()) else {
        reader.report(
            frame,
            area,
            "Event details",
            report,
            app.details_scroll,
            focused,
        );
        return;
    };

    let block = ui::pane("Event details", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let count = copies
        .read
        .rows
        .len()
        .min(usize::from(inner.height.saturating_sub(4)));
    let [report_area, list] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(count as u16 + 1)]).areas(inner);
    if let Some(row) = copies.read.rows.get(copies.selected) {
        report
            .lines
            .extend([Line::default(), section("Selected copy")]);
        match row {
            SavedCopy::Indexed(row) => report.lines.extend([
                field("Saved from", row.context(), Tone::Neutral),
                field(
                    "Saved at",
                    &row.source().display().to_string(),
                    Tone::Neutral,
                ),
                field("Modified", &age(row.modified_unix_seconds()), Tone::Neutral),
            ]),
            SavedCopy::Recorded(reference) => report.lines.extend([
                field("Status", "Recorded", Tone::Neutral),
                field(
                    "Saved at",
                    &reference.path.display().to_string(),
                    Tone::Neutral,
                ),
            ]),
        }
    }
    reader.wrapped(frame, report_area, report, app.details_scroll);
    let collection = Collection::new([Constraint::Length(22), Constraint::Min(8)], Header::None)
        .titled("Saved copies", false);
    let window = collection.window(
        list,
        &copies.viewport,
        copies.read.rows.len(),
        Some(copies.selected),
    );
    let rows = window.range.map(|i| {
        let (kind, path) = match &copies.read.rows[i] {
            SavedCopy::Indexed(row) => (row.kind(), row.context().into()),
            SavedCopy::Recorded(reference) => {
                (reference.kind, reference.path.display().to_string())
            }
        };
        (
            i,
            Row::new([
                ratatui::widgets::Cell::from(kind.label()),
                ratatui::widgets::Cell::from(ui::inline(&queue_path(&path))),
            ]),
        )
    });
    collection.draw(
        frame,
        list,
        rows,
        window.selection,
        RowTargets {
            hits: &app.hits,
            wheel: Some(Wheel::SavedCopies),
            target: Target::SavedCopy,
        },
    );
}

fn draw_backups(frame: &mut Frame, area: Rect, app: &App) {
    let backups = &app.history.backups;
    let [tabs, status, filter, list] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
    ])
    .areas(area);
    navigation(frame, tabs, app);
    let visible = backups.visible_rows();
    let summary = backups.catalog.as_ref().map_or_else(
        || "Saved copies not loaded.".into(),
        |catalog| {
            if catalog.next.is_some() && !backups.search.editing {
                app.presented(
                    "Load older",
                    "F6",
                    Target::Key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE)),
                );
            }
            let mut summary = match visible.len() {
                1 => "1 saved copy shown".into(),
                count => format!("{count} saved copies shown"),
            };
            if catalog.stale {
                summary = format!("List may be incomplete. Run dort backups repair. | {summary}");
            }
            if catalog.skipped != 0 {
                summary.push_str(&format!(" | {} unavailable", catalog.skipped));
            }
            if catalog.next.is_some() {
                summary.push_str(" | Older copies available");
            }
            summary
        },
    );
    frame.render_widget(Paragraph::new(Line::styled(summary, ui::heading())), status);
    ui::design::filter_cursor(
        frame,
        filter,
        "Search saved copies",
        &backups.search.query,
        (backups.search.editing && app.hits.input_focus_allowed() && !app.is_busy())
            .then(|| backups.search.query.cursor()),
    );
    app.hits.click(filter, Target::Filter);
    if backups.search.editing {
        app.presented(
            "Search",
            "Enter",
            Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        );
    } else {
        backup_actions(app);
    }
    let collection = Collection::new(
        [
            Constraint::Length(22),
            Constraint::Min(8),
            Constraint::Length(11),
        ],
        Header::Heading(["KIND", "SAVED FROM", "MODIFIED"]),
    )
    .titled("Saved copies", true);
    let selected = visible.iter().position(|&i| i == backups.selected);
    let window = collection.window(list, &backups.viewport, visible.len(), selected);
    let rows = visible[window.range].iter().filter_map(|&i| {
        let row = backups.catalog.as_ref()?.rows.get(i)?;
        Some((
            i,
            Row::new([
                row.kind().label().to_owned(),
                ui::inline(&queue_path(row.context())),
                age(row.modified_unix_seconds()),
            ]),
        ))
    });
    collection.draw(
        frame,
        list,
        rows,
        window.selection,
        RowTargets {
            hits: &app.hits,
            wheel: Some(Wheel::SavedCopies),
            target: Target::SavedCopy,
        },
    );
    if visible.is_empty() && backups.catalog.is_some() {
        let message = if backups.query.is_some() {
            "No matches. Clear the search."
        } else {
            "No saved copies found."
        };
        ui::text_view(
            frame,
            Rect::new(
                list.x,
                list.y + 2,
                list.width,
                list.height.saturating_sub(2),
            ),
            Text::raw(message),
            0,
        );
    }
}
