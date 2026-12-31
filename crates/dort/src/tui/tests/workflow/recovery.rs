use super::*;

#[test]
fn history_and_backups_search_match_unloaded_rows_and_reset_the_cursor() {
    use dort_core::history::{Action, Item, Outcome, Recorder};
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new(true);
    for n in 0..102 {
        Recorder::start(
            &f.host,
            Action::FileChange,
            None,
            vec![Item::Path(format!("/old/Café-{n}").into())],
        )
        .finish(Outcome::Succeeded);
    }
    for _ in 0..101 {
        Recorder::start(&f.host, Action::Sync, None, Vec::new()).finish(Outcome::Succeeded);
    }
    let mut app = App::new(false);
    app.tab = crate::tui::app::Tab::Recovery;
    let task = key(&mut app, KeyCode::Char('1')).unwrap();
    run_task(&mut app, &f, task);
    assert!(
        app.operation_history()
            .unwrap()
            .entries
            .iter()
            .all(|row| matches!(row.action, Some(Action::Sync)))
    );

    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "CAFÉ");
    let task = key(&mut app, KeyCode::Enter).unwrap();
    assert!(app.event_selection().is_none());
    assert!(key(&mut app, KeyCode::F(6)).is_none());
    run_task(&mut app, &f, task);
    assert!(render(&app, 100, 30).contains("100 events"));
    let task = key(&mut app, KeyCode::F(6)).unwrap();
    run_task(&mut app, &f, task);
    assert_eq!(app.operation_history().unwrap().entries.len(), 102);
    assert!(key(&mut app, KeyCode::F(6)).is_none());
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "-101");
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, task);
    assert!(render(&app, 100, 30).contains("Café-101"));
    assert_eq!(app.operation_history().unwrap().entries.len(), 1);
    let task = key(&mut app, KeyCode::Delete).unwrap();
    run_task(&mut app, &f, task);
    assert!(matches!(
        app.event_selection().unwrap().action,
        Some(Action::Sync)
    ));

    let repairs = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&repairs).unwrap();
    fs::set_permissions(&repairs, fs::Permissions::from_mode(0o700)).unwrap();
    let modified = std::time::SystemTime::now();
    for n in 1..=102 {
        let slot = repairs.join(format!("{n:064x}"));
        fs::create_dir(&slot).unwrap();
        fs::set_permissions(&slot, fs::Permissions::from_mode(0o700)).unwrap();
        let save = slot.join("before.toml");
        fs::write(&save, "private saved contents").unwrap();
        fs::set_permissions(&save, fs::Permissions::from_mode(0o600)).unwrap();
        fs::File::open(save)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }
    dort_core::backups::rebuild(&f.host).unwrap();
    let task = key(&mut app, KeyCode::Char('2')).unwrap();
    run_task(&mut app, &f, task);
    let oldest = repairs.join(format!("{:064x}", 1)).join("before.toml");
    assert!(
        app.history
            .backups
            .catalog
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .all(|row| row.source() != oldest)
    );
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, &format!("{:064x}", 1));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    assert!(key(&mut app, KeyCode::F(6)).is_none());
    run_task(&mut app, &f, task);
    assert_eq!(app.backup_selection().unwrap().source(), oldest);
    assert!(render(&app, 100, 30).contains("1 saved copy"));
    assert!(key(&mut app, KeyCode::F(6)).is_none());
    let task = key(&mut app, KeyCode::Delete).unwrap();
    run_task(&mut app, &f, task);
    assert_ne!(app.backup_selection().unwrap().source(), oldest);
    assert!(key(&mut app, KeyCode::F(6)).is_some());
}

#[test]
fn backups_copy_review_never_replaces_the_live_file_or_an_existing_copy() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new(true);
    use dort_core::template_files::{self, Change, Preview};

    let template = std::path::Path::new("templates/older.jinja");
    let live = f.root.join(template);
    let body = "private-backup-test-marker\n";
    Preview::prepare(
        &f.host,
        &f.root,
        Change::Create(template.into()),
        body.into(),
    )
    .unwrap()
    .approve()
    .execute(&f.host)
    .unwrap();
    let original = template_files::show(&f.host, &f.root, template).unwrap();
    Preview::prepare(
        &f.host,
        &f.root,
        Change::Edit(original),
        "current template\n".into(),
    )
    .unwrap()
    .approve()
    .execute(&f.host)
    .unwrap();
    assert!(
        crate::services::history::Snapshot::read_saved(&f.host)
            .entries
            .is_empty()
    );

    let mut app = App::new(false);
    let load = key(&mut app, KeyCode::Char('h')).unwrap();
    run_task(&mut app, &f, load);
    let load = key(&mut app, KeyCode::Char('2')).expect("Backups opens its own list");
    run_task(&mut app, &f, load);
    assert!(key(&mut app, KeyCode::F(5)).is_none());
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "templates/older.jinja");
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, search);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("1 saved copy shown") && screen.contains("Previous template"),
        "{screen}"
    );
    assert!(!screen.contains(body.trim()));

    let new_path = f.host.home.join("my-copy");
    let review = |app: &mut App| {
        assert!(key(app, KeyCode::Char('y')).is_none());
        for c in "~/my-copy".chars() {
            assert!(key(app, KeyCode::Char(c)).is_none());
        }
        key(app, KeyCode::Enter).expect("the path requests a review, not a write")
    };
    let task = review(&mut app);
    run_task(&mut app, &f, task);
    let text = &app.preview.as_ref().unwrap().text;
    assert!(text.contains("templates/older.jinja") && text.contains("my-copy"));
    assert!(!text.contains(body.trim()));
    assert!(!new_path.exists());
    let copy = approve(&mut app);
    run_task(&mut app, &f, copy);
    assert_eq!(fs::read_to_string(&new_path).unwrap(), body);
    assert_eq!(
        fs::metadata(&new_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&live).unwrap(), "current template\n");

    key(&mut app, KeyCode::Enter);
    let task = review(&mut app);
    run_task(&mut app, &f, task);
    assert!(app.preview.is_none());
    let screen = render(&app, 80, 24);
    assert!(screen.contains("That path already exists"), "{screen}");
    assert_eq!(fs::read_to_string(new_path).unwrap(), body);
    assert_eq!(fs::read_to_string(&live).unwrap(), "current template\n");

    let mut app = App::new(false);
    let load = key(&mut app, KeyCode::Char('h')).unwrap();
    run_task(&mut app, &f, load);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "my-copy");
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, search);
    assert_eq!(app.visible_history_rows().len(), 1);
    let event = app.event_selection().unwrap();
    assert!(event.journals.is_empty() && event.backups.is_empty());
    key(&mut app, KeyCode::Enter);
    let details = render(&app, 80, 24);
    assert!(
        details.contains("Event details") && details.contains("my-copy"),
        "{details}"
    );
    assert!(!details.contains(body.trim()));
}

#[test]
fn malformed_configuration_does_not_hide_independent_history() {
    let fixture = Fixture::new(true);
    fs::write(fixture.host.local_config_path(), "not a local config").unwrap();
    let data = actions::load(&fixture.host, None).unwrap();
    assert!(
        data.overview
            .as_ref()
            .unwrap()
            .configuration_error
            .is_some()
    );
    assert!(data.overview.as_ref().unwrap().registry_count.is_none());
    assert!(data.history_error.is_none());
    assert!(data.known_roots.is_empty());
}

#[test]
fn diagnostics_share_doctor_metadata_and_keep_configuration_failure_content_free() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, false);
    app.repository = Some(fixture.root.clone());
    crate::tui::tests::destination(&mut app, crate::tui::app::Tab::Checks, 80, 24);
    let task = key(&mut app, KeyCode::Char('j')).unwrap();
    run_task(&mut app, &fixture, task);
    let report = app.diagnostics.as_ref().unwrap();
    assert_eq!(
        serde_json::to_value(&report.doctor).unwrap(),
        serde_json::to_value(crate::services::doctor(&fixture.host)).unwrap()
    );
    assert_eq!(*report.history.as_ref().unwrap(), (0, 0));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
    assert!(!app.result.visible);
    let text = crate::tui::tests::render(&app, 140, 45);
    assert!(text.contains("Diagnostics | Dort") && text.contains("Blocked writes: 0"));
    assert!(text.contains("Session file root:"));
    assert!(
        !text.contains("Check Dort setup")
            && !text.contains("Finished")
            && !text.contains("Enter Done"),
        "{text}"
    );
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    assert!(matches!(task, Task::Diagnostics));
    run_task(&mut app, &fixture, task);
    fs::create_dir_all(&fixture.host.config_dir).unwrap();
    fs::write(
        fixture.host.local_config_path(),
        "secret='private-config-body-marker' invalid",
    )
    .unwrap();
    run_task(&mut app, &fixture, Task::Diagnostics);
    assert!(!app.result.visible);
    let text = crate::tui::tests::render(&app, 140, 45);
    assert!(
        !text.contains("Check Dort setup") && !text.contains("Enter Done"),
        "{text}"
    );
    assert!(text.contains("Config unavailable:"));
    assert!(
        text.contains("Repository list unavailable. Counts and the active repository are unknown.")
    );
    assert!(!text.contains("private-config-body-marker"));
    assert_eq!(
        *app.diagnostics.as_ref().unwrap().history.as_ref().unwrap(),
        (0, 0)
    );
    assert!(!fixture.host.state_dir.exists());
    key(&mut app, KeyCode::Char('m'));
    assert!(!app.showing_diagnostics);
}

#[test]
fn all_repository_recovery_survives_bad_configuration_and_selected_root() {
    let fixture = Fixture::new(true);
    let other = fixture.root.parent().unwrap().join("other-repository");
    fs::create_dir_all(other.join(".git")).unwrap();
    fs::write(other.join("source"), "ordinary other settings\n").unwrap();
    fs::write(
        other.join("dort.toml"),
        "schema=1\n[[files]]\nid='other'\nsource='source'\ntarget='~/.other'\nmode='link'\n",
    )
    .unwrap();
    let lock = WriterLock::acquire(&fixture.host).unwrap();
    RepositoryRegistry::register(&fixture.host, &lock, &other).unwrap();
    drop(lock);
    for root in [&fixture.root, &other] {
        let mut app = App::new(false);
        app.repository = Some(root.clone());
        run_task(&mut app, &fixture, Task::Files(Request::Apply));
        let task = approve(&mut app);
        run_task(&mut app, &fixture, task);
    }
    fs::write(fixture.host.local_config_path(), "invalid config").unwrap();
    let mut app = App::new(false);
    app.repository = Some(fixture.root.join("missing"));
    app.tab = crate::tui::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    let rows = dort_core::journal::diagnose(&fixture.host).unwrap();
    assert_eq!(app.data.as_ref().unwrap().history.len(), 2);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].repository_id, rows[1].repository_id);
    key(&mut app, KeyCode::Char('1'));
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, &rows[1].transaction_id);
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, search);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.history_selection().unwrap().transaction_id,
        rows[1].transaction_id
    );
    assert!(crate::tui::tests::render(&app, 140, 40).contains(&rows[1].repository_id));
    assert!(key(&mut app, KeyCode::Char('b')).is_none());
    assert!(matches!(
        app.history_selection().unwrap().actions.undo,
        dort_core::recovery::Eligibility::Unavailable(_)
    ));
}

#[test]
fn recovery_lock_failure_needs_new_preview_and_confirmation_not_replayed_approval() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    run_task(&mut app, &fixture, Task::Files(Request::Apply));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Enter);
    app.tab = crate::tui::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    key(&mut app, KeyCode::Char('1'));
    key(&mut app, KeyCode::Enter);
    let task = key(&mut app, KeyCode::Char('b')).unwrap();
    run_task(&mut app, &fixture, task);
    let text = &app.preview.as_ref().unwrap().text;
    assert!(
        text.contains("Remove link") && text.contains(".editor"),
        "{text}"
    );
    assert!(!text.contains("History head:"));
    let task = approve(&mut app);
    let lock = WriterLock::acquire(&fixture.host).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.error.as_ref().unwrap().contains("partial effects"));
    assert!(app.preview.is_none());
    assert!(fixture.host.home.join(".editor").is_symlink());
    drop(lock);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    key(&mut app, KeyCode::Char('r'));
    key(&mut app, KeyCode::Char('1'));
    let task = key(&mut app, KeyCode::Char('b')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.preview.is_some());
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(!fixture.host.home.join(".editor").exists());
    assert!(fixture.root.join("source").exists());
    assert!(!dort_core::journal::diagnose(&fixture.host).unwrap()[0].blocks_writes());
}

#[test]
fn done_returns_from_preview_error_and_a_new_review_uses_corrected_input() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    let old = fs::read(fixture.root.join("dort.toml")).unwrap();
    fs::write(
        fixture.root.join("dort.toml"),
        "private-value-marker invalid",
    )
    .unwrap();
    run_task(&mut app, &fixture, Task::Files(Request::Apply));
    assert!(app.error.is_some());
    assert!(!crate::tui::tests::render(&app, 120, 35).contains("private-value-marker"));
    fs::write(fixture.root.join("dort.toml"), old).unwrap();
    assert!(key(&mut app, KeyCode::F(5)).is_none());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    app.complete(Ok(Output::Data(
        actions::load(&fixture.host, Some(&fixture.root)).unwrap(),
    )));
    let task = app.activate(super::super::shell::Action::Apply).unwrap();
    assert!(matches!(task, Task::Files(Request::Apply)));
    run_task(&mut app, &fixture, task);
    assert!(app.preview.is_some());
    assert!(!fixture.host.home.join(".editor").exists());
    assert!(
        dort_core::journal::diagnose(&fixture.host)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn blocked_write_opens_the_other_repositorys_interruption_without_writing() {
    use dort_core::{adoption::Boundary, bootstrap, journal};

    let f = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(f.root.clone());
    run_task(&mut app, &f, Task::Files(Request::Apply));
    let write = approve(&mut app);

    let other = f.root.parent().unwrap().join("interrupted-setup");
    let git = fake_git(&f);
    let preview = bootstrap::preview(&f.host, &other, &git).unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    let interrupted = bootstrap::execute(
        &f.host,
        &lock,
        bootstrap::Approval::from_preview(preview).unwrap(),
        &git,
        |event| {
            if event.boundary == Boundary::Mutation {
                Err(dort_core::Error::Invalid("stop after publication".into()))
            } else {
                Ok(())
            }
        },
    );
    assert!(interrupted.is_err() && other.exists());
    drop(lock);

    assert!(run_task(&mut app, &f, write).is_none());
    assert!(render(&app, 80, 24).contains("Changes blocked"));
    let before = journal::diagnose(&f.host).unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].blocks_writes());
    let manifest = fs::read(f.root.join("dort.toml")).unwrap();
    let other_manifest = fs::read(other.join("dort.toml")).unwrap();

    let inspect = key(&mut app, KeyCode::Char('i')).unwrap();
    assert!(run_task(&mut app, &f, inspect).is_none());
    let selected = app.history_selection().unwrap();
    assert_eq!(selected.repository_id, before[0].repository_id);
    assert_eq!(selected.transaction_id, before[0].transaction_id);
    assert_eq!(selected.summary.as_ref().unwrap().repository, other);
    assert_eq!(app.repository.as_ref(), Some(&f.root));
    assert!(render(&app, 80, 24).contains("Operation details"));
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(app.preview.is_none());

    assert!(!f.host.home.join(".editor").exists());
    assert_eq!(fs::read(f.root.join("dort.toml")).unwrap(), manifest);
    assert_eq!(fs::read(other.join("dort.toml")).unwrap(), other_manifest);
    assert_eq!(
        serde_json::to_value(journal::diagnose(&f.host).unwrap()).unwrap(),
        serde_json::to_value(before).unwrap()
    );
}

#[test]
fn bootstrap_running_recovery_uses_contextual_preview_and_retains_published_artifacts() {
    use dort_core::{adoption::Boundary, bootstrap};
    for abandon in [false, true] {
        let fixture = Fixture::new(false);
        let root = fixture.root.parent().unwrap().join("interrupted-bootstrap");
        let git = fake_git(&fixture);
        let preview = bootstrap::preview(&fixture.host, &root, &git).unwrap();
        let lock = WriterLock::acquire(&fixture.host).unwrap();
        let result = bootstrap::execute(
            &fixture.host,
            &lock,
            bootstrap::Approval::from_preview(preview).unwrap(),
            &git,
            |event| {
                if matches!(event.boundary, Boundary::Mutation) {
                    Err(dort_core::Error::Invalid(
                        "stop after repository publication".into(),
                    ))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err() && root.exists());
        drop(lock);
        let mut app = App::new(false);
        app.tab = crate::tui::app::Tab::Recovery;
        run_task(&mut app, &fixture, Task::History);
        let task = key(&mut app, KeyCode::Char(if abandon { 'x' } else { 's' })).unwrap();
        run_task(&mut app, &fixture, task);
        let report = &app.preview.as_ref().unwrap().text;
        assert!(report.contains("Repository published: true") && report.contains("History head:"));
        assert!(report.contains("keeps the published repository"));
        key(&mut app, KeyCode::Esc);
        assert!(root.exists());
        assert!(dort_core::journal::diagnose(&fixture.host).unwrap()[0].blocks_writes());
        let task = key(&mut app, KeyCode::Char(if abandon { 'x' } else { 's' })).unwrap();
        run_task(&mut app, &fixture, task);
        let task = approve(&mut app);
        run_task(&mut app, &fixture, task);
        assert!(root.join("dort.toml").exists());
        let history = dort_core::journal::diagnose(&fixture.host).unwrap();
        assert!(!history[0].blocks_writes());
        assert!(
            dort_core::local::LocalConfig::load(&fixture.host)
                .unwrap()
                .repositories
                .is_empty()
                == abandon
        );
        let transaction = fixture
            .host
            .state_dir
            .join("repositories")
            .join(&history[0].repository_id)
            .join("transactions")
            .join(&history[0].transaction_id);
        assert!(transaction.exists());
        run_task(&mut app, &fixture, Task::History);
        assert!(key(&mut app, KeyCode::Char('s')).is_none());
        assert!(key(&mut app, KeyCode::Char('x')).is_none());
    }
}

#[test]
fn selected_schema_one_rollback_withdraws_source_into_private_storage() {
    let fixture = Fixture::new(true);
    let target = fixture.host.home.join(".new-settings");
    fs::write(&target, "ordinary original settings\n").unwrap();
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    run_task(
        &mut app,
        &fixture,
        Task::Files(crate::services::adopt_request(
            &target,
            "new-settings",
            std::path::Path::new("files/new-settings"),
        )),
    );
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(target.is_symlink());
    if let Some(next) = key(&mut app, KeyCode::Enter) {
        run_task(&mut app, &fixture, next);
    }
    app.tab = crate::tui::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.history_selection().unwrap().journal_schema, Some(1));
    let task = key(&mut app, KeyCode::Char('b')).unwrap();
    run_task(&mut app, &fixture, task);
    let review = &app.preview.as_ref().unwrap().text;
    for effect in [
        "Restore file",
        "Restore dort.toml",
        "Remove file",
        "files/new-settings",
    ] {
        assert!(review.contains(effect), "{review}");
    }
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(!target.is_symlink());
    assert_eq!(
        fs::read_to_string(target).unwrap(),
        "ordinary original settings\n"
    );
    assert!(
        !fixture.root.join("files/new-settings").exists(),
        "rollback source withdrawal failed: {:?}",
        app.error
    );
    let rows = dort_core::journal::diagnose(&fixture.host).unwrap();
    let transaction = fixture
        .host
        .state_dir
        .join("repositories")
        .join(&rows[0].repository_id)
        .join("transactions")
        .join(&rows[0].transaction_id);
    // The created source parent is op-0000; the source is withdrawn to op-0001.
    assert_eq!(
        fs::read_to_string(transaction.join("op-0001")).unwrap(),
        "ordinary original settings\n"
    );
}

#[test]
fn automatic_recovery_refresh_skips_action_checks_while_history_loads_them() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    run_task(&mut app, &fixture, Task::Files(Request::Apply));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    if let Some(next) = key(&mut app, KeyCode::Enter) {
        run_task(&mut app, &fixture, next);
    }

    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    assert_eq!(data.history.len(), 1);
    let automatic = &data.history[0];
    assert!(automatic.problem.is_none());
    assert!(matches!(
        automatic.actions.undo,
        dort_core::recovery::Eligibility::NotChecked
    ));
    assert!(data.operation_history.is_none());
    let Output::OperationHistory(saved) = actions::perform(
        Task::OperationHistory,
        &fixture.host,
        Some(fixture.root.clone()),
        |_| Ok(()),
    )
    .unwrap() else {
        panic!("expected operation history output");
    };
    assert!(!saved.events_unavailable);
    assert!(saved.entries.iter().any(|entry| {
        entry.journals.iter().any(|key| {
            key.repository_id == automatic.repository_id
                && key.transaction_id == automatic.transaction_id
        })
    }));

    let Output::History { rows, .. } = actions::perform(
        Task::History,
        &fixture.host,
        Some(fixture.root.clone()),
        |_| Ok(()),
    )
    .unwrap() else {
        panic!("expected recovery history output");
    };
    assert_eq!(rows.len(), 1);
    assert!(rows[0].actions.undo.available());
}

#[test]
fn malformed_completed_journal_rejects_rollback_and_protects_operation_id_input() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    run_task(&mut app, &fixture, Task::Files(Request::Apply));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    let rows = dort_core::journal::diagnose(&fixture.host).unwrap();
    let transaction = fixture
        .host
        .state_dir
        .join("repositories")
        .join(&rows[0].repository_id)
        .join("transactions")
        .join(&rows[0].transaction_id);
    fs::write(
        transaction.join("999999.json"),
        "deliberately malformed fixture tail",
    )
    .unwrap();
    app.tab = crate::tui::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    assert!(app.history_selection().is_none());
    let checked = dort_core::journal::diagnose(&fixture.host).unwrap();
    assert!(checked[0].problem.is_some() && checked[0].blocks_writes());
    assert!(
        dort_core::recovery::preview(
            &fixture.host,
            &rows[0].repository_id,
            &rows[0].transaction_id
        )
        .is_err()
    );
    for c in ['b', 's', 'x'] {
        assert!(key(&mut app, KeyCode::Char(c)).is_none());
    }
    assert!(app.preview.is_none());
    assert!(fixture.host.home.join(".editor").is_symlink());
    assert_eq!(
        fs::read_to_string(transaction.join("999999.json")).unwrap(),
        "deliberately malformed fixture tail"
    );

    key(&mut app, KeyCode::Esc);
    let row = &rows[0];
    run_task(
        &mut app,
        &fixture,
        Task::Resolve(row.repository_id.clone(), row.transaction_id.clone()),
    );
    let press = |app: &mut App, code, modifiers| {
        assert!(app.key(KeyEvent::new(code, modifiers), 48, 14).is_none());
    };
    let top = render(&app, 48, 14);
    assert!(top.contains("Keep current files"), "{top}");
    press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    let paged = render(&app, 48, 14);
    assert_ne!(paged, top);
    press(&mut app, KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(render(&app, 48, 14), paged);
    press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert_eq!(render(&app, 48, 14), top);
}

#[test]
fn history_details_select_and_review_exact_copies_without_changing_event() {
    use dort_core::backups::Kind;

    let f = Fixture::new(true);
    let live = f.host.home.join(".history-proof");
    let body = "only backup contains this\n";
    fs::write(&live, body).unwrap();
    let mut app = App::new(false);
    app.repository = Some(f.root.clone());
    run_task(
        &mut app,
        &f,
        Task::Files(crate::services::adopt_request(
            &live,
            "history-proof",
            std::path::Path::new("files/history-proof"),
        )),
    );
    let confirm = approve(&mut app);
    run_task(&mut app, &f, confirm);
    key(&mut app, KeyCode::Enter);
    let load = key(&mut app, KeyCode::Char('h')).unwrap();
    run_task(&mut app, &f, load);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("OUTCOME") && screen.contains("Succeeded"),
        "{screen}"
    );
    assert!(!super::super::tests::has_action(&app, "Copy to new path"));
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, ".history-proof");
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, search);
    let id = app.event_selection().unwrap().id.clone();
    app.data.as_mut().unwrap().history.clear();
    assert!(app.history_selection().is_none());
    for (width, height) in [(80, 24), (110, 14)] {
        app.resize(width, height);
        render(&app, width, height);
        assert!(
            app.next_event_copies().is_none(),
            "No right pane at {width}x{height}"
        );
    }
    let run_copy_read = |app: &mut App, read| {
        let output = actions::perform(read, &f.host, app.repository.clone(), |_| Ok(())).unwrap();
        app.complete_task(Ok(output));
    };
    app.resize(110, 24);
    render(&app, 110, 24);
    let read = app
        .next_event_copies()
        .expect("Wide History reads copies before Enter");
    run_copy_read(&mut app, read);
    assert!(app.history_selection().unwrap().actions.undo.available());
    let screen = render(&app, 110, 24);
    assert!(screen.contains("History [Active]"), "{screen}");
    assert!(
        screen.contains("Saved copies") && screen.contains("Original file"),
        "{screen}"
    );
    assert!(!screen.contains("Starting"), "{screen}");
    key(&mut app, KeyCode::Enter);
    let screen = render(&app, 48, 14);
    for marker in [
        "Event details",
        "Saved copies",
        "Original file",
        "Previous manifest",
    ] {
        assert!(screen.contains(marker), "Missing {marker}: {screen}");
    }
    assert!(!screen.contains(body.trim()), "{screen}");
    assert!(super::super::tests::has_action(&app, "Copy to new path"));
    assert!(screen.contains("y Copy to path"), "{screen}");

    let first = app.backup_selection().unwrap().kind();
    key(&mut app, KeyCode::Down);
    assert_ne!(app.backup_selection().unwrap().kind(), first);
    if app.backup_selection().unwrap().kind() != Kind::OriginalFile {
        key(&mut app, KeyCode::Up);
    }
    assert_eq!(app.event_selection().unwrap().id, id);
    let source = app.backup_selection().unwrap().source().to_path_buf();
    key(&mut app, KeyCode::Char('y'));
    type_text(&mut app, "~/history-copy");
    let review = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, review);
    let text = &app.preview.as_ref().unwrap().text;
    assert!(text.contains("Copy original file") && text.contains(".history-proof"));
    assert!(text.contains("history-copy") && !text.contains(body.trim()));
    assert!(!f.host.home.join("history-copy").exists());
    let confirm = approve(&mut app);
    run_task(&mut app, &f, confirm);
    assert_eq!(
        fs::read_to_string(f.host.home.join("history-copy")).unwrap(),
        body
    );
    assert!(live.is_symlink());
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.event_selection().unwrap().id, id);

    let load = key(&mut app, KeyCode::Char('h')).unwrap();
    run_task(&mut app, &f, load);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, ".history-proof");
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, search);
    key(&mut app, KeyCode::Enter);
    render(&app, 80, 24);
    let stale_read = app.next_event_copies().unwrap();
    key(&mut app, KeyCode::Esc);
    let clear = key(&mut app, KeyCode::Delete).unwrap();
    run_task(&mut app, &f, clear);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    assert_ne!(app.event_selection().unwrap().id, id);
    render(&app, 80, 24);
    run_copy_read(&mut app, stale_read);
    assert!(!render(&app, 80, 24).contains("Original file"));
    assert!(app.backup_selection().is_none());
    fs::remove_file(source).unwrap();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, ".history-proof");
    let search = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, search);
    key(&mut app, KeyCode::Enter);
    render(&app, 80, 24);
    let read = app.next_event_copies().unwrap();
    run_copy_read(&mut app, read);
    if app.backup_selection().unwrap().kind() != Kind::OriginalFile {
        key(&mut app, KeyCode::Down);
    }
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Saved copies") && screen.contains("Original file"),
        "{screen}"
    );
    key(&mut app, KeyCode::Char('y'));
    type_text(&mut app, "~/refused-copy");
    let review = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, review);
    assert!(app.preview.is_none());
    let screen = render(&app, 110, 24);
    assert!(
        screen.contains("saved copy or destination folder changed"),
        "{screen}"
    );
    assert!(!f.host.home.join("refused-copy").exists());
    assert!(live.is_symlink());
}
