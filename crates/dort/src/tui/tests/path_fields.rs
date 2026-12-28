use super::{App, key, render};
use crate::tui::actions::{self, Output, Task};
use dort_core::{
    context::HostContext,
    platform::{Architecture, Platform},
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;

fn press(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(key(code), 80, 24)
}

fn choose(app: &mut App) {
    let host = HostContext::new(
        app.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    app.complete(Ok(Output::Data(actions::load(&host, None).unwrap())));
    assert!(
        app.key(
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
            80,
            24
        )
        .is_none()
    );
    assert!(press(app, KeyCode::Enter).is_none());
    assert!(render(app, 80, 24).contains("Select repository"));
}

fn text(app: &mut App, value: &str) {
    for c in value.chars() {
        assert!(press(app, KeyCode::Char(c)).is_none());
    }
}

#[test]
fn choose_resolves_the_edited_home_path_independently_of_launch_directory() {
    let mut app = App::new(false);
    app.home = PathBuf::from("/example/home");
    app.launch_directory = PathBuf::from("/example/launch");
    choose(&mut app);
    assert!(press(&mut app, KeyCode::Tab).is_none());
    text(&mut app, "~/workspace/dortfiles");
    press(&mut app, KeyCode::Left);
    text(&mut app, "x");
    let Some(Task::Select(Some(path))) = press(&mut app, KeyCode::Enter) else {
        panic!("expected repository selection");
    };
    assert_eq!(path, PathBuf::from("/example/home/workspace/dortfilexs"));
}

fn scratch_app() -> (tempfile::TempDir, App) {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let mut app = App::new(false);
    app.home = root.join("home");
    app.launch_directory = root.join("launch");
    std::fs::create_dir(&app.home).unwrap();
    std::fs::create_dir(&app.launch_directory).unwrap();
    (scratch, app)
}

#[test]
fn tab_adds_a_slash_to_an_existing_folder_and_completes_its_child() {
    let (_scratch, mut app) = scratch_app();
    std::fs::create_dir_all(app.home.join("workspace/文 件")).unwrap();
    choose(&mut app);
    press(&mut app, KeyCode::Tab);
    text(&mut app, "~/workspace");
    press(&mut app, KeyCode::Tab);
    text(&mut app, "文");
    press(&mut app, KeyCode::Tab);
    let Some(Task::Select(Some(path))) = press(&mut app, KeyCode::Enter) else {
        panic!("expected repository selection");
    };
    assert_eq!(path, app.home.join("workspace/文 件"));
}

#[test]
fn clone_preserves_git_sources_and_expands_local_paths() {
    use crate::tui::shell::{Form, Overlay};
    for source in [
        "https://example.org/project",
        "ssh://git@example.org/user/repo",
        "git@example.org:user/repo",
        "~/repo",
    ] {
        let (_scratch, mut app) = scratch_app();
        app.git = Ok("/trusted/git".into());
        app.shell.overlay = Some(Overlay::Form(Form::Clone));
        press(&mut app, KeyCode::Tab);
        text(&mut app, source);
        press(&mut app, KeyCode::Tab);
        text(&mut app, "~/new");
        let Some(Task::Clone {
            source: actual,
            root,
            ..
        }) = press(&mut app, KeyCode::Enter)
        else {
            panic!("expected clone review");
        };
        let local = app.home.join("repo");
        assert_eq!(
            actual,
            if source == "~/repo" {
                local.to_str().unwrap()
            } else {
                source
            }
        );
        assert_eq!(root, app.home.join("new"));
    }
}

#[test]
fn incoming_preserves_configured_remote_names_with_slashes() {
    use crate::tui::shell::{Form, Overlay};
    let (_scratch, mut app) = scratch_app();
    app.git_view.root = Some(app.launch_directory.clone());
    app.shell.overlay = Some(Overlay::Form(Form::Incoming));
    press(&mut app, KeyCode::Tab);
    text(&mut app, "team/upstream");
    let Some(Task::ReviewIncoming { remote, .. }) = press(&mut app, KeyCode::Enter) else {
        panic!("expected incoming review");
    };
    assert_eq!(remote, "team/upstream");
}

#[test]
fn tab_extends_common_prefix_then_offers_the_matching_folders() {
    let (_scratch, mut app) = scratch_app();
    for path in ["workspace-a", "workspace-b"] {
        std::fs::create_dir(app.home.join(path)).unwrap();
    }
    std::fs::write(app.home.join("workspace-file"), "").unwrap();
    choose(&mut app);
    press(&mut app, KeyCode::Tab);
    text(&mut app, "~/wor");
    press(&mut app, KeyCode::Tab);
    let draft = render(&app, 80, 24);
    assert!(draft.contains("~/workspace-"), "{draft}");
    // Path controls share the single footer/More catalog rather than
    // duplicating action hints inside the form.
    let actions = crate::tui::workbench::actions(&app);
    assert!(
        actions
            .iter()
            .any(|a| a.key == "F7" && a.label == "Browse paths")
    );
    assert!(
        actions
            .iter()
            .any(|a| a.key == "Tab" && a.label == "Complete path")
    );
    press(&mut app, KeyCode::Tab);
    let matches = render(&app, 80, 24);
    assert!(
        matches.contains("workspace-a") && matches.contains("workspace-b"),
        "{matches}"
    );
    assert!(!matches.contains("workspace-file"));
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("~/workspace-b/"));
    let Some(Task::Select(Some(path))) = press(&mut app, KeyCode::Enter) else {
        panic!("expected repository selection");
    };
    assert_eq!(path, app.home.join("workspace-b/"));
}

#[test]
fn folder_browser_can_walk_back_and_cancel_without_touching_the_draft() {
    let (_scratch, mut app) = scratch_app();
    std::fs::create_dir_all(app.home.join("work/project")).unwrap();
    choose(&mut app);
    press(&mut app, KeyCode::Tab);
    text(&mut app, "~/wo");
    press(&mut app, KeyCode::Left);
    assert!(press(&mut app, KeyCode::F(7)).is_none());
    assert!(render(&app, 80, 24).contains("Space Use this folder"));
    assert!(press(&mut app, KeyCode::Enter).is_none());
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("project") && screen.contains("/home/work"),
        "{screen}"
    );
    press(&mut app, KeyCode::Left);
    assert!(render(&app, 80, 24).contains("Open folder"));
    press(&mut app, KeyCode::Esc);
    text(&mut app, "x");
    let Some(Task::Select(Some(path))) = press(&mut app, KeyCode::Enter) else {
        panic!("expected repository selection");
    };
    assert_eq!(path, app.home.join("wxo"));
}

#[test]
fn folder_and_file_selections_fill_the_field_but_do_not_submit() {
    use crate::tui::shell::Action;
    let (_scratch, mut app) = scratch_app();
    std::fs::create_dir(app.launch_directory.join("workspace")).unwrap();
    std::fs::write(app.launch_directory.join("workspace/dort.toml"), "schema=1").unwrap();
    choose(&mut app);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::F(7));
    press(&mut app, KeyCode::Enter);
    assert!(press(&mut app, KeyCode::Char(' ')).is_none());
    let Some(Task::Select(Some(path))) = press(&mut app, KeyCode::Enter) else {
        panic!("expected repository selection");
    };
    assert_eq!(path, app.launch_directory.join("workspace"));

    app.activate(Action::CheckStandalone);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::F(7));
    assert!(press(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("Enter Use file"));
    assert!(press(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("workspace/dort.toml"));
    let Some(Task::Check {
        manifest: Some(path),
        ..
    }) = press(&mut app, KeyCode::Enter)
    else {
        panic!("expected a manifest check");
    };
    assert_eq!(path, app.launch_directory.join("workspace/dort.toml"));
}

#[test]
fn wide_grapheme_stays_under_the_cursor_in_a_scrolled_field() {
    use ratatui::{Terminal, backend::TestBackend};
    let (_scratch, mut app) = scratch_app();
    choose(&mut app);
    press(&mut app, KeyCode::Tab);
    text(&mut app, &format!("~/{}界e\u{301}", "long".repeat(30)));
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Left);
    let mut terminal = Terminal::new(TestBackend::new(48, 14)).unwrap();
    terminal
        .draw(|frame| crate::tui::views::draw(frame, &app))
        .unwrap();
    let position = terminal.get_cursor_position().unwrap();
    assert_eq!(terminal.backend().buffer()[position].symbol(), "界");
}

#[test]
fn adoption_browser_keeps_home_and_repository_paths_portable() {
    use crate::tui::shell::{Form, Overlay};
    let (_scratch, mut app) = scratch_app();
    let repo = app.launch_directory.join("repo");
    std::fs::create_dir_all(repo.join("files")).unwrap();
    std::fs::write(repo.join("files/example"), "repository bytes").unwrap();
    std::fs::write(app.home.join(".example"), "home bytes").unwrap();
    app.repository = Some(repo);
    app.shell.overlay = Some(Overlay::Form(Form::Adopt));
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::F(7));
    assert!(press(&mut app, KeyCode::Enter).is_none());
    assert!(press(&mut app, KeyCode::Tab).is_none());
    text(&mut app, "example-id");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::F(7));
    assert!(press(&mut app, KeyCode::Enter).is_none());
    assert!(press(&mut app, KeyCode::Enter).is_none());
    let Some(Task::Files(dort_core::planner::Request::Adopt { mapping })) =
        press(&mut app, KeyCode::Enter)
    else {
        panic!("expected an adoption review");
    };
    assert_eq!(mapping.target, PathBuf::from("~/.example"));
    assert_eq!(mapping.source, Some(PathBuf::from("files/example")));
    assert_eq!(mapping.id, "example-id");
    assert_eq!(
        std::fs::read_to_string(app.home.join(".example")).unwrap(),
        "home bytes"
    );
}
