use super::{
    actions::Task,
    app::Tab,
    input::Target,
    shell::Action,
    tests::render,
    tools_tests::{app, check, key, run, settings},
};
use crate::services::declared_tools_tests::Fixture;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[test]
fn footer_preserves_context_relevance_then_more_back_help_at_every_size() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    render(&app, 48, 14);
    let (root, _) = super::workbench::strip_actions(&app, 48);
    assert!(
        root.iter().any(|a| a.key == "c"),
        "Check stays visible beside Details"
    );
    assert!(
        !root.iter().any(|a| a.key == "Esc"),
        "A root list has no inert Back action"
    );
    check(&f, &mut app);
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        render(&app, width, height);
        let (shown, hidden) = super::workbench::strip_actions(&app, width);
        let keys: Vec<_> = shown.iter().map(|a| a.key).collect();
        assert_eq!(keys.last(), Some(&"F1"));
        if let Some(back) = keys.iter().position(|k| *k == "Esc") {
            assert_eq!(back + 1, keys.len() - 1);
            if let Some(more) = keys.iter().position(|k| *k == "F2") {
                assert!(more < back);
            }
        }
        let ordered: Vec<_> = shown
            .iter()
            .map(|a| a.key)
            .chain(hidden.iter().map(|a| a.key))
            .filter(|k| ["Enter", "i", "c", "e", "a", "d"].contains(k))
            .collect();
        assert_eq!(ordered, ["Enter", "i", "c", "e", "a", "d"]);
        assert_eq!(shown[0].key, "Enter");
        assert!(shown.len() <= 8);
        let hidden_labels: Vec<_> = hidden.iter().map(|a| a.label).collect();
        if !hidden.is_empty() {
            app.key(
                ratatui::crossterm::event::KeyEvent::new(
                    KeyCode::F(2),
                    ratatui::crossterm::event::KeyModifiers::NONE,
                ),
                width,
                height,
            );
            let menu = app.more.as_ref().expect("Same partition opens More");
            for label in hidden_labels {
                assert!(menu.items.iter().any(|item| item.action.label == label));
            }
            key(&mut app, KeyCode::Esc);
        }
    }
    assert_eq!(f.calls(), "Q");
}
#[test]
fn more_can_prepare_check_review_but_never_consumes_approval() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    check(&f, &mut app);
    render(&app, 48, 14);
    app.key(
        ratatui::crossterm::event::KeyEvent::new(
            KeyCode::F(2),
            ratatui::crossterm::event::KeyModifiers::NONE,
        ),
        48,
        14,
    );
    let menu = app.more.as_mut().unwrap();
    menu.selected = menu
        .items
        .iter()
        .position(|item| item.action.label == "Check installed")
        .unwrap();
    let task = key(&mut app, KeyCode::Enter).unwrap();
    assert!(matches!(task, Task::ToolsCheckPrepare(_)));
    // Use explicit fixture detection when this newly selected task is prepared.
    let Task::ToolsCheckPrepare(mut inputs) = task else {
        unreachable!()
    };
    inputs.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::ToolsCheckPrepare(inputs));
    assert_eq!(f.calls(), "Q");
    assert!(app.tools_view.declared.check_preview.is_some());
    let review = render(&app, 48, 14);
    assert!(review.lines().last().unwrap().contains("End Read"));
    assert!(
        app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), 48, 14)
            .is_none()
    );
    render(&app, 48, 14);
    let (shown, hidden) = super::workbench::strip_actions(&app, 48);
    assert!(shown.iter().any(|a| a.key == "y"));
    assert!(
        !hidden
            .iter()
            .any(|a| matches!(a.target, Target::Action(Action::ToolsCheck)))
    );
    key(&mut app, KeyCode::F(1));
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared.check_preview.is_some() && f.calls() == "Q");
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared.check_preview.is_none());
}
#[test]
fn back_returns_to_the_actual_tool_parent_with_retained_drafts() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    settings(&f, &mut app);
    app.tools_view.settings.brew_program = "retained setting".into();
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared_details);
    let task = key(&mut app, KeyCode::Char('s')).unwrap();
    run(&f, &mut app, task);
    assert_eq!(app.tools_view.settings.brew_program, "retained setting");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('e'));
    app.tools_view.declaration.fields[1] = "retained-profile".into();
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared_details);
    key(&mut app, KeyCode::Char('e'));
    assert_eq!(app.tools_view.declaration.fields[1], "retained-profile");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.landing() && !app.tools_view.declared_details);
    assert!(f.calls().is_empty());
}
#[test]
fn tools_collections_share_numbered_tabs_clicks_and_guarded_keyboard_navigation() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let f = Fixture::new();
        let mut app = app(&f, false);
        let text = render(&app, width, height);
        for label in ["1 Declared", "2 Installed", "3 History", "4 Settings"] {
            assert!(text.contains(label));
        }
        assert!(super::workbench::actions(&app).iter().all(|action| {
            !matches!(
                action.target,
                Target::Action(Action::ToolsInstalled | Action::ToolAttempts)
            )
        }));
        let position = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .find(|(x, y)| {
                matches!(
                    app.hits.target(*x, *y),
                    Some(Target::LocalDestination(6, 1))
                )
            })
            .expect("shared clickable Installed tab");
        let task = app
            .mouse(
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: position.0,
                    row: position.1,
                    modifiers: KeyModifiers::NONE,
                },
                width,
                height,
            )
            .unwrap();
        let Task::ToolsInstalledPrepare(mut inputs) = task else {
            panic!("process-free inspection preparation")
        };
        inputs.search_dirs = vec![f.bin.clone()];
        run(&f, &mut app, Task::ToolsInstalledPrepare(inputs));
        assert!(
            !super::navigation::local_available(&app),
            "review retains its Back path"
        );
        assert!(key(&mut app, KeyCode::Char('3')).is_none());
        assert!(app.tools_view.installed.preview.is_some());
        key(&mut app, KeyCode::Esc);
        assert!(super::navigation::local_available(&app));
        key(&mut app, KeyCode::Char('/'));
        assert!(key(&mut app, KeyCode::Char('3')).is_none());
        assert_eq!(app.tools_view.installed.filter, "3");
        assert!(app.tools_view.installed_open);
        key(&mut app, KeyCode::Esc);
        let history = key(&mut app, KeyCode::Char('3')).unwrap();
        assert!(matches!(history, Task::ToolAttempts(None)));
        run(&f, &mut app, history);
        assert!(super::navigation::local_available(&app));
        assert!(render(&app, width, height).contains("3 History"));
        if let Some(task) = key(&mut app, KeyCode::Char('1')) {
            run(&f, &mut app, task);
        }
        assert!(app.tools_view.at_root());
        key(&mut app, KeyCode::Char('a'));
        assert!(!super::navigation::local_available(&app));
        key(&mut app, KeyCode::Char('2'));
        assert_eq!(app.tools_view.declaration.fields[0], "2");
        key(&mut app, KeyCode::Esc);
        for letter in ['v', 'H'] {
            assert!(key(&mut app, KeyCode::Char(letter)).is_none());
            assert!(app.tab == Tab::Tools && app.tools_view.at_root());
        }
        assert!(
            f.calls().is_empty(),
            "tabs, filtering and drafts execute no provider"
        );
    }
}

#[test]
fn task_actions_are_not_local_destinations_and_shell_keys_remain_global() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    let labels: Vec<_> = super::navigation::local_catalog(6)
        .iter()
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        labels,
        ["1 Declared", "2 Installed", "3 History", "4 Settings"]
    );
    key(&mut app, KeyCode::Char('z'));
    assert!(app.tab == Tab::Checks);
    key(&mut app, KeyCode::Char('t'));
    assert!(app.tab == Tab::Tools);
    let task = key(&mut app, KeyCode::Char('c')).unwrap();
    assert!(matches!(task, Task::ToolsCheckPrepare(_)));
    assert!(f.calls().is_empty());
}

#[test]
fn scripts_has_a_main_section_with_three_stable_destinations() {
    use super::navigation::{Place, SECTION_ORDER, local_catalog, section_shortcut, section_tab};
    use super::scripts::Kind;
    let sections = SECTION_ORDER
        .iter()
        .copied()
        .filter_map(section_tab)
        .collect::<Vec<_>>();
    let scripts = sections
        .iter()
        .position(|tab| *tab == Tab::Scripts)
        .unwrap();
    assert!(sections[scripts - 1] == Tab::Tools);
    assert!(sections[scripts + 1] == Tab::Recovery);
    let items = local_catalog(7);
    assert_eq!(
        items.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        ["1 Declared", "2 Sources", "3 History"]
    );
    assert!(items[0].1 == Place::Action(Action::Scripts(Kind::Declared)));
    assert!(items[1].1 == Place::Action(Action::Scripts(Kind::Sources)));
    assert!(items[2].1 == Place::Action(Action::Scripts(Kind::History)));
    assert!(section_shortcut('k') == Some(Place::Destination(Tab::Scripts)));
    assert!(section_shortcut('S').is_none());
    assert!(section_shortcut('r') == Some(Place::Destination(Tab::Recovery)));
    assert!(
        local_catalog(1)
            .iter()
            .all(|(_, place)| !matches!(place, Place::Action(Action::Scripts(_))))
    );
}

#[test]
fn scripts_lowercase_shortcuts_are_contextual_and_panes_have_no_switch_hint() {
    use super::scripts::{Kind, Request};
    let f = Fixture::new();
    std::fs::write(
        f.repo.join("dort.toml"),
        "schema=1\n[[scripts]]\nid='first'\nsource='scripts/first.sh'\n[[scripts]]\nid='second'\nsource='scripts/second.sh'\n",
    ).unwrap();
    std::fs::remove_dir(f.repo.join(".git")).unwrap();
    std::fs::create_dir(f.repo.join("scripts")).unwrap();
    for name in ["first", "second"] {
        std::fs::write(f.repo.join(format!("scripts/{name}.sh")), "true\n").unwrap();
    }
    for args in [&["init"][..], &["add", "scripts"][..]] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&f.repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success()
        );
    }
    let mut app = app(&f, false);
    for (width, height) in [(140, 40), (80, 24)] {
        let press = |app: &mut super::app::App, code| {
            app.key(KeyEvent::new(code, KeyModifiers::NONE), width, height)
        };
        let _ = press(&mut app, KeyCode::Char('f'));
        assert!(app.tab == Tab::Files);
        assert!(press(&mut app, KeyCode::Char('S')).is_none());
        assert!(app.tab == Tab::Files);
        let task = press(&mut app, KeyCode::Char('k')).expect("Open Scripts");
        assert!(
            matches!(&task, Task::Scripts(request) if matches!(**request, Request::Open(Kind::Declared)))
        );
        run(&f, &mut app, task);
        let screen = render(&app, width, height);
        assert!(screen.contains("Scripts / Declared"), "{screen}");
        let (shown, hidden) = super::workbench::strip_actions(&app, width);
        let actions: Vec<_> = shown
            .iter()
            .map(|a| (a.label, a.key))
            .chain(hidden.iter().map(|a| (a.label, a.key)))
            .collect();
        assert!(actions.contains(&("Review run", "r")));
        assert!(!actions.iter().any(|(label, _)| *label == "Switch pane"));
        assert!(press(&mut app, KeyCode::Char('R')).is_none());
        assert!(app.tab == Tab::Scripts && app.preview.is_none());
        assert!(press(&mut app, KeyCode::Down).is_none());
        assert!(press(&mut app, KeyCode::Up).is_none());
        if width == 140 {
            assert!(press(&mut app, KeyCode::Tab).is_none());
            assert_eq!(
                app.scripts_page().unwrap().region(),
                super::workspace::Region::Details
            );
            assert!(press(&mut app, KeyCode::Tab).is_none());
            assert_eq!(
                app.scripts_page().unwrap().region(),
                super::workspace::Region::Queue
            );
        }
        let task = press(&mut app, KeyCode::Char('r')).expect("Review run");
        assert!(
            matches!(task, Task::Scripts(request) if matches!(&*request, Request::Run(_, _, id) if id == "first"))
        );
        assert!(app.tab == Tab::Scripts && app.preview.is_none());
        let task = press(&mut app, KeyCode::Char('3')).expect("Separate indexed History load");
        run(&f, &mut app, task);
        assert!(app.scripts_page().unwrap().kind() == Kind::History);
        let _ = press(&mut app, KeyCode::Char('r'));
        assert!(app.tab == Tab::Recovery);
    }
}

#[test]
fn script_blockers_filters_and_history_navigation_use_worker_without_source_walk() {
    use super::scripts::{Kind, Request};
    let f = Fixture::new();
    std::fs::write(f.repo.join("dort.toml"),
        "schema=1\n[profiles]\navailable=['work']\n[[scripts]]\nid='inactive'\nsource='scripts/first.sh'\nprofiles=['work']\n[[scripts]]\nid='missing'\nsource='scripts/missing.sh'\n").unwrap();
    let mut app = app(&f, false);
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let press = |app: &mut super::app::App, code| {
            app.key(KeyEvent::new(code, KeyModifiers::NONE), width, height)
        };
        let _ = press(&mut app, KeyCode::Char('f'));
        let task = press(&mut app, KeyCode::Char('k')).unwrap();
        run(&f, &mut app, task);
        let summary = app.data.as_ref().unwrap().scripts_summary.as_ref().unwrap();
        assert_eq!(
            (
                summary.active_manual,
                summary.active_on_change,
                summary.inactive
            ),
            (1, 0, 1)
        );
        assert_eq!(summary.last_attempts, Some((0, 0, 1)));
        render(&app, width, height);
        let (shown, hidden) = super::workbench::strip_actions(&app, width);
        assert!(!(shown.iter().any(|a| a.key == "r") || hidden.iter().any(|a| a.key == "r")));
        assert!(
            shown.iter().any(|a| a.label == "Open Profiles")
                || hidden.iter().any(|a| a.label == "Open Profiles")
        );
        // The hidden run key cannot reach Prepare/Review.
        assert!(press(&mut app, KeyCode::Char('r')).is_none());
        assert!(app.preview.is_none());
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('/'));
        for c in "missing".chars() {
            assert!(press(&mut app, KeyCode::Char(c)).is_none());
        }
        press(&mut app, KeyCode::Enter);
        let screen = render(&app, width, height);
        assert!(screen.contains("missing"), "{screen}");
        let (shown, hidden) = super::workbench::strip_actions(&app, width);
        assert!(!(shown.iter().any(|a| a.key == "r") || hidden.iter().any(|a| a.key == "r")));
        assert!(
            shown.iter().any(|a| a.label == "Open Sources")
                || hidden.iter().any(|a| a.label == "Open Sources")
        );
        press(&mut app, KeyCode::Delete);
        // A corrupt or unavailable manifest cannot break indexed history view.
        let task = press(&mut app, KeyCode::Char('3')).unwrap();
        assert!(
            matches!(&task, Task::Scripts(r) if matches!(&**r, Request::Reload(_, _, Kind::History, _)))
        );
        let path = f.repo.join("dort.toml");
        let old = std::fs::read(&path).unwrap();
        std::fs::write(&path, "invalid manifest").unwrap();
        run(&f, &mut app, task);
        assert!(app.scripts_page().unwrap().kind() == Kind::History);
        assert!(app.error.is_none());
        std::fs::write(path, old).unwrap();
        assert!(f.calls().is_empty(), "Browsing ran an executable provider");
    }
}
