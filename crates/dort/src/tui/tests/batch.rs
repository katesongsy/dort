use super::{
    actions::{self, Output, Pending, Task},
    app::{App, Tab},
    tests::render,
};
use dort_core::{
    context::HostContext,
    journal,
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
    state::WriterLock,
};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::{fs, path::PathBuf};
struct Fixture {
    _temp: tempfile::TempDir,
    host: HostContext,
    repo: PathBuf,
}
impl Fixture {
    fn new(managed: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let mut manifest = "schema=1\n".to_owned();
        fs::create_dir_all(host.home.join(".config/editor")).unwrap();
        for name in ["only-a", "only-b", "only-c"] {
            let path = host.home.join(".config/editor").join(name);
            fs::write(path, "ordinary harmless settings\n").unwrap();
            if managed {
                fs::write(repo.join(name), "ordinary source settings\n").unwrap();
                manifest += &format!(
                    "[[files]]\nid='{name}'\nsource='{name}'\ntarget='~/.config/editor/{name}'\nmode='link'\n"
                );
            }
        }
        fs::write(repo.join("dort.toml"), manifest).unwrap();
        let lock = WriterLock::acquire(&host).unwrap();
        RepositoryRegistry::register(&host, &lock, &repo).unwrap();
        Self {
            _temp: temp,
            host,
            repo,
        }
    }
    fn app(&self, dry: bool) -> App {
        let mut app = App::new(dry);
        app.repository = Some(self.repo.clone());
        app.complete(Ok(Output::Data(
            actions::load(&self.host, Some(&self.repo)).unwrap(),
        )));
        app.tab = Tab::Files;
        app
    }
    fn run(&self, app: &mut App, task: Task) -> Option<Task> {
        app.start(matches!(task, Task::Execute(_)));
        let out = super::tests::perform(app, task, &self.host, Some(self.repo.clone()))
            .map_err(|e| actions::diagnostic(&e));
        app.complete(out)
    }
}
const SIZE: (u16, u16) = (48, 14);
fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), SIZE.0, SIZE.1)
}
fn text(app: &mut App, s: &str) {
    super::tests::focus_form(app);
    for c in s.chars() {
        assert!(key(app, KeyCode::Char(c)).is_none());
    }
}
fn clear(app: &mut App) {
    super::tests::focus_form(app);
    assert!(
        app.key(
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            SIZE.0,
            SIZE.1
        )
        .is_none()
    );
}
fn select(app: &mut App, name: &str) {
    for _ in 0..20 {
        key(app, KeyCode::Up);
    }
    for _ in 0..30 {
        if app.inventory.group.is_none() {
            let matches = if app.discovering() {
                app.discovery
                    .as_ref()
                    .and_then(|d| d.report.candidates.get(app.candidate_selected))
                    .is_some_and(|c| c.entry.path.file_name().is_some_and(|p| p == name))
            } else {
                app.data
                    .as_ref()
                    .and_then(|d| d.files.get(app.selected))
                    .is_some_and(|r| r.0 == name)
            };
            if matches {
                return;
            }
        }
        key(app, KeyCode::Char('l')); // New folders start closed; traverse explicitly.
        key(app, KeyCode::Down);
    }
    panic!("file not keyboard reachable: {name}");
}
fn click(app: &mut App, label: &str, offset: u16) -> Option<Task> {
    if label == "Edit item" {
        return super::tests::more_target(app, |t| matches!(t, super::input::Target::BatchEdit));
    }
    let screen = render(app, SIZE.0, SIZE.1);
    if matches!(label, "Done" | "Review all") {
        let (x, y) = super::tests::target_position(app, SIZE.0, SIZE.1, |t| {
            matches!(t, super::input::Target::BatchControl(_, true))
        });
        return app.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            SIZE.0,
            SIZE.1,
        );
    }
    let (x, y) = screen
        .lines()
        .enumerate()
        .find_map(|(y, row)| {
            row.find(label)
                .map(|x| (row[..x].chars().count() as u16 + offset, y as u16))
        })
        .expect("visible mouse target");
    app.mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        SIZE.0,
        SIZE.1,
    )
}
fn approve(app: &mut App) -> Task {
    super::tests::approve_ready(app, SIZE.0, SIZE.1).expect("one explicit combined approval")
}
#[test]
fn separate_item_form_retains_edits_and_only_returns_to_combined_review() {
    let f = Fixture::new(false);
    let mut app = f.app(false);
    let paths = [
        f.host.home.join(".config/editor/only-a"),
        f.host.home.join(".config/editor/only-b"),
    ]
    .into_iter()
    .collect();
    app.batch_editor = Some(super::batch_ui::Editor::new(&paths, &f.host.home));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.batch_editor.as_ref().unwrap().item, 1);
    key(&mut app, KeyCode::Char('e'));
    assert!(app.batch_editor.as_ref().unwrap().item_form);
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let screen = render(&app, w, h);
        assert!(screen.contains("Edit item"));
        assert!(!screen.contains("Review all") && screen.contains("Dort / Files /"));
        assert!(!screen.contains("Adopt all") && !screen.contains("Content ·"));
    }
    super::tests::focus_form(&mut app);
    key(&mut app, KeyCode::Tab); // TARGET -> ID, fields only.
    clear(&mut app);
    text(&mut app, "edited-item"); // e is literal text inside the form.
    key(&mut app, KeyCode::Tab);
    clear(&mut app);
    text(&mut app, "files/edited-item");
    assert!(key(&mut app, KeyCode::Enter).is_none()); // Done from any field: list only.
    let editor = app.batch_editor.as_ref().unwrap();
    assert!(!editor.item_form && editor.open);
    assert_eq!(editor.drafts[1].id, "edited-item");
    assert!(app.preview.is_none());
    key(&mut app, KeyCode::Char('k'));
    key(&mut app, KeyCode::Char('e'));
    super::tests::focus_form(&mut app);
    key(&mut app, KeyCode::Tab);
    clear(&mut app);
    text(&mut app, "retained-on-escape");
    key(&mut app, KeyCode::Esc); // Stop editing.
    key(&mut app, KeyCode::Esc);
    assert_eq!(
        app.batch_editor.as_ref().unwrap().drafts[0].id,
        "retained-on-escape"
    );
    let task = key(&mut app, KeyCode::Enter).expect("default combined review remains quick");
    let Task::Batch(dort_core::batch::Request::Adopt(mappings)) = task else {
        panic!("combined adoption only")
    };
    assert_eq!(mappings.len(), 2);
    assert_eq!(mappings[0].id, "retained-on-escape");
    assert_eq!(mappings[1].id, "edited-item");
    assert!(journal::diagnose(&f.host).unwrap().is_empty());
}

#[test]
fn item_form_mouse_done_never_reviews_an_individual_item() {
    let f = Fixture::new(false);
    let mut app = f.app(false);
    let paths = [
        f.host.home.join(".config/editor/only-a"),
        f.host.home.join(".config/editor/only-b"),
    ]
    .into_iter()
    .collect();
    app.batch_editor = Some(super::batch_ui::Editor::new(&paths, &f.host.home));
    key(&mut app, KeyCode::Down);
    assert!(click(&mut app, "Edit item", 1).is_none());
    assert_eq!(app.batch_editor.as_ref().unwrap().item, 1);
    assert!(app.batch_editor.as_ref().unwrap().item_form);
    render(&app, 140, 40);
    let (x, y) = (0..40)
        .flat_map(|y| (0..140).map(move |x| (x, y)))
        .find(|(x, y)| {
            matches!(
                app.hits.target(*x, *y),
                Some(super::input::Target::BatchControl(index, false)) if index == super::shell::AdoptionDraft::FIELDS + 1
            )
        })
        .unwrap();
    assert!(
        app.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE
            },
            140,
            40
        )
        .is_none()
    );
    clear(&mut app);
    text(&mut app, "mouse-edited");
    assert!(
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), 47, 13)
            .is_none()
    );
    assert!(app.batch_editor.as_ref().unwrap().item_form);
    assert!(app.preview.is_none());
    assert!(click(&mut app, "Done", 1).is_none());
    assert_eq!(
        app.batch_editor.as_ref().unwrap().drafts[1].id,
        "mouse-edited"
    );
    assert_eq!(app.batch_editor.as_ref().unwrap().item, 1);
    assert!(!app.batch_editor.as_ref().unwrap().item_form);
    assert!(app.preview.is_none());
    let task = click(&mut app, "Review all", 1).unwrap();
    assert!(
        matches!(task, Task::Batch(dort_core::batch::Request::Adopt(items)) if items.len() == 2)
    );
}

#[test]
fn tree_folds_marks_hidden_items_and_batch_editor_retains_real_fields_at_floor() {
    let f = Fixture::new(false);
    let mut app = f.app(false);
    let task = key(&mut app, KeyCode::Char('2')).unwrap();
    f.run(&mut app, task);
    select(&mut app, "only-a");
    assert!(key(&mut app, KeyCode::Char(' ')).is_none());
    select(&mut app, "only-b");
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(app.inventory.candidate_marks.len(), 2);
    key(&mut app, KeyCode::Left);
    assert!(app.inventory.group.is_some());
    assert!(render(&app, 48, 14).contains("2 marked (2 hidden)"));
    key(&mut app, KeyCode::Char('l'));
    select(&mut app, "only-a");
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "only-a");
    key(&mut app, KeyCode::Enter);
    assert!(render(&app, 48, 14).contains("2 marked (1 hidden)"));
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    let screen = render(&app, 48, 14);
    assert!(
        screen.contains("TARGET")
            && screen.contains("SOURCE")
            && super::tests::has_action(&app, "Review all")
    );
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        super::files::FORMATTED_ROWS.with(|rows| rows.set(0));
        let covered = render(&app, w, h);
        assert!(covered.contains("All editable defaults"));
        assert!(!covered.contains("Content ·") && !covered.contains("Details ·"));
        assert_eq!(
            super::files::FORMATTED_ROWS.with(|rows| rows.get()),
            0,
            "Discover must not render behind the batch editor"
        );
    }
    // Enter reviews all defaults from the list; no footer traversal is needed.
    assert_eq!(
        app.batch_editor.as_ref().unwrap().focused,
        2 * super::shell::AdoptionDraft::FIELDS
    );
    key(&mut app, KeyCode::Char('e')); // Local item page.
    super::tests::focus_form(&mut app);
    key(&mut app, KeyCode::Tab); // First ID.
    clear(&mut app);
    text(&mut app, "custom-a");
    key(&mut app, KeyCode::Tab);
    clear(&mut app);
    text(&mut app, "files/custom-a");
    // Done retains one edited draft; no per-file acceptance is required.
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Tab); // Next list row.
    assert_eq!(app.batch_editor.as_ref().unwrap().item, 1);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.batch_editor.as_ref().unwrap().drafts[0].id, "custom-a");
    let task = click(&mut app, "Review all", 0).expect("explicit real combined review button");
    f.run(&mut app, task);
    let Pending::Batch(p) = &app.preview.as_ref().unwrap().pending else {
        panic!("combined plan expected")
    };
    assert_eq!(p.items.len(), 2);
    assert!(!p.has_blockers());
    assert!(p.items.iter().any(|p| p.files[0].id == "custom-a"));
    assert!(journal::diagnose(&f.host).unwrap().is_empty());
    key(&mut app, KeyCode::Down);
    assert_eq!(app.preview.as_ref().unwrap().pending.review_len(), Some(2));
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    assert_eq!(app.data.as_ref().unwrap().history.len(), 1);
    assert_eq!(app.data.as_ref().unwrap().files.len(), 2);
    let discovery = &app.discovery.as_ref().unwrap().report;
    for path in ["only-a", "only-b"] {
        let entry = discovery
            .candidates
            .iter()
            .find(|row| row.entry.path.ends_with(path))
            .unwrap();
        assert!(!entry.supported_for_adoption);
        assert_eq!(entry.entry.kind, dort_core::observation::Kind::Symlink);
    }
    assert!(app.status.contains("Discover refreshed"));
    assert!(!app.batch_editor.as_ref().unwrap().open);
    assert!(app.discovering() && app.tab == Tab::Files && app.result.visible);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Saving change plan"), "{screen}");
    assert!(app.result.receipt.is_some());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(!app.result.visible);
    assert!(app.inventory.candidate_marks.is_empty());
    assert!(f.host.home.join(".config/editor/only-a").is_symlink());
    assert!(f.host.home.join(".config/editor/only-b").is_symlink());
    assert!(!f.host.home.join(".config/editor/only-c").is_symlink());
    assert_eq!(journal::diagnose(&f.host).unwrap().len(), 1);
    assert!(f.repo.join("files/custom-a").is_file());
    assert_eq!(
        f.host
            .home
            .join(".config/editor/only-b")
            .canonicalize()
            .unwrap(),
        f.repo.join("files/.config/editor/only-b")
    );
}
#[test]
fn same_named_files_adopt_into_preserved_subtrees_without_moving_existing_mappings() {
    let f = Fixture::new(true);
    for directory in ["alpha", "beta"] {
        let path = f.host.home.join(".config/editor").join(directory);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("init.lua"), "ordinary nested settings\n").unwrap();
    }
    let mut app = f.app(false);
    let task = key(&mut app, KeyCode::Char('2')).unwrap();
    f.run(&mut app, task);
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "init.lua");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char(' ')); // Closed .config group marks both matches.
    assert_eq!(app.inventory.candidate_marks.len(), 2);
    key(&mut app, KeyCode::Char('a'));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    f.run(&mut app, task);
    assert!(!app.preview.as_ref().unwrap().pending.blocked());
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    assert!(app.error.is_none(), "{:?}", app.error);
    for directory in ["alpha", "beta"] {
        let relative = PathBuf::from(".config/editor")
            .join(directory)
            .join("init.lua");
        assert_eq!(
            f.host.home.join(&relative).canonicalize().unwrap(),
            f.repo.join("files").join(&relative)
        );
        assert_eq!(
            fs::read_to_string(f.repo.join("files").join(&relative)).unwrap(),
            "ordinary nested settings\n"
        );
    }
    let manifest =
        dort_core::Manifest::parse(&fs::read_to_string(f.repo.join("dort.toml")).unwrap()).unwrap();
    assert_eq!(manifest.files.len(), 5);
    assert!(
        manifest.files.iter().any(
            |m| m.id == "only-a" && m.source.as_deref() == Some(std::path::Path::new("only-a"))
        )
    );
    assert!(f.repo.join("only-a").is_file());
}

#[test]
fn unmanage_with_opposite_choices_guides_users_to_separate_reviews() {
    let f = Fixture::new(true);
    fs::remove_file(f.repo.join("only-a")).unwrap();
    let target = f.host.home.join(".config/editor/only-b");
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(f.host.home.join("unmanaged"), &target).unwrap();
    let mut app = f.app(false);
    for id in ["only-a", "only-b"] {
        select(&mut app, id);
        key(&mut app, KeyCode::Char(' '));
    }
    let task = key(&mut app, KeyCode::Char('u')).unwrap();
    f.run(&mut app, task);
    let screen = render(&app, 110, 26);
    assert!(screen.contains("Review each file separately. Press Esc, then x to clear the marks."));
    assert!(app.preview.as_ref().unwrap().pending.blocked());
    assert!(!super::tests::has_action(&app, "Keep local copy"));
    assert!(!super::tests::has_action(&app, "Use source copy"));

    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('x'));
    for (id, offered, unavailable) in [
        ("only-a", "Keep local copy", "Use source copy"),
        ("only-b", "Use source copy", "Keep local copy"),
    ] {
        select(&mut app, id);
        let task = key(&mut app, KeyCode::Char('u')).unwrap();
        f.run(&mut app, task);
        assert!(super::tests::has_action(&app, offered));
        assert!(!super::tests::has_action(&app, unavailable));
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn selected_apply_keep_delete_use_one_review_bound_to_every_selected_id() {
    for operation in ['u', 'd'] {
        let f = Fixture::new(true);
        let mut app = f.app(false);
        select(&mut app, "only-a");
        key(&mut app, KeyCode::Char(' '));
        select(&mut app, "only-b");
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Char('/'));
        text(&mut app, "only-a");
        key(&mut app, KeyCode::Enter);
        let task = key(&mut app, KeyCode::Char('a')).unwrap();
        f.run(&mut app, task);
        assert_eq!(app.preview.as_ref().unwrap().pending.review_len(), Some(2));
        let task = approve(&mut app);
        assert!(f.run(&mut app, task).is_none());
        assert!(!f.host.home.join(".config/editor/only-c").is_symlink());
        key(&mut app, KeyCode::Esc);
        let task = key(&mut app, KeyCode::Char(operation)).unwrap();
        f.run(&mut app, task);
        let report = app.preview.as_ref().unwrap().pending.report().unwrap();
        assert!(report.contains("Remove repository file:"), "{report}");
        assert!(
            report.contains(if operation == 'u' {
                "Restore local copy:"
            } else {
                "Delete local destination:"
            }),
            "{report}"
        );
        assert!(!report.contains("RemoveSource {"), "{report}");
        if operation == 'd' {
            let screen = render(&app, 140, 40);
            assert!(screen.contains("only-a") && screen.contains("only-b"));
            key(&mut app, KeyCode::F(1));
            assert!(key(&mut app, KeyCode::Enter).is_none());
            assert!(!render(&app, 140, 40).contains("only-a"));
            app.resize(47, 14);
            app.resize(48, 14);
            key(&mut app, KeyCode::Esc);
            assert!(app.preview.is_some());
        }
        let task = approve(&mut app);
        assert!(f.run(&mut app, task).is_none());
        assert!(app.inventory.managed_marks.is_empty());
        for id in ["only-a", "only-b"] {
            let path = f.host.home.join(".config/editor").join(id);
            if operation == 'u' {
                assert!(!path.is_symlink());
                assert!(path.is_file());
            } else {
                assert!(!path.exists());
            }
            assert!(!f.repo.join(id).exists());
        }
        let history = journal::diagnose(&f.host).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history.iter().all(|d| d.journal_schema == Some(4)));
        let manifest =
            dort_core::Manifest::parse(&fs::read_to_string(f.repo.join("dort.toml")).unwrap())
                .unwrap();
        assert_eq!(manifest.files.len(), 1);
        assert_eq!(manifest.files[0].id, "only-c");
        super::tests::destination(&mut app, super::app::Tab::Recovery, 80, 24);
        key(&mut app, KeyCode::Char('1'));
        f.run(&mut app, Task::History);
        key(&mut app, KeyCode::Home);
        let list = super::tests::render(&app, 80, 24);
        assert!(
            list.contains("OUTCOME")
                && list.matches("Succeeded").count() == 2
                && !list.contains("UNDO"),
            "{list}"
        );
        assert!(app.page_actions().contains(&super::shell::Action::Rollback));
    }
}
#[test]
fn managed_apply_without_marks_reviews_only_the_selected_mapping() {
    let f = Fixture::new(true);
    let mut app = f.app(false);
    app.tab = Tab::Overview;
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    assert!(matches!(
        task,
        Task::Files(dort_core::planner::Request::Apply)
    ));
    app.tab = Tab::Files;
    select(&mut app, "only-b");
    assert!(app.inventory.managed_marks.is_empty());
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(dort_core::batch::Request::Apply(ids))
            if ids == &["only-b".to_owned()]
    ));
    f.run(&mut app, task);
    let preview = app.preview.as_ref().unwrap();
    assert_eq!(preview.pending.review_len(), Some(1));
    assert!(preview.text.contains("only-b"), "{}", preview.text);
    assert!(!preview.text.contains("only-a"), "{}", preview.text);
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    let home = f.host.home.join(".config/editor");
    assert!(home.join("only-b").is_symlink());
    assert!(home.join("only-a").is_file() && !home.join("only-a").is_symlink());
    assert!(home.join("only-c").is_file() && !home.join("only-c").is_symlink());
}
#[test]
fn shared_keep_uses_hidden_marks_when_present_and_selected_when_empty() {
    let f = Fixture::new(true);
    let mut app = f.app(false);
    app.tab = Tab::Overview;
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    assert!(matches!(
        task,
        Task::Files(dort_core::planner::Request::Apply)
    ));
    app.tab = Tab::Files;
    f.run(&mut app, task);
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    key(&mut app, KeyCode::Esc);
    select(&mut app, "only-a");
    key(&mut app, KeyCode::Char(' '));
    select(&mut app, "only-c");
    key(&mut app, KeyCode::Char(' '));
    select(&mut app, "only-a");
    key(&mut app, KeyCode::Char('/'));
    text(&mut app, "only-a");
    key(&mut app, KeyCode::Enter);
    let task = key(&mut app, KeyCode::Char('u')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(dort_core::batch::Request::Keep(ids, _))
            if ids.len() == 2
                && ids.contains(&"only-a".to_owned())
                && ids.contains(&"only-c".to_owned())
                && !ids.contains(&"only-b".to_owned())
    ));
    f.run(&mut app, task);
    assert!(app.error.is_none());
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    assert!(app.inventory.managed_marks.is_empty());
    key(&mut app, KeyCode::Esc);
    for id in ["only-a", "only-c"] {
        let target = f.host.home.join(".config/editor").join(id);
        assert!(target.is_file() && !target.is_symlink());
        assert_eq!(
            fs::read_to_string(target).unwrap(),
            "ordinary source settings\n"
        );
        assert!(!f.repo.join(id).exists());
    }
    assert!(f.host.home.join(".config/editor/only-b").is_symlink());
    assert!(f.repo.join("only-b").is_file());

    select(&mut app, "only-b");
    key(&mut app, KeyCode::Delete);
    key(&mut app, KeyCode::Char(' '));
    let task = key(&mut app, KeyCode::Char('u')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(dort_core::batch::Request::Keep(ids, _))
            if ids == &["only-b".to_owned()]
    ));
    f.run(&mut app, task);
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    assert!(app.inventory.managed_marks.is_empty());

    let f = Fixture::new(true);
    let mut app = f.app(false);
    app.tab = Tab::Overview;
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    f.run(&mut app, task);
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    app.tab = Tab::Files;
    key(&mut app, KeyCode::Esc);
    select(&mut app, "only-a");
    assert!(app.inventory.managed_marks.is_empty());
    let task = key(&mut app, KeyCode::Char('u')).unwrap();
    assert!(matches!(
        &task,
        Task::Files(dort_core::planner::Request::Unmanage {
            id,
            mode: dort_core::planner::UnmanageMode::Keep,
            drift: dort_core::planner::DriftPolicy::Refuse,
        }) if id == "only-a"
    ));
    f.run(&mut app, task);
    let task = approve(&mut app);
    assert!(f.run(&mut app, task).is_none());
    let target = f.host.home.join(".config/editor/only-a");
    assert!(target.is_file() && !target.is_symlink());
    assert!(!f.repo.join("only-a").exists());
    assert!(f.host.home.join(".config/editor/only-b").is_symlink());
    assert!(f.repo.join("only-b").is_file());
}
#[test]
fn unavailable_inventory_preserves_marks_until_a_healthy_full_refresh() {
    let f = Fixture::new(true);
    let mut app = f.app(false);
    app.inventory.managed_marks = ["only-a".to_owned(), "only-b".to_owned()].into();
    app.inventory.managed.query = "only-a".into();
    let manifest = fs::read_to_string(f.repo.join("dort.toml")).unwrap();
    f.run(&mut app, Task::Refresh);
    assert_eq!(app.inventory.managed_marks.len(), 2);
    fs::write(f.repo.join("dort.toml"), "schema=\"invalid\"\n").unwrap();
    f.run(&mut app, Task::Refresh);
    assert!(app.data.as_ref().unwrap().files_error.is_some());
    assert_eq!(app.inventory.managed_marks.len(), 2);
    fs::write(f.repo.join("dort.toml"), manifest).unwrap();
    f.run(&mut app, Task::Refresh);
    assert_eq!(app.inventory.managed_marks.len(), 2);
    fs::write(f.repo.join("dort.toml"), "schema=1\n").unwrap();
    f.run(&mut app, Task::Refresh);
    assert!(app.data.as_ref().unwrap().files_error.is_none());
    assert!(app.inventory.managed_marks.is_empty());
}
#[test]
fn mouse_tree_controls_use_rendered_geometry_and_never_open_previews_or_approve() {
    let f = Fixture::new(false);
    let mut app = f.app(false);
    let task = key(&mut app, KeyCode::Char('2')).unwrap();
    f.run(&mut app, task);
    select(&mut app, "only-a");
    assert!(click(&mut app, "[ ]", 1).is_none());
    assert_eq!(app.inventory.candidate_marks.len(), 1);
    key(&mut app, KeyCode::Left);
    assert!(render(&app, 48, 14).contains("[>]"));
    assert!(click(&mut app, "[>]", 1).is_none());
    select(&mut app, "only-b");
    assert!(click(&mut app, "[ ] only-b", 1).is_none());
    assert_eq!(app.inventory.candidate_marks.len(), 2);
    assert!(app.preview.is_none());
    assert!(journal::diagnose(&f.host).unwrap().is_empty());
    // Group toggling explicitly marks matching regular descendants, including folded rows.
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(app.inventory.candidate_marks.len(), 3);
    key(&mut app, KeyCode::Char(' '));
    assert!(app.inventory.candidate_marks.is_empty());
}
#[test]
fn blocked_item_never_silently_skips_and_dry_run_cannot_approve_batch() {
    let f = Fixture::new(true);
    let mut app = f.app(false);
    select(&mut app, "only-a");
    key(&mut app, KeyCode::Char(' '));
    select(&mut app, "only-b");
    key(&mut app, KeyCode::Char(' '));
    fs::remove_file(f.host.home.join(".config/editor/only-b")).unwrap();
    std::os::unix::fs::symlink("/foreign", f.host.home.join(".config/editor/only-b")).unwrap();
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    f.run(&mut app, task);
    assert!(app.preview.as_ref().unwrap().pending.blocked());
    assert_eq!(app.preview.as_ref().unwrap().pending.review_len(), Some(2));
    for size in [(48, 14), (140, 24)] {
        assert!(!render(&app, size.0, size.1).contains("y Confirm"));
    }
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    assert!(journal::diagnose(&f.host).unwrap().is_empty());
    let mut dry = f.app(true);
    select(&mut dry, "only-a");
    key(&mut dry, KeyCode::Char(' '));
    let task = key(&mut dry, KeyCode::Char('a')).unwrap();
    f.run(&mut dry, task);
    assert!(!dry.preview.as_ref().unwrap().pending.blocked());
    for size in [(48, 14), (140, 24)] {
        assert!(!render(&dry, size.0, size.1).contains("y Confirm"));
    }
    key(&mut dry, KeyCode::Enter);
    text(&mut dry, "yes");
    assert!(key(&mut dry, KeyCode::Enter).is_none());
    assert!(journal::diagnose(&f.host).unwrap().is_empty());
}
