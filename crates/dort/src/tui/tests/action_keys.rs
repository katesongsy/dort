use super::{
    actions::{Data, ManagedRow, Output, Task},
    app::{App, Tab},
    input::Target,
    inventory::Page as FilesPage,
    shell::{Action, Overlay},
    tests::render,
    workbench,
};
use dort_core::{
    batch,
    context::HostContext,
    model::{FileMode, InstallSpec, Provider, Tool},
    pins::CommitOid,
    platform::{Architecture, Platform},
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

fn key(app: &mut App, code: KeyCode) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), 100, 30)
}

fn host() -> HostContext {
    HostContext::new(
        PathBuf::from("/synthetic/home"),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap()
}

fn overview(registered: bool) -> super::actions::Overview {
    super::actions::Overview {
        host: host(),
        registered: Some(registered),
        registry_count: Some(1),
        configuration_error: None,
        files: None,
    }
}

fn managed_app(registered: bool) -> App {
    let paths = [
        ("alpha", "/synthetic/home/alpha"),
        ("beta", "/synthetic/home/.config/beta"),
        ("gamma", "/synthetic/home/gamma"),
    ];
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(Data {
        overview: Some(overview(registered)),
        repository: Some("/synthetic/repo".into()),
        files: paths
            .iter()
            .map(|(id, _)| ((*id).into(), String::new()))
            .collect(),
        managed: paths
            .iter()
            .map(|(id, path)| ManagedRow {
                outcome: None,
                pinned: None,
                id: (*id).into(),
                mode: FileMode::Link,
                source: Some(format!("/synthetic/repo/{id}").into()),
                target: (*path).into(),
                state: "Linked",
                source_kind: "Regular file",
                target_kind: "Symbolic link",
                blockers: vec![],
            })
            .collect(),
        ..Default::default()
    })));
    app.tab = Tab::Files;
    app
}

#[test]
fn overview_presents_choose_repository_with_and_without_a_repository() {
    for registered in [false, true] {
        let mut app = App::new(false);
        app.complete(Ok(Output::Data(Data {
            overview: Some(overview(registered)),
            repository: registered.then(|| "/synthetic/repo".into()),
            ..Default::default()
        })));
        render(&app, 100, 30);
        let actions = workbench::actions(&app);
        assert!(
            actions.iter().any(|a| {
                a.label == "Choose repository"
                    && a.key == "p"
                    && matches!(a.target, Target::Action(Action::Choose))
            }),
            "Choose repository must be presented with registered={registered}"
        );
        assert!(key(&mut app, KeyCode::Char('p')).is_none());
        assert!(matches!(
            app.shell.overlay,
            Some(Overlay::Repositories { .. })
        ));
    }
}

#[test]
fn manifest_section_uses_z_and_c_never_falls_back_to_a_repository_check() {
    let mut app = managed_app(true);
    app.tab = Tab::Overview;
    render(&app, 100, 30);
    assert!(key(&mut app, KeyCode::Char('c')).is_none());
    assert!(app.tab == Tab::Overview && app.preview.is_none());

    assert!(key(&mut app, KeyCode::Char('z')).is_none());
    assert!(app.tab == Tab::Checks && !app.showing_diagnostics);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("Dort / Manifest"), "{screen}");
    let task = key(&mut app, KeyCode::Char('c')).unwrap();
    assert!(matches!(task, Task::Check {
            manifest: None,
            requested
        } if requested.is_empty()));

    for (index, (tab, page)) in [
        (Tab::Overview, FilesPage::Managed),
        (Tab::Files, FilesPage::Managed),
        (Tab::Files, FilesPage::Discover),
        (Tab::Files, FilesPage::Generated),
        (Tab::Files, FilesPage::Templates),
        (Tab::Recovery, FilesPage::Managed),
        (Tab::Git, FilesPage::Managed),
    ]
    .into_iter()
    .enumerate()
    {
        let mut app = managed_app(true);
        app.tab = tab;
        app.files_page = page;
        render(&app, 100, 30);
        let result = key(&mut app, KeyCode::Char('c'));
        assert!(
            !matches!(result, Some(Task::Check { .. })),
            "c on place {index} must not run a repository check"
        );
        assert!(app.tab == tab, "c on place {index} must not navigate");
    }

    let mut app = managed_app(true);
    app.showing_diagnostics = true;
    app.tab = Tab::Checks;
    render(&app, 100, 30);
    assert!(key(&mut app, KeyCode::Char('c')).is_none());
    assert!(app.showing_diagnostics);
}

#[test]
fn tools_declared_check_uses_lowercase_c() {
    let mut app = App::new(false);
    app.complete(Ok(Output::Data(Data {
        overview: Some(overview(true)),
        repository: Some("/synthetic/repo".into()),
        tools: Some(Ok(vec![Tool {
            id: "editor-tool".into(),
            binary: None,
            profiles: vec!["base".into()],
            requires: vec![],
            install: InstallSpec {
                provider: Provider::Brew,
                package: "editor".into(),
                version: None,
                runtime_tool: None,
            },
        }])),
        ..Default::default()
    })));
    app.tab = Tab::Tools;
    render(&app, 100, 30);
    let actions = workbench::actions(&app);
    assert!(
        actions
            .iter()
            .any(|a| a.label == "Check installed" && a.key == "c")
    );
    assert!(!actions.iter().any(|a| a.key == "C"));
    let task = key(&mut app, KeyCode::Char('c')).unwrap();
    assert!(matches!(task, Task::ToolsCheckPrepare(_)));
    app.tab = Tab::Tools;
    assert!(key(&mut app, KeyCode::Char('C')).is_none());
}

#[test]
fn shared_keys_resolve_canonical_hidden_marks_instead_of_the_selected_row() {
    let mut app = managed_app(true);
    let pinned = CommitOid::parse(&"a".repeat(40)).unwrap();
    for row in &mut app.data.as_mut().unwrap().managed {
        row.pinned = Some(pinned.clone());
        row.state = "Pinned";
    }
    app.inventory.managed_marks = BTreeSet::from(["alpha".to_owned(), "beta".to_owned()]);
    app.inventory.managed_folded = Arc::new(super::visibility::Folds::all(true));
    app.inventory.managed.query = "gamma".into();
    super::tree::select(&mut app, 2);
    let screen = render(&app, 100, 30);
    assert!(screen.contains("2 marked (2 hidden)"), "{screen}");
    let actions = workbench::actions(&app);
    for (action, key, label) in [
        (Action::ApplyMarked, "a", "Apply marked"),
        (Action::KeepMarked, "u", "Unmanage marked"),
        (Action::RemoveMarked, "d", "Delete marked"),
        (Action::PinMarked, "p", "Pin marked"),
        (Action::SwitchToLiveMarked, "s", "Switch marked to live"),
    ] {
        assert!(
            actions.iter().any(|a| {
                matches!(a.target, Target::Action(value) if value == action)
                    && a.key == key
                    && a.label == label
            }),
            "missing {key} {label}"
        );
    }
    assert!(!actions.iter().any(|a| matches!(
        a.target,
        Target::Action(
            Action::Apply | Action::Keep | Action::Remove | Action::Pin | Action::SwitchToLive
        )
    )));

    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(batch::Request::Apply(ids))
            if ids == &["alpha".to_owned(), "beta".to_owned()]
    ));
    let task = key(&mut app, KeyCode::Char('u')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(batch::Request::Keep(ids, _))
            if ids == &["alpha".to_owned(), "beta".to_owned()]
    ));
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
    assert!(matches!(
        &task,
        Task::Batch(batch::Request::Remove(ids, _))
            if ids == &["alpha".to_owned(), "beta".to_owned()]
    ));
    let task = key(&mut app, KeyCode::Char('p')).unwrap();
    assert!(matches!(
        task,
        Task::ReviewMarkedPins { ids, action: crate::services::sync::FileAction::Pin }
            if ids == ["alpha".to_owned(), "beta".to_owned()]
    ));
    let task = key(&mut app, KeyCode::Char('s')).unwrap();
    assert!(matches!(
        task,
        Task::ReviewMarkedPins {
            ids,
            action: crate::services::sync::FileAction::SwitchToLive,
        } if ids == ["alpha".to_owned(), "beta".to_owned()]
    ));
    assert!(app.preview.is_none() && app.shell.overlay.is_none());
}

#[test]
fn managed_more_has_no_exact_id_entries() {
    let mut app = managed_app(true);
    render(&app, 100, 30);
    assert!(key(&mut app, KeyCode::F(2)).is_none());
    let menu = app.more.as_ref().expect("More opens");
    assert!(
        menu.items
            .iter()
            .all(|item| !item.action.label.contains("exact mapping ID")
                && !item.action.label.starts_with("Unmanage file:")
                && !item.action.label.starts_with("Delete file:")),
        "{:?}",
        menu.items
            .iter()
            .map(|item| item.action.label)
            .collect::<Vec<_>>()
    );
}
#[test]
fn blocked_marked_actions_do_not_fall_through_to_the_selected_item() {
    let mut app = managed_app(true);
    app.inventory.managed_marks = (0..=dort_core::batch::MAX_FILES)
        .map(|i| format!("marked-{i}"))
        .collect();
    super::tree::select(&mut app, 0);
    render(&app, 100, 30);
    assert!(key(&mut app, KeyCode::Char('p')).is_none());
    assert!(app.preview.is_none());
    assert!(
        app.status.contains("A batch can hold 32 files"),
        "{}",
        app.status
    );
    assert!(key(&mut app, KeyCode::Char('s')).is_none());
    assert!(app.preview.is_none());
    assert!(
        app.action_reason(Action::PinMarked)
            .is_some_and(|reason| reason.contains("32")),
        "marked pin guard remains explicit"
    );
    assert!(
        app.action_reason(Action::SwitchToLiveMarked)
            .is_some_and(|reason| reason.contains("32")),
        "marked switch guard remains explicit"
    );

    let mut app = App::new(false);
    app.tab = Tab::Files;
    app.files_page = FilesPage::Discover;
    app.complete(Ok(Output::Data(Data {
        overview: Some(overview(true)),
        repository: Some("/synthetic/repo".into()),
        files: vec![("alpha".into(), String::new())],
        ..Default::default()
    })));
    app.inventory.candidate_marks = (0..=dort_core::batch::MAX_FILES)
        .map(|i| PathBuf::from(format!("/synthetic/home/file-{i}")))
        .collect();
    render(&app, 100, 30);
    assert!(key(&mut app, KeyCode::Char('a')).is_none());
    assert!(app.batch_editor.is_none() && app.shell.overlay.is_none());
    assert!(
        app.status.contains("A batch can hold 32 files"),
        "{}",
        app.status
    );
}

#[test]
fn tree_keys_expand_and_collapse_only_on_managed_and_discover() {
    let mut app = App::new(false);
    app.tab = Tab::Files;
    app.complete(Ok(Output::Data(Data {
        files: [
            "/synthetic/folder/alpha",
            "/synthetic/folder/bravo",
            "/synthetic/outside",
        ]
        .into_iter()
        .map(|path| (path.into(), String::new()))
        .collect(),
        ..Default::default()
    })));
    app.inventory.managed_folded = Arc::new(super::visibility::Folds::all(true));
    render(&app, 100, 30);
    let actions = workbench::actions(&app);
    assert!(
        actions
            .iter()
            .any(|a| a.key == "=" && a.label == "Expand all")
    );
    assert!(
        actions
            .iter()
            .any(|a| a.key == "-" && a.label == "Collapse all")
    );
    assert!(key(&mut app, KeyCode::Char('=')).is_none());
    assert!(
        !app.inventory
            .managed_folded
            .contains(std::path::Path::new("/synthetic/folder"))
    );
    assert!(render(&app, 100, 30).contains("alpha"));
    assert!(key(&mut app, KeyCode::Char('-')).is_none());
    assert!(
        app.inventory
            .managed_folded
            .contains(std::path::Path::new("/synthetic/folder"))
    );
    assert!(!render(&app, 100, 30).contains("alpha"));

    app.files_page = FilesPage::Discover;
    app.inventory.candidate_folded = Arc::new(super::visibility::Folds::all(true));
    assert!(key(&mut app, KeyCode::Char('=')).is_none());
    assert!(
        !app.inventory
            .candidate_folded
            .contains(std::path::Path::new("/synthetic/folder"))
    );
    assert!(key(&mut app, KeyCode::Char('-')).is_none());
    assert!(
        app.inventory
            .candidate_folded
            .contains(std::path::Path::new("/synthetic/folder"))
    );

    for (index, (tab, page)) in [
        (Tab::Overview, FilesPage::Managed),
        (Tab::Recovery, FilesPage::Managed),
        (Tab::Git, FilesPage::Managed),
        (Tab::Checks, FilesPage::Managed),
        (Tab::Files, FilesPage::Generated),
        (Tab::Files, FilesPage::Templates),
    ]
    .into_iter()
    .enumerate()
    {
        let mut app = managed_app(true);
        app.tab = tab;
        app.files_page = page;
        app.inventory.managed_folded = Arc::new(super::visibility::Folds::all(false));
        render(&app, 100, 30);
        for code in [KeyCode::Char('='), KeyCode::Char('-')] {
            assert!(key(&mut app, code).is_none(), "place {index}");
            assert!(
                !app.inventory
                    .managed_folded
                    .contains(std::path::Path::new("/synthetic/home"))
            );
        }
    }
}

#[test]
fn no_uppercase_action_keys_are_rendered_or_dispatched() {
    let mut app = managed_app(true);
    app.inventory.managed_marks = BTreeSet::from(["alpha".to_owned()]);
    for (index, (tab, page)) in [
        (Tab::Overview, FilesPage::Managed),
        (Tab::Files, FilesPage::Managed),
        (Tab::Files, FilesPage::Discover),
        (Tab::Files, FilesPage::Generated),
        (Tab::Files, FilesPage::Templates),
        (Tab::Checks, FilesPage::Managed),
        (Tab::Recovery, FilesPage::Managed),
        (Tab::Git, FilesPage::Managed),
        (Tab::Tools, FilesPage::Managed),
    ]
    .into_iter()
    .enumerate()
    {
        app.tab = tab;
        app.files_page = page;
        render(&app, 100, 30);
        for action in workbench::actions(&app) {
            let upper = action.key.chars().count() == 1
                && action
                    .key
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_uppercase());
            assert!(
                !upper,
                "uppercase action key {:?} for {} on place {index}",
                action.key, action.label
            );
        }
    }

    app.tab = Tab::Files;
    app.files_page = FilesPage::Managed;
    render(&app, 100, 30);
    for code in [
        KeyCode::Char('A'),
        KeyCode::Char('P'),
        KeyCode::Char('U'),
        KeyCode::Char('D'),
        KeyCode::Char('R'),
        KeyCode::Char('C'),
        KeyCode::Char('F'),
        KeyCode::Char('L'),
        KeyCode::Char('K'),
        KeyCode::Char('S'),
        KeyCode::Char('V'),
        KeyCode::Char('B'),
    ] {
        let marks = app.inventory.managed_marks.clone();
        assert!(key(&mut app, code).is_none(), "uppercase {code:?}");
        assert_eq!(app.inventory.managed_marks, marks);
        assert!(app.preview.is_none() && app.shell.overlay.is_none());
    }
}

#[test]
fn managed_pin_key_targets_the_selected_link() {
    let mut app = managed_app(true);
    super::tree::select(&mut app, 0);
    render(&app, 100, 30);
    let task = key(&mut app, KeyCode::Char('p')).unwrap();
    assert!(matches!(
        task,
        Task::ReviewPin {
            id,
            action: crate::services::sync::FileAction::Pin,
        } if id == "alpha"
    ));
    assert!(app.shell.overlay.is_none());
}

#[test]
fn declared_tools_filter_never_edits_a_hidden_declaration() {
    let mut app = managed_app(true);
    app.tab = Tab::Tools;
    app.data.as_mut().unwrap().tools = Some(Ok(["alpha", "beta", "gamma"]
        .into_iter()
        .map(|id| Tool {
            id: id.into(),
            binary: None,
            profiles: vec!["base".into()],
            requires: vec![],
            install: InstallSpec {
                provider: Provider::Brew,
                package: id.into(),
                version: None,
                runtime_tool: None,
            },
        })
        .collect()));
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let key =
            |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE), width, height);
        render(&app, width, height);
        assert!(key(&mut app, KeyCode::Char('/')).is_none());
        for ch in "beta".chars() {
            assert!(key(&mut app, KeyCode::Char(ch)).is_none());
        }
        assert!(key(&mut app, KeyCode::Esc).is_none());
        let screen = render(&app, width, height);
        assert!(screen.contains("beta"), "{screen}");
        assert_eq!(app.tools_view.declared_selected, 1);
        assert!(key(&mut app, KeyCode::Char('/')).is_none());
        assert!(key(&mut app, KeyCode::Char('x')).is_none());
        assert!(key(&mut app, KeyCode::Esc).is_none());
        let screen = render(&app, width, height);
        assert!(screen.contains("No tools match this filter"), "{screen}");
        assert!(key(&mut app, KeyCode::Char('e')).is_none());
        assert!(!app.tools_view.declaration_open);
        assert!(key(&mut app, KeyCode::Char('d')).is_none());
        assert!(!app.tools_view.declaration_open);
        assert!(key(&mut app, KeyCode::Delete).is_none());
        assert!(app.tools_view.declared.search.query.is_empty());
    }
}
