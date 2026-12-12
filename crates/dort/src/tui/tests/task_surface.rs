//! Actual input/cell tests for metadata-only task feedback; no filesystem access.
use super::{
    actions::{Completion, Data, Output, Task},
    app::{App, Tab},
    task_surfaces::{Activity, Progress},
    tests::render,
};
use crate::tui::appearance::BLOCKER;
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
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
    app.activity.as_mut().unwrap().progress = Some(Progress {
        installation: false,
        transaction_id: "b".repeat(64),
        boundary: "Saving recovery information",
        sequence: 17,
    });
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
    let cells = task_cells(&mut app, false);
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
    assert_done_footer(&screen);
    assert!(key(&mut app, KeyCode::Char('R')).is_none());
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
                "can't verify"
            } else {
                "did not finish"
            }));
            assert_done_footer(&render(&app, width, height));
            assert!(key(&mut app, KeyCode::Enter).is_none());
            assert!(app.error.is_none());
            key(&mut app, KeyCode::Char('r'));
            assert!(app.tab == Tab::Recovery);
        }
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
    let event = dort_core::adoption::Event {
        transaction_id: "0123456789abcdef".repeat(4),
        boundary: dort_core::adoption::Boundary::Mutation,
        sequence: 23,
    };
    let progress = Progress::from_event(&event);
    assert_eq!(progress.transaction_id, event.transaction_id);
    assert_eq!(progress.sequence, 23);
    assert_eq!(progress.boundary, "Making changes");
    let cells = task_cells(&mut app, false);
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
        assert!(pages.contains("Operation ID") || pages.contains("Everything is up to date"));
        key(&mut app, KeyCode::Home);
        assert!(key(&mut app, KeyCode::Tab).is_none() && app.result.visible);
        assert!(super::tests::click_label(&mut app, 48, 14, "Enter Done").is_none());
        assert!(!app.result.visible && app.result.receipt.is_some());
        assert!(render(&app, 48, 14).contains("TARGET"));
    }
}
