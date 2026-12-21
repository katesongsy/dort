use super::{
    actions::{self, Output, Task},
    app::{App, Tab},
    discover_content,
    shell::{Action, Overlay},
    tests::render,
};
use crate::tui::appearance::HEADING;
use crate::tui::inventory::Page as FilesPage;
use dort_core::{
    context::HostContext,
    platform::{Architecture, Platform},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};
use std::fs;

struct Fixture {
    _temp: tempfile::TempDir,
    host: HostContext,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap().join("home");
        fs::create_dir(&home).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        fs::write(
            host.home.join(".a"),
            "synthetic-preview-A\n\u{1b}[31mescaped\n",
        )
        .unwrap();
        fs::write(host.home.join(".b"), "synthetic-preview-B\n").unwrap();
        Self { _temp: temp, host }
    }
    fn app(&self) -> App {
        let mut app = App::new(false);
        app.tab = Tab::Files;
        app.files_page = FilesPage::Discover;
        app.complete(Ok(actions::perform(
            Task::Discover,
            &self.host,
            None,
            |_| Ok(()),
        )
        .unwrap()));
        app.resize(140, 40);
        app
    }
    fn finish(&self, task: Task) -> Output {
        actions::perform(task, &self.host, None, |_| Ok(())).unwrap()
    }
    fn run(&self, app: &mut App, mut next: Option<Task>) {
        while let Some(task) = next {
            let mut worker = None;
            super::launch(task, &self.host, app, &mut worker).unwrap();
            next = app.complete_task(worker.unwrap().join().unwrap());
        }
        assert!(app.error.is_none(), "{}", app.status);
    }
    fn press(&self, app: &mut App, code: KeyCode) {
        let task = key(app, code);
        self.run(app, task);
    }
}
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 140, 40)
}
#[test]
fn discover_reuses_results_until_refreshed() {
    let f = Fixture::new();
    let mut app = App::new(false);
    f.run(&mut app, Some(Task::Refresh));
    f.press(&mut app, KeyCode::Char('f'));
    f.press(&mut app, KeyCode::Char('2'));
    assert!(render(&app, 140, 40).contains(".a"));
    app.resize(140, 40);
    let old_content = f.finish(discover_content::next(&mut app).unwrap());

    f.press(&mut app, KeyCode::Char('o'));
    fs::write(f.host.home.join(".new-setting"), "ordinary settings").unwrap();
    fs::write(f.host.home.join(".a"), "edited setting").unwrap();
    f.press(&mut app, KeyCode::Char('f'));
    f.press(&mut app, KeyCode::Char('2'));
    app.complete(Ok(old_content));
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains(".a") && !screen.contains(".new-setting"),
        "{screen}"
    );
    assert!(!screen.contains("synthetic-preview-A"), "{screen}");
    let reread = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(reread)));
    assert!(render(&app, 140, 40).contains("Changed or ineligible file"));

    f.press(&mut app, KeyCode::F(5));
    assert!(render(&app, 140, 40).contains(".new-setting"));

    f.press(&mut app, KeyCode::Char('1'));
    fs::write(f.host.home.join(".another-setting"), "ordinary settings").unwrap();
    f.press(&mut app, KeyCode::F(5));
    f.press(&mut app, KeyCode::Char('2'));
    assert!(render(&app, 140, 40).contains(".another-setting"));
}

#[test]
fn discover_hides_a_path_after_saving_its_secret_declaration() {
    use dort_core::{local::RepositoryRegistry, state::WriterLock};
    let f = Fixture::new();
    let root = f.host.home.parent().unwrap().join("repository");
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join("dort.toml"), "schema = 1\n").unwrap();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &root).unwrap();
    fs::write(f.host.home.join(".private-setting"), "dummy secret value").unwrap();

    let mut app = App::new(false);
    f.run(&mut app, Some(Task::Refresh));
    f.press(&mut app, KeyCode::Char('f'));
    f.press(&mut app, KeyCode::Char('2'));
    assert!(render(&app, 140, 40).contains(".private-setting"));

    f.press(&mut app, KeyCode::Char('6'));
    f.press(&mut app, KeyCode::Char('n'));
    for c in "private-setting".chars() {
        f.press(&mut app, KeyCode::Char(c));
    }
    f.press(&mut app, KeyCode::Tab);
    for c in "~/.private-setting".chars() {
        f.press(&mut app, KeyCode::Char(c));
    }
    f.press(&mut app, KeyCode::Enter);
    let approved = super::tests::approve_ready(&mut app, 140, 40).unwrap();
    f.run(&mut app, Some(approved));
    assert!(
        fs::read_to_string(root.join("dort.toml"))
            .unwrap()
            .contains("[[secrets]]")
    );

    f.press(&mut app, KeyCode::Char('2'));
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains(".a") && !screen.contains(".private-setting"),
        "{screen}"
    );
}

#[test]
fn discover_uses_home_end_and_leaves_g_to_git() {
    let f = Fixture::new();
    for reading in [false, true] {
        let mut app = f.app();
        render(&app, 140, 40);
        if reading {
            key(&mut app, KeyCode::Enter);
            assert!(app.content.focused);
        } else {
            key(&mut app, KeyCode::End);
            assert_eq!(app.candidate_selected, 1);
            key(&mut app, KeyCode::Home);
        }
        key(&mut app, KeyCode::Char('G'));
        assert_eq!(app.candidate_selected, 0);
        assert_eq!(app.content.scroll, 0);
        key(&mut app, KeyCode::Char('g'));
        assert!(app.tab == Tab::Git);
        assert!(!app.content.focused);
        assert!(app.preview.is_none());
    }
}
#[test]
fn contextual_content_help_withholds_payload_rejects_late_read_and_restores_focus() {
    let f = Fixture::new();
    let mut app = f.app();
    let read = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read)));
    key(&mut app, KeyCode::Enter);
    assert!(app.content.focused);
    app.content.scroll = 2;
    let selected = app.candidate_selected;
    key(&mut app, KeyCode::F(1));
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        super::files::FORMATTED_ROWS.with(|r| r.set(0));
        let screen = render(&app, w, h);
        assert!(screen.contains("Selected file contents"));
        assert!(!screen.contains("synthetic-preview-A")); // Dimmed location metadata is not private content.
        assert_eq!(super::files::FORMATTED_ROWS.with(|r| r.get()), 0);
    }
    assert!(!app.content.text().contains("synthetic-preview-A"));
    assert!(discover_content::next(&mut app).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.content.focused);
    assert_eq!(app.content.scroll, 2);
    assert_eq!(app.candidate_selected, selected);
    let late = discover_content::next(&mut app).unwrap();
    key(&mut app, KeyCode::F(1));
    app.complete(Ok(f.finish(late)));
    assert!(!app.content.text().contains("synthetic-preview-A"));
    key(&mut app, KeyCode::Esc);
    let fresh = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(fresh)));
    assert!(app.content.text().contains("synthetic-preview-A"));
    assert!(app.content.focused);
    app.content.scroll = 2;
    key(&mut app, KeyCode::F(1));
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        assert!(!render(&app, w, h).contains("synthetic-preview-A"));
    }
    assert!(!app.content.available() && discover_content::next(&mut app).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.content.focused && app.content.scroll == 2);
    let late = discover_content::next(&mut app).unwrap();
    key(&mut app, KeyCode::F(1));
    app.complete(Ok(f.finish(late)));
    assert!(!app.content.text().contains("synthetic-preview-A"));
    key(&mut app, KeyCode::Esc);
    let fresh = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(fresh)));
    assert!(app.content.text().contains("synthetic-preview-A"));
}
#[test]
fn content_focus_uses_wrapped_viewport_without_selection_changes_or_rereads() {
    let f = Fixture::new();
    fs::write(
        f.host.home.join(".a"),
        "ordinary-wrapped-settings ".repeat(1500),
    )
    .unwrap();
    let mut app = f.app();
    let read = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read)));
    let queue = render(&app, 140, 40);
    assert!(!queue.contains("Selected content [Active]"));
    key(&mut app, KeyCode::Tab);
    assert!(render(&app, 140, 40).contains("Selected content [Active]"));
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    let (x, y) = (0..40)
        .flat_map(|y| (0..140).map(move |x| (x, y)))
        .find(|(x, y)| {
            matches!(
                app.hits.target(*x, *y),
                Some(super::input::Target::DiscoverFocus(true))
            )
        })
        .unwrap();
    assert_eq!(terminal.backend().buffer()[(x, y)].fg, HEADING);
    assert!(discover_content::next(&mut app).is_none());
    let selected = app.candidate_selected;
    let page = app.content.page.get();
    let end = app.content.end.get();
    assert!(
        page > 1 && end > page * 4,
        "one raw line must wrap into many rows"
    );
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.content.scroll, 1);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.content.scroll, 0);
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.content.scroll, page);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.content.scroll, 0);
    for (code, expected) in [('f', page), ('d', page + page / 2), ('u', page), ('b', 0)] {
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char(code), KeyModifiers::CONTROL),
                140,
                40
            )
            .is_none()
        );
        assert_eq!(app.content.scroll, expected);
    }
    key(&mut app, KeyCode::End);
    assert_eq!(app.content.scroll, end);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.content.scroll, end);
    key(&mut app, KeyCode::Home);
    assert_eq!(app.content.scroll, 0);
    assert_eq!(app.candidate_selected, selected);
    assert!(app.inventory.candidate_marks.is_empty());
    key(&mut app, KeyCode::BackTab);
    assert!(!app.content.focused, "BackTab returns to the visible queue");
    assert_eq!(app.content.scroll, 0);
    key(&mut app, KeyCode::Esc);
    assert!(!app.content.focused);
    assert!(discover_content::next(&mut app).is_none());
    assert!(app.content.text().starts_with("ordinary-wrapped"));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Esc);
    assert!(!app.content.focused);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.candidate_selected, selected + 1);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Enter);
    assert!(app.content.focused && app.inventory.details);
    key(&mut app, KeyCode::Char('j')); // A reading page scrolls, never selects a hidden row.
    assert_eq!(app.candidate_selected, selected);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.candidate_selected, selected + 1);
}

#[test]
fn content_focus_mouse_compact_text_modal_and_floor_guards() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let f = Fixture::new();
    fs::write(f.host.home.join(".a"), "ordinary-settings ".repeat(1200)).unwrap();
    let mut app = f.app();
    let read = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read)));
    render(&app, 140, 40);
    let click = |app: &mut App, content: bool| {
        let (x, y) = (0..40).flat_map(|y| (0..140).map(move |x| (x,y))).find(|(x,y)| matches!(app.hits.target(*x,*y), Some(super::input::Target::DiscoverFocus(focus)) if focus == content)).unwrap();
        app.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            140,
            40,
        );
    };
    click(&mut app, true);
    assert!(app.content.focused);
    render(&app, 140, 40);
    assert!(!(0..40).any(|y| (0..140).any(|x| matches!(
        app.hits.target(x, y),
        Some(super::input::Target::DiscoverFocus(false))
    ))));
    key(&mut app, KeyCode::Esc); // Full reading page has no hidden list hit target.
    assert!(!app.content.focused);
    key(&mut app, KeyCode::Enter);
    app.resize(48, 14);
    assert!(app.content.focused);
    let screen = render(&app, 48, 14);
    assert!(screen.contains("Selected content"));
    assert!(!screen.contains("Space mark"));
    app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), 48, 14);
    assert_eq!(app.content.scroll, app.content.end.get());
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), 48, 14);
    assert!(!app.content.focused);
    render(&app, 48, 14);
    assert!(
        super::workbench::actions(&app)
            .iter()
            .any(|action| matches!(
                action.target,
                super::input::Target::Action(super::shell::Action::ToggleMark)
            ))
    );
    key(&mut app, KeyCode::Char('/'));
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.inventory.candidates.query, "j");
    assert!(!app.content.focused);
    key(&mut app, KeyCode::Esc);
    app.inventory.candidates.query.clear();
    app.resize(140, 40);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.content.focused && !app.content.text().starts_with("ordinary-settings"));
    key(&mut app, KeyCode::Tab);
    assert!(!app.content.focused);
    key(&mut app, KeyCode::Esc);
    app.resize(140, 40);
    key(&mut app, KeyCode::Enter);
    app.resize(47, 13);
    assert!(!app.content.focused);
    assert!(discover_content::next(&mut app).is_none());
    app.resize(140, 40);
    key(&mut app, KeyCode::Enter);
    app.dry_run = true;
    app.resize(140, 40);
    assert!(!app.content.focused);
    assert!(discover_content::next(&mut app).is_none());
    super::tests::destination(&mut app, super::app::Tab::Git, 80, 24);
    key(&mut app, KeyCode::Tab);
    assert!(!app.content.focused && app.tab == Tab::Git);
}

#[test]
fn selected_content_is_passive_escaped_ephemeral_and_late_results_are_dropped() {
    let f = Fixture::new();
    let mut app = f.app();
    let read_a = discover_content::next(&mut app).unwrap();
    assert!(discover_content::next(&mut app).is_none());
    assert!(!app.is_busy() && app.activity.is_none());
    key(&mut app, KeyCode::Down);
    assert_eq!(app.candidate_selected, 1);
    app.complete(Ok(f.finish(read_a)));
    assert!(!app.content.text().contains("synthetic-preview-A"));
    let read_b = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read_b)));
    assert!(app.content.text().contains("synthetic-preview-B"));
    assert!(app.result.message.is_none() && app.result.receipt.is_none() && app.error.is_none());
    let screen = render(&app, 140, 40);
    assert!(screen.contains("synthetic-preview-B"));
    let content_row = screen
        .lines()
        .position(|l| l.contains("Selected content"))
        .unwrap();
    let details_row = screen
        .lines()
        .position(|l| l.contains("Details") && l.contains('─'))
        .unwrap();
    assert!(details_row > content_row + 10);
    key(&mut app, KeyCode::Up);
    let read_a = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read_a)));
    let screen = render(&app, 140, 40);
    assert!(screen.contains("\\u{1b}[31mescaped"));
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.content.text().contains("synthetic-preview-A"));
    assert!(discover_content::next(&mut app).is_none());
    key(&mut app, KeyCode::Esc);
    let read = discover_content::next(&mut app).unwrap();
    app.resize(47, 13);
    app.complete(Ok(f.finish(read)));
    assert!(!app.content.text().contains("synthetic-preview-A"));
    app.resize(140, 40);
    let read = discover_content::next(&mut app).unwrap();
    super::tests::destination(&mut app, super::app::Tab::Git, 80, 24);
    app.complete(Ok(f.finish(read)));
    assert!(!app.content.text().contains("synthetic-preview-A"));
}
#[test]
fn explicit_next_task_waits_for_the_same_owned_passive_worker() {
    let f = Fixture::new();
    let mut app = f.app();
    let read = discover_content::next(&mut app).unwrap();
    let mut worker = Some(super::events::Worker::start(read, f.host.clone(), None).unwrap());
    let mut queued = None;
    super::dispatch(Task::History, &f.host, &mut app, &mut worker, &mut queued).unwrap();
    assert!(app.is_busy() && worker.is_some());
    assert!(matches!(queued, Some(Task::History)));
    let output = worker.as_mut().unwrap().join().unwrap().unwrap();
    worker = None;
    app.complete(Ok(output));
    assert!(app.is_busy()); // Passive completion cannot consume the explicit task's state.
    super::launch(queued.take().unwrap(), &f.host, &mut app, &mut worker).unwrap();
    let output = worker.as_mut().unwrap().join().unwrap().unwrap();
    worker = None;
    app.complete(Ok(output));
    assert!(!app.is_busy() && worker.is_none());
}

#[test]
fn dry_run_does_not_preview_but_changed_content_is_withheld() {
    let f = Fixture::new();
    let mut app = f.app();
    app.dry_run = true;
    app.resize(140, 40);
    assert!(discover_content::next(&mut app).is_none());
    app.dry_run = false;
    app.resize(140, 40);
    let read = discover_content::next(&mut app).unwrap();
    fs::write(f.host.home.join(".a"), "ordinary replacement\n").unwrap();
    app.complete(Ok(f.finish(read)));
    assert!(!app.content.text().contains("ordinary replacement"));
    assert!(app.error.is_none());
}

#[test]
fn links_preview_their_target_content_and_name_the_followed_path() {
    let f = Fixture::new();
    let mut app = f.app();
    app.resize(140, 40);
    let read = discover_content::next(&mut app).unwrap();
    fs::write(f.host.home.join(".a"), "linked settings\n").unwrap();
    app.complete(Ok(f.finish(read)));
    let target = f.host.home.join(".a");
    let content = dort_core::discovery::selected_content_path(&f.host, None, &target).unwrap();
    assert_eq!(content.text(), "linked settings\n");
    assert_eq!(content.followed(), None);
    let link = f.host.home.join(".c-link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let followed = dort_core::discovery::selected_content_path(&f.host, None, &link).unwrap();
    assert_eq!(followed.text(), "linked settings\n");
    assert_eq!(followed.followed(), Some(target.as_path()));
}
#[test]
fn links_preview_even_though_they_cannot_be_adopted() {
    let f = Fixture::new();
    std::os::unix::fs::symlink(f.host.home.join(".a"), f.host.home.join(".link")).unwrap();
    let mut app = f.app();
    app.complete(Ok(f.finish(Task::Discover)));
    let index = app
        .discovery
        .as_ref()
        .unwrap()
        .report
        .candidates
        .iter()
        .position(|c| c.entry.path == f.host.home.join(".link"))
        .unwrap();
    assert!(
        !app.discovery.as_ref().unwrap().report.candidates[index].supported_for_adoption,
        "fixture link should not be adoptable"
    );
    app.candidate_selected = index;
    app.resize(140, 40);
    assert!(app.content.available(), "link selection has no preview");
    let read = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read)));
    assert_eq!(
        app.content.text(),
        "synthetic-preview-A\n\u{1b}[31mescaped\n"
    );
    assert_eq!(
        app.content.followed(),
        Some(f.host.home.join(".a").as_path())
    );
}

#[test]
fn managed_files_preview_without_opening_details_in_a_wide_split() {
    use super::actions::ManagedRow;
    let f = Fixture::new();
    let mut app = App::new(false);
    app.tab = Tab::Files;
    let mut data = super::actions::Data::default();
    data.managed.push(ManagedRow {
        outcome: None,
        pinned: None,
        id: "a".into(),
        mode: dort_core::model::FileMode::Link,
        source: Some("/synthetic/source".into()),
        target: f.host.home.join(".a"),
        state: "Linked",
        source_kind: "Regular file",
        target_kind: "Link",
        blockers: vec![],
    });
    app.data = Some(data);
    app.resize(140, 40);
    assert!(!app.inventory.details, "preview must not need details open");
    assert!(app.content.available(), "wide managed split has no preview");
    let read = discover_content::next(&mut app).unwrap();
    app.complete(Ok(f.finish(read)));
    assert_eq!(
        app.content.text(),
        "synthetic-preview-A\n\u{1b}[31mescaped\n"
    );
}

#[test]
fn already_managed_candidates_are_marked_and_cannot_be_adopted_again() {
    use super::actions::ManagedRow;
    use super::components as ui;
    let f = Fixture::new();
    let mut app = f.app();
    let target = f.host.home.join(".a");
    let mut data = super::actions::Data::default();
    data.managed.push(ManagedRow {
        outcome: None,
        pinned: None,
        id: "existing".into(),
        mode: dort_core::model::FileMode::Link,
        source: Some("/synthetic/source".into()),
        target: target.clone(),
        state: "Linked",
        source_kind: "Regular file",
        target_kind: "Link",
        blockers: vec![],
    });
    app.data = Some(data);
    let index = app
        .discovery
        .as_ref()
        .unwrap()
        .report
        .candidates
        .iter()
        .position(|c| c.entry.path == target)
        .unwrap();
    app.candidate_selected = index;
    assert_eq!(ui::state("Managed").fg, Some(HEADING));
    assert!(
        ui::state("Managed")
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
    let screen = render(&app, 140, 40);
    assert!(
        screen.contains("Managed") && screen.contains("existing"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    assert!(app.shell.overlay.is_none());
    assert!(app.status.contains("Already managed"), "{}", app.status);

    app.data.as_mut().unwrap().managed[0].mode = dort_core::model::FileMode::Template;
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    assert!(app.shell.overlay.is_none());
    assert!(app.status.contains("Files / Generated"), "{}", app.status);
    key(&mut app, KeyCode::Char(' '));
    assert!(!app.inventory.candidate_marks.contains(&target));
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    assert!(app.batch_editor.is_none());
}

#[test]
fn discover_page_is_not_cluttered_and_ineligible_marking_is_prominent() {
    let f = Fixture::new();
    let mut app = f.app();
    assert!(!app.page_actions().contains(&Action::Inspect));
    assert!(!app.page_actions().contains(&Action::Adopt));
    // A single eligible selection needs no redundant inspection activation.
    key(&mut app, KeyCode::Char('a'));
    assert!(matches!(app.shell.overlay, Some(Overlay::Form(_))));
    key(&mut app, KeyCode::Esc);
    std::os::unix::fs::symlink(f.host.home.join(".a"), f.host.home.join(".c-link")).unwrap();
    app.complete(Ok(f.finish(Task::Discover)));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char(' '));
    assert!(app.inventory.candidate_marks.is_empty());
    assert!(render(&app, 140, 40).contains("Cannot mark"));
}
#[test]
fn discovery_marks_truncated_names_and_shows_the_full_name_in_details() {
    let f = Fixture::new();
    let name = ".000-very-long-local-editor-configuration.conf";
    fs::write(f.host.home.join(name), "ordinary").unwrap();
    let mut app = f.app();
    app.resize(48, 14);
    let list = render(&app, 48, 14);
    let row = list.lines().find(|line| line.contains(".000-")).unwrap();
    assert!(row.contains("...") && row.contains("Eligible"), "{list}");
    let task = app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 48, 14);
    f.run(&mut app, task);
    app.resize(80, 40);
    let details = render(&app, 80, 40);
    assert!(
        details.lines().collect::<String>().contains(name),
        "{details}"
    );
}

#[test]
fn files_viewport_stays_put_on_up_and_mouse_uses_actual_rendered_offset() {
    let f = Fixture::new();
    for i in 0..55 {
        fs::write(f.host.home.join(format!(".row-{i:02}")), "ordinary").unwrap();
    }
    let mut app = f.app();
    let mut terminal = Terminal::new(TestBackend::new(140, 24)).unwrap();
    for _ in 0..30 {
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 140, 24);
        terminal
            .draw(|frame| super::views::draw(frame, &app))
            .unwrap();
    }
    let before = app.inventory.viewport(FilesPage::Discover).first();
    assert!(before > 0);
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), 140, 24);
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    assert_eq!(before, app.inventory.viewport(FilesPage::Discover).first());
    let old = app.candidate_selected;
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), 140, 24);
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    assert_eq!(app.candidate_selected, old + 1);
    let (x, y) = (0..24).flat_map(|y| (0..60).map(move |x| (x, y))).find(|(x, y)| {
        matches!(app.hits.target(*x, *y), Some(super::input::Target::Row(index)) if index == before)
    }).unwrap();
    app.mouse(
        ratatui::crossterm::event::MouseEvent {
            kind: ratatui::crossterm::event::MouseEventKind::Down(
                ratatui::crossterm::event::MouseButton::Left,
            ),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        140,
        24,
    );
    assert_eq!(app.candidate_selected, before);
    // Filtering and resize clamp retained offsets, rather than leaving blank rows.
    app.inventory.candidates.query = ".row-01".into();
    app.candidate_selected = app
        .discovery
        .as_ref()
        .unwrap()
        .report
        .candidates
        .iter()
        .position(|c| c.entry.path.ends_with(".row-01"))
        .unwrap();
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    assert_eq!(app.inventory.viewport(FilesPage::Discover).first(), 0);
}
