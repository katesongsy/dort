use super::{
    actions::{self, Task},
    shell::Action,
    tests::render,
    tools_tests::{app, done, key, run},
};
use crate::services::declared_tools_tests::Fixture;
use ratatui::crossterm::event::KeyCode;
fn review(f: &Fixture, app: &mut super::app::App) {
    let task = app.activate(Action::ToolsInstalled).unwrap();
    let Task::ToolsInstalledPrepare(mut input) = task else {
        panic!("process-free preparation");
    };
    input.search_dirs = vec![f.bin.clone()];
    run(f, app, Task::ToolsInstalledPrepare(input));
    assert!(app.tools_view.installed.preview.is_some());
}
fn execute_approved(f: &Fixture, app: &mut super::app::App) -> Option<Task> {
    let task = super::tests::approve_ready(app, 80, 24).unwrap();
    assert!(matches!(task, Task::Execute(_)));
    app.start(super::writes(&task));
    let output = actions::perform_scoped(task, &f.host, app.repository.clone(), &[], |_| Ok(()));
    app.complete_task(output)
}
fn inspect(f: &Fixture, app: &mut super::app::App) {
    review(f, app);
    let task = super::tests::approve_ready(app, 80, 24).unwrap();
    assert!(matches!(task, Task::ToolsInstalledInspect(_)));
    run(f, app, task);
    let screen = render(app, 80, 24);
    assert!(screen.contains("Finished"), "{screen}");
    assert!(screen.contains("Actions"), "{screen}");
    assert!(screen.contains("Reading "), "{screen}");
    done(app);
}
#[test]
fn npm_from_path_needs_no_repository_and_shows_actual_global_scope_without_install_authority() {
    use super::app::{App, Tab};
    use dort_core::tools::inspection::Query;
    let f = Fixture::new();
    std::fs::remove_file(f.host.local_config_path()).unwrap();
    std::fs::remove_file(f.bin.join("brew")).unwrap();
    std::fs::write(f.repo.join("dort.toml"), "PRIVATE_INVALID_MANIFEST").unwrap();
    f.program("npm", "exec node \"$@\"");
    f.program(
        "node",
        r#"if [ "$1" = prefix ]; then
printf P >> "$HOME/calls"
printf '%s\n' "$HOME/custom npm globals"
else
printf L >> "$HOME/calls"
printf '{"dependencies":{"formatter":{"version":"1.2.3"}}}'
fi"#,
    );
    let mut app = App::new(false);
    app.tab = Tab::Tools;
    let Task::ToolsInstalledPrepare(mut inputs) = app.activate(Action::ToolsInstalled).unwrap()
    else {
        panic!("Installed packages")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    let output = actions::perform_scoped(
        Task::ToolsInstalledPrepare(inputs),
        &f.host,
        None,
        &[],
        |_| Ok(()),
    )
    .unwrap();
    app.complete(Ok(output));
    let review = app.tools_view.installed.preview.as_ref().unwrap().review();
    assert_eq!(review.inspections.len(), 1);
    assert!(review.inspections[0].prefix_probe.is_some());
    assert!(review.inspections[0].provider.npm_binding.is_none());
    assert!(f.calls().is_empty());
    let text = render(&app, 140, 40);
    assert!(
        text.contains("prefix --global")
            && !text.contains("declaring one Node")
            && !text.contains("PRIVATE_INVALID")
    );
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    let output = actions::perform_scoped(task, &f.host, None, &[], |_| Ok(())).unwrap();
    app.complete(Ok(output));
    assert_eq!(f.calls(), "PL");
    assert!(render(&app, 120, 32).contains("Finished"));
    done(&mut app);
    let current = app.tools_view.installed.current.as_ref().unwrap();
    let scope = &current.reports[0].provider.description;
    assert_eq!(scope.query, Query::NpmGlobals);
    assert!(scope.npm_binding.is_none());
    assert_eq!(
        scope.npm_global_prefix,
        Some(f.host.home.join("custom npm globals"))
    );
    key(&mut app, KeyCode::Enter);
    assert!(render(&app, 140, 40).contains("Install location"));
    f.program(
        "node",
        "printf P >> \"$HOME/calls\"; printf PRIVATE_PREFIX; exit 9",
    );
    let Task::ToolsInstalledPrepare(mut inputs) = key(&mut app, KeyCode::F(5)).unwrap() else {
        panic!("fresh inspection")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    let output = actions::perform_scoped(
        Task::ToolsInstalledPrepare(inputs),
        &f.host,
        None,
        &[],
        |_| Ok(()),
    )
    .unwrap();
    app.complete(Ok(output));
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    assert!(
        app.tools_view.installed.current.is_none(),
        "Accepting refresh discards old results before querying"
    );
    let output = actions::perform_scoped(task, &f.host, None, &[], |_| Ok(())).unwrap();
    app.complete(Ok(output));
    assert!(app.tools_view.installed.rows().is_empty());
    assert!(render(&app, 120, 32).contains("Finished"));
    done(&mut app);
    let text = render(&app, 140, 40);
    assert!(
        text.contains("unavailable")
            && !text.contains("formatter")
            && !text.contains("PRIVATE_PREFIX")
    );
    assert_eq!(f.calls(), "PLP");
}
#[test]
fn current_inspection_details_and_prefilled_add_have_separate_approvals_and_no_replay() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    let original = std::fs::read(f.repo.join("dort.toml")).unwrap();
    review(&f, &mut app);
    assert!(f.calls().is_empty());
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let text = render(&app, w, h);
        assert!(
            text.contains("Check packages") && text.contains("change caches"),
            "{text}"
        );
        assert!(text.lines().last().unwrap().contains("F1 Help"), "{text}");
    }
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, task);
    assert_eq!(f.calls(), "Q");
    let screen = render(&app, 80, 24);
    assert!(screen.contains("Finished") && screen.contains("Actions"));
    done(&mut app);
    assert_eq!(app.tools_view.installed.rows().len(), 1);
    assert!(
        render(&app, 80, 24)
            .lines()
            .any(|line| line.contains("unrelated") && !line.contains("Declared"))
    );
    key(&mut app, KeyCode::Enter);
    assert!(app.tools_view.installed.details);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    key(&mut app, KeyCode::Char('a'));
    assert!(app.tools_view.declaration_open);
    let draft = &mut app.tools_view.declaration.fields;
    assert_eq!(&draft[..2], &["unrelated", ""]);
    assert_eq!(
        (draft[3].as_str(), draft[4].as_str(), draft[5].as_str()),
        ("brew", "unrelated", "")
    );
    draft[0] = "new-tool".into();
    // Help dismissal preserves the draft and inspection; it grants no authority.
    key(&mut app, KeyCode::F(1));
    key(&mut app, KeyCode::Esc);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    assert!(app.preview.as_ref().unwrap().text.contains("unrelated"));
    assert_eq!(std::fs::read(f.repo.join("dort.toml")).unwrap(), original);
    assert_eq!(f.calls(), "Q");
    assert!(
        execute_approved(&f, &mut app).is_none(),
        "Installed is ready when the write finishes"
    );
    assert!(
        app.tools_view.installed_open && !app.tools_view.declaration_open,
        "{:?}",
        app.error
    );
    assert!(!app.tools_view.installed.details && app.result.visible);
    let receipt = render(&app, 80, 24);
    assert!(receipt.contains("Finished"), "{receipt}");
    done(&mut app);
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let screen = render(&app, width, height);
        assert!(
            screen
                .lines()
                .any(|line| line.contains("unrelated") && line.contains("(Declared)")),
            "{screen}"
        );
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| super::views::draw(frame, &app))
        .unwrap();
    let row = terminal
        .backend()
        .buffer()
        .content
        .chunks(80)
        .find(|row| {
            row.iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .contains("(Declared)")
        })
        .unwrap();
    assert!(row.iter().any(|cell| {
        cell.bg == crate::tui::appearance::SUCCESS
            && cell.modifier.contains(ratatui::style::Modifier::REVERSED)
    }));
    key(&mut app, KeyCode::Enter);
    assert!(render(&app, 80, 24).contains("Declared as"));
    assert!(
        std::fs::read_to_string(f.repo.join("dort.toml"))
            .unwrap()
            .contains("new-tool")
    );
    let receipts = dort_core::journal::diagnose(&f.host).unwrap();
    assert_eq!(receipts.len(), 1);
    app.activate(Action::Destination(super::app::Tab::Recovery));
    assert!(app.visible_history_rows().is_empty());
    key(&mut app, KeyCode::Char('1'));
    run(&f, &mut app, Task::History);
    assert!(app.visible_history_rows().iter().any(|&i| {
        app.data
            .as_ref()
            .unwrap()
            .operation_history
            .as_ref()
            .unwrap()
            .entries[i]
            .journals
            .iter()
            .any(|key| key.transaction_id == receipts[0].transaction_id)
    }));
    assert_eq!(f.calls(), "Q");
}
#[test]
fn retained_inventory_uses_live_runtime_and_labels_after_declaration_and_repository_switch() {
    use dort_core::{local::RepositoryRegistry, state::WriterLock};
    let f = Fixture::new();
    f.program(
        "brew",
        r#"printf B >> "$HOME/calls"
/bin/sleep 0.1
printf '{"formulae":[{"full_name":"node","installed":[{"version":"1.2.3"}]}]}'"#,
    );
    f.program("npm", "exec node \"$@\"");
    f.program(
        "node",
        r#"case "$1" in
prefix) printf P >> "$HOME/calls"; printf '%s\n' "$HOME/npm-globals";;
ls|list) printf L >> "$HOME/calls"; /bin/sleep 0.1
    printf '{"dependencies":{"formatter":{"version":"1.2.3"}}}';;
*) exit 90;;
esac"#,
    );
    let other = f.repo.with_file_name("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    std::fs::write(
        other.join("dort.toml"),
        "schema=1\n[[tools]]\nid='other-node'\n[tools.install]\nprovider='brew'\npackage='node'\n",
    )
    .unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &other).unwrap();
    drop(lock);
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    let calls = f.calls();
    assert_eq!(calls, "BPL");

    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.tools_view.declaration.fields[0], "formatter");
    assert_eq!(app.tools_view.declaration.fields.len(), 6);
    key(&mut app, KeyCode::Esc);

    key(&mut app, KeyCode::Char('/'));
    key(&mut app, KeyCode::Char('e'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.tools_view.declaration.fields[0], "node");
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    assert!(execute_approved(&f, &mut app).is_none());
    assert!(render(&app, 120, 32).contains("Finished"));
    done(&mut app);
    let screen = render(&app, 120, 32);
    assert!(
        screen
            .lines()
            .any(|line| line.contains("node") && line.contains("(Declared)")),
        "{screen}"
    );
    assert_eq!(app.tools_view.installed.filter, "e");

    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Char('a'));
    assert!(
        app.tools_view
            .declaration
            .request()
            .unwrap()
            .tool
            .install
            .runtime_tool
            .is_none()
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    run(&f, &mut app, Task::Select(Some(other)));
    assert!(app.activate(Action::ToolsInstalled).is_none());
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Enter);
    let screen = render(&app, 120, 32);
    assert!(
        screen
            .lines()
            .any(|line| line.contains("Declared as") && line.contains("other-node"))
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Char('a'));
    assert!(
        app.tools_view
            .declaration
            .request()
            .unwrap()
            .tool
            .install
            .runtime_tool
            .is_none()
    );
    assert_eq!(f.calls(), calls);
}
#[test]
fn installed_filter_clears_with_delete_and_footer_presents_key() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    key(&mut app, KeyCode::Char('/'));
    key(&mut app, KeyCode::Char('e'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.tools_view.installed.filter, "e");
    let screen = render(&app, 120, 32);
    assert!(screen.contains("Delete Clear filter"), "{screen}");
    key(&mut app, KeyCode::Delete);
    assert!(app.tools_view.installed.filter.is_empty());
}
#[test]
fn returning_to_installed_keeps_new_recovery_entries_from_other_repositories() {
    use dort_core::{local::RepositoryRegistry, state::WriterLock, tools::declaration};
    let f = Fixture::new();
    let other = f.repo.with_file_name("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    std::fs::write(other.join("dort.toml"), "schema=1\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &other).unwrap();
    drop(lock);

    let mut app = app(&f, false);
    inspect(&f, &mut app);
    let (manifest, _) = dort_core::observation::read_manifest(&f.repo.join("dort.toml")).unwrap();
    let preview = declaration::preview(&f.host, &other, &[], manifest.tools[0].clone()).unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    let approval = declaration::Approval::from_preview(preview).unwrap();
    let external = declaration::execute(&f.host, &lock, approval, |_| Ok(()))
        .unwrap()
        .unwrap();
    drop(lock);

    key(&mut app, KeyCode::Char('a'));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    assert!(execute_approved(&f, &mut app).is_none());
    assert_eq!(f.calls(), "Q");
    app.activate(Action::Destination(super::app::Tab::Recovery));
    key(&mut app, KeyCode::Char('1'));
    run(&f, &mut app, Task::History);
    assert!(app.visible_history_rows().iter().any(|&i| {
        app.data
            .as_ref()
            .unwrap()
            .operation_history
            .as_ref()
            .unwrap()
            .entries[i]
            .journals
            .iter()
            .any(|key| key.transaction_id == external)
    }));
}

#[test]
fn changed_manifest_falls_back_to_refresh_without_reinspecting_packages() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    std::fs::write(f.repo.join("dort.toml"), "schema=1\n").unwrap();
    key(&mut app, KeyCode::Char('a'));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run(&f, &mut app, task);
    let refresh = execute_approved(&f, &mut app).unwrap();
    run(&f, &mut app, refresh);
    assert!(render(&app, 120, 32).contains("Finished"));
    done(&mut app);
    let screen = render(&app, 120, 32);
    assert!(
        screen
            .lines()
            .any(|line| line.contains("unrelated") && line.contains("(Declared)")),
        "{screen}"
    );
    assert_eq!(app.data.as_ref().unwrap().tool_declarations().len(), 1);
    assert_eq!(f.calls(), "Q");
}
#[test]
fn only_current_results_survive_refresh_and_failed_queries_never_fall_back() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    key(&mut app, KeyCode::Esc);
    assert!(app.activate(Action::ToolsInstalled).is_none());
    assert_eq!(f.calls(), "Q");
    f.program(
        "brew",
        "printf Q >> \"$HOME/calls\"\nprintf PRIVATE_PROVIDER_PAYLOAD\nexit 0",
    );
    let Task::ToolsInstalledPrepare(mut input) = key(&mut app, KeyCode::F(5)).unwrap() else {
        panic!("fresh review");
    };
    input.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::ToolsInstalledPrepare(input));
    assert_eq!(f.calls(), "Q");
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, task);
    assert!(app.tools_view.installed.rows().is_empty());
    assert!(
        !app.tools_view
            .installed
            .current
            .as_ref()
            .unwrap()
            .available()
    );
    let text = render(&app, 80, 24);
    assert!(!text.contains("unrelated") && !text.contains("PRIVATE_PROVIDER_PAYLOAD"));
    assert_eq!(f.calls(), "QQ");
}
#[test]
fn dry_run_shrink_navigation_and_late_preparation_never_execute_inspection() {
    for dry in [true, false] {
        let f = Fixture::new();
        let mut app = app(&f, dry);
        review(&f, &mut app);
        if dry {
            assert!(key(&mut app, KeyCode::Char('y')).is_none());
        }
        app.resize(47, 13);
        app.resize(80, 24);
        assert!(app.tools_view.installed.preview.is_none());
        assert!(key(&mut app, KeyCode::Char('y')).is_none());
        assert!(f.calls().is_empty());
    }
    let f = Fixture::new();
    let mut app = app(&f, false);
    let Task::ToolsInstalledPrepare(mut input) = app.activate(Action::ToolsInstalled).unwrap()
    else {
        panic!("prepare");
    };
    input.search_dirs = vec![f.bin.clone()];
    let task = Task::ToolsInstalledPrepare(input);
    app.activate(Action::Destination(super::app::Tab::Git));
    // Preparation itself is process-free even if it finishes after navigation.
    let output = actions::perform_scoped(task, &f.host, Some(f.repo.clone()), &[], |_| Ok(()));
    app.complete(output.map_err(|e| actions::diagnostic(&e)));
    assert!(app.tools_view.installed.preview.is_none() && f.calls().is_empty());
}
#[test]
fn all_supported_providers_seed_package_name_as_tool_id() {
    use dort_core::{model::Provider, tools::inspection::Query};
    for (provider, query, name, exact) in [
        (Provider::Npm, Query::NpmGlobals, "npm", true),
        (Provider::Brew, Query::BrewFormulae, "brew", false),
    ] {
        let f = super::tools_provider_fixture::fixture(provider);
        std::fs::write(f.host.home.join("installed"), "fixture").unwrap();
        let mut app = app(&f, false);
        inspect(&f, &mut app);
        let rows = app.tools_view.installed.rows();
        let current = app.tools_view.installed.current.as_ref().unwrap();
        app.tools_view.installed.selected = rows
            .iter()
            .position(|row| {
                current
                    .package(*row)
                    .is_some_and(|(scope, p)| scope.query == query && p.package == "demo")
            })
            .unwrap();
        key(&mut app, KeyCode::Char('a'));
        assert!(app.tools_view.declaration_open);
        let fields = &app.tools_view.declaration.fields;
        let i = 3;
        assert_eq!(fields[i], name);
        assert_eq!(fields[i + 1], "demo");
        assert_eq!(!fields[i + 2].is_empty(), exact);
        assert_eq!(fields.len(), 6);
        assert_eq!(&fields[..2], &["demo", ""]);
        assert!(!f.calls().contains('I') && !f.calls().contains('S'));
    }
}
#[test]
fn installed_filter_is_display_only_and_menu_back_preserves_selection() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    key(&mut app, KeyCode::Char('/'));
    for c in "no-match".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    assert!(app.tools_view.installed.rows().is_empty());
    assert_eq!(f.calls(), "Q");
    key(&mut app, KeyCode::Char('/'));
    for _ in 0..8 {
        key(&mut app, KeyCode::Backspace);
    }
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.tools_view.installed.rows().len(), 1);
    key(&mut app, KeyCode::F(1));
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.installed_open);
    assert_eq!(f.calls(), "Q");
}

#[test]
fn installed_packages_project_selected_metadata_while_paging_the_list() {
    use super::{input::Target, navigation_tests::assert_review_list_navigation};
    let f = Fixture::new();
    let formulae = (0..80)
        .map(|i| {
            serde_json::json!({
                "full_name": format!("package-{i:03}"),
                "installed": [{"version": format!("1.0.{i}")}],
            })
        })
        .collect::<Vec<_>>();
    f.program(
        "brew",
        &format!(
            "case \"$*\" in\n'info --json=v2 --installed --formula')\nif [ \"${{HOMEBREW_NO_INSTALL_FROM_API-unset}}\" = 1 ] || [ \"${{XDG_CONFIG_HOME-unset}}\" != unset ]; then\nprintf '%s' '{}'\nelse\nprintf '%s' '{}'\nfi ;;\n*) exit 90;;\nesac",
            serde_json::json!({"formulae": &formulae[..11]}),
            serde_json::json!({"formulae": formulae}),
        ),
    );
    let mut app = app(&f, false);
    inspect(&f, &mut app);
    assert_eq!(app.tools_view.installed.rows().len(), 80);
    assert_review_list_navigation(
        &mut app,
        |t, i| matches!(t, Target::ToolsRow(n) if i == n),
        "package-078",
        "package-079",
    );
}
