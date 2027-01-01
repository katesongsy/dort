//! Cell-geometry and semantic style checks, using synthetic metadata only.
use super::{
    actions::{Data, ManagedRow, Output},
    app::{App, Tab},
    appearance::Appearance,
    components as ui,
    shell::{Form, Overlay},
    tests::render,
    views,
};
use crate::tui::appearance::{BLOCKER, HEADING, INK, LABEL, QUIET, SELECTION, SUCCESS, WARNING};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::{Color, Modifier},
};
fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 80, 24);
}
pub(super) fn buffer(app: &App, w: u16, h: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| views::draw(f, app)).unwrap();
    terminal.backend().buffer().clone()
}
fn locate(buffer: &Buffer, needle: &str) -> (u16, u16) {
    for y in 0..buffer.area.height {
        let row: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        if let Some(byte) = row.find(needle) {
            return (row[..byte].chars().count() as u16, y);
        }
    }
    panic!("missing fixture label: {needle}")
}
pub(super) fn assert_style(buffer: &Buffer, text: &str, color: Color, emphasis: Modifier) {
    let (x, y) = locate(buffer, text);
    for col in x..x + text.len() as u16 {
        let cell = &buffer[(col, y)];
        assert_eq!((cell.fg, cell.modifier), (color, emphasis), "{text}");
    }
}
fn report_title(buffer: &Buffer) -> (u16, u16) {
    for y in 0..buffer.area.height {
        if (0..buffer.area.width).any(|x| buffer[(x, y)].symbol() == "─")
            && let Some(x) = (0..buffer.area.width).find(|&x| buffer[(x, y)].fg == HEADING)
        {
            return (x, y);
        }
    }
    panic!("missing accented report title");
}
fn synthetic_host() -> dort_core::context::HostContext {
    dort_core::context::HostContext::new(
        "/synthetic/home".into(),
        None,
        None,
        dort_core::platform::Platform::Linux,
        dort_core::platform::Architecture::X86_64,
    )
    .unwrap()
}
fn inspect_all(app: &mut App, w: u16, h: u16) -> String {
    let mut text = String::new();
    let mut wrapped_rows = String::new();
    for offset in 0..120 {
        app.details_scroll = offset;
        text.push_str(&render(app, w, h));
        text.push('\n');
        // Reconstruct consecutive rendered cell rows, including paths longer than
        // the entire compact viewport. No model/report strings feed this check.
        let b = buffer(app, w, h);
        let (left, title_y) = report_title(&b);
        for x in left..w {
            wrapped_rows.push_str(b[(x, title_y + 1)].symbol());
        }
        // At the clamped end, the final wrapped lines never become the first
        // viewport row. Inspect those actual cells too, not model strings.
        for y in title_y + 1..h - 1 {
            for x in left..w {
                text.push_str(b[(x, y)].symbol());
            }
        }
    }
    text.push_str(&wrapped_rows);
    app.details_scroll = 0;
    text
}
fn files_app() -> App {
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(Data {
        repository: Some("/synthetic/repository".into()),
        files: vec![("editor".into(), "fallback must not be parsed".into())],
        managed: vec![ManagedRow {
            outcome: None,
            pinned: None,
            id: "editor".into(),
            mode: dort_core::model::FileMode::Link,
            source: Some("/synthetic/repository/files/editor".into()),
            target: "/synthetic/home/.editor".into(),
            state: "Blocked",
            source_kind: "Regular file",
            target_kind: "Directory",
            blockers: vec!["synthetic blocker".into()],
        }],
        ..Default::default()
    })));
    app.tab = Tab::Files;
    app
}
#[test]
fn workbench_has_semantic_styles_and_selected_identity_at_all_supported_sizes() {
    let app = files_app();
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let b = buffer(&app, w, h);
        let active = locate(&b, "Managed");
        assert!(b[active].modifier.contains(Modifier::BOLD));
        assert!(!b[active].modifier.contains(Modifier::REVERSED)); // Location is a fact, not selection.
        assert_style(&b, "STATE", LABEL, Modifier::BOLD);
        let (_, row_y) = locate(&b, "› [ ] .editor");
        let row: String = (0..w).map(|x| b[(x, row_y)].symbol()).collect();
        let byte = row
            .find("Blocked")
            .expect("selected row keeps its status column");
        let status = (row[..byte].chars().count() as u16, row_y);
        assert_eq!(b[status].bg, SELECTION, "selected row at {w}x{h}");
        assert_eq!(b[status].modifier, Modifier::BOLD);
        assert_eq!(
            b[status].fg, WARNING,
            "Blocked keeps its independent attention fact"
        );
        let title = report_title(&b);
        assert_eq!(b[title].fg, HEADING);
        assert!(super::tests::has_action(&app, "Apply selected"));
        // Chrome occupies two normal rows or three compact rows, not nine.
        assert!(locate(&b, "Files / Managed").1 <= 3);
        assert!(!render(&app, w, h).contains("fallback must not be parsed"));
    }
}
#[test]
fn file_details_show_selected_blocker_before_file_types_and_old_result() {
    let mut app = files_app();
    app.result.set_message("Earlier operation finished".into());
    let (w, h) = (80, 40);
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), w, h);
    let b = buffer(&app, w, h);
    assert_style(&b, "Status:", LABEL, Modifier::BOLD);
    assert_style(&b, "Reason:", LABEL, Modifier::BOLD);
    assert_style(&b, "synthetic blocker", BLOCKER, Modifier::BOLD);
    assert_style(&b, "File types", HEADING, Modifier::BOLD);
    assert!(locate(&b, "Status:").1 < locate(&b, "synthetic blocker").1);
    assert!(locate(&b, "synthetic blocker").1 < locate(&b, "File types").1);
    assert!(locate(&b, "File types").1 < locate(&b, "Earlier operation finished").1);
    assert!(app.preview.is_none());
}
#[test]
fn file_details_distinguish_live_links_from_pins() {
    let mut app = files_app();
    let row = &mut app.data.as_mut().unwrap().managed[0];
    row.state = "Linked";
    row.target_kind = "Symlink";
    row.blockers.clear();
    let (w, h) = (80, 40);
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), w, h);

    let screen = render(&app, w, h);
    let status = screen.lines().find(|line| line.starts_with("Status: "));
    assert_eq!(status, Some("Status: Linked · Live link"));
    assert!(!screen.contains(r"\u{b7} Live link"));

    app.appearance = Appearance::classify(Some("vt100"), None, None, None, None);
    let screen = render(&app, w, h);
    assert!(
        screen
            .lines()
            .any(|line| line == "Status: Linked | Live link")
    );

    let row = &mut app.data.as_mut().unwrap().managed[0];
    row.state = "Pinned";
    let commit = "0123456789abcdef0123456789abcdef01234567";
    row.pinned = Some(dort_core::pins::CommitOid::parse(commit).unwrap());
    let screen = render(&app, w, h);
    assert!(screen.lines().any(|line| line == "Status: Pinned"));
    assert!(screen.contains(&format!("Pinned commit {commit}")));
}
#[test]
fn routine_feedback_uses_default_text_above_the_keys() {
    let mut app = App::new(false);
    app.status = "Check finished.".into();
    let screen = buffer(&app, 80, 24);
    let at = locate(&screen, "Check finished.");
    assert_eq!(at.1, 22);
    assert_eq!(screen[at].fg, INK);
}

#[test]
fn input_has_a_real_visible_caret_and_field_button_hierarchy() {
    let mut app = App::new(false);
    app.shell.overlay = Some(Overlay::Form(Form::Adopt));
    super::tests::focus_form(&mut app);
    app.shell.adoption.target = "~/.editor".into();
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| views::draw(f, &app)).unwrap();
        let b = t.backend().buffer();
        let (x, y) = locate(b, "~/.editor");
        assert_eq!(t.get_cursor_position().unwrap(), (x + 9, y).into());
        let label = locate(t.backend().buffer(), "TARGET");
        assert!(
            t.backend().buffer()[label]
                .modifier
                .contains(Modifier::BOLD)
        );
    }
    for _ in 0..super::shell::AdoptionDraft::FIELDS {
        key(&mut app, KeyCode::Tab);
    }
    assert_eq!(app.shell.adoption.focused, 0);
    let b = buffer(&app, 48, 14);
    let action = locate(&b, "Enter Review");
    assert!(
        b[action]
            .modifier
            .contains(Modifier::REVERSED | Modifier::BOLD)
    );
    assert_eq!(b[action].fg, b[(0, 0)].fg);
    assert_ne!(b[action].fg, b[action].bg);
}
#[test]
fn arrows_and_tab_do_not_change_destinations() {
    let mut app = files_app();
    key(&mut app, KeyCode::Tab);
    assert!(app.tab == Tab::Files);
    key(&mut app, KeyCode::Right);
    assert!(app.tab == Tab::Files);
    key(&mut app, KeyCode::BackTab);
    key(&mut app, KeyCode::Left);
    assert!(app.tab == Tab::Files && app.preview.is_none());
}
#[test]
fn overview_aligns_each_wide_section_without_padding_compact_values() {
    use super::actions::{FileCounts, Overview};
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(Data {
        repository: Some("/synthetic/dotfiles".into()),
        overview: Some(Overview {
            host: synthetic_host(),
            registered: Some(true),
            registry_count: Some(1),
            configuration_error: None,
            files: Some(FileCounts {
                linked: 29,
                changes: 1,
                blocked: 3,
                plan_blocked: false,
            }),
        }),
        profiles: vec!["base".into()],
        ..Default::default()
    })));
    for (w, wide) in [(48, false), (80, false), (140, true)] {
        let b = buffer(&app, w, 60);
        for (longest, fields) in [
            ("Registration:", &[("Registration:", "R", INK)][..]),
            (
                "Blocked mappings:",
                &[
                    ("Linked:", "2", INK),
                    ("Needs apply:", "1", WARNING),
                    ("Blocked mappings:", "3", BLOCKER),
                ][..],
            ),
            (
                "Registered repositories:",
                &[
                    ("Effective profiles:", "b", INK),
                    ("Registered repositories:", "1", INK),
                    ("Operations:", "0", INK),
                ][..],
            ),
        ] {
            for &(label, value, color) in fields {
                let (x, y) = locate(&b, label);
                let label_end = x + label.len() as u16;
                let start = x + if wide { longest.len() } else { label.len() } as u16 + 1;
                assert!(
                    (label_end..start).all(|col| b[(col, y)].symbol() == " "),
                    "{w}: {label}"
                );
                let cell = &b[(start, y)];
                assert_eq!((cell.symbol(), cell.fg), (value, color), "{w}: {label}");
                assert_eq!(
                    cell.modifier,
                    if color == INK {
                        Modifier::empty()
                    } else {
                        Modifier::BOLD
                    }
                );
            }
        }
        assert_style(
            &b,
            "Apply covers every active file.",
            QUIET,
            Modifier::empty(),
        );
        assert_style(&b, "Review each write.", QUIET, Modifier::empty());
        if wide {
            assert_style(
                &b,
                "A failed write may leave partial changes.",
                QUIET,
                Modifier::empty(),
            );
        }
    }

    let path = format!("/synthetic/{}/path-end", "segment/".repeat(18));
    app.data.as_mut().unwrap().repository = Some(path.clone().into());
    app.data
        .as_mut()
        .unwrap()
        .overview
        .as_mut()
        .unwrap()
        .registered = Some(false);
    for (w, value_offset) in [(48, 12), (140, 14)] {
        let b = buffer(&app, w, 60);
        let (x, first) = locate(&b, "Repository:");
        let (_, end) = locate(&b, "Registration:");
        assert!(end > first + 1);
        let mut wrapped = String::new();
        for y in first..end {
            let start = if y == first { x + value_offset } else { x };
            wrapped.extend((start..w).map(|col| b[(col, y)].symbol()));
        }
        assert_eq!(wrapped.trim_end(), path);
    }
}

#[test]
fn typed_overview_reader_keeps_unknown_distinct_from_zero() {
    use super::actions::{FileCounts, Overview};
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(Data {
        overview: Some(Overview {
            host: synthetic_host(),
            registered: Some(false),
            registry_count: Some(0),
            configuration_error: None,
            files: Some(FileCounts {
                linked: 2,
                changes: 1,
                blocked: 3,
                plan_blocked: true,
            }),
        }),
        repository: Some("/synthetic/repository/full-root-end".into()),
        profiles: vec!["base".into(), "dev".into()],
        ..Default::default()
    })));
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let initial = render(&app, w, h);
        assert!(initial.contains("Unregistered"));
        let b = buffer(&app, w, h);
        let status = locate(&b, "Unregistered");
        assert_eq!(b[status].fg, WARNING);
        assert!(b[status].modifier.contains(Modifier::BOLD));
        let details = inspect_all(&mut app, w, h)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for value in [
            "full-root-end",
            "Linked: 2",
            "Needs apply: 1",
            "Blocked mappings: 3",
            "Apply plan: Blocked",
            "Blocked writes: 0",
            "Effective profiles:",
        ] {
            assert!(details.contains(value), "inspectable {value} at {w}x{h}");
        }
    }
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    let initial = render(&app, 48, 14);
    let press = |app: &mut App, code| {
        app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14);
        render(app, 48, 14)
    };
    assert_eq!(press(&mut app, KeyCode::F(3)), initial);
    assert_ne!(press(&mut app, KeyCode::PageDown), initial);
    assert_eq!(press(&mut app, KeyCode::Home), initial);
    let wheel = |app: &mut App, kind| {
        app.mouse(
            MouseEvent {
                kind,
                column: 10,
                row: 6,
                modifiers: KeyModifiers::NONE,
            },
            48,
            14,
        );
        render(app, 48, 14)
    };
    assert_ne!(wheel(&mut app, MouseEventKind::ScrollDown), initial);
    assert_eq!(wheel(&mut app, MouseEventKind::ScrollUp), initial);
    let b = buffer(&app, 100, 40);
    assert_style(
        &b,
        "Writing requires registration.",
        BLOCKER,
        Modifier::BOLD,
    );
    assert_style(&b, "Attach this repository.", INK, Modifier::empty());
    assert!(locate(&b, "Attach this repository.").1 < locate(&b, "Selected by:").1);
    let data = app.data.as_mut().unwrap();
    data.overview.as_mut().unwrap().files = None;
    data.overview.as_mut().unwrap().registered = None;
    data.overview.as_mut().unwrap().registry_count = None;
    data.overview.as_mut().unwrap().configuration_error =
        Some("synthetic configuration failure".into());
    data.repository = None;
    data.history_error = Some("synthetic unavailable".into());
    // Failed observation must not erase the supplied session root or imply
    // its registration was successfully checked and found absent.
    app.repository = Some("/synthetic/session-root-end".into());
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let initial = render(&app, w, h);
        assert!(initial.contains("Unknown"));
        let details = inspect_all(&mut app, w, h)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(details.contains("File counts unavailable."));
        assert!(details.contains("Registration: Unknown"));
        assert!(details.contains("session-root-end"));
        assert!(!details.contains("Welcome | manage local files"));
        assert!(details.contains("Blocked writes: Unknown"));
        assert!(!details.contains("Blocked writes: 0"));
    }
}
#[test]
fn diagnostic_cards_independently_render_registry_and_history_availability() {
    use super::actions::Diagnostics;
    for registry_ok in [true, false] {
        for history_ok in [true, false] {
            let mut app = App::new(false);
            app.complete(Ok(Output::Diagnostics(Diagnostics {
                doctor: crate::services::DoctorReport {
                    host: synthetic_host(),
                    registered_repositories: registry_ok.then_some(0),
                    active_repository: None,
                    config_issue: (!registry_ok).then(|| crate::services::DoctorIssue {
                        path: synthetic_host().local_config_path(),
                        recommendation: "Restore a known-good configuration.",
                    }),
                    database_issue: None,
                    mode: "read-only",
                },
                history: if history_ok {
                    Ok((0, 0))
                } else {
                    Err("synthetic history failure".into())
                },
            })));
            assert!(!app.result.visible);
            for (w, h) in [(48, 14), (80, 24), (140, 40)] {
                let initial = render(&app, w, h);
                assert!(initial.contains("Registry"));
                let card = buffer(&app, w, h);
                let (x, y) = locate(&card, "Registry");
                let expected = if registry_ok { "0" } else { "Unknown" };
                let value: String = (x - 1..x - 1 + expected.len() as u16)
                    .map(|col| card[(col, y + 1)].symbol())
                    .collect();
                assert_eq!(
                    value, expected,
                    "Independent registry availability card at {w}x{h}"
                );
                let details = inspect_all(&mut app, w, h);
                assert!(details.contains(if registry_ok {
                    "Registered repositories: 0"
                } else {
                    "Repository list unavailable"
                }));
                assert!(details.contains(if history_ok {
                    "Blocked writes: 0"
                } else {
                    "Blocked writes: Unknown"
                }));
                for value in ["Session file root:", "Git executable:", "synthetic/home"] {
                    assert!(details.contains(value), "inspectable {value} at {w}x{h}");
                }
                if registry_ok {
                    assert!(details.contains("Registered active ID: Not selected"));
                }
                assert!(details.contains("Git session root: Not selected"));
                let b = buffer(&app, w, h);
                let focus = report_title(&b);
                assert_eq!(b[focus].fg, HEADING);
            }
        }
    }
}
#[test]
fn checked_dashboard_preserves_result_scope_union_through_diagnostics() {
    use crate::services::{CheckReport, ProfileChoices};
    let mut app = App::new(false);
    app.complete(Ok(Output::Checked {
        standalone: true,
        report: Box::new(CheckReport {
            manifest: format!("/synthetic/{}/manifest-end.toml", "long-path/".repeat(15)).into(),
            schema: 1,
            active_profiles: [
                "base".into(),
                "default".into(),
                "platform".into(),
                "local".into(),
                "optional".into(),
            ]
            .into(),
            selected_tools: 2,
            selected_files: 0,
            tool_dependency_order: vec!["first-tool".into(), "second-tool".into()],
            unsupported_capabilities: vec!["tool inventory and installation".into()],
            filesystem_and_tools_inspected: false,
            repository_files: None,
            choices: ProfileChoices {
                known: Default::default(),
                defaults: vec!["default".into()],
                platform: vec!["platform".into()],
                local: vec!["local".into()],
                mandatory: [
                    "base".into(),
                    "default".into(),
                    "platform".into(),
                    "local".into(),
                ]
                .into(),
            },
        }),
    }));
    assert!(!app.result.visible && app.result.receipt.is_none());
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let b = buffer(&app, w, h);
        locate(&b, "Standalone manifest");
        let valid = locate(&b, "Valid");
        assert_eq!(b[valid].fg, SUCCESS);
        assert!(!b[valid].modifier.contains(Modifier::REVERSED)); // Success fact is not a focused control.
        let details = inspect_all(&mut app, w, h);
        for value in [
            "manifest-end.toml",
            "Defaults: default",
            "Platform: platform",
            "Local: local",
            "Extra profiles: optional",
            "first-tool, second-tool",
        ] {
            assert!(details.contains(value), "inspectable {value} at {w}x{h}");
        }
        assert!(!details.contains("unrelated-current-session"));
        assert!(!details.contains("Limits") && !details.contains("Not covered here"));
    }
    let b = buffer(&app, 80, 36);
    assert_style(&b, "Outcome:", LABEL, Modifier::BOLD);
    assert_style(&b, "Declarations are valid", SUCCESS, Modifier::empty());
    assert!(locate(&b, "Scope:").1 < locate(&b, "Manifest and profiles").1);
    app.complete(Ok(Output::Diagnostics(super::actions::Diagnostics {
        doctor: crate::services::doctor(&synthetic_host()),
        history: Ok((0, 0)),
    })));
    assert!(app.check.as_ref().unwrap().1);
    assert!(!app.result.visible);
    key(&mut app, KeyCode::Char('m'));
    assert!(!app.showing_diagnostics);
    assert!(render(&app, 80, 24).contains("Standalone manifest"));
    assert!(app.preview.is_none() && app.confirmation.is_none());
}
fn history_row(
    schema: Option<u32>,
    phase: Option<dort_core::journal::Phase>,
    problem: Option<&str>,
    id: char,
) -> dort_core::journal::Diagnosis {
    let mut row = super::recovery_tests::row(schema, phase, problem, id);
    row.valid_checkpoints = 7;
    row
}
#[test]
fn recovery_table_has_typed_columns_selection_and_integrity_styles_at_all_sizes() {
    use dort_core::journal::Phase;
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![
            history_row(None, None, Some("synthetic corrupt tail"), 'a'),
            history_row(Some(3), Some(Phase::Preparing), None, 'b'),
        ],
        error: None,
        generated_recovery: None,
    }));
    key(&mut app, KeyCode::Down);
    for (w, h) in [(48, 14), (80, 24), (110, 24), (140, 40)] {
        let b = buffer(&app, w, h);
        locate(&b, "Blocked writes: 2");
        for column in ["ACTION", "TARGET"] {
            locate(&b, column);
        }
        let selected = locate(&b, "› Set up");
        let text: String = (0..w).map(|x| b[(x, selected.1)].symbol()).collect();
        let byte = text.find("Set up").unwrap();
        let phase = (text[..byte].chars().count() as u16, selected.1);
        assert_eq!(b[phase].fg, INK);
        assert_eq!(b[phase].bg, SELECTION);
        assert_eq!(b[phase].modifier, Modifier::BOLD);
        if w >= 140 {
            let screen = render(&app, w, h);
            assert!(screen.contains("Unverified"), "{screen}");
        }
        let focus = report_title(&b);
        assert_eq!(b[focus].fg, HEADING);
        assert_eq!(app.selected, 1);
        if w >= 140 {
            locate(&b, "Operation details");
        }
    }
    app.history.search.editing = true;
    app.history.search.query = format!("q?/{}\u{1b}needle", "é".repeat(50)).into();
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| views::draw(f, &app)).unwrap();
        let (x, y) = locate(t.backend().buffer(), "needle");
        assert_eq!(t.get_cursor_position().unwrap(), (x + 6, y).into());
        locate(t.backend().buffer(), "Filter operations");
        let screen = render(&app, w, h);
        assert!(!screen.contains('\u{1b}') && screen.contains('é'));
        assert!(screen.contains("Blocked writes: 2"));
    }
}
#[test]
fn recovery_details_distinguish_sections_fields_and_status() {
    use dort_core::journal::Phase;
    for (phase, problem, status, color, emphasis) in [
        (
            Phase::Running,
            None,
            "[Interrupted]",
            BLOCKER,
            Modifier::BOLD,
        ),
        (
            Phase::Running,
            Some("corrupt tail"),
            "[Unverified]",
            BLOCKER,
            Modifier::BOLD,
        ),
    ] {
        let mut app = App::new(false);
        app.tab = Tab::Recovery;
        app.complete(Ok(Output::History {
            operation_history: None,
            environments: Default::default(),
            conversion_recovery: None,
            rows: vec![history_row(Some(1), Some(phase), problem, 'a')],
            error: None,
            generated_recovery: None,
        }));
        key(&mut app, KeyCode::Enter);
        let b = buffer(&app, 80, 40);
        locate(&b, "Operation details");
        assert_style(&b, status, color, emphasis);
        for section in ["Adopt files", "Recovery options", "Operation record"] {
            assert_style(&b, section, HEADING, Modifier::BOLD);
        }
        locate(&b, &format!("Repository ID: {}", "a".repeat(64)));
        assert_style(&b, "Repository ID:", LABEL, Modifier::BOLD);
        assert_style(&b, &"a".repeat(64), INK, Modifier::empty());
    }
}
#[test]
fn compact_recovery_shows_option_before_identifiers_and_keeps_it_during_scroll() {
    use dort_core::journal::Phase;
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![history_row(Some(3), Some(Phase::Preparing), None, 'a')],
        error: None,
        generated_recovery: None,
    }));
    let (w, h) = (48, 14);
    assert!(
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), w, h)
            .is_none()
    );
    let first = render(&app, w, h);
    assert!(first.contains("Set up repository") && first.contains("[Interrupted]"));
    assert!(super::tests::has_action(&app, "Abandon"));
    assert!(!first.contains("Repository ID:"));
    for _ in 0..20 {
        assert!(
            app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), w, h)
                .is_none()
        );
        if render(&app, w, h).contains("Saved steps: 7") {
            break;
        }
    }
    assert!(render(&app, w, h).contains("Saved steps: 7"));
    assert!(
        app.key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), w, h)
            .is_none()
    );
    assert_eq!(render(&app, w, h), first);
}
#[test]
fn shared_reports_distinguish_sections_fields_and_values() {
    let mut terminal = Terminal::new(TestBackend::new(80, 14)).unwrap();
    terminal
        .draw(|frame| {
            let mut text = ui::review_text(
                "Repository: /fixture/repo\u{1b}\nEffects:\n- No writes.\nWarning: Keep backup.\nBLOCKED: Writer busy\nOLD | earlier\nNEW | replacement",
            );
            text.lines
                .extend(ui::review_text(r#"{"Details":{"Problem":"not recorded"}}"#).lines);
            text.lines
                .extend(ui::review_text("Roll back operation").lines);
            text.lines
                .push(ui::metadata("Operation ID:", "fixture-id\nend"));
            ui::report(frame, frame.area(), "Review", text, 0, true);
            Appearance::default().apply(frame.buffer_mut());
        })
        .unwrap();
    let b = terminal.backend().buffer();
    locate(b, "Repository: /fixture/repo\\u{1b}");
    locate(b, "Operation ID: fixture-id\\nend");
    for section in ["Effects:", "Details", "Roll back operation"] {
        assert_style(b, section, HEADING, Modifier::BOLD);
    }
    for label in ["Repository:", "Problem", "Operation ID:"] {
        assert_style(b, label, LABEL, Modifier::BOLD);
    }
    for value in [
        "/fixture/repo\\u{1b}",
        "not recorded",
        "fixture-id\\nend",
        "No writes.",
    ] {
        assert_style(b, value, INK, Modifier::empty());
    }
    assert_style(b, "Warning: Keep backup.", WARNING, Modifier::BOLD);
    assert_style(b, "BLOCKED: Writer busy", BLOCKER, Modifier::BOLD);
    assert_style(b, "earlier", BLOCKER, Modifier::BOLD);
    assert_style(b, "replacement", SUCCESS, Modifier::empty());
}
#[test]
fn shared_collection_keeps_row_targets_on_visible_lines() {
    use super::input::{Hits, Target, Wheel};
    use ratatui::{layout::Constraint, widgets::Row};
    use ui::collection::{Collection, Header, RowTargets, Selection};

    let mut terminal = Terminal::new(TestBackend::new(32, 5)).unwrap();
    let hits = Hits::default();
    terminal
        .draw(|frame| {
            let area = frame.area();
            hits.begin(area);
            Collection::new([Constraint::Min(10)], Header::Heading(["ITEM"]))
                .titled("Records", true)
                .draw(
                    frame,
                    area,
                    [
                        (17, Row::new(["Alpha"]).height(2).bottom_margin(1)),
                        (32, Row::new(["Beta"]).top_margin(1)),
                    ],
                    Selection::at(Some(1)),
                    RowTargets {
                        hits: &hits,
                        wheel: Some(Wheel::Rows),
                        target: Target::Row,
                    },
                );
        })
        .unwrap();
    let b = terminal.backend().buffer();
    for (label, id, expected_y) in [("Alpha", 17, 2), ("Beta", 32, 3)] {
        let (x, y) = locate(b, label);
        assert_eq!(y, expected_y);
        assert!(matches!(hits.target(x, y), Some(Target::Row(found)) if found == id));
        assert!(matches!(hits.scroll(x, y), Some(Wheel::Rows)));
    }
    assert!(hits.target(3, 4).is_none());
}
#[test]
fn pane_titles_keep_spinner_glyphs_and_escape_controls() {
    let mut terminal = Terminal::new(TestBackend::new(24, 3)).unwrap();
    terminal
        .draw(|frame| {
            frame.render_widget(
                ui::pane(&format!("{} Reading", ui::glyphs::SPINNER[0]), false),
                frame.area(),
            );
        })
        .unwrap();
    let b = terminal.backend().buffer();
    let title: String = (0..b.area.width).map(|x| b[(x, 0)].symbol()).collect();
    assert!(
        title.contains(&format!("{} Reading", ui::glyphs::SPINNER[0])),
        "{title}"
    );
    terminal
        .draw(|frame| {
            frame.render_widget(ui::pane("a\u{1b}b", false), frame.area());
        })
        .unwrap();
    let escaped: String = (0..24)
        .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
        .collect();
    assert!(escaped.contains("a\\u{1b}b"), "{escaped}");
}
#[test]
fn report_wraps_trusted_glyphs_at_terminal_cell_boundaries() {
    let mut terminal = Terminal::new(TestBackend::new(4, 4)).unwrap();
    terminal
        .draw(|frame| {
            ui::text_view(frame, frame.area(), "abc界e\u{301}".into(), 0);
        })
        .unwrap();
    let b = terminal.backend().buffer();
    assert_eq!(b[(3, 0)].symbol(), " ");
    assert_eq!(b[(0, 1)].symbol(), "界");
    assert_eq!(b[(2, 1)].symbol(), "e\u{301}");
}
#[test]
fn report_wraps_words_across_styles_and_preserves_the_guarded_tail() {
    use super::input::Hits;
    use ratatui::{
        style::Style,
        text::{Line, Span, Text},
    };
    use ui::reader::{Reader, ReviewScroll, ReviewStage};

    let report = Text::from(vec![
        Line::raw("  Check profiles now"),
        Line::from(vec![
            Span::raw("Use "),
            Span::styled("regis", Style::new().fg(Color::Red)),
            Span::styled("tration", Style::new().fg(Color::Green)),
            Span::raw(" today"),
        ]),
        Line::raw(""),
        Line::raw("  /settings/界e\u{301}/tail-long-token"),
    ]);
    let mut terminal = Terminal::new(TestBackend::new(12, 4)).unwrap();
    let hits = Hits::default();
    let scroll = ReviewScroll::default();
    let stage = ReviewStage::Changes;
    let draw = |terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|frame| {
                let area = frame.area();
                hits.begin(area);
                Reader::new(&hits).review(frame, area, None, &report, stage, &scroll);
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let row = |buffer: &Buffer, y| -> String {
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    };
    let first = draw(&mut terminal);
    assert_eq!(row(&first, 0), "  Check     ");
    assert_eq!(row(&first, 1), "profiles now");
    assert_eq!(row(&first, 2), "Use         ");
    assert_eq!(row(&first, 3), "registration");
    assert_eq!(first[(4, 3)].fg, Color::Red);
    assert_eq!(first[(5, 3)].fg, Color::Green);
    assert_eq!(hits.review_end(stage), Some(5));
    assert!(!hits.review_tail_drawn(stage));

    scroll.key(&hits, stage, KeyCode::PageDown);
    assert_eq!(row(&draw(&mut terminal), 0), " today      ");
    assert!(!hits.review_tail_drawn(stage));

    scroll.key(&hits, stage, KeyCode::End);
    assert!(!hits.review_tail_drawn(stage));
    let tail = draw(&mut terminal);
    assert_eq!(row(&tail, 0), "            ");
    assert_eq!(row(&tail, 1), "  /settings/");
    assert_eq!(tail[(0, 2)].symbol(), "界");
    assert_eq!(
        (2..12).map(|x| tail[(x, 2)].symbol()).collect::<String>(),
        "e\u{301}/tail-lon"
    );
    assert_eq!(row(&tail, 3), "g-token     ");
    assert!(hits.review_tail_drawn(stage));

    terminal.backend_mut().resize(10, 4);
    assert_ne!(draw(&mut terminal), tail);
    assert!(!hits.review_tail_drawn(stage));
    scroll.key(&hits, stage, KeyCode::End);
    let resized = draw(&mut terminal);
    assert_eq!(row(&resized, 3), "n         ");
    assert!(hits.review_tail_drawn(stage));
}
#[test]
fn review_pages_by_the_visible_inner_height() {
    use super::input::Hits;
    use ratatui::text::{Line, Text};
    use ui::reader::{Reader, ReviewScroll, ReviewStage};

    let report = Text::from(
        (0..24)
            .map(|index| Line::raw(format!("row {index:02}")))
            .collect::<Vec<_>>(),
    );
    let mut terminal = Terminal::new(TestBackend::new(20, 9)).unwrap();
    let hits = Hits::default();
    let scroll = ReviewScroll::default();
    let stage = ReviewStage::Changes;
    let draw = |terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|frame| {
                let area = frame.area();
                hits.begin(area);
                Reader::new(&hits).review(
                    frame,
                    area,
                    Some("Review plan"),
                    &report,
                    stage,
                    &scroll,
                );
            })
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let top = |buffer: &Buffer| -> String {
        (0..buffer.area.width)
            .map(|x| buffer[(x, 1)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    let first = draw(&mut terminal);
    assert_eq!(top(&first), "row 00");
    scroll.key(&hits, stage, KeyCode::PageDown);
    assert_eq!(top(&draw(&mut terminal)), "row 08");
    scroll.key(&hits, stage, KeyCode::PageUp);
    assert_eq!(top(&draw(&mut terminal)), "row 00");
}
#[test]
fn compact_status_marks_cell_truncation_and_keeps_metadata_escaped() {
    let mut app = App::new(false);
    app.status = format!("{}界e\u{301}\u{1b}\n界remaining", "a".repeat(34)).into();
    let compact = render(&app, 48, 14);
    assert!(compact.contains("界 e\u{301}\\u{1b}\\n..."), "{compact}");
    assert!(!compact.contains('�'));
    assert!(!compact.contains('\u{1b}'));
    assert!(!compact.contains("remaining"));
    let wide = render(&app, 80, 24);
    assert!(wide.contains("界 e\u{301}\\u{1b}\\n界 remaining"), "{wide}");
}
#[test]
fn recovery_details_keep_full_ids_and_guards_inspectable_without_mutating_diagnosis() {
    use dort_core::journal::Phase;
    for (schema, phase, problem) in [
        (Some(2), Some(Phase::RollingBack), None),
        (Some(3), Some(Phase::Preparing), None),
        (Some(3), Some(Phase::Running), None),
        (None, None, Some("unsafe\u{1b}[31m tail")),
    ] {
        let mut app = App::new(false);
        app.tab = Tab::Recovery;
        app.complete(Ok(Output::History {
            operation_history: None,
            environments: Default::default(),
            conversion_recovery: None,
            rows: vec![history_row(schema, phase, problem, 'a')],
            error: None,
            generated_recovery: None,
        }));
        let before = serde_json::to_value(&app.data.as_ref().unwrap().history).unwrap();
        key(&mut app, KeyCode::Enter);
        for (w, h) in [(48, 14), (80, 24), (110, 24), (140, 40)] {
            let mut all = String::new();
            let mut cells = String::new();
            for offset in 0..80 {
                app.details_scroll = offset;
                all.push_str(&render(&app, w, h));
                let b = buffer(&app, w, h);
                let (x, y) = locate(&b, "Operation details");
                // The title begins two cells after its pane's left border.
                for col in x - 1..w {
                    cells.push_str(b[(col, y + 1)].symbol());
                }
                // Also join each full visible pane, including the final rows
                // below the clamped scroll start at the end of the document.
                for line in y + 1..h - 1 {
                    for col in x - 1..w {
                        all.push_str(b[(col, line)].symbol());
                    }
                }
            }
            all.push_str(&cells);
            for value in [
                "Repository ID:",
                "Operation ID:",
                "Saved steps: 7",
                "Recovery options",
            ] {
                assert!(all.contains(value), "full typed detail {value} at {w}x{h}");
            }
            let flat: String = all.chars().filter(|c| !c.is_whitespace()).collect();
            for label in ["RepositoryID:", "OperationID:"] {
                assert!(flat.contains(&format!("{label}{}", "a".repeat(64))));
            }
            assert!(!all.contains('\u{1b}'));
            app.details_scroll = u16::MAX;
            let end = render(&app, w, h);
            assert!(end.contains("Blocked writes:"));
            key(&mut app, KeyCode::Home);
            assert_eq!(app.details_scroll, 0);
        }
        assert_eq!(
            before,
            serde_json::to_value(&app.data.as_ref().unwrap().history).unwrap()
        );
        assert!(app.preview.is_none() && app.confirmation.is_none());
    }
}
fn git_app(status: dort_core::git::Status) -> App {
    let mut app = App::new(false);
    app.tab = Tab::Git;
    app.git_view.root = Some("/synthetic/independent-git-root".into());
    app.git_view.follows_files = false;
    app.git_view.accept(status);
    app
}
#[test]
fn git_status_table_has_typed_columns_focus_and_selected_styles_at_all_sizes() {
    use dort_core::git::{Status, StatusEntry};
    let mut app = git_app(Status {
        schema: 1,
        read_only: true,
        branch: vec!["branch.head main".into()],
        entries: vec![
            StatusEntry {
                kind: "unmerged".into(),
                xy: Some("UU".into()),
                path: "conflict".into(),
                original_path: None,
            },
            StatusEntry {
                kind: "rename_or_copy".into(),
                xy: Some("R.".into()),
                path: "new-name".into(),
                original_path: Some("old-name".into()),
            },
        ],
    });
    key(&mut app, KeyCode::Down);
    for (w, h) in [(48, 14), (80, 24), (110, 24), (140, 40)] {
        let b = buffer(&app, w, h);
        for column in ["PATH", "KIND", "XY"] {
            locate(&b, column);
        }
        let selected = locate(&b, "› new-name");
        let row: String = (0..w).map(|x| b[(x, selected.1)].symbol()).collect();
        let byte = row.find("rename_or_copy").unwrap();
        let status = (row[..byte].chars().count() as u16, selected.1);
        assert_eq!(b[status].fg, WARNING);
        assert_eq!(b[status].bg, SELECTION);
        assert_eq!(b[status].modifier, Modifier::BOLD);
        assert_eq!(b[locate(&b, "unmerged")].fg, BLOCKER);
        assert_eq!(b[report_title(&b)].fg, HEADING);
        if w >= 140 {
            // Rail plus a useful read-only inspector must both fit.
            locate(&b, "Git details");
        }
    }
}
#[test]
fn git_details_show_full_paths_and_branch_when_scrolled() {
    use dort_core::git::{Status, StatusEntry};
    let path = format!("{}path-end\u{202e}", "long-path/".repeat(20));
    let original = format!("{}old\nname", "original/".repeat(20));
    let mut app = git_app(Status {
        schema: 1,
        read_only: true,
        branch: vec!["branch.oid (initial)".into(), "branch.head main".into()],
        entries: vec![StatusEntry {
            kind: "rename_or_copy".into(),
            xy: Some("R.".into()),
            path: path.clone(),
            original_path: Some(original.clone()),
        }],
    });
    app.git_view.root = Some(format!("/synthetic/{}/root-end", "scope/".repeat(30)).into());
    let compact = render(&app, 48, 14);
    let row = compact
        .lines()
        .find(|line| line.contains("› long-path"))
        .unwrap();
    assert!(
        row.contains("...") && row.contains("rename_or_copy"),
        "{compact}"
    );
    for (w, h) in [(48, 14), (80, 24), (110, 24), (140, 40)] {
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), w, h);
        app.key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), w, h);
        let first = render(&app, w, h);
        let mut all = String::new();
        let mut consecutive = String::new();
        for _ in 0..60 {
            let b = buffer(&app, w, h);
            let (x, y) = locate(&b, "Git details");
            for line in y + 1..h - 1 {
                for col in x - 1..w {
                    all.push_str(b[(col, line)].symbol());
                }
            }
            // Git's ordinary metadata scroll advances two rows: capture these
            // consecutive rows to verify paths longer than the whole viewport.
            for line in y + 1..y + 3 {
                for col in x - 1..w {
                    consecutive.push_str(b[(col, line)].symbol());
                }
            }
            app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), w, h);
        }
        all.push_str(&consecutive);
        for value in [
            views::safe(&format!("Path: {path:?}")),
            views::safe(&format!("Original path: {original:?}")),
            "Git-only root: \"/synthetic/".into(),
            "root-end".into(),
            "independent session choice".into(),
            "branch.oid (initial)".into(),
            "branch.head main".into(),
            "Git scope | read-only".into(),
            "Status is read-only.".into(),
        ] {
            assert!(
                all.contains(&value),
                "inspectable typed Git metadata at {w}x{h}: {value}"
            );
        }
        assert!(!all.contains('\u{202e}') && !all.contains('\u{1b}'));
        assert!(!all.contains("Git needs a trusted executable"));
        app.key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), w, h);
        assert_eq!(first, render(&app, w, h));
    }
    assert!(app.preview.is_none() && app.confirmation.is_none());
}
#[test]
fn git_details_show_selected_path_and_status_before_scope_and_index_code() {
    use dort_core::git::{Status, StatusEntry};
    let mut app = git_app(Status {
        schema: 1,
        read_only: true,
        branch: vec!["branch.head main".into()],
        entries: vec![StatusEntry {
            kind: "unmerged".into(),
            xy: Some("UU".into()),
            path: "conflicting-file".into(),
            original_path: None,
        }],
    });
    key(&mut app, KeyCode::Enter);
    let b = buffer(&app, 80, 24);
    assert_style(&b, "Path:", LABEL, Modifier::BOLD);
    assert_style(&b, "unmerged", BLOCKER, Modifier::BOLD);
    assert_style(&b, "Git scope | read-only", HEADING, Modifier::BOLD);
    assert!(locate(&b, "Path:").1 < locate(&b, "Status:").1);
    assert!(locate(&b, "Status:").1 < locate(&b, "Git-only root:").1);
    assert!(locate(&b, "Status:").1 < locate(&b, "Staged / unstaged:").1);
    assert!(app.preview.is_none());
}
#[test]
fn git_metadata_unknown_empty_and_filter_caret_remain_distinct_at_the_floor() {
    use dort_core::git::Status;
    let mut app = git_app(Status {
        schema: 1,
        read_only: true,
        branch: vec![],
        entries: vec![],
    });
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let screen = render(&app, w, h);
        assert!(screen.contains("0 entries") && screen.contains("No changes"));
        key(&mut app, KeyCode::Enter);
        assert!(render(&app, w, h).contains("No changes in this Git folder."));
        key(&mut app, KeyCode::Esc);
    }
    app.git_view.status = None;
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let screen = render(&app, w, h);
        assert!(screen.contains("Unknown") && screen.contains("Git status is unavailable"));
        assert!(!screen.contains("0 entries") && !screen.contains("No changes"));
        key(&mut app, KeyCode::F(3)); // Scope facts remain inspectable; Enter chooses a missing scope.
        assert!(render(&app, w, h).contains("Git status is unavailable"));
        key(&mut app, KeyCode::Esc);
    }
    app.git_view.search.editing = true;
    app.git_view.search.query = format!("q?/{}needle", "é\u{1b}".repeat(30)).into();
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| views::draw(f, &app)).unwrap();
        let (x, y) = locate(t.backend().buffer(), "needle");
        assert_eq!(t.get_cursor_position().unwrap(), (x + 6, y).into());
        locate(t.backend().buffer(), "Filter changes");
        let screen = render(&app, w, h);
        assert!(screen.contains('é') && !screen.contains('\u{1b}'));
    }
}
#[test]
fn single_path_enter_requests_a_preview_without_mutation() {
    let mut app = App::new(false);
    app.git = Ok("/trusted/git".into());
    key(&mut app, KeyCode::Char('n'));
    app.shell.init_draft = "/synthetic/new-repository".into();
    assert_eq!(app.shell.path_focused, 0);
    assert!(render(&app, 80, 24).contains("Review read-only preview"));
    assert!(matches!(
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 80, 24),
        Some(super::actions::Task::Init { .. })
    ));
    assert!(app.preview.is_none() && app.confirmation.is_none());
}

#[test]
fn every_status_label_has_an_explicit_tone() {
    for label in [
        "Linked",
        "Pinned",
        "Needs apply",
        "Blocked",
        "Template",
        "No longer selected",
        "Checking...",
        "Not selected",
        "Unknown",
        "Managed",
        "Eligible",
        "Ineligible",
        "Damaged",
        "Not eligible",
    ] {
        assert!(ui::state(label).fg.is_some(), "{label} rendered plain");
    }
    assert_eq!(ui::state("Managed").fg, Some(HEADING));
    assert!(ui::state("Managed").add_modifier.contains(Modifier::BOLD));
    assert_eq!(ui::state("Blocked").fg, Some(WARNING));
    assert_eq!(ui::state("Needs apply").fg, Some(WARNING));
    assert_eq!(ui::state("Linked").fg, Some(SUCCESS));
    assert_eq!(ui::state("Pinned").fg, Some(SUCCESS));
    assert_eq!(ui::state("Eligible").fg, Some(SUCCESS));
    assert_eq!(ui::state("Damaged").fg, Some(BLOCKER));
    assert_eq!(ui::state("No longer selected").fg, Some(QUIET));
}
#[test]
fn managed_state_column_fits_long_labels_and_tones_them() {
    let mut app = files_app();
    app.data.as_mut().unwrap().managed[0].state = "No longer selected";
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let b = buffer(&app, w, h);
        let (x, y) = locate(&b, "No longer selected");
        for col in x..x + "No longer selected".len() as u16 {
            assert_eq!(b[(col, y)].fg, QUIET, "{w}x{h}");
        }
    }
    app.data.as_mut().unwrap().managed[0].state = "Pinned";
    let b = buffer(&app, 80, 24);
    assert_eq!(b[locate(&b, "Pinned")].fg, SUCCESS);
}
#[test]
fn git_xy_cells_use_conflict_untracked_and_neutral_tones() {
    use dort_core::git::{Status, StatusEntry};
    let mut app = git_app(Status {
        schema: 1,
        read_only: true,
        branch: vec![],
        entries: vec![
            StatusEntry {
                kind: "unmerged".into(),
                xy: Some("UU".into()),
                path: "conflict".into(),
                original_path: None,
            },
            StatusEntry {
                kind: "untracked".into(),
                xy: Some("??".into()),
                path: "new-file".into(),
                original_path: None,
            },
            StatusEntry {
                kind: "ordinary".into(),
                xy: Some("M ".into()),
                path: "changed".into(),
                original_path: None,
            },
        ],
    });
    let b = buffer(&app, 100, 24);
    assert_eq!(b[locate(&b, "UU")].fg, BLOCKER);
    assert_eq!(b[locate(&b, "UU")].modifier, Modifier::BOLD);
    assert_eq!(b[locate(&b, "??")].fg, WARNING);
    assert_eq!(b[locate(&b, "??")].modifier, Modifier::BOLD);
    assert_eq!(b[locate(&b, "M ")].fg, INK);
    assert_eq!(b[locate(&b, "M ")].modifier, Modifier::empty());
    key(&mut app, KeyCode::Enter);
    let b = buffer(&app, 80, 24);
    assert_style(&b, "UU", BLOCKER, Modifier::BOLD);
}
#[test]
fn recovery_outcome_and_interruption_status_cells_keep_their_tones() {
    use crate::services::history::{Entry, Snapshot};
    use dort_core::history::Outcome;
    use dort_core::journal::Phase;
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![
            history_row(Some(3), Some(Phase::Preparing), None, 'a'),
            history_row(None, None, Some("synthetic corrupt tail"), 'c'),
        ],
        error: None,
        generated_recovery: None,
    }));
    let b = buffer(&app, 100, 30);
    assert_style(&b, "Interrupted", BLOCKER, Modifier::BOLD);
    assert_style(&b, "Unverified", BLOCKER, Modifier::BOLD);

    let outcomes = [
        (Outcome::Partial, "Partial", WARNING, Modifier::BOLD),
        (Outcome::Failed, "Failed", BLOCKER, Modifier::BOLD),
        (Outcome::Succeeded, "Succeeded", SUCCESS, Modifier::empty()),
        (Outcome::Interrupted, "Interrupted", WARNING, Modifier::BOLD),
        (Outcome::RolledBack, "Rolled back", INK, Modifier::empty()),
    ];
    let entries = outcomes
        .iter()
        .enumerate()
        .map(|(index, (outcome, ..))| Entry {
            id: format!("event-{index}"),
            started_unix_millis: Some(1_000 + index as u64),
            action: None,
            operation: "Operation",
            outcome: *outcome,
            repository: None,
            items: vec![],
            backups: vec![],
            journals: vec![],
            legacy: false,
        })
        .collect();
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.history.page = super::recovery::Page::History;
    app.complete(Ok(Output::Data(Data {
        operation_history: Some(Snapshot {
            entries,
            skipped: 0,
            events_unavailable: false,
            legacy_unavailable: false,
            next: None,
        }),
        ..Default::default()
    })));
    let b = buffer(&app, 140, 30);
    for (_, label, color, emphasis) in outcomes {
        assert_style(&b, label, color, emphasis);
    }
}
