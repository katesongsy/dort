//! Actual input/cell tests for metadata-only task feedback; no filesystem access.
use super::{
    actions::{Completion, Data, Output, Task},
    app::{App, Tab},
    task_surfaces::{Activity, EventKey, LogEntry, Receipt, ResultDetail},
    tests::render,
};
use crate::tui::appearance::{BLOCKER, HEADING, INK, LABEL, QUIET, SUCCESS};
use dort_core::{
    adoption::{Boundary, Event, StepProgress},
    environment::{Item, StepEvent},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::Modifier,
};
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14)
}
fn assert_done_footer(screen: &str) {
    assert_eq!(
        screen
            .lines()
            .last()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["Enter", "Done", "F1", "Help"],
        "{screen}"
    );
}
fn row_of(screen: &str, needle: &str) -> usize {
    screen
        .lines()
        .position(|row| row.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} not found in:\n{screen}"))
}
fn bar_line_count(screen: &str) -> usize {
    screen
        .lines()
        .filter(|row| row.contains('█') || row.contains('░'))
        .count()
}
fn task_cells(app: &mut App, has_banner: bool) -> String {
    let mut joined = String::new();
    for _ in 0..45 {
        let view = render(app, 48, 14);
        let rows = view.lines().collect::<Vec<_>>();
        let top = rows
            .iter()
            .position(|row| row.contains('─'))
            .expect("top-only task pane");
        let body = top + 1 + usize::from(has_banner);
        let viewport = rows
            .iter()
            .skip(body)
            .take(13usize.saturating_sub(body))
            .flat_map(|row| row.chars())
            .collect::<String>();
        let overlap = (0..=viewport.len().min(joined.len()))
            .rev()
            .find(|n| viewport.is_char_boundary(*n) && joined.ends_with(&viewport[..*n]))
            .unwrap();
        joined.push_str(&viewport[overlap..]);
        assert!(key(app, KeyCode::PageDown).is_none());
    }
    key(app, KeyCode::Home);
    joined
}
fn begin(app: &mut App, task: &Task, writing: bool) {
    app.activity = Some(Activity::for_task(task, app));
    app.start(writing);
}
#[test]
fn activity_keeps_scope_and_real_boundary_through_navigation_and_quit_waits() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/immutable-root/long-segment/scope-end".into());
    begin(&mut app, &Task::Refresh, true);
    let event = Event {
        transaction_id: "b".repeat(64),
        boundary: Boundary::Checkpoint,
        sequence: 17,
        action: "Saving recovery information",
        subject: None,
        progress: Some(StepProgress {
            position: 17,
            total: 20,
        }),
    };
    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_event(&event));
    let first = render(&app, 48, 14);
    assert!(first.contains("Refresh repository") && first.contains("Quit after finish"));
    assert!(!first.contains("[Active]") && !first.contains("Reading"));
    super::design_tests::assert_style(
        &super::design_tests::buffer(&app, 80, 24),
        "Refresh repository",
        crate::tui::appearance::HEADING,
        ratatui::style::Modifier::BOLD,
    );
    assert!(key(&mut app, KeyCode::Right).is_none());
    assert!(app.tab == Tab::Overview);
    assert!(app.interaction_notice.is_some());
    for code in [
        KeyCode::Char('a'),
        KeyCode::Char('r'),
        KeyCode::Enter,
        KeyCode::Tab,
    ] {
        assert!(key(&mut app, code).is_none());
    }
    let mut pages = String::new();
    for _ in 0..30 {
        pages.push_str(&render(&app, 48, 14));
        assert!(key(&mut app, KeyCode::PageDown).is_none());
    }
    assert!(pages.contains("scope-end"));
    assert!(pages.contains("Saving recovery information") && pages.contains("17"));
    key(&mut app, KeyCode::Home);
    let cells = task_cells(&mut app, true);
    assert!(cells.contains(&"b".repeat(64)));
    assert!(cells.contains("/synthetic/immutable-root/long-segment/scope-end"));
    assert!(!pages.contains("100%") && !pages.contains("Cancel"));
    key(&mut app, KeyCode::Home);
    assert!(render(&app, 48, 14).contains("immutable-root"));
    app.shell.overlay = Some(super::shell::Overlay::Form(super::shell::Form::Adopt));
    super::tests::focus_form(&mut app);
    key(&mut app, KeyCode::Char('q'));
    assert!(app.exit_requested() && !app.should_quit());
    assert!(render(&app, 48, 14).contains("Dort will quit when this finishes."));
}
#[test]
fn read_failure_done_keeps_draft_without_retrying() {
    let mut app = App::new(false);
    app.shell.choose_draft = "retained-q?/scope".into();
    begin(&mut app, &Task::Refresh, false);
    app.complete(Err("sanitized failure\nsecond diagnostic line".into()));
    let screen = render(&app, 48, 14);
    assert!(screen.contains("Could not finish") && screen.contains("sanitized failure"));
    super::design_tests::assert_style(
        &super::design_tests::buffer(&app, 80, 24),
        "sanitized failure",
        BLOCKER,
        Modifier::BOLD,
    );
    assert_done_footer(&screen);
    assert!(key(&mut app, KeyCode::F(5)).is_none());
    assert!(app.error.is_some());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.error.is_none());
    assert_eq!(app.shell.choose_draft, "retained-q?/scope");
    assert!(!app.write_warning);
    app.shell.overlay = Some(super::shell::Overlay::Form(super::shell::Form::Choose));
    super::tests::focus_form(&mut app);
    begin(&mut app, &Task::Refresh, false);
    app.complete(Err("failure above retained form".into()));
    key(&mut app, KeyCode::Char('q'));
    assert!(app.should_quit(), "an error panel is not a text editor");
}
#[test]
fn task_panel_wheel_moves_two_rows_while_keys_page_by_rendered_height() {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    for index in 0..12 {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_work(&format!("Checking item {index}"), None));
    }
    let initial = render(&app, 48, 14);
    let page = app.hits.page_rows();
    assert!(page > 2, "task panel pages by rendered height, got {page}");
    let wheel = |app: &mut App, kind| {
        render(app, 48, 14);
        assert!(
            app.mouse(
                MouseEvent {
                    kind,
                    column: 10,
                    row: 6,
                    modifiers: KeyModifiers::NONE,
                },
                48,
                14,
            )
            .is_none()
        );
        render(app, 48, 14)
    };
    let wheeled = wheel(&mut app, MouseEventKind::ScrollDown);
    assert_eq!(app.details_scroll, 2);
    assert_ne!(wheeled, initial);
    assert_eq!(wheel(&mut app, MouseEventKind::ScrollUp), initial);
    assert_eq!(app.details_scroll, 0);

    assert!(
        app.key(
            KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
            48,
            14
        )
        .is_none()
    );
    assert_eq!(app.details_scroll, page);
    let paged = render(&app, 48, 14);
    assert_ne!(paged, initial);
    assert_ne!(paged, wheeled);

    key(&mut app, KeyCode::Home);
    assert_eq!(render(&app, 48, 14), initial);
    assert!(key(&mut app, KeyCode::PageDown).is_none());
    assert_eq!(app.details_scroll, page);
    assert_eq!(render(&app, 48, 14), paged);
}
#[test]
fn long_task_report_pages_back_from_the_bottom_immediately() {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    for action in ["PageUp", "Ctrl-B", "WheelUp"] {
        let mut app = App::new(false);
        begin(&mut app, &Task::Refresh, true);
        for index in 0..40 {
            app.activity
                .as_mut()
                .unwrap()
                .record(LogEntry::from_work(&format!("Checking item {index}"), None));
        }
        render(&app, 48, 14);
        for _ in 0..20 {
            assert!(key(&mut app, KeyCode::PageDown).is_none());
        }
        let bottom = render(&app, 48, 14);
        let before = app.details_scroll;
        assert!(before > 0, "{action}");
        match action {
            "PageUp" => assert!(key(&mut app, KeyCode::PageUp).is_none()),
            "Ctrl-B" => assert!(
                app.key(
                    KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
                    48,
                    14
                )
                .is_none()
            ),
            "WheelUp" => assert!(
                app.mouse(
                    MouseEvent {
                        kind: MouseEventKind::ScrollUp,
                        column: 10,
                        row: 6,
                        modifiers: KeyModifiers::NONE,
                    },
                    48,
                    14,
                )
                .is_none()
            ),
            _ => unreachable!(),
        }
        let after = app.details_scroll;
        assert!(after < before, "{action}: {after} !< {before}");
        let moved = render(&app, 48, 14);
        assert_ne!(moved, bottom, "{action}: view did not move");
    }
}

fn retained_preview() -> crate::tui::app::Preview {
    crate::tui::app::Preview {
        pending: super::actions::Pending::GeneratedRecovery(dort_core::generated::UpdateLocation {
            destination: "/synthetic/preview-destination".into(),
            artifact: "/synthetic/preview-artifact".into(),
            stage_device: 1,
            stage_inode: 2,
            action: dort_core::generated::UpdateAction::Update,
        }),
        takeover: None,
        text: "Retained preview\n".repeat(20),
        reader: Default::default(),
        diff: None,
        archive_confirmation: None,
    }
}
fn wheel_task_surface_by_two(app: &mut App, label: &str) {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    assert!(app.preview.is_some(), "{label}");
    render(app, 48, 14);
    assert!(
        app.mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: 10,
                row: 6,
                modifiers: KeyModifiers::NONE,
            },
            48,
            14,
        )
        .is_none(),
        "{label}"
    );
    assert_eq!(app.details_scroll, 2, "{label}");
}

#[test]
fn retained_preview_under_task_surface_wheel_uses_two_row_details() {
    let mut app = App::new(false);
    app.preview = Some(retained_preview());
    begin(&mut app, &Task::Refresh, true);
    wheel_task_surface_by_two(&mut app, "busy");

    let mut app = App::new(false);
    app.preview = Some(retained_preview());
    app.error = Some("synthetic failure".into());
    wheel_task_surface_by_two(&mut app, "error");

    let mut app = App::new(false);
    app.preview = Some(retained_preview());
    app.result.set_message("synthetic result".into());
    app.result.visible = true;
    wheel_task_surface_by_two(&mut app, "result");
}

#[test]
fn failed_install_warns_only_when_package_manager_process_ran() {
    for (process_executed, warning) in [(false, false), (true, true)] {
        let mut app = App::new(false);
        app.tab = Tab::Tools;
        let installed = crate::services::declared_tools::Installed {
            results: vec![crate::services::declared_tools::InstallResult {
                tool: "go".into(),
                report: None,
                error: Some("Homebrew returned no formula".into()),
                process_executed,
            }],
            not_started: vec![],
        };
        assert!(
            app.complete(Ok(Output::ToolsMissingInstalled(installed)))
                .is_none()
        );
        assert_eq!(app.write_warning, warning);
    }
}
#[test]
fn unresolved_active_root_is_not_presented_as_a_frozen_old_observation() {
    let mut app = App::new(false);
    app.data = Some(Data {
        repository: Some("/synthetic/old-observed-root".into()),
        ..Default::default()
    });
    let activity = Activity::for_task(
        &Task::Check {
            manifest: None,
            requested: vec![],
        },
        &app,
    );
    assert!(
        activity
            .scope
            .iter()
            .any(|(label, _)| *label == "Selection")
    );
    assert!(activity.scope.iter().any(|(label, value)| *label == "Prior root" && value == "/synthetic/old-observed-root"));
    assert!(
        !activity
            .scope
            .iter()
            .any(|(label, _)| *label == "Repository")
    );
    let selection = Activity::for_task(&Task::Select(None), &app);
    assert!(
        !selection
            .scope
            .iter()
            .any(|(label, _)| *label == "Additions" || *label == "Prior root")
    );
}
#[test]
fn failed_write_pins_risk_after_back_and_reads_and_never_retries_execution() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/original-scope".into());
    begin(&mut app, &Task::Refresh, true);
    app.complete(Err("lock or guard refusal".into()));
    let mut terminal = Terminal::new(TestBackend::new(48, 14)).unwrap();
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .any(|c| c.symbol() == "P" && c.fg == BLOCKER)
    );
    assert!(render(&app, 48, 14).contains("Possible partial effects"));
    assert!(app.preview.is_none());
    for _ in 0..20 {
        key(&mut app, KeyCode::PageDown);
        assert!(render(&app, 48, 14).contains("Possible partial effects"));
    }
    assert_done_footer(&render(&app, 48, 14));
    assert!(super::tests::click_label(&mut app, 48, 14, "Enter Done").is_none());
    assert!(app.error.is_none());
    assert!(app.write_warning);
    assert!(app.preview.is_none());
    key(&mut app, KeyCode::Char('r'));
    assert!(app.tab == Tab::Recovery);
}
#[test]
fn earlier_operation_blocker_has_its_own_message_scope_and_recovery_action() {
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        for (damaged, schema) in [(false, Some(6)), (true, Some(6)), (true, None)] {
            let mut app = App::new(false);
            app.repository = Some("/synthetic/current-repo".into());
            app.start(true);
            let blocker = dort_core::journal::WriteBlocker {
                transaction: dort_core::journal::Diagnosis {
                    repository_id: "earlier-repo-id".into(),
                    transaction_id: "earlier-operation-id".into(),
                    phase: Some(dort_core::journal::Phase::Preparing),
                    journal_schema: schema,
                    valid_checkpoints: 1,
                    summary: None,
                    actions: Default::default(),
                    problem: damaged.then(|| "PRIVATE_RECORD_BODY".into()),
                },
                repository_root: schema.map(|_| "/synthetic/earlier-repo".into()),
            };
            let operation = blocker.operation();
            assert!(!format!("{blocker:?}").contains("PRIVATE_RECORD_BODY"));
            let result =
                super::actions::present(Err(dort_core::Error::RecoveryRequired(Box::new(blocker))));
            assert!(app.complete(result).is_none());
            assert!(app.failed_write && !app.write_warning);
            let screen = render(&app, width, height);
            assert!(screen.contains("Changes blocked"));
            assert!(
                !screen.contains("Possible partial effects")
                    && !screen.contains("Some changes may have been made")
            );
            let cells = task_cells(&mut app, true);
            for fact in [
                "New changes are paused",
                "earlier-repo",
                "earlier-operation-id",
                operation,
            ] {
                assert!(cells.contains(fact), "{cells}");
            }
            assert!(!cells.contains("PRIVATE_RECORD_BODY"));
            assert!(app.failure.as_ref().unwrap().cause.contains(if damaged {
                "could not verify"
            } else {
                "did not finish"
            }));
            let footer = screen.lines().last().unwrap();
            assert!(footer.contains("i Inspect operation") && footer.contains("Enter Done"));
            assert!(key(&mut app, KeyCode::Char('r')).is_none());
            assert!(app.error.is_some() && app.tab != Tab::Recovery);
            assert!(key(&mut app, KeyCode::Enter).is_none());
            assert!(app.error.is_none());
            key(&mut app, KeyCode::Char('r'));
            assert!(app.tab == Tab::Recovery);
        }
    }
}

#[test]
fn inspect_blocker_matches_both_ids_after_refresh_or_stays_in_the_queue() {
    use crate::tui::{recovery::Page, workspace::Region};
    use dort_core::journal::{Diagnosis, Phase, WriteBlocker};

    let row = |repository: &str, operation: &str, phase| Diagnosis {
        repository_id: repository.into(),
        transaction_id: operation.into(),
        phase: Some(phase),
        journal_schema: Some(6),
        valid_checkpoints: 1,
        summary: None,
        actions: Default::default(),
        problem: None,
    };
    for (click, phase) in [
        (false, Some(Phase::Running)),
        (true, Some(Phase::Running)),
        (false, Some(Phase::Completed)),
        (true, None),
    ] {
        let mut app = App::new(false);
        app.repository = Some("/synthetic/selected-repo".into());
        app.history.search.query = "matching nothing".into();
        app.complete(super::actions::present(Err(
            dort_core::Error::RecoveryRequired(Box::new(WriteBlocker {
                transaction: row("other-repo", "exact-id", Phase::Running),
                repository_root: None,
            })),
        )));
        let task = if click {
            super::tests::click_label(&mut app, 48, 14, "i Inspect operation")
        } else {
            key(&mut app, KeyCode::Char('i'))
        };
        assert!(matches!(task, Some(Task::History)));
        assert!(app.error.is_none() && app.tab == Tab::Recovery);
        assert!(app.history.page == Page::Interruptions && app.history.search.query.is_empty());

        let mut rows = vec![
            row("selected-repo", "exact-id", Phase::Running),
            row("other-repo", "different-id", Phase::Running),
        ];
        if let Some(phase) = phase {
            rows.push(row("other-repo", "exact-id", phase));
        }
        app.complete(Ok(Output::History {
            operation_history: None,
            rows,
            environments: Default::default(),
            error: None,
            generated_recovery: None,
            conversion_recovery: None,
        }));
        let selected = app.history_selection().unwrap();
        if phase == Some(Phase::Running) {
            assert!(app.history.region == Region::Details);
            assert_eq!(selected.repository_id, "other-repo");
            assert_eq!(selected.transaction_id, "exact-id");
        } else {
            assert!(app.history.region == Region::Queue);
            assert_eq!(selected.repository_id, "selected-repo");
            assert!(render(&app, 80, 24).contains("That operation no longer appears"));
        }
        assert!(app.preview.is_none());
    }
}

#[test]
fn git_activity_copies_only_public_independent_scope_and_progress_uses_actual_event() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/files-scope".into());
    let task = app.git_view.request(
        "/synthetic/git-scope".into(),
        "/synthetic/trusted-git".into(),
    );
    begin(&mut app, &task, false);
    app.git_view.root = Some("/synthetic/later-view-root".into());
    let event = Event {
        transaction_id: "0123456789abcdef".repeat(4),
        boundary: Boundary::Mutation,
        sequence: 23,
        action: "Recording change result",
        subject: None,
        progress: Some(StepProgress {
            position: 2,
            total: 3,
        }),
    };
    let entry = LogEntry::from_event(&event);
    assert_eq!(entry.label, "Recording change result");
    assert_eq!(entry.progress, event.progress);
    assert_eq!(
        entry.key,
        EventKey::Transaction {
            transaction_id: event.transaction_id.clone(),
            sequence: 23,
            boundary: Boundary::Mutation,
        }
    );
    let cells = task_cells(&mut app, true);
    assert!(cells.contains("/synthetic/git-scope"));
    assert!(!cells.contains("files-scope") && !cells.contains("later-view-root"));
}
#[test]
fn receipt_preserves_raw_transaction_scope_and_noop_through_refresh_without_timer() {
    for transaction in [Some("a".repeat(64)), None] {
        let mut app = App::new(false);
        begin(&mut app, &Task::Refresh, true);
        app.shell.return_to_adopt = true; // Success must not vanish behind a returned form.
        assert!(matches!(
            app.complete(Ok(Output::Completed(Completion {
                update: crate::tui::actions::Update::Reload,
                operation: "File operation",
                transaction_id: transaction.clone(),
                repository: None,
            }))),
            Some(Task::Refresh)
        ));
        begin(&mut app, &Task::Refresh, false);
        assert!(render(&app, 48, 14).contains("Results"));
        app.complete(Ok(Output::Data(Data::default())));
        assert_eq!(
            app.result.receipt.as_ref().unwrap().transaction_id,
            transaction
        );
        for (width, height) in [(48, 14), (80, 24), (120, 30)] {
            let cells = render(&app, width, height);
            assert!(cells.contains("Results"));
            assert_done_footer(&cells);
        }
        if let Some(id) = &transaction {
            assert!(task_cells(&mut app, true).contains(id));
        }
        let mut pages = String::new();
        for _ in 0..20 {
            pages.push_str(&render(&app, 48, 14));
            key(&mut app, KeyCode::PageDown);
        }
        if transaction.is_some() {
            assert!(pages.contains("Operation ID"));
        } else {
            assert!(
                !pages.contains("Operation ID") && !pages.contains("Everything is up to date"),
                "{pages}"
            );
        }
        key(&mut app, KeyCode::Home);
        assert!(key(&mut app, KeyCode::Tab).is_none() && app.result.visible);
        assert!(super::tests::click_label(&mut app, 48, 14, "Enter Done").is_none());
        assert!(!app.result.visible && app.result.receipt.is_some());
        assert!(render(&app, 48, 14).contains("TARGET"));
    }
}

#[test]
fn streamed_events_show_ordered_log_active_last_and_progress_bar() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    begin(&mut app, &Task::Refresh, true);
    let transaction = "c".repeat(64);
    let events = [
        Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Checkpoint,
            sequence: 0,
            action: "Preparing transaction record",
            subject: None,
            progress: None,
        },
        Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Checkpoint,
            sequence: 1,
            action: "Recording change intent",
            subject: None,
            progress: Some(StepProgress {
                position: 1,
                total: 3,
            }),
        },
        Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Mutation,
            sequence: 1,
            action: "Applying change",
            subject: None,
            progress: Some(StepProgress {
                position: 2,
                total: 3,
            }),
        },
    ];
    for event in &events {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(event));
    }
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Step 2 of 3"), "{screen}");
    assert!(screen.contains("█") && screen.contains("░"), "{screen}");
    assert!(screen.contains("Operation ID") && screen.contains(&transaction));
    let first = screen.find("Preparing transaction record").unwrap();
    let second = screen.find("Recording change intent").unwrap();
    let third = screen.find("Applying change").unwrap();
    assert!(first < second && second < third, "{screen}");
    assert!(
        screen.contains("✓ Preparing transaction record"),
        "{screen}"
    );
    assert!(
        screen.contains("✓ Recording change intent · 1 of 3"),
        "{screen}"
    );
    assert!(screen.contains("▸ Applying change · 2 of 3"), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Applying change", HEADING, Modifier::BOLD);
    super::design_tests::assert_style(
        &buffer,
        "Preparing transaction record",
        INK,
        Modifier::empty(),
    );
}

#[test]
fn install_events_show_full_checklist_with_pending_steps_and_bar_cells() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    for event in [
        dort_core::tools::install::Event::FreshValidation,
        dort_core::tools::install::Event::FreshInspection,
    ] {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_install("tool", event));
    }
    let screen = render(&app, 100, 40);
    for label in [
        "Checking the selected tools",
        "Checking package managers",
        "Saving install record",
        "Installing package · 10-minute limit",
        "Checking package details",
        "Saving result",
    ] {
        assert!(screen.contains(label), "missing {label}: {screen}");
    }
    assert!(screen.contains("Step 2 of 6"), "{screen}");
    assert!(
        screen.contains("✓ Checking the selected tools · 1 of 6"),
        "{screen}"
    );
    assert!(
        screen.contains("▸ Checking package managers · 2 of 6"),
        "{screen}"
    );
    for (position, label) in [
        (3, "Saving install record"),
        (4, "Installing package · 10-minute limit"),
        (5, "Checking package details"),
        (6, "Saving result"),
    ] {
        assert!(
            screen.contains(&format!("· {label} · {position} of 6")),
            "{screen}"
        );
    }
    assert!(screen.contains("█") && screen.contains("░"), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(
        &buffer,
        "Checking package managers",
        HEADING,
        Modifier::BOLD,
    );
    super::design_tests::assert_style(&buffer, "Saving result", INK, Modifier::empty());
}

#[test]
fn multi_tool_install_checklist_keeps_each_tool_and_marks_states_in_order() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    for event in [
        dort_core::tools::install::Event::FreshValidation,
        dort_core::tools::install::Event::FreshInspection,
        dort_core::tools::install::Event::IntentDurable,
        dort_core::tools::install::Event::Installing,
        dort_core::tools::install::Event::PostInspection,
        dort_core::tools::install::Event::OutcomeDurable,
    ] {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_install("alpha", event));
    }
    for event in [
        dort_core::tools::install::Event::FreshValidation,
        dort_core::tools::install::Event::FreshInspection,
    ] {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_install("beta", event));
    }
    let cells = task_cells(&mut app, true);
    let alpha = cells.find("alpha").expect("alpha heading");
    let beta = cells.find("beta").expect("beta heading");
    let alpha_last = cells
        .find("✓ Saving result · 6 of 6")
        .expect("alpha final step done");
    let beta_active = cells
        .find("▸ Checking package managers · 2 of 6")
        .expect("beta active step");
    let beta_pending = cells
        .find("· Saving install record · 3 of 6")
        .expect("beta pending step");
    assert!(alpha < alpha_last, "{cells}");
    assert!(alpha_last < beta, "{cells}");
    assert!(beta < beta_active, "{cells}");
    assert!(beta_active < beta_pending, "{cells}");
    assert_eq!(
        cells
            .matches("✓ Checking the selected tools · 1 of 6")
            .count(),
        2,
        "{cells}"
    );
    assert!(
        cells.contains("✓ Checking package managers · 2 of 6")
            && cells.contains("✓ Installing package · 10-minute limit · 4 of 6"),
        "{cells}"
    );
}

#[test]
fn message_result_keeps_full_log_with_done_and_failed_symbols() {
    for complete in [true, false] {
        let mut app = App::new(false);
        let mut activity = Activity::for_task(&Task::Refresh, &app);
        activity.operation = "Run environment";
        let transaction = "f".repeat(64);
        let events = [
            Event {
                transaction_id: transaction.clone(),
                boundary: Boundary::Checkpoint,
                sequence: 0,
                action: "Recording change intent",
                subject: None,
                progress: Some(StepProgress {
                    position: 1,
                    total: 2,
                }),
            },
            Event {
                transaction_id: transaction,
                boundary: Boundary::Mutation,
                sequence: 1,
                action: "Applying change",
                subject: None,
                progress: Some(StepProgress {
                    position: 2,
                    total: 2,
                }),
            },
        ];
        for event in &events {
            activity.record(LogEntry::from_event(event));
        }
        app.activity = Some(activity);
        app.start(true);
        let run: dort_core::environment::Run = serde_json::from_value(serde_json::json!({
            "id": "run-id",
            "input": "stamp",
            "steps": [{
                "item": {"kind": "tool", "id": "demo"},
                "approved": "approved",
                "progress": if complete {
                    serde_json::json!({"state": "confirmed", "proof": "proof"})
                } else {
                    serde_json::json!({"state": "uncertain", "check": "check"})
                },
            }],
            "problem": if complete { serde_json::Value::Null } else { serde_json::json!("Install failed") },
        }))
        .unwrap();
        assert!(app.complete(Ok(Output::EnvironmentRun(run))).is_none());
        assert_eq!(app.result.activity_failed, !complete);
        let screen = render(&app, 100, 40);
        assert!(
            screen.contains(if complete {
                "Results"
            } else {
                "Dort / Environment run"
            }),
            "{screen}"
        );
        let demo_row = screen.lines().nth(row_of(&screen, "demo")).unwrap();
        assert!(
            demo_row.contains(if complete { "Confirmed" } else { "Uncertain" }),
            "{screen}"
        );
        assert!(screen.contains("Actions"), "{screen}");
        assert!(
            screen.contains("✓ Recording change intent · 1 of 2"),
            "{screen}"
        );
        if complete {
            assert!(screen.contains("✓ Applying change · 2 of 2"), "{screen}");
            assert!(!screen.contains("× Applying change"), "{screen}");
        } else {
            assert!(screen.contains("× Applying change · 2 of 2"), "{screen}");
            assert!(!screen.contains("✓ Applying change"), "{screen}");
        }
    }
}

#[test]
fn failed_environment_result_shows_problem_before_actions_and_rows() {
    let mut app = App::new(false);
    let mut activity = Activity::for_task(&Task::Refresh, &app);
    activity.operation = "Run environment";
    for index in 0..8 {
        activity.record(LogEntry::from_work(&format!("Checking item {index}"), None));
    }
    app.activity = Some(activity);
    app.start(true);
    let steps: Vec<_> = (0..30)
        .map(|n| {
            serde_json::json!({
                "item": {"kind": "file", "id": format!("file-{n}")},
                "approved": "approved",
                "progress": {"state": "confirmed", "proof": "proof"},
            })
        })
        .collect();
    let run: dort_core::environment::Run = serde_json::from_value(serde_json::json!({
        "id": "run-id",
        "input": "stamp",
        "steps": steps,
        "problem": "Install result is uncertain.",
    }))
    .unwrap();
    assert!(app.complete(Ok(Output::EnvironmentRun(run))).is_none());
    let screen = render(&app, 100, 80);
    assert_eq!(
        screen.matches("Install result is uncertain.").count(),
        1,
        "{screen}"
    );
    let problem = row_of(&screen, "Install result is uncertain.");
    let actions = row_of(&screen, "Actions");
    let first_row = row_of(&screen, "file-0");
    assert!(problem < actions, "{screen}");
    assert!(problem < first_row, "{screen}");
}

#[test]
fn message_result_without_activity_clears_stale_log() {
    let mut app = App::new(false);
    let mut activity = Activity::for_task(&Task::Refresh, &app);
    let event = Event {
        transaction_id: "1".repeat(64),
        boundary: Boundary::Checkpoint,
        sequence: 0,
        action: "Recording change intent",
        subject: None,
        progress: Some(StepProgress {
            position: 1,
            total: 2,
        }),
    };
    activity.record(LogEntry::from_event(&event));
    app.result.activity = Some(activity);
    app.result.activity_failed = true;
    assert!(app.complete(Ok(Output::EnvironmentRecord(None))).is_none());
    assert!(app.result.activity.is_none() && !app.result.activity_failed);
    let screen = render(&app, 100, 40);
    assert!(
        screen.contains("No environment run for this repository."),
        "{screen}"
    );
    assert!(!screen.contains("Actions"), "{screen}");
}

#[test]
fn tools_install_results_keeps_full_log_with_state_symbols() {
    for succeeded in [true, false] {
        let mut app = App::new(false);
        app.tab = Tab::Tools;
        let mut activity = Activity::for_task(&Task::Refresh, &app);
        activity.operation = "Install missing tools";
        let transaction = "a".repeat(64);
        let events = [
            Event {
                transaction_id: transaction.clone(),
                boundary: Boundary::Checkpoint,
                sequence: 0,
                action: "Installing package",
                subject: None,
                progress: Some(StepProgress {
                    position: 1,
                    total: 2,
                }),
            },
            Event {
                transaction_id: transaction,
                boundary: Boundary::Mutation,
                sequence: 1,
                action: "Saving result",
                subject: None,
                progress: Some(StepProgress {
                    position: 2,
                    total: 2,
                }),
            },
        ];
        for event in &events {
            activity.record(LogEntry::from_event(event));
        }
        app.activity = Some(activity);
        app.start(true);
        let installed = crate::services::declared_tools::Installed {
            results: if succeeded {
                vec![]
            } else {
                vec![crate::services::declared_tools::InstallResult {
                    tool: "a".into(),
                    report: None,
                    error: Some("Install failed".into()),
                    process_executed: true,
                }]
            },
            not_started: vec![],
        };
        assert!(
            app.complete(Ok(Output::ToolsMissingInstalled(installed)))
                .is_none()
        );
        let screen = render(&app, 100, 40);
        assert!(screen.contains("Install missing tools"), "{screen}");
        assert!(screen.contains("Enter Done"), "{screen}");
        assert!(
            screen.contains(if succeeded {
                "Reviewed installations finished."
            } else {
                "Stopped. Earlier installs may remain. No rollback."
            }),
            "{screen}"
        );
        if succeeded {
            assert!(screen.contains("Finished"), "{screen}");
            assert!(!screen.contains("Finished with a problem"), "{screen}");
        } else {
            assert!(screen.contains("Finished with a problem"), "{screen}");
            assert!(
                screen.contains("Problem") && screen.contains("Install failed"),
                "{screen}"
            );
        }
        assert!(screen.contains(&"█".repeat(40)), "{screen}");
        assert!(screen.contains("Step 2 of 2"), "{screen}");
        assert!(!screen.contains('░'), "{screen}");
        assert!(screen.contains("Actions"), "{screen}");
        assert!(screen.contains("✓ Installing package · 1 of 2"), "{screen}");
        let buffer = super::design_tests::buffer(&app, 100, 40);
        super::design_tests::assert_style(
            &buffer,
            if succeeded {
                "Reviewed installations finished."
            } else {
                "Stopped. Earlier installs may remain. No rollback."
            },
            QUIET,
            Modifier::empty(),
        );
        if succeeded {
            assert!(screen.contains("✓ Saving result · 2 of 2"), "{screen}");
        } else {
            assert!(screen.contains("× Saving result · 2 of 2"), "{screen}");
        }
        let actions = screen.find("Actions").unwrap();
        let final_line = screen
            .find("Check installed again before another install.")
            .unwrap();
        assert!(actions < final_line, "{screen}");
        assert!(key(&mut app, KeyCode::Enter).is_none());
        assert!(!app.result.visible);
        assert!(app.tools_view.declared.installed.is_some());
        assert!(app.tools_view.declared.stale);
    }
}

#[test]
fn install_result_details_render_metadata_styles_below_actions() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    app.tab = Tab::Tools;
    let mut activity = Activity::for_task(&Task::Refresh, &app);
    activity.operation = "Install missing tools";
    activity.scope = vec![("Manifest", "/synthetic/dort.toml".into())];
    activity.record(LogEntry::from_work(
        "Installing package",
        Some(StepProgress {
            position: 1,
            total: 2,
        }),
    ));
    activity.record(LogEntry::from_work(
        "Saving result",
        Some(StepProgress {
            position: 2,
            total: 2,
        }),
    ));
    app.activity = Some(activity);
    app.start(true);
    let busy = render(&app, 100, 40);
    let busy_bar = row_of(&busy, "█");
    let busy_manifest = row_of(&busy, "Manifest");
    let busy_actions = row_of(&busy, "Actions");
    let scope: dort_core::tools::install::Scope = serde_json::from_value(serde_json::json!({
        "platform": "linux",
        "architecture": "x86_64",
        "repository": "/synthetic/repo",
        "repository_id": "repo",
        "profiles": ["base"],
        "tool": "fd",
        "package": "fd",
        "version": "1.0",
        "executable": "/synthetic/bin/brew",
        "home": "/synthetic/home",
        "search_dirs": [],
        "tool_search_dirs": [],
        "bound_tools": ["fd"],
    }))
    .unwrap();
    let installed = crate::services::declared_tools::Installed {
        results: vec![crate::services::declared_tools::InstallResult {
            tool: "fd".into(),
            process_executed: true,
            report: Some(dort_core::tools::install::Report {
                scope,
                attempt_id: Some("record-id".into()),
                no_op: false,
                outcome: Some(dort_core::tools::install::Outcome {
                    process: dort_core::tools::install::ProcessOutcome::Success,
                    package: dort_core::tools::install::PackageState::ExactPresent,
                    binary: None,
                }),
                observed_versions: vec![],
                possible_partial_effects: false,
                readiness_verified: false,
            }),
            error: None,
        }],
        not_started: vec!["jq".into()],
    };
    assert!(
        app.complete(Ok(Output::ToolsMissingInstalled(installed)))
            .is_none()
    );
    let finished = render(&app, 100, 40);
    assert_eq!(row_of(&finished, "█"), busy_bar, "{finished}");
    assert_eq!(row_of(&finished, "Manifest"), busy_manifest, "{finished}");
    assert_eq!(row_of(&finished, "Actions"), busy_actions, "{finished}");
    let actions = row_of(&finished, "Actions");
    let tool = row_of(&finished, "Tool");
    assert!(actions < tool, "{finished}");
    assert!(tool < row_of(&finished, "Outcome"), "{finished}");
    assert!(row_of(&finished, "Package") > tool, "{finished}");
    assert!(row_of(&finished, "Record") > tool, "{finished}");
    assert!(row_of(&finished, "Not started") > tool, "{finished}");
    assert!(
        row_of(&finished, "Check installed again before another install.")
            > row_of(&finished, "Not started"),
        "{finished}"
    );
    assert!(!finished.contains("Tool: fd"), "{finished}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Tool", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "fd", INK, Modifier::empty());
    super::design_tests::assert_style(&buffer, "Outcome", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "Exact package reported", INK, Modifier::empty());
    super::design_tests::assert_style(&buffer, "Package", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "Record", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "record-id", INK, Modifier::empty());
    super::design_tests::assert_style(&buffer, "Not started", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "jq", INK, Modifier::empty());
    super::design_tests::assert_style(
        &buffer,
        "Stopped. Earlier installs may remain. No rollback.",
        QUIET,
        Modifier::empty(),
    );
    super::design_tests::assert_style(
        &buffer,
        "Check installed again before another install.",
        QUIET,
        Modifier::empty(),
    );
}

#[test]
fn manifest_check_lands_on_the_report_without_a_receipt() {
    use crate::services::{CheckReport, ProfileChoices};
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    assert!(
        app.complete(Ok(Output::Checked {
            report: Box::new(CheckReport {
                manifest: "/synthetic/dort.toml".into(),
                schema: 1,
                active_profiles: ["base".into()].into(),
                selected_tools: 1,
                selected_files: 0,
                tool_dependency_order: vec!["a".into()],
                unsupported_capabilities: vec![],
                filesystem_and_tools_inspected: true,
                repository_files: None,
                choices: ProfileChoices {
                    known: Default::default(),
                    defaults: vec![],
                    platform: vec![],
                    local: vec![],
                    mandatory: ["base".into()].into(),
                },
            }),
            standalone: false,
        }))
        .is_none()
    );
    assert!(!app.result.visible && app.result.receipt.is_none());
    assert!(app.tab == Tab::Checks && app.check.is_some());
    let report = render(&app, 100, 40);
    assert!(report.contains("Declarations are valid"), "{report}");
    assert!(!report.contains("Declared tools"), "{report}");
    assert!(!report.contains("Choose Done"), "{report}");
}

#[test]
fn receipt_details_render_after_actions_and_operation_id_without_shifting_top_rows() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    let activity = Activity {
        operation: "Update file mappings",
        scope: vec![("Repository", "/synthetic/repo".into())],
        log: vec![
            LogEntry::from_work("Checking operation history", None),
            LogEntry::from_work("Saving dort.toml", None),
        ],
        provider_inspection: false,
    };
    app.activity = Some(activity.clone());
    app.start(true);
    let busy = render(&app, 100, 40);
    let busy_bar = row_of(&busy, "█");
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    let transaction = "6".repeat(64);
    app.result.receipt = Some(Receipt {
        operation: "Update file mappings",
        transaction_id: Some(transaction.clone()),
        activity: Some(activity),
        failed: false,
        details: Some(vec![
            ResultDetail::Note("Detail one".into()),
            ResultDetail::Field {
                label: "Detail".into(),
                value: "\u{1b}[31mtwo".into(),
            },
        ]),
    });
    app.result.visible = true;
    let finished = render(&app, 100, 40);
    assert!(finished.contains("Finished"), "{finished}");
    assert_eq!(row_of(&finished, "█"), busy_bar, "{finished}");
    assert_eq!(
        row_of(&finished, "Repository"),
        busy_repository,
        "{finished}"
    );
    assert_eq!(row_of(&finished, "Actions"), busy_actions, "{finished}");
    let actions = row_of(&finished, "Actions");
    let operation = row_of(&finished, "Operation ID");
    let details = row_of(&finished, "Detail one");
    assert!(operation > actions, "{finished}");
    assert!(details > operation, "{finished}");
    assert!(finished.contains("\\u{1b}[31mtwo"), "{finished}");
    assert!(!finished.contains('\u{1b}'), "{finished}");
    assert!(finished.contains(&transaction), "{finished}");
}

#[test]
fn completed_receipt_keeps_full_log_with_done_symbols() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    let transaction = "d".repeat(64);
    for (sequence, action) in ["Recording change intent", "Applying change"]
        .into_iter()
        .enumerate()
    {
        let event = Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Checkpoint,
            sequence,
            action,
            subject: None,
            progress: Some(StepProgress {
                position: sequence + 1,
                total: 2,
            }),
        };
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(&event));
    }
    app.complete(Ok(Output::Completed(Completion {
        update: crate::tui::actions::Update::Reload,
        operation: "File operation",
        transaction_id: Some(transaction.clone()),
        repository: None,
    })));
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Operation ID") && screen.contains(&transaction));
    assert!(
        screen.contains("✓ Recording change intent · 1 of 2"),
        "{screen}"
    );
    assert!(screen.contains("✓ Applying change · 2 of 2"), "{screen}");
    assert!(!screen.contains("▸ Applying change"), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    let check = buffer
        .content
        .iter()
        .find(|cell| cell.symbol() == "✓")
        .expect("done check symbol");
    assert_eq!(check.fg, SUCCESS);
    assert_eq!(check.modifier, Modifier::empty());
}

#[test]
fn finished_receipt_keeps_progress_band_and_top_rows_stable() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    begin(&mut app, &Task::Refresh, true);
    let transaction = "9".repeat(64);
    for (action, sequence) in [("Recording change intent", 0), ("Applying change", 1)] {
        let event = Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Mutation,
            sequence,
            action,
            subject: None,
            progress: Some(StepProgress {
                position: sequence + 1,
                total: 2,
            }),
        };
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(&event));
    }
    let busy = render(&app, 100, 40);
    assert!(busy.contains("In progress"), "{busy}");
    assert!(busy.contains("Step 2 of 2"), "{busy}");
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    let busy_operation = row_of(&busy, "Operation ID");
    assert!(busy_operation > busy_actions, "{busy}");
    app.complete(Ok(Output::Completed(Completion {
        update: crate::tui::actions::Update::Reload,
        operation: "File operation",
        transaction_id: Some(transaction),
        repository: None,
    })));
    let finished = render(&app, 100, 40);
    assert!(finished.contains("Finished"), "{finished}");
    assert!(!finished.contains("Finished with a problem"), "{finished}");
    assert!(finished.contains("Step 2 of 2"), "{finished}");
    assert!(finished.contains(&"█".repeat(40)), "{finished}");
    assert_eq!(row_of(&finished, "Repository"), busy_repository);
    assert_eq!(row_of(&finished, "Actions"), busy_actions);
    assert_eq!(row_of(&finished, "Operation ID"), busy_operation);
}
#[test]
fn receipt_transaction_id_lands_below_actions_without_shifting_scope_or_band() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    app.activity = Some(Activity {
        operation: "Update file mappings",
        scope: vec![
            ("Repository", "/synthetic/repo".into()),
            ("Mapping ID", "editor-config".into()),
        ],
        log: vec![
            LogEntry::from_work("Checking operation history", None),
            LogEntry::from_work("Saving dort.toml", None),
            LogEntry::from_work("Checking saved backups", None),
        ],
        provider_inspection: false,
    });
    app.start(true);
    let busy = render(&app, 100, 40);
    assert!(busy.contains("In progress"), "{busy}");
    assert!(busy.contains("Checking operation history"), "{busy}");
    assert!(!busy.contains("Operation ID"), "{busy}");
    let busy_bar = row_of(&busy, "█");
    let busy_repository = row_of(&busy, "Repository");
    let busy_mapping = row_of(&busy, "Mapping ID");
    let busy_actions = row_of(&busy, "Actions");
    let busy_last_action = row_of(&busy, "Checking saved backups");
    assert_eq!(busy_repository, busy_bar + 2, "{busy}");
    assert_eq!(busy_mapping, busy_repository + 1, "{busy}");
    let transaction = "6".repeat(64);
    app.complete(Ok(Output::Completed(Completion {
        update: crate::tui::actions::Update::Reload,
        operation: "Update file mappings",
        transaction_id: Some(transaction.clone()),
        repository: None,
    })));
    let finished = render(&app, 100, 40);
    assert!(finished.contains("Finished"), "{finished}");
    assert_eq!(row_of(&finished, "█"), busy_bar, "{finished}");
    assert_eq!(
        row_of(&finished, "Repository"),
        busy_repository,
        "{finished}"
    );
    assert_eq!(row_of(&finished, "Mapping ID"), busy_mapping, "{finished}");
    assert_eq!(row_of(&finished, "Actions"), busy_actions, "{finished}");
    assert_eq!(
        row_of(&finished, "Checking saved backups"),
        busy_last_action,
        "{finished}"
    );
    assert_eq!(row_of(&finished, "Operation ID"), busy_last_action + 1);
    assert!(row_of(&finished, "Operation ID") > busy_actions);
    assert!(finished.contains(&transaction), "{finished}");
}

#[test]
fn finished_receipt_without_step_count_keeps_one_bar_line_and_reserved_band_row() {
    for progress in [
        None,
        Some(StepProgress {
            position: 1,
            total: 1,
        }),
    ] {
        let mut app = App::new(false);
        app.repository = Some("/synthetic/repo".into());
        begin(&mut app, &Task::Refresh, true);
        let transaction = "8".repeat(64);
        let event = Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Checkpoint,
            sequence: 0,
            action: "Loading repository data",
            subject: None,
            progress,
        };
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(&event));
        let busy = render(&app, 100, 40);
        assert_eq!(bar_line_count(&busy), 1, "{busy}");
        assert!(!busy.contains("Step 1"), "{busy}");
        assert!(!busy.contains("1 of 1"), "{busy}");
        let busy_bar = row_of(&busy, "█");
        assert!(
            !busy
                .lines()
                .nth(busy_bar + 1)
                .unwrap()
                .chars()
                .any(char::is_alphanumeric),
            "{busy}"
        );
        let busy_repository = row_of(&busy, "Repository");
        let busy_actions = row_of(&busy, "Actions");
        let busy_operation = row_of(&busy, "Operation ID");
        assert_eq!(busy_repository, busy_bar + 2, "{busy}");
        assert!(busy_operation > busy_actions, "{busy}");
        app.complete(Ok(Output::Completed(Completion {
            update: crate::tui::actions::Update::Reload,
            operation: "File operation",
            transaction_id: Some(transaction),
            repository: None,
        })));
        let finished = render(&app, 100, 40);
        assert_eq!(bar_line_count(&finished), 1, "{finished}");
        assert!(finished.contains(&"█".repeat(40)), "{finished}");
        assert!(!finished.contains('░'), "{finished}");
        assert!(!finished.contains("Step 1"), "{finished}");
        assert!(!finished.contains("1 of 1"), "{finished}");
        let finished_bar = row_of(&finished, "█");
        assert!(
            !finished
                .lines()
                .nth(finished_bar + 1)
                .unwrap()
                .chars()
                .any(char::is_alphanumeric),
            "{finished}"
        );
        assert_eq!(finished_bar, busy_bar, "{finished}");
        assert_eq!(row_of(&finished, "Repository"), busy_repository);
        assert_eq!(row_of(&finished, "Actions"), busy_actions);
        assert_eq!(row_of(&finished, "Operation ID"), busy_operation);
        assert!(row_of(&finished, "Operation ID") > busy_actions);
    }
}

#[test]
fn failed_receipt_renders_progress_band_and_failed_actions_without_shifting_metadata() {
    let mut busy_app = App::new(false);
    busy_app.repository = Some("/synthetic/repo".into());
    begin(&mut busy_app, &Task::Refresh, true);
    let transaction = "7".repeat(64);
    for (action, sequence) in [("Recording change intent", 1), ("Applying change", 2)] {
        let event = Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Mutation,
            sequence,
            action,
            subject: None,
            progress: Some(StepProgress {
                position: 1,
                total: 2,
            }),
        };
        busy_app
            .activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(&event));
    }
    let busy = render(&busy_app, 100, 40);
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    let busy_operation = row_of(&busy, "Operation ID");
    assert!(busy_operation > busy_actions, "{busy}");
    let activity = busy_app.activity.clone();
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    app.result.receipt = Some(Receipt {
        operation: "File operation",
        transaction_id: Some(transaction),
        activity,
        failed: true,
        details: None,
    });
    app.result.visible = true;
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Finished with a problem"), "{screen}");
    assert!(screen.contains("Step 1 of 2"), "{screen}");
    assert!(
        screen.contains(&format!("{}{}", "█".repeat(20), "░".repeat(20))),
        "{screen}"
    );
    assert_eq!(row_of(&screen, "Repository"), busy_repository);
    assert_eq!(row_of(&screen, "Actions"), busy_actions);
    assert_eq!(row_of(&screen, "Operation ID"), busy_operation);
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Applying change", BLOCKER, Modifier::BOLD);
}

#[test]
fn failed_operation_keeps_full_log_with_last_entry_failed() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    let transaction = "e".repeat(64);
    let events = [
        Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Checkpoint,
            sequence: 0,
            action: "Recording change intent",
            subject: None,
            progress: Some(StepProgress {
                position: 1,
                total: 2,
            }),
        },
        Event {
            transaction_id: transaction,
            boundary: Boundary::Mutation,
            sequence: 1,
            action: "Applying change",
            subject: None,
            progress: Some(StepProgress {
                position: 2,
                total: 2,
            }),
        },
    ];
    for event in &events {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_event(event));
    }
    app.complete(Err("lock or guard refusal".into()));
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Refresh repository"), "{screen}");
    assert!(
        screen.contains("Some changes may have been made"),
        "{screen}"
    );
    assert!(screen.contains("Actions"), "{screen}");
    assert!(
        screen.contains("✓ Recording change intent · 1 of 2"),
        "{screen}"
    );
    assert!(screen.contains("× Applying change · 2 of 2"), "{screen}");
    assert!(!screen.contains("▸ Applying change"), "{screen}");
    assert!(row_of(&screen, "Operation ID") > row_of(&screen, "Actions"));
    assert!(
        screen.contains("Open History → 3 Interruptions before trying another write."),
        "{screen}"
    );
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Applying change", BLOCKER, Modifier::BOLD);
}

#[test]
fn environment_step_events_coalesce_checks_and_render_numbered_actions() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    let check = StepEvent::CheckingInstalledTools;
    let tool = StepEvent::Applying {
        item: Item::Tool("ripgrep".into()),
        position: 1,
        total: 2,
    };
    for event in [&check, &tool, &check] {
        app.activity
            .as_mut()
            .unwrap()
            .record(LogEntry::from_step(event));
    }
    let screen = render(&app, 100, 40);
    assert!(screen.contains("▸ Checking installed tools"), "{screen}");
    assert_eq!(
        screen.matches("Checking installed tools").count(),
        1,
        "{screen}"
    );
    assert!(!screen.contains("Step 1 of 2"), "{screen}");
    assert!(
        screen.contains("✓ Install tool ripgrep · 1 of 2"),
        "{screen}"
    );

    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_step(&StepEvent::Applying {
            item: Item::File("editor-config".into()),
            position: 2,
            total: 2,
        }));
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Step 2 of 2"), "{screen}");
    assert!(screen.contains("✓ Checking installed tools"), "{screen}");
    assert!(
        screen.contains("▸ Apply file change editor-config · 2 of 2"),
        "{screen}"
    );
}

#[test]
fn environment_mixed_install_steps_include_the_tool_name() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_step(&StepEvent::Applying {
            item: Item::Tool("neovim".into()),
            position: 1,
            total: 3,
        }));
    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_install(
            "neovim",
            dort_core::tools::install::Event::Installing,
        ));
    let screen = render(&app, 120, 40);
    assert!(
        screen.contains("Installing package neovim · 10-minute limit"),
        "{screen}"
    );
    assert!(
        screen.contains("Checking package details for neovim"),
        "{screen}"
    );
    assert!(
        !screen.contains("Installing package · 10-minute limit")
            && !screen.contains("Checking package details ·"),
        "{screen}"
    );
    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_install(
            "neovim",
            dort_core::tools::install::Event::PostInspection,
        ));
    let screen = render(&app, 120, 40);
    assert!(
        screen.contains("▸ Checking package details for neovim · 5 of 6"),
        "{screen}"
    );
}

#[test]
fn busy_operation_with_empty_log_shows_actions_with_operation_name() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, false);
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Actions"), "{screen}");
    assert!(!screen.contains("Getting ready"), "{screen}");
    let actions = screen.find("Actions").unwrap();
    assert!(screen[actions..].contains("Refresh repository"), "{screen}");
    assert!(
        screen.matches("Refresh repository").count() >= 2,
        "{screen}"
    );
    assert!(screen.contains('█') && screen.contains('░'), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Refresh repository", HEADING, Modifier::BOLD);
}

#[test]
fn host_values_task_reports_its_action_before_reading() {
    let host = dort_core::context::HostContext::new(
        "/synthetic/home".into(),
        None,
        None,
        dort_core::platform::Platform::Linux,
        dort_core::platform::Architecture::X86_64,
    )
    .unwrap();
    let mut work = Vec::new();
    crate::tui::actions::perform_scoped_with_install_progress(
        Task::HostValues,
        &host,
        None,
        &[],
        crate::tui::actions::ProgressObservers {
            event: |_: &dort_core::adoption::Event| Ok(()),
            install: |_: &str, _: dort_core::tools::install::Event| {},
            step: |_: &dort_core::environment::StepEvent| Ok(()),
            work: |label: &str, progress: Option<(usize, usize)>| {
                work.push((label.to_owned(), progress))
            },
        },
    )
    .unwrap();
    assert_eq!(work, vec![("Reading host values".to_owned(), None)]);
}

#[test]
fn finished_or_failed_operation_with_empty_log_shows_no_actions_section() {
    for completed in [true, false] {
        let mut app = App::new(false);
        begin(&mut app, &Task::Refresh, false);
        app.complete(if completed {
            Ok(Output::Completed(Completion {
                update: crate::tui::actions::Update::Reload,
                operation: "File operation",
                transaction_id: None,
                repository: None,
            }))
        } else {
            Err("sanitized failure".into())
        });
        let screen = render(&app, 100, 40);
        if completed {
            assert!(screen.contains("Finished"), "{screen}");
            assert!(!screen.contains("Everything is up to date."), "{screen}");
            assert!(app.status.starts_with("Completed."), "{}", app.status);
            assert!(
                app.result
                    .message_text()
                    .unwrap()
                    .contains("Everything is up to date.")
            );
        }
        assert!(!screen.contains("Actions"), "{screen}");
    }
}

#[test]
fn single_step_work_shows_indeterminate_bar_without_step_count() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    app.activity.as_mut().unwrap().record(LogEntry::from_work(
        "Loading repository data",
        Some(StepProgress {
            position: 1,
            total: 1,
        }),
    ));
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("▸ Loading repository data"), "{screen}");
    assert!(screen.contains('█') && screen.contains('░'), "{screen}");
    assert!(!screen.contains("1 of 1"), "{screen}");
    assert!(!screen.contains("Step 1"), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Loading repository data", HEADING, Modifier::BOLD);
}

#[test]
fn work_entries_render_label_progress_bar_and_states() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    for (label, position) in [("Checking Homebrew", 1), ("Reading npm packages", 2)] {
        app.activity.as_mut().unwrap().record(LogEntry::from_work(
            label,
            Some(StepProgress { position, total: 3 }),
        ));
    }
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Step 2 of 3"), "{screen}");
    assert!(screen.contains("█") && screen.contains("░"), "{screen}");
    assert!(screen.contains("✓ Checking Homebrew · 1 of 3"), "{screen}");
    assert!(
        screen.contains("▸ Reading npm packages · 2 of 3"),
        "{screen}"
    );
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Reading npm packages", HEADING, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "Checking Homebrew", INK, Modifier::empty());
}

#[test]
fn event_label_combines_action_and_subject() {
    let label = |subject: Option<&str>| {
        LogEntry::from_event(&Event {
            transaction_id: "a".repeat(64),
            boundary: Boundary::Checkpoint,
            sequence: 0,
            action: "Create link",
            subject: subject.map(str::to_owned),
            progress: None,
        })
        .label
    };
    assert_eq!(label(Some("~/.tmux.conf")), "Create link ~/.tmux.conf");
    assert_eq!(label(Some("")), "Create link");
    assert_eq!(label(None), "Create link");
}

#[test]
fn message_result_escapes_details_below_actions_and_marks_last_action_failed() {
    for failed in [false, true] {
        let mut app = App::new(false);
        app.status = if failed {
            "Finished with a problem"
        } else {
            "Finished"
        }
        .into();
        let mut activity = Activity {
            operation: "Close record",
            scope: vec![],
            log: vec![],
            provider_inspection: false,
        };
        activity.record(LogEntry::from_work("Checking package manager", None));
        activity.record(LogEntry::from_work("Saving record", None));
        app.result
            .set_message("First line\nSecond \u{1b}[31m".to_owned());
        app.result.activity = Some(activity);
        app.result.activity_failed = failed;
        app.result.visible = true;
        let screen = render(&app, 100, 40);
        assert!(screen.contains("Actions"), "{screen}");
        assert!(
            screen.contains("First line") && screen.contains("Second \\u{1b}[31m"),
            "{screen}"
        );
        assert!(!screen.contains('\u{1b}'), "{screen}");
        assert!(screen.contains("✓ Checking package manager"), "{screen}");
        assert!(screen.contains("Enter Done"), "{screen}");
        assert!(row_of(&screen, "First line") > row_of(&screen, "Actions"));
        if failed {
            assert!(screen.contains("Finished with a problem"), "{screen}");
            assert!(screen.contains("× Saving record"), "{screen}");
        } else {
            assert!(screen.contains("Finished"), "{screen}");
            assert!(!screen.contains("Finished with a problem"), "{screen}");
            assert!(screen.contains("✓ Saving record"), "{screen}");
        }
    }
}

#[test]
fn message_result_details_parse_fields_into_metadata_rows_after_actions() {
    let mut app = App::new(false);
    let mut activity = Activity {
        operation: "Run environment",
        scope: vec![],
        log: vec![],
        provider_inspection: false,
    };
    activity.record(LogEntry::from_work("Applying change", None));
    app.result.set_message(
        "Environment completed.\nTool: demo\nStatus: Confirmed\nA plain note line.".into(),
    );
    app.result.activity = Some(activity);
    app.result.activity_failed = false;
    app.result.visible = true;
    let screen = render(&app, 100, 40);
    let actions = row_of(&screen, "Actions");
    let summary = row_of(&screen, "Environment completed.");
    let tool = row_of(&screen, "Tool");
    let status = row_of(&screen, "Status");
    let note = row_of(&screen, "A plain note line.");
    assert!(actions < summary, "{screen}");
    assert!(summary < tool, "{screen}");
    assert!(tool < status, "{screen}");
    assert!(status < note, "{screen}");
    assert!(
        screen.contains("demo") && screen.contains("Confirmed"),
        "{screen}"
    );
    assert!(!screen.contains("Tool: demo"), "{screen}");
    assert!(!screen.contains("Status: Confirmed"), "{screen}");
    let buffer = super::design_tests::buffer(&app, 100, 40);
    super::design_tests::assert_style(&buffer, "Tool", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "demo", INK, Modifier::empty());
    super::design_tests::assert_style(&buffer, "Status", LABEL, Modifier::BOLD);
    super::design_tests::assert_style(&buffer, "Confirmed", INK, Modifier::empty());
    super::design_tests::assert_style(&buffer, "Environment completed.", QUIET, Modifier::empty());
    super::design_tests::assert_style(&buffer, "A plain note line.", QUIET, Modifier::empty());
}

#[test]
fn installed_packages_finish_keeps_progress_scope_and_actions_rows() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    app.tab = Tab::Tools;
    app.tools_view.installed_open = true;
    let mut activity = Activity::for_task(&Task::Refresh, &app);
    activity.operation = "Inspect installed packages";
    activity.record(LogEntry::from_work(
        "Checking package manager queries",
        Some(StepProgress {
            position: 1,
            total: 2,
        }),
    ));
    activity.record(LogEntry::from_work(
        "Reading npm packages",
        Some(StepProgress {
            position: 2,
            total: 2,
        }),
    ));
    app.activity = Some(activity);
    app.start(false);
    let busy = render(&app, 100, 40);
    assert!(busy.contains("In progress"), "{busy}");
    assert!(busy.contains("Step 2 of 2"), "{busy}");
    let busy_step = row_of(&busy, "Step 2 of 2");
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    assert_eq!(busy_repository, busy_step + 1, "{busy}");
    assert!(
        app.complete(Ok(Output::ToolsInstalled(
            crate::services::installed_tools::Current {
                reports: vec![],
                unavailable: vec![],
            }
        )))
        .is_none()
    );
    let finished = render(&app, 100, 40);
    assert!(finished.contains("Finished"), "{finished}");
    assert_eq!(row_of(&finished, "Step 2 of 2"), busy_step);
    assert_eq!(row_of(&finished, "Repository"), busy_repository);
    assert_eq!(row_of(&finished, "Actions"), busy_actions);
    assert_eq!(row_of(&finished, "Repository"), busy_step + 1);
    assert_eq!(app.status.as_str(), "Installed packages read.");
    assert!(!finished.contains("Installed packages read."), "{finished}");
}

#[test]
fn environment_run_message_keeps_progress_metadata_and_actions_rows() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    let mut activity = Activity::for_task(&Task::Refresh, &app);
    activity.operation = "Run environment";
    let transaction = "c".repeat(64);
    for (action, sequence) in [("Recording change intent", 1), ("Applying change", 2)] {
        let event = Event {
            transaction_id: transaction.clone(),
            boundary: Boundary::Mutation,
            sequence,
            action,
            subject: None,
            progress: Some(StepProgress {
                position: sequence,
                total: 2,
            }),
        };
        activity.record(LogEntry::from_event(&event));
    }
    app.activity = Some(activity);
    app.start(true);
    let busy = render(&app, 100, 40);
    assert!(busy.contains("In progress"), "{busy}");
    let busy_banner = busy
        .lines()
        .enumerate()
        .skip(1)
        .find(|(_, row)| row.contains("In progress"))
        .map(|(row, _)| row)
        .unwrap();
    let busy_step = row_of(&busy, "Step 2 of 2");
    let busy_operation = row_of(&busy, "Operation ID");
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    assert!(busy_operation > busy_actions, "{busy}");
    let run: dort_core::environment::Run = serde_json::from_value(serde_json::json!({
        "id": "run-id",
        "input": "stamp",
        "steps": [{
            "item": {"kind": "tool", "id": "demo"},
            "approved": "approved",
            "progress": {"state": "confirmed", "proof": "proof"},
        }],
        "problem": serde_json::Value::Null,
    }))
    .unwrap();
    assert!(app.complete(Ok(Output::EnvironmentRun(run))).is_none());
    let finished = render(&app, 100, 40);
    assert_eq!(row_of(&finished, "Environment completed."), busy_banner);
    assert_eq!(row_of(&finished, "Step 2 of 2"), busy_step);
    assert_eq!(row_of(&finished, "Operation ID"), busy_operation);
    assert_eq!(row_of(&finished, "Repository"), busy_repository);
    assert_eq!(row_of(&finished, "Actions"), busy_actions);
    assert!(row_of(&finished, "demo") > busy_actions);
}

#[test]
fn completed_receipt_without_transaction_keeps_band_to_scope_gap() {
    let mut app = App::new(false);
    app.repository = Some("/synthetic/repo".into());
    begin(&mut app, &Task::Refresh, true);
    for (label, position) in [("Checking files", 1), ("Saving result", 2)] {
        app.activity.as_mut().unwrap().record(LogEntry::from_work(
            label,
            Some(StepProgress { position, total: 2 }),
        ));
    }
    let busy = render(&app, 100, 40);
    let busy_step = row_of(&busy, "Step 2 of 2");
    let busy_repository = row_of(&busy, "Repository");
    let busy_actions = row_of(&busy, "Actions");
    assert!(matches!(
        app.complete(Ok(Output::Completed(Completion {
            update: crate::tui::actions::Update::Reload,
            operation: "File operation",
            transaction_id: None,
            repository: None,
        }))),
        Some(Task::Refresh)
    ));
    let finished = render(&app, 100, 40);
    assert!(finished.contains("Finished"), "{finished}");
    assert!(
        !finished.contains("Everything is up to date."),
        "{finished}"
    );
    assert_eq!(row_of(&finished, "Step 2 of 2"), busy_step);
    assert_eq!(row_of(&finished, "Repository"), busy_repository);
    assert_eq!(row_of(&finished, "Actions"), busy_actions);
    assert_eq!(row_of(&finished, "Repository"), busy_step + 1);
    assert!(app.status.starts_with("Completed."), "{}", app.status);
    assert!(
        app.result
            .message_text()
            .unwrap()
            .contains("Everything is up to date.")
    );
}

#[test]
fn event_with_subject_renders_concrete_path_label() {
    let mut app = App::new(false);
    begin(&mut app, &Task::Refresh, true);
    let event = Event {
        transaction_id: "b".repeat(64),
        boundary: Boundary::Mutation,
        sequence: 0,
        action: "Create link",
        subject: Some("~/.tmux.conf".into()),
        progress: Some(StepProgress {
            position: 1,
            total: 2,
        }),
    };
    app.activity
        .as_mut()
        .unwrap()
        .record(LogEntry::from_event(&event));
    let screen = render(&app, 100, 40);
    assert!(screen.contains("▸ Create link ~/.tmux.conf"), "{screen}");
}
