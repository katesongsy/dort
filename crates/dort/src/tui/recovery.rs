use super::input::{Target, Wheel};
use super::workspace::{Region, Scope, Workspace};
use super::{app::App, components as ui, shell::Action};
use dort_core::{
    backups,
    journal::{Diagnosis, Phase},
    recovery::{Eligibility, Operation},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    text::{Line, Span, Text},
    widgets::{Paragraph, Row},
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
        (Self::Interruptions, "1 Interruptions", '1'),
        (Self::History, "2 History", '2'),
        (Self::Backups, "3 Backups", '3'),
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
    pub(super) region: Region,
    pub(super) viewport: super::navigation::ListViewport,
    pub(super) backups: Option<backups::Catalog>,
    pub(super) linked: Option<Links>,
}

pub(super) enum Links {
    FromEvent { id: String },
    FromBackup(Box<backups::Backup>),
}

impl Default for State {
    fn default() -> Self {
        Self {
            page: Page::Interruptions,
            search: Default::default(),
            region: Region::Queue,
            viewport: Default::default(),
            backups: None,
            linked: None,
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

pub fn backup_matches(search: &super::inventory::Search, row: &backups::Backup) -> bool {
    search.matches(row.kind().label())
        || search.matches(row.context())
        || search.matches(&row.source().to_string_lossy())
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

pub(super) fn has_copy_links(app: &App, entry: &crate::services::history::Entry) -> bool {
    !entry.backups.is_empty()
        || ((entry.legacy || entry.outcome == dort_core::history::Outcome::Interrupted)
            && app.data.as_ref().is_some_and(|data| {
                data.history.iter().any(|row| {
                    matches!(row.journal_schema, Some(1 | 2 | 4 | 5 | 6))
                        && entry.journals.iter().any(|key| {
                            key.repository_id == row.repository_id
                                && key.transaction_id == row.transaction_id
                        })
                })
            }))
}

fn event_details(app: &App) -> Text<'static> {
    use dort_core::history::Outcome;
    let Some(entry) = app.event_selection() else {
        return Text::raw("No event selected.");
    };
    let tone = match entry.outcome {
        Outcome::Succeeded => Tone::Success,
        Outcome::Failed => Tone::Error,
        Outcome::Partial | Outcome::Interrupted => Tone::Attention,
        Outcome::RolledBack => Tone::Neutral,
    };
    let mut lines = vec![
        section(entry.operation),
        field("Outcome", entry.outcome.label(), tone),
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
    let copies = entry.saved_copies(app.history.backups.as_ref());
    if has_copy_links(app, entry) {
        lines.push(Line::default());
        lines.push(section("Saved copies"));
        if copies.is_empty() {
            lines.push(Line::raw(if app.history.backups.is_some() {
                "No linked copies available."
            } else {
                "Open Backups to check for earlier copies."
            }));
        }
        for copy in copies {
            if let Some(catalog) = &app.history.backups {
                let status = if catalog.rows.iter().any(|row| row.reference() == copy) {
                    "Available"
                } else {
                    "Unavailable"
                };
                lines.push(field(copy.kind.label(), status, Tone::Neutral));
            } else {
                lines.push(Line::raw(copy.kind.label()));
            }
        }
        if !app.history.search.editing {
            app.presented("View saved copies", "v", key('v'));
        }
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
    ];
    if let Some(reason) = &row.problem {
        lines.push(field("Blocked", reason, Tone::Error));
        lines.push(Line::raw(
            "Keep the saved files. Refresh, or use Backups to copy other available versions.",
        ));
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

fn backup_details(app: &App) -> Text<'static> {
    let Some(row) = app.backup_selection() else {
        return Text::raw("No backup selected.");
    };
    if !app.history.search.editing {
        app.presented(
            "Copy to new path",
            Approval::KEY,
            Target::Key(Approval::event()),
        );
    }
    let mut lines = vec![
        section(row.kind().label()),
        field("From", row.context(), Tone::Neutral),
        field(
            "Saved at",
            &row.source().display().to_string(),
            Tone::Neutral,
        ),
        field("Modified", &age(row.modified_unix_seconds()), Tone::Neutral),
        Line::raw("Review a copy to a new path. Existing files stay in place."),
    ];
    let linked = app
        .data
        .as_ref()
        .and_then(|data| data.operation_history.as_ref())
        .map_or(0, |history| {
            history
                .entries
                .iter()
                .filter(|event| event.related(row))
                .count()
        });
    if linked != 0 {
        lines.push(field(
            "History",
            &format!("{linked} linked {}", event_noun(linked)),
            Tone::Neutral,
        ));
        if !app.history.search.editing {
            app.presented("View linked history", "v", key('v'));
        }
    } else {
        lines.push(Line::raw("No linked history found."));
    }
    if row.kind() == backups::Kind::EncryptedSecret {
        lines.push(Line::raw("Copies stay encrypted. Decrypt privately using age and a matching identity. Keep the identity and decrypted file private."));
    }
    Text::from(lines)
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
        if !app.history.search.editing {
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
    let data = app.data.as_ref();
    let page = app.history.page;
    let generated = data
        .and_then(|d| d.generated_recovery.as_ref())
        .filter(|_| page == Page::Interruptions);
    let conversion = data
        .and_then(|d| d.conversion_recovery.as_ref())
        .filter(|_| page == Page::Interruptions);
    let backup_warning = app
        .history
        .backups
        .as_ref()
        .filter(|_| page == Page::Backups)
        .and_then(|c| {
            use dort_core::backups::Capacity;
            match c.capacity {
                Capacity::Normal => None,
                Capacity::NearLimit => {
                    Some("Backup folder near listing limit. Copy versions you need.")
                }
                Capacity::AtLimit => {
                    Some("Backup folder at listing limit. Some versions may be hidden.")
                }
            }
        });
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
        Constraint::Length(u16::from(generated.is_some() || backup_warning.is_some())),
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
    let topline = match page {
        Page::Interruptions => format!("{} shown | Blocked writes: {writes}", visible.len()),
        Page::History => {
            let modifier = if app.history.linked.is_some() {
                "linked "
            } else {
                ""
            };
            let mut status = format!("{} {modifier}{}", visible.len(), event_noun(visible.len()));
            if let Some(history) = data.and_then(|d| d.operation_history.as_ref()) {
                if history.skipped != 0 {
                    status.push_str(&format!(" | {} unreadable", history.skipped));
                }
                if history.events_unavailable || history.legacy_unavailable {
                    status.push_str(" | Some history unavailable");
                }
            }
            if writes != "0" {
                status.push_str(&format!(" | Blocked writes: {writes}"));
            }
            status
        }
        Page::Backups if app.history.linked.is_some() => {
            format!("{} linked saved copies", visible.len())
        }
        Page::Backups => app.history.backups.as_ref().map_or_else(
            || "Backups not loaded. r retries.".into(),
            |c| {
                if c.skipped == 0 {
                    format!("{} saved copies shown", visible.len())
                } else {
                    format!("{} saved copies | {} unavailable", visible.len(), c.skipped)
                }
            },
        ),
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
    if let Some(warning) = backup_warning {
        frame.render_widget(Paragraph::new(Line::styled(warning, ui::danger())), rows[2]);
    }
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
                "Generated recovery unavailable",
                "r retries",
            );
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
                "Conversion recovery unavailable",
                "r retries",
            );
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
        if page == Page::Backups {
            "Filter backups"
        } else if page == Page::History {
            "Filter history"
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
            "Done",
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
        let (title, report) = match page {
            Page::Backups => ("Backup details", backup_details(app)),
            Page::History => ("Event details", event_details(app)),
            Page::Interruptions => ("Operation details", details(app)),
        };
        ui::reader::Reader::new(&app.hits).report(
            frame,
            pane,
            title,
            report,
            app.details_scroll,
            active == Region::Details,
        );
    }
    let Some(list) = workspace.queue else {
        return;
    };
    let title = match page {
        Page::Backups => "Backups",
        Page::History => "History",
        Page::Interruptions => "Operations",
    };
    let focused = active == Region::Queue;
    if visible.is_empty() {
        let block = ui::pane(title, focused);
        let inner = block.inner(list);
        frame.render_widget(block, list);
        let empty = match page {
            _ if !app.history.search.query.is_empty() => "No matches. Clear the filter.",
            Page::Interruptions => {
                "No interrupted file or setup operations. Open History for earlier changes."
            }
            Page::History if app.history.linked.is_some() => {
                "No linked events. Press 2 for all history."
            }
            Page::History => "No saved events.",
            Page::Backups if app.history.linked.is_some() => {
                "No linked copies available. Press 3 for all backups."
            }
            Page::Backups => "No saved copies found.",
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
            Constraint::Length(13),
            Constraint::Min(9),
            Constraint::Length(0),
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
        Header::Heading(if page == Page::Backups {
            ["KIND", "SAVED FROM", "MODIFIED", ""]
        } else if page == Page::History {
            ["ACTION", "TARGET", "OUTCOME", "WHEN"]
        } else {
            ["ACTION", "TARGET", "STATUS", ""]
        }),
    )
    .titled(title, focused);
    let selected = visible.iter().position(|&i| i == app.selected);
    let window = collection.window(list, &app.history.viewport, visible.len(), selected);
    let rows = visible[window.range].iter().map(|&i| {
        let cells = if page == Page::Backups {
            let row = &app.history.backups.as_ref().expect("loaded backups").rows[i];
            [
                row.kind().label().to_owned(),
                ui::inline(&queue_path(row.context())),
                age(row.modified_unix_seconds()),
                String::new(),
            ]
        } else if page == Page::History {
            let entry = &data
                .and_then(|d| d.operation_history.as_ref())
                .expect("loaded history")
                .entries[i];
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
                entry.operation.into(),
                target.map_or_else(|| "—".into(), |target| ui::inline(&queue_path(&target))),
                entry.outcome.label().into(),
                entry
                    .started_unix_millis
                    .map_or_else(String::new, |ms| age((ms / 1000) as i64)),
            ]
        } else {
            let row = &data.expect("loaded recovery").history[i];
            [
                kind(row).into(),
                ui::inline(&target(row)),
                status(row).0.into(),
                String::new(),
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
