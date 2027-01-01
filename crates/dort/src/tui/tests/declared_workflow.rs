//! End-to-end declared Tools reviews, freshness and actual-cell exports.
use super::{
    actions::{self, Task},
    app::Tab,
    shell::Action,
    tests::render,
    tools_tests::{app, check, key, run},
};
use crate::services::declared_tools_tests::Fixture;
use crate::tui::appearance::{BLOCKER, HEADING, LABEL, QUIET};
use ratatui::crossterm::event::KeyCode;

#[test]
fn checks_tab_manifest_check_runs_no_package_manager_and_omits_tool_rows() {
    let f = Fixture::new();
    let mut app = super::app::App::new(false);
    app.repository = Some(f.repo.clone());
    run(
        &f,
        &mut app,
        Task::Check {
            manifest: None,
            requested: vec![],
        },
    );
    assert_eq!(f.calls(), "");
    assert!(app.preview.is_none());
    assert!(app.tab == Tab::Checks && app.check.is_some());
    assert!(!app.result.visible && app.result.receipt.is_none());
    let screen = render(&app, 160, 40);
    assert!(screen.contains("Declarations are valid"), "{screen}");
    assert!(!screen.contains("Declared tools"), "{screen}");
    assert!(!screen.contains("Limits") && !screen.contains("Not covered here"));
}

#[test]
fn declaration_list_checks_and_installs_without_internal_choices_or_contextual_enter() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    assert!(f.calls().is_empty());
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let text = render(&app, w, h);
        assert!(text.contains("Not checked"));
        let strip = super::workbench::strip_actions(&app, w).0;
        assert!(
            strip
                .iter()
                .any(|a| a.key == "Enter" && a.label.to_lowercase().contains("details"))
        );
    }
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.tools_view.declared_details);
    check(&f, &mut app);
    assert_eq!(f.calls(), "Q");
    key(&mut app, KeyCode::Esc);
    assert!(!app.tools_view.declared_details);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.tools_view.declared_details);
    let task = key(&mut app, KeyCode::Char('i')).unwrap();
    run(&f, &mut app, task);
    assert_eq!(f.calls(), "Q");
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let text = render(&app, w, h);
        assert!(text.contains("2 ready to install"));
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains("can run package-manager and dependency code"),
            "{text}"
        );
        assert!(flat.contains("does not undo changes"), "{text}");
        assert!(!text.contains("root hooks"));
    }
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, task);
    assert!(
        app.tools_view
            .declared
            .installed
            .as_ref()
            .unwrap()
            .succeeded()
    );
    assert_eq!(f.calls().matches('A').count(), 1);
    assert_eq!(f.calls().matches('B').count(), 1);
    assert!(!render(&app, 140, 40).contains("PRIVATE_PROVIDER_OUTPUT"));
    key(&mut app, KeyCode::Enter);
    assert!(app.tools_view.declared_details);
    assert!(key(&mut app, KeyCode::Enter).is_none());
}
#[test]
fn empty_review_explains_why_and_opens_affected_details_or_edit_without_execution() {
    for edit in [false, true] {
        let f = Fixture::new();
        std::fs::write(
            f.repo.join("dort.toml"),
            "schema=1\n[[tools]]\nid='a'\n[tools.install]\nprovider='brew'\npackage='tap/a'\n[[tools]]\nid='b'\n[tools.install]\nprovider='brew'\npackage='tap/b'\n",
        )
        .unwrap();
        let mut app = app(&f, false);
        check(&f, &mut app);
        let task = key(&mut app, KeyCode::Char('i')).unwrap();
        run(&f, &mut app, task);
        for (w, h) in [(48, 14), (80, 24), (140, 40)] {
            let text = render(&app, w, h);
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(text.contains("Installation needs attention"));
            assert!(
                flat.contains("not a supported Homebrew core formula"),
                "{text}"
            );
            assert!(
                !flat.contains("can run package-manager and dependency code")
                    && !text.contains("root hooks")
                    && !text.contains("0 missing")
            );
            assert!(text.lines().last().unwrap().contains("F1 Help"));
        }
        key(
            &mut app,
            if edit {
                KeyCode::Char('e')
            } else {
                KeyCode::Enter
            },
        );
        assert!(app.tools_view.declared.install_preview.is_none());
        if edit {
            assert!(app.tools_view.declaration_open);
            assert_eq!(app.tools_view.declaration.fields[0], "a");
        } else {
            assert!(app.tools_view.declared_details);
        }
        assert_eq!(f.calls(), "Q");
    }
}
#[test]
fn review_help_dry_run_and_shrink_keep_the_real_approval_boundary() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    let Some(Task::ToolsCheckPrepare(mut inputs)) = key(&mut app, KeyCode::Char('c')) else {
        panic!("Check")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::ToolsCheckPrepare(inputs));
    key(&mut app, KeyCode::F(1));
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared.check_preview.is_some() && f.calls().is_empty());
    app.dry_run = true;
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    app.dry_run = false;
    app.resize(47, 13);
    assert!(app.tools_view.declared.check_preview.is_none());
    app.resize(80, 24);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(app.tools_view.declared_details && f.calls().is_empty());
    check(&f, &mut app);
    let task = key(&mut app, KeyCode::Char('i')).unwrap();
    run(&f, &mut app, task);
    key(&mut app, KeyCode::F(1));
    assert!(key(&mut app, KeyCode::Char('y')).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(app.tools_view.declared.install_preview.is_some());
    app.resize(47, 13);
    app.resize(80, 24);
    assert!(app.tools_view.declared.install_preview.is_none() && f.calls() == "Q");
}
#[test]
fn refresh_invalidates_changed_declarations_and_late_reviews_never_reopen_after_navigation() {
    let f = Fixture::new();
    let mut app = app(&f, false);
    check(&f, &mut app);
    let path = f.repo.join("dort.toml");
    std::fs::write(
        &path,
        format!("{}\n# changed\n", std::fs::read_to_string(&path).unwrap()),
    )
    .unwrap();
    run(&f, &mut app, Task::Refresh);
    assert!(app.tools_view.declared.checked.is_none());
    assert_eq!(f.calls(), "Q");
    let Some(Task::ToolsCheckPrepare(mut inputs)) = key(&mut app, KeyCode::Char('c')) else {
        panic!("Check")
    };
    inputs.search_dirs = vec![f.bin.clone()];
    let output = actions::perform_scoped(
        Task::ToolsCheckPrepare(inputs),
        &f.host,
        Some(f.repo.clone()),
        &[],
        |_| Ok(()),
    )
    .unwrap();
    app.activate(Action::Destination(Tab::Git));
    app.complete(Ok(output));
    assert!(app.tools_view.declared.check_preview.is_none() && f.calls() == "Q");
}
#[test]
fn combined_failure_keeps_prior_results_and_does_not_replay_or_start_later_items() {
    let f = Fixture::new();
    std::fs::write(f.host.home.join("fail-a"), "fixture").unwrap();
    let mut app = app(&f, false);
    check(&f, &mut app);
    let task = key(&mut app, KeyCode::Char('i')).unwrap();
    run(&f, &mut app, task);
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, task);
    let result = app.tools_view.declared.installed.as_ref().unwrap();
    assert!(!result.succeeded());
    assert_eq!(result.not_started, vec!["b"]);
    let calls = f.calls();
    assert!(calls.contains('A') && !calls.contains('B'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    assert_eq!(f.calls(), calls);
}
#[test]
fn declared_workflow_gallery_export_probe() {
    let Ok(directory) = std::env::var("DORT_TUI_GALLERY_DIR") else {
        return;
    };
    let path = std::path::PathBuf::from(directory);
    assert!(path.is_absolute() && path.canonicalize().unwrap() == path);
    let allowed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../temp")
        .canonicalize()
        .unwrap();
    assert!(path.starts_with(&allowed) && path != allowed);
    let f = Fixture::new();
    let mut app = app(&f, false);
    let mut output = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>Tools workflow</title><style>body{background:#10141c;color:#e6edf3;padding:24px;font:14px monospace}pre{line-height:1.35;overflow:auto;border:1px solid #46556b;padding:8px}</style><h1>Declaration-led Tools</h1><p>Actual cells, disposable fixtures and fake providers. Human visual review remains required.</p>",
    );
    for stage in [
        "Declared tools",
        "Selected tool",
        "Check review",
        "Missing tools",
        "Install review",
        "Install results",
        "Installation history",
        "Tool settings",
        "Removal review",
    ] {
        match stage {
            "Selected tool" => {
                key(&mut app, KeyCode::Enter);
            }
            "Check review" => {
                let Some(Task::ToolsCheckPrepare(mut inputs)) = key(&mut app, KeyCode::Char('c'))
                else {
                    panic!("Check")
                };
                inputs.search_dirs = vec![f.bin.clone()];
                run(&f, &mut app, Task::ToolsCheckPrepare(inputs));
            }
            "Missing tools" | "Install results" => {
                let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
                run(&f, &mut app, task);
            }
            "Install review" => {
                key(&mut app, KeyCode::Enter);
                let task = key(&mut app, KeyCode::Char('i')).unwrap();
                run(&f, &mut app, task);
            }
            "Installation history" => {
                key(&mut app, KeyCode::Enter);
                let task = key(&mut app, KeyCode::Char('3')).unwrap();
                run(&f, &mut app, task);
            }
            "Tool settings" => {
                key(&mut app, KeyCode::Esc);
                super::tools_tests::settings(&f, &mut app);
            }
            "Removal review" => {
                key(&mut app, KeyCode::Esc);
                let task = key(&mut app, KeyCode::Char('d')).unwrap();
                run(&f, &mut app, task);
            }
            _ => {}
        }
        for (w, h) in [(48, 14), (80, 24), (140, 40)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            terminal
                .draw(|frame| super::views::draw(frame, &app))
                .unwrap();
            output.push_str(&format!("<h2>{stage} — {w}×{h}</h2>"));
            output.push_str(&super::design_system_tests::html(
                terminal.backend().buffer(),
            ));
        }
    }
    let discovered = Fixture::new();
    discovered.program(
        "brew",
        "printf '{\"formulae\":[{\"name\":\"observed\",\"full_name\":\"observed\",\"tap\":\"homebrew/core\",\"installed\":[{\"version\":\"1.2.3\"}]}]}'",
    );
    let mut discovery = super::tools_tests::app(&discovered, false);
    let Some(Task::ToolsInstalledPrepare(mut inputs)) = discovery.activate(Action::ToolsInstalled)
    else {
        panic!("Installed packages")
    };
    inputs.search_dirs = vec![discovered.bin.clone()];
    run(
        &discovered,
        &mut discovery,
        Task::ToolsInstalledPrepare(inputs),
    );
    for stage in [
        "Inspection review",
        "Installed packages",
        "Selected package",
        "Prefilled declaration",
        "Seeded declaration review",
    ] {
        match stage {
            "Installed packages" => {
                let task = super::tests::approve_ready(&mut discovery, 80, 24).unwrap();
                run(&discovered, &mut discovery, task);
            }
            "Selected package" => {
                key(&mut discovery, KeyCode::Enter);
            }
            "Prefilled declaration" => {
                key(&mut discovery, KeyCode::Char('a'));
            }
            "Seeded declaration review" => {
                discovery.tools_view.declaration.fields[0] = "observed".into();
                let task = key(&mut discovery, KeyCode::Enter).unwrap();
                run(&discovered, &mut discovery, task);
            }
            _ => {}
        }
        for (w, h) in [(48, 14), (80, 24), (140, 40)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            terminal
                .draw(|frame| super::views::draw(frame, &discovery))
                .unwrap();
            output.push_str(&format!("<h2>{stage} — {w}×{h}</h2>"));
            output.push_str(&super::design_system_tests::html(
                terminal.backend().buffer(),
            ));
        }
    }
    let mut blocked = super::app::App::new(false);
    let error = dort_core::Error::RecoveryRequired(Box::new(dort_core::journal::WriteBlocker {
        transaction: dort_core::journal::Diagnosis {
            repository_id: "b".repeat(64),
            transaction_id: "c".repeat(64),
            phase: Some(dort_core::journal::Phase::Preparing),
            journal_schema: Some(6),
            valid_checkpoints: 1,
            summary: None,
            actions: Default::default(),
            problem: None,
        },
        repository_root: Some("/synthetic/earlier-repository".into()),
    }));
    blocked.complete(super::actions::present(Err(error)));
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|frame| super::views::draw(frame, &blocked))
            .unwrap();
        output.push_str(&format!("<h2>Blocked earlier operation — {w}×{h}</h2>"));
        output.push_str(&super::design_system_tests::html(
            terminal.backend().buffer(),
        ));
    }
    use std::io::Write;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path.join("declared-tools.html"))
        .unwrap()
        .write_all(output.as_bytes())
        .unwrap();
}

#[test]
fn managed_prerequisites_route_to_environment_without_running_tools_or_files() {
    let f = Fixture::new();
    f.program(
        "brew",
        include_str!("../../../tests/support/environment-brew.sh"),
    );
    std::fs::write(
        f.repo.join("dort.toml"),
        include_str!("../../../tests/support/environment.toml"),
    )
    .unwrap();
    std::fs::write(f.repo.join("settings"), "editor settings\n").unwrap();
    let mut app = app(&f, false);
    key(&mut app, KeyCode::Char('f'));
    let go = |app: &mut super::app::App| {
        let task = super::tests::click_label(app, 48, 14, "w Env plan").unwrap();
        assert!(matches!(task, Task::Environment { resume: false, .. }));
        run(&f, app, task);
        assert!(app.preview.as_ref().unwrap().text.contains("Requires: b"));
        assert!(super::tests::has_action(app, "Back"));
        assert!(super::tests::approve_ready(app, 48, 14).is_none());
        assert!(f.calls().is_empty());
        assert!(!f.host.home.join(".editor").exists());
        key(app, KeyCode::Esc);
    };
    go(&mut app);
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run(&f, &mut app, task);
    assert!(app.preview.as_ref().unwrap().pending.blocked());
    go(&mut app);
    assert!(render(&app, 140, 40).contains("Files / Managed"));
}

#[test]
fn environment_check_populates_tools_without_another_query() {
    let f = Fixture::new();
    std::fs::write(f.host.home.join("a"), "installed").unwrap();
    let mut app = app(&f, false);
    assert!(render(&app, 140, 40).contains("Not checked"));

    key(&mut app, KeyCode::Char('o'));
    let plan = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, plan);
    let Some(Task::EnvironmentCheck {
        mut detection,
        resume,
    }) = key(&mut app, KeyCode::Char('c'))
    else {
        panic!("Check environment")
    };
    detection.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::EnvironmentCheck { detection, resume });
    assert!(f.calls().is_empty());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert_eq!(f.calls(), "Q");

    key(&mut app, KeyCode::Esc);
    assert!(key(&mut app, KeyCode::Char('t')).is_none());
    let tools = render(&app, 140, 40);
    assert!(tools.contains("Tools / Declared tools"));
    assert!(tools.contains("1 missing"), "{tools}");
    assert!(
        tools
            .lines()
            .any(|line| line.contains("Reported versions") && line.contains("1.2.3")),
        "{tools}"
    );
    assert!(!tools.contains("Not checked"), "{tools}");
    assert_eq!(f.calls(), "Q");

    key(&mut app, KeyCode::Char('o'));
    let revisit = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, revisit);
    assert!(!app.preview.as_ref().unwrap().text.contains("a: Unknown"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('t'));
    let mut reopened = super::tools_tests::app(&f, false);
    key(&mut reopened, KeyCode::Char('o'));
    let fresh = key(&mut reopened, KeyCode::Char('3')).unwrap();
    run(&f, &mut reopened, fresh);
    assert!(
        reopened
            .preview
            .as_ref()
            .unwrap()
            .text
            .contains("a: Unknown")
    );
    assert_eq!(f.calls(), "Q");

    let install = key(&mut app, KeyCode::Char('i')).unwrap();
    run(&f, &mut app, install);
    assert!(render(&app, 140, 40).contains("1 ready to install in this review"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert_eq!(f.calls(), "Q");
    key(&mut app, KeyCode::Esc);

    let path = f.repo.join("dort.toml");
    std::fs::write(
        &path,
        format!("{}\n# changed\n", std::fs::read_to_string(&path).unwrap()),
    )
    .unwrap();
    let refresh = app.activate(Action::Refresh).unwrap();
    run(&f, &mut app, refresh);
    assert!(render(&app, 140, 40).contains("Not checked"));
    assert_eq!(f.calls(), "Q");
}

#[test]
fn environment_results_style_short_and_long_step_ids_as_fields() {
    use super::design_tests::buffer;
    use crate::tui::appearance::INK;
    use ratatui::style::Modifier;

    let f = Fixture::new();
    let ids = ["short-config", "long-configuration-mapping-name"];
    let mut manifest = String::from("schema = 1\n");
    for id in ids {
        std::fs::write(f.repo.join(id), "settings\n").unwrap();
        manifest.push_str(&format!(
            "\n[[files]]\nid = '{id}'\nsource = '{id}'\ntarget = '~/.{id}'\nmode = 'link'\n"
        ));
    }
    std::fs::write(f.repo.join("dort.toml"), manifest).unwrap();
    let mut app = app(&f, false);
    key(&mut app, KeyCode::Char('o'));
    let plan = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, plan);
    let approved = super::tests::approve_ready(&mut app, 150, 40).unwrap();
    run(&f, &mut app, approved);

    let styled = buffer(&app, 150, 40);
    for id in ids {
        let (row, text) = styled
            .content
            .chunks(150)
            .map(|row| {
                (
                    row,
                    row.iter().map(|cell| cell.symbol()).collect::<String>(),
                )
            })
            .find(|(_, text)| {
                text.trim_start().starts_with(id) && text.trim_end().ends_with("Confirmed")
            })
            .unwrap_or_else(|| panic!("missing Confirmed row for {id}"));
        let label = text[..text.find(id).unwrap()].chars().count();
        for cell in &row[label..label + id.len()] {
            assert_eq!((cell.fg, cell.modifier), (LABEL, Modifier::BOLD), "{id}");
        }
        let value = text[..text.find("Confirmed").unwrap()].chars().count();
        for cell in &row[value..value + "Confirmed".len()] {
            assert_eq!((cell.fg, cell.modifier), (INK, Modifier::empty()), "{id}");
        }
        assert!(text.split_whitespace().eq([id, "Confirmed"]), "{text}");
    }
}

#[test]
fn environment_run_batches_installed_tools_before_linking() {
    let f = Fixture::new();
    std::fs::write(
        f.repo.join("dort.toml"),
        include_str!("../../../tests/support/environment.toml"),
    )
    .unwrap();
    std::fs::write(f.repo.join("settings"), "editor settings\n").unwrap();
    for tool in ["a", "b"] {
        std::fs::write(f.host.home.join(tool), "installed").unwrap();
    }
    let mut app = app(&f, false);
    key(&mut app, KeyCode::Char('o'));
    let plan = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, plan);
    let Some(Task::EnvironmentCheck {
        mut detection,
        resume,
    }) = key(&mut app, KeyCode::Char('c'))
    else {
        panic!("Check environment")
    };
    detection.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::EnvironmentCheck { detection, resume });
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    let check_calls = f.calls();
    assert_eq!(check_calls, "Q");
    super::tools_tests::done(&mut app);

    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    let record = dort_core::environment::Run::latest(&f.host, &f.repo)
        .unwrap()
        .unwrap();
    assert!(record.complete(), "{}", record.human());
    assert_eq!(
        std::fs::read_link(f.host.home.join(".editor")).unwrap(),
        f.repo.join("settings")
    );
    assert_eq!(f.calls().strip_prefix(&check_calls), Some("QQ"));
}

fn stopped_environment_run_fixture() -> (Fixture, super::app::App) {
    let f = Fixture::new();
    f.program(
        "brew",
        include_str!("../../../tests/support/environment-brew.sh"),
    );
    std::fs::write(
        f.repo.join("dort.toml"),
        include_str!("../../../tests/support/environment.toml"),
    )
    .unwrap();
    std::fs::write(f.repo.join("settings"), "editor settings\n").unwrap();
    std::fs::write(f.host.home.join("fail-b"), "").unwrap();
    let mut app = app(&f, false);
    key(&mut app, KeyCode::Char('o'));
    let task = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, task);
    let Some(Task::EnvironmentCheck {
        mut detection,
        resume,
    }) = key(&mut app, KeyCode::Char('c'))
    else {
        panic!("Check environment")
    };
    detection.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::EnvironmentCheck { detection, resume });
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert!(app.result.visible);
    assert!(!f.host.home.join(".editor").exists());
    (f, app)
}
fn blocked_environment_plan_fixture() -> (Fixture, super::app::App) {
    let (f, mut app) = stopped_environment_run_fixture();
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(!app.result.visible);

    let task = key(&mut app, KeyCode::Char('3')).unwrap();
    assert!(matches!(task, Task::Environment { resume: false, .. }));
    run(&f, &mut app, task);
    let blocked = render(&app, 300, 50);
    assert!(
        blocked.contains("The previous environment run did not finish"),
        "{blocked}"
    );
    assert!(!blocked.contains("e Environment run"), "{blocked}");
    assert!(blocked.contains("s Review resume"), "{blocked}");
    assert!(blocked.contains("x Review abandon"), "{blocked}");
    let actions = super::workbench::actions(&app);
    assert!(
        actions.iter().any(|action| {
            action.key == "s"
                && action.label == "Review resume"
                && matches!(
                    action.target,
                    super::input::Target::Action(Action::EnvironmentResume)
                )
        }),
        "missing Review resume action"
    );
    assert!(
        actions.iter().any(|action| {
            action.key == "x"
                && action.label == "Review abandon"
                && matches!(
                    action.target,
                    super::input::Target::Action(Action::EnvironmentAbandon)
                )
        }),
        "missing Review abandon action"
    );
    assert!(
        !actions.iter().any(|action| action.key == "e"),
        "unexpected e action"
    );
    (f, app)
}

#[test]
fn blocked_environment_plan_offers_direct_review_resume() {
    let (f, mut app) = blocked_environment_plan_fixture();
    let task = key(&mut app, KeyCode::Char('s')).unwrap();
    assert!(matches!(task, Task::Environment { resume: true, .. }));
    run(&f, &mut app, task);
    assert!(super::tests::approve_ready(&mut app, 80, 24).is_none());
    let Some(Task::EnvironmentCheck {
        mut detection,
        resume,
    }) = key(&mut app, KeyCode::Char('c'))
    else {
        panic!("Check environment")
    };
    detection.search_dirs = vec![f.bin.clone()];
    run(&f, &mut app, Task::EnvironmentCheck { detection, resume });
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert_eq!(
        std::fs::read_link(f.host.home.join(".editor")).unwrap(),
        f.repo.join("settings")
    );
    assert_eq!(
        f.calls().chars().filter(|c| *c != 'Q').collect::<String>(),
        "AB"
    );
}

#[test]
fn stopped_environment_run_can_be_abandoned_from_blocked_resume() {
    let (f, mut app) = stopped_environment_run_fixture();
    let result = render(&app, 150, 35);
    assert!(result.contains("s Review resume"), "{result}");
    assert!(result.contains("x Review abandon"), "{result}");
    let calls = f.calls();
    let manifest = f.repo.join("dort.toml");
    std::fs::write(
        &manifest,
        format!(
            "{}\n# edited after stopping\n",
            std::fs::read_to_string(&manifest).unwrap()
        ),
    )
    .unwrap();
    let resume = key(&mut app, KeyCode::Char('s')).unwrap();
    run(&f, &mut app, resume);
    let blocked = render(&app, 150, 35);
    assert!(
        blocked.contains("The manifest or active profiles changed"),
        "{blocked}"
    );
    assert!(blocked.contains("x Review abandon"), "{blocked}");
    assert!(!blocked.contains("s Review resume"), "{blocked}");
    assert!(super::tests::approve_ready(&mut app, 80, 24).is_none());
    let abandon = key(&mut app, KeyCode::Char('x')).unwrap();
    run(&f, &mut app, abandon);
    assert!(render(&app, 120, 30).contains("Keep the old record"));
    let latest = || {
        dort_core::environment::Run::latest(&f.host, &f.repo)
            .unwrap()
            .unwrap()
    };
    assert!(!latest().abandoned());
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    assert!(latest().abandoned());
    assert_eq!(f.calls(), calls);
    assert!(f.host.home.join("a").is_file());
    assert!(!f.host.home.join(".editor").exists());
}
#[test]
fn blocked_environment_plan_abandons_and_refreshes() {
    let (f, mut app) = blocked_environment_plan_fixture();
    let task = key(&mut app, KeyCode::Char('x')).unwrap();
    assert!(matches!(task, Task::EnvironmentAbandon(_)));
    assert!(app.preview.is_none());
    run(&f, &mut app, task);
    assert!(matches!(
        app.preview.as_ref().map(|preview| &preview.pending),
        Some(super::actions::Pending::EnvironmentAbandon(_))
    ));
    let abandon = render(&app, 100, 30);
    assert!(abandon.contains("Keep the old record"), "{abandon}");
    let task = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    assert!(matches!(task, Task::Execute(_)));
    run(&f, &mut app, task);
    let result = render(&app, 100, 30);
    assert!(
        result.contains("Environment run abandoned. Completed effects were kept."),
        "{result}"
    );
    assert!(result.contains("Enter Done"), "{result}");
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(!app.result.visible);
    assert!(app.preview.is_none(), "stale blocked preview returned");

    let task = key(&mut app, KeyCode::Char('3')).unwrap();
    assert!(matches!(task, Task::Environment { resume: false, .. }));
    run(&f, &mut app, task);
    let refreshed = render(&app, 300, 50);
    assert!(
        !refreshed.contains("The previous environment run did not finish"),
        "{refreshed}"
    );
    assert!(
        refreshed.contains("The last tool check cannot be reused after an abandoned run")
            && refreshed.contains("Run Environment check again"),
        "{refreshed}"
    );
}

#[test]
fn environment_review_and_resume_check_tools_before_touching_editor() {
    let f = Fixture::new();
    f.program(
        "brew",
        include_str!("../../../tests/support/environment-brew.sh"),
    );
    std::fs::write(
        f.repo.join("dort.toml"),
        include_str!("../../../tests/support/environment.toml"),
    )
    .unwrap();
    std::fs::write(f.repo.join("settings"), "editor settings\n").unwrap();
    std::fs::write(f.host.home.join("fail-b"), "").unwrap();
    let mut app = app(&f, false);
    let check = |app: &mut super::app::App, keyboard| {
        assert!(render(app, 80, 24).contains("c Check environment"));
        let task = if keyboard {
            key(app, KeyCode::Char('c'))
        } else {
            super::tests::click_label(app, 80, 24, "c Check environment")
        };
        let Some(Task::EnvironmentCheck {
            mut detection,
            resume,
        }) = task
        else {
            panic!("environment check")
        };
        detection.search_dirs = vec![f.bin.clone()];
        let tab = app.tab;
        run(&f, app, Task::EnvironmentCheck { detection, resume });
        assert!(matches!(
            app.preview.as_ref().map(|p| &p.pending),
            Some(super::actions::Pending::FullCheck(_))
        ));
        assert!(app.tab == tab);
        assert!(super::tests::has_action(app, "Back"));
        assert_style(
            &buffer(app, 180, 24),
            "Check environment",
            HEADING,
            Modifier::BOLD,
        );
        assert!(key(app, KeyCode::Enter).is_none());
        let approved = super::tests::approve_ready(app, 80, 24).unwrap();
        run(&f, app, approved);
        assert!(matches!(
            app.preview.as_ref().map(|p| &p.pending),
            Some(super::actions::Pending::Environment(_))
        ));
        let finished = render(app, 100, 30);
        assert!(finished.contains("Check environment"), "{finished}");
        assert!(finished.contains("Finished"), "{finished}");
        assert!(finished.contains("Actions"), "{finished}");
        assert!(finished.contains("Enter Done"), "{finished}");
        assert!(
            finished
                .contains("Environment check complete. Choose Done to review the refreshed plan."),
            "{finished}"
        );
        assert!(
            !finished.contains("Review environment") && !finished.contains("Environment plan"),
            "final result must win over the refreshed preview: {finished}"
        );
        assert!(key(app, KeyCode::Enter).is_none());
        assert!(!app.result.visible && app.preview.is_some());
        let revealed = render(app, 150, 30);
        assert!(
            revealed.contains("Review environment"),
            "Done reveals the refreshed environment plan: {revealed}"
        );
    };
    key(&mut app, KeyCode::Char('o'));
    let task = super::tests::click_label(&mut app, 100, 24, "3 Environment").unwrap();
    run(&f, &mut app, task);
    assert!(!super::tests::has_action(&app, "Back"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(render(&app, 80, 24).contains("Repository details"));
    let task = key(&mut app, KeyCode::Char('3')).unwrap();
    run(&f, &mut app, task);

    use super::design_tests::{assert_style, buffer};
    use ratatui::style::{Color, Modifier};
    let preview = app.preview.as_ref().unwrap();
    let screen = render(&app, 300, 50);
    for line in preview.text.lines().filter(|line| !line.is_empty()) {
        assert!(screen.contains(line), "missing environment line: {line}");
    }
    let styled = buffer(&app, 300, 50);
    assert_style(&styled, "Environment plan", HEADING, Modifier::BOLD);
    assert_style(&styled, "1. a:", LABEL, Modifier::BOLD);
    assert_style(&styled, "Repository:", QUIET, Modifier::empty());
    assert_style(&styled, "Blocked:", BLOCKER, Modifier::BOLD);
    let original = app.appearance;
    app.appearance = super::appearance::Appearance::classify(Some("vt100"), None, None, None, None);
    let mono = buffer(&app, 300, 50);
    assert_style(
        &mono,
        "Environment plan",
        Color::Reset,
        Modifier::BOLD | Modifier::UNDERLINED,
    );
    assert_style(&mono, "Blocked:", Color::Reset, Modifier::BOLD);
    app.appearance = original;
    assert!(f.calls().is_empty());
    check(&mut app, true);
    assert_eq!(f.calls(), "Q");
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    let mut screen = String::new();
    for _ in 0..8 {
        screen.push_str(&super::tests::render(&app, 100, 26));
        app.key(super::tests::key(KeyCode::PageDown), 100, 26);
    }
    app.key(super::tests::key(KeyCode::Home), 100, 26);
    let field = |screen: &str, label: &str, value: &str| {
        screen.lines().any(|line| {
            line.split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|window| window == [label, value])
        })
    };
    assert!(field(&screen, "a", "Confirmed"), "{screen}");
    assert!(field(&screen, "b", "Uncertain"), "{screen}");
    assert!(field(&screen, "editor", "Pending"), "{screen}");
    assert!(
        screen.contains("could not confirm the package was installed"),
        "{screen}"
    );
    assert!(!f.host.home.join(".editor").exists());
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('r'));
    let task = super::tests::click_label(&mut app, 100, 24, "e Environment run").unwrap();
    run(&f, &mut app, task);
    let record = render(&app, 100, 24);
    assert!(record.contains("Latest environment run"), "{record}");
    assert!(field(&record, "a", "Confirmed"), "{record}");
    assert!(field(&record, "b", "Uncertain"), "{record}");
    assert!(field(&record, "editor", "Pending"), "{record}");
    assert!(
        record.contains("could not confirm the package was installed"),
        "{record}"
    );
    assert!(record.contains("s Review resume"), "{record}");
    assert!(record.contains("x Review abandon"), "{record}");
    let task = super::tests::click_label(&mut app, 80, 24, "s Review resume").unwrap();
    run(&f, &mut app, task);
    assert!(super::tests::approve_ready(&mut app, 80, 24).is_none());
    check(&mut app, false);
    let approved = super::tests::approve_ready(&mut app, 80, 24).unwrap();
    run(&f, &mut app, approved);
    let screen = super::tests::render(&app, 100, 26);
    assert!(field(&screen, "editor", "Confirmed"), "{screen}");
    assert_eq!(
        std::fs::read_link(f.host.home.join(".editor")).unwrap(),
        f.repo.join("settings")
    );
    assert_eq!(
        f.calls().chars().filter(|c| *c != 'Q').collect::<String>(),
        "AB"
    );
}
