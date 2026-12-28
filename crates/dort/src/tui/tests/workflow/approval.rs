use super::*;

#[test]
fn review_wraps_printable_unicode_and_returns_to_top_on_home() {
    let fixture = Fixture::new(false);
    let mut app = App::new(true);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    app.preview.as_mut().unwrap().text = format!("{}\n{}\nEND", "é".repeat(20), "row\n".repeat(30));
    let draw = |app: &App| crate::tui::tests::render(app, 48, 14);
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14);
    let start = draw(&app);
    assert!(
        start.matches('é').count() > 8 && !start.contains("END"),
        "{start}"
    );
    press(&mut app, KeyCode::End);
    assert!(draw(&app).contains("END"));
    app.resize(140, 60);
    let wide = crate::tui::tests::render(&app, 140, 60);
    assert!(wide.contains('é') && wide.contains("END"));
    press(&mut app, KeyCode::Home);
    assert!(draw(&app).contains('é'));
    assert!(!draw(&app).contains("END"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(!fixture.host.state_dir.exists());
    assert!(!fixture.host.config_dir.exists());
}

#[test]
fn structured_review_keeps_scope_and_shows_the_full_effects_report() {
    let fixture = Fixture::new(false);
    let mut manifest = fs::read_to_string(fixture.root.join("dort.toml")).unwrap();
    manifest
        .push_str("\n[[files]]\nid='second'\nsource='second'\ntarget='~/.second'\nmode='link'\n");
    fs::write(fixture.root.join("dort.toml"), manifest).unwrap();
    fs::write(fixture.root.join("second"), "ordinary settings\n").unwrap();
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let snapshot = |app: &App| {
        let actions::Pending::Files(plan) = &app.preview.as_ref().unwrap().pending else {
            panic!("expected file preview")
        };
        serde_json::to_value(plan).unwrap()
    };
    let original = snapshot(&app);
    let screen = crate::tui::tests::render(&app, 48, 14);
    assert!(screen.starts_with("Dort / Apply file links"), "{screen}");
    assert!(
        screen.contains("Files to change: 2") && !screen.contains("y Confirm"),
        "{screen}"
    );
    assert_eq!(snapshot(&app), original);
    let stage = crate::tui::components::reader::ReviewStage::Changes;
    assert!(!app.hits.review_tail_drawn(stage));
    key(&mut app, KeyCode::End);
    let tail = crate::tui::tests::render(&app, 140, 40);
    assert!(
        tail.contains("second") && tail.contains("Permissions: 0700"),
        "{tail}"
    );
    assert!(tail.contains("y Confirm"), "{tail}");
    assert!(app.hits.review_tail_drawn(stage));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
    assert!(
        !fixture.host.home.join(".editor").exists() && !fixture.host.home.join(".second").exists()
    );
}

#[test]
fn previews_cancellation_and_dry_run_never_create_state() {
    let fixture = Fixture::new(false);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.preview.is_none());
    assert!(!fixture.host.state_dir.exists());
    assert!(!fixture.host.config_dir.exists());
    assert!(!fixture.host.home.join(".editor").exists());
    let mut app = App::new(true);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    key(&mut app, KeyCode::Enter);
    assert!(!fixture.host.state_dir.exists());
}
#[test]
fn approved_apply_remove_and_recovery_use_the_same_guarded_services() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let task = approve(&mut app);
    fixture.execute(task);
    assert!(fixture.host.home.join(".editor").is_symlink());
    app.complete(Ok(fixture.prepare(Request::Unmanage {
        id: "editor".into(),
        mode: UnmanageMode::Remove,
        drift: DriftPolicy::Refuse,
    })));
    assert!(crate::tui::tests::render(&app, 80, 24).contains("editor"));
    let task = approve(&mut app);
    fixture.execute(task);
    assert!(!fixture.host.home.join(".editor").exists());
    assert!(!fixture.root.join("source").exists());
    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    // Only the most recent transaction's original-manifest guards remain current.
    let row = data
        .history
        .iter()
        .find(|row| {
            dort_core::recovery::preview(&fixture.host, &row.repository_id, &row.transaction_id)
                .is_ok()
        })
        .unwrap();
    let preview = actions::perform(
        Task::Rollback(row.repository_id.clone(), row.transaction_id.clone()),
        &fixture.host,
        None,
        |_| Ok(()),
    )
    .unwrap();
    app.complete(Ok(preview));
    let task = approve(&mut app);
    fixture.execute(task);
    assert!(fixture.host.home.join(".editor").is_symlink());
    assert_eq!(
        fs::read_to_string(fixture.root.join("source")).unwrap(),
        "ordinary settings\n"
    );
}
#[test]
fn stale_approval_and_lock_contention_are_not_bypassed() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let approved = approve(&mut app);
    fs::write(fixture.root.join("source"), "later edit\n").unwrap();
    assert!(actions::perform(approved, &fixture.host, None, |_| Ok(())).is_err());
    assert!(!fixture.host.home.join(".editor").exists());
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let approved = approve(&mut app);
    let _lock = WriterLock::acquire(&fixture.host).unwrap();
    assert!(matches!(
        actions::perform(approved, &fixture.host, None, |_| Ok(())),
        Err(dort_core::Error::Locked(_))
    ));
}
#[test]
fn confirmation_snapshots_and_resize_guard() {
    let fixture = Fixture::new(false);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let screen = crate::tui::tests::render(&app, 48, 14);
    assert!(
        screen.contains("Apply file links") && !screen.contains("y Confirm"),
        "{screen}"
    );
    assert!(
        app.key(
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            40,
            10
        )
        .is_none()
    );
    assert!(matches!(
        crate::tui::tests::approve_ready(&mut app, 80, 24),
        Some(Task::Execute(_))
    ));
    assert!(app.preview.is_none());
    assert!(!fixture.host.state_dir.exists());
}
#[test]
fn mouse_confirmation_binds_displayed_exact_id_without_typing() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    app.complete(Ok(fixture.prepare(Request::Unmanage {
        id: "editor".into(),
        mode: UnmanageMode::Remove,
        drift: DriftPolicy::Refuse,
    })));
    let screen = crate::tui::tests::render(&app, 48, 14);
    assert!(
        screen.contains("Delete file") && !screen.contains("y Confirm"),
        "{screen}"
    );
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14);
    press(&mut app, KeyCode::End);
    crate::tui::tests::render(&app, 48, 14);
    let (x, y) = crate::tui::tests::target_position(&app, 48, 14, |target| {
        matches!(target, crate::tui::input::Target::Continue)
    });
    let task = app
        .mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            48,
            14,
        )
        .unwrap();
    fixture.execute(task);
    assert!(!fixture.host.home.join(".editor").exists());
    assert!(!fixture.root.join("source").exists());
}
#[test]
fn review_exposes_one_clickable_approval_action_and_consumes_the_review_once() {
    for (width, height) in [(48, 14), (140, 24)] {
        let fixture = Fixture::new(false);
        let mut app = App::new(false);
        app.complete(Ok(fixture.prepare(Request::Apply)));
        let press =
            |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), width, height);
        press(&mut app, KeyCode::F(3));
        crate::tui::tests::render(&app, width, height);
        press(&mut app, KeyCode::End);
        let screen = crate::tui::tests::render(&app, width, height);
        assert_eq!(screen.matches("y Confirm").count(), 1, "{screen}");
        use ratatui::crossterm::event::{KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
        for event in [
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat),
            KeyEvent::new_with_kind(KeyCode::Char('y'), KeyModifiers::NONE, KeyEventKind::Repeat),
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
        ] {
            assert!(app.key(event, width, height).is_none());
            assert!(app.preview.is_some());
        }
        crate::tui::tests::render(&app, width, height);
        assert!(
            app.mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: width - 1,
                    row: height - 2,
                    modifiers: KeyModifiers::NONE,
                },
                width,
                height
            )
            .is_none()
        );
        assert!(matches!(
            crate::tui::tests::click_label(&mut app, width, height, "y Confirm"),
            Some(Task::Execute(_))
        ));
        assert!(key(&mut app, KeyCode::Enter).is_none());
        assert!(key(&mut app, KeyCode::Char('y')).is_none());
        assert!(
            !fixture.host.state_dir.exists(),
            "the test has not executed the task"
        );
    }
}
#[test]
fn short_full_review_is_ready_without_scrolling_only_at_its_rendered_size() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let press = |app: &mut App, code, w, h| app.key(KeyEvent::new(code, KeyModifiers::NONE), w, h);
    assert!(press(&mut app, KeyCode::F(3), 48, 14).is_none());
    let screen = crate::tui::tests::render(&app, 140, 40);
    assert!(screen.contains("Link:") && screen.contains("y Confirm"));
    assert!(press(&mut app, KeyCode::Char('y'), 48, 14).is_none());
    assert!(press(&mut app, KeyCode::Char('y'), 140, 40).is_none());
    let screen = crate::tui::tests::render(&app, 140, 40);
    assert!(screen.contains("y Confirm"));
    let task = press(&mut app, KeyCode::Char('y'), 140, 40).unwrap();
    fixture.execute(task);
    assert!(fixture.host.home.join(".editor").is_symlink());
}

#[test]
fn full_review_requires_the_effect_tail_to_be_drawn_before_approval() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let (w, h) = (48, 14);
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), w, h);
    let draw = |app: &App| crate::tui::tests::render(app, w, h);
    assert!(press(&mut app, KeyCode::F(3)).is_none());
    assert!(draw(&app).contains("End Read"));
    assert!(press(&mut app, KeyCode::Char('y')).is_none());
    assert!(press(&mut app, KeyCode::End).is_none());
    assert!(press(&mut app, KeyCode::Char('y')).is_none());
    assert!(draw(&app).contains("y Confirm"));
    assert!(press(&mut app, KeyCode::Home).is_none());
    assert!(press(&mut app, KeyCode::Char('y')).is_none());
    assert!(draw(&app).contains("End Read"));
    assert!(!fixture.host.home.join(".editor").exists());
    assert!(press(&mut app, KeyCode::End).is_none());
    let task = crate::tui::tests::click_label(&mut app, w, h, "y Confirm").unwrap();
    fixture.execute(task);
    assert!(fixture.host.home.join(".editor").is_symlink());
    assert!(press(&mut app, KeyCode::Char('y')).is_none());
}

#[test]
fn ascii_monochrome_real_removal_keeps_consent_and_shrink_guards() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let fixture = Fixture::new(true);
        std::os::unix::fs::symlink(
            fixture.root.join("source"),
            fixture.host.home.join(".editor"),
        )
        .unwrap();
        let mut app = App::new(false);
        app.appearance = crate::tui::appearance::Appearance::classify(
            Some("vt100"),
            Some("C.UTF-8"),
            None,
            None,
            None,
        );
        app.complete(Ok(fixture.prepare(Request::Unmanage {
            id: "editor".into(),
            mode: UnmanageMode::Remove,
            drift: DriftPolicy::Refuse,
        })));
        let screen = crate::tui::tests::render(&app, w, h);
        assert!(screen.is_ascii(), "{screen}");
        app.resize(47, 13);
        app.resize(w, h);
        assert!(fixture.host.home.join(".editor").is_symlink());
        let task = crate::tui::tests::approve_ready(&mut app, w, h).unwrap();
        fixture.execute(task);
        assert!(!fixture.host.home.join(".editor").exists());
    }
}

#[test]
fn blocked_preview_cannot_confirm_and_errors_remain_inspectable() {
    let fixture = Fixture::new(false);
    fs::remove_file(fixture.root.join("source")).unwrap();
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    key(&mut app, KeyCode::Enter);
    app.complete(Err("unsafe parent\nno mutation".into()));
    assert!(app.error.is_some());
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.error.is_none());
}

#[test]
fn correct_apply_is_noop_and_unmanage_removes_the_unused_source() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    let count = dort_core::journal::diagnose(&fixture.host).unwrap().len();
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    assert_eq!(
        dort_core::journal::diagnose(&fixture.host).unwrap().len(),
        count
    );
    app.complete(Ok(fixture.prepare(Request::Unmanage {
        id: "editor".into(),
        mode: UnmanageMode::Keep,
        drift: DriftPolicy::Refuse,
    })));
    fixture.execute(approve(&mut app));
    assert!(!fixture.host.home.join(".editor").is_symlink());
    assert_eq!(
        fs::read_to_string(fixture.host.home.join(".editor")).unwrap(),
        "ordinary settings\n"
    );
    assert!(!fixture.root.join("source").exists());
}

#[test]
fn unmanage_restores_a_deleted_link_as_a_local_file_and_removes_the_unused_source() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    let home = fixture.host.home.join(".editor");
    fs::remove_file(&home).unwrap();
    app.complete(Ok(Output::Data(
        actions::load(&fixture.host, Some(&fixture.root)).unwrap(),
    )));
    key(&mut app, KeyCode::Char('f'));
    let task = app
        .activate(crate::tui::shell::Action::Keep)
        .expect("Unmanage reviews the selected mapping");
    fixture_review(&fixture, &mut app, task);
    let review = crate::tui::tests::render(&app, 120, 40);
    assert!(!review.contains("Blocker"), "{review}");
    fixture.execute(approve(&mut app));
    assert!(!home.is_symlink());
    assert_eq!(fs::read_to_string(&home).unwrap(), "ordinary settings\n");
    assert!(!fixture.root.join("source").exists());
    let manifest = fs::read_to_string(fixture.root.join("dort.toml")).unwrap();
    assert!(!manifest.contains("editor"), "{manifest}");
}

fn fixture_review(fixture: &Fixture, app: &mut App, task: Task) {
    app.complete(Ok(actions::perform(
        task,
        &fixture.host,
        Some(fixture.root.clone()),
        |_| Ok(()),
    )
    .unwrap()));
}

#[test]
fn changed_destination_reviews_offer_named_choices_that_open_fresh_reviews() {
    let press = |app: &mut App, c: char| {
        app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), 120, 40)
    };
    for mode in [UnmanageMode::Keep, UnmanageMode::Remove] {
        let fixture = Fixture::new(true);
        let mut app = App::new(false);
        app.complete(Ok(fixture.prepare(Request::Apply)));
        fixture.execute(approve(&mut app));
        let home = fixture.host.home.join(".editor");
        fs::remove_file(&home).unwrap();
        fs::write(&home, "ordinary local edit\n").unwrap();
        let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&home).unwrap());
        app.complete(Ok(fixture.prepare(Request::Unmanage {
            id: "editor".into(),
            mode,
            drift: DriftPolicy::Refuse,
        })));
        let screen = crate::tui::tests::render(&app, 120, 40);
        let normalized = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            normalized.contains("Expected a link to") && normalized.contains("found a regular"),
            "{screen}"
        );
        let keep = mode == UnmanageMode::Keep;
        assert_eq!(screen.contains("k Keep local copy"), keep, "{screen}");
        assert_eq!(screen.contains("s Use source copy"), keep, "{screen}");
        assert_eq!(screen.contains("b Back up and delete"), !keep, "{screen}");
        assert!(crate::tui::tests::approve_ready(&mut app, 120, 40).is_none());
        assert!(press(&mut app, if keep { 'b' } else { 'k' }).is_none());
        assert!(app.preview.is_some());
        let task = press(&mut app, if keep { 'k' } else { 'b' }).unwrap();
        let expected = if keep {
            DriftPolicy::KeepLocal
        } else {
            DriftPolicy::Replace
        };
        assert!(
            matches!(&task, Task::Files(Request::Unmanage { id, mode: m, drift }) if id == "editor" && *m == mode && *drift == expected)
        );
        assert!(app.preview.is_none());
        fixture_review(&fixture, &mut app, task);
        let review = crate::tui::tests::render(&app, 120, 40);
        assert!(!review.contains("Blocker"), "{review}");
        assert_eq!(fs::read_to_string(&home).unwrap(), "ordinary local edit\n");
        fixture.execute(approve(&mut app));
        if keep {
            assert_eq!(
                std::os::unix::fs::MetadataExt::ino(&fs::metadata(&home).unwrap()),
                inode
            );
            assert_eq!(fs::read_to_string(&home).unwrap(), "ordinary local edit\n");
        } else {
            assert!(fs::symlink_metadata(&home).is_err());
        }
        assert!(!fixture.root.join("source").exists());
    }
}

#[test]
fn view_diff_compares_the_reviewed_copies_before_a_fresh_copy_choice() {
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), 120, 40);
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    let home = fixture.host.home.join(".editor");
    fs::remove_file(&home).unwrap();
    fs::write(&home, "ordinary local \x1b[31medit\n").unwrap();
    let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&home).unwrap());
    let read = |app: &mut App| {
        let task = crate::tui::compare::next(app).expect("one read per comparison");
        assert!(matches!(task, Task::DriftDiff(_)));
        assert!(crate::tui::compare::next(app).is_none());
        actions::perform(task, &fixture.host, Some(fixture.root.clone()), |_| Ok(())).unwrap()
    };
    let review = |app: &mut App, drift| {
        app.complete(Ok(fixture.prepare(Request::Unmanage {
            id: "editor".into(),
            mode: UnmanageMode::Keep,
            drift,
        })));
    };
    review(&mut app, DriftPolicy::Refuse);
    assert!(crate::tui::tests::render(&app, 120, 40).contains("v View diff"));
    assert!(
        crate::tui::compare::next(&mut app).is_none(),
        "nothing read until asked"
    );

    assert!(press(&mut app, KeyCode::Char('v')).is_none());
    let stale = read(&mut app);
    assert!(press(&mut app, KeyCode::Esc).is_none());
    assert!(app.preview.as_ref().unwrap().diff.is_none());
    assert!(app.complete(Ok(stale)).is_none());
    assert!(app.preview.as_ref().unwrap().diff.is_none());

    assert!(press(&mut app, KeyCode::Char('v')).is_none());
    assert!(crate::tui::tests::render(&app, 120, 40).contains("Reading both copies"));
    let output = read(&mut app);
    app.complete(Ok(output));
    let screen = crate::tui::tests::render(&app, 120, 40);
    for expected in [
        "Compare local and source copies",
        "Source ordinary settings",
        r"Local ordinary local \u{1b}[31medit",
        "k Keep local copy",
        "s Use source copy",
        "Esc Back to review",
    ] {
        assert!(screen.contains(expected), "{expected}\n{screen}");
    }
    assert!(!screen.contains('\x1b'), "{screen}");
    assert!(!screen.contains("v View diff"), "{screen}");
    assert!(press(&mut app, KeyCode::End).is_none());
    assert!(
        press(&mut app, KeyCode::Char('y')).is_none(),
        "no approval while comparing"
    );
    assert!(app.preview.is_some());

    let task = press(&mut app, KeyCode::Char('k')).unwrap();
    assert!(matches!(
        &task,
        Task::Files(Request::Unmanage {
            drift: DriftPolicy::KeepLocal,
            ..
        })
    ));
    assert!(app.preview.is_none());
    fixture_review(&fixture, &mut app, task);
    assert!(crate::tui::tests::render(&app, 120, 40).contains("v View diff"));
    assert!(press(&mut app, KeyCode::Char('v')).is_none());
    let output = read(&mut app);
    app.complete(Ok(output));
    crate::tui::tests::render(&app, 120, 40);
    assert!(press(&mut app, KeyCode::End).is_none());
    crate::tui::tests::render(&app, 120, 40);
    assert!(
        press(&mut app, KeyCode::Char('y')).is_none(),
        "no approval while comparing"
    );
    assert!(press(&mut app, KeyCode::Esc).is_none());
    assert!(press(&mut app, KeyCode::Char('y')).is_none());
    assert!(app.preview.as_ref().unwrap().diff.is_none());

    fs::write(&home, "ORDINARY LOCAL \x1b[31mEDIT\n").unwrap();
    assert!(press(&mut app, KeyCode::Char('v')).is_none());
    let output = read(&mut app);
    app.complete(Ok(output));
    let screen = crate::tui::tests::render(&app, 120, 40);
    assert!(
        screen.contains("No diff shown. Local copy: File changed"),
        "{screen}"
    );
    assert!(!screen.contains("ORDINARY"), "{screen}");
    assert!(press(&mut app, KeyCode::Esc).is_none());
    let approved = approve(&mut app);
    let refused = actions::perform(approved, &fixture.host, Some(fixture.root.clone()), |_| {
        Ok(())
    });
    assert!(refused.is_err(), "approval binds the reviewed bytes");
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&fs::metadata(&home).unwrap()),
        inode
    );
    assert!(fixture.root.join("source").exists());
}

#[test]
fn unmanage_review_names_removed_platform_sources_and_why_others_stay() {
    let fixture = Fixture::new(true);
    fs::write(
        fixture.root.join("dort.toml"),
        "schema=1\n[[files]]\nid='editor'\nsource='shared'\ntarget='~/.editor'\nmode='link'\n[files.overrides]\nlinux='source'\nmacos='source-macos'\n[[files]]\nid='other'\nsource='shared'\ntarget='~/.other'\nmode='link'\n",
    )
    .unwrap();
    for name in ["source-macos", "shared"] {
        fs::write(fixture.root.join(name), "ordinary settings\n").unwrap();
    }
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    app.complete(Ok(fixture.prepare(Request::Unmanage {
        id: "editor".into(),
        mode: UnmanageMode::Keep,
        drift: DriftPolicy::Refuse,
    })));
    let text = &app.preview.as_ref().unwrap().text;
    let root = &fixture.root;
    for expected in [
        format!("Remove repository file: {:?}", root.join("source")),
        format!("Remove repository file: {:?}", root.join("source-macos")),
        format!(
            "Keep the repository file {:?}: still used by other",
            root.join("shared")
        ),
    ] {
        assert!(text.contains(&expected), "{expected}\n{text}");
    }
    fixture.execute(approve(&mut app));
    assert!(!root.join("source").exists() && !root.join("source-macos").exists());
    assert!(root.join("shared").exists());
    assert!(fixture.host.home.join(".other").is_symlink());
}

#[test]
fn output_export_needs_a_fresh_review_and_saves_only_private_local_copy() {
    use crate::tui::task_surfaces::ResultMessage;
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(false);
    let mut app = App::new(false);
    app.data = Some(actions::load(&fixture.host, Some(&fixture.root)).unwrap());
    app.result.message = Some(ResultMessage::ScriptRun(
        "Script fixture: Cancelled\nstdout:\nprivate output".into(),
    ));
    app.result.visible = true;
    let (path, text) = app.script_output_export().unwrap();
    let text = text.into_owned();
    assert!(!path.exists());
    assert!(key(&mut app, KeyCode::Char('e')).is_none());
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    // Even after opening the review, an unread tail is not approval.
    let compact = render(&app, 48, 14);
    assert!(compact.contains("Sensitive output"), "{compact}");
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(!path.exists());
    assert!(key(&mut app, KeyCode::Char('e')).is_none());
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("private output export") && screen.contains("Sensitive output"),
        "{screen}"
    );
    let task = crate::tui::tests::click_label(&mut app, 140, 40, "Save private copy").unwrap();
    assert!(
        matches!(&task, Task::ExportScriptOutput(target, contents) if target == &path && contents == &text)
    );
    assert!(!path.exists());
    let output =
        actions::perform(task, &fixture.host, Some(fixture.root.clone()), |_| Ok(())).unwrap();
    app.complete(Ok(output));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(app.result.visible);
    assert!(render(&app, 140, 40).contains("Saved copy"));
    assert!(dort_core::scripts::export_output(&fixture.host, &path, &text).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(dort_core::scripts::export_output(&fixture.host, &path, "different output").is_err());
}

#[test]
fn running_script_cancel_mouse_and_keyboard_share_the_same_guard() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    for mouse in [false, true] {
        let mut app = App::new(false);
        let flag = Arc::new(AtomicBool::new(false));
        app.script_cancel = Some(flag.clone());
        app.start(true);
        let screen = render(&app, 48, 14);
        assert!(screen.contains("Ctrl-C Cancel script"), "{screen}");
        if mouse {
            assert!(
                crate::tui::tests::click_label(&mut app, 48, 14, "Ctrl-C Cancel script").is_none()
            );
        } else {
            assert!(
                app.key(
                    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                    48,
                    14
                )
                .is_none()
            );
        }
        assert!(flag.load(Ordering::Relaxed));
        let stopping = render(&app, 80, 24);
        assert!(
            stopping.contains("Stopping script") && !stopping.contains("Ctrl-C Cancel script"),
            "{stopping}"
        );
        app.complete(Err("Cancelled during process stop".into()));
        assert!(app.script_cancel.is_none());
        let receipt = render(&app, 80, 24);
        assert!(!receipt.contains("Stopping script"), "{receipt}");
    }
}
