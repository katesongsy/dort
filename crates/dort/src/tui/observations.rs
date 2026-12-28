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
        &app.hits,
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
            label: Action::EnvironmentPlan.label(),
            key: "w",
            target: Target::Action(Action::EnvironmentPlan),
        },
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
    .filter(|button| match button.target {
        Target::Action(Action::EnvironmentPlan) => app.registered_repository(),
        Target::Action(Action::Init | Action::Clone) => !app.registered_repository(),
        _ => true,
    })
    .chain(app.offers_action(yazi).then_some(ui::ActionButton {
        label: yazi.label(),
        key: super::workbench::shortcut(yazi),
        target: Target::Action(yazi),
    }))
}

fn tool_readiness(app: &App, data: &super::actions::Data) -> (String, Tone) {
    use super::declared_tools::RowStatus;
    use dort_core::profiles;
    let Some(Ok(tools)) = &data.tools else {
        return ("Declarations unavailable".into(), Tone::Attention);
    };
    if tools.is_empty() {
        return ("None declared".into(), Tone::Neutral);
    }
    if data.profile_rows.is_empty() && data.profiles.is_empty() {
        return ("Active profiles unknown".into(), Tone::Attention);
    }
    let active = if data.profile_rows.is_empty() {
        data.profiles.iter().cloned().collect()
    } else {
        profiles::active(&data.profile_rows)
    };
    let selected: Vec<_> = tools
        .iter()
        .filter(|tool| profiles::selected(&tool.profiles, &active))
        .collect();
    let total = selected.len();
    if total == 0 {
        return (
            format!("None active · {} inactive", tools.len()),
            Tone::Neutral,
        );
    }
    let checked = &app.tools_view.declared;
    if checked.stale {
        return (
            format!("{total} active · check needed (stale)"),
            Tone::Attention,
        );
    }
    if checked.checked.is_none() && checked.installed.is_none() {
        return (format!("{total} active · not checked"), Tone::Attention);
    }
    let mut installed = 0;
    let mut missing = 0;
    let mut other = 0;
    for tool in selected {
        match checked.row_status(&tool.id) {
            RowStatus::Installed => installed += 1,
            RowStatus::Missing => missing += 1,
            _ => other += 1,
        }
    }
    (
        format!(
            "{installed}/{total} installed · {missing} missing · {other} need check/attention (last check)"
        ),
        if missing + other == 0 {
            Tone::Success
        } else {
            Tone::Attention
        },
    )
}

fn script_readiness(data: &super::actions::Data) -> (String, Tone) {
    let Some(scripts) = &data.scripts_summary else {
        return ("Declarations unavailable".into(), Tone::Attention);
    };
    if scripts.active_manual + scripts.active_on_change + scripts.inactive == 0 {
        return ("None declared".into(), Tone::Neutral);
    }
    let mut label = format!(
        "{} manual · {} on-change · {} inactive",
        scripts.active_manual, scripts.active_on_change, scripts.inactive
    );
    if scripts.active_on_change > 0 {
        label.push_str(" · pending status needs review");
    }
    (
        label,
        if scripts.active_on_change > 0 {
            Tone::Attention
        } else {
            Tone::Neutral
        },
    )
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
        if registration != "Registered" {
            fields.push(("Repository", path.into(), Tone::Neutral));
        }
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
        lines.push(section("Start here"));
        lines.push(Line::raw(
            "Clone, create or attach a repository to manage your environment.",
        ));
        lines.push(muted_note(
            "Discovery, standalone checks and History need no repository.",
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
        fields.push(("Next", "History → 3 Interruptions.".into(), Tone::Neutral));
    }
    lines.extend(ui::reader::fields(fields, align));
    start_section(&mut lines, "Environment readiness");
    // All observations here come from the last repository refresh or the
    // approved check results already in memory, not from rendering the page.
    let (file_summary, file_tone) = if app.loading_files.is_some() {
        ("Checking file status...".into(), Tone::Neutral)
    } else if let Some(files) = files {
        (
            format!("{} need apply · {} blocked", files.changes, files.blocked),
            if files.blocked > 0 {
                Tone::Error
            } else if files.changes > 0 {
                Tone::Attention
            } else {
                Tone::Success
            },
        )
    } else {
        ("File counts unavailable.".into(), Tone::Attention)
    };
    let active = if data.profile_rows.is_empty() {
        data.profiles.clone()
    } else {
        dort_core::profiles::active(&data.profile_rows)
            .into_iter()
            .collect()
    };
    let (tools, tools_tone) = tool_readiness(app, data);
    let (scripts, scripts_tone) = script_readiness(data);
    let other_recovery = usize::from(data.generated_recovery.is_some())
        + usize::from(data.conversion_recovery.is_some());
    let interrupts = if app.loading_history {
        "Loading history...".into()
    } else if let Some(blockers) = blockers {
        let env = data.environments.len();
        if blockers + other_recovery + env == 0 {
            "None recorded · Blocked writes: 0".into()
        } else {
            format!(
                "{blockers} blocked writes · {other_recovery} generated-file records · {env} environment records need attention (h, 3)"
            )
        }
    } else {
        "Unknown (history unavailable)".into()
    };
    let interrupt_tone = if app.loading_history {
        Tone::Neutral
    } else if blockers.is_none()
        || blockers.is_some_and(|n| n > 0)
        || other_recovery > 0
        || !data.environments.is_empty()
    {
        Tone::Attention
    } else {
        Tone::Neutral
    };
    lines.extend(ui::reader::fields(
        vec![
            ("Active files", file_summary, file_tone),
            (
                "Profiles",
                if active.is_empty() {
                    "Unknown".into()
                } else {
                    names(&active)
                },
                Tone::Neutral,
            ),
            ("Tools", tools, tools_tone),
            ("Scripts", scripts, scripts_tone),
            ("Interruptions", interrupts, interrupt_tone),
        ],
        align,
    ));
    if let Some(summary) = &data.scripts_summary
        && summary.active_manual + summary.active_on_change > 0
    {
        lines.push(muted_note(&match summary.last_attempts {
            Some((success, other, none)) => format!(
                "Last indexed runs: {success} succeeded · {other} unsuccessful · {none} not recorded."
            ),
            None => "Last indexed runs unavailable.".into(),
        }));
    }
    if app.registered_repository() {
        lines.push(muted_note("Review environment (w) for tools, files and on-change scripts; Apply active files (a) only reviews files."));
        lines.push(muted_note("Cached observations may have changed. F5 refreshes data; package checks and script reviews stay explicit."));
        if data.file_declarations.is_empty()
            && data
                .tools
                .as_ref()
                .is_some_and(|t| t.as_ref().is_ok_and(Vec::is_empty))
            && data
                .scripts_summary
                .as_ref()
                .is_some_and(|s| s.active_manual + s.active_on_change + s.inactive == 0)
        {
            start_section(&mut lines, "Start here");
            lines.push(muted_note("Choose profiles (2), discover/adopt files (f), declare tools (t) or scripts (k), then review environment (w)."));
        }
    }
    if let Some(result) = app.result.message_text() {
        start_section(&mut lines, "Last result");
        lines.extend(result.lines().map(|line| note(line, Tone::Neutral)));
    }
    start_section(&mut lines, "Active file details");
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
    if registration == "Registered"
        && let Some(root) = root
    {
        fields.push(("Repository", path_text(root), Tone::Neutral));
    }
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
            fields.push((
                "Config unavailable",
                format!("{error} See More actions → Repair local configuration."),
                Tone::Attention,
            ));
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
        "Use Files for templates, generated files, secrets and pinned links. Git writes use external tools.",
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
        lines.push(Line::raw(
            "Review the environment to see changes to Home files.",
        ));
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
            "Check the manifest declarations. Use Tools to check installed packages.",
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
    let doctor = &report.doctor;
    let registry_count = doctor.registered_repositories;
    let history = report.history.as_ref().ok();
    let metrics = vec![
        metric(
            "Registry",
            count(registry_count),
            if registry_count.is_some() {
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
    lines.push(fact("Registered repositories", count(registry_count)));
    lines.push(fact("Operations", count(history.map(|h| h.0))));
    lines.push(fact("Blocked writes", count(history.map(|h| h.1))));
    if registry_count.is_some() {
        lines.push(fact(
            "Registered active ID",
            doctor
                .active_repository
                .as_deref()
                .unwrap_or("Not selected"),
        ));
    }
    if let Some(issue) = &doctor.config_issue {
        lines.push(fact("Config unavailable", path_text(&issue.path)));
        lines.push(note(
            "Repository list unavailable. Counts and the active repository are unknown.",
            Tone::Attention,
        ));
        lines.push(note(issue.recommendation, Tone::Attention));
    }
    if let Some(issue) = &doctor.database_issue {
        lines.push(fact("State database unavailable", path_text(&issue.path)));
        lines.push(note(issue.recommendation, Tone::Attention));
    }
    if let Err(error) = &report.history {
        lines.push(fact("History unavailable", error));
        lines.push(note("Write status unknown.", Tone::Attention));
    }
    start_section(&mut lines, "Host & paths");
    let host = &doctor.host;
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
    app.presented(
        "Refresh Diagnostics",
        "F5",
        Target::Action(Action::Diagnostics),
    );
    dashboard(frame, area, app, "Host details", metrics, lines);
}
