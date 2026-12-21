use super::{Fixture, KeyCode, Task, fs, key, render};
use crate::tui::tests::click_label;

#[test]
fn seeded_tool_id_normalizes_package_while_package_stays_exact() {
    use crate::services::installed_tools::Seed;
    use crate::tui::tool_declaration::State;
    use dort_core::tools::inspection::Query;

    let seed = |query, package: &str| Seed {
        query,
        package: package.into(),
        version: "1.0.0".into(),
        runtime: None,
    };
    let mut brew = State::default();
    brew.seed_installed(seed(Query::BrewFormulae, "python@3.15"));
    assert_eq!(brew.fields[0], "python-3.15");
    assert_eq!(brew.fields[4], "python@3.15");

    let mut npm = State::default();
    npm.seed_installed(seed(Query::NpmGlobals, "@scope/name"));
    assert_eq!(npm.fields[0], "scope-name");
    assert_eq!(npm.fields[4], "@scope/name");

    let mut blank = State::default();
    blank.seed_installed(seed(Query::BrewFormulae, "@@"));
    assert_eq!(blank.fields[0], "");
    assert_eq!(blank.fields[4], "@@");
}

#[test]
fn focused_choice_action_hints_space_and_keeps_enter_for_review() {
    use crate::tui::{
        app::{App, Tab},
        configuration::{Draft, Kind},
        shell::{AdoptionDraft, Form, Overlay},
        workbench,
    };

    fn check(app: &mut App, review: &str) {
        let screen = render(app, 160, 40);
        let (shown, _) = workbench::strip_actions(app, 160);
        let actions: Vec<_> = shown.iter().map(|a| (a.key, a.label)).collect();
        let choice = shown
            .iter()
            .find(|action| action.label == "Choose profiles")
            .unwrap_or_else(|| panic!("choice action missing from {actions:?}\n{screen}"));
        assert_eq!(choice.key, "Space");
        assert!(
            shown
                .iter()
                .any(|action| action.key == "Enter" && action.label == review),
            "review action missing from {actions:?}\n{screen}"
        );
        assert!(click_label(app, 160, 40, "Choose profiles").is_none());
        assert!(app.choice.is_some());
    }

    let f = Fixture::new();
    let mut declaration = f.app(false);
    declaration.tools_view.declaration.focus = 1;
    check(&mut declaration, "Review declaration");

    let mut adopt = App::new(false);
    adopt.shell.overlay = Some(Overlay::Form(Form::Adopt));
    crate::tui::tests::focus_form(&mut adopt);
    adopt.shell.adoption.focused = AdoptionDraft::PROFILES_FIELD;
    check(&mut adopt, "Review read-only preview");

    let mut mapping = App::new(false);
    mapping.tab = Tab::Files;
    mapping.shell.overlay = Some(Overlay::Form(Form::Configure));
    let mut draft = Draft::new(Kind::File, None, None);
    draft.focus_at(3);
    mapping.shell.configuration = Some(draft);
    crate::tui::tests::focus_form(&mut mapping);
    check(&mut mapping, "Review changes");
}
#[test]
fn provider_dropdown_opens_by_click_or_space_and_enter_reviews() {
    let f = Fixture::new();
    let original = fs::read(f.repo.join("dort.toml")).unwrap();
    let mut app = f.app(false);

    assert!(click_label(&mut app, 80, 24, "[Homebrew ▾]").is_none());
    let choices = render(&app, 80, 24);
    assert!(choices.contains("CHOICE") && choices.contains("npm"));
    assert!(click_label(&mut app, 80, 24, "npm").is_none());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    for arrow in [KeyCode::Left, KeyCode::Right] {
        assert!(key(&mut app, arrow).is_none());
        let screen = render(&app, 80, 24);
        assert!(!screen.contains("CHOICE"), "{screen}");
    }
    assert!(key(&mut app, KeyCode::Char(' ')).is_none());
    assert!(render(&app, 80, 24).contains("CHOICE"));
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(render(&app, 80, 24).contains("[npm ▾] Space"));
    assert!(key(&mut app, KeyCode::Char(' ')).is_none());
    assert!(key(&mut app, KeyCode::Home).is_none());
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("[Homebrew ▾] Space"));
    assert!(matches!(
        key(&mut app, KeyCode::Enter),
        Some(Task::ToolDeclaration(_))
    ));
    assert!(app.preview.is_none() && app.result.receipt.is_none());
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), original);
    assert!(matches!(
        click_label(&mut app, 80, 24, "Review declaration"),
        Some(Task::ToolDeclaration(_))
    ));
}

fn provider(app: &mut super::App, field: usize, row: usize) {
    app.tools_view.declaration.focus = field;
    assert!(key(app, KeyCode::Char(' ')).is_none());
    assert!(app.choice.is_some());
    assert!(key(app, KeyCode::Home).is_none());
    for _ in 0..row {
        assert!(key(app, KeyCode::Down).is_none());
    }
    assert!(key(app, KeyCode::Enter).is_none());
    assert!(app.choice.is_none());
    assert_eq!(app.tools_view.declaration.focus, field);
}

#[test]
fn provider_choices_retain_independent_even_empty_drafts_without_execution() {
    let f = Fixture::new();
    let mut app = f.app(false);
    let original = fs::read(f.repo.join("dort.toml")).unwrap();
    app.tools_view.declaration.fields[4].clear();
    provider(&mut app, 3, 1);
    assert_eq!(app.tools_view.declaration.fields[3], "npm");
    assert!(app.tools_view.declaration.controls().contains(&6));
    app.tools_view.declaration.fields[4] = "example-cli".into();
    app.tools_view.declaration.fields[5] = "1.2.3".into();
    app.tools_view.declaration.fields[6] = "node-runtime".into();
    provider(&mut app, 3, 0);
    assert_eq!(app.tools_view.declaration.fields[3], "brew");
    assert_eq!(app.tools_view.declaration.fields[4], "");
    app.tools_view.declaration.fields[4] = "node".into();
    provider(&mut app, 3, 1);
    assert_eq!(
        &app.tools_view.declaration.fields[4..7],
        &["example-cli", "1.2.3", "node-runtime"]
    );
    provider(&mut app, 3, 0);
    assert_eq!(app.tools_view.declaration.fields[4], "node");
    provider(&mut app, 3, 1);
    let fields = app.tools_view.declaration.fields.clone();
    assert!(key(&mut app, KeyCode::F(3)).is_none());
    assert!(
        app.tools_view.declaration_open,
        "F3 has no alternate declaration mode"
    );
    assert_eq!(app.tools_view.declaration.fields, fields);
    assert!(key(&mut app, KeyCode::F(4)).is_none());
    assert!(app.tools_view.declaration.controls().contains(&2));
    assert!(key(&mut app, KeyCode::F(4)).is_none());
    assert!(!app.tools_view.declaration.controls().contains(&2));
    assert!(app.preview.is_none() && app.result.receipt.is_none());
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), original);
}
