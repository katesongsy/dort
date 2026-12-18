#[path = "generated/deployment.rs"]
mod deployment;
#[path = "generated/template_files.rs"]
mod template_files;

use super::input::Target;
use super::{
    actions::{Task, perform},
    app::{App, Tab},
    tests::{click_label, destination, key, render, target_position},
};
use dort_core::{
    context::HostContext,
    platform::{Architecture, Platform},
};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::fs;

#[test]
fn generated_template_preview_opens_by_key_and_click_and_scrolls_without_approval() {
    for (width, height) in [(48, 14), (80, 24), (120, 32)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        let home = root.join("home");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&home).unwrap();
        let host = HostContext::new(
            home.clone(),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        let manifest = format!(
            r#"schema = 1
[[files]]
id = "editor-settings"
mode = "template"
source = "editor.tmpl"
target = "~/settings"
inputs = {{ theme = "dark", padding = "{}" }}
"#,
            "\\n".repeat(14_000)
        );
        fs::write(repo.join("dort.toml"), &manifest).unwrap();
        let template = "theme={{ theme }}\n{{ padding }}{{ padding }}{{ padding }}{{ padding }}{{ padding }}last = \x1b[31mTAIL\n";
        fs::write(repo.join("editor.tmpl"), template).unwrap();
        fs::write(home.join("settings"), "destination-bytes-must-stay-private").unwrap();
        let label = if width < 80 {
            "Enter Preview"
        } else {
            "Preview generated file"
        };
        let mut app = App::new(false);
        app.repository = Some(repo.clone());
        let run = |app: &mut App, task| {
            app.start(false);
            app.complete_task(perform(task, &host, Some(repo.clone()), |_| Ok(())));
        };
        run(&mut app, Task::Refresh);
        destination(&mut app, Tab::Files, width, height);
        assert!(render(&app, width, height).contains("4 Generated"));
        assert!(click_label(&mut app, width, height, "4 Generated").is_none());
        let screen = render(&app, width, height);
        assert!(screen.contains(label), "{screen}");
        assert!(
            !screen.contains("Edit file mapping") && !screen.contains("Edit mapping"),
            "{screen}"
        );
        assert!(
            super::discover_content::next(&mut app).is_none(),
            "template destination must not be read"
        );
        let open = if width < 80 {
            KeyCode::Enter
        } else {
            KeyCode::Char('v')
        };
        let task = app.key(key(open), width, height).unwrap();
        assert!(matches!(task, Task::PreviewGenerated(_)));
        run(&mut app, task);
        let screen = render(&app, width, height);
        assert!(screen.contains("Generated file preview"), "{screen}");
        assert!(screen.contains("No files written."), "{screen}");
        assert!(
            !screen.contains("destination-bytes") && !screen.contains("Confirm"),
            "{screen}"
        );
        assert!(app.key(key(KeyCode::Char('y')), width, height).is_none());
        assert!(app.key(key(KeyCode::End), width, height).is_none());
        let screen = render(&app, width, height);
        assert!(
            screen.contains("last = \\u{1b}[31mTAIL") && screen.contains("End of rendered output"),
            "{screen}"
        );
        assert!(!screen.contains('\x1b'), "{screen}");
        assert!(app.key(key(KeyCode::Home), width, height).is_none());
        render(&app, width, height);
        assert!(
            app.mouse(
                MouseEvent {
                    kind: MouseEventKind::ScrollDown,
                    column: width / 2,
                    row: height / 2,
                    modifiers: KeyModifiers::NONE,
                },
                width,
                height
            )
            .is_none()
        );
        let screen = render(&app, width, height);
        assert!(
            !screen.contains("No files written."),
            "wheel should scroll:\n{screen}"
        );
        assert!(app.key(key(KeyCode::Esc), width, height).is_none());
        let task = click_label(&mut app, width, height, label).unwrap();
        run(&mut app, task);
        render(&app, width, height);
        target_position(&app, width, height, |target| matches!(target, Target::Back));
        assert!(click_label(&mut app, width, height, "Esc Back").is_none());
        assert!(render(&app, width, height).contains(label));
        assert_eq!(
            fs::read_to_string(home.join("settings")).unwrap(),
            "destination-bytes-must-stay-private"
        );
        assert_eq!(
            fs::read_to_string(repo.join("editor.tmpl")).unwrap(),
            template
        );
        assert_eq!(
            fs::read_to_string(repo.join("dort.toml")).unwrap(),
            manifest
        );
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
    }
}

struct Workshop {
    _temp: tempfile::TempDir,
    host: HostContext,
    repo: std::path::PathBuf,
    app: App,
    width: u16,
    height: u16,
}

impl Workshop {
    fn new(width: u16, height: u16) -> Self {
        use dort_core::{local::RepositoryRegistry, state::WriterLock};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        let home = root.join("home");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir(&home).unwrap();
        let host = HostContext::new(
            home,
            Some(root.join("config")),
            Some(root.join("state")),
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        fs::write(repo.join("dort.toml"), "schema = 1\n").unwrap();
        RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), &repo).unwrap();
        let mut w = Self {
            _temp: temp,
            host,
            repo,
            app: App::new(false),
            width,
            height,
        };
        w.run(Task::Refresh);
        destination(&mut w.app, Tab::Files, width, height);
        w.press(KeyCode::Char('4'));
        w
    }

    fn run(&mut self, mut task: Task) {
        loop {
            self.app.start(matches!(task, Task::Execute(_)));
            let output = perform(task, &self.host, None, |_| Ok(()));
            if let Some(next) = self.app.complete_task(output) {
                task = next;
            } else {
                break;
            }
        }
    }

    fn press(&mut self, code: KeyCode) {
        self.press_with(code, KeyModifiers::NONE);
    }

    fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let key = KeyEvent::new(code, modifiers);
        if let Some(task) = self.app.key(key, self.width, self.height) {
            self.run(task);
        }
    }

    fn click(&mut self, label: &str) {
        if let Some(task) = click_label(&mut self.app, self.width, self.height, label) {
            self.run(task);
        }
    }

    fn continue_form(&mut self) {
        if self.app.form_page().is_some() && self.app.form_has_focus() {
            self.press(KeyCode::Esc);
        }
        self.press(KeyCode::Enter);
    }

    fn paste(&mut self, text: &str) {
        self.app.paste_generated(text, self.width, self.height);
    }

    fn screen(&mut self) -> String {
        render(&self.app, self.width, self.height)
    }

    fn review(&self) -> &str {
        &self.app.preview.as_ref().expect("expected review").text
    }

    fn approve(&mut self) {
        let task = super::tests::approve_ready(&mut self.app, self.width, self.height).unwrap();
        self.run(task);
    }

    fn manifest(&self) -> String {
        fs::read_to_string(self.repo.join("dort.toml")).unwrap()
    }

    fn load_template(&mut self) {
        fs::write(self.repo.join("dort.toml"), r#"schema = 1
[[files]]
id = 'prefs'
mode = 'template'
target = '~/settings'
template = "{{ inputs.theme }} {% if host.os is defined %}{{ host.os }}{% else %}unknown{% endif %}{% if false %}{{ local.extra }}{% endif %}"
inputs = { theme = 'dark' }
"#).unwrap();
        dort_core::Manifest::parse(&self.manifest()).unwrap();
        self.run(Task::Refresh);
        assert!(self.screen().contains("prefs"));
    }
}

#[test]
fn generated_fields_own_keys_until_esc_and_continue_accepts_a_click() {
    let mut w = Workshop::new(100, 26);
    w.press(KeyCode::Char('s'));
    w.paste("prefs");
    w.press(KeyCode::Enter);
    assert!(w.screen().contains("File ID"));
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.press(KeyCode::Tab);
    w.press(KeyCode::Tab);
    w.paste("theme={{ theme }}");
    w.press(KeyCode::Enter);
    w.press(KeyCode::Char('q'));
    assert!(!w.app.should_quit());
    w.press(KeyCode::F(4));
    assert!(w.screen().contains("theme={{ theme }}"));
    assert!(!w.screen().contains("Input: theme"));
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(screen.contains("Enter Continue") && screen.contains("Tab Edit field"));
    w.paste("not inserted");
    w.press(KeyCode::Tab);
    assert!(w.screen().contains("Esc Leave field"));
    w.click("Continue");
    w.paste("dark");
    w.press(KeyCode::Enter);
    assert!(w.app.preview.is_none());
    w.press(KeyCode::Esc);
    w.press(KeyCode::Enter);
    assert!(w.review().contains("theme=dark\nq"));
    assert!(!w.review().contains("not inserted"));
}

#[test]
fn dirty_generated_inputs_guard_review_navigation_without_approving_or_leaking_keys() {
    let mut w = Workshop::new(140, 28);
    w.load_template();
    let original = w.manifest();
    w.press(KeyCode::Char('e'));
    w.continue_form();
    w.click("Input: theme");
    w.paste("g");
    w.press(KeyCode::Esc);
    w.press(KeyCode::Enter);
    let review = w.review().to_owned();
    assert!(review.contains("darkg"));
    w.press(KeyCode::Char('g'));
    assert!(w.screen().contains("Destination: Git: Status"));
    w.press(KeyCode::Char('y'));
    w.press(KeyCode::Char('t'));
    assert!(w.screen().contains("Destination: Git: Status"));
    assert_eq!(w.manifest(), original);
    w.click("Enter Keep editing");
    assert_eq!(w.review(), review);
    w.click("  Tools");
    assert!(w.screen().contains("Destination: Tools"));
    w.press(KeyCode::Esc);
    assert_eq!(w.review(), review);
    w.click("1 Managed");
    assert!(w.screen().contains("Destination: Files / Managed"));
    w.press(KeyCode::Esc);
    assert_eq!(w.review(), review);
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("darkg"));
    w.press(KeyCode::Char('d'));
    assert!(w.screen().contains("darkg"));
    w.press(KeyCode::Enter);
    w.click("3 Ignored paths");
    assert!(w.screen().contains("Destination: Manage ignored paths"));
    w.click("d Discard");
    assert!(w.app.preview.is_none());
    assert!(w.screen().contains("Files / Manage ignored paths"));
    assert_eq!(w.manifest(), original);
}

#[test]
fn dirty_generated_template_guards_another_workflow_and_quit_but_not_overlays() {
    let mut w = Workshop::new(100, 26);
    w.press(KeyCode::Char('s'));
    w.paste("prefs");
    w.press_with(KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert!(
        w.screen()
            .contains("Destination: Create/attach local repository")
    );
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("prefs"));
    w.press(KeyCode::F(1));
    assert!(w.screen().contains("Generated file draft"));
    w.press(KeyCode::Esc);
    w.press(KeyCode::F(2));
    w.click("About Dort");
    w.press(KeyCode::Enter);
    assert!(w.screen().contains("About Dort"));
    assert!(!w.screen().contains("Discard unsaved changes?"));
    w.press(KeyCode::Esc);
    w.press_with(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(w.screen().contains("quit Dort?"));
    w.press(KeyCode::Enter);
    assert!(!w.app.should_quit());
    assert!(w.screen().contains("Esc Leave field"));
    w.press_with(KeyCode::Char('n'), KeyModifiers::CONTROL);
    w.press(KeyCode::Char('d'));
    assert!(w.screen().contains("Session / Create or attach repository"));
    assert!(!w.app.should_quit());

    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('s'));
    w.paste("second");
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('q'));
    assert!(w.screen().contains("quit Dort?"));
    w.press(KeyCode::Char('d'));
    assert!(w.app.should_quit());
}

#[test]
fn generated_navigation_is_clean_when_untouched_or_reverted() {
    let mut w = Workshop::new(100, 26);
    w.press(KeyCode::Char('s'));
    w.paste("a");
    w.press(KeyCode::Backspace);
    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("New generated file"));
    assert!(!w.screen().contains("File ID"));

    w.load_template();
    w.press(KeyCode::Char('e'));
    w.press(KeyCode::End);
    w.paste("b");
    w.press(KeyCode::Backspace);
    w.press(KeyCode::BackTab);
    w.paste("c");
    w.press(KeyCode::Backspace);
    w.continue_form();
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Tab);
    w.paste("d");
    w.press(KeyCode::Backspace);
    w.press(KeyCode::Tab);
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('1'));
    assert!(w.screen().contains("Files / Managed"));
    assert!(!w.screen().contains("Discard unsaved changes?"));
    w.press(KeyCode::Char('q'));
    assert!(w.app.should_quit());
}

#[test]
fn local_input_value_keeps_the_field_draft_across_back_and_review() {
    let mut w = Workshop::new(100, 26);
    w.load_template();
    fs::write(
        w.repo.join("dort.toml"),
        format!("{}local_inputs = ['extra']\n", w.manifest()),
    )
    .unwrap();
    w.run(Task::Refresh);
    w.press(KeyCode::Char('l'));
    w.press(KeyCode::Enter);
    w.paste("private value");
    w.press(KeyCode::Enter);
    assert!(w.app.preview.is_none());
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("Enter Review value"));
    w.paste("not inserted");
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("Discard unsaved changes?"));
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("private value"));
    w.press(KeyCode::Tab);
    assert!(w.screen().contains("Esc Leave field"));
    w.press(KeyCode::Esc);
    w.click("local.extra");
    w.paste(" more");
    assert!(w.screen().contains("Esc Leave field"));
    w.click("Review value");
    let review = w.review().to_owned();
    assert!(review.contains("Proposed value: \"private value more\""));
    w.app.dry_run = true;
    w.screen();
    w.press(KeyCode::End);
    w.screen();
    w.press(KeyCode::Char('y'));
    w.press(KeyCode::Char('q'));
    assert!(w.screen().contains("quit Dort?"));
    w.press(KeyCode::Esc);
    assert_eq!(w.review(), review);
    w.app.dry_run = false;
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("private value more"));
    w.press(KeyCode::Enter);
    w.click("1 Managed");
    assert!(w.screen().contains("Destination: Files / Managed"));
    w.press(KeyCode::Esc);
    assert_eq!(w.review(), review);
    w.approve();
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('1'));
    assert!(w.screen().contains("Files / Managed"));
    assert!(!w.screen().contains("Discard unsaved changes?"));
    w.press(KeyCode::Char('4'));
    w.press(KeyCode::Char('l'));
    assert!(w.screen().contains("private value more"));
    w.press(KeyCode::Enter);
    w.paste(" discard me");
    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('d'));
    assert!(w.screen().contains("private value more"));
    assert!(!w.screen().contains("discard me"));
    assert!(w.screen().contains("Enter Set value"));
}

#[test]
fn blank_repository_can_create_cancel_save_preview_and_edit_generated_template() {
    for (width, height) in [(48, 14), (120, 32)] {
        let mut w = Workshop::new(width, height);
        let blank = w.manifest();
        assert!(w.screen().contains("s New"));
        if width > 80 {
            assert!(click_label(&mut w.app, width, height, "s New generated file").is_none());
        } else {
            w.press(KeyCode::Char('s'));
        }
        let screen = w.screen();
        assert!(
            screen.contains("File ID")
                && screen.contains("Continue")
                && screen.contains(if width < 80 {
                    "Esc Unfocus"
                } else {
                    "Esc Leave field"
                })
                && !screen.contains("F4 Continue")
                && screen.contains("Template"),
            "{screen}"
        );
        assert!(
            screen.contains(if width < 80 {
                "F5 Editor"
            } else {
                "F5 Open in editor"
            }),
            "{screen}"
        );
        for c in "prefs".chars() {
            w.press(KeyCode::Char(c));
        }
        w.press(KeyCode::Tab);
        w.paste("  ~/settings ");
        w.press(KeyCode::Tab);
        w.press(KeyCode::BackTab);
        w.paste(" ");
        w.press(KeyCode::Tab);
        w.press(KeyCode::Tab);
        w.paste("{broken={{ env.HOME }}");
        w.continue_form();
        assert!(w.app.preview.is_none());
        assert!(w.screen().contains("Needs attention"));
        w.press(KeyCode::Tab);
        w.app.key(
            ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            width,
            height,
        );
        w.paste("theme=[{{ theme }}]");
        w.press(KeyCode::Enter);
        w.paste("accent=[{{ accent }}]\r\nrepeat={{ theme }}\n");
        if width > 80 {
            assert!(click_label(&mut w.app, width, height, "Continue").is_none());
        } else {
            w.continue_form();
        }
        let screen = w.screen();
        assert!(
            screen.contains("Input: accent") && screen.contains("Input: theme"),
            "{screen}"
        );
        assert_eq!(screen.matches("Input: theme").count(), 1, "{screen}");
        w.press(KeyCode::F(6));
        w.press(KeyCode::Tab);
        w.paste(" dark ");
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        w.continue_form();
        assert!(w.screen().contains(" dark"));
        w.continue_form();
        assert!(
            w.review()
                .contains("theme=[ dark ]\naccent=[]\nrepeat= dark \n"),
            "{:?}",
            w.review()
        );
        assert!(w.review().contains("Update dort.toml only"));
        assert!(!w.review().contains("Status:"));
        w.paste("y\n");
        w.press(KeyCode::Enter);
        assert_eq!(w.manifest(), blank);
        w.press(KeyCode::Esc);
        assert!(w.app.preview.is_none());
        assert!(w.screen().contains(" dark"));
        w.continue_form();
        w.approve();
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
        let saved = dort_core::Manifest::parse(&w.manifest()).unwrap();
        assert_eq!(
            saved.files[0]
                .inputs
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["accent", "theme"]
        );
        assert_eq!(saved.files[0].source, None);
        assert_eq!(saved.files[0].syntax, None);
        assert_eq!(saved.files[0].host_inputs, None);
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        assert!(w.screen().contains("Inline template in dort.toml"));
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('e'));
        assert!(w.screen().contains("Edit generated file: prefs"));
        w.press(KeyCode::End);
        w.paste("enabled=true\n");
        w.continue_form();
        w.paste("blue");
        w.continue_form();
        assert!(w.review().contains("accent=[blue]"));
        assert!(w.review().contains("enabled=true\n"));
        w.approve();
        let edited = dort_core::Manifest::parse(&w.manifest()).unwrap();
        assert_eq!(edited.files[0].id, "prefs");
        assert!(
            edited.files[0]
                .template
                .as_deref()
                .unwrap()
                .ends_with("enabled=true\n")
        );
        assert_eq!(edited.files[0].inputs["accent"], "blue");
        assert_eq!(edited.files[0].inputs["theme"], " dark ");
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
    }
}

#[test]
fn jinja_draft_reads_host_values_without_a_choice_and_saves_no_host_key() {
    for (width, height) in [(48, 14), (112, 28)] {
        let mut w = Workshop::new(width, height);
        let original = w.manifest();
        w.press(KeyCode::Char('s'));
        w.paste("prefs");
        w.press(KeyCode::Tab);
        w.paste("~/settings");
        w.press(KeyCode::Tab);
        w.press(KeyCode::Tab);
        let template = concat!(
            "theme=[{{ inputs.theme }}]\n",
            "{% if host.os == 'linux' and host.user is defined %}",
            "{% for item in [host.os, host.arch, 'fixed'] %}{{ loop.index }}={{ item }};{% endfor %}\n",
            "{% endif %}",
            "{% if false %}{{ host.hostname }}{% endif %}",
        );
        w.paste(template);
        w.continue_form();
        let screen = w.screen();
        assert!(screen.contains("Input: theme"), "{screen}");
        assert!(!screen.contains("host."), "{screen}");
        assert!(w.app.preview.is_none());
        let color = " <&>\t";
        w.paste(color);
        w.continue_form();
        assert!(w.app.preview.is_some(), "{}", w.screen());
        let expected = format!("theme=[{color}]\n1=linux;2=x86_64;3=fixed;\n");
        for text in [
            "host.os = \"linux\" (this host)",
            "host.arch = \"x86_64\" (this host)",
            "host.config_home = \"",
            "inputs.theme = \" <&>\\t\" (dort.toml)",
        ] {
            assert!(w.review().contains(text), "{:?}", w.review());
        }
        assert_eq!(w.manifest(), original);
        let target = w.host.home.join("settings");
        assert!(!target.exists());
        w.approve();
        assert!(!target.exists());
        assert!(!w.manifest().contains("host_inputs"));
        let saved = dort_core::Manifest::parse(&w.manifest()).unwrap();
        assert!(saved.files[0].host_inputs.is_none());
        assert_eq!(saved.files[0].template.as_deref(), Some(template));

        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        assert!(
            w.screen().contains("Generated file preview"),
            "{}",
            w.screen()
        );
        w.press(KeyCode::Char('R'));
        assert!(w.review().contains("host.os = \"linux\" (this host)"));
        assert!(
            w.review()
                .contains("inputs.theme = \" <&>\\t\" (dort.toml)")
        );
        w.approve();
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());

        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('e'));
        w.continue_form();
        w.app.key(
            ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            width,
            height,
        );
        w.paste("light");
        w.continue_form();
        w.approve();
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        assert!(w.screen().contains("Update available"), "{}", w.screen());
        w.press(KeyCode::Char('R'));
        assert!(w.review().contains("host.os = \"linux\" (this host)"));
        assert!(w.review().contains("inputs.theme = \"light\" (dort.toml)"));
        assert!(w.review().contains("NEW | theme=[light]\\n"));
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());
        w.approve();
        assert_eq!(
            fs::read(&target).unwrap(),
            expected.replace(color, "light").as_bytes()
        );
    }
}

#[test]
fn generated_local_inputs_from_empty_repository_to_deploy_and_update() {
    use dort_core::generated::local_inputs;

    for (width, height) in [(48, 14), (112, 28)] {
        let mut w = Workshop::new(width, height);
        let blank = w.manifest();
        let target = w.host.home.join("settings");
        w.press(KeyCode::Char('s'));
        w.paste("prefs");
        w.press(KeyCode::Tab);
        w.paste("~/settings");
        w.press(KeyCode::Tab);
        w.press(KeyCode::Tab);
        w.paste("editor=[{{ local.editor }}]\n{% if false %}{{ local.later }}{% endif %}{# local.comment #}");
        w.continue_form();
        assert!(w.screen().contains("local.editor (undeclared"));
        w.continue_form();
        assert!(w.app.preview.is_none());
        assert_eq!(w.manifest(), blank);
        w.press(KeyCode::Tab);
        if width < 80 {
            w.press(KeyCode::Char(' '));
        } else {
            assert!(click_label(&mut w.app, width, height, "local.editor (undeclared").is_none());
        }
        assert!(w.screen().contains("local.editor (declared"));
        w.press(KeyCode::Tab);
        assert!(w.screen().contains("local.later (undeclared"));
        w.press(KeyCode::Char(' '));
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        w.continue_form();
        assert!(w.screen().contains("local.editor (declared"));
        w.continue_form();
        assert!(w.review().contains("Declared local inputs: editor, later"));
        assert!(w.review().contains("No rendered preview yet"));
        assert!(w.review().contains("Local inputs on this file"));
        assert!(!w.review().contains("Rendered output"));
        w.screen();
        w.press(KeyCode::End);
        let screen = w.screen();
        assert!(screen.contains("Save declaration only"), "{screen}");
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("local.editor (declared"));
        w.continue_form();
        w.approve();
        let saved = w.manifest();
        let manifest = dort_core::Manifest::parse(&saved).unwrap();
        assert_eq!(
            manifest.files[0].local_inputs.as_deref().unwrap(),
            ["editor", "later"]
        );
        assert!(!target.exists());
        assert!(
            w.app
                .result
                .message
                .as_ref()
                .unwrap()
                .contains("open Local inputs (l)")
        );
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        assert!(w.app.error.as_ref().unwrap().contains("Check Local inputs"));
        w.press(KeyCode::Esc);
        let label = if width < 80 {
            "l Inputs"
        } else {
            "l Local inputs"
        };
        let task = click_label(&mut w.app, width, height, label).expect("Local inputs click");
        w.run(task);
        let screen = w.screen();
        assert!(screen.contains("local.editor"));
        assert!(screen.contains("Unset"));
        assert!(screen.contains("Esc Back"));
        let (row, column) = screen
            .lines()
            .enumerate()
            .find_map(|(y, line)| {
                line.find("Declared name")
                    .map(|x| (y as u16 + 1, line[..x].chars().count() as u16))
            })
            .unwrap();
        assert!(
            w.app
                .mouse(
                    MouseEvent {
                        kind: MouseEventKind::ScrollDown,
                        column,
                        row,
                        modifiers: KeyModifiers::NONE,
                    },
                    width,
                    height
                )
                .is_none()
        );
        let screen = w.screen();
        assert!(screen.contains("local.later on this machine"), "{screen}");
        assert!(click_label(&mut w.app, width, height, "local.editor").is_none());
        assert!(w.screen().contains("local.editor on this machine"));
        assert!(click_label(&mut w.app, width, height, "Enter Set value").is_none());
        w.continue_form();
        assert!(
            w.review()
                .contains("Previous value: Unset\nProposed value: \"\" (empty)")
        );
        w.paste("ignored while reviewing");
        w.app.dry_run = true;
        w.screen();
        w.press(KeyCode::End);
        w.screen();
        w.press(KeyCode::Char('y'));
        assert!(w.app.preview.is_some());
        w.app.dry_run = false;
        w.press(KeyCode::Esc);
        assert!(!w.screen().contains("ignored while reviewing"));
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("Unset"));
        w.press(KeyCode::Enter);
        w.continue_form();
        w.approve();
        assert_eq!(w.manifest(), saved);
        assert!(!target.exists());
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('l'));
        assert!(w.screen().contains("Empty"));
        if width < 80 {
            w.press(KeyCode::F(6));
        } else {
            let task = click_label(&mut w.app, width, height, "F6 Clear").expect("Clear action");
            w.run(task);
        }
        assert!(
            w.review()
                .contains("Previous value: \"\" (empty)\nProposed value: Unset")
        );
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("Empty"));
        w.press(KeyCode::F(6));
        w.approve();
        assert_eq!(w.manifest(), saved);
        assert!(!target.exists());
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('l'));
        assert!(w.screen().contains("Unset"));
        w.press(KeyCode::Enter);
        w.paste("  vim\t");
        w.continue_form();
        assert!(w.review().contains("Proposed value: \"  vim\\t\""));
        w.approve();
        w.press(KeyCode::Esc);
        assert_eq!(w.manifest(), saved);
        assert!(!target.exists());
        assert!(!w.screen().contains("vim"));
        w.press(KeyCode::Char('v'));
        w.press(KeyCode::End);
        let screen = w.screen();
        assert!(screen.contains("editor=["), "{screen}");
        w.press(KeyCode::Char('R'));
        assert!(
            w.review()
                .contains("local.editor = \"  vim\\t\" (local settings on this machine)")
        );
        w.approve();
        assert_eq!(fs::read(&target).unwrap(), b"editor=[  vim\t]\n");
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('l'));
        w.press(KeyCode::Enter);
        let clear =
            ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        w.app.key(clear, width, height);
        w.paste("nano");
        w.continue_form();
        local_inputs::Preview::prepare(&w.host, &w.repo, "prefs", "editor", Some("emacs"))
            .unwrap()
            .approve()
            .execute()
            .unwrap();
        w.approve();
        assert!(w.app.error.as_ref().unwrap().contains("Open a new review"));
        assert_eq!(w.manifest(), saved);
        assert_eq!(fs::read(&target).unwrap(), b"editor=[  vim\t]\n");
        w.press(KeyCode::Esc);
        w.press(KeyCode::Enter);
        assert!(
            w.review()
                .contains("Previous value: \"emacs\"\nProposed value: \"nano\"")
        );
        w.approve();
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        assert!(w.screen().contains("Update available"));
        w.press(KeyCode::Char('R'));
        assert!(w.review().contains("NEW | editor=[nano]\\n"));
        assert_eq!(fs::read(&target).unwrap(), b"editor=[  vim\t]\n");
        w.approve();
        assert_eq!(fs::read(&target).unwrap(), b"editor=[nano]\n");
        assert_eq!(w.manifest(), saved);
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('e'));
        w.continue_form();
        assert!(w.screen().contains("local.editor (declared"));
        w.press(KeyCode::Tab);
        assert!(w.screen().contains("local.later (declared"));
    }
}

#[test]
fn stale_generated_review_cannot_replace_a_new_manifest() {
    let mut w = Workshop::new(100, 26);
    w.press(KeyCode::Char('s'));
    w.paste("prefs");
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.press(KeyCode::Tab);
    w.press(KeyCode::Tab);
    w.paste("theme=dark");
    w.continue_form();
    assert!(w.review().contains("theme=dark"));
    w.press(KeyCode::Char('g'));
    assert!(w.screen().contains("Destination: Git: Status"));
    w.press(KeyCode::Esc);
    let external = "schema = 1\n# External edit\n";
    fs::write(w.repo.join("dort.toml"), external).unwrap();
    w.approve();
    assert!(w.app.error.as_ref().unwrap().contains("Manifest changed"));
    w.press(KeyCode::Enter);
    assert!(w.app.error.is_none());
    assert!(w.screen().contains("theme=dark"));
    w.press(KeyCode::Char('q'));
    assert!(w.screen().contains("quit Dort?"));
    assert_eq!(w.manifest(), external);
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
}

#[test]
fn generated_save_selects_the_saved_template_even_when_a_filter_hides_it() {
    let mut w = Workshop::new(100, 26);
    fs::write(
        w.repo.join("dort.toml"),
        "schema = 1\n[[files]]\nid = 'alpha'\nmode = 'template'\ntemplate = 'first output'\ntarget = '~/.alpha'\n",
    )
    .unwrap();
    w.run(Task::Refresh);
    w.press(KeyCode::Char('/'));
    for c in "alpha".chars() {
        w.press(KeyCode::Char(c));
    }
    w.press(KeyCode::Enter);
    w.press(KeyCode::Char('s'));
    w.paste("zeta");
    w.press(KeyCode::Tab);
    w.paste("~/.zeta");
    w.press(KeyCode::Tab);
    w.press(KeyCode::Tab);
    w.paste("second output");
    w.continue_form();
    w.approve();
    w.press(KeyCode::Esc);
    w.press(KeyCode::Enter);
    assert!(w.screen().contains("second output"));
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('e'));
    assert!(w.screen().contains("Edit generated file: zeta"));
    w.press(KeyCode::End);
    w.paste(" edited");
    w.continue_form();
    w.press(KeyCode::Esc);
    assert!(w.screen().contains("Edit generated file: zeta"));
    w.continue_form();
    w.approve();
    w.press(KeyCode::Esc);
    w.press(KeyCode::Char('v'));
    assert!(w.screen().contains("second output edited"));
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
}

#[test]
fn managed_and_generated_have_separate_rows_actions_and_filters() {
    for (width, height) in [(48, 14), (80, 24), (120, 32)] {
        let mut w = Workshop::new(width, height);
        fs::write(w.repo.join("shell"), "existing source").unwrap();
        let original = r#"schema = 1
[[files]]
id = "shell"
mode = "link"
source = "shell"
target = "~/shell"
[[files]]
id = "settings4"
mode = "template"
template = "editor=vim"
target = "~/config/settings"
"#;
        fs::write(w.repo.join("dort.toml"), original).unwrap();
        w.run(Task::Refresh);
        let generated = w.screen();
        assert!(
            generated.contains("settings4") && generated.contains("s New"),
            "{generated}"
        );
        assert!(
            !generated.contains("shell") && !generated.contains("marked"),
            "{generated}"
        );
        w.press(KeyCode::Char(' '));
        w.press(KeyCode::Char('a'));
        assert!(w.app.preview.is_none());
        w.press(KeyCode::Char('/'));
        for c in "settings4".chars() {
            w.press(KeyCode::Char(c));
        }
        w.press(KeyCode::Enter);
        w.press(KeyCode::Char('f'));
        let managed = w.screen();
        assert!(
            managed.contains("shell")
                && !managed.contains("settings4")
                && !managed.contains("s New"),
            "{managed}"
        );
        w.press(KeyCode::Home);
        w.press(KeyCode::Char(' '));
        w.press(KeyCode::Char('A'));
        assert!(w.review().contains("shell") && !w.review().contains("settings4"));
        w.press(KeyCode::Esc);
        w.press(KeyCode::End);
        w.press(KeyCode::Char('e'));
        assert!(w.screen().contains("Edit file mapping"));
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("4 Generated"));
        click_label(&mut w.app, width, height, "4 Generated");
        assert!(w.screen().contains("settings4"));
        w.press(KeyCode::F(3));
        let details = w.screen();
        assert!(
            details.contains("Selected item")
                && details.contains("settings4")
                && !details.contains("editor=vim"),
            "{details}"
        );
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('v'));
        let preview = w.screen();
        assert!(preview.contains("Generated file preview"), "{preview}");
        w.press(KeyCode::End);
        assert!(w.screen().contains("editor=vim"));
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("settings4"));
        click_label(
            &mut w.app,
            width,
            height,
            if width < 80 {
                "s New"
            } else {
                "s New generated file"
            },
        );
        assert!(w.screen().contains("File ID"));
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        assert!(w.screen().contains("settings4"));
        assert_eq!(w.manifest(), original);
    }
}
#[test]
fn editor_launches_by_key_and_mouse_and_only_updates_the_draft() {
    use super::template_editor::Edit;
    let mut w = Workshop::new(80, 24);
    let original = w.manifest();
    w.press(KeyCode::Char('s'));
    w.paste("prefs");
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.press(KeyCode::Tab);
    w.paste("before\n");
    w.press(KeyCode::Esc);
    w.press(KeyCode::F(5));
    assert!(std::mem::take(&mut w.app.shell.open_template_editor));
    w.app
        .finish_template_edit(Edit::with_config(None, None, "before\n").and_then(Edit::run));
    assert!(w.screen().contains("Set VISUAL or EDITOR"));
    assert!(w.screen().contains("before"));
    assert!(w.app.form_has_focus());
    assert!(w.app.preview.is_none());
    assert_eq!(w.manifest(), original);

    assert!(click_label(&mut w.app, w.width, w.height, "F5 Open in editor").is_none());
    assert!(std::mem::take(&mut w.app.shell.open_template_editor));
    let result = Edit::with_config(
        Some("/bin/sh -c 'printf \"after\\n{{ theme }}\\n\" > \"$1\"' editor".into()),
        None,
        "before\n",
    )
    .and_then(Edit::run);
    w.app.finish_template_edit(result);
    assert!(w.screen().contains("after"));
    assert!(w.app.form_has_focus());
    assert!(w.app.preview.is_none());
    assert_eq!(w.manifest(), original);
    assert!(!w.host.home.join("settings").exists());

    w.continue_form();
    assert!(w.screen().contains("Input: theme"));
    w.press(KeyCode::F(5));
    assert!(!w.app.shell.open_template_editor);
    w.paste("dark");
    w.continue_form();
    assert!(w.review().contains("after\ndark\n"));
    assert_eq!(w.manifest(), original);
}

/// A registered repository with one template-file mapping and one link mapping,
/// plus a deployed Home file so deletion has something to leave alone.
fn delete_fixture(w: &mut Workshop) -> (std::path::PathBuf, std::path::PathBuf) {
    let manifest = r#"schema = 1

[[files]]
id = "settings"
mode = "template"
source = "templates/settings"
target = "~/.config/editor/settings"

[[files]]
id = "shell"
mode = "link"
source = "files/shell"
target = "~/.shell"
"#;
    fs::create_dir_all(w.repo.join("templates")).unwrap();
    fs::write(w.repo.join("templates/settings"), "theme=dark\n").unwrap();
    let destination = w.host.home.join(".config/editor/settings");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, "deployed bytes\n").unwrap();
    fs::write(w.repo.join("dort.toml"), manifest).unwrap();
    w.run(Task::Refresh);
    (destination, w.repo.join("templates/settings"))
}

#[test]
fn delete_generated_reviews_from_the_list_footer_and_removes_the_row() {
    let mut w = Workshop::new(140, 28);
    let (destination, template) = delete_fixture(&mut w);
    let original = w.manifest();
    assert!(w.screen().contains("settings"), "{}", w.screen());
    assert!(
        w.screen().contains("d Delete generated file"),
        "{}",
        w.screen()
    );

    w.press(KeyCode::Char('d'));
    let review = w.review().to_owned();
    assert!(
        review.contains("Delete generated file mapping \"settings\""),
        "{review}"
    );
    assert!(
        review.contains(&format!("Deployed file: {destination:?}")),
        "{review}"
    );
    assert!(
        review.contains("Template file: \"templates/settings\""),
        "{review}"
    );
    assert!(
        review.contains("The Home file and the template file stay in place."),
        "{review}"
    );
    assert!(review.contains("adding the same mapping again"), "{review}");
    w.press(KeyCode::Esc);
    assert!(w.app.preview.is_none());
    assert_eq!(w.manifest(), original);
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");

    w.press(KeyCode::Char('d'));
    assert!(w.review().contains("stay in place"));
    w.approve();
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");
    assert_eq!(fs::read(&template).unwrap(), b"theme=dark\n");
    let saved = w.manifest();
    assert!(!saved.contains("\"settings\""), "{saved}");
    assert!(saved.contains("\"shell\""), "{saved}");
    let screen = w.screen();
    assert!(
        screen.contains("Deleted generated file mapping \"settings\""),
        "{screen}"
    );
    assert!(
        screen.contains("The mapping left dort.toml.")
            && screen.contains("The Home file, the template file and the deployment record"),
        "{screen}"
    );
    assert!(
        screen.contains("Private backup") && !screen.contains("Private backup:"),
        "{screen}"
    );
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(!screen.contains("settings"), "{screen}");
    assert!(
        !w.app
            .data
            .as_ref()
            .expect("data")
            .files
            .iter()
            .any(|(id, _)| id == "settings"),
        "the deleted mapping must leave the refreshed page"
    );
}

#[test]
fn delete_generated_reviews_from_the_details_pane_and_leaves_an_empty_page() {
    let mut w = Workshop::new(140, 28);
    let (destination, template) = delete_fixture(&mut w);
    w.press(KeyCode::F(3));
    assert!(w.screen().contains("settings"), "{}", w.screen());
    w.press(KeyCode::Char('d'));
    let review = w.review().to_owned();
    assert!(
        review.contains("Delete generated file mapping \"settings\""),
        "{review}"
    );
    w.approve();
    assert!(
        w.screen().contains("Deleted generated file mapping"),
        "{}",
        w.screen()
    );
    assert_eq!(fs::read(&destination).unwrap(), b"deployed bytes\n");
    assert_eq!(fs::read(&template).unwrap(), b"theme=dark\n");
    w.press(KeyCode::Esc);
    assert!(!w.screen().contains("settings"), "{}", w.screen());

    let saved = w.manifest();
    w.press(KeyCode::Char('d'));
    assert!(w.app.preview.is_none(), "no mapping is left to delete");
    assert_eq!(w.manifest(), saved);
    let screen = w.screen();
    assert!(screen.contains("No generated files."), "{screen}");
}

#[test]
fn generated_details_pane_offers_the_template_actions_at_narrow_and_wide_widths() {
    for (width, height) in [(48, 14), (80, 24), (140, 40)] {
        let mut w = Workshop::new(width, height);
        fs::create_dir(w.repo.join("templates")).unwrap();
        fs::write(w.repo.join("templates/prefs.jinja"), "theme = \"dark\"\n").unwrap();
        fs::write(
            w.repo.join("dort.toml"),
            r#"schema = 1
[[files]]
id = "prefs"
mode = "template"
source = "templates/prefs.jinja"
target = "~/settings"
local_inputs = ["token"]
"#,
        )
        .unwrap();
        w.run(Task::Refresh);
        for label in [
            "Preview generated file",
            "Edit generated file",
            "Local inputs",
        ] {
            assert!(
                super::tests::has_action(&w.app, label),
                "{width}: {label} missing"
            );
        }
        // The list keeps its own order until details open.
        let listed: Vec<_> = super::workbench::actions(&w.app)
            .into_iter()
            .map(|action| action.label)
            .collect();
        let details = {
            w.press(KeyCode::F(3));
            assert!(w.app.inventory.details, "{width}");
            let screen = w.screen();
            assert!(screen.contains("Selected item"), "{width}: {screen}");
            super::workbench::actions(&w.app)
                .into_iter()
                .filter(|action| {
                    matches!(
                        action.target,
                        Target::Action(
                            super::shell::Action::PreviewGenerated
                                | super::shell::Action::EditGenerated
                                | super::shell::Action::LocalInputs
                        )
                    )
                })
                .map(|action| action.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            details,
            vec!["Preview", "Edit", "Inputs"],
            "{width}: details pane leads with its own actions"
        );
        assert!(
            listed.contains(&"New generated file"),
            "{width}: list keeps New generated file"
        );
        let footer = w.screen().lines().last().unwrap().to_owned();
        assert!(footer.contains("v Preview"), "{width}: {footer}");
        if width >= 80 {
            assert!(
                footer.contains("e Edit") && footer.contains("l Inputs"),
                "{width}: {footer}"
            );
        }
        // Each offered action still opens from the details pane.
        let task = w.app.key(key(KeyCode::Char('l')), width, height).unwrap();
        assert!(matches!(task, Task::InspectLocalInputs(_)), "{width}");
        w.run(task);
        assert!(matches!(
            w.app.shell.overlay,
            Some(super::shell::Overlay::Form(super::shell::Form::LocalInputs))
        ));
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        w.press(KeyCode::Char('e'));
        assert_eq!(w.app.form_page(), Some("generated file"), "{width}");
        w.press(KeyCode::Esc);
        w.press(KeyCode::Esc);
        let task = w.app.key(key(KeyCode::Enter), width, height).unwrap();
        assert!(matches!(task, Task::PreviewGenerated(_)), "{width}");
        w.run(task);
        let screen = w.screen();
        assert!(
            screen.contains("Generated file preview"),
            "{width}: {screen}"
        );
        w.press(KeyCode::Esc);
    }
}

fn two_generated_rows(w: &mut Workshop) {
    fs::write(
        w.repo.join("dort.toml"),
        "schema = 1\n[[files]]\nid = 'first'\nmode = 'template'\ntarget = '~/first'\ntemplate = 'one'\n[[files]]\nid = 'second'\nmode = 'template'\ntarget = '~/second'\ntemplate = 'two'\n",
    )
    .unwrap();
    w.run(Task::Refresh);
}

#[test]
fn host_values_page_opens_by_key_and_lists_every_value() {
    for (width, height) in [(48, 24), (100, 30)] {
        let mut w = Workshop::new(width, height);
        two_generated_rows(&mut w);
        let task = w.app.key(key(KeyCode::Char('i')), width, height).unwrap();
        assert!(matches!(task, Task::HostValues), "{width}");
        w.run(task);
        let screen = w.screen();
        assert!(screen.contains("Host values"), "{width}: {screen}");
        assert!(screen.contains("Files / Host values"), "{width}: {screen}");
        assert!(!screen.contains("›"), "{width}: {screen}");
        let mut screens = vec![screen.clone()];
        for _ in 0..12 {
            w.press(KeyCode::PageDown);
            screens.push(w.screen());
        }
        for name in [
            "host.os",
            "host.arch",
            "host.user",
            "host.hostname",
            "host.home",
            "host.config_home",
        ] {
            let label = format!("{name}:");
            assert!(
                screens.iter().any(|screen| {
                    let lines: Vec<_> = screen.lines().collect();
                    lines.iter().enumerate().any(|(i, line)| {
                        line.strip_prefix(&label).is_some_and(|value| {
                            !value.trim().is_empty()
                                || matches!(name, "host.home" | "host.config_home")
                                    && lines.get(i + 1).is_some_and(|next| next.starts_with('/'))
                        })
                    })
                }),
                "{width}: {name} has no visible value: {screens:?}"
            );
        }
        assert!(screen.contains("host.os: linux"), "{width}: {screen}");
        assert!(screen.contains("host.arch: x86_64"), "{width}: {screen}");
        if width >= 100 {
            assert!(
                screen.contains(&format!("host.home: {}", w.host.home.display())),
                "{width}: {screen}"
            );
        }
    }
}

/// The footer carries Host values when it fits and More carries it otherwise.
fn click_host_values(w: &mut Workshop) -> Option<Task> {
    let (width, height) = (w.width, w.height);
    render(&w.app, width, height);
    let found = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .find(|&(x, y)| {
            w.app.hits.target(x, y).is_some_and(|target| {
                matches!(target, Target::Action(super::shell::Action::HostValues))
            })
        });
    if let Some((column, row)) = found {
        return w.app.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            width,
            height,
        );
    }
    super::tests::more_target(&mut w.app, |target| {
        matches!(target, Target::Action(super::shell::Action::HostValues))
    })
}

#[test]
fn host_values_page_opens_by_click_and_esc_keeps_the_generated_selection() {
    for (width, height) in [(48, 24), (140, 30)] {
        let mut w = Workshop::new(width, height);
        two_generated_rows(&mut w);
        w.press(KeyCode::Down);
        let selected = w.screen();
        assert!(selected.contains("› second"), "{width}: {selected}");
        let task = click_host_values(&mut w).expect("click reaches Host values");
        assert!(matches!(task, Task::HostValues), "{width}");
        w.run(task);
        let screen = w.screen();
        assert!(screen.contains("Files / Host values"), "{width}: {screen}");
        assert!(screen.contains("host.config_home"), "{width}: {screen}");
        w.press(KeyCode::Esc);
        let screen = w.screen();
        assert!(
            screen.contains("› second"),
            "{width}: selection lost:\n{screen}"
        );
        assert!(!screen.contains("host.config_home"), "{width}: {screen}");
    }
}

#[test]
fn host_values_page_names_a_value_this_machine_cannot_read() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let mut w = Workshop::new(100, 30);
    two_generated_rows(&mut w);
    w.host.config_dir = w
        .host
        .home
        .join(OsStr::from_bytes(b"private-marker\xff"))
        .join("dort");
    w.press(KeyCode::Char('i'));
    let screen = w.screen();
    assert!(screen.contains("host.config_home: "), "{screen}");
    assert!(
        screen.contains("Cannot read host.config_home as text. Use a UTF-8 directory path."),
        "{screen}"
    );
    assert!(!screen.contains("private-marker"), "{screen}");
    assert!(screen.contains("host.os: linux"), "{screen}");
}
