//! Declaration-led Tools: stable navigation and process-free, necessary settings.
use super::{
    actions::Task,
    app::{App, Tab},
    shell::Action,
    tests::render,
};
use crate::services::declared_tools_tests::Fixture;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::fs;

pub(super) fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 80, 24)
}
pub(super) fn run(f: &Fixture, app: &mut App, task: Task) {
    let writing = super::writes(&task);
    app.start(writing);
    let repository = app.repository.clone();
    let output = super::tests::perform(app, task, &f.host, repository);
    if let Some(refresh) = app.complete_task(output) {
        run(f, app, refresh);
    }
}
pub(super) fn done(app: &mut App) {
    let screen = render(app, 80, 24);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Enter Done"), "{screen}");
    assert!(key(app, KeyCode::Enter).is_none());
    assert!(!app.result.visible);
}
pub(super) fn app(f: &Fixture, dry: bool) -> App {
    let mut app = App::new(dry);
    app.repository = Some(f.repo.clone());
    run(f, &mut app, Task::Refresh);
    app.activate(Action::Destination(Tab::Tools));
    app
}
pub(super) fn check(f: &Fixture, app: &mut App) {
    let Some(Task::ToolsCheckPrepare(mut input)) = key(app, KeyCode::Char('c')) else {
        panic!("Check action")
    };
    input.search_dirs = vec![f.bin.clone()];
    run(f, app, Task::ToolsCheckPrepare(input));
    assert!(app.tools_view.declared.check_preview.is_some());
    for _ in 0..3 {
        assert!(key(app, KeyCode::Enter).is_none());
    }
    let task = super::tests::approve_ready(app, 80, 24).unwrap();
    assert!(matches!(task, Task::ToolsCheck(_)));
    run(f, app, task);
    let screen = render(app, 80, 24);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Checking "), "{screen}");
    done(app);
}
pub(super) fn settings(f: &Fixture, app: &mut App) {
    if !app.tools_view.declared_details {
        key(app, KeyCode::Enter);
    }
    let Some(Task::ToolsSettingsDetect { query, mut inputs }) = key(app, KeyCode::Char('s')) else {
        panic!("Selected tool settings")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    run(f, app, Task::ToolsSettingsDetect { query, inputs });
    assert!(app.tools_view.settings_open && app.tools_view.settings.editor.is_some());
}
#[test]
fn list_enter_is_always_details_before_and_after_checks_and_installs() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    for stage in 0..3 {
        assert!(!app.tools_view.declared_details);
        assert!(key(&mut app, KeyCode::Enter).is_none());
        assert!(app.tools_view.declared_details);
        assert!(key(&mut app, KeyCode::Enter).is_none());
        key(&mut app, KeyCode::Esc);
        assert!(!app.tools_view.declared_details);
        if stage == 0 {
            check(&f, &mut app);
        }
        if stage == 1 {
            let task = key(&mut app, KeyCode::Char('i')).unwrap();
            run(&f, &mut app, task);
            assert!(app.tools_view.declared.install_preview.is_some());
            let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
            run(&f, &mut app, task);
            key(&mut app, KeyCode::Enter);
        }
    }
    assert_eq!(f.calls().chars().filter(|c| *c == 'A').count(), 1);
}
#[test]
fn bad_package_manager_path_stays_in_settings_without_write_warning() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    let config = f.host.local_config_path();
    let before = fs::read(&config).unwrap();
    settings(&f, &mut app);
    app.tools_view.settings.fields[0] = f.bin.join("not-installed").display().to_string().into();
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("Enter the full path to an executable") && screen.contains("Invalid input"),
        "{screen}"
    );
    assert!(!screen.contains("Some changes may have been made") && !app.write_warning);
    assert_eq!(fs::read(config).unwrap(), before);
    assert!(f.calls().is_empty());
}

#[test]
fn saved_paths_survive_restart_and_are_scoped_to_one_manifest_and_provider() {
    let f = Fixture::new();
    f.program(
        "custom-brew",
        r#"printf Z >> "$HOME/calls"; printf '{"formulae":[]}'"#,
    );
    let custom = f.bin.join("custom-brew");
    let config = f.host.local_config_path();
    let before = fs::read(&config).unwrap();
    let manifest = fs::read(f.repo.join("dort.toml")).unwrap();
    let mut first = app(&f, false);
    settings(&f, &mut first);
    assert!(render(&first, 100, 30).contains("Save on this host"));
    first.tools_view.settings.fields[0] = "relative-program".into();
    let task = key(&mut first, KeyCode::Enter).unwrap();
    run(&f, &mut first, task);
    assert!(first.tools_view.settings.error.is_some() && first.error.is_none());
    assert_eq!(fs::read(&config).unwrap(), before);
    first.tools_view.settings.fields[0] = custom.display().to_string().into();
    let task = key(&mut first, KeyCode::Enter).unwrap();
    run(&f, &mut first, task);
    let screen = render(&first, 100, 30);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Checking tool settings"), "{screen}");
    assert!(!first.tools_view.settings_open && first.tools_view.declared_details);
    done(&mut first);
    assert!(render(&first, 100, 30).contains("Declared tools"));
    assert_ne!(fs::read(&config).unwrap(), before);
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), manifest);
    assert!(f.calls().is_empty());

    let mut reopened = app(&f, false);
    settings(&f, &mut reopened);
    assert_eq!(
        reopened.tools_view.settings.fields[0].as_str(),
        custom.display().to_string()
    );
    reopened.tools_view.back();
    check(&f, &mut reopened);
    assert_eq!(
        f.calls(),
        "Z",
        "all Homebrew declarations use the configured manager"
    );

    let other = f.repo.parent().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    fs::create_dir(other.join(".git")).unwrap();
    fs::write(other.join("dort.toml"), manifest).unwrap();
    reopened.repository = Some(other);
    run(&f, &mut reopened, Task::Refresh);
    check(&f, &mut reopened);
    assert_eq!(
        f.calls(),
        "ZQ",
        "the other repository uses only the default manager"
    );
}

#[test]
fn search_folders_are_automatic_and_not_form_fields() {
    let f = Fixture::new();
    let mut app = app(&f, true);
    settings(&f, &mut app);
    let screen = render(&app, 100, 30);
    assert!(!screen.contains("Command search folders"), "{screen}");
    assert_eq!(app.tools_view.settings.count(), 1);
    let Some(Task::ToolsSettingsSave { editor, .. }) = key(&mut app, KeyCode::Enter) else {
        panic!("expected tool settings review");
    };
    assert_eq!(
        editor.request.search_dirs.as_slice(),
        std::slice::from_ref(&f.bin)
    );
}

#[test]
fn dry_run_validates_settings_without_writing_configuration_or_running_a_manager() {
    let f = Fixture::new();
    let config = f.host.local_config_path();
    let before = fs::read(&config).unwrap();
    let mut dry = app(&f, true);
    settings(&f, &mut dry);
    assert!(render(&dry, 100, 30).contains("Validate paths"));
    let task = key(&mut dry, KeyCode::Enter).unwrap();
    run(&f, &mut dry, task);
    let screen = render(&dry, 100, 30);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Checking tool settings"), "{screen}");
    assert!(dry.tools_view.settings_open);
    done(&mut dry);
    assert!(dry.tools_view.settings_open);
    assert_eq!(fs::read(&config).unwrap(), before);
    assert!(f.calls().is_empty());
}

#[test]
fn saved_paths_are_rebound_before_execution_and_never_fall_back_when_invalid() {
    let f = Fixture::new();
    f.program(
        "custom-brew",
        r#"printf Z >> "$HOME/calls"; printf '{"formulae":[]}'"#,
    );
    let mut ui = app(&f, false);
    settings(&f, &mut ui);
    let custom = f.bin.join("custom-brew");
    ui.tools_view.settings.fields[0] = custom.display().to_string().into();
    let task = key(&mut ui, KeyCode::Enter).unwrap();
    run(&f, &mut ui, task);
    let mut input = f.input();
    let preview = input.prepare_for_tools(&f.host, false).unwrap();
    fs::remove_file(custom).unwrap();
    assert!(preview.approve().check(&f.host).is_err());
    assert!(f.calls().is_empty());
    input.detection.search_dirs = vec![f.bin.clone()];
    let preview = input.prepare_for_tools(&f.host, false).unwrap();
    assert_eq!(
        preview
            .review()
            .needs_setup
            .iter()
            .map(|i| i.tool.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(preview.review().inspections.is_empty());
    assert!(f.calls().is_empty());
}

#[test]
fn settings_and_declaration_drafts_survive_help_but_navigation_drops_reviews() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    settings(&f, &mut app);
    key(&mut app, KeyCode::Tab);
    for c in "q?;oC3".chars() {
        assert!(key(&mut app, KeyCode::Char(c)).is_none());
    }
    let draft = app.tools_view.settings.fields.clone();
    key(&mut app, KeyCode::F(1)); // Help retains the draft.
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.tools_view.settings.fields, draft);
    assert!(!app.should_quit() && app.tools_view.settings_open);
    key(&mut app, KeyCode::Esc); // Stop editing.
    assert!(app.tools_view.settings_open);
    key(&mut app, KeyCode::Esc); // Tool details.
    assert!(app.tools_view.declared_details && !app.tools_view.settings_open);
    settings(&f, &mut app);
    assert_eq!(app.tools_view.settings.fields, draft);
    assert!(f.calls().is_empty());
    app.activate(Action::Destination(Tab::Files));
    assert!(!app.tools_view.settings_open);
}
#[test]
fn accepted_settings_invalidate_old_results_and_late_detection_never_reopens_pages() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    check(&f, &mut app);
    settings(&f, &mut app);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    assert!(render(&app, 100, 30).contains("Finished"));
    done(&mut app);
    assert!(app.tools_view.declared.checked.is_none());
    assert_eq!(f.calls(), "Q");
    let Some(Task::ToolsSettingsDetect { query, mut inputs }) = key(&mut app, KeyCode::Char('s'))
    else {
        panic!("Settings")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    app.activate(Action::Destination(Tab::Git));
    run(&f, &mut app, Task::ToolsSettingsDetect { query, inputs });
    assert!(app.tab == Tab::Git);
    assert!(!app.tools_view.settings_open && f.calls() == "Q");
}
#[test]
fn needed_settings_are_selected_tool_configuration_not_internal_binding_forms() {
    let f = Fixture::new();
    let path = f.repo.join("dort.toml");
    std::fs::write(&path, "schema=1\n[[tools]]\nid='runtime'\n[tools.install]\nprovider='brew'\npackage='node'\n[[tools]]\nid='cli'\n[tools.install]\nprovider='npm'\npackage='cli'\nversion='1.2.3'\nruntime_tool='runtime'\n").unwrap();
    let mut app = app(&f, false);
    app.tools_view.declared_selected = app
        .data
        .as_ref()
        .unwrap()
        .tools
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .iter()
        .position(|t| t.id == "cli")
        .unwrap();
    settings(&f, &mut app);
    assert_eq!(app.tools_view.settings.count(), 3);
    let request = &app.tools_view.settings.editor.as_ref().unwrap().request;
    assert!(request.runtime_tool.is_none());
    assert_eq!(request.manifest.as_ref(), Some(&path));
    let text = render(&app, 140, 40);
    for internal in [
        "Snapshot ID",
        "Runtime tool ID",
        "Manifest path",
        "Provider choice",
        "Advanced",
    ] {
        assert!(!text.contains(internal), "{text}");
    }
    assert!(
        text.contains("Node program")
            && text.contains("npm CLI")
            && text.contains("Install location")
    );
    assert!(f.calls().is_empty());
}
#[test]
fn tool_keys_have_no_snapshot_pages_numbered_tasks_or_f3_mode_switches() {
    let f = Fixture::new();
    let mut app = app(&f, true);
    for code in [KeyCode::Char('5'), KeyCode::F(3), KeyCode::F(4)] {
        assert!(key(&mut app, code).is_none());
        assert!(app.tools_view.landing() && !app.tools_view.declared_details);
    }
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let text = render(&app, w, h);
        assert!(
            !text.contains("Snapshots") && !text.contains("Advanced") && !text.contains("3 Check")
        );
        assert!(text.lines().last().unwrap().contains("F1 Help"));
    }
    assert!(f.calls().is_empty());
}
#[test]
fn checked_tools_final_screen_keeps_actions_log_and_done_reveals_declared_state() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    let Some(Task::ToolsCheckPrepare(mut input)) = key(&mut app, KeyCode::Char('c')) else {
        panic!("Check action")
    };
    input.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::ToolsCheckPrepare(input));
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, task);
    let screen = render(&app, 100, 40);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("✓ Checking Homebrew"), "{screen}");
    assert_eq!(
        app.status.as_str(),
        "Declared tools checked. Select a tool for details, or Install missing."
    );
    assert!(
        !screen.contains("Declared tools checked. Select a tool for details, or Install missing."),
        "{screen}"
    );
    assert!(app.tools_view.declared.checked.is_some());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(!app.result.visible);
    assert!(app.tools_view.declared.checked.is_some());
    assert_eq!(app.tools_view.declared.row_status("a").label(), "Missing");
    assert!(render(&app, 100, 40).contains("Missing"));
}

#[test]
fn declared_tool_status_cells_use_semantic_tones() {
    use super::design_tests::{assert_style, buffer};
    use crate::tui::appearance::{INK, WARNING};
    use ratatui::style::Modifier;
    let f = Fixture::new();
    let mut app = app(&f, false);
    app.tools_view.declared_selected = 1;
    let b = buffer(&app, 100, 40);
    assert_style(&b, "Not checked", INK, Modifier::empty());
    check(&f, &mut app);
    app.tools_view.declared_selected = 1;
    let b = buffer(&app, 100, 40);
    assert_style(&b, "Missing", WARNING, Modifier::BOLD);
}

#[test]
fn settings_tab_opens_both_providers_before_any_declarations_and_returns_to_collection() {
    let f = Fixture::new();
    let manifest = f.repo.join("dort.toml");
    fs::write(&manifest, "schema=1\n").unwrap();
    let mut app = app(&f, false);
    let Some(Task::ToolsSettingsOverview(mut inputs)) = key(&mut app, KeyCode::Char('4')) else {
        panic!("4 opens settings without a declared tool")
    };
    inputs.search_dirs = vec![f.bin.clone(), f.bin.join("missing")];
    run(&f, &mut app, Task::ToolsSettingsOverview(inputs));
    assert!(app.tools_view.settings_hub);
    assert!(super::navigation::local_available(&app));
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let screen = render(&app, w, h);
        for label in ["4 Settings", "Homebrew", "npm"] {
            assert!(screen.contains(label), "{screen}");
        }
        assert!(!screen.contains("Command search folders"));
    }
    key(&mut app, KeyCode::Enter);
    assert!(app.tools_view.settings_open && !app.tools_view.settings_hub);
    assert_eq!(app.tools_view.settings.count(), 1);
    assert_eq!(
        app.tools_view
            .settings
            .editor
            .as_ref()
            .unwrap()
            .request
            .search_dirs
            .as_slice(),
        std::slice::from_ref(&f.bin)
    );
    let save = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, save);
    done(&mut app);
    assert!(app.tools_view.settings_hub);
    assert!(render(&app, 100, 30).contains("Saved"));
    let config = dort_core::local::LocalConfig::load(&f.host).unwrap();
    let rows = config.tool_settings(&manifest);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].scope.id, dort_core::local::BREW_SETTINGS_ID);
    assert_eq!(rows[0].program, f.bin.join("brew").canonicalize().unwrap());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), "schema=1\n");
    assert!(f.calls().is_empty());

    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.tools_view.settings.count(), 3);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("Node program") && screen.contains("npm CLI script"));
    assert!(!screen.contains("Command search folders"));
    key(&mut app, KeyCode::Esc);
    if app.tools_view.settings_open {
        key(&mut app, KeyCode::Esc);
    }
    assert!(app.tools_view.settings_hub);
    key(&mut app, KeyCode::Char('1'));
    assert!(app.tools_view.at_root());
}

#[test]
fn settings_overview_click_selects_npm_and_numbered_nav_remains_available() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    render(&app, 100, 30);
    let (x, y) = (0..30)
        .flat_map(|y| (0..100).map(move |x| (x, y)))
        .find(|&(x, y)| {
            matches!(
                app.hits.target(x, y),
                Some(super::input::Target::LocalDestination(6, 3))
            )
        })
        .expect("clickable fourth Tools destination");
    let task = app
        .mouse(
            ratatui::crossterm::event::MouseEvent {
                kind: ratatui::crossterm::event::MouseEventKind::Down(
                    ratatui::crossterm::event::MouseButton::Left,
                ),
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            100,
            30,
        )
        .unwrap();
    run(&f, &mut app, task);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("Homebrew") && screen.contains("npm"));
    let (x, y) = (0..30)
        .flat_map(|y| (0..100).map(move |x| (x, y)))
        .find(|&(x, y)| {
            matches!(
                app.hits.target(x, y),
                Some(super::input::Target::ToolsRow(1))
            )
        })
        .expect("clickable npm settings row");
    app.mouse(
        ratatui::crossterm::event::MouseEvent {
            kind: ratatui::crossterm::event::MouseEventKind::Down(
                ratatui::crossterm::event::MouseButton::Left,
            ),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        100,
        30,
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.tools_view.settings.count(), 3);
    assert!(!super::navigation::local_available(&app));
    assert!(f.calls().is_empty());
}
