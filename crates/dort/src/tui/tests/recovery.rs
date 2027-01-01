use super::{
    actions::{Data, Output, Task},
    app::{App, Tab},
    recovery,
    shell::{Action, Overlay},
    tests::render,
};
use dort_core::journal::{Diagnosis, Phase};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(super) fn row(
    schema: Option<u32>,
    phase: Option<Phase>,
    problem: Option<&str>,
    id: char,
) -> Diagnosis {
    use dort_core::recovery::{Actions, Eligibility, Operation, Summary};
    let repository: std::path::PathBuf = format!("/repository-{id}").into();
    let available = || Eligibility::Available {
        effects: vec!["Restore reviewed path".into()],
    };
    let mut actions = Actions::default();
    let operation = match schema {
        Some(1) => Some(Operation::Files(dort_core::batch::Action::Adopt)),
        Some(2) => Some(Operation::Files(dort_core::batch::Action::Apply)),
        Some(3) => Some(Operation::Setup),
        _ => None,
    };
    if problem.is_none()
        && let Some(phase) = phase
    {
        if schema == Some(3) && !phase.terminal() {
            actions.abandon = available();
            actions.resume = if phase == Phase::Preparing {
                Eligibility::Unavailable("Setup is incomplete. Abandon, then retry.".into())
            } else {
                available()
            };
        } else if matches!(schema, Some(1 | 2)) && phase != Phase::RolledBack {
            actions.undo = available();
        }
    }
    Diagnosis {
        repository_id: id.to_string().repeat(64),
        transaction_id: id.to_string().repeat(64),
        journal_schema: schema,
        phase,
        problem: problem.map(str::to_owned),
        valid_checkpoints: 3,
        summary: operation.map(|operation| Summary {
            updated: None,
            operation,
            targets: vec![repository.clone()],
            repository,
        }),
        actions,
    }
}
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 80, 24)
}
#[test]
fn recovery_action_hints_reject_uncertain_terminal_and_preparing_resume() {
    for (schema, phase, problem, rollback, resume, abandon) in [
        (Some(1), Some(Phase::Completed), None, true, false, false),
        (Some(2), Some(Phase::RollingBack), None, true, false, false),
        (Some(2), Some(Phase::RolledBack), None, false, false, false),
        (Some(3), Some(Phase::Preparing), None, false, false, true),
        (Some(3), Some(Phase::Running), None, false, true, true),
        (Some(3), Some(Phase::Completed), None, false, false, false),
        (Some(3), Some(Phase::RolledBack), None, false, false, false),
        (
            Some(3),
            Some(Phase::Running),
            Some("corrupt tail"),
            false,
            false,
            false,
        ),
        (None, None, None, false, false, false),
        (Some(9), Some(Phase::Running), None, false, false, false),
    ] {
        let diagnosis = row(schema, phase, problem, 'a');
        assert_eq!(recovery::rollback(&diagnosis), rollback);
        assert_eq!(recovery::resume(&diagnosis), resume);
        assert_eq!(recovery::abandon(&diagnosis), abandon);
        let mut app = App::new(false);
        app.tab = Tab::Recovery;
        app.history.page = recovery::Page::History;
        let history = vec![diagnosis];
        app.complete(Ok(Output::Data(Data {
            operation_history: Some(crate::services::history::Snapshot::legacy(&history)),
            history,
            ..Default::default()
        })));
        for (code, eligible) in [('b', rollback), ('s', false), ('x', false)] {
            let visible = app.page_actions().iter().any(|action| {
                matches!(
                    (code, action),
                    ('b', Action::Rollback) | ('s', Action::Resume) | ('x', Action::Abandon)
                )
            });
            assert_eq!(visible, eligible, "page buttons reflect typed eligibility");
            assert_eq!(key(&mut app, KeyCode::Char(code)).is_some(), eligible);
        }
    }
}
#[test]
fn recovery_digits_switch_views_only_outside_the_filter() {
    let mut app = App::new(false);
    key(&mut app, KeyCode::Char('f'));
    for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
        assert!(
            app.key(KeyEvent::new(KeyCode::Char('H'), modifiers), 80, 24)
                .is_none()
        );
        assert!(render(&app, 80, 24).contains("Files / Managed"));
    }
    assert!(matches!(
        key(&mut app, KeyCode::Char('h')),
        Some(Task::OperationHistory)
    ));
    let history = vec![row(Some(2), Some(Phase::Completed), None, 'a')];
    app.complete(Ok(Output::Data(Data {
        operation_history: Some(crate::services::history::Snapshot::legacy(&history)),
        history,
        ..Default::default()
    })));
    let screen = render(&app, 48, 14);
    for label in ["1 History", "2 Backups", "3 Interruptions"] {
        assert!(screen.contains(label), "{screen}");
    }

    key(&mut app, KeyCode::Char('1'));
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("History") && screen.contains("1 event"),
        "{screen}"
    );
    key(&mut app, KeyCode::Char('/'));
    for digit in "123".chars() {
        assert!(key(&mut app, KeyCode::Char(digit)).is_none());
    }
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("1 event") && screen.contains("Search history [123"),
        "{screen}"
    );
    assert!(matches!(
        key(&mut app, KeyCode::Enter),
        Some(Task::SearchHistory(_, None))
    ));
    assert!(app.event_selection().is_none());
    assert!(key(&mut app, KeyCode::Char('v')).is_none());
    assert!(render(&app, 48, 14).contains("Search history [123"));
    assert!(matches!(
        key(&mut app, KeyCode::Char('2')),
        Some(Task::Backups)
    ));
    key(&mut app, KeyCode::Char('/'));
    for digit in "12".chars() {
        assert!(key(&mut app, KeyCode::Char(digit)).is_none());
    }
    assert!(render(&app, 48, 14).contains("Search saved copies [12"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("at least 3 characters"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('3'));
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("History / Interruptions") && screen.contains("0 shown"),
        "{screen}"
    );
    assert!(matches!(
        key(&mut app, KeyCode::Char('2')),
        Some(Task::Backups)
    ));
    assert!(!render(&app, 48, 14).contains("Search saved copies [12"));
}
#[test]
fn recovery_search_preserves_raw_identity_and_never_hides_global_blockers() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::Data(Data {
        history: vec![
            row(Some(2), Some(Phase::Completed), None, 'a'),
            row(Some(3), Some(Phase::Preparing), None, 'b'),
            row(None, None, Some("unsafe\u{1b}[31m tail"), 'c'),
        ],
        ..Default::default()
    })));
    key(&mut app, KeyCode::Char('/'));
    for c in "bbbb".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.selected, 1);
    assert_eq!(app.visible_history_rows(), vec![1]);
    key(&mut app, KeyCode::Esc);
    super::tests::destination(&mut app, super::app::Tab::Overview, 80, 24);
    super::tests::destination(&mut app, super::app::Tab::Recovery, 80, 24);
    assert_eq!(app.selected, 1, "returning selects the first interruption");
    assert!(render(&app, 100, 30).contains("Blocked writes: 2"));
    key(&mut app, KeyCode::Enter);
    let text = render(&app, 140, 45);
    assert!(text.contains(&"b".repeat(64)));
    assert!(text.contains("Setup is incomplete"));
    assert!(key(&mut app, KeyCode::Char('s')).is_none());
    assert!(
        matches!(key(&mut app, KeyCode::Char('x')), Some(Task::Bootstrap(r,t,_)) if r == "b".repeat(64) && t == "b".repeat(64))
    );
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![
            row(Some(3), Some(Phase::Preparing), None, 'b'),
            row(Some(2), Some(Phase::Completed), None, 'a'),
        ],
        error: None,
        generated_recovery: None,
    }));
    assert_eq!(app.selected, 0);
    assert_eq!(
        app.history_selection().unwrap().repository_id,
        "b".repeat(64)
    );
    app.history.search.query = "no match".into();
    assert!(key(&mut app, KeyCode::Char('x')).is_none());
    assert!(render(&app, 80, 24).contains("No operation record"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Delete);
    key(&mut app, KeyCode::Char('/'));
    for c in "q?/".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert!(!app.should_quit());
    assert_eq!(app.history.search.query, "q?/");
}
#[test]
fn compact_long_history_keeps_selected_row_and_global_blockers_visible() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    let mut history: Vec<_> = (0..128)
        .map(|i| {
            let mut diagnosis = row(Some(2), Some(Phase::Completed), None, 'a');
            diagnosis.transaction_id = format!("{i:08x}{}", "a".repeat(56));
            diagnosis.summary.as_mut().unwrap().targets = vec![format!("/target-{i:03}").into()];
            diagnosis
        })
        .collect();
    history.push(row(Some(3), Some(Phase::Preparing), None, 'b'));
    let time = std::time::SystemTime::UNIX_EPOCH;
    for (index, row) in history.iter_mut().enumerate() {
        row.summary.as_mut().unwrap().updated =
            Some(time + std::time::Duration::from_secs((128 - index) as u64));
    }
    app.complete(Ok(Output::Data(Data {
        operation_history: Some(crate::services::history::Snapshot::legacy(&history)),
        history,
        ..Default::default()
    })));
    assert_eq!(app.visible_history_rows(), [128]);
    key(&mut app, KeyCode::Char('1'));
    for _ in 0..120 {
        key(&mut app, KeyCode::Down);
    }
    for (width, height) in [(48, 14), (80, 24), (140, 40), (48, 14)] {
        app.resize(width, height);
        let screen = render(&app, width, height);
        assert!(screen.contains("/target-120"));
        assert_eq!(app.selected, 120);
    }
    let screen = render(&app, 48, 14);
    assert!(screen.contains("129 events") && screen.contains("Blocked writes: 1"));
    assert!(screen.contains("ACTION") && screen.contains("TARGET"));
    assert!(render(&app, 48, 14).contains("Blocked writes: 1"));
    assert!(
        matches!(key(&mut app, KeyCode::Char('b')), Some(Task::Rollback(_, t)) if t.starts_with("00000078"))
    );
}

#[test]
fn unavailable_history_is_not_empty_or_an_actionable_stale_selection() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![],
        error: Some("unreadable state".into()),
        generated_recovery: None,
    }));
    let text = render(&app, 100, 24);
    assert!(text.contains("Could not load Interruptions"));
    assert!(!text.contains("No retained transactions"));
    assert!(key(&mut app, KeyCode::Char('b')).is_none());
    assert!(matches!(key(&mut app, KeyCode::F(5)), Some(Task::History)));
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![row(None, None, Some("unsafe\u{1b}[31m tail"), 'a')],
        error: None,
        generated_recovery: None,
    }));
    key(&mut app, KeyCode::Enter);
    let text = render(&app, 100, 40);
    assert!(text.contains("[Unverified]"), "{text}");
    assert!(
        text.contains("Dort could not verify the saved information"),
        "{text}"
    );
    assert!(text.contains("dort recovery list --json"), "{text}");
    assert!(!text.contains("unsafe"));
    assert!(!text.contains("[31m") && !text.contains('\u{1b}'));
    let mut seen = String::new();
    for _ in 0..20 {
        seen.push_str(&render(&app, 48, 14));
        app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), 48, 14);
    }
    assert!(seen.contains("Repository ID:"));
    assert!(seen.contains("Operation ID:"));
    assert!(seen.contains("Saved steps:"));
}
#[test]
fn preparing_table_enter_inspects_then_the_visible_action_uses_raw_identity() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![row(Some(3), Some(Phase::Preparing), None, 'b')],
        error: None,
        generated_recovery: None,
    }));
    for code in [KeyCode::PageDown, KeyCode::PageUp, KeyCode::Home] {
        assert!(key(&mut app, code).is_none());
        assert!(
            app.history.region == crate::tui::workspace::Region::Queue && app.preview.is_none()
        );
    }
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.history.region == crate::tui::workspace::Region::Details && app.preview.is_none());
    assert!(app.page_actions() == vec![Action::Abandon]);
    key(&mut app, KeyCode::Tab); // no region focus cycle
    assert!(super::tests::has_action(&app, "Abandon"));
    assert!(
        matches!(key(&mut app, KeyCode::Char('x')), Some(Task::Bootstrap(r,t,dort_core::bootstrap::RecoveryAction::Abandon)) if r == "b".repeat(64) && t == "b".repeat(64))
    );
    assert!(app.preview.is_none());
    // Unavailable recovery operations still explain their reason.
    assert!(app.activate(Action::Resume).is_none());
    assert!(app.status.contains("Resume is unavailable"));
}
#[test]
fn error_done_never_repeats_work_and_recovery_stays_reachable() {
    let mut app = App::new(false);
    app.complete(Err("stale preview read".into()));
    assert!(key(&mut app, KeyCode::F(5)).is_none());
    assert!(app.error.is_some());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.error.is_none() && app.preview.is_none());
    app.start(true);
    app.complete(Err("failed after publication".into()));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.error.is_none() && app.write_warning);
    key(&mut app, KeyCode::Char('r'));
    assert!(app.tab == Tab::Recovery && app.preview.is_none());
}
#[test]
fn about_reports_build_version_and_returns_to_prior_focus_and_details() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.details_scroll = 8;
    app.shell.overlay = Some(Overlay::About);
    let mut text = render(&app, 120, 45);
    assert!(text.contains(env!("CARGO_PKG_VERSION")));
    for _ in 0..40 {
        assert!(key(&mut app, KeyCode::PageDown).is_none());
        text.push_str(&render(&app, 120, 45));
    }
    assert!(text.contains("Not supported:"));
    assert!(text.contains("Homebrew/npm"));
    assert!(text.contains("macOS, Linux and WSL"));
    key(&mut app, KeyCode::Esc);
    assert!(app.tab == Tab::Recovery);
    assert_eq!(app.details_scroll, 8);
}

#[test]
fn recovery_split_focus_survives_resize_and_compact_return() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: ('a'..='z')
            .map(|id| row(Some(3), Some(Phase::Preparing), None, id))
            .collect(),
        error: None,
        generated_recovery: None,
    }));
    let press = |app: &mut App, code, size: (u16, u16)| {
        assert!(
            app.key(KeyEvent::new(code, KeyModifiers::NONE), size.0, size.1)
                .is_none()
        );
    };
    for width in [89, 90, 99, 100, 106, 107, 110] {
        let screen = render(&app, width, 18);
        assert_eq!(
            screen.contains("Operation details"),
            width >= 90,
            "{screen}"
        );
        assert_eq!(screen.matches("[Active]").count(), 1, "{screen}");
        assert!(screen.contains("Operations [Active]"), "{screen}");
    }
    let wide = (100, 18);
    let narrow = (78, 18);
    render(&app, wide.0, wide.1);
    press(&mut app, KeyCode::Char('/'), wide);
    for c in "preparing".chars() {
        press(&mut app, KeyCode::Char(c), wide);
    }
    press(&mut app, KeyCode::Enter, wide);
    press(&mut app, KeyCode::PageDown, wide);
    let before = render(&app, wide.0, wide.1);
    let selected = app.selected;
    assert!(before.contains("› Set up"));
    press(&mut app, KeyCode::Tab, wide);
    press(&mut app, KeyCode::Down, wide);
    press(&mut app, KeyCode::Char('y'), wide);
    let details = render(&app, wide.0, wide.1);
    assert_eq!(details.matches("[Active]").count(), 1, "{details}");
    assert!(details.contains("Operation details [Active]"));
    assert_eq!(app.selected, selected);
    let compact = render(&app, narrow.0, narrow.1);
    assert!(
        compact.contains("Operation details [Active]") && !compact.contains("Operations [Active]")
    );
    press(&mut app, KeyCode::Esc, narrow);
    let queue = render(&app, narrow.0, narrow.1);
    assert!(queue.contains("Operations [Active]") && app.selected == selected);
    assert!(queue.contains("preparing") && !queue.contains("Operation details"));
    press(&mut app, KeyCode::Enter, narrow);
    assert!(render(&app, narrow.0, narrow.1).contains("Operation details [Active]"));
    let grown = render(&app, 110, 18);
    assert!(grown.contains("Operation details [Active]") && app.selected == selected);
}

#[test]
fn write_warning_clears_only_after_recovery_acknowledgement() {
    let mut app = App::new(false);
    app.start(true);
    app.complete(Err("failed after publication".into()));
    assert!(app.write_warning);
    assert!(render(&app, 80, 24).contains("Earlier write failed: Possible partial effects"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.write_warning);
    app.tab = Tab::Recovery;
    app.history.page = recovery::Page::Interruptions;
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Earlier write failed: Possible partial effects"),
        "{screen}"
    );
    assert!(screen.contains("Dismiss warning"), "{screen}");
    assert!(super::tests::click_label(&mut app, 140, 40, "Dismiss warning").is_none());
    assert!(!app.write_warning);
    for tab in [
        Tab::Overview,
        Tab::Files,
        Tab::Recovery,
        Tab::Checks,
        Tab::Git,
        Tab::Tools,
    ] {
        app.tab = tab;
        let screen = render(&app, 140, 40);
        assert!(!screen.contains("Earlier write failed:"), "{screen}");
    }
}

#[test]
fn keep_current_files_uses_l_without_conflicting_with_scripts() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    let mut record = row(Some(2), Some(Phase::Running), None, 'b');
    record.actions.resolve = dort_core::recovery::Eligibility::Available {
        effects: vec!["Keep reviewed files".into()],
    };
    app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![record],
        error: None,
        generated_recovery: None,
    }));
    render(&app, 140, 40);
    let actions = super::workbench::actions(&app);
    assert!(
        actions
            .iter()
            .any(|action| action.label == "Keep current files" && action.key == "l")
    );
    assert!(
        matches!(key(&mut app, KeyCode::Char('l')), Some(Task::Resolve(r, t)) if r == "b".repeat(64) && t == "b".repeat(64))
    );
}

#[test]
fn compact_sections_menu_reaches_every_destination_by_key_and_click() {
    use crate::tui::{navigation, tests::click_label};
    for (width, height) in [(48, 14), (80, 24)] {
        for group in navigation::SECTION_ORDER {
            let Some(tab) = navigation::section_tab(group) else {
                continue;
            };
            let (label, shortcut) = navigation::section_hint(tab);
            let mut app = App::new(false);
            let screen = render(&app, width, height);
            assert!(screen.contains("F8 Sections"), "{screen}");
            app.key(
                KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE),
                width,
                height,
            );
            assert_eq!(app.more.as_ref().unwrap().items.len(), 7);
            app.key(
                KeyEvent::new(
                    KeyCode::Char(shortcut.chars().next().unwrap()),
                    KeyModifiers::NONE,
                ),
                width,
                height,
            );
            assert!(app.tab == tab && app.more.is_none(), "shortcut {shortcut}");

            let mut app = App::new(false);
            click_label(&mut app, width, height, "F8 Sections");
            assert_eq!(app.more.as_ref().unwrap().items.len(), 7);
            let index = app
                .more
                .as_ref()
                .unwrap()
                .items
                .iter()
                .position(|item| item.action.label == label)
                .unwrap();
            // Page through the bounded menu to ensure the desired row is visible.
            for _ in 0..index {
                app.key(
                    KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                    width,
                    height,
                );
            }
            render(&app, width, height);
            let (column, row) = (0..height)
                .flat_map(|row| (0..width).map(move |column| (column, row)))
                .find(|&(column, row)| {
                    matches!(
                        app.hits.target(column,row),
                        Some(crate::tui::input::Target::MoreRow(found)) if found==index
                    )
                })
                .expect("menu row hit");
            use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
            app.mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                },
                width,
                height,
            );
            app.key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                width,
                height,
            );
            assert!(app.tab == tab && app.more.is_none(), "click {label}");
        }
    }
}

#[test]
fn recovery_archives_review_with_lowercase_keys_only() {
    use dort_core::generated::ArchiveKind;
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.history.page = recovery::Page::Interruptions;
    app.complete(Ok(Output::Data(Data {
        generated_recovery: Some(Err("unreadable".into())),
        conversion_recovery: Some(Err("unreadable".into())),
        ..Default::default()
    })));
    for (letter, kind) in [('a', ArchiveKind::Update), ('n', ArchiveKind::Conversion)] {
        render(&app, 140, 40);
        assert!(
            matches!(key(&mut app,KeyCode::Char(letter)),Some(Task::ReviewGeneratedArchive(found)) if found==kind)
        );
    }
    for letter in ['U', 'C'] {
        assert!(key(&mut app, KeyCode::Char(letter)).is_none());
    }
}

#[test]
fn history_details_keep_shared_local_destinations_available() {
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let mut app = App::new(false);
        app.tab = Tab::Recovery;
        app.history.page = super::recovery::Page::History;
        app.history.region = super::workspace::Region::Details;
        let screen = render(&app, width, height);
        assert!(screen.contains("2 Backups"), "{screen}");
        let task = app.key(
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
            width,
            height,
        );
        assert!(matches!(task, Some(Task::Backups)));
        assert!(app.history.page == super::recovery::Page::Backups);
    }
}

#[test]
fn active_history_filter_blocks_mouse_destination_without_losing_text() {
    let mut app = App::new(false);
    app.tab = Tab::Recovery;
    app.history.page = super::recovery::Page::History;
    app.history.search.editing = true;
    app.history.search.query = "not-present".into();
    render(&app, 80, 24);
    let task = super::tests::click_label(&mut app, 80, 24, "3 Interruptions");
    assert!(task.is_none());
    assert!(app.history.page == super::recovery::Page::History);
    assert_eq!(app.history.search.query, "not-present");
    assert!(app.history.search.editing);
}
