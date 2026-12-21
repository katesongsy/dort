use super::*;

impl Workshop {
    fn template_file(&self, name: &str, text: &str) -> std::path::PathBuf {
        fs::create_dir_all(self.repo.join("templates")).unwrap();
        let path = self.repo.join("templates").join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn declared_template_file(&self, name: &str, text: &str) -> std::path::PathBuf {
        let path = self.template_file(name, text);
        fs::write(
            self.repo.join("dort.toml"),
            format!(
                "schema = 1\n[[files]]\nid = 'existing'\nmode = 'template'\nsource = 'templates/{name}'\ntarget = '~/existing'\n"
            ),
        )
        .unwrap();
        path
    }

    /// Move to Template content and open its explicit choice list.
    fn content_row(&mut self) {
        self.press(KeyCode::Tab);
        self.press(KeyCode::Char(' '));
    }

    /// Open the content list and pick Existing template file, which opens the picker.
    fn choose_existing(&mut self) {
        self.content_row();
        self.press(KeyCode::Down);
        self.press(KeyCode::Enter);
    }

    /// New generated file draft whose content choice is a new template file.
    fn new_file_draft(&mut self, id: &str, name: &str) {
        self.press(KeyCode::Char('n'));
        self.paste(id);
        self.press(KeyCode::Tab);
        self.paste("~/settings");
        self.content_row();
        self.press(KeyCode::Down);
        self.press(KeyCode::Down);
        self.press(KeyCode::Enter);
        self.paste(name);
    }
}

#[test]
fn generated_draft_saves_a_mapping_that_references_a_template_file() {
    for (width, height) in [(48, 14), (100, 26)] {
        let mut w = Workshop::new(width, height);
        let text = "theme={{ theme }}\n";
        let source = w.declared_template_file("prefs.jinja", text);
        let original = w.manifest();
        w.press(KeyCode::Char('n'));
        w.paste("prefs");
        w.press(KeyCode::Tab);
        w.paste("~/settings");
        w.choose_existing();
        let screen = w.screen();
        assert!(screen.contains("Choose a template file"), "{screen}");
        assert!(screen.contains("templates/prefs.jinja"), "{screen}");
        w.press(KeyCode::Enter);
        let screen = w.screen();
        assert!(screen.contains("templates/prefs.jinja"), "{screen}");
        assert!(screen.contains("Read only"), "{screen}");
        assert_eq!(w.manifest(), original);
        w.press(KeyCode::Enter);
        assert!(w.screen().contains("Input: theme"), "{}", w.screen());
        if width >= 100 {
            assert!(screen.contains("Enter Continue"), "{screen}");
        }
        w.paste("dark");
        w.continue_form();
        let review = w.review().to_owned();
        assert!(review.contains("templates/prefs.jinja"), "{review}");
        assert!(review.contains("theme=dark"), "{review}");
        assert!(review.contains("Update dort.toml only"), "{review}");
        w.press(KeyCode::Enter);
        assert_eq!(w.manifest(), original);
        w.approve();
        assert!(w.app.error.is_none(), "{:?}", w.app.error);
        let saved = dort_core::Manifest::parse(&w.manifest()).unwrap();
        let mapping = saved.files.iter().find(|file| file.id == "prefs").unwrap();
        assert_eq!(
            mapping.source.as_deref(),
            Some("templates/prefs.jinja".as_ref())
        );
        assert_eq!(mapping.template, None);
        assert_eq!(mapping.inputs["theme"], "dark");
        assert_eq!(fs::read_to_string(&source).unwrap(), text);
        assert!(!w.host.home.join("settings").exists());
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
    }
}

#[test]
fn template_content_list_names_every_choice_and_replaces_the_hidden_cycle() {
    for (width, height) in [(48, 14), (100, 26)] {
        let mut w = Workshop::new(width, height);
        w.declared_template_file("prefs.jinja", "theme={{ theme }}\n");
        let original = w.manifest();
        w.press(KeyCode::Char('n'));
        w.paste("prefs");
        w.press(KeyCode::Tab);
        w.paste("~/settings");
        w.press(KeyCode::Tab);
        w.press(KeyCode::Tab);
        w.paste("inline={{ theme }}");
        w.press(KeyCode::BackTab);
        if width >= 100 {
            assert!(
                w.screen().contains("Space Change content"),
                "{}",
                w.screen()
            );
        }

        // Space opens the explicit list instead of cycling the value.
        w.press(KeyCode::Char(' '));
        let screen = w.screen();
        assert!(screen.contains("Template content"), "{screen}");
        assert!(screen.contains("In dort.toml"), "{screen}");
        assert!(screen.contains("Existing template file"), "{screen}");
        assert!(screen.contains("New template file"), "{screen}");
        assert!(!screen.contains("Choose a template file"), "{screen}");
        w.press(KeyCode::Esc);
        let screen = w.screen();
        assert!(!screen.contains("Existing template file"), "{screen}");
        assert!(screen.contains("In dort.toml"), "{screen}");
        assert!(screen.contains("inline={{ theme }}"), "{screen}");

        // Apply Existing template file; the picker opens.
        w.press(KeyCode::Char(' '));
        w.press(KeyCode::Down);
        w.press(KeyCode::Enter);
        assert!(
            w.screen().contains("Choose a template file"),
            "{}",
            w.screen()
        );
        w.press(KeyCode::Enter);
        let screen = w.screen();
        assert!(screen.contains("templates/prefs.jinja"), "{screen}");
        assert!(screen.contains("Read only"), "{screen}");

        // Apply New template file; the name row appears prefilled.
        w.press(KeyCode::Char(' '));
        w.press(KeyCode::End);
        w.press(KeyCode::Enter);
        let screen = w.screen();
        assert!(screen.contains("New template file"), "{screen}");
        assert!(screen.contains("templates/"), "{screen}");
        w.paste("prefs2.jinja");
        assert!(
            w.screen().contains("templates/prefs2.jinja"),
            "{}",
            w.screen()
        );

        // Back to In dort.toml. The content row opens the list by click too.
        w.press(KeyCode::BackTab);
        w.click("Template content");
        assert!(
            w.screen().contains("Existing template file"),
            "{}",
            w.screen()
        );
        w.press(KeyCode::Home);
        w.press(KeyCode::Enter);
        let screen = w.screen();
        assert!(screen.contains("In dort.toml"), "{screen}");
        assert!(screen.contains("inline={{ theme }}"), "{screen}");
        assert_eq!(w.manifest(), original);
    }
}

#[test]
fn generated_draft_keeps_its_text_and_inputs_when_the_file_picker_cancels() {
    let mut w = Workshop::new(100, 26);
    w.declared_template_file("prefs.jinja", "theme={{ theme }}\n");
    let original = w.manifest();
    w.press(KeyCode::Char('n'));
    w.paste("prefs");
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.press(KeyCode::Tab);
    w.press(KeyCode::Tab);
    w.paste("kept={{ theme }}");
    w.press(KeyCode::BackTab);
    assert!(w.screen().contains("Template content"), "{}", w.screen());
    w.press(KeyCode::Char(' '));
    let screen = w.screen();
    assert!(screen.contains("Existing template file"), "{screen}");
    assert!(screen.contains("New template file"), "{screen}");
    w.press(KeyCode::Down);
    w.press(KeyCode::Enter);
    assert!(
        w.screen().contains("Choose a template file"),
        "{}",
        w.screen()
    );
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(!screen.contains("Choose a template file"), "{screen}");
    assert!(screen.contains("In dort.toml"), "{screen}");
    assert!(screen.contains("prefs"), "{screen}");
    assert!(screen.contains("~/settings"), "{screen}");
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Down);
    w.press(KeyCode::Down);
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("New template file"), "{screen}");
    assert!(screen.contains("templates/"), "{screen}");
    w.press(KeyCode::BackTab);
    w.press(KeyCode::Char(' '));
    w.press(KeyCode::Home);
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("In dort.toml"), "{screen}");
    assert!(screen.contains("kept={{ theme }}"), "{screen}");
    assert_eq!(w.manifest(), original);
    w.continue_form();
    assert!(w.screen().contains("Input: theme"), "{}", w.screen());
    w.paste("dark");
    w.continue_form();
    assert!(w.review().contains("kept=dark"), "{:?}", w.review());
}

#[test]
fn template_file_picker_explains_an_empty_inventory_and_where_to_create_one() {
    let mut w = Workshop::new(100, 26);
    w.template_file("standalone.jinja", "theme=dark\n");
    w.press(KeyCode::Char('n'));
    w.paste("prefs");
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.choose_existing();
    let screen = w.screen();
    assert!(screen.contains("Choose a template file"), "{screen}");
    assert!(screen.contains("New template file"), "{screen}");
    assert!(!screen.contains("standalone.jinja"), "{screen}");
    w.press(KeyCode::Enter);
    assert!(
        w.screen().contains("Choose a template file"),
        "{}",
        w.screen()
    );
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(!screen.contains("Choose a template file"), "{screen}");
    assert!(screen.contains("In dort.toml"), "{screen}");
}

#[test]
fn generated_review_blocks_a_template_file_that_changed_after_review() {
    let mut w = Workshop::new(100, 26);
    let source = w.declared_template_file("prefs.jinja", "theme={{ theme }}\n");
    let original = w.manifest();
    w.press(KeyCode::Char('n'));
    w.paste("prefs");
    w.press(KeyCode::Tab);
    w.paste("~/settings");
    w.choose_existing();
    w.press(KeyCode::Enter);
    w.continue_form();
    w.paste("dark");
    w.continue_form();
    assert!(w.review().contains("theme=dark"));
    fs::write(&source, "theme=changed\n").unwrap();
    w.approve();
    let error = w
        .app
        .error
        .as_ref()
        .expect("changed source blocks approval");
    assert!(error.contains("template file changed"), "{error}");
    assert_eq!(w.manifest(), original);
    assert_eq!(fs::read_to_string(&source).unwrap(), "theme=changed\n");
    assert!(!w.host.home.join("settings").exists());
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
}

#[test]
fn generated_edit_keeps_the_template_file_and_reads_its_text_from_it() {
    let mut w = Workshop::new(100, 26);
    let text = "theme={{ theme }}\n";
    let source = w.template_file("prefs.jinja", text);
    fs::write(
        w.repo.join("dort.toml"),
        r#"schema = 1
[[files]]
id = "prefs"
mode = "template"
source = "templates/prefs.jinja"
target = "~/settings"
inputs = { theme = "dark" }
"#,
    )
    .unwrap();
    w.run(Task::Refresh);
    w.press(KeyCode::Char('e'));
    let screen = w.screen();
    assert!(screen.contains("templates/prefs.jinja"), "{screen}");
    assert!(screen.contains("Read only"), "{screen}");
    assert!(!screen.contains("Open in editor"), "{screen}");
    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(!screen.contains("Discard unsaved changes?"), "{screen}");
    assert!(screen.contains("Filter generated files"), "{screen}");

    w.press(KeyCode::Char('e'));
    w.paste("x");
    w.continue_form();
    assert!(w.screen().contains("Input: theme"), "{}", w.screen());
    w.continue_form();
    let review = w.review().to_owned();
    assert!(review.contains("theme=dark"), "{review}");
    assert!(review.contains("templates/prefs.jinja"), "{review}");
    assert!(review.contains("settingsx"), "{review}");
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert!(!w.host.home.join("settingsx").exists());
    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    w.press(KeyCode::Esc);
    assert!(
        w.screen().contains("Discard unsaved changes?"),
        "{}",
        w.screen()
    );
}

#[test]
fn generated_draft_creates_a_template_file_and_its_mapping_together() {
    use std::os::unix::fs::PermissionsExt;
    for (width, height) in [(48, 14), (120, 32)] {
        let mut w = Workshop::new(width, height);
        let original = w.manifest();
        w.new_file_draft("prefs", "prefs.jinja");
        let screen = w.screen();
        assert!(screen.contains("New template file"), "{screen}");
        assert!(screen.contains("templates/prefs.jinja"), "{screen}");
        w.press(KeyCode::Tab);
        let text = "theme={{ inputs.theme }}\n";
        w.paste(text);
        w.continue_form();
        w.paste("dark");
        w.continue_form();
        let review = w.review().to_owned();
        for expected in [
            "Template file: templates/prefs.jinja",
            "File permissions: 0644",
            "Create folder: templates | permissions 0755",
            "|theme={{ inputs.theme }}\\n|",
            "inputs.theme = \"dark\" (dort.toml)",
            "Rendered output",
            "theme=dark",
        ] {
            assert!(
                review.contains(expected),
                "{expected} missing from {review}"
            );
        }
        let destination = w.host.home.join("settings");
        assert!(
            review.contains(&format!("Destination: {}", destination.display())),
            "{review}"
        );
        assert!(
            review.contains("Source: templates/prefs.jinja (new file)"),
            "{review}"
        );
        assert_eq!(w.manifest(), original);
        assert!(!w.repo.join("templates").exists());
        w.approve();
        let path = w.repo.join("templates/prefs.jinja");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_eq!(
            fs::metadata(w.repo.join("templates"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        let saved = dort_core::Manifest::parse(&w.manifest()).unwrap();
        assert_eq!(saved.files.len(), 1);
        assert_eq!(
            saved.files[0].source.as_deref(),
            Some(std::path::Path::new("templates/prefs.jinja"))
        );
        assert_eq!(saved.files[0].template, None);
        assert_eq!(saved.files[0].target.to_str(), Some("~/settings"));
        assert_eq!(saved.files[0].inputs["theme"], "dark");
        let screen = w.screen();
        assert!(screen.contains("Created template file."), "{screen}");
        assert!(
            screen.contains("Wrote the mapping in dort.toml."),
            "{screen}"
        );
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
    }
}

#[test]
fn generated_draft_discards_a_new_template_file_without_writing() {
    let mut w = Workshop::new(120, 32);
    let original = w.manifest();
    w.new_file_draft("prefs", "prefs.jinja");
    w.press(KeyCode::Tab);
    w.paste("theme=dark\n");
    w.continue_form();
    assert!(
        w.review().contains("Template file: templates/prefs.jinja"),
        "{:?}",
        w.app.preview.as_ref().map(|p| &p.text)
    );
    w.press(KeyCode::Esc);
    assert!(w.app.preview.is_none());
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(screen.contains("Discard unsaved changes?"), "{screen}");
    assert!(!w.repo.join("templates").exists());
    assert_eq!(w.manifest(), original);
    w.press(KeyCode::Char('d'));
    assert!(w.app.shell.generated.is_none());
    assert!(!w.repo.join("templates").exists());
    assert_eq!(w.manifest(), original);
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 0);
}

#[test]
fn generated_draft_maps_a_template_file_that_is_already_in_place() {
    let mut w = Workshop::new(120, 32);
    let text = "theme=dark\n";
    let path = w.template_file("prefs.jinja", text);
    let original = w.manifest();
    w.new_file_draft("prefs", "prefs.jinja");
    w.press(KeyCode::Tab);
    w.paste(text);
    w.continue_form();
    let review = w.review().to_owned();
    assert!(
        review.contains("This file is already in place. The approval writes the mapping only."),
        "{review}"
    );
    assert!(!review.contains("Create folder:"), "{review}");
    assert_eq!(w.manifest(), original);
    w.approve();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    let saved = dort_core::Manifest::parse(&w.manifest()).unwrap();
    assert_eq!(
        saved.files[0].source.as_deref(),
        Some(std::path::Path::new("templates/prefs.jinja"))
    );
    assert_eq!(saved.files[0].template, None);
    let screen = w.screen();
    assert!(
        screen.contains("Template file was already in place."),
        "{screen}"
    );
    assert!(
        screen.contains("Wrote the mapping in dort.toml."),
        "{screen}"
    );
}
