//! Read-only dashboards built from typed data.
use super::{app::App, components as ui, external_tools::Tool, input::Target, shell::Action};

use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Text},
};

use ui::dashboard::Metric;
use ui::design::Tone;
use ui::reader::{field, section};
fn metric(label: &'static str, value: impl ToString, style: Style) -> Metric {
    let value = value.to_string();
    let compact = match label {
        "Manifest" => value.clone(),
        "Blockers" => format!("Blocked writes: {value}"),
        _ => format!("{label} {value}"),
    };
    Metric {
        label,
        value,
        compact,
        style,
    }
}
fn start_section(lines: &mut Vec<Line<'static>>, title: &str) {
    if !lines.is_empty() {
        lines.push(Line::default());
    }
    lines.push(section(title));
}
fn fact(label: &str, value: impl ToString) -> Line<'static> {
    field(label, &value.to_string(), Tone::Neutral)
}
fn note(text: &str, tone: Tone) -> Line<'static> {
    Line::styled(ui::inline(text), tone.style())
}
fn muted_note(text: &str) -> Line<'static> {
    Line::styled(ui::inline(text), ui::note())
}
fn dashboard(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    title: &'static str,
    metrics: Vec<Metric>,
    lines: Vec<Line<'static>>,
) {
    ui::dashboard::draw(
        frame,
        area,
        title,
        &metrics,
        Text::from(lines),
        app.details_scroll,
    );
}
fn count(value: Option<usize>) -> String {
    value
        .map(|n| n.to_string())
        .unwrap_or_else(|| "Unknown".into())
}

pub(super) fn overview_controls(app: &App) -> impl Iterator<Item = ui::ActionButton> {
    let yazi = Action::OpenExternal(Tool::Yazi);
    [
        ui::ActionButton {
            label: "Create or attach",
            key: "n",
            target: Target::Action(Action::Init),
        },
        ui::ActionButton {
            label: Action::Clone.label(),
            key: "l",
            target: Target::Action(Action::Clone),
        },
        ui::ActionButton {
            label: "Discover files",
            key: super::workbench::shortcut(Action::Discover),
            target: Target::Action(Action::Discover),
        },
    ]
    .into_iter()
    .filter(|button| {
        !matches!(button.target, Target::Action(Action::Init | Action::Clone))
            || !app.registered_repository()
    })
    .chain(app.offers_action(yazi).then_some(ui::ActionButton {
        label: yazi.label(),
        key: super::workbench::shortcut(yazi),
        target: Target::Action(yazi),
    }))
}

pub fn overview(frame: &mut Frame, area: Rect, app: &App) {
    for control in overview_controls(app) {
        app.hits.present(control);
    }
    app.presented("Choose repository", "p", Target::Action(Action::Choose));
    let Some(data) = app.data.as_ref().filter(|_| !app.loading_repository()) else {
        ui::reader::Reader::new(&app.hits).report(
            frame,
            area,
            "Repository details",
            Text::raw(super::app::LOADING_REPOSITORY),
            0,
            true,
        );
        return;
    };
    let root = data.repository.as_ref().or(app.repository.as_ref());
    let observation = data.overview.as_ref();
    let files = observation.and_then(|o| o.files.as_ref());
    let blockers = data
        .history_error
        .is_none()
        .then(|| data.history.iter().filter(|d| d.blocks_writes()).count());
    let registration = match observation.and_then(|o| o.registered) {
        Some(true) => "Registered",
        Some(false) => "Unregistered",
        None if root.is_none() => "Not selected",
        None => "Unknown",
    };
    let align = area.width >= super::workspace::SPLIT_MIN_WIDTH;
    let mut lines = Vec::new();
    let mut fields = Vec::new();
    if let Some(root) = root {
        let path = root.to_str().unwrap_or("Unavailable non-UTF-8 root");
        fields.push(("Repository", path.into(), Tone::Neutral));
        fields.push((
            "Registration",
            registration.into(),
            if registration == "Registered" {
                Tone::Neutral
            } else {
                Tone::Attention
            },
        ));
        if observation.and_then(|o| o.registered) == Some(false) {
            fields.push((
                "Blocked",
                "Writing requires registration.".into(),
                Tone::Error,
            ));
            fields.push(("Next", "Attach this repository.".into(), Tone::Neutral));
        }
    } else {
        app.presented(
            "Standalone check",
            "v",
            Target::Action(Action::CheckStandalone),
        );
        lines.push(section("Welcome"));
        lines.push(Line::raw(
            "Clone, create or attach a repository to manage files.",
        ));
        lines.push(muted_note(
            "Discovery, standalone checks and Recovery need no repository.",
        ));
    }
    if !app.loading_history && blockers.is_none_or(|n| n > 0) {
        fields.push((
            "Blocked writes",
            count(blockers),
            if blockers.is_some() {
                Tone::Error
            } else {
                Tone::Attention
            },
        ));
        fields.push(("Next", "Open Recovery.".into(), Tone::Neutral));
    }
    lines.extend(ui::reader::fields(fields, align));
    if let Some(result) = &app.result.message {
        start_section(&mut lines, "Last result");
        lines.extend(result.lines().map(|line| note(line, Tone::Neutral)));
    }
    start_section(&mut lines, "Active files");
    if app.loading_files.is_some() {
        lines.push(muted_note("Checking file status..."));
    } else if let Some(files) = files {
        let mut fields = vec![
            ("Linked", files.linked.to_string(), Tone::Neutral),
            (
                "Needs apply",
                files.changes.to_string(),
                if files.changes > 0 {
                    Tone::Attention
                } else {
                    Tone::Neutral
                },
            ),
            (
                "Blocked mappings",
                files.blocked.to_string(),
                if files.blocked > 0 {
                    Tone::Error
                } else {
                    Tone::Neutral
                },
            ),
        ];
        if files.plan_blocked {
            fields.push(("Apply plan", "Blocked".into(), Tone::Error));
        }
        lines.extend(ui::reader::fields(fields, align));
        lines.push(muted_note("Apply covers every active file."));
    } else {
        lines.push(note("File counts unavailable.", Tone::Attention));
    }
    lines.push(muted_note(
        "Review each write. A failed write may leave partial changes.",
    ));
    start_section(&mut lines, "Repository and history");
    let mut fields = vec![
        (
            "Effective profiles",
            if files.is_some() || !data.profiles.is_empty() {
                data.profiles.join(", ")
            } else {
                "Unknown (files unavailable)".into()
            },
            Tone::Neutral,
        ),
        ("Selected by", app.origin.into(), Tone::Neutral),
        (
            "Registered repositories",
            count(observation.and_then(|o| o.registry_count)),
            Tone::Neutral,
        ),
    ];
    if !app.loading_history {
        fields.push((
            "Operations",
            count(data.history_error.is_none().then_some(data.history.len())),
            Tone::Neutral,
        ));
        if blockers == Some(0) {
            fields.push(("Blocked writes", "0".into(), Tone::Neutral));
        }
    }
    if let Some(observation) = observation {
        fields.push((
            "Host",
            format!(
                "{:?} / {:?}",
                observation.host.platform, observation.host.architecture
            ),
            Tone::Neutral,
        ));
        if let Some(error) = &observation.configuration_error {
            fields.push(("Config unavailable", error.clone(), Tone::Attention));
        }
    }
    if let Some(error) = &data.history_error {
        fields.push(("History unavailable", error.clone(), Tone::Attention));
    }
    lines.extend(ui::reader::fields(fields, align));
    if app.loading_history {
        lines.push(muted_note("Loading recovery history..."));
    }
    lines.push(muted_note(
        "Templates, secrets, sync and Git writes need other tools.",
    ));
    if let Some(error) = &data.files_error {
        lines.extend(error.lines().map(|line| note(line, Tone::Attention)));
    }
    ui::reader::Reader::new(&app.hits).report(
        frame,
        area,
        "Repository details",
        Text::from(lines),
        app.details_scroll,
        true,
    );
}

fn path_text(path: &std::path::Path) -> String {
    path.to_str()
        .map_or_else(|| format!("{path:?}"), str::to_owned)
}

fn names<'a>(items: impl IntoIterator<Item = &'a String>) -> String {
    let names = items.into_iter().map(String::as_str).collect::<Vec<_>>();
    if names.is_empty() {
        "None".into()
    } else {
        names.join(", ")
    }
}

pub fn checks(frame: &mut Frame, area: Rect, app: &App) {
    let action = app.checks_primary();
    app.presented(
        match action {
            Action::Diagnostics => "Refresh diagnostics",
            Action::Refresh => "Check again",
            Action::CheckCurrent => "Check repository",
            _ => "Choose manifest",
        },
        "Enter",
        Target::Action(action),
    );
    if app.showing_diagnostics {
        diagnostics(frame, area, app);
        return;
    }
    let mut lines = vec![];
    let metrics;
    if let Some((report, standalone)) = &app.check {
        metrics = vec![
            metric("Manifest", "Valid", ui::success()),
            metric("Files", report.selected_files, ui::heading()),
            metric("Tools", report.selected_tools, ui::heading()),
        ];
        lines.push(section("Manifest check"));
        lines.push(field("Outcome", "Declarations are valid", Tone::Success));
        lines.push(fact(
            "Scope",
            if *standalone {
                "standalone manifest"
            } else {
                "current repository"
            },
        ));
        lines.push(fact("Selected files", report.selected_files));
        lines.push(fact("Selected tools", report.selected_tools));
        if !app.manifest_tool_results.is_empty() {
            start_section(&mut lines, "Declared tools");
            for (tool, status) in &app.manifest_tool_results {
                lines.push(fact(tool, status));
            }
        }
        lines.push(Line::raw(
            "Review the environment to see changes to Home files.",
        ));
        start_section(&mut lines, "Limits");
        if report.unsupported_capabilities.is_empty() {
            lines.push(note(
                "These declarations are supported. Files shows live state.",
                Tone::Neutral,
            ));
        } else {
            for capability in &report.unsupported_capabilities {
                lines.push(field("Not covered here", capability, Tone::Attention));
            }
        }
        if let Some(files) = &report.repository_files {
            start_section(&mut lines, "Unreferenced files");
            if files.unreferenced.is_empty() {
                lines.push(note("None found.", Tone::Neutral));
            } else {
                lines.push(note(
                    "Not named in dort.toml. Dort leaves them in place.",
                    Tone::Neutral,
                ));
                for file in &files.unreferenced {
                    lines.push(field("Unreferenced", &path_text(file), Tone::Attention));
                }
            }
            let folders: Vec<_> = files
                .folders
                .iter()
                .map(|folder| format!("{}/", path_text(folder)))
                .collect();
            lines.push(fact("Checked folders", names(&folders)));
            for warning in &files.incomplete {
                lines.push(field("Incomplete scan", warning, Tone::Attention));
            }
        }

        start_section(&mut lines, "Manifest and profiles");
        lines.push(fact("Manifest", path_text(&report.manifest)));
        lines.push(fact("Effective profiles", names(&report.active_profiles)));
        lines.push(fact("Base", "always active"));
        lines.push(fact("Defaults", names(&report.choices.defaults)));
        lines.push(fact("Platform", names(&report.choices.platform)));
        lines.push(fact("Local", names(&report.choices.local)));
        let additions = report.active_profiles.difference(&report.choices.mandatory);
        lines.push(fact("Extra profiles", names(additions)));
        lines.push(fact(
            "Tool dependency order",
            names(&report.tool_dependency_order),
        ));
        lines.push(fact("Format", report.schema));
    } else {
        metrics = vec![
            metric("Manifest", "Not checked", ui::warning()),
            metric("Files", "Unknown", ui::muted()),
            metric("Tools", "Unknown", ui::muted()),
        ];
        lines.push(section("Check a manifest"));
        app.presented(
            "Check repository",
            "c",
            Target::Action(Action::CheckCurrent),
        );
        app.presented(
            "Standalone check",
            "v",
            Target::Action(Action::CheckStandalone),
        );
        lines.push(note(
            "A standalone manifest needs no repository or Git.",
            Tone::Neutral,
        ));
        lines.push(note(
            "Check the manifest and its declared tools together.",
            Tone::Neutral,
        ));
    }
    app.presented("Recheck scope", "F5", Target::Action(Action::Refresh));
    dashboard(
        frame,
        area,
        app,
        match &app.check {
            Some((_, true)) => "Standalone manifest",
            Some((_, false)) => "Repository manifest",
            None => "Manifest check",
        },
        metrics,
        lines,
    );
}

fn diagnostics(frame: &mut Frame, area: Rect, app: &App) {
    let Some(report) = &app.diagnostics else {
        ui::reader::Reader::new(&app.hits).report(
            frame,
            area,
            "Diagnostics",
            Text::raw("Diagnostics not loaded."),
            0,
            true,
        );
        return;
    };
    let registry = report.registry.as_ref().ok();
    let history = report.history.as_ref().ok();
    let metrics = vec![
        metric(
            "Registry",
            count(registry.map(|r| r.registered_repositories)),
            if registry.is_some() {
                ui::heading()
            } else {
                ui::warning()
            },
        ),
        metric(
            "History",
            count(history.map(|h| h.0)),
            if history.is_some() {
                ui::heading()
            } else {
                ui::warning()
            },
        ),
        metric(
            "Blockers",
            count(history.map(|h| h.1)),
            if history.is_some_and(|h| h.1 == 0) {
                ui::heading()
            } else {
                ui::danger()
            },
        ),
    ];
    let mut lines = vec![section(&format!(
        "Diagnostics | Dort {} | read-only",
        env!("CARGO_PKG_VERSION")
    ))];
    lines.push(fact(
        "Registered repositories",
        count(registry.map(|r| r.registered_repositories)),
    ));
    lines.push(fact("Operations", count(history.map(|h| h.0))));
    lines.push(fact("Blocked writes", count(history.map(|h| h.1))));
    if let Some(registry) = registry {
        lines.push(fact(
            "Registered active ID",
            registry
                .active_repository
                .as_deref()
                .unwrap_or("Not selected"),
        ));
    }
    if let Err(error) = &report.registry {
        lines.push(fact("Config unavailable", error));
        lines.push(note(
            "Repository list unavailable. Counts and the active repository are unknown.",
            Tone::Attention,
        ));
    }
    if let Err(error) = &report.history {
        lines.push(fact("History unavailable", error));
        lines.push(note("Write status unknown.", Tone::Attention));
    }
    start_section(&mut lines, "Host & paths");
    let host = &report.host;
    lines.push(fact(
        "Platform",
        format!("{:?} / {:?}", host.platform, host.architecture),
    ));
    lines.push(fact("HOME", path_text(&host.home)));
    lines.push(fact("Config", path_text(&host.config_dir)));
    lines.push(fact("State", path_text(&host.state_dir)));
    lines.push(fact(
        "Session file root",
        app.data
            .as_ref()
            .and_then(|d| d.repository.as_deref())
            .or(app.repository.as_deref())
            .map_or_else(|| "Not selected".into(), path_text),
    ));
    lines.push(fact("Selected by", app.origin));
    lines.push(match &app.git {
        Ok(path) => fact("Git executable", path_text(path)),
        Err(error) => field("Git executable", error, Tone::Attention),
    });
    lines.push(fact(
        "Git session root",
        app.git_view
            .root
            .as_deref()
            .map_or_else(|| "Not selected".into(), path_text),
    ));
    lines.push(fact(
        "Uses file repository",
        if app.git_view.follows_files {
            "Yes"
        } else {
            "No"
        },
    ));
    start_section(&mut lines, "Limits");
    lines.push(muted_note(
        "Files shows live state. Check tools separately.",
    ));
    lines.push(note(
        "Supported: local files, recovery, manifest checks and read-only Git.",
        Tone::Neutral,
    ));
    lines.push(note(
        "Not supported: templates, secrets, sync, other Git writes and other package managers.",
        Tone::Neutral,
    ));
    lines.push(note(
        "Git needs a trusted Git executable. Other workflows still work.",
        Tone::Neutral,
    ));
    lines.push(note(
        "Fix configuration errors, then refresh. Recovery still works.",
        Tone::Neutral,
    ));
    app.presented(
        "Refresh Diagnostics",
        "F5",
        Target::Action(Action::Diagnostics),
    );
    dashboard(frame, area, app, "Host details", metrics, lines);
}
