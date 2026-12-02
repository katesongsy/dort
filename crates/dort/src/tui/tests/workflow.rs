use super::{
    actions::{self, Output, Task},
    app::App,
    tests::render,
};
use dort_core::{
    context::HostContext,
    local::RepositoryRegistry,
    planner::{Request, UnmanageMode},
    platform::{Architecture, Platform},
    state::WriterLock,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{fs, path::PathBuf};

struct Fixture {
    _temp: tempfile::TempDir,
    host: HostContext,
    root: PathBuf,
}
impl Fixture {
    fn new(register: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let root = base.join("repository");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("source"), "ordinary settings\n").unwrap();
        fs::write(
            root.join("dort.toml"),
            "schema=1\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n",
        )
        .unwrap();
        if register {
            let lock = WriterLock::acquire(&host).unwrap();
            RepositoryRegistry::register(&host, &lock, &root).unwrap();
        }
        Self {
            _temp: temp,
            host,
            root,
        }
    }
    fn prepare(&self, request: Request) -> Output {
        actions::perform(
            Task::Files(request),
            &self.host,
            Some(self.root.clone()),
            |_| Ok(()),
        )
        .unwrap()
    }
    fn execute(&self, task: Task) {
        actions::perform(task, &self.host, Some(self.root.clone()), |_| Ok(())).unwrap();
    }
}
// Sequential observations are not globally atomic: sibling test directories churn.
// Match the core approval digest's parent-only normalization, retaining identity/mode/owner.
fn assert_observation_parity(actual: &impl serde::Serialize, expected: &impl serde::Serialize) {
    fn normalize(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    if key == "parents" {
                        for parent in value.as_array_mut().unwrap() {
                            if let Some(fp) = parent
                                .get_mut("fingerprint")
                                .and_then(|v| v.as_object_mut())
                            {
                                for field in ["size", "modified", "changed", "links"] {
                                    fp.remove(field);
                                }
                            }
                        }
                    } else {
                        normalize(value);
                    }
                }
            }
            serde_json::Value::Array(values) => values.iter_mut().for_each(normalize),
            _ => (),
        }
    }
    let mut actual = serde_json::to_value(actual).unwrap();
    let mut expected = serde_json::to_value(expected).unwrap();
    normalize(&mut actual);
    normalize(&mut expected);
    assert!(
        actual == expected,
        "CLI/shared and TUI observations differ after parent-only churn normalization"
    );
}
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 80, 24)
}
fn submit_path(app: &mut App) -> Task {
    assert!(matches!(
        app.shell.overlay,
        Some(super::shell::Overlay::Form(
            super::shell::Form::Choose | super::shell::Form::Init
        ))
    ));
    key(app, KeyCode::Enter).expect("Enter from the path field requests the read-only preview")
}
fn adopt_selected(app: &mut App) {
    key(app, KeyCode::Esc); // Return to list before inspecting.
    key(app, KeyCode::Enter); // Inspect row, never open a draft directly.
    key(app, KeyCode::Char('a')); // Opens the selected file's adoption draft.
}
fn type_text(app: &mut App, value: &str) {
    if app.form_page().is_some() && !app.form_has_focus() {
        key(app, KeyCode::Tab);
    }
    for c in value.chars() {
        assert!(key(app, KeyCode::Char(c)).is_none());
    }
}
fn approve(app: &mut App) -> Task {
    super::tests::approve_ready(app, 80, 24)
        .expect("one explicit approval consumes the displayed preview")
}
#[test]
fn welcome_next_steps_are_visible_at_the_floor_without_creating_state() {
    let fixture = Fixture::new(false);
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(
        actions::load(&fixture.host, None).unwrap(),
    )));
    let screen = super::tests::render(&app, 48, 14);
    assert!(
        screen.contains("Welcome")
            && screen.contains("n Create/attach")
            && screen.contains("l Clone"),
        "{screen}"
    );
    for label in [
        "Create or attach",
        "Clone repository",
        "Choose repository",
        "Discover files",
        "Standalone check",
    ] {
        assert!(
            super::tests::has_action(&app, label),
            "Discoverable Welcome action: {label}"
        );
    }
    assert!(!fixture.host.state_dir.exists());
    assert!(!fixture.host.config_dir.exists());
}

#[test]
fn review_wraps_escaped_metadata_and_returns_to_top_on_home() {
    let fixture = Fixture::new(false);
    let mut app = App::new(true);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    app.preview.as_mut().unwrap().text = format!("{}\n{}\nEND", "é".repeat(20), "row\n".repeat(30));
    let draw = |app: &App| super::tests::render(app, 48, 14);
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14);
    let start = draw(&app);
    assert!(
        start.matches("\\u{e9}").count() > 8 && !start.contains("END"),
        "{start}"
    );
    press(&mut app, KeyCode::End);
    assert!(draw(&app).contains("END"));
    app.resize(140, 60);
    let wide = super::tests::render(&app, 140, 60);
    assert!(wide.contains("\\u{e9}") && wide.contains("END"));
    press(&mut app, KeyCode::Home);
    assert!(draw(&app).contains("\\u{e9}"));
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
    let screen = super::tests::render(&app, 80, 24);
    assert!(screen.starts_with("Dort / Review changes"), "{screen}");
    assert!(
        screen.contains("Warning:") && !screen.contains("y Confirm"),
        "{screen}"
    );
    assert_eq!(snapshot(&app), original);
    let stage = super::components::reader::ReviewStage::Changes;
    assert!(!app.hits.review_tail_drawn(stage));
    key(&mut app, KeyCode::End);
    let tail = super::tests::render(&app, 140, 40);
    assert!(
        tail.contains("second") && tail.contains("permissions:"),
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
    })));
    assert!(super::tests::render(&app, 80, 24).contains("editor"));
    let task = approve(&mut app);
    fixture.execute(task);
    assert!(!fixture.host.home.join(".editor").exists());
    assert_eq!(
        fs::read_to_string(fixture.root.join("source")).unwrap(),
        "ordinary settings\n"
    );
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
        Err(dort_core::Error::Locked)
    ));
}
#[test]
fn confirmation_snapshots_and_resize_guard() {
    let fixture = Fixture::new(false);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let screen = super::tests::render(&app, 48, 14);
    assert!(
        screen.contains("Warning:") && !screen.contains("y Confirm"),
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
        super::tests::approve_ready(&mut app, 80, 24),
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
    })));
    let screen = super::tests::render(&app, 48, 14);
    assert!(
        screen.contains("Warning:") && !screen.contains("Type exact"),
        "{screen}"
    );
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), 48, 14);
    press(&mut app, KeyCode::End);
    super::tests::render(&app, 48, 14);
    let (x, y) = super::tests::target_position(&app, 48, 14, |target| {
        matches!(target, super::input::Target::Continue)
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
    assert!(fixture.root.join("source").is_file());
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
        super::tests::render(&app, width, height);
        press(&mut app, KeyCode::End);
        let screen = super::tests::render(&app, width, height);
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
        super::tests::render(&app, width, height);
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
            super::tests::click_label(&mut app, width, height, "y Confirm"),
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
    let screen = super::tests::render(&app, 140, 40);
    assert!(screen.contains("Link { target:") && screen.contains("y Confirm"));
    assert!(press(&mut app, KeyCode::Char('y'), 48, 14).is_none());
    assert!(press(&mut app, KeyCode::Char('y'), 140, 40).is_none());
    let screen = super::tests::render(&app, 140, 40);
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
    let draw = |app: &App| super::tests::render(app, w, h);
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
    let task = super::tests::click_label(&mut app, w, h, "y Confirm").unwrap();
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
        app.appearance = super::appearance::Appearance::classify(
            Some("vt100"),
            Some("C.UTF-8"),
            None,
            None,
            None,
        );
        app.complete(Ok(fixture.prepare(Request::Unmanage {
            id: "editor".into(),
            mode: UnmanageMode::Remove,
        })));
        let screen = super::tests::render(&app, w, h);
        assert!(screen.is_ascii(), "{screen}");
        app.resize(47, 13);
        app.resize(w, h);
        assert!(fixture.host.home.join(".editor").is_symlink());
        let task = super::tests::approve_ready(&mut app, w, h).unwrap();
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
fn correct_apply_is_noop_and_keep_retains_source() {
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
    })));
    fixture.execute(approve(&mut app));
    assert!(!fixture.host.home.join(".editor").is_symlink());
    assert_eq!(
        fs::read_to_string(fixture.host.home.join(".editor")).unwrap(),
        "ordinary settings\n"
    );
    assert!(fixture.root.join("source").is_file());
}

#[test]
fn bootstrap_abandon_is_explicit_and_available_without_a_selected_repository() {
    use dort_core::bootstrap;
    let fixture = Fixture::new(false);
    let root = fixture.root.parent().unwrap().join("new-repository");
    let git = PathBuf::from("/no-external-programs/git");
    let preview = bootstrap::preview(&fixture.host, &root, &git).unwrap();
    let lock = WriterLock::acquire(&fixture.host).unwrap();
    assert!(
        bootstrap::execute(
            &fixture.host,
            &lock,
            bootstrap::Approval::from_preview(preview).unwrap(),
            &git,
            |_| Err(dort_core::Error::Invalid("interrupt preparing".into()))
        )
        .is_err()
    );
    drop(lock);
    let data = actions::load(&fixture.host, None).unwrap();
    assert_eq!(data.history.len(), 1);
    let row = &data.history[0];
    assert!(row.blocks_writes());
    let mut app = App::new(false);
    app.complete(Ok(actions::perform(
        Task::Bootstrap(
            row.repository_id.clone(),
            row.transaction_id.clone(),
            bootstrap::RecoveryAction::Abandon,
        ),
        &fixture.host,
        None,
        |_| Ok(()),
    )
    .unwrap()));
    assert!(dort_core::journal::diagnose(&fixture.host).unwrap()[0].blocks_writes());
    fixture.execute(approve(&mut app));
    assert!(!dort_core::journal::diagnose(&fixture.host).unwrap()[0].blocks_writes());
    assert!(!root.exists());
}

fn fake_git(fixture: &Fixture) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = fixture.root.parent().unwrap().join("git");
    fs::write(&path, "#!/bin/sh\nfor arg do\ncase \"$arg\" in\ninit) /bin/mkdir .git || exit 90; printf 'ref: refs/heads/main\\n' > .git/HEAD; exit 0;;\nconfig) exit 1;;\nrev-parse) pwd -P; exit 0;;\nstatus) printf '# branch.head main\\000'; exit 0;;\nesac\ndone\nexit 94\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}
fn onboarding_app(fixture: &Fixture, dry_run: bool) -> App {
    let mut app = App::new(dry_run);
    app.launch_directory = fixture.root.parent().unwrap().to_owned();
    app.git = Ok(fake_git(fixture));
    app.complete(Ok(Output::Data(
        actions::load(&fixture.host, None).unwrap(),
    )));
    app
}
fn run_task(app: &mut App, fixture: &Fixture, task: Task) -> Option<Task> {
    app.retry = task.retry_intent();
    app.activity = Some(super::task_surfaces::Activity::for_task(&task, app));
    app.start(super::writes(&task));
    let result = actions::perform_scoped(
        task,
        &fixture.host,
        app.repository.clone(),
        &app.requested_profiles,
        |_| Ok(()),
    );
    app.complete_task(result)
}

#[test]
fn secrets_add_keeps_the_draft_until_the_review_is_approved() {
    use super::{app::Tab, shell::Action};

    for dry_run in [true, false] {
        let fixture = Fixture::new(true);
        let path = fixture.root.join("dort.toml");
        let original = fs::read_to_string(&path).unwrap();
        let mut app = onboarding_app(&fixture, dry_run);
        super::tests::destination(&mut app, Tab::Files, 80, 24);
        let task = app.activate(Action::Secrets).unwrap();
        run_task(&mut app, &fixture, task);
        assert!(render(&app, 80, 24).contains("Choose Add secret"));
        key(&mut app, KeyCode::Char('n'));
        let screen = render(&app, 80, 24);
        assert!(screen.contains("Secret name") && screen.contains("~/.config/app/token"));
        key(&mut app, KeyCode::F(1));
        assert!(render(&app, 80, 24).contains("Add a secret"));
        key(&mut app, KeyCode::Esc);
        type_text(&mut app, "app-token");
        key(&mut app, KeyCode::Tab);
        type_text(&mut app, "~/.config/app/token");
        let task = key(&mut app, KeyCode::Enter).unwrap();
        run_task(&mut app, &fixture, task);
        assert!(render(&app, 80, 24).contains("Save the name and path only."));
        assert!(key(&mut app, KeyCode::Enter).is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        if dry_run {
            assert!(super::tests::approve_ready(&mut app, 80, 24).is_none());
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            continue;
        }
        key(&mut app, KeyCode::Esc);
        let screen = render(&app, 80, 24);
        assert!(screen.contains("Secret name") && screen.contains("app-token"));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let task = key(&mut app, KeyCode::Enter).unwrap();
        run_task(&mut app, &fixture, task);
        let task = approve(&mut app);
        run_task(&mut app, &fixture, task);
        let screen = render(&app, 80, 24);
        assert!(
            screen.contains("app-token") && screen.contains("Choose Set up key"),
            "{screen}"
        );
        let saved = fs::read_to_string(path).unwrap();
        assert!(saved.contains(&original));
        assert!(saved.contains("[[secrets]]\nid = \"app-token\""));
        assert!(!fixture.host.home.join(".config/app").exists());
        assert!(!fixture.root.join("secrets").exists());
    }
}

#[test]
fn secrets_public_key_form_masks_input_and_reviews_without_writing() {
    use super::{app::Tab, shell::Action};
    let fixture = Fixture::new(true);
    let public = dort_core::secrets::init(&fixture.host).unwrap();
    let keys_path = dort_core::secrets::public_keys_path(&fixture.root);
    let mut app = onboarding_app(&fixture, false);
    super::tests::destination(&mut app, Tab::Files, 80, 24);
    let task = app.activate(Action::Secrets).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Char('s'));
    key(&mut app, KeyCode::Char('p'));
    assert!(render(&app, 80, 24).contains("Public key (starts with age1)"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("Type or paste a public key"));

    type_text(&mut app, "a");
    assert!(render(&app, 48, 14).contains("* (1 character)"));
    type_text(&mut app, "ge1");
    assert!(render(&app, 48, 14).contains("**** (4 characters)"));
    type_text(&mut app, "zxq7m");
    let screen = render(&app, 48, 14);
    assert!(screen.contains("(9 characters)") && !screen.contains("age1zxq7m"));
    key(&mut app, KeyCode::Backspace);
    assert!(render(&app, 48, 14).contains("(8 characters)"));
    key(&mut app, KeyCode::F(1));
    assert!(render(&app, 80, 24).contains("Add a computer"));
    key(&mut app, KeyCode::Esc);
    assert!(render(&app, 80, 24).contains("(8 characters)"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let screen = render(&app, 80, 24);
    assert!(screen.contains("Enter the complete public key") && !screen.contains("age1zxq7"));
    app.key(
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        80,
        24,
    );
    let screen = render(&app, 80, 24);
    assert!(!screen.contains("(8 characters)") && !screen.contains("Invalid input"));

    app.paste_secret_input("not-a-public-key");
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Paste the complete public key") && !screen.contains("not-a-public-key")
    );
    type_text(&mut app, &public);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("Add public key:") && screen.contains(&public));
    assert!(!keys_path.exists());
    key(&mut app, KeyCode::Esc);

    key(&mut app, KeyCode::Char('p'));
    app.paste_secret_input(&public);
    let private = fs::read_to_string(dort_core::secrets::private_key_path(&fixture.host)).unwrap();
    app.paste_secret_input(&private);
    let screen = render(&app, 80, 24);
    assert!(!screen.contains(private.trim()) && !screen.contains("AGE-SECRET-KEY-"));
    assert!(screen.contains("That is a private key. Copy the public key"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(render(&app, 80, 24).contains("This computer's public key"));

    key(&mut app, KeyCode::Char('p'));
    app.paste_secret_input(&format!(" \n{}\n", public.to_ascii_uppercase()));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 120, 30);
    assert!(
        screen.contains("Existing encrypted files stay unchanged.") && screen.contains(&public)
    );
    assert!(!keys_path.exists());
}

#[test]
fn secrets_onboarding_labels_actions_and_imports_without_touching_local_file() {
    use super::{app::Tab, shell::Action};
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(true);
    let target = fixture.host.home.join(".ordinary");
    let cipher = fixture.root.join("secrets/settings.age");
    let marker = "synthetic-credentials-42";
    fs::write(&target, marker).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(fixture.root.join("dort.toml"), "schema = 1\n[[secrets]]\nid = 'fresh'\ntarget = '~/.fresh'\n[[secrets]]\nid = 'settings'\ntarget = '~/.ordinary'\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    super::tests::destination(&mut app, Tab::Files, 80, 24);
    let task = app.activate(Action::Secrets).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Down);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Local file found. No encrypted copy yet.") && !screen.contains("Esc Back"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(render(&app, 80, 24).contains("Local file found"));

    let task = key(&mut app, KeyCode::Char('k')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Your private key unlocks files"));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    let keys = render(&app, 120, 30);
    assert!(
        keys.contains("This computer's public key")
            && keys.contains("Add public key")
            && keys.contains("Esc Back"),
        "{keys}"
    );
    assert!(
        keys.contains("Share only public keys that start with age1.")
            && !keys.contains("AGE-SECRET-KEY"),
        "{keys}"
    );
    assert!(
        keys.contains(
            dort_core::secrets::private_key_path(&fixture.host)
                .to_str()
                .unwrap()
        ),
        "{keys}"
    );
    assert!(
        keys.contains(
            dort_core::secrets::public_keys_path(&fixture.root)
                .to_str()
                .unwrap()
        ),
        "{keys}"
    );
    assert!(
        keys.contains("Choose Add this key so this computer can unlock new saves"),
        "{keys}"
    );
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);

    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Import existing file") && !screen.contains("Edit encrypted copy"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::Char('e')).is_none());
    assert!(app.open_secret_editor.is_none());
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let review = render(&app, 80, 24);
    assert!(
        review.contains("Local file (unchanged)") && review.contains("Create encrypted file"),
        "{review}"
    );
    assert!(
        review.contains("Esc Back") && !review.contains(marker),
        "{review}"
    );
    assert!(app.open_secret_editor.is_none());
    assert!(!cipher.exists());
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Encrypted copy saved. Local file unchanged."));
    assert_eq!(fs::read_to_string(&target).unwrap(), marker);
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(
        fs::read(&cipher)
            .unwrap()
            .starts_with(b"age-encryption.org/v1\n")
    );
    key(&mut app, KeyCode::Esc);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Review deploy")
            && screen.contains("Edit encrypted copy")
            && screen.contains("An encrypted copy exists"),
        "{screen}"
    );
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Deploy secret"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Up);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Create new secret")
            && screen.contains("No local file or encrypted copy yet"),
        "{screen}"
    );
}

#[test]
fn create_retains_input_on_back_then_approves_and_switches_session() {
    use super::shell::{Form, Overlay};
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, false);
    key(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "new-q?repo");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    let report = &app.preview.as_ref().unwrap().text;
    assert!(report.contains("Create local repository") && report.contains("new-q?repo"));
    assert!(!fixture.host.state_dir.exists());
    key(&mut app, KeyCode::Esc);
    assert!(matches!(app.shell.overlay, Some(Overlay::Form(Form::Init))));
    assert_eq!(app.shell.init_draft, "new-q?repo");
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    assert!(app.result.as_ref().unwrap().contains("Operation ID:"));
    assert!(app.shell.overlay.is_none());
    assert_eq!(
        app.repository.as_ref().unwrap(),
        &fixture.root.parent().unwrap().join("new-q?repo")
    );
    assert_eq!(app.origin, "approved create/attach");
    run_task(&mut app, &fixture, refresh);
    assert_eq!(
        app.data
            .as_ref()
            .unwrap()
            .overview
            .as_ref()
            .unwrap()
            .registered,
        Some(true)
    );
    let root = app.repository.as_ref().unwrap();
    assert!(root.join(".git/HEAD").is_file());
    assert_eq!(
        fs::read_to_string(root.join("dort.toml")).unwrap(),
        "schema = 1\n"
    );
    assert_eq!(
        dort_core::local::LocalConfig::load(&fixture.host)
            .unwrap()
            .select_repository(None)
            .unwrap(),
        *root
    );
}

#[test]
fn attachment_uses_shared_bootstrap_and_session_picker_never_persists() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, false);
    let git = app.git.as_ref().unwrap();
    let shared =
        crate::services::BootstrapPreview::prepare(&fixture.host, &fixture.root, git).unwrap();
    let core = dort_core::bootstrap::preview(&fixture.host, &fixture.root, git).unwrap();
    assert_eq!(
        serde_json::to_value(&shared.report).unwrap(),
        serde_json::to_value(&core).unwrap()
    );
    assert!(!shared.report.create);
    let bytes = fs::read(fixture.root.join("dort.toml")).unwrap();
    key(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "repository");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(
        app.preview
            .as_ref()
            .unwrap()
            .text
            .contains("Attach local repository")
    );
    assert!(!fixture.host.state_dir.exists());
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert_eq!(fs::read(fixture.root.join("dort.toml")).unwrap(), bytes);
    let config_before = fs::read(fixture.host.local_config_path()).unwrap();
    let unregistered = fixture.root.parent().unwrap().join("other");
    fs::create_dir(&unregistered).unwrap();
    fs::write(unregistered.join("dort.toml"), "schema=1\n").unwrap();
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::Enter); // exact path form
    type_text(&mut app, "other");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    assert_eq!(app.repository, Some(unregistered));
    assert_eq!(
        app.data
            .as_ref()
            .unwrap()
            .overview
            .as_ref()
            .unwrap()
            .registered,
        Some(false)
    );
    assert_eq!(
        fs::read(fixture.host.local_config_path()).unwrap(),
        config_before
    );
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1); // all repositories
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::Down); // registered active
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.repository.is_none());
    assert_eq!(
        app.data.as_ref().unwrap().repository,
        Some(fixture.root.clone())
    );
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down); // known root, raw identity rather than display parsing
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.repository, Some(fixture.root.clone()));
    assert_eq!(
        fs::read(fixture.host.local_config_path()).unwrap(),
        config_before
    );
}

#[test]
fn invalid_path_missing_git_and_read_errors_preserve_draft_and_old_scope() {
    let fixture = Fixture::new(true);
    let mut app = onboarding_app(&fixture, false);
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::Enter);
    type_text(&mut app, "absent/q?path");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Path not found. Check the path") && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.error.is_none());
    assert_eq!(
        app.data.as_ref().unwrap().repository,
        Some(fixture.root.clone())
    );
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.shell.choose_draft, "absent/q?path");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('p'));
    app.key(
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
        80,
        24,
    );
    type_text(&mut app, "new");
    key(&mut app, KeyCode::Enter); // advance to review button
    app.git = Err("Git missing".into());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.error.as_ref().unwrap().contains("Git missing"));
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.shell.init_draft, "new");
}

#[test]
fn bootstrap_approval_staleness_and_lock_failure_are_visible_without_retry() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, false);
    key(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "new");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    let lock = WriterLock::acquire(&fixture.host).unwrap();
    assert!(run_task(&mut app, &fixture, task).is_none());
    assert!(app.error.as_ref().unwrap().contains("partial effects"));
    assert!(app.preview.is_none());
    assert!(app.repository.is_none());
    drop(lock);
    key(&mut app, KeyCode::Esc);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    fs::create_dir(fixture.root.parent().unwrap().join("new")).unwrap();
    assert!(run_task(&mut app, &fixture, task).is_none());
    assert!(app.error.is_some());
    assert!(
        !fixture
            .root
            .parent()
            .unwrap()
            .join("new/dort.toml")
            .exists()
    );
}

#[test]
fn dry_run_bootstrap_can_never_execute_even_after_mode_toggle() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, true);
    assert!(app.activate(super::shell::Action::PreviewOnly).is_none());
    assert!(app.dry_run && app.interaction_notice.is_some());
    assert!(app.status.contains("--dry-run keeps"));
    key(&mut app, KeyCode::Esc); // dismiss the notice; no task or approval
    key(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "new");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
    assert!(!fixture.root.parent().unwrap().join("new").exists());
}

#[test]
fn shrinking_requires_fresh_removal_confirmation() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    fixture.execute(approve(&mut app));
    app.complete(Ok(fixture.prepare(Request::Unmanage {
        id: "editor".into(),
        mode: UnmanageMode::Remove,
    })));
    app.resize(47, 14);
    assert!(
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 47, 14)
            .is_none()
    );
    app.resize(80, 24);
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    let task = approve(&mut app);
    assert!(app.preview.is_none());
    assert!(fixture.host.home.join(".editor").is_symlink());
    fixture.execute(task);
    assert!(!fixture.host.home.join(".editor").exists());
}

#[test]
fn discovery_marks_ineligible_entries_and_enter_preserves_existing_draft() {
    let fixture = Fixture::new(false);
    let config = fixture.host.home.join(".config");
    fs::create_dir(&config).unwrap();
    let directory = config.join("nvim");
    fs::create_dir(&directory).unwrap();
    let file = directory.join("init.lua");
    fs::write(&file, "ordinary settings\n").unwrap();
    let linked = config.join("hardlink");
    fs::write(&linked, "ordinary settings\n").unwrap();
    fs::hard_link(&linked, config.join("hardlink-peer")).unwrap();
    let symlink = config.join("shortcut");
    std::os::unix::fs::symlink(&file, &symlink).unwrap();
    let mut app = onboarding_app(&fixture, false);
    app.shell.adoption.target = "retained target".into();
    app.shell.adoption.id = "retained-id".into();
    app.shell.adoption.source = "retained/source".into();
    let task = key(&mut app, KeyCode::Char('F')).unwrap();
    run_task(&mut app, &fixture, task);
    app.inventory.candidate_folded = std::sync::Arc::new(super::visibility::Folds::all(false));
    app.inventory.group = None;
    let index = app
        .discovery
        .as_ref()
        .unwrap()
        .report
        .candidates
        .iter()
        .position(|c| c.entry.path == directory)
        .unwrap();
    app.candidate_selected = index;
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let screen = super::tests::render(&app, width, height);
        assert!(screen.contains("Ineligible"), "{width}x{height}: {screen}");
    }
    adopt_selected(&mut app);
    assert!(app.shell.overlay.is_none());
    assert!(
        app.status.contains("Not eligible for adoption"),
        "{}",
        app.status
    );
    assert_eq!(app.shell.adoption.target, "retained target");
    assert_eq!(app.shell.adoption.id, "retained-id");
    assert_eq!(app.shell.adoption.source, "retained/source");
    for path in [&linked, &symlink] {
        app.candidate_selected = app
            .discovery
            .as_ref()
            .unwrap()
            .report
            .candidates
            .iter()
            .position(|c| c.entry.path == *path)
            .unwrap();
        let shot = super::tests::render(&app, 80, 24);
        assert!(
            shot.contains("Ineligible") || shot.contains("Not eligible for adoption"),
            "{shot}"
        );
        adopt_selected(&mut app);
        assert!(app.shell.overlay.is_none());
        assert_eq!(app.shell.adoption.target, "retained target");
        key(&mut app, KeyCode::Esc);
    }
    app.candidate_selected = index;
    key(&mut app, KeyCode::Char('i'));
    assert!(super::tests::render(&app, 140, 40).contains("Folder · header only"));
    key(&mut app, KeyCode::Esc);
    // The directory is now a foldable group. Reopen it before selecting its file.
    key(&mut app, KeyCode::Char('l'));
    app.inventory.group = None;
    app.candidate_selected = app
        .discovery
        .as_ref()
        .unwrap()
        .report
        .candidates
        .iter()
        .position(|c| c.entry.path == file)
        .unwrap();
    assert!(super::tests::render(&app, 80, 24).contains("Eligible"));
    key(&mut app, KeyCode::Enter);
    assert!(app.shell.overlay.is_none());
    assert_eq!(app.shell.adoption.target, "retained target");
    adopt_selected(&mut app);
    assert_eq!(app.shell.adoption.target, file.to_str().unwrap());
    assert!(matches!(
        app.shell.overlay,
        Some(super::shell::Overlay::Form(super::shell::Form::Adopt))
    ));
    assert!(!fixture.host.state_dir.exists());
    assert!(!fixture.host.config_dir.join("dort").exists());
    assert!(directory.is_dir() && file.is_file());
}

#[test]
fn discovery_is_independent_metadata_only_and_keeps_exact_candidate_identity() {
    let fixture = Fixture::new(false);
    fs::write(fixture.host.home.join(".q?config"), "private-body-marker\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    let task = key(&mut app, KeyCode::Char('F')).unwrap();
    run_task(&mut app, &fixture, task);
    let discovery = app.discovery.as_ref().unwrap();
    assert!(discovery.repository.is_none());
    let core = dort_core::discovery::discover(&fixture.host, None).unwrap();
    assert_observation_parity(&discovery.report, &core);
    let screen = super::tests::render(&app, 240, 50);
    assert!(
        screen.contains(".q?config") && screen.contains("Eligible"),
        "selected candidate metadata should be visible"
    );
    assert!(!screen.contains("private-body-marker"));
    adopt_selected(&mut app);
    assert_eq!(
        app.shell.adoption.target,
        fixture.host.home.join(".q?config").to_str().unwrap()
    );
    assert_eq!(app.shell.adoption.id, "q-config");
    assert_eq!(app.shell.adoption.source, "files/.q?config");
    key(&mut app, KeyCode::Esc);
    fs::write(fixture.host.home.join(".aaa"), "ordinary\n").unwrap();
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.candidate_selected, 1);
    fs::remove_file(fixture.host.home.join(".q?config")).unwrap();
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.status.contains("disappeared"));
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}

#[test]
fn wide_candidate_inspection_then_direct_action_opens_exact_draft() {
    let fixture = Fixture::new(false);
    let path = fixture.host.home.join(".wide-candidate");
    fs::write(&path, "ordinary settings\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    app.shell.adoption.target = "retained target".into();
    let task = key(&mut app, KeyCode::Char('F')).unwrap();
    run_task(&mut app, &fixture, task);
    for code in [KeyCode::Enter, KeyCode::PageDown, KeyCode::Home] {
        assert!(
            app.key(KeyEvent::new(code, KeyModifiers::NONE), 140, 40)
                .is_none()
        );
    }
    assert!(app.inventory.details);
    assert_eq!(app.shell.adoption.target, "retained target");
    assert!(
        app.action_reason(super::shell::Action::AdoptSelected)
            .is_none()
    );
    assert!(
        app.key(
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            140,
            40
        )
        .is_none()
    );
    assert!(matches!(
        app.shell.overlay,
        Some(super::shell::Overlay::Form(super::shell::Form::Adopt))
    ));
    assert_eq!(app.shell.adoption.target, path.to_str().unwrap());
    assert_eq!(app.shell.adoption.id, "wide-candidate");
    assert!(app.preview.is_none());
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
    assert_eq!(fs::read_to_string(path).unwrap(), "ordinary settings\n");
}

#[test]
fn discovery_protects_selected_root_and_rejects_invalid_scope_without_fallback() {
    let fixture = Fixture::new(false);
    let root = fixture.host.home.join(".config/repository");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("ordinary"), "ordinary settings\n").unwrap();
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    let unscoped = crate::services::discover(&fixture.host, &local, None).unwrap();
    assert!(
        unscoped
            .report
            .candidates
            .iter()
            .any(|c| c.entry.path.starts_with(&root))
    );
    let scoped = crate::services::discover(&fixture.host, &local, Some(&root)).unwrap();
    assert!(
        scoped
            .report
            .candidates
            .iter()
            .all(|c| !c.entry.path.starts_with(&root))
    );
    assert!(crate::services::discover(&fixture.host, &local, Some(&root.join("absent"))).is_err());
    assert!(
        crate::services::discover(&fixture.host, &local, Some(&root.join("ordinary"))).is_err()
    );
    let fixture = Fixture::new(true);
    fs::remove_dir_all(&fixture.root).unwrap();
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    assert!(crate::services::discover(&fixture.host, &local, None).is_err());
}

fn adoption_fields(app: &mut App, target: &str, id: &str, source: &str) {
    key(app, KeyCode::Char('m'));
    type_text(app, target);
    key(app, KeyCode::Tab);
    type_text(app, id);
    key(app, KeyCode::Tab);
    type_text(app, source); // Enter now requests the read-only combined preview.
    assert!(app.preview.is_none());
}

#[test]
fn adoption_retains_all_input_through_missing_repository_picker_and_attachment() {
    use super::shell::{Form, Overlay};
    let fixture = Fixture::new(false);
    fs::write(fixture.host.home.join(".q?config"), "ordinary settings\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    adoption_fields(&mut app, "~/.q?config", "config", "files/config");
    assert!(!app.quit);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.error.is_some());
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.shell.adoption.target, "~/.q?config");
    app.key(
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
        80,
        24,
    );
    key(&mut app, KeyCode::Enter); // exact path in the short repository dialog
    type_text(&mut app, "repository");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(matches!(
        app.shell.overlay,
        Some(Overlay::Form(Form::Adopt))
    ));
    assert_eq!(app.shell.adoption.source, "files/config");
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
    app.key(
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
        80,
        24,
    );
    type_text(&mut app, "repository");
    let task = submit_path(&mut app);
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert!(app.show_result);
    assert!(key(&mut app, KeyCode::Enter).is_none()); // Done returns to the retained draft.
    assert!(!app.show_result);
    assert!(matches!(
        app.shell.overlay,
        Some(Overlay::Form(Form::Adopt))
    ));
    assert_eq!(app.shell.adoption.id, "config");
    app.shell.adoption.focused = 2;
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let shared = crate::services::adopt_request(
        std::path::Path::new("~/.q?config"),
        "config",
        std::path::Path::new("files/config"),
    );
    let expected = dort_core::planner::plan(
        dort_core::planner::observe(&fixture.host, &fixture.root, &[], shared).unwrap(),
    );
    let super::actions::Pending::Files(plan) = &app.preview.as_ref().unwrap().pending else {
        panic!("file plan")
    };
    assert_observation_parity(plan, &expected);
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    let discover = run_task(&mut app, &fixture, refresh).unwrap();
    assert!(matches!(discover, Task::Discover));
    assert!(run_task(&mut app, &fixture, discover).is_none());
    assert!(app.discovering() && !app.show_result);
    assert!(app.status.contains("Discover refreshed"));
    assert!(fixture.host.home.join(".q?config").is_symlink());
    assert_eq!(
        fs::read_to_string(fixture.root.join("files/config")).unwrap(),
        "ordinary settings\n"
    );
    assert!(app.result.as_ref().unwrap().contains("Operation ID:"));
}

#[test]
fn adoption_blockers_dry_run_and_back_never_write_or_lose_drafts() {
    let fixture = Fixture::new(false);
    fs::write(fixture.host.home.join(".ordinary"), "ordinary settings\n").unwrap();
    let mut app = onboarding_app(&fixture, true);
    app.repository = Some(fixture.root.clone());
    adoption_fields(&mut app, "~/.ordinary", "ordinary", "source"); // existing source
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Source overlaps an existing mapping") && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.error.is_none() && app.preview.is_none());
    app.shell.adoption.source = "files/ordinary".into();
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(!app.preview.as_ref().unwrap().pending.blocked());
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('m'));
    assert_eq!(app.shell.adoption.target, "~/.ordinary");
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
    assert!(!fixture.root.join("files").exists());
    assert!(!fixture.host.home.join(".ordinary").is_symlink());
    // Ordinary policy refusals come from the same core, without any content display.
    for (target, id, source) in [
        ("~/.ssh/key", "key", "files/key"),
        ("~/.ordinary", "bad/id", "files/ordinary"),
        ("~/.ordinary", "ordinary", "../escape"),
    ] {
        let request = crate::services::adopt_request(
            std::path::Path::new(target),
            id,
            std::path::Path::new(source),
        );
        let outcome = actions::perform(
            Task::Files(request),
            &fixture.host,
            Some(fixture.root.clone()),
            |_| Ok(()),
        );
        assert!(match outcome {
            Err(_) => true,
            Ok(Output::Preview(p)) => p.blocked(),
            _ => false,
        });
    }
}

#[test]
fn standalone_check_is_independent_and_preserves_path_profile_drafts_on_errors() {
    use super::{
        app::Tab,
        shell::{Form, Overlay},
    };
    let fixture = Fixture::new(false);
    let manifest = fixture.root.parent().unwrap().join("standalone-q?.toml");
    fs::write(&manifest, "schema=1\n[profiles]\navailable=['extra']\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    app.repository = Some(fixture.root.join("absent")); // independent even of invalid file scope
    key(&mut app, KeyCode::Char('v'));
    type_text(&mut app, "standalone-q?.toml");
    key(&mut app, KeyCode::Enter); // path -> explicit Check button
    assert!(app.check.is_none() && !app.quit);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.tab == Tab::Checks);
    let (report, standalone) = app.check.as_ref().unwrap();
    assert!(*standalone && report.active_profiles.contains("base"));
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    let expected =
        crate::services::check_manifest(&fixture.host, &local, manifest.clone(), &[]).unwrap();
    assert_eq!(
        serde_json::to_value(&**report).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    assert!(
        !serde_json::to_string(&**report)
            .unwrap()
            .contains("choices")
    ); // CLI JSON unchanged
    let screen = super::tests::render(&app, 160, 40);
    assert!(screen.contains("standalone manifest") && screen.contains("Tool dependency order"));
    key(&mut app, KeyCode::Char('v'));
    let task = app
        .key(
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
            80,
            24,
        )
        .unwrap();
    run_task(&mut app, &fixture, task);
    assert!(matches!(app.shell.overlay, Some(Overlay::Profiles(_))));
    key(&mut app, KeyCode::Down); // extra
    key(&mut app, KeyCode::Char(' ')); // toggle only; Enter applies from this row
    key(&mut app, KeyCode::Down); // another row, never a footer focus stop
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.shell.check_profiles, ["extra"]);
    assert!(app.requested_profiles.is_empty());
    assert!(matches!(
        app.shell.overlay,
        Some(Overlay::Form(Form::Check))
    ));
    assert!(
        app.check
            .as_ref()
            .unwrap()
            .0
            .active_profiles
            .contains("extra")
    );
    fs::write(&manifest, "malformed").unwrap();
    app.shell.manifest_focused = 0;
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("Invalid TOML") && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.error.is_none());
    assert_eq!(app.shell.manifest_draft, "standalone-q?.toml");
    assert_eq!(app.shell.check_profiles, ["extra"]);
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}

#[test]
fn temporary_profile_picker_opens_with_an_inactive_dependency() {
    let fixture = Fixture::new(true);
    fs::write(fixture.root.join("dort.toml"), "schema=1\n[profiles]\navailable=['work']\n[[tools]]\nid='formatter'\nbinary='formatter'\nprofiles=['work']\n[tools.install]\nprovider='brew'\npackage='formatter'\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\nrequires=['formatter']\n").unwrap();
    let config = fs::read(fixture.host.local_config_path()).unwrap();
    let mut app = onboarding_app(&fixture, false);
    let task = key(&mut app, KeyCode::Char('T')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(matches!(
        app.shell.overlay,
        Some(super::shell::Overlay::Profiles(_))
    ));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char(' '));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert_eq!(app.requested_profiles, ["work"]);
    assert_eq!(fs::read(fixture.host.local_config_path()).unwrap(), config);
    assert!(!fixture.host.home.join(".editor").exists());
}

#[test]
fn temporary_profiles_are_mandatory_union_and_drive_full_inventory_and_plans() {
    use super::shell::Overlay;
    let fixture = Fixture::new(true);
    fs::write(fixture.root.join("dort.toml"), "schema=1\n[profiles]\navailable=['defaults','platform','local','extra']\ndefault=['defaults']\n[profiles.platform]\nlinux=['platform']\n[[files]]\nid='extra'\nsource='source'\ntarget='~/.extra'\nmode='link'\nprofiles=['extra']\n").unwrap();
    let config_path = fixture.host.local_config_path();
    let config = fs::read_to_string(&config_path)
        .unwrap()
        .replace("active_profiles = []", "active_profiles = ['local']");
    fs::write(&config_path, &config).unwrap();
    let mut app = onboarding_app(&fixture, false);
    assert_eq!(app.data.as_ref().unwrap().managed[0].state, "Not selected");
    let task = key(&mut app, KeyCode::Char('T')).unwrap();
    run_task(&mut app, &fixture, task);
    let Overlay::Profiles(picker) = app.shell.overlay.as_ref().unwrap() else {
        panic!("profiles")
    };
    assert_eq!(
        picker
            .report
            .choices
            .mandatory
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["base", "defaults", "local", "platform"]
    );
    let screen = super::tests::render(&app, 48, 14);
    assert!(screen.contains("› [x] base") && screen.contains("Mandatory"));
    key(&mut app, KeyCode::Char(' ')); // base cannot be removed
    let Overlay::Profiles(picker) = app.shell.overlay.as_ref().unwrap() else {
        panic!("profiles")
    };
    assert!(picker.requested.is_empty());
    key(&mut app, KeyCode::Down); // defaults
    key(&mut app, KeyCode::Down); // extra
    key(&mut app, KeyCode::Char(' '));
    for _ in 0..3 {
        key(&mut app, KeyCode::Down);
    } // Rows only; Enter applies without focusing a button.
    assert!(super::tests::has_action(&app, "Apply additions"));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert_eq!(app.requested_profiles, ["extra"]);
    assert_eq!(app.data.as_ref().unwrap().files[0].0, "extra");
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let super::actions::Pending::Files(plan) = &app.preview.as_ref().unwrap().pending else {
        panic!("files")
    };
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    let expected = dort_core::planner::plan(
        crate::services::observe(
            &fixture.host,
            &local,
            None,
            &["extra".into()],
            Request::Apply,
        )
        .unwrap(),
    );
    assert_observation_parity(plan, &expected);
    assert!(plan.inputs.active_profiles.contains("extra"));
    key(&mut app, KeyCode::Esc);
    let task = key(&mut app, KeyCode::Char('C')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(
        app.check
            .as_ref()
            .unwrap()
            .0
            .active_profiles
            .contains("extra")
    );
    // Returning to even the same registered root invalidates optional scope additions.
    key(&mut app, KeyCode::Char('p'));
    key(&mut app, KeyCode::Down);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.requested_profiles.is_empty() && app.check.is_none());
    assert_eq!(fs::read_to_string(&config_path).unwrap(), config);
    assert!(
        crate::services::check_manifest(
            &fixture.host,
            &local,
            fixture.root.join("dort.toml"),
            &["unknown".into()]
        )
        .is_err()
    );
    assert!(!fixture.host.home.join(".extra").exists());
}

fn choose_action(app: &mut App, query: &str) {
    let action = match query {
        "delete managed link: enter" => super::shell::Action::RemoveId,
        "keep local file: enter" => super::shell::Action::KeepId,
        other => panic!("unknown action {other}"),
    };
    assert!(app.activate(action).is_none());
}

#[test]
fn file_search_is_text_only_and_never_narrows_approved_apply() {
    let fixture = Fixture::new(true);
    fs::write(fixture.root.join("second"), "other ordinary settings\n").unwrap();
    let mut manifest = fs::read_to_string(fixture.root.join("dort.toml")).unwrap();
    manifest.push_str("[[files]]\nid='second'\nsource='second'\ntarget='~/.second'\nmode='link'\n");
    fs::write(fixture.root.join("dort.toml"), manifest).unwrap();
    let mut app = onboarding_app(&fixture, false);
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "q?/");
    assert!(!app.quit && app.visible_file_rows().is_empty());
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.inventory.managed.query, "q?/");
    assert!(!app.inventory.managed.editing);
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let preview = app.preview.as_ref().unwrap();
    assert!(preview.text.contains("The preview shows what runs"));
    let super::actions::Pending::Files(plan) = &preview.pending else {
        panic!("plan")
    };
    assert_eq!(plan.files.len(), 2);
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert!(
        fixture.host.home.join(".editor").is_symlink()
            && fixture.host.home.join(".second").is_symlink()
    );
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1);
    assert!(app.result.as_ref().unwrap().contains("Operation ID:"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.visible_file_rows(), [0, 1]);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "second");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.selected, 1);
    assert_eq!(app.visible_file_rows(), [1]);
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.selected, 1);
    assert_eq!(app.inventory.managed.query, "second");
    key(&mut app, KeyCode::Enter); // compact details
    let screen = super::tests::render(&app, 80, 30);
    assert!(screen.contains("Source") && screen.contains("Linked"));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    let refresh = run_task(&mut app, &fixture, task).unwrap();
    run_task(&mut app, &fixture, refresh);
    assert!(
        app.result
            .as_ref()
            .unwrap()
            .contains("Everything is up to date")
    );
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1);
}

#[test]
fn exact_id_forms_can_keep_or_delete_a_mapping_outside_the_display_filter() {
    use super::shell::{Form, Overlay};
    for remove in [false, true] {
        let fixture = Fixture::new(true);
        let mut app = App::new(false);
        app.complete(Ok(fixture.prepare(Request::Apply)));
        fixture.execute(approve(&mut app));
        let mut app = onboarding_app(&fixture, false);
        super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
        key(&mut app, KeyCode::Char('/'));
        type_text(&mut app, "not-editor");
        key(&mut app, KeyCode::Esc);
        assert!(key(&mut app, KeyCode::Char('k')).is_none()); // no hidden selected operation
        assert!(app.preview.is_none());
        choose_action(
            &mut app,
            if remove {
                "delete managed link: enter"
            } else {
                "keep local file: enter"
            },
        );
        assert!(matches!(
            app.shell.overlay,
            Some(Overlay::Form(Form::KeepId | Form::RemoveId))
        ));
        type_text(&mut app, "editor");
        key(&mut app, KeyCode::Enter);
        let task = key(&mut app, KeyCode::Enter).unwrap();
        run_task(&mut app, &fixture, task);
        let task = approve(&mut app);
        let refresh = run_task(&mut app, &fixture, task).unwrap();
        run_task(&mut app, &fixture, refresh);
        assert_eq!(fixture.host.home.join(".editor").exists(), !remove);
        assert!(!fixture.host.home.join(".editor").is_symlink());
        assert_eq!(
            fs::read_to_string(fixture.root.join("source")).unwrap(),
            "ordinary settings\n"
        );
        assert!(app.data.as_ref().unwrap().files.is_empty());
        assert!(app.result.as_ref().unwrap().contains("Operation ID:"));
    }
}

#[test]
fn candidate_search_retains_raw_selection_and_does_not_change_manual_drafts() {
    let fixture = Fixture::new(false);
    fs::write(fixture.host.home.join(".aaa"), "ordinary\n").unwrap();
    fs::write(fixture.host.home.join(".q?config"), "ordinary\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    let task = key(&mut app, KeyCode::Char('F')).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "q?");
    key(&mut app, KeyCode::Esc);
    let selected = app.candidate_selected;
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.candidate_selected, selected);
    assert_eq!(app.visible_file_rows(), [selected]);
    adopt_selected(&mut app);
    assert!(app.shell.adoption.target.ends_with(".q?config"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.visible_file_rows().len(), 2);
    key(&mut app, KeyCode::Char('m'));
    assert!(app.shell.adoption.target.ends_with(".q?config"));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
}

#[test]
fn failed_profile_union_leaves_prior_scope_and_invalid_inventory_is_not_empty_success() {
    let fixture = Fixture::new(false);
    fs::write(
        fixture.root.join("dort.toml"),
        "schema=1\n[profiles]\navailable=['extra']\n",
    )
    .unwrap();
    let mut app = onboarding_app(&fixture, false);
    app.repository = Some(fixture.root.clone());
    let task = key(&mut app, KeyCode::Char('T')).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char(' ')); // extra
    // Revalidate on Apply: a later manifest edit makes the requested name unknown.
    fs::write(fixture.root.join("dort.toml"), "schema=1\n").unwrap();
    key(&mut app, KeyCode::Down);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("extra")
            && screen.contains("Needs attention")
            && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.error.is_none() && app.requested_profiles.is_empty());
    key(&mut app, KeyCode::Esc); // picker -> destination
    fs::write(fixture.root.join("dort.toml"), "bad manifest").unwrap();
    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    assert!(data.files_error.is_some() && data.history_error.is_none());
    app.complete(Ok(Output::Data(data)));
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    assert!(super::tests::render(&app, 80, 24).contains("Could not read files"));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
}

#[test]
fn structural_check_reports_dependencies_and_capability_limits_without_observing_sources() {
    let fixture = Fixture::new(false);
    fs::write(
        fixture.root.join("dort.toml"),
        include_str!("../../../examples/dort.toml"),
    )
    .unwrap();
    let report = crate::services::check_manifest(
        &fixture.host,
        &Default::default(),
        fixture.root.join("dort.toml"),
        &["dev".into()],
    )
    .unwrap();
    let output = Output::Checked {
        report: Box::new(report),
        standalone: true,
    };
    let Output::Checked { report, standalone } = &output else {
        panic!("structural report")
    };
    assert!(*standalone && report.selected_tools == 3 && report.selected_files == 2);
    assert_eq!(report.tool_dependency_order, ["git", "node", "pi"]);
    assert!(
        report
            .unsupported_capabilities
            .iter()
            .any(|s| s.contains("generated file") && s.contains("Files / Generated"))
    );
    assert!(
        report
            .unsupported_capabilities
            .iter()
            .any(|s| s.contains("example-secret") && s.contains("Files / Secrets"))
    );
    assert!(!report.filesystem_and_tools_inspected);
    let mut app = App::new(false);
    app.complete(Ok(output));
    let screen = super::tests::render(&app, 160, 40);
    assert!(screen.contains("Declarations are valid"));
    assert!(screen.contains("generated file"), "{screen}");
    assert!(screen.contains("Generated"), "{screen}");
    assert!(screen.contains("Secret"), "{screen}");
    assert!(!fixture.root.join("templates").exists() && !fixture.root.join("secrets").exists());
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}

#[test]
fn overview_summary_counts_match_the_shared_full_scope_plan_without_creating_state() {
    let fixture = Fixture::new(false);
    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    let plan = dort_core::planner::plan(
        crate::services::observe(
            &fixture.host,
            &local,
            Some(&fixture.root),
            &[],
            Request::Apply,
        )
        .unwrap(),
    );
    let observation = data.overview.as_ref().unwrap();
    assert_eq!(observation.registered, Some(false));
    assert_eq!(observation.registry_count, Some(0));
    let counts = observation.files.as_ref().unwrap();
    use dort_core::planner::Outcome;
    assert_eq!(
        counts.linked,
        plan.files
            .iter()
            .filter(|f| matches!(f.outcome, Outcome::NoOp))
            .count()
    );
    assert_eq!(
        counts.changes,
        plan.files
            .iter()
            .filter(|f| matches!(f.outcome, Outcome::Change))
            .count()
    );
    assert_eq!(
        counts.blocked,
        plan.files
            .iter()
            .filter(|f| matches!(f.outcome, Outcome::Blocked))
            .count()
    );
    assert_eq!(counts.plan_blocked, plan.has_blockers());
    assert_eq!(
        counts.linked + counts.changes + counts.blocked,
        data.managed.len()
    );
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}
#[test]
fn malformed_manifest_errors_never_render_source_lines() {
    let fixture = Fixture::new(false);
    fs::write(
        fixture.root.join("dort.toml"),
        "schema = 'private-body-marker'\n",
    )
    .unwrap();
    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    assert!(data.overview.as_ref().unwrap().files.is_none());
    assert!(data.files_error.as_ref().unwrap().contains("Invalid TOML"));
    assert!(
        !data
            .files_error
            .as_ref()
            .unwrap()
            .contains("private-body-marker")
    );
    let error = dort_core::Manifest::parse("schema = 'private-body-marker'")
        .err()
        .unwrap();
    assert!(
        !actions::exit_error(error)
            .to_string()
            .contains("private-body-marker")
    );
    let mut app = onboarding_app(&fixture, false);
    let task = Task::Check {
        manifest: Some(fixture.root.join("dort.toml")),
        requested: vec![],
    };
    run_task(&mut app, &fixture, task);
    let screen = super::tests::render(&app, 120, 40);
    assert!(screen.contains("Invalid TOML") && !screen.contains("private-body-marker"));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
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
    super::tests::destination(&mut app, super::app::Tab::Checks, 80, 24);
    let task = key(&mut app, KeyCode::Char('j')).unwrap();
    run_task(&mut app, &fixture, task);
    let report = app.diagnostics.as_ref().unwrap();
    let local = dort_core::local::LocalConfig::load(&fixture.host).unwrap();
    assert_eq!(
        serde_json::to_value(report.registry.as_ref().unwrap()).unwrap(),
        serde_json::to_value(crate::services::doctor(&fixture.host, &local)).unwrap()
    );
    assert_eq!(*report.history.as_ref().unwrap(), (0, 0));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
    let text = super::tests::render(&app, 140, 45);
    assert!(text.contains("Diagnostics | Dort") && text.contains("Blocked writes: 0"));
    assert!(text.contains("Session file root:") && text.contains("Files shows live state"));
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
    assert!(matches!(task, Task::Diagnostics));
    run_task(&mut app, &fixture, task);
    fs::create_dir_all(&fixture.host.config_dir).unwrap();
    fs::write(
        fixture.host.local_config_path(),
        "secret='private-config-body-marker' invalid",
    )
    .unwrap();
    run_task(&mut app, &fixture, Task::Diagnostics);
    let text = super::tests::render(&app, 140, 45);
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
    app.tab = super::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    let rows = dort_core::journal::diagnose(&fixture.host).unwrap();
    assert_eq!(app.data.as_ref().unwrap().history.len(), 2);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].repository_id, rows[1].repository_id);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, &rows[1].transaction_id);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.history_selection().unwrap().transaction_id,
        rows[1].transaction_id
    );
    assert!(super::tests::render(&app, 140, 40).contains(&rows[1].repository_id));
    assert!(
        matches!(key(&mut app, KeyCode::Char('b')), Some(Task::Rollback(r,t)) if r == rows[1].repository_id && t == rows[1].transaction_id)
    );
}

#[test]
fn recovery_lock_failure_needs_new_preview_and_confirmation_not_replayed_approval() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    run_task(&mut app, &fixture, Task::Files(Request::Apply));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    app.tab = super::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    key(&mut app, KeyCode::Enter);
    let task = key(&mut app, KeyCode::Char('b')).unwrap();
    run_task(&mut app, &fixture, task);
    let text = &app.preview.as_ref().unwrap().text;
    assert!(text.contains("History head:") && text.contains("Paths:"));
    let task = approve(&mut app);
    let lock = WriterLock::acquire(&fixture.host).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.error.as_ref().unwrap().contains("partial effects"));
    assert!(app.preview.is_none() && app.retry.is_none());
    assert!(fixture.host.home.join(".editor").is_symlink());
    drop(lock);
    let task = key(&mut app, KeyCode::Char('h')).unwrap();
    run_task(&mut app, &fixture, task);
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
fn preview_read_retry_keeps_intent_but_reads_new_state_before_any_approval() {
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
    assert!(!super::tests::render(&app, 120, 35).contains("private-value-marker"));
    fs::write(fixture.root.join("dort.toml"), old).unwrap();
    let task = key(&mut app, KeyCode::Char('R')).unwrap();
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
        app.tab = super::app::Tab::Recovery;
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
    app.tab = super::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    assert_eq!(app.history_selection().unwrap().journal_schema, Some(1));
    let task = key(&mut app, KeyCode::Char('b')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(
        app.preview
            .as_ref()
            .unwrap()
            .text
            .contains("Roll back operation")
    );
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
fn malformed_journal_tail_is_a_global_blocker_not_a_recovery_permission() {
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
    app.tab = super::app::Tab::Recovery;
    run_task(&mut app, &fixture, Task::History);
    assert!(app.history_selection().unwrap().problem.is_some());
    assert!(app.history_selection().unwrap().blocks_writes());
    for c in ['b', 's', 'x'] {
        assert!(key(&mut app, KeyCode::Char(c)).is_none());
    }
    assert!(app.preview.is_none());
    assert!(fixture.host.home.join(".editor").is_symlink());
    assert_eq!(
        fs::read_to_string(transaction.join("999999.json")).unwrap(),
        "deliberately malformed fixture tail"
    );
}

#[test]
fn create_profile_and_map_existing_repository_file_without_deploying() {
    use super::tests::click_label;
    let fixture = Fixture::new(true);
    let manifest_path = fixture.root.join("dort.toml");
    let original = fs::read(&manifest_path).unwrap();
    let mut app = onboarding_app(&fixture, false);
    let save = |app: &mut App| {
        let read = key(app, KeyCode::Enter).unwrap();
        run_task(app, &fixture, read);
        let write = super::tests::approve_ready(app, 80, 24).unwrap();
        if let Some(refresh) = run_task(app, &fixture, write) {
            run_task(app, &fixture, refresh);
        }
        key(app, KeyCode::Esc);
    };
    assert!(click_label(&mut app, 100, 24, "s Profiles").is_none());
    assert!(click_label(&mut app, 100, 24, "n New profile").is_none());
    type_text(&mut app, "work");
    let form = super::tests::render(&app, 80, 24);
    assert!(form.contains("Default for all hosts") && form.contains("Default on macOS"));
    assert!(form.contains("[ ] Off") && !form.contains("Existing name"));
    // Space toggles the focused default without typing a value.
    key(&mut app, KeyCode::Tab);
    super::tests::render(&app, 80, 24); // The strip reflects the field focused last frame.
    assert!(
        super::tests::render(&app, 80, 24)
            .lines()
            .last()
            .unwrap()
            .contains("Space Toggle")
    );
    key(&mut app, KeyCode::Char(' '));
    assert!(super::tests::render(&app, 80, 24).contains("[x] On"));
    key(&mut app, KeyCode::Char(' '));
    assert!(key(&mut app, KeyCode::F(1)).is_none());
    let help = super::tests::render(&app, 80, 24);
    assert!(help.contains("Create profile") && help.contains("Enter a new name such as work"));
    assert!(help.contains("optional profile"));
    assert!(key(&mut app, KeyCode::F(1)).is_none());
    save(&mut app);
    assert_ne!(fs::read(&manifest_path).unwrap(), original);
    key(&mut app, KeyCode::Char('f'));
    assert!(click_label(&mut app, 100, 24, "n Add file mapping").is_none());
    for (i, text) in ["work-file", "source", "~/.work"].into_iter().enumerate() {
        if i > 0 {
            key(&mut app, KeyCode::Tab);
        }
        type_text(&mut app, text);
    }
    click_label(&mut app, 80, 24, "Profiles (blank uses base)");
    click_label(&mut app, 80, 24, "work");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    save(&mut app);
    let manifest =
        dort_core::Manifest::parse(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    assert!(manifest.profiles.available.contains(&"work".into()));
    let file = manifest.files.iter().find(|f| f.id == "work-file").unwrap();
    assert_eq!(file.profiles, ["work"]);
    assert!(!fixture.host.home.join(".work").exists());
    assert!(
        app.data
            .as_ref()
            .unwrap()
            .managed
            .iter()
            .any(|row| row.id == "work-file" && row.state == "Not selected")
    );
}

#[test]
fn profile_edit_rename_and_delete_use_the_selected_name() {
    use super::tests::click_label;
    use dort_core::platform::Platform;
    let f = Fixture::new(true);
    let path = f.root.join("dort.toml");
    fs::write(&path, "schema=1\n[profiles]\navailable=['unused', 'work']\n[profiles.platform]\nlinux=['work']\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\nprofiles=['work']\n").unwrap();
    let mut app = onboarding_app(&f, false);
    assert!(click_label(&mut app, 140, 24, "s Profiles").is_none());
    let base = super::tests::render(&app, 140, 24);
    assert!(base.contains("base: On (always on)") && !base.contains("Delete profile"));
    let pick = |app: &mut App, name, label| {
        assert!(click_label(app, 140, 24, name).is_none());
        click_label(app, 140, 24, label)
    };
    let save = |app: &mut App, read| {
        let before = fs::read(&path).unwrap();
        run_task(app, &f, read);
        assert_eq!(fs::read(&path).unwrap(), before);
        let write = super::tests::approve_ready(app, 80, 24).unwrap();
        if let Some(refresh) = run_task(app, &f, write) {
            run_task(app, &f, refresh);
        }
        key(app, KeyCode::Esc);
        dort_core::Manifest::parse(&fs::read_to_string(&path).unwrap()).unwrap()
    };

    assert!(pick(&mut app, "work: On", "e Edit profile defaults").is_none());
    assert_eq!(
        app.shell.configuration.as_ref().unwrap().fields(),
        [
            ("Default for all hosts", "Off"),
            ("Default on macOS", "Off"),
            ("Default on Linux", "On"),
        ]
    );
    // Focus starts on the first row. Space flips it and leaves the others alone.
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(
        app.shell.configuration.as_ref().unwrap().fields()[0],
        ("Default for all hosts", "On")
    );
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char(' '));
    let read = key(&mut app, KeyCode::Enter).unwrap();
    let manifest = save(&mut app, read);
    assert_eq!(manifest.profiles.platform[&Platform::Macos], ["work"]);
    assert_eq!(manifest.profiles.platform[&Platform::Linux], ["work"]);
    assert_eq!(manifest.files[0].profiles, ["work"]);

    assert!(pick(&mut app, "work: On", "R Rename profile").is_none());
    assert_eq!(
        app.shell.configuration.as_ref().unwrap().fields(),
        [("New name for work", "")]
    );
    type_text(&mut app, "dev");
    // Rename uses the defaults at review time, not the earlier picker snapshot.
    let current = fs::read_to_string(&path).unwrap();
    let changed = current.replace("linux=[\"work\"]", "linux=[]");
    assert_ne!(changed, current);
    fs::write(&path, changed).unwrap();
    let read = key(&mut app, KeyCode::Enter).unwrap();
    let manifest = save(&mut app, read);
    assert_eq!(manifest.profiles.platform[&Platform::Macos], ["dev"]);
    assert!(manifest.profiles.platform[&Platform::Linux].is_empty());
    assert_eq!(manifest.files[0].profiles, ["dev"]);

    let read = pick(&mut app, "unused: Off", "d Delete profile").unwrap();
    let manifest = save(&mut app, read);
    assert_eq!(manifest.profiles.available, ["dev"]);
    assert!(!f.host.home.join(".editor").exists());
}

#[test]
fn managed_edit_keeps_unchanged_files_and_away_from_generic_retry() {
    use super::tests::{approve_ready, click_label, render};
    let f = Fixture::new(true);
    let path = f.root.join("dort.toml");
    let original = "schema=1\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n[files.overrides]\n\n[[files]]\nid='other'\nsource='other'\ntarget='~/.other'\nmode='link'\n[files.overrides]\n\n[profiles]\navailable=['work']\n";
    fs::write(&path, original).unwrap();
    let mut app = onboarding_app(&f, false);
    key(&mut app, KeyCode::Char('f'));
    click_label(&mut app, 80, 24, "Enter Details");
    click_label(&mut app, 80, 24, "e Edit file mapping");
    let submit = |app: &mut App| {
        let task = key(app, KeyCode::Enter).unwrap();
        run_task(app, &f, task);
    };
    submit(&mut app);
    let screen = render(&app, 80, 24);
    assert!(screen.contains("No changes to this mapping."), "{screen}");
    assert!(app.preview.is_none() && app.error.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    click_label(&mut app, 80, 24, "Repository source");
    for _ in 0..6 {
        key(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "../bad");
    submit(&mut app);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("source must be repository-relative") && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.preview.is_none() && app.error.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    for _ in 0..6 {
        key(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "source");
    click_label(&mut app, 80, 24, "Linux source");
    type_text(&mut app, "source");
    submit(&mut app);
    assert!(app.preview.is_some());
    let approved = approve_ready(&mut app, 80, 24).unwrap();
    run_task(&mut app, &f, approved);
    let saved = dort_core::Manifest::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        saved.files[0].overrides[&Platform::Linux],
        PathBuf::from("source")
    );
    assert!(saved.files[1].overrides.is_empty());
}

#[test]
fn managed_edit_shows_stale_profile_and_tool_errors_in_a_compact_form() {
    use super::tests::{click_label, render};
    let f = Fixture::new(true);
    let path = f.root.join("dort.toml");
    let original = "schema=1\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n[profiles]\navailable=['work']\n";
    let initial = original.replace("available=['work']", "available=['work', 'typo']")
        + "[[tools]]\nid='missing'\nbinary='missing'\n[tools.install]\nprovider='brew'\npackage='missing'\n";
    fs::write(&path, initial).unwrap();
    let mut app = onboarding_app(&f, false);
    key(&mut app, KeyCode::Char('f'));
    click_label(&mut app, 80, 24, "Enter Details");
    click_label(&mut app, 80, 24, "e Edit file mapping");
    click_label(&mut app, 80, 24, "Profiles (blank uses base)");
    click_label(&mut app, 80, 24, "base");
    click_label(&mut app, 80, 24, "typo");
    key(&mut app, KeyCode::Enter);
    click_label(&mut app, 80, 24, "Required tools");
    click_label(&mut app, 80, 24, "missing");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    fs::write(&path, original).unwrap();
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, task);

    let screen = render(&app, 48, 14);
    assert!(screen.contains("unknown profile typo"), "{screen}");
    assert!(screen.contains("unknown required tool missing"), "{screen}");
    assert!(
        screen.contains("Required tools") && !screen.contains("Try again"),
        "{screen}"
    );
    assert!(app.preview.is_none() && app.error.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    key(&mut app, KeyCode::F(3));
    let details = render(&app, 48, 14);
    assert!(
        details.contains("unknown required tool missing"),
        "{details}"
    );
    key(&mut app, KeyCode::F(3));
    click_label(&mut app, 48, 14, "Required tools");

    click_label(&mut app, 48, 14, "missing");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::BackTab);
    key(&mut app, KeyCode::Enter);
    click_label(&mut app, 48, 14, "typo");
    click_label(&mut app, 48, 14, "work");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &f, task);
    assert!(app.preview.is_some());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn scope_header_switches_while_browsing_and_feedback_stays_with_its_page() {
    use super::tests::{click_label, render};
    let f = Fixture::new(true);
    let mut app = onboarding_app(&f, false);
    app.status = "Repository check finished.".into();
    let overview = render(&app, 64, 18);
    let rows: Vec<_> = overview.lines().collect();
    assert!(
        rows.iter()
            .take(2)
            .any(|line| line.contains("Repo: repository") && line.contains("Profiles: base")),
        "{overview}"
    );
    assert!(
        rows[rows.len() - 2].contains("Repository check finished."),
        "{overview}"
    );
    assert!(click_label(&mut app, 64, 18, "Profiles: base").is_none());
    let profile = render(&app, 64, 18);
    assert!(profile.contains("Overview / Profiles"));
    assert!(!profile.contains("Repository check finished."));
    key(&mut app, KeyCode::Char('f'));
    let event = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(app.key(event, 80, 24).is_none());
    assert!(render(&app, 80, 24).contains("Choose repository"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('o'));
    let review = key(&mut app, KeyCode::Char('3')).unwrap();
    run_task(&mut app, &f, review);
    app.key(event, 80, 24);
    assert!(app.preview.is_some() && app.shell.overlay.is_none());
}

#[test]
fn contextual_workflows_remain_reachable_after_resize() {
    use super::tests::{click_label, render};
    let f = Fixture::new(true);
    let mut app = onboarding_app(&f, false);
    let overview = render(&app, 48, 14);
    let footer = overview.lines().last().unwrap();
    assert!(
        footer.contains("e Env plan") && footer.contains("s Profiles"),
        "{overview}"
    );
    assert!(click_label(&mut app, 48, 14, "s Profiles").is_none());
    let profiles = render(&app, 48, 14);
    assert!(
        profiles.contains("Overview / Profiles") && profiles.contains("n New profile"),
        "{profiles}"
    );
    assert!(click_label(&mut app, 48, 14, "n New profile").is_none());
    assert!(render(&app, 48, 14).contains("Profile name"));

    key(&mut app, KeyCode::Char('f'));
    assert!(click_label(&mut app, 48, 14, "n Add").is_none());
    assert!(render(&app, 48, 14).contains("Add file mapping"));
    key(&mut app, KeyCode::Esc);
    assert!(click_label(&mut app, 48, 14, "Enter Details").is_none());
    assert!(click_label(&mut app, 48, 14, "e Edit mapping").is_none());
    let form = render(&app, 140, 40);
    assert!(
        form.contains("Edit file mapping") && form.contains(".editor"),
        "{form}"
    );
    assert!(!f.host.home.join(".editor").exists());

    key(&mut app, KeyCode::Char('t'));
    key(&mut app, KeyCode::F(2));
    let labels: Vec<_> = app
        .more
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.action.label)
        .collect();
    for label in [
        "Clone repository",
        "Create or attach",
        "Review environment",
        "Saved profiles",
        "Create profile",
        "Edit profile defaults",
        "Rename profile",
        "Delete profile",
        "Add file mapping",
        "Edit file mapping",
        "Environment check",
        "Review environment resume",
        "Abandon environment run",
        "Repair unregistered manifest",
    ] {
        assert!(
            !labels.contains(&label),
            "{label} leaked into Tools' F2 menu"
        );
    }
}

#[test]
fn saved_profiles_requires_review_then_reopens_from_local_configuration() {
    let f = Fixture::new(true);
    let manifest = f.root.join("dort.toml");
    fs::write(&manifest, "schema=1\n[profiles]\navailable=['work']\ndefault=['work']\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\nprofiles=['work']\n").unwrap();
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(actions::load(&f.host, None).unwrap())));
    let show = |app: &mut App| super::tests::click_label(app, 100, 24, "s Profiles");
    assert!(show(&mut app).is_none());
    assert!(super::tests::render(&app, 80, 24).contains("work: On (repository default)"));
    key(&mut app, KeyCode::Down);
    assert!(key(&mut app, KeyCode::Char('s')).is_none());
    key(&mut app, KeyCode::End);
    let preview = key(&mut app, KeyCode::Enter).unwrap();
    let original = fs::read(f.host.local_config_path()).unwrap();
    let pending = actions::perform(preview, &f.host, None, |_| Ok(())).unwrap();
    app.complete(Ok(pending));
    assert!(super::tests::render(&app, 80, 24).contains("profile choice"));
    assert_eq!(fs::read(f.host.local_config_path()).unwrap(), original);
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    f.execute(task);
    let mut reopened = App::new(false);
    reopened.complete(Ok(Output::Data(actions::load(&f.host, None).unwrap())));
    assert!(show(&mut reopened).is_none());
    assert!(super::tests::render(&reopened, 80, 24).contains("work: Off (saved choice)"));
    assert!(!f.host.home.join(".editor").exists());
}

#[test]
fn clone_form_review_registers_without_creating_home_link() {
    let f = Fixture::new(false);
    fs::remove_dir(f.root.join(".git")).unwrap();
    let git = crate::environment::resolve_git().unwrap();
    let run = |args: &[&str]| {
        assert!(
            std::process::Command::new(&git)
                .current_dir(&f.root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    run(&["init", "-q"]);
    run(&["add", "."]);
    run(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "manifest",
    ]);
    let clone = f.root.with_file_name("clone");
    let mut app = App::new(false);
    app.git = Ok(git);
    app.complete(Ok(Output::Data(actions::load(&f.host, None).unwrap())));
    assert!(super::tests::click_label(&mut app, 80, 24, "l Clone repository").is_none());
    type_text(&mut app, f.root.to_str().unwrap());
    key(&mut app, KeyCode::Tab);
    type_text(&mut app, clone.to_str().unwrap());
    let task = key(&mut app, KeyCode::Enter).unwrap();
    app.complete(Ok(
        actions::perform(task, &f.host, None, |_| Ok(())).unwrap()
    ));
    assert!(
        app.preview
            .as_ref()
            .unwrap()
            .text
            .contains("register and select")
    );
    assert!(!clone.exists());
    assert!(!f.host.local_config_path().exists());
    f.execute(super::tests::approve_ready(&mut app, 80, 24).unwrap());
    assert!(clone.join(".git").is_dir());
    assert_eq!(
        dort_core::local::LocalConfig::load(&f.host)
            .unwrap()
            .select_repository(None)
            .unwrap(),
        clone
    );
    assert!(!f.host.home.join(".editor").exists());
}

#[test]
fn unregistered_manifest_repair_opens_a_draft_and_requires_diff_approval() {
    let f = Fixture::new(false);
    let git = crate::environment::resolve_git().unwrap();
    fs::remove_dir(f.root.join(".git")).unwrap();
    assert!(
        std::process::Command::new(&git)
            .current_dir(&f.root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let path = f.root.join("dort.toml");
    let original =
        "schema = 1\n[profiles]\navailable = ['dev']\n[profiles.platform]\nubuntu = ['dev']\n";
    fs::write(&path, original).unwrap();
    let mut app = App::new(false);
    app.git = Ok(git);
    app.complete(Ok(Output::Data(
        actions::load(&f.host, Some(&f.root)).unwrap(),
    )));
    app.complete(Ok(Output::CloneNeedsRepair {
        repository: f.root.clone(),
        reason: "Invalid manifest".into(),
    }));
    assert!(super::tests::render(&app, 80, 24).contains("Repair manifest"));
    let run = |app: &mut App, task| {
        app.complete(Ok(
            actions::perform(task, &f.host, None, |_| Ok(())).unwrap()
        ));
    };
    let open = super::tests::click_label(&mut app, 80, 24, "m Repair manifest").unwrap();
    run(&mut app, open);
    assert!(super::tests::render(&app, 80, 24).contains("Manifest repair draft"));
    key(&mut app, KeyCode::End);
    type_text(&mut app, "# reviewed");
    let preview = key(&mut app, KeyCode::Enter).unwrap();
    run(&mut app, preview);
    assert!(
        app.preview
            .as_ref()
            .unwrap()
            .text
            .contains("Before | ubuntu")
    );
    assert!(super::tests::render(&app, 80, 24).contains("After  | linux"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(!f.host.state_dir.exists());
    let approved = approve(&mut app);
    run(&mut app, approved);
    assert!(fs::read_to_string(&path).unwrap().contains("# reviewed"));
    assert!(
        app.result
            .as_deref()
            .unwrap()
            .contains("still unregistered")
    );
    assert!(!f.host.local_config_path().exists());
    assert!(!f.host.home.join(".editor").exists());
}
