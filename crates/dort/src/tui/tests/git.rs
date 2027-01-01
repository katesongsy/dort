use super::{
    actions::{self, Task},
    app::{App, Tab},
    tests::render,
};
use dort_core::{
    context::HostContext,
    platform::{Architecture, Platform},
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    git: PathBuf,
    calls: PathBuf,
    host: HostContext,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        let root = base.join("git-only");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&root).unwrap();
        let git = base.join("git");
        let calls = base.join("calls");
        fs::write(&git, format!(r#"#!/bin/sh
[ "$GIT_OPTIONAL_LOCKS" = 0 ] || exit 81
[ "$GIT_CONFIG_GLOBAL" = /dev/null ] || exit 82
printf '%s\n' "$*" >> '{}'
for arg do case "$arg" in
config) if [ -e refuse ]; then printf 'filter.bad.clean\000'; exit 0; fi; exit 1;;
grep|--verify) exit 1;;
ls-files) exit 0;;
--git-path) printf '.git/info/attributes\n'; exit 0;;
--show-toplevel) if [ -e bad-root ]; then printf '/not-this-root\n'; else pwd -P; fi; exit 0;;
status) printf '# branch.oid (initial)\000# branch.head main\000'
[ ! -e empty ] || exit 0
printf '? strange\nname\000'
if [ -e tracked ]; then
printf '1 MM N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 alpha*\000';
elif [ -e patches ]; then
printf '1 .M N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 alpha*\000';
printf '1 .M N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 beta\000'; fi; exit 0;;
diff) if [ -e fail ]; then printf 'PRIVATE-PATCH-FAIL' >&2; exit 1; fi
case " $* " in
*" --patch "*)
if [ -e no-hunks ]; then exit 0; fi
case " $* " in
*" :(top,literal)alpha* "*) name=ALPHA;;
*" :(top,literal)beta "*) name=BETA;;
*) exit 92;;
esac
case " $* " in *" --cached "*) side=STAGED;; *) side=UNSTAGED;; esac
printf '%s-%s\033[31m\n' "$name" "$side"
i=1; while [ "$i" -lt 25 ]; do printf 'context %s\n' "$i"; i=$((i + 1)); done
printf '%s-%s-END\n' "$name" "$side";;
*) exit 93;;
esac; exit 0;;
esac; done
exit 90
"#, calls.display())).unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
        let host = HostContext::new(
            home.clone(),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        Self {
            _temp: temp,
            home,
            root,
            git,
            calls,
            host,
        }
    }
    fn app(&self) -> App {
        let mut app = App::new(false);
        app.git = Ok(self.git.clone());
        app.tab = Tab::Git;
        app.launch_directory = self.root.parent().unwrap().to_owned();
        app
    }
    fn run(&self, app: &mut App, task: Task) {
        if !matches!(task, Task::GitPreview(_)) {
            app.start(false);
        }
        let result =
            actions::perform_scoped(task, &self.host, app.repository.clone(), &[], |_| Ok(()))
                .map_err(|e| actions::diagnostic(&e));
        assert!(app.complete(result).is_none());
    }
    fn choose(&self, app: &mut App) {
        key(app, KeyCode::Char('w'));
        text(app, "git-only");
        let task = key(app, KeyCode::Enter).unwrap();
        self.run(app, task);
    }
    fn patch_calls(&self) -> usize {
        fs::read_to_string(&self.calls)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains(" --patch "))
            .count()
    }
    fn readonly(&self) {
        assert_eq!(fs::read_dir(&self.home).unwrap().count(), 0);
        assert!(!self.root.join("dort.toml").exists());
    }
}
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 80, 24)
}
fn text(app: &mut App, value: &str) {
    super::tests::focus_form(app);
    for c in value.chars() {
        assert!(key(app, KeyCode::Char(c)).is_none());
    }
}
#[test]
fn startup_git_follows_the_loaded_root_without_taking_over_help() {
    let f = Fixture::new();
    let mut app = f.app();
    app.tab = Tab::Overview;
    app.begin_startup_read();
    assert!(key(&mut app, KeyCode::Char('g')).is_none());
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Git / Status") && screen.contains("Loading repository data"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::F(1)).is_none());

    app.accept_startup(super::startup::Update::Declarations(Box::new(
        actions::Data {
            repository: Some(f.root.clone()),
            ..Default::default()
        },
    )));
    assert!(app.next_startup_page().is_none());
    assert!(render(&app, 80, 24).contains("Help"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    let task = app
        .next_startup_page()
        .expect("visible Git status needs its summary");
    f.run(&mut app, task);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("1 displayed") && screen.contains("git-only"),
        "{screen}"
    );
}

#[test]
fn git_context_actions_inspect_and_clear_only_the_git_display_filter() {
    let f = Fixture::new();
    let mut app = f.app();
    f.choose(&mut app);
    app.inventory.managed.query = "retained-file-filter".into();
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "no-match");
    key(&mut app, KeyCode::Esc);
    assert!(app.activate(super::shell::Action::ClearFilter).is_none());
    assert!(app.git_view.search.query.is_empty());
    assert_eq!(app.inventory.managed.query, "retained-file-filter");
    assert!(app.activate(super::shell::Action::Inspect).is_none());
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("Git details"));
    assert_eq!(f.patch_calls(), 0);
    f.readonly();
}
#[test]
fn independent_git_status_matches_backend_without_patch_content() {
    let f = Fixture::new();
    let mut app = f.app();
    f.choose(&mut app);
    assert!(app.repository.is_none() && !app.git_view.follows_files);
    let screen = render(&app, 100, 30);
    assert!(
        screen.contains("initial") && screen.contains("main") && screen.contains("strange\\nname")
    );
    let backend = dort_core::git::Git::new(f.git.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(app.git_view.status.as_ref().unwrap()).unwrap(),
        serde_json::to_value(backend.status(&f.root).unwrap()).unwrap()
    );
    for former_page in ['s', 'u', '2', '3'] {
        assert!(key(&mut app, KeyCode::Char(former_page)).is_none());
        assert!(render(&app, 100, 30).contains("Git / Status"));
    }
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "q?/");
    key(&mut app, KeyCode::Esc);
    assert!(!app.should_quit() && render(&app, 100, 30).contains("0 displayed"));
    key(&mut app, KeyCode::Delete);
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    f.run(&mut app, task);
    assert_eq!(f.patch_calls(), 0);
    assert!(!render(&app, 100, 30).contains("PRIVATE-PATCH"));
    f.readonly();
}
#[test]
fn missing_lazygit_is_hidden_and_ignored() {
    use super::{external_tools::Tool, shell::Action};

    let fixture = Fixture::new();
    let mut app = fixture.app();
    fixture.choose(&mut app);
    let status = render(&app, 140, 40);
    assert!(status.contains("Git / Status"));
    assert!(status.contains("Status is read-only."));
    assert!(!status.contains("Open Lazygit"));

    assert!(key(&mut app, KeyCode::Char('l')).is_none());
    assert!(app.activate(Action::OpenExternal(Tool::Lazygit)).is_none());
    assert!(app.external_launch.is_none());
    assert_eq!(render(&app, 140, 40), status);

    assert!(key(&mut app, KeyCode::F(2)).is_none());
    let more = render(&app, 140, 40);
    assert!(more.contains("More actions"));
    assert!(!more.contains("Open Lazygit"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(key(&mut app, KeyCode::F(1)).is_none());
    let help = render(&app, 140, 40);
    assert!(help.contains("Git status"));
    assert!(!help.contains("Lazygit"));
}

#[test]
fn lazygit_shortcut_uses_the_git_scope_and_respects_filter_and_dry_run() {
    use super::external_tools::Tool;

    let fixture = Fixture::new();
    let mut app = fixture.app();
    let program = fixture.git.with_file_name("lazygit");
    app.external_programs.lazygit = Some(program.clone());
    fixture.choose(&mut app);
    app.repository = Some(fixture.root.join("other"));
    assert!(render(&app, 140, 40).contains("l Open Lazygit"));
    assert!(key(&mut app, KeyCode::F(2)).is_none());
    assert!(render(&app, 140, 40).contains("Open Lazygit"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    key(&mut app, KeyCode::Char('/'));
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.git_view.search.query, "l");
    assert!(app.external_launch.is_none());
    key(&mut app, KeyCode::Esc);
    assert!(key(&mut app, KeyCode::Char('l')).is_none());
    let launch = app.external_launch.take().expect("Lazygit launch");
    assert_eq!(launch.tool, Tool::Lazygit);
    assert_eq!(launch.program, program);
    assert_eq!(launch.root, fixture.root);

    app.dry_run = true;
    assert!(key(&mut app, KeyCode::Char('l')).is_none());
    assert!(app.external_launch.is_none());
    assert!(render(&app, 140, 32).contains("Exit dry run to open Lazygit."));
}

#[test]
fn summary_refusals_empty_and_missing_git_are_handled() {
    let f = Fixture::new();
    let mut app = f.app();
    assert!(render(&app, 100, 30).contains("No Git folder is selected."));
    app.git = Err("Git unavailable".into());
    key(&mut app, KeyCode::Char('g'));
    text(&mut app, "git-only");
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.error.as_ref().unwrap().contains("restart"));
    assert_eq!(app.git_view.draft, "git-only");
    app.git = Ok(f.git.clone());
    key(&mut app, KeyCode::Esc);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    f.run(&mut app, task);
    for (refusal, reason) in [
        ("refuse", "Git has a configured content filter"),
        ("bad-root", "is not the top-level folder of the checkout"),
    ] {
        fs::write(f.root.join(refusal), "").unwrap();
        let task = key(&mut app, KeyCode::F(5)).unwrap();
        f.run(&mut app, task);
        assert!(app.error.as_ref().unwrap().contains(reason));
        key(&mut app, KeyCode::Esc);
        assert!(render(&app, 100, 30).contains("Git status is unavailable for this folder."));
        fs::remove_file(f.root.join(refusal)).unwrap();
    }
    fs::write(f.root.join("empty"), "").unwrap();
    let task = key(&mut app, KeyCode::F(5)).unwrap();
    f.run(&mut app, task);
    assert!(render(&app, 100, 30).contains("No changes"));
    f.readonly();
}
#[test]
fn versions_distinguish_no_pin_no_earlier_version_and_missing_files() {
    use super::{actions::Output, shell::Overlay};
    use dort_core::{
        pins::CommitOid,
        sync::{PreviousVersion, Versions},
    };

    let mut app = Fixture::new().app();
    let oid = |digit: &str| CommitOid::parse(&digit.repeat(40)).unwrap();
    for (report, expected) in [
        (
            Versions {
                active: None,
                previous: vec![],
                next: None,
            },
            "This repository has no active pin.",
        ),
        (
            Versions {
                active: Some(oid("1")),
                previous: vec![],
                next: None,
            },
            "This repository has an active pin but no earlier pinned versions",
        ),
        (
            Versions {
                active: Some(oid("1")),
                previous: vec![PreviousVersion {
                    commit: oid("2"),
                    copies_missing: true,
                }],
                next: None,
            },
            "This version's saved files are missing.",
        ),
    ] {
        app.complete(Ok(Output::Versions(report, false)));
        assert!(matches!(app.shell.overlay, Some(Overlay::Versions { .. })));
        let screen = render(&app, 140, 40);
        assert!(screen.contains(expected), "{screen}");
        assert!(!screen.contains("Review restore"), "{screen}");
    }
}
#[test]
fn git_root_default_and_independent_selection_do_not_require_healthy_file_observation() {
    let f = Fixture::new();
    let mut app = f.app();
    // Select an ordinary directory with no manifest: file observation fails, Git remains usable.
    let result = actions::perform(
        Task::Select(Some(f.root.clone())),
        &f.host,
        None,
        |_| Ok(()),
    )
    .unwrap();
    app.complete(Ok(result));
    assert!(app.data.as_ref().unwrap().files_error.is_some());
    let task = app
        .activate(super::shell::Action::Destination(Tab::Git))
        .unwrap();
    f.run(&mut app, task);
    assert_eq!(app.git_view.root.as_ref(), Some(&f.root));
    assert!(app.git_view.follows_files && app.git_view.status.is_some());
    // Pin the Git-only root, then change file repository independently.
    f.choose(&mut app);
    let other = f.root.parent().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    let result =
        actions::perform(Task::Select(Some(other.clone())), &f.host, None, |_| Ok(())).unwrap();
    app.complete(Ok(result));
    assert_eq!(app.repository.as_ref(), Some(&other));
    assert_eq!(app.git_view.root.as_ref(), Some(&f.root));
    let task = app.activate(super::shell::Action::GitDefault).unwrap();
    f.run(&mut app, task);
    assert_eq!(app.git_view.root.as_ref(), Some(&other));
    assert!(app.git_view.follows_files);
    f.readonly();
}
#[test]
fn git_selection_uses_raw_identity_across_refresh_and_compact_search_is_visible() {
    fn summary(names: &[&str]) -> dort_core::git::Status {
        dort_core::git::Status {
            schema: 1,
            read_only: true,
            branch: vec!["branch.head detached".into()],
            entries: names
                .iter()
                .map(|name| dort_core::git::StatusEntry {
                    kind: "rename_or_copy".into(),
                    xy: Some("R.".into()),
                    path: (*name).into(),
                    original_path: Some("old\nname".into()),
                })
                .collect(),
        }
    }
    let mut app = App::new(false);
    app.tab = Tab::Git;
    app.git_view.accept(summary(&["first", "second\u{202e}"]));
    key(&mut app, KeyCode::Down);
    app.git_view.accept(summary(&["second\u{202e}", "first"]));
    for code in [KeyCode::PageDown, KeyCode::PageUp, KeyCode::Home] {
        assert!(key(&mut app, code).is_none());
        assert!(!app.git_view.browsing_details());
    }
    key(&mut app, KeyCode::Enter);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("second\\u{202e}") && screen.contains("Original path: \"old\\nname\""));
    key(&mut app, KeyCode::Esc);
    assert!(render(&app, 48, 14).contains("› second\\u{202e}"));
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "q?/");
    assert!(render(&app, 48, 14).contains("[q?/"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Delete);
    app.git_view.accept(summary(&[]));
    assert!(render(&app, 100, 30).contains("0 entries"));
}
#[test]
fn git_root_details_page_by_the_visible_rows() {
    let mut app = App::new(true);
    app.tab = Tab::Git;
    app.git_view.editing_root = true;
    app.git_view.draft = "q?".repeat(2000).into();
    render(&app, 80, 24);
    assert!(key(&mut app, KeyCode::F(3)).is_none());
    let first = render(&app, 80, 24);
    assert!(first.contains("Git root draft"));
    let page = app.hits.page_rows();
    assert!(page > 2, "root details page by the rendered viewport");
    assert!(key(&mut app, KeyCode::PageDown).is_none());
    let second = render(&app, 80, 24);
    assert_ne!(first, second);
    assert!(key(&mut app, KeyCode::PageUp).is_none());
    assert_eq!(render(&app, 80, 24), first);
    for (ch, expected) in [('f', &second), ('b', &first)] {
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL),
                80,
                24
            )
            .is_none()
        );
        assert_eq!(&render(&app, 80, 24), expected);
    }
}
#[test]
fn compact_git_root_draft_is_visible_at_the_terminal_floor() {
    let mut app = App::new(true);
    app.tab = Tab::Git;
    app.git_view.editing_root = true;
    app.git_view.draft = "q?".repeat(2000).into();
    assert!(render(&app, 48, 14).contains("Exact Git root"));
    assert!(
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 47, 13)
            .is_none()
    );
    assert!(app.git_view.editing_root);
}

fn wide_key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 140, 32)
}

#[test]
fn wide_git_preview_follows_keyboard_mouse_and_filter_without_confirmation() {
    let f = Fixture::new();
    let mut app = f.app();
    f.choose(&mut app);
    assert!(app.next_git_preview().is_none(), "untracked selection");
    assert!(render(&app, 140, 32).contains("untracked"));

    fs::write(f.root.join("patches"), "").unwrap();
    let summary = wide_key(&mut app, KeyCode::F(5)).unwrap();
    f.run(&mut app, summary);
    wide_key(&mut app, KeyCode::Down);
    let preview = app.next_git_preview().unwrap();
    assert!(render(&app, 140, 32).contains("Reading selected patch"));
    assert!(!app.is_busy());
    f.run(&mut app, preview);
    let screen = render(&app, 140, 32);
    assert!(screen.contains("Selected patch") && screen.contains("Focus patch"));
    let patch_heading = screen
        .lines()
        .position(|row| row.contains("Selected patch"));
    let details_heading = screen.lines().position(|row| row.contains("Git details"));
    assert!(
        patch_heading
            .zip(details_heading)
            .is_some_and(|(patch, details)| patch < details),
        "{screen}"
    );
    assert!(screen.contains("Path: \"alpha*\""), "{screen}");
    assert!(!screen.lines().last().unwrap().contains("F3"), "{screen}");
    assert!(screen.contains("ALPHA-UNSTAGED\\x1b[31m") && !screen.contains("BETA-UNSTAGED"));
    assert!(!screen.contains('\x1b') && !screen.contains("View patch"));

    let (column, row) = (0..32)
        .flat_map(|y| (0..140).map(move |x| (x, y)))
        .find(|&(x, y)| matches!(app.hits.target(x, y), Some(super::input::Target::Row(2))))
        .unwrap();
    assert!(
        app.mouse(
            ratatui::crossterm::event::MouseEvent {
                kind: ratatui::crossterm::event::MouseEventKind::Down(
                    ratatui::crossterm::event::MouseButton::Left
                ),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            140,
            32,
        )
        .is_none()
    );
    assert!(!render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    let preview = app.next_git_preview().unwrap();
    f.run(&mut app, preview);
    let screen = render(&app, 140, 32);
    assert!(screen.contains("› beta") && screen.contains("BETA-UNSTAGED"));
    assert!(screen.contains("Path: \"beta\"") && !screen.contains("Path: \"alpha*\""));
    assert!(
        app.mouse(
            ratatui::crossterm::event::MouseEvent {
                kind: ratatui::crossterm::event::MouseEventKind::ScrollDown,
                column: 90,
                row,
                modifiers: KeyModifiers::NONE,
            },
            140,
            32,
        )
        .is_none()
    );
    let scrolled = render(&app, 140, 32);
    assert!(scrolled.contains("› beta") && scrolled.contains("BETA-UNSTAGED-END"));
    assert_eq!(scrolled.matches("[Active]").count(), 1, "{scrolled}");
    wide_key(&mut app, KeyCode::Up);
    assert!(render(&app, 140, 32).contains("› beta"));
    wide_key(&mut app, KeyCode::Tab);
    wide_key(&mut app, KeyCode::Up);
    let preview = app.next_git_preview().unwrap();
    f.run(&mut app, preview);
    assert!(render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    wide_key(&mut app, KeyCode::Char('/'));
    text(&mut app, "beta");
    key(&mut app, KeyCode::Enter);
    let preview = app.next_git_preview().unwrap();
    f.run(&mut app, preview);
    assert!(render(&app, 140, 32).contains("BETA-UNSTAGED"));
    assert!(wide_key(&mut app, KeyCode::Char('s')).is_none());
    assert!(render(&app, 140, 32).contains("BETA-UNSTAGED"));
    f.readonly();
}

#[test]
fn compact_status_opens_patch_with_details_below_it() {
    let f = Fixture::new();
    fs::write(f.root.join("tracked"), "").unwrap();
    let mut app = f.app();
    f.choose(&mut app);
    assert!(app.next_git_preview().is_none());
    key(&mut app, KeyCode::Down);
    let preview = app.next_git_preview().unwrap();
    f.run(&mut app, preview);
    let list = render(&app, 80, 24);
    assert!(list.contains("Open patch") && !list.contains("ALPHA-STAGED"));
    assert!(!list.lines().last().unwrap().contains("F3"), "{list}");
    key(&mut app, KeyCode::Enter);
    let start = render(&app, 80, 24);
    assert!(start.contains("Selected patch [Active]") && start.contains("ALPHA-STAGED"));
    assert!(start.contains("Git details") && start.contains("Staged / unstaged: MM"));
    key(&mut app, KeyCode::End);
    let end = render(&app, 80, 24);
    assert!(end.contains("ALPHA-UNSTAGED-END"));
    key(&mut app, KeyCode::F(1));
    let help = render(&app, 80, 24);
    assert!(help.contains("Help") && !help.contains("ALPHA-UNSTAGED"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Enter);
    let details = render(&app, 80, 24);
    assert!(details.contains("Git details [Active]") && details.contains("Selected patch"));
    key(&mut app, KeyCode::PageDown);
    let scrolled = render(&app, 80, 24);
    assert!(scrolled.contains("Git-only root:") && scrolled.contains("ALPHA-UNSTAGED-END"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Enter);
    let untracked = render(&app, 80, 24);
    assert!(untracked.contains("Git details") && untracked.contains("untracked"));
    assert_eq!(f.patch_calls(), 2);
}

#[test]
fn stale_patch_reads_cannot_return_after_selection_refresh_page_or_size_changes() {
    let f = Fixture::new();
    let mut app = f.app();
    fs::write(f.root.join("patches"), "").unwrap();
    f.choose(&mut app);
    wide_key(&mut app, KeyCode::Down);
    let first = app.next_git_preview().unwrap();
    wide_key(&mut app, KeyCode::Down);
    wide_key(&mut app, KeyCode::Up);
    let latest = app.next_git_preview().unwrap();
    f.run(&mut app, first);
    assert!(!render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    f.run(&mut app, latest);
    assert!(render(&app, 140, 32).contains("ALPHA-UNSTAGED"));

    let summary = wide_key(&mut app, KeyCode::F(5)).unwrap();
    assert!(!render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    f.run(&mut app, summary);
    let before_refresh = app.next_git_preview().unwrap();
    let summary = wide_key(&mut app, KeyCode::F(5)).unwrap();
    f.run(&mut app, summary);
    let after_refresh = app.next_git_preview().unwrap();
    f.run(&mut app, before_refresh);
    assert!(!render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    app.resize(47, 13);
    f.run(&mut app, after_refresh);
    assert!(app.next_git_preview().is_none());
    app.resize(140, 32);
    app.sync_git_preview();
    let before_page = app.next_git_preview().unwrap();
    wide_key(&mut app, KeyCode::Char('o'));
    assert!(app.tab == Tab::Overview);
    f.run(&mut app, before_page);
    assert!(!render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
    assert!(!app.is_busy() && app.error.is_none());
}

#[test]
fn patch_errors_and_empty_output_fall_back_without_diagnostics_or_retries_until_refresh() {
    let f = Fixture::new();
    let mut app = f.app();
    fs::write(f.root.join("patches"), "").unwrap();
    f.choose(&mut app);
    wide_key(&mut app, KeyCode::Down);
    for (marker, message) in [
        ("fail", "Could not read the selected patch"),
        ("no-hunks", "No patch for the selected change"),
    ] {
        let summary = wide_key(&mut app, KeyCode::F(5)).unwrap();
        f.run(&mut app, summary);
        let preview = app.next_git_preview().unwrap();
        fs::write(f.root.join(marker), "").unwrap();
        f.run(&mut app, preview);
        let screen = render(&app, 140, 32);
        assert!(screen.contains("Git details") && screen.contains(message));
        assert!(!screen.contains("PRIVATE-PATCH-FAIL") && !screen.contains("Selected patch"));
        assert!(app.next_git_preview().is_none() && app.error.is_none());
        fs::remove_file(f.root.join(marker)).unwrap();
    }
    let summary = wide_key(&mut app, KeyCode::F(5)).unwrap();
    f.run(&mut app, summary);
    let preview = app.next_git_preview().unwrap();
    f.run(&mut app, preview);
    assert!(render(&app, 140, 32).contains("ALPHA-UNSTAGED"));
}
