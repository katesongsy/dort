use super::*;

#[test]
fn leaving_the_secret_editor_never_returns_to_an_old_adoption_review() {
    use crate::tui::{app::Tab, shell::Action};
    let fixture = Fixture::new(true);
    let local = fixture.host.home.join(".private-config");
    let candidate = fixture.host.home.join(".other");
    fs::write(&candidate, "ordinary settings").unwrap();
    fs::write(&local, "private-fixture").unwrap();
    fs::write(
        fixture.root.join("dort.toml"),
        "schema = 1\n[[secrets]]\nid = 'settings'\ntarget = '~/.private-config'\n",
    )
    .unwrap();
    dort_core::secrets::init(&fixture.host).unwrap();
    dort_core::secrets::add_recipient(&fixture.host, &fixture.root, None).unwrap();
    dort_core::secrets::PreparedSecretEdit::prepare_import(
        &fixture.host,
        &fixture.root,
        "settings",
    )
    .unwrap()
    .approve()
    .execute()
    .unwrap();

    let mut app = onboarding_app(&fixture, false);
    crate::tui::tests::destination(&mut app, Tab::Files, 80, 24);
    let prior = fixture.host.home.join(".prior");
    fs::write(&prior, "previously adopted settings").unwrap();
    let prior_request =
        crate::services::adopt_request(&prior, "prior", std::path::Path::new("files/prior"));
    app.complete(Ok(fixture.prepare(prior_request)));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(prior.is_symlink());
    assert!(app.result.receipt.is_some());
    key(&mut app, KeyCode::Esc);
    let request =
        crate::services::adopt_request(&candidate, "other", std::path::Path::new("files/other"));
    app.complete(Ok(fixture.prepare(request)));
    let _ = render(&app, 80, 24);
    assert!(app.preview.as_ref().unwrap().pending.adoption());
    let task = app.activate(Action::Secrets).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(app.result.receipt.is_none());

    let _ = render(&app, 80, 24);
    assert!(key(&mut app, KeyCode::Char('e')).is_none());
    let (root, id) = app.open_secret_editor.take().unwrap();
    let mut editor = std::process::Command::new("/bin/sh");
    editor.args(["-c", "exit 0"]);
    app.finish_secret_edit(dort_core::secrets::PreparedSecretEdit::prepare(
        &fixture.host,
        &root,
        &id,
        &mut editor,
    ));
    key(&mut app, KeyCode::Esc);
    let screen = render(&app, 80, 24);
    assert!(screen.contains("Edit encrypted copy"), "{screen}");
    assert!(!screen.contains("Adopt all"), "{screen}");
    assert!(!candidate.is_symlink());

    let cipher = fixture.root.join("secrets/settings.age");
    let task = key(&mut app, KeyCode::Char('d')).unwrap();
    run_task(&mut app, &fixture, task);
    let review = render(&app, 80, 24);
    assert!(review.contains("Leave the local file"), "{review}");
    assert!(!review.contains("private-fixture"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(cipher.exists());

    let task = key(&mut app, KeyCode::Char('d')).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Secret deleted. Local file unchanged."));
    assert!(!cipher.exists());
    assert_eq!(fs::read_to_string(local).unwrap(), "private-fixture");
}

#[test]
fn secrets_add_keeps_the_draft_until_the_review_is_approved() {
    use crate::tui::{app::Tab, shell::Action};

    for dry_run in [true, false] {
        let fixture = Fixture::new(true);
        let path = fixture.root.join("dort.toml");
        let original = fs::read_to_string(&path).unwrap();
        let mut app = onboarding_app(&fixture, dry_run);
        crate::tui::tests::destination(&mut app, Tab::Files, 80, 24);
        let task = app.activate(Action::Secrets).unwrap();
        run_task(&mut app, &fixture, task);
        assert!(render(&app, 80, 24).contains("Choose Add secret"));
        key(&mut app, KeyCode::Char('n'));
        let screen = render(&app, 80, 24);
        assert!(screen.contains("Secret name") && screen.contains("~/.config/app/token"));
        key(&mut app, KeyCode::F(1));
        assert!(render(&app, 80, 24).contains("Add a secret"));
        key(&mut app, KeyCode::Esc);
        type_text(&mut app, "app-token");
        key(&mut app, KeyCode::Tab);
        type_text(&mut app, "~/.config/app/token");
        let task = key(&mut app, KeyCode::Enter).unwrap();
        run_task(&mut app, &fixture, task);
        assert!(render(&app, 80, 24).contains("Save the name and path only."));
        assert!(key(&mut app, KeyCode::Enter).is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        if dry_run {
            assert!(crate::tui::tests::approve_ready(&mut app, 80, 24).is_none());
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            continue;
        }
        key(&mut app, KeyCode::Esc);
        let screen = render(&app, 80, 24);
        assert!(screen.contains("Secret name") && screen.contains("app-token"));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let task = key(&mut app, KeyCode::Enter).unwrap();
        run_task(&mut app, &fixture, task);
        let task = approve(&mut app);
        run_task(&mut app, &fixture, task);
        let screen = render(&app, 80, 24);
        assert!(
            screen.contains("app-token")
                && screen
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .contains("Open Keys and choose Set up key"),
            "{screen}"
        );
        let saved = fs::read_to_string(path).unwrap();
        assert!(saved.contains(&original));
        assert!(saved.contains("[[secrets]]\nid = \"app-token\""));
        assert!(!fixture.host.home.join(".config/app").exists());
        assert!(!fixture.root.join("secrets").exists());
    }
}

#[test]
fn secrets_public_key_form_masks_input_and_reviews_without_writing() {
    use crate::tui::{app::Tab, shell::Action};
    let fixture = Fixture::new(true);
    let public = dort_core::secrets::init(&fixture.host).unwrap();
    let keys_path = dort_core::secrets::public_keys_path(&fixture.root);
    let mut app = onboarding_app(&fixture, false);
    crate::tui::tests::destination(&mut app, Tab::Files, 80, 24);
    let task = app.activate(Action::Secrets).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Char('i'));
    let keys = render(&app, 48, 14);
    assert!(
        app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), 48, 14)
            .is_none()
    );
    let scrolled = render(&app, 48, 14);
    assert_ne!(scrolled, keys);
    assert!(
        app.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), 48, 14)
            .is_none()
    );
    assert_eq!(render(&app, 48, 14), keys);
    for (ch, screen) in [('f', scrolled), ('b', keys)] {
        let alias = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
        assert!(app.key(alias, 48, 14).is_none());
        assert_eq!(render(&app, 48, 14), screen);
    }
    key(&mut app, KeyCode::Char('p'));
    assert!(render(&app, 80, 24).contains("Public key (starts with age1)"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    assert!(render(&app, 80, 24).contains("Type or paste a public key"));

    type_text(&mut app, "a");
    assert!(render(&app, 48, 14).contains("* (1 character)"));
    type_text(&mut app, "ge1");
    assert!(render(&app, 48, 14).contains("**** (4 characters)"));
    type_text(&mut app, "zxq7m");
    let screen = render(&app, 48, 14);
    assert!(screen.contains("(9 characters)") && !screen.contains("age1zxq7m"));
    key(&mut app, KeyCode::Backspace);
    assert!(render(&app, 48, 14).contains("(8 characters)"));
    key(&mut app, KeyCode::F(1));
    assert!(render(&app, 80, 24).contains("Add a computer"));
    key(&mut app, KeyCode::Esc);
    assert!(render(&app, 80, 24).contains("(8 characters)"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    let screen = render(&app, 80, 24);
    assert!(screen.contains("Enter the complete public key") && !screen.contains("age1zxq7"));
    app.key(
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        80,
        24,
    );
    let screen = render(&app, 80, 24);
    assert!(!screen.contains("(8 characters)") && !screen.contains("Invalid input"));

    app.paste_secret_input("not-a-public-key");
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Paste the complete public key") && !screen.contains("not-a-public-key")
    );
    type_text(&mut app, &public);
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 120, 30);
    assert!(screen.contains("Add public key:") && screen.contains(&public));
    assert!(!keys_path.exists());
    key(&mut app, KeyCode::Esc);

    key(&mut app, KeyCode::Char('p'));
    app.paste_secret_input(&public);
    let private = fs::read_to_string(dort_core::secrets::private_key_path(&fixture.host)).unwrap();
    app.paste_secret_input(&private);
    let screen = render(&app, 80, 24);
    assert!(!screen.contains(private.trim()) && !screen.contains("AGE-SECRET-KEY-"));
    assert!(screen.contains("That is a private key. Copy the public key"));
    assert!(key(&mut app, KeyCode::Enter).is_none());
    key(&mut app, KeyCode::Esc);
    assert!(render(&app, 80, 24).contains("This computer's public key"));

    key(&mut app, KeyCode::Char('p'));
    app.paste_secret_input(&format!(" \n{}\n", public.to_ascii_uppercase()));
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let screen = render(&app, 120, 30);
    assert!(
        screen.contains("Existing encrypted files stay unchanged.") && screen.contains(&public)
    );
    assert!(!keys_path.exists());
}

#[test]
fn secrets_onboarding_labels_actions_and_imports_without_touching_local_file() {
    use crate::tui::{app::Tab, shell::Action};
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(true);
    let target = fixture.host.home.join(".ordinary");
    let cipher = fixture.root.join("secrets/settings.age");
    let marker = "synthetic-credentials-42";
    fs::write(&target, marker).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(fixture.root.join("dort.toml"), "schema = 1\n[[secrets]]\nid = 'fresh'\ntarget = '~/.fresh'\n[[secrets]]\nid = 'settings'\ntarget = '~/.ordinary'\n").unwrap();
    let mut app = onboarding_app(&fixture, false);
    crate::tui::tests::destination(&mut app, Tab::Files, 80, 24);
    let task = app.activate(Action::Secrets).unwrap();
    run_task(&mut app, &fixture, task);
    key(&mut app, KeyCode::Down);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Local file found. No encrypted copy yet.") && !screen.contains("Esc Back"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::Esc).is_none());
    assert!(render(&app, 80, 24).contains("Local file found"));

    assert!(key(&mut app, KeyCode::Char('i')).is_none());
    assert!(render(&app, 80, 24).contains("This computer's public key"));
    let task = key(&mut app, KeyCode::Char('n')).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Your private key unlocks files"));
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    let keys = render(&app, 120, 30);
    assert!(
        keys.contains("This computer's public key")
            && keys.contains("Add public key")
            && keys.contains("Esc Back"),
        "{keys}"
    );
    assert!(
        keys.contains("Share only public keys that start with age1.")
            && !keys.contains("AGE-SECRET-KEY"),
        "{keys}"
    );
    assert!(
        keys.contains(
            dort_core::secrets::private_key_path(&fixture.host)
                .to_str()
                .unwrap()
        ),
        "{keys}"
    );
    assert!(
        keys.contains(
            dort_core::secrets::public_keys_path(&fixture.root)
                .to_str()
                .unwrap()
        ),
        "{keys}"
    );
    assert!(
        keys.contains("Choose Add this key so this computer can unlock new saves"),
        "{keys}"
    );
    let task = key(&mut app, KeyCode::Char('a')).unwrap();
    run_task(&mut app, &fixture, task);
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);

    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Import existing file") && !screen.contains("Edit encrypted copy"),
        "{screen}"
    );
    assert!(key(&mut app, KeyCode::Char('e')).is_none());
    assert!(app.open_secret_editor.is_none());
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    let review = render(&app, 80, 24);
    assert!(
        review.contains("Local file (unchanged)") && review.contains("Create encrypted file"),
        "{review}"
    );
    assert!(
        review.contains("Esc Back") && !review.contains(marker),
        "{review}"
    );
    assert!(app.open_secret_editor.is_none());
    assert!(!cipher.exists());
    let task = approve(&mut app);
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Encrypted copy saved. Local file unchanged."));
    assert_eq!(fs::read_to_string(&target).unwrap(), marker);
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(
        fs::read(&cipher)
            .unwrap()
            .starts_with(b"age-encryption.org/v1\n")
    );
    key(&mut app, KeyCode::Esc);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Review deploy")
            && screen.contains("Edit encrypted copy")
            && screen.contains("An encrypted copy exists"),
        "{screen}"
    );
    let task = key(&mut app, KeyCode::Enter).unwrap();
    run_task(&mut app, &fixture, task);
    assert!(render(&app, 80, 24).contains("Deploy secret"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Up);
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("Enter Create new secret")
            && screen.contains("No local file or encrypted copy yet"),
        "{screen}"
    );
}
