#[path = "workflow/approval.rs"]
mod approval;
#[path = "workflow/recovery.rs"]
mod recovery;
#[path = "workflow/secrets.rs"]
mod secrets;

use super::{
    actions::{self, Output, Task},
    app::App,
    tests::render,
};
use dort_core::{
    context::HostContext,
    local::RepositoryRegistry,
    planner::{DriftPolicy, Request, UnmanageMode},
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
fn poll_declarations(app: &mut App, host: &HostContext) -> Output {
    let task = app.poll_declarations().unwrap();
    let mut worker = None;
    let status = app.status.clone();
    super::launch(task, host, app, &mut worker).unwrap();
    assert!(!app.is_busy());
    assert_eq!(app.status, status);
    let mut worker = worker.unwrap();
    let output = worker.join().unwrap().unwrap();
    assert!(worker.drain().is_empty());
    output
}

fn accept_declaration_poll(app: &mut App, output: Output) -> bool {
    let Output::DeclarationsReloaded(previous, data) = output else {
        panic!("expected a declaration reload");
    };
    app.accept_declaration_reload(&previous, *data)
}

fn replace_preserving_mtime(path: &std::path::Path, bytes: &str) {
    use std::io::Write as _;
    let time = fs::metadata(path).unwrap().modified().unwrap();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    file.write_all(bytes.as_bytes()).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
    assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), time);
}

#[test]
fn declaration_poll_updates_startup_inventory_and_quiets_for_invalid_and_missing_files() {
    let f = Fixture::new(true);
    let mut app = App::new(false);
    app.begin_startup_read();
    assert!(app.poll_declarations().is_none());
    std::thread::scope(|scope| {
        for update in super::startup::start(scope, &f.host, None).unwrap() {
            app.accept_startup(update);
        }
    });
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));

    let path = f.root.join("dort.toml");
    let original = fs::read_to_string(&path).unwrap();
    replace_preserving_mtime(&path, &original.replace("editor", "viewer"));
    assert_eq!(app.data.as_ref().unwrap().files[0].0, "editor");
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert_eq!(app.data.as_ref().unwrap().files[0].0, "viewer");
    assert_eq!(app.status, "Reloaded after a change on disk.");
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));

    fs::write(&path, "schema = [").unwrap();
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert!(
        app.data
            .as_ref()
            .unwrap()
            .files_error
            .as_ref()
            .unwrap()
            .contains("Invalid TOML")
    );
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));

    fs::remove_file(&path).unwrap();
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert!(app.data.as_ref().unwrap().files.is_empty());
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));
    fs::write(&path, original).unwrap();
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert_eq!(app.data.as_ref().unwrap().files[0].0, "editor");
}

#[test]
fn declaration_poll_tracks_session_selection_and_leaves_an_open_draft_alone() {
    use super::tests::{focus_form, key};

    let f = Fixture::new(true);
    let other = Fixture::new(false);
    let mut app = App::new(false);
    app.complete_task(actions::perform(Task::Refresh, &f.host, None, |_| Ok(())));
    fs::write(f.root.join("dort.toml"), "schema=1\n").unwrap();
    let old_reload = poll_declarations(&mut app, &f.host);
    let select = Task::Select(Some(other.root.clone()));
    app.complete_task(actions::perform(select, &f.host, None, |_| Ok(())));
    assert!(!accept_declaration_poll(&mut app, old_reload));
    assert_eq!(
        app.data.as_ref().unwrap().repository.as_ref(),
        Some(&other.root)
    );
    fs::write(f.root.join("dort.toml"), "# old root\nschema=1\n").unwrap();
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));

    let path = other.root.join("dort.toml");
    fs::write(&path, "schema=1\n").unwrap();
    let output = poll_declarations(&mut app, &f.host);
    for input in [KeyCode::Char('p'), KeyCode::Enter] {
        assert!(app.key(key(input), 100, 25).is_none());
    }
    focus_form(&mut app);
    assert!(app.key(key(KeyCode::Char('x')), 100, 25).is_none());
    assert!(app.poll_declarations().is_none());
    assert!(!accept_declaration_poll(&mut app, output));
    assert_eq!(app.shell.choose_draft, "x");
    assert_eq!(app.data.as_ref().unwrap().files[0].0, "editor");
    for _ in 0..2 {
        assert!(app.key(key(KeyCode::Esc), 100, 25).is_none());
    }
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert!(app.data.as_ref().unwrap().files.is_empty());
}

#[test]
fn declaration_poll_follows_external_active_repository_changes() {
    let f = Fixture::new(true);
    let other = Fixture::new(false);
    let (first, second) = {
        let lock = WriterLock::acquire(&f.host).unwrap();
        (
            RepositoryRegistry::register(&f.host, &lock, &f.root).unwrap(),
            RepositoryRegistry::register(&f.host, &lock, &other.root).unwrap(),
        )
    };
    let path = f.host.local_config_path();
    let config = fs::read_to_string(&path).unwrap();
    let mut app = App::new(false);
    app.complete_task(actions::perform(Task::Select(None), &f.host, None, |_| {
        Ok(())
    }));
    assert_eq!(
        app.data.as_ref().unwrap().repository.as_ref(),
        Some(&other.root)
    );
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));

    let active = |id: &str| format!("active_repository = \"{id}\"");
    assert!(config.contains(&active(&second)));
    replace_preserving_mtime(&path, &config.replace(&active(&second), &active(&first)));
    let output = poll_declarations(&mut app, &f.host);
    assert!(accept_declaration_poll(&mut app, output));
    assert!(app.repository.is_none());
    assert_eq!(
        app.data.as_ref().unwrap().repository.as_ref(),
        Some(&f.root)
    );
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));
}

#[test]
fn startup_keeps_navigation_and_help_available_until_files_load() {
    use super::tests::key;

    let f = Fixture::new(true);
    let mut app = App::new(false);
    app.begin_startup_read();
    for (section, title) in [
        ('f', "Files / Managed"),
        ('t', "Tools / Declared tools"),
        ('r', "History / Interruptions"),
        ('z', "Manifest"),
        ('f', "Files / Managed"),
    ] {
        assert!(app.key(key(KeyCode::Char(section)), 100, 25).is_none());
        let screen = render(&app, 100, 25);
        assert!(screen.contains(title), "{screen}");
        assert!(
            screen.contains(if section == 'r' {
                "Loading recovery history"
            } else {
                "Loading repository data"
            }),
            "{screen}"
        );
        for misleading in [
            "No mappings",
            "No repository",
            "Action unavailable",
            "In progress",
        ] {
            assert!(!screen.contains(misleading), "{screen}");
        }
    }
    assert!(app.key(key(KeyCode::F(1)), 100, 25).is_none());
    app.resize(45, 12);
    std::thread::scope(|scope| {
        for update in super::startup::start(scope, &f.host, None).unwrap() {
            app.accept_startup(update);
        }
    });
    assert!(render(&app, 45, 12).contains("Help"));
    assert!(app.key(key(KeyCode::Esc), 100, 25).is_none());
    let screen = render(&app, 100, 25);
    assert!(screen.contains("Files / Managed"), "{screen}");
    assert!(
        screen.contains(".editor") && screen.contains("1 / 1 shown"),
        "{screen}"
    );
    assert!(screen.contains("loaded."), "{screen}");
}

#[test]
fn startup_publishes_tools_and_file_names_before_status_and_history() {
    use super::startup::Update;
    let f = Fixture::new(true);
    let path = f.root.join("dort.toml");
    fs::write(
        &path,
        format!(
            "{}\n[[tools]]\nid='editor-tool'\n[tools.install]\nprovider='brew'\npackage='editor'\n",
            fs::read_to_string(&path).unwrap()
        ),
    )
    .unwrap();
    let mut app = App::new(false);
    app.begin_startup_read();
    let data = actions::declarations(&f.host, None, &[]);
    let rows = actions::file_list(&f.host, &f.root, &data.file_declarations);
    let files = actions::file_status(&f.host, &f.root, &[], &data.file_declarations);
    app.accept_startup(Update::Declarations(Box::new(data)));
    let overview = render(&app, 140, 40);
    assert!(
        overview.contains("Registered")
            && overview.contains("Checking file status")
            && overview.contains("Loading recovery history"),
        "{overview}"
    );
    key(&mut app, KeyCode::Char('t'));
    let tools = render(&app, 140, 40);
    assert!(
        tools.contains("editor-tool") && tools.contains("Not checked"),
        "{tools}"
    );
    key(&mut app, KeyCode::Char('f'));
    assert!(render(&app, 140, 40).contains("Loading file list"));
    app.accept_startup(Update::List(rows));
    let list = render(&app, 140, 40);
    assert!(
        list.contains(".editor") && list.contains("Checking"),
        "{list}"
    );
    app.accept_startup(Update::Files(Box::new(files)));
    let ready = render(&app, 140, 40);
    assert!(ready.contains("Needs apply"), "{ready}");
    key(&mut app, KeyCode::Char('r'));
    assert!(render(&app, 140, 40).contains("Loading recovery history"));
    app.accept_startup(Update::History(Box::new(
        crate::services::recovery::Status::read(&f.host, false, false),
    )));
    let history = render(&app, 140, 40);
    assert!(!history.contains("Loading recovery history"));
    assert!(history.contains("History / Interruptions"));
}

#[test]
fn startup_history_opens_immediately_and_survives_a_late_recovery_read() {
    use super::startup::Update;
    use crate::services::recovery::Status;
    use dort_core::history::{Action, Item, Outcome, Recorder};

    let f = Fixture::new(true);
    let mut app = App::new(false);
    app.begin_startup_read();
    let mut stale = Status::read_for_tui(&f.host);
    stale.transactions = Err(dort_core::Error::Invalid(
        "Unreadable recovery records".into(),
    ));
    Recorder::start(
        &f.host,
        Action::FileChange,
        Some(&f.root),
        vec![Item::Id("saved-during-startup".into())],
    )
    .finish(Outcome::Succeeded);

    let load = app
        .key(
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE),
            100,
            25,
        )
        .unwrap();
    let mut worker = None;
    let mut queued = None;
    super::dispatch(load, &f.host, &mut app, &mut worker, &mut queued).unwrap();
    let mut worker = worker.expect("h should start the History worker before startup updates");
    let output = worker.join().unwrap();
    super::apply_events(&mut app, worker.drain());
    assert!(app.complete_task(output).is_none());
    let screen = render(&app, 100, 25);
    assert!(
        screen.contains("OUTCOME")
            && screen.contains("Succeeded")
            && screen.contains("saved-during-startup"),
        "{screen}"
    );

    let data = actions::declarations(&f.host, None, &[]);
    app.accept_startup(Update::Declarations(Box::new(data)));
    app.accept_startup(Update::History(Box::new(stale)));
    let screen = render(&app, 100, 25);
    assert!(screen.contains("saved-during-startup"), "{screen}");
    assert!(screen.contains("Blocked writes: Unknown"), "{screen}");
    assert!(!app.loading_history && app.startup_pending());
}

#[test]
fn startup_preserves_an_exact_repository_draft_and_queued_selection() {
    use super::tests::{focus_form, key};

    let f = Fixture::new(true);
    let other = Fixture::new(false);
    let mut app = App::new(false);
    app.begin_startup_read();
    let mut worker = None;
    let mut queued = None;
    for input in [KeyCode::Char('p'), KeyCode::Enter] {
        assert!(app.key(key(input), 100, 25).is_none());
    }
    focus_form(&mut app);
    for ch in other.root.to_str().unwrap().chars() {
        assert!(app.key(key(KeyCode::Char(ch)), 100, 25).is_none());
    }
    let select = app.key(key(KeyCode::Enter), 100, 25).unwrap();
    assert!(matches!(&select, Task::Select(Some(root)) if root == &other.root));
    super::dispatch(select, &f.host, &mut app, &mut worker, &mut queued).unwrap();

    assert!(worker.is_none());
    std::thread::scope(|scope| {
        for update in super::startup::start(scope, &f.host, None).unwrap() {
            app.accept_startup(update);
        }
    });
    assert_eq!(app.shell.choose_draft, other.root.to_str().unwrap());
    assert!(app.is_busy());
    super::launch(queued.take().unwrap(), &f.host, &mut app, &mut worker).unwrap();
    assert!(
        app.complete_task(worker.take().unwrap().join().unwrap())
            .is_none()
    );
    assert_eq!(app.repository.as_ref(), Some(&other.root));
    assert_eq!(
        app.data.as_ref().unwrap().repository.as_ref(),
        Some(&other.root)
    );
    assert!(app.preview.is_none());
}

#[test]
fn startup_quit_does_not_wait_on_the_queued_read_in_the_tui() {
    let mut app = App::new(false);
    app.begin_startup_read();
    assert!(
        app.key(super::tests::key(KeyCode::Char('q')), 100, 25)
            .is_none()
    );
    assert!(app.should_quit());

    let mut app = App::new(false);
    app.begin_startup_read();
    app.start(false);
    assert!(
        app.key(super::tests::key(KeyCode::Char('q')), 100, 25)
            .is_none()
    );
    assert!(app.should_quit());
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
        screen.contains("Start here")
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
    fs::write(&path, "#!/bin/sh\nfor arg do\ncase \"$arg\" in\ninit) /bin/mkdir .git || exit 90; printf 'ref: refs/heads/main\\n' > .git/HEAD; exit 0;;\nconfig|grep|--verify) exit 1;;\nls-files) exit 0;;\n--show-toplevel) pwd -P; exit 0;;\n--git-path) printf '.git/info/attributes\\n'; exit 0;;\nstatus) printf '# branch.head main\\000'; exit 0;;\nesac\ndone\nexit 94\n").unwrap();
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
    app.start(super::writes(&task));
    let repository = app.repository.clone();
    let result = super::tests::perform(app, task, &fixture.host, repository);
    app.complete_task(result)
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
    assert!(app.result.message_text().unwrap().contains("Operation ID:"));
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
    assert!(key(&mut app, KeyCode::Enter).is_none());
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
fn dry_run_bootstrap_can_never_execute() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, true);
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
        drift: DriftPolicy::Refuse,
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
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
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
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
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
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.candidate_selected, 1);
    fs::remove_file(fixture.host.home.join(".q?config")).unwrap();
    let task = key(&mut app, KeyCode::F(5)).unwrap();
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
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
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
    assert!(!app.should_quit());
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
    assert!(app.result.visible);
    assert!(key(&mut app, KeyCode::Enter).is_none()); // Done returns to the retained draft.
    assert!(!app.result.visible);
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
    assert!(run_task(&mut app, &fixture, task).is_none());
    let screen = render(&app, 100, 30);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Saving change plan"), "{screen}");
    let next = key(&mut app, KeyCode::Enter);
    if let Some(discover) = next {
        assert!(matches!(discover, Task::Discover));
        assert!(run_task(&mut app, &fixture, discover).is_none());
    }
    assert!(app.discovering() && !app.result.visible);
    assert!(app.status.contains("Discover refreshed"));
    assert!(fixture.host.home.join(".q?config").is_symlink());
    assert_eq!(
        fs::read_to_string(fixture.root.join("files/config")).unwrap(),
        "ordinary settings\n"
    );
    assert!(app.result.message_text().unwrap().contains("Operation ID:"));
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
        screen.contains("Dort already uses this repository path for another file")
            && !screen.contains("Try again"),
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
    assert!(app.check.is_none() && !app.should_quit());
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
    assert!(!app.result.visible && app.result.receipt.is_none());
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
fn apply_review_leads_with_counts_and_keeps_blockers_and_link_details_visible() {
    let fixture = Fixture::new(true);
    std::os::unix::fs::symlink(
        fixture.root.join("source"),
        fixture.host.home.join(".editor"),
    )
    .unwrap();
    fs::write(fixture.root.join("second"), "other ordinary settings\n").unwrap();
    let mut manifest = fs::read_to_string(fixture.root.join("dort.toml")).unwrap();
    manifest.push_str("[[files]]\nid='second'\nsource='second'\ntarget='~/.second'\nmode='link'\n");
    manifest
        .push_str("[[files]]\nid='missing'\nsource='missing'\ntarget='~/.missing'\nmode='link'\n");
    fs::write(fixture.root.join("dort.toml"), manifest).unwrap();
    let mut app = onboarding_app(&fixture, false);
    app.complete(Ok(fixture.prepare(Request::Apply)));
    let screen = super::tests::render(&app, 120, 30);
    for label in [
        "Apply file links",
        "Files to change: 1",
        "Already up to date: 1",
        "Blocked files: 1",
        "Needs attention:",
        "Blocker:",
        "Link:",
        "Points to:",
    ] {
        assert!(screen.contains(label), "{label}\n{screen}");
    }
    assert!(screen.find("Blocker:").unwrap() < screen.find("Link:").unwrap());
    for label in ["editor:", "NoOp", "schema 1", "y Confirm changes"] {
        assert!(!screen.contains(label), "{label}\n{screen}");
    }
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(!fixture.host.home.join(".second").exists());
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
    assert!(!app.should_quit() && app.visible_file_rows().is_empty());
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.inventory.managed.query, "q?/");
    assert!(!app.inventory.managed.editing);
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    assert!(app.preview.is_none());
    assert!(
        app.status.contains("Select a managed mapping to apply."),
        "{}",
        app.status
    );
    key(&mut app, KeyCode::Char('o'));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let preview = app.preview.as_ref().unwrap();
    assert!(preview.text.contains("Files to change: 2"));
    let super::actions::Pending::Files(plan) = &preview.pending else {
        panic!("plan")
    };
    assert_eq!(plan.files.len(), 2);
    let task = approve(&mut app);
    assert!(run_task(&mut app, &fixture, task).is_none());
    assert!(
        fixture.host.home.join(".editor").is_symlink()
            && fixture.host.home.join(".second").is_symlink()
    );
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1);
    assert!(app.result.message_text().unwrap().contains("Operation ID:"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('f'));
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.visible_file_rows().as_ref(), [0, 1]);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "second");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.selected, 1);
    assert_eq!(app.visible_file_rows().as_ref(), [1]);
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.selected, 1);
    assert_eq!(app.inventory.managed.query, "second");
    key(&mut app, KeyCode::Enter); // compact details
    let screen = super::tests::render(&app, 80, 30);
    assert!(screen.contains("Source") && screen.contains("Linked"));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    assert!(run_task(&mut app, &fixture, task).is_none());
    assert!(
        app.result
            .message_text()
            .unwrap()
            .contains("Everything is up to date")
    );
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1);
}

#[test]
fn row_level_keep_and_delete_require_a_visible_selected_mapping() {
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
        let operation = if remove { 'd' } else { 'u' };
        assert!(key(&mut app, KeyCode::Char(operation)).is_none());
        assert!(app.preview.is_none());
        assert!(app.status.contains("Select a managed file"));
        key(&mut app, KeyCode::Delete);
        assert!(app.inventory.managed.query.is_empty());
        let task = key(&mut app, KeyCode::Char(operation)).unwrap();
        run_task(&mut app, &fixture, task);
        let task = approve(&mut app);
        assert!(run_task(&mut app, &fixture, task).is_none());
        assert_eq!(fixture.host.home.join(".editor").exists(), !remove);
        assert!(!fixture.host.home.join(".editor").is_symlink());
        assert!(!fixture.root.join("source").exists());
        assert!(app.data.as_ref().unwrap().files.is_empty());
        assert!(app.result.message_text().unwrap().contains("Operation ID:"));
    }
}

#[test]
fn candidate_search_retains_raw_selection_and_does_not_change_manual_drafts() {
    let fixture = Fixture::new(false);
    fs::write(fixture.host.home.join(".aaa"), "ordinary\n").unwrap();
    fs::write(fixture.host.home.join(".q?config"), "ordinary\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "q?");
    key(&mut app, KeyCode::Esc);
    let selected = app.candidate_selected;
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    run_task(&mut app, &fixture, task);
    assert_eq!(app.candidate_selected, selected);
    assert_eq!(app.visible_file_rows().as_ref(), [selected]);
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
fn invalid_inventory_is_not_empty_success() {
    let fixture = Fixture::new(false);
    let mut app = onboarding_app(&fixture, false);
    fs::write(fixture.root.join("dort.toml"), "bad manifest").unwrap();
    let data = actions::load(&fixture.host, Some(&fixture.root)).unwrap();
    assert!(data.files_error.is_some() && data.history_error.is_none());
    app.complete(Ok(Output::Data(data)));
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    assert!(super::tests::render(&app, 80, 24).contains("Could not read files"));
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
}

#[test]
fn structural_check_reports_dependencies_without_observing_sources() {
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
    assert!(!app.result.visible && app.result.receipt.is_none());
    let screen = super::tests::render(&app, 160, 40);
    assert!(screen.contains("Declarations are valid"));
    assert!(
        !screen.contains("Limits") && !screen.contains("Not covered here"),
        "{screen}"
    );
    assert!(!fixture.root.join("templates").exists() && !fixture.root.join("secrets").exists());
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}

#[test]
fn manifest_check_shows_unreferenced_files_but_profile_choices_skip_the_scan() {
    let fixture = Fixture::new(false);
    let manifest = fixture.root.join("dort.toml");
    fs::write(
        &manifest,
        "schema=1\n[[files]]\nid='zshrc'\nsource='files/.zshrc'\ntarget='~/.zshrc'\nmode='link'\n",
    )
    .unwrap();
    fs::create_dir(fixture.root.join("files")).unwrap();
    fs::write(fixture.root.join("files/.zshrc"), "").unwrap();
    fs::write(fixture.root.join("files/old\u{202e}txt"), "").unwrap();
    std::os::unix::fs::symlink(fixture.root.join(".git"), fixture.root.join("files/linked"))
        .unwrap();
    let local = Default::default();
    let picker =
        crate::services::profile_picker(&fixture.host, &local, manifest.clone(), &[]).unwrap();
    assert!(picker.repository_files.is_none());
    let report = crate::services::check_manifest(&fixture.host, &local, manifest, &[]).unwrap();
    let mut app = App::new(false);
    app.complete(Ok(Output::Checked {
        report: Box::new(report),
        standalone: false,
    }));
    assert!(!app.result.visible && app.result.receipt.is_none());
    let screen = render(&app, 160, 60);
    assert!(screen.contains("Declarations are valid"), "{screen}");
    assert!(
        screen.contains("Unreferenced: files/old\\u{202e}txt"),
        "{screen}"
    );
    assert!(!screen.contains('\u{202e}') && !screen.contains("Unreferenced: source"));
    assert!(screen.contains("Checked folders: files/"), "{screen}");
    assert!(
        screen.contains("Incomplete scan: files/linked: symbolic link not followed"),
        "{screen}"
    );
    assert!(!fixture.host.config_dir.exists() && !fixture.host.state_dir.exists());
}

#[test]
fn overview_counts_match_the_shared_full_scope_plan_without_creating_state() {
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
fn overview_readiness_has_explicit_scope_and_no_implicit_execution() {
    let fixture = Fixture::new(true);
    fs::write(
        fixture.root.join("dort.toml"),
        "schema=1\n[[tools]]\nid='demo'\ninstall={provider='brew',package='demo'}\n[[scripts]]\nid='setup'\nsource='scripts/setup.sh'\npolicy='on-change'\n",
    ).unwrap();
    // Deliberately absent script source and history: declarations are visible
    // without scanning scripts/ or trying to execute a package manager.
    let mut app = onboarding_app(&fixture, false);
    let index = fixture.host.state_dir.join("state.db");
    let before = fs::read(&index).ok();
    let text = render(&app, 140, 40);
    assert!(text.contains("Environment readiness"), "{text}");
    assert!(text.contains("1 active · not checked"), "{text}");
    assert!(
        text.contains("1 on-change") && text.contains("pending status needs review"),
        "{text}"
    );
    assert!(text.contains("1 not recorded"), "{text}");
    assert!(
        !text.contains("Templates, secrets, sync and Git writes need other tools."),
        "{text}"
    );
    assert!(super::tests::has_action(&app, "Review environment"));
    assert!(matches!(
        super::tests::click_label(&mut app, 140, 40, "w Review environment"),
        Some(Task::Environment { resume: false, .. })
    ));
    assert!(matches!(
        key(&mut app, KeyCode::Char('w')),
        Some(Task::Environment { resume: false, .. })
    ));
    assert!(app.preview.is_none());
    assert!(matches!(
        key(&mut app, KeyCode::Char('a')),
        Some(Task::Files(Request::Apply))
    ));
    assert_eq!(fs::read(&index).ok(), before);
    assert!(!fixture.root.join("scripts").exists());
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
    assert!(!error.to_string().contains("private-body-marker"));
    let mut app = onboarding_app(&fixture, false);
    let task = Task::Check {
        manifest: Some(fixture.root.join("dort.toml")),
        requested: vec![],
    };
    run_task(&mut app, &fixture, task);
    let screen = super::tests::render(&app, 120, 40);
    assert!(
        screen.contains("Invalid TOML near line 1.") && !screen.contains("private-body-marker")
    );
    assert!(app.failure.is_some() && !app.result.visible);
    assert!(!fixture.host.state_dir.exists() && !fixture.host.config_dir.exists());
}

#[test]
fn mapping_refresh_observes_new_files_and_keeps_unrelated_status_until_explicit_refresh() {
    let f = Fixture::new(true);
    let mut app = onboarding_app(&f, false);
    let path = f.root.join("dort.toml");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{original}\n[[files]]\nid='added'\nsource='added'\ntarget='~/.added'\nmode='link'\n"
        ),
    )
    .unwrap();
    fs::write(f.root.join("added"), "second\n").unwrap();
    std::os::unix::fs::symlink(f.root.join("source"), f.host.home.join(".editor")).unwrap();
    let task = app.data.as_ref().unwrap().refresh_mappings();
    run_task(&mut app, &f, task);
    let data = app.data.as_ref().unwrap();
    assert_eq!(data.managed.len(), 2);
    assert!(data.managed.iter().all(|row| row.state == "Needs apply"));
    assert!(matches!(
        poll_declarations(&mut app, &f.host),
        Output::DeclarationsUnchanged
    ));
    run_task(&mut app, &f, Task::Refresh);
    let data = app.data.as_ref().unwrap();
    assert!(
        data.managed
            .iter()
            .any(|row| row.id == "editor" && row.state == "Linked")
    );
    assert!(
        data.managed
            .iter()
            .any(|row| row.id == "added" && row.state == "Needs apply")
    );
}

#[test]
fn repository_load_history_and_diagnostics_stream_phases() {
    let f = Fixture::new(true);
    let mut labels = Vec::new();
    actions::load_scoped_with_progress(&f.host, Some(&f.root), &[], |label| labels.push(label))
        .unwrap();
    assert_eq!(
        labels,
        [
            "Reading declarations",
            "Checking files",
            "Checking operation history",
            "Reading environment runs"
        ]
    );
    let work = |task: Task| {
        let labels = std::cell::RefCell::new(Vec::new());
        actions::perform_scoped_with_install_progress(
            task,
            &f.host,
            Some(f.root.clone()),
            &[],
            actions::ProgressObservers {
                event: |_: &dort_core::adoption::Event| Ok(()),
                install: |_: &str, _: dort_core::tools::install::Event| {},
                step: |_: &dort_core::environment::StepEvent| Ok(()),
                work: |label: &str, _: Option<(usize, usize)>| {
                    labels.borrow_mut().push(label.to_owned())
                },
            },
        )
        .unwrap();
        labels.into_inner()
    };
    assert_eq!(
        work(Task::History),
        [
            "Checking operation history",
            "Checking recovery actions",
            "Reading action history",
            "Reading environment runs"
        ]
    );
    assert_eq!(
        work(Task::Diagnostics),
        ["Checking Dort setup", "Checking operation history"]
    );
    assert_eq!(
        work(Task::Refresh),
        [
            "Reading declarations",
            "Checking files",
            "Checking operation history",
            "Reading environment runs"
        ]
    );
    let old = actions::load(&f.host, Some(&f.root)).unwrap();
    let data = actions::load(&f.host, Some(&f.root)).unwrap();
    let Task::RefreshMappings(previous) = data.refresh_mappings() else {
        panic!("expected mapping refresh task")
    };
    let output = previous.refresh(&f.host, Some(&f.root), &[]).unwrap();
    assert!(matches!(output, Output::Mappings(..)));
    let Task::RefreshMappings(previous) = old.refresh_mappings() else {
        panic!("expected mapping refresh task")
    };
    fs::write(f.root.join("second"), "second\n").unwrap();
    let path = f.root.join("dort.toml");
    let manifest = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{manifest}\n[[files]]\nid='added'\nsource='second'\ntarget='~/.added'\nmode='link'\n"
        ),
    )
    .unwrap();
    let labels = std::cell::RefCell::new(Vec::new());
    let output = previous
        .refresh_with_progress(&f.host, Some(&f.root), &[], |label| {
            labels.borrow_mut().push(label.to_owned())
        })
        .unwrap();
    assert!(matches!(output, Output::Mappings(..)));
    assert_eq!(
        labels.into_inner(),
        ["Reading declarations", "Checking files"]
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
        let refresh = run_task(app, &fixture, write);
        let labels: Vec<_> = app
            .result
            .receipt
            .as_ref()
            .expect("manifest receipt")
            .activity
            .as_ref()
            .expect("manifest activity")
            .log
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Checking operation history",
                "Saving dort.toml",
                "Checking saved backups"
            ]
        );
        if let Some(refresh) = refresh {
            run_task(app, &fixture, refresh);
        }
        key(app, KeyCode::Esc);
    };
    assert!(click_label(&mut app, 100, 24, "2 Profiles").is_none());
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
    assert!(click_label(&mut app, 140, 24, "2 Profiles").is_none());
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

    assert!(click_label(&mut app, 140, 24, "work: On").is_none());
    assert!(key(&mut app, KeyCode::Char('m')).is_none());
    assert!(matches!(
        app.shell.overlay,
        Some(super::shell::Overlay::Form(super::shell::Form::Configure))
    ));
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
        screen.contains("The source for \"editor\" is not an allowed path")
            && !screen.contains("Try again"),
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
        + "[[tools]]\nid='missing'\n[tools.install]\nprovider='brew'\npackage='missing'\n";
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
    key(&mut app, KeyCode::Char(' '));
    click_label(&mut app, 48, 14, "typo");
    click_label(&mut app, 48, 14, "work");
    key(&mut app, KeyCode::Enter);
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
        footer.contains("Env plan") && !footer.contains("Profiles"),
        "{overview}"
    );
    assert!(overview.contains("Repository details") && overview.contains("Active files"));
    assert!(!footer.contains("F3"));
    for code in ['e', 's'] {
        assert!(key(&mut app, KeyCode::Char(code)).is_none());
        assert_eq!(render(&app, 48, 14), overview);
    }
    assert!(click_label(&mut app, 48, 14, "2 Profiles").is_none());
    let profiles = render(&app, 48, 14);
    assert!(
        profiles.contains("Overview / Profiles") && profiles.contains("n New profile"),
        "{profiles}"
    );
    assert!(!profiles.lines().last().unwrap().contains("Esc"));
    assert!(!super::tests::has_action(&app, "Temporary profiles"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(render(&app, 48, 14).contains("Repository details"));
    assert!(key(&mut app, KeyCode::Char('2')).is_none());
    assert!(click_label(&mut app, 48, 14, "n New profile").is_none());
    assert!(render(&app, 48, 14).contains("Profile name"));

    key(&mut app, KeyCode::Esc); // Unchanged draft returns to list.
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

    key(&mut app, KeyCode::Esc); // Unchanged draft returns to list.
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
    ] {
        assert!(
            !labels.contains(&label),
            "{label} leaked into Tools' F2 menu"
        );
    }
}

#[test]
fn managed_tree_displays_destination_names_and_marks_mapping_ids() {
    use super::tests::click_label;
    let f = Fixture::new(true);
    fs::write(f.root.join("dort.toml"), "schema=1\n[[files]]\nid='editor-mapping'\nsource='source'\ntarget='~/.config/editor.conf'\nmode='link'\n[[files]]\nid='shell-mapping'\nsource='source'\ntarget='~/.config/shell.conf'\nmode='link'\n").unwrap();
    let mut app = onboarding_app(&f, false);
    key(&mut app, KeyCode::Char('f'));
    click_label(&mut app, 48, 14, "[>] .config");
    let compact = render(&app, 48, 14);
    assert!(
        compact.contains("[v] .config") && compact.contains("[ ] editor.conf"),
        "{compact}"
    );
    assert!(
        compact.contains("STATE") && compact.contains("Needs apply"),
        "{compact}"
    );
    assert!(
        !compact.contains("DESTINATION") && !compact.contains("editor-mapping"),
        "{compact}"
    );
    click_label(&mut app, 48, 14, "[ ] editor.conf");
    assert!(render(&app, 48, 14).contains("[x] editor.conf"));
    click_label(&mut app, 48, 14, "[v] .config");
    assert!(!render(&app, 48, 14).contains("editor.conf"));
    click_label(&mut app, 48, 14, "[>] .config");
    let reopened = render(&app, 48, 14);
    assert!(reopened.contains("[x] editor.conf") && reopened.contains("[ ] shell.conf"));
    assert!(matches!(key(&mut app, KeyCode::Char('a')),
        Some(Task::Batch(dort_core::batch::Request::Apply(ids))) if ids == ["editor-mapping"]));
    click_label(&mut app, 48, 14, "editor.conf");
    key(&mut app, KeyCode::Enter);
    let details = render(&app, 140, 24);
    assert!(
        details.contains("editor-mapping")
            && details.contains("Destination")
            && details.contains(".config/editor.conf"),
        "{details}"
    );
}

#[test]
fn saved_profiles_requires_review_then_reopens_from_local_configuration() {
    let f = Fixture::new(true);
    let manifest = f.root.join("dort.toml");
    fs::write(&manifest, "schema=1\n[profiles]\navailable=['work']\ndefault=['work']\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\nprofiles=['work']\n").unwrap();
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(actions::load(&f.host, None).unwrap())));
    let show = |app: &mut App| super::tests::click_label(app, 100, 24, "2 Profiles");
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

fn commit_fixture(f: &Fixture) -> PathBuf {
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
    git
}

#[test]
fn managed_pinned_file_previews_only_its_verified_saved_content() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new(true);
    let git = commit_fixture(&f);
    let source = f.root.join("source");
    let target = f.host.home.join(".editor");
    std::os::unix::fs::symlink(&source, &target).unwrap();
    let mut app = onboarding_app(&f, false);
    app.git = Ok(git);
    key(&mut app, KeyCode::Char('f'));
    render(&app, 80, 24);
    let pin = key(&mut app, KeyCode::Char('p')).unwrap();
    run_task(&mut app, &f, pin);
    let write = approve(&mut app);
    app.invalidate_discovery_for_write(&write);
    run_task(&mut app, &f, write);
    assert!(app.error.is_none(), "{:?}", app.error);
    key(&mut app, KeyCode::Esc);
    fs::write(&source, "different checkout settings\n").unwrap();

    let retained = fs::read_link(&target).unwrap();
    for path in [&target, &retained] {
        assert_eq!(
            dort_core::discovery::selected_content_path(&f.host, None, path).err(),
            Some("Protected secret path; content withheld")
        );
    }
    let draw_content = |app: &mut App| {
        app.resize(80, 24);
        app.resize(140, 40);
        let read = super::discover_content::next(app).unwrap();
        let output = actions::perform(read, &f.host, app.repository.clone(), |_| Ok(())).unwrap();
        app.complete(Ok(output));
        let screen = render(app, 140, 40);
        screen.split_once("Selected content").unwrap().1.to_owned()
    };
    let pane = draw_content(&mut app);
    assert!(pane.contains("ordinary settings"), "{pane}");
    assert!(!pane.contains("different checkout settings"));

    let replace_saved_copy = |bytes: &str| {
        fs::set_permissions(&retained, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&retained, bytes).unwrap();
        fs::set_permissions(&retained, fs::Permissions::from_mode(0o400)).unwrap();
    };
    replace_saved_copy("tampered settings\n");
    let pane = draw_content(&mut app);
    assert!(pane.contains("content withheld"), "{pane}");
    assert!(!pane.contains("tampered settings"));
    assert!(!pane.contains("different checkout settings"));

    replace_saved_copy("ordinary settings\n");
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&source, &target).unwrap();
    let pane = draw_content(&mut app);
    assert!(pane.contains("content withheld"), "{pane}");
    assert!(!pane.contains("ordinary settings"));
    assert!(!pane.contains("different checkout settings"));
}
#[test]
fn pin_and_switch_use_verified_results_without_reloading_the_repository() {
    let f = Fixture::new(true);
    let path = f.root.join("dort.toml");
    fs::write(
        &path,
        format!(
            "{}\n[[files]]\nid='second'\nsource='second'\ntarget='~/.second'\nmode='link'\n",
            fs::read_to_string(&path).unwrap()
        ),
    )
    .unwrap();
    fs::write(f.root.join("second"), "ordinary second setting\n").unwrap();
    let git = commit_fixture(&f);
    for (source, target) in [("source", ".editor"), ("second", ".second")] {
        std::os::unix::fs::symlink(f.root.join(source), f.host.home.join(target)).unwrap();
    }
    let mut app = onboarding_app(&f, false);
    app.git = Ok(git);
    key(&mut app, KeyCode::Char('f'));
    run_task(&mut app, &f, Task::Discover);
    let mappings = app.data.as_ref().unwrap().file_declarations.clone();
    let pin = Task::ReviewMarkedPins {
        ids: vec!["editor".into(), "second".into()],
        action: crate::services::sync::FileAction::Pin,
    };
    let live = Task::ReviewPin {
        id: "editor".into(),
        action: crate::services::sync::FileAction::SwitchToLive,
    };
    for (task, expected) in [(pin, "Pinned"), (live, "Linked")] {
        run_task(&mut app, &f, task);
        let write = approve(&mut app);
        app.invalidate_discovery_for_write(&write);
        assert!(run_task(&mut app, &f, write).is_none());
        assert!(app.error.is_none(), "{:?}", app.error);
        let discovery = &app.discovery.as_ref().unwrap().report;
        for name in [".editor", ".second"] {
            let entry = &discovery
                .candidates
                .iter()
                .find(|c| c.entry.path.ends_with(name))
                .unwrap()
                .entry;
            assert_eq!(
                entry.link_target.as_ref(),
                Some(&fs::read_link(f.host.home.join(name)).unwrap())
            );
        }
        let cached = app.data.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(&mappings, &cached.file_declarations));
        let fresh = actions::load(&f.host, None).unwrap();
        assert_eq!(cached.files, fresh.files);
        assert_eq!(
            serde_json::to_value(&cached.history).unwrap(),
            serde_json::to_value(&fresh.history).unwrap()
        );
        assert_eq!(cached.managed[0].state, expected);
        assert_eq!(cached.managed[1].state, "Pinned");
        for (row, actual) in cached.managed.iter().zip(&fresh.managed) {
            assert_eq!(row.source, actual.source);
            assert_eq!(row.target, actual.target);
            assert_eq!(row.pinned, actual.pinned);
        }
        assert_eq!(
            cached
                .overview
                .as_ref()
                .unwrap()
                .files
                .as_ref()
                .unwrap()
                .linked,
            2
        );
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn clone_form_review_registers_without_creating_home_link() {
    let f = Fixture::new(false);
    let git = commit_fixture(&f);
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
fn attach_with_invalid_manifest_offers_repair_before_registration() {
    let f = Fixture::new(false);
    let git = commit_fixture(&f);
    let manifest = f.root.join("dort.toml");
    let original =
        "schema = 1\n[profiles]\navailable = ['dev']\n[profiles.platform]\nubuntu = ['dev']\n";
    fs::write(&manifest, original).unwrap();
    let mut app = onboarding_app(&f, false);
    app.git = Ok(git);
    key(&mut app, KeyCode::Char('n'));
    type_text(&mut app, f.root.to_str().unwrap());
    let task = submit_path(&mut app);
    assert!(run_task(&mut app, &f, task).is_none());
    assert!(super::tests::render(&app, 100, 28).contains("Manifest repair draft"));
    assert!(app.preview.is_none());
    assert_eq!(fs::read_to_string(manifest).unwrap(), original);
    assert!(!f.host.local_config_path().exists());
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
    assert!(super::tests::render(&app, 80, 24).contains("Enter Done"));
    let run = |app: &mut App, task| {
        app.complete(Ok(
            actions::perform(task, &f.host, None, |_| Ok(())).unwrap()
        ));
    };
    let open = super::tests::click_label(&mut app, 80, 24, "Enter Done").unwrap();
    run(&mut app, open);
    assert!(super::tests::render(&app, 80, 24).contains("Manifest repair draft"));
    assert!(key(&mut app, KeyCode::PageDown).is_none());
    let paged = app.shell.repair.as_ref().unwrap().focus;
    assert!(paged > 0);
    assert!(key(&mut app, KeyCode::PageUp).is_none());
    assert_eq!(app.shell.repair.as_ref().unwrap().focus, 0);
    for (ch, focus) in [('f', paged), ('b', 0)] {
        let alias = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
        assert!(app.key(alias, 80, 24).is_none());
        assert_eq!(app.shell.repair.as_ref().unwrap().focus, focus);
    }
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
            .message_text()
            .unwrap()
            .contains("still unregistered")
    );
    assert!(!f.host.local_config_path().exists());
    assert!(!f.host.home.join(".editor").exists());
}

fn handoff_fixture(keep_linked: bool) -> (Fixture, PathBuf, PathBuf) {
    let f = Fixture::new(true);
    let old = f.root.clone();
    fs::write(old.join("keep"), "old keep\n").unwrap();
    fs::write(
        old.join("dort.toml"),
        "schema=1\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n[[files]]\nid='keep'\nsource='keep'\ntarget='~/.keep'\nmode='link'\n",
    )
    .unwrap();
    let new = old.parent().unwrap().join("replacement");
    fs::create_dir_all(new.join(".git")).unwrap();
    fs::write(new.join("source"), "new editor\n").unwrap();
    fs::write(new.join("keep"), "new keep\n").unwrap();
    fs::write(
        new.join("dort.toml"),
        "schema=1\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n[[files]]\nid='keep'\nsource='keep'\ntarget='~/.keep'\nmode='link'\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(old.join("source"), f.host.home.join(".editor")).unwrap();
    if keep_linked {
        std::os::unix::fs::symlink(old.join("keep"), f.host.home.join(".keep")).unwrap();
    }
    {
        let lock = WriterLock::acquire(&f.host).unwrap();
        RepositoryRegistry::register(&f.host, &lock, &new).unwrap();
    }
    (f, old, new)
}

#[test]
fn blocked_apply_forces_takeover_and_applies_remaining_files_in_one_review() {
    let (f, old, new) = handoff_fixture(false);
    let mut app = onboarding_app(&f, false);
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    assert!(!super::tests::has_action(&app, "Take over links"));
    assert!(!super::tests::has_action(
        &app,
        "Review force take over and apply"
    ));
    key(&mut app, KeyCode::Char('o'));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &f, task);
    let screen = super::tests::render(&app, 110, 30);
    assert!(screen.contains("Apply file links") && screen.contains("Blocked files: 1"));
    assert!(super::tests::has_action(
        &app,
        "Review force take over and apply"
    ));
    let task = app
        .key(
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
            110,
            30,
        )
        .expect("F from blocked Apply opens the combined review");
    run_task(&mut app, &f, task);
    let preview = app.preview.as_ref().unwrap();
    for label in [
        "Review force take over and apply",
        "Nothing has changed yet.",
        "Released pins: None",
        "Previous link:",
        "Proposed link:",
        "Comparison: Different contents",
        "Then apply these remaining files:",
        "Link:",
    ] {
        assert!(preview.text.contains(label), "{label}\n{}", preview.text);
    }
    assert!(preview.text.contains("editor:") && preview.text.contains("keep:"));
    assert_eq!(
        fs::read_link(f.host.home.join(".editor")).unwrap(),
        old.join("source")
    );
    assert!(!f.host.home.join(".keep").exists());
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(app.preview.is_none());
    assert_eq!(
        fs::read_link(f.host.home.join(".editor")).unwrap(),
        old.join("source")
    );
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &f, task);
    let task = key(&mut app, KeyCode::Char('l')).unwrap();
    run_task(&mut app, &f, task);
    let task = approve(&mut app);
    run_task(&mut app, &f, task);
    assert_eq!(
        fs::read_link(f.host.home.join(".editor")).unwrap(),
        new.join("source")
    );
    assert_eq!(
        fs::read_link(f.host.home.join(".keep")).unwrap(),
        new.join("keep")
    );
}

#[test]
fn apply_marked_forces_takeover_for_selected_blocked_rows_only() {
    let (f, old, new) = handoff_fixture(true);
    let mut app = onboarding_app(&f, false);
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    key(&mut app, KeyCode::Char(' '));
    assert!(app.inventory.managed_marks.contains("editor"));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &f, task);
    let screen = super::tests::render(&app, 110, 30);
    assert!(screen.contains("Review force take over and apply"));
    let task = key(&mut app, KeyCode::Char('l')).unwrap();
    run_task(&mut app, &f, task);
    let preview = app.preview.as_ref().unwrap();
    assert!(preview.text.contains("editor:") && !preview.text.contains("keep:"));
    let task = approve(&mut app);
    run_task(&mut app, &f, task);
    assert_eq!(
        fs::read_link(f.host.home.join(".editor")).unwrap(),
        new.join("source")
    );
    assert_eq!(
        fs::read_link(f.host.home.join(".keep")).unwrap(),
        old.join("keep")
    );
}

#[test]
fn apply_does_not_offer_takeover_for_unrelated_blockers() {
    for blocker in ["missing source", "directory", "unowned link"] {
        let (f, _, new) = handoff_fixture(blocker == "missing source");
        let target = f.host.home.join(".editor");
        let marked = blocker != "missing source";
        match blocker {
            "missing source" => fs::remove_file(new.join("keep")).unwrap(),
            "directory" => {
                fs::remove_file(&target).unwrap();
                fs::create_dir(&target).unwrap();
            }
            _ => {
                fs::remove_file(&target).unwrap();
                let unmanaged = f.host.home.join("unmanaged");
                fs::write(&unmanaged, "local settings\n").unwrap();
                std::os::unix::fs::symlink(unmanaged, &target).unwrap();
            }
        }
        let mut app = onboarding_app(&f, false);
        super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
        if marked {
            key(&mut app, KeyCode::Char(' '));
        } else {
            key(&mut app, KeyCode::Char('o'));
        }
        let task = key(&mut app, KeyCode::Char('a')).unwrap();
        run_task(&mut app, &f, task);
        assert!(app.preview.as_ref().unwrap().pending.blocked(), "{blocker}");
        assert!(
            !super::tests::has_action(&app, "Review force take over and apply"),
            "{blocker}"
        );
        assert!(key(&mut app, KeyCode::Char('l')).is_none(), "{blocker}");
        assert!(app.preview.is_some(), "{blocker}");
    }
}

#[test]
fn apply_keeps_original_review_if_link_ownership_changes_before_takeover_review() {
    let (f, _, _) = handoff_fixture(false);
    let mut app = onboarding_app(&f, false);
    super::tests::destination(&mut app, super::app::Tab::Files, 80, 24);
    key(&mut app, KeyCode::Char('o'));
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &f, task);
    let original = app.preview.as_ref().unwrap().text.clone();
    let target = f.host.home.join(".editor");
    let unmanaged = f.host.home.join("unmanaged");
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&unmanaged, &target).unwrap();

    let task = key(&mut app, KeyCode::Char('l')).unwrap();
    run_task(&mut app, &f, task);
    assert!(
        app.error
            .as_deref()
            .unwrap()
            .contains("Esc returns to the Apply review.")
    );
    assert!(key(&mut app, KeyCode::Esc).is_none());
    let review = app.preview.as_ref().unwrap();
    assert_eq!(review.text, original);
    assert!(review.pending.blocked());
    assert!(!super::tests::has_action(
        &app,
        "Review force take over and apply"
    ));
    assert_eq!(fs::read_link(&target).unwrap(), unmanaged);
    assert!(!f.host.home.join(".keep").exists());
}

#[test]
fn yazi_requires_a_loaded_repository_and_an_installed_program() {
    let fixture = Fixture::new(true);
    let mut app = App::new(false);
    app.repository = Some(fixture.root.clone());
    let program = fixture.root.join("yazi");
    app.external_programs.yazi = Some(program);
    assert!(!render(&app, 140, 32).contains("Open Yazi"));
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(app.external_launch.is_none());

    let mut app = onboarding_app(&fixture, false);
    let overview = render(&app, 140, 32);
    assert!(!overview.contains("Open Yazi"));
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(app.external_launch.is_none());
    assert_eq!(render(&app, 140, 32), overview);
    assert!(key(&mut app, KeyCode::F(2)).is_none());
    let more = render(&app, 140, 32);
    assert!(more.contains("More actions"));
    assert!(!more.contains("Open Yazi"));
}

#[test]
fn yazi_is_an_overview_repository_action_and_respects_dry_run_and_review() {
    use super::external_tools::Tool;

    let fixture = Fixture::new(true);
    let mut app = onboarding_app(&fixture, false);
    let program = fixture.root.join("yazi");
    app.external_programs.yazi = Some(program.clone());
    for (shortcut, title) in [
        ('2', "Profile definitions"),
        ('3', "Environment plan"),
        ('g', "Git / Status"),
    ] {
        if let Some(task) = key(&mut app, KeyCode::Char(shortcut)) {
            run_task(&mut app, &fixture, task);
        }
        let screen = render(&app, 140, 32);
        assert!(screen.contains(title), "{screen}");
        assert!(!screen.contains("Open Yazi"));
        assert!(key(&mut app, KeyCode::Char('y')).is_none());
        assert!(app.external_launch.is_none());
        render(&app, 140, 32);
        assert!(key(&mut app, KeyCode::F(2)).is_none());
        assert!(!render(&app, 140, 32).contains("Open Yazi"));
        assert!(key(&mut app, KeyCode::Esc).is_none());
    }
    let _ = key(&mut app, KeyCode::Char('o'));
    app.git_view.root = Some(fixture.root.with_file_name("independent Git scope"));
    assert!(render(&app, 140, 32).contains("y Open Yazi"));
    assert!(key(&mut app, KeyCode::F(2)).is_none());
    assert!(render(&app, 140, 32).contains("Open Yazi"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    let launch = app.external_launch.take().expect("Yazi launch");
    assert_eq!(launch.tool, Tool::Yazi);
    assert_eq!(launch.program, program);
    assert_eq!(launch.root, fixture.root);

    app.dry_run = true;
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(app.external_launch.is_none());
    let dry_run = render(&app, 140, 32);
    assert!(!dry_run.contains("y Open Yazi"));
    assert!(dry_run.contains("Exit dry run to open Yazi."));

    app.dry_run = false;
    let task = key(&mut app, KeyCode::Char('a')).expect("review Apply");
    run_task(&mut app, &fixture, task);
    assert!(app.preview.is_some());
    assert!(matches!(approve(&mut app), Task::Execute(_)));
    assert!(app.external_launch.is_none());
}

#[test]
fn overview_more_unmanage_repository_reviews_skips_and_copies_inactive_link() {
    let f = Fixture::new(true);
    fs::write(f.root.join("inactive"), "inactive settings\n").unwrap();
    fs::write(
        f.root.join("dort.toml"),
        "schema=1\n[profiles]\navailable=['dev']\n[[files]]\nid='editor'\nsource='source'\ntarget='~/.editor'\nmode='link'\n[[files]]\nid='inactive'\nsource='inactive'\ntarget='~/.inactive'\nmode='link'\nprofiles=['dev']\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(f.root.join("inactive"), f.host.home.join(".inactive")).unwrap();
    let mut app = onboarding_app(&f, false);
    assert!(key(&mut app, KeyCode::F(2)).is_none());
    let menu = app.more.as_ref().expect("More is open");
    assert!(
        menu.items
            .iter()
            .any(|item| { item.action.label == "Unmanage repository" && item.reason.is_none() })
    );
    assert!(key(&mut app, KeyCode::Esc).is_none());
    let task = app
        .activate(super::shell::Action::UnmanageRepository)
        .expect("Overview More action prepares the handoff review");
    run_task(&mut app, &f, task);
    let preview = app
        .preview
        .as_ref()
        .unwrap_or_else(|| panic!("no preview: {:?}", app.error));
    for label in [
        "Unmanage repository",
        "Verified links: 1",
        "Skipped entries: 1",
        "Copy installed file to a regular file",
        "Blocker: No installed Home link.",
    ] {
        assert!(preview.text.contains(label), "{label}\n{}", preview.text);
    }
    assert!(f.host.home.join(".inactive").is_symlink());
    let task = approve(&mut app);
    run_task(&mut app, &f, task);
    assert!(f.host.home.join(".inactive").is_file());
    assert_eq!(
        fs::read(f.host.home.join(".inactive")).unwrap(),
        b"inactive settings\n"
    );
    assert_eq!(
        fs::read(f.root.join("inactive")).unwrap(),
        b"inactive settings\n"
    );
    assert!(!f.host.home.join(".editor").exists());
}
