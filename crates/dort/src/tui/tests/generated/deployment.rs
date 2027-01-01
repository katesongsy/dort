use super::*;

#[test]
fn first_deployment_requires_a_ready_review_and_a_separate_approval_at_narrow_widths() {
    for (width, height) in [(48, 14), (80, 24)] {
        let mut w = Workshop::new(width, height);
        let declaration = r#"schema = 1
[[files]]
id = "settings"
mode = "template"
source = "settings.tmpl"
target = "~/settings"
"#;
        let mut expected = "  text\r\n".repeat(40);
        expected.push_str(&format!("{}END\t\\\x1b  ", "x".repeat(67)));
        fs::write(w.repo.join("dort.toml"), declaration).unwrap();
        fs::write(w.repo.join("settings.tmpl"), &expected).unwrap();
        w.run(Task::Refresh);
        let target = w.host.home.join("settings");
        w.screen();
        w.press(KeyCode::Enter);
        let screen = w.screen();
        assert!(screen.contains("Review deployment"), "{screen}");
        if width == 80 {
            let task = click_label(&mut w.app, width, height, "Review deployment").unwrap();
            w.run(task);
        } else {
            w.press(KeyCode::Enter);
        }
        let screen = w.screen();
        assert!(
            screen.contains("Review first deployment: settings"),
            "{screen}"
        );
        assert!(screen.contains("Permissions: 0600"), "{screen}");
        assert!(!screen.contains("y Deploy generated file"), "{screen}");
        w.press(KeyCode::Char('y'));
        w.press(KeyCode::Enter);
        assert!(!target.exists());
        w.press(KeyCode::End);
        w.press(KeyCode::Char('y'));
        assert!(!target.exists(), "approval before the tail is drawn");
        let screen = w.screen();
        let joined = screen.lines().map(str::trim_end).collect::<String>();
        assert!(joined.contains("END\\t\\\\\\x1b\\x20\\x20"), "{screen}");
        assert!(screen.contains("End of rendered output"), "{screen}");
        assert!(screen.contains("Deploy generated file"), "{screen}");
        w.press(KeyCode::Esc);
        assert!(!target.exists());
        assert!(w.screen().contains("Generated file preview"));
        w.press(KeyCode::Enter);
        w.screen();
        w.press(KeyCode::End);
        w.screen();
        w.press(KeyCode::Char('y'));
        let screen = w.screen();
        assert!(screen.contains("Deployed generated file"), "{screen}");
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());
        w.press(KeyCode::Char('y'));
        assert_eq!(w.manifest(), declaration);
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 1);
        w.press(KeyCode::Esc);
        w.run(Task::PreviewGenerated("settings".into()));
        let screen = w.screen();
        assert!(screen.contains("Up to date"), "{screen}");
        assert!(!screen.contains("Review deployment"), "{screen}");
        fs::remove_file(&target).unwrap();
        w.run(Task::PreviewGenerated("settings".into()));
        let screen = w.screen();
        assert!(screen.contains("Local file deleted"), "{screen}");
        assert!(!screen.contains("Review deployment"), "{screen}");
        assert!(screen.contains("Review recreation"), "{screen}");
        w.press(KeyCode::Enter);
        w.press(KeyCode::Char('y'));
        assert!(!target.exists());
        assert!(w.review().contains("Detected: Local file deleted"));
    }
}

#[test]
fn dry_run_and_blocked_deployment_never_offer_approval() {
    let mut w = Workshop::new(80, 24);
    fs::write(
        w.repo.join("dort.toml"),
        "schema=1\n[[files]]\nid='settings'\nmode='template'\ntarget='~/settings'\ntemplate='value'\n",
    )
    .unwrap();
    w.run(Task::Refresh);
    let target = w.host.home.join("settings");
    w.screen();
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("Generated file preview"), "{screen}");
    fs::write(&target, b"existing").unwrap();
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("already exists"), "{screen}");
    assert!(!screen.contains("Deploy generated file"), "{screen}");
    assert_eq!(fs::read(&target).unwrap(), b"existing");
    w.press(KeyCode::Esc);
    fs::remove_file(&target).unwrap();
    w.app.dry_run = true;
    w.screen();
    w.press(KeyCode::Enter);
    w.screen();
    w.press(KeyCode::End);
    let screen = w.screen();
    assert!(!screen.contains("y Deploy generated file"), "{screen}");
    w.press(KeyCode::Char('y'));
    assert!(!target.exists());
}

fn tracked(w: &mut Workshop) -> (std::path::PathBuf, std::path::PathBuf) {
    fs::write(
        w.repo.join("dort.toml"),
        "schema=1\n[[files]]\nid='settings'\nmode='template'\ntarget='~/settings'\nsource='file.tmpl'\npermissions='0600'\n",
    )
    .unwrap();
    let source = w.repo.join("file.tmpl");
    fs::write(&source, b"keep\nold value\n").unwrap();
    dort_core::generated::Deployment::prepare(&w.host, None, "settings", &[])
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    w.run(Task::Refresh);
    (source, w.host.home.join("settings"))
}

#[test]
fn tracked_update_displays_exact_escaped_diff_and_requires_a_fresh_approval() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = Workshop::new(48, 14);
    let (source, target) = tracked(&mut w);
    let proposed = format!("keep\n{}END\t\\\x1b  ", "x".repeat(82));
    fs::write(&source, &proposed).unwrap();
    let manifest = w.manifest().replace("0600", "0644");
    fs::write(w.repo.join("dort.toml"), &manifest).unwrap();

    w.screen();
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("Review update"), "{screen}");
    assert!(!screen.contains("Review deployment"));
    let task = click_label(&mut w.app, w.width, w.height, "Enter Review update").unwrap();
    w.run(task);
    let permissions = "Permissions: 0600 -> 0644";
    let mut screen = w.screen();
    for _ in 0..100 {
        if screen.contains(permissions) {
            break;
        }
        w.press(KeyCode::PageDown);
        screen = w.screen();
    }
    assert!(screen.contains(permissions), "{screen}");
    w.press(KeyCode::Home);
    w.screen();
    assert!(w.review().contains("Final newline: Yes -> No"));
    assert!(w.review().contains("OLD | old\\x20value\\n"));
    assert!(!w.review().contains("OLD | keep"));
    assert!(!w.review().contains('\x1b'));
    w.press(KeyCode::Enter);
    w.press(KeyCode::Char('y'));
    w.press(KeyCode::End);
    w.press(KeyCode::Char('y'));
    assert_eq!(fs::read(&target).unwrap(), b"keep\nold value\n");
    let screen = w.screen();
    assert!(screen.contains("End of update review"), "{screen}");
    let joined = screen.lines().map(str::trim_end).collect::<String>();
    assert!(joined.contains("END\\t\\\\\\x1b\\x20\\x20"), "{screen}");
    assert!(screen.contains("Update generated file"));
    w.press(KeyCode::Esc);
    let screen = w.screen();
    assert!(!screen.contains("Generated file preview"), "{screen}");
    assert!(screen.contains("settings"), "{screen}");
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 1);

    w.app.dry_run = true;
    w.press(KeyCode::Enter);
    w.press(KeyCode::Enter);
    w.screen();
    w.press(KeyCode::End);
    let screen = w.screen();
    assert!(screen.contains("End of update review"), "{screen}");
    assert!(!screen.contains("Update generated file"), "{screen}");
    w.press(KeyCode::Char('y'));
    assert_eq!(fs::read(&target).unwrap(), b"keep\nold value\n");
    w.press(KeyCode::Esc);
    w.app.dry_run = false;

    w.press(KeyCode::Enter);
    w.press(KeyCode::Enter);
    w.approve();
    let screen = w.screen();
    assert!(screen.contains("Generated update recorded"), "{screen}");
    let metadata = fs::metadata(&target).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o644);
    use std::os::unix::fs::MetadataExt;
    w.press(KeyCode::Char('y'));
    let private = fs::read_dir(&w.host.home)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap();
    let saved = fs::read_dir(private)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::read(saved).unwrap(), b"keep\nold value\n");
    assert_eq!(fs::read(&target).unwrap(), proposed.as_bytes());
    assert_eq!(fs::metadata(&target).unwrap().ino(), metadata.ino());
    w.press(KeyCode::Esc);
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("Up to date"), "{screen}");
    assert!(!screen.contains("Review update"));
}

#[test]
fn tracked_update_rejects_stale_input_and_live_edits() {
    for change_live in [false, true] {
        let mut w = Workshop::new(80, 24);
        let (source, target) = tracked(&mut w);
        fs::write(&source, "proposed").unwrap();
        w.screen();
        w.press(KeyCode::Enter);
        w.press(KeyCode::Enter);
        assert!(w.review().contains("NEW | proposed"));
        if change_live {
            fs::write(&target, "local edit").unwrap();
        } else {
            fs::write(&source, "later proposal").unwrap();
        }
        w.approve();
        let screen = w.screen();
        let text = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(text.contains("Open a new review"), "{screen}");
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            if change_live {
                "local edit"
            } else {
                "keep\nold value\n"
            }
        );
        assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 1);
        if change_live {
            w.press(KeyCode::Esc);
            w.run(Task::PreviewGenerated("settings".into()));
            let screen = w.screen();
            assert!(screen.contains("Local edits"), "{screen}");
            assert!(!screen.contains("Review update"));
            assert!(screen.contains("Review replacement"), "{screen}");
            w.press(KeyCode::Enter);
            assert!(w.review().contains("OLD | local\\x20edit"));
        }
    }
}

#[test]
fn local_generated_reviews_keep_by_default_and_apply_only_the_named_action_at_the_end() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    for (width, height, recreate) in [(48, 14, false), (80, 24, true)] {
        let mut w = Workshop::new(width, height);
        let (source, dest) = tracked(&mut w);
        let proposed = "keep\n".to_owned() + &"another line\n".repeat(30) + "proposed\tend";
        fs::write(&source, &proposed).unwrap();
        let local = b"keep\nlocal edit\r\n";
        let (label, confirm, end, status, inode) = if recreate {
            fs::remove_file(&dest).unwrap();
            (
                "Review recreation",
                "Recreate generated file",
                "End of recreation review",
                "Generated recreation recorded",
                None,
            )
        } else {
            fs::write(&dest, local).unwrap();
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o640)).unwrap();
            (
                "Review replacement",
                "Replace generated file",
                "End of replacement review",
                "Generated replacement recorded",
                Some(fs::metadata(&dest).unwrap().ino()),
            )
        };
        let old = inode.map(|_| local.to_vec());
        for cancel in [true, false] {
            w.screen();
            w.press(KeyCode::Enter);
            let screen = w.screen();
            assert!(screen.contains(label), "{screen}");
            assert!(!screen.contains("Review update") && !screen.contains("Review deployment"));
            let task = click_label(&mut w.app, width, height, &format!("Enter {label}")).unwrap();
            w.run(task);
            let review = w.review();
            assert!(review.contains("NEW | proposed\\tend"));
            if recreate {
                assert!(review.contains("Detected: Local file deleted"));
                assert!(review.contains("Permissions: Missing -> 0600"));
                assert!(!review.contains("OLD |"));
            } else {
                assert!(review.contains("Detected: Local edits and permissions changed"));
                assert!(review.contains("Permissions: 0640 -> 0600"));
                assert!(review.contains("SAME | keep\\n"));
                assert!(review.contains("OLD | local\\x20edit\\r\\n"));
            }
            assert!(!w.screen().contains(confirm));
            w.press(KeyCode::Enter);
            w.press(KeyCode::Char('y'));
            assert_eq!(fs::read(&dest).ok(), old);
            w.press(KeyCode::End);
            w.press(KeyCode::Char('y'));
            assert_eq!(fs::read(&dest).ok(), old);
            let screen = w.screen();
            assert!(screen.contains(end) && screen.contains(confirm), "{screen}");
            if cancel {
                w.press(KeyCode::Esc);
                assert_eq!(fs::read(&dest).ok(), old);
                assert_eq!(
                    fs::read_dir(&w.host.home).unwrap().count(),
                    usize::from(inode.is_some())
                );
            } else {
                w.press(KeyCode::Char('y'));
            }
        }
        let screen = w.screen();
        assert!(screen.contains(status), "{screen}");
        assert_eq!(fs::read(&dest).unwrap(), proposed.as_bytes());
        let published = fs::metadata(&dest).unwrap();
        assert_eq!(published.mode() & 0o7777, 0o600);
        let artifact = fs::read_dir(&w.host.home)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.is_dir())
            .unwrap()
            .join("file");
        if let Some(inode) = inode {
            assert_eq!(fs::read(&artifact).unwrap(), local);
            let retained = fs::metadata(&artifact).unwrap();
            assert_eq!(retained.ino(), inode);
            assert_eq!(retained.mode() & 0o7777, 0o640);
        } else {
            assert!(!artifact.exists());
            assert!(!screen.contains("retained"));
        }
        w.press(KeyCode::Char('y'));
        assert_eq!(fs::metadata(&dest).unwrap().ino(), published.ino());
    }
}

#[test]
fn unrecorded_existing_preview_opens_replacement_review_and_retains_the_file() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut w = Workshop::new(80, 24);
    fs::write(
        w.repo.join("dort.toml"),
        "schema=1\n[[files]]\nid='settings'\nmode='template'\ntarget='~/settings'\nsource='file.tmpl'\npermissions='0600'\n",
    )
    .unwrap();
    fs::write(w.repo.join("file.tmpl"), b"proposed\n").unwrap();
    let target = w.host.home.join("settings");
    let old = b"keep\nlocal\n";
    fs::write(&target, old).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let inode = fs::metadata(&target).unwrap().ino();
    w.run(Task::Refresh);
    w.screen();
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("Unrecorded existing file"), "{screen}");
    assert!(screen.contains("Keep the existing file"), "{screen}");
    assert!(screen.contains("Review replacement"), "{screen}");
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("Review generated replacement"), "{screen}");
    let review = w.review();
    assert!(review.contains("Detected: Unrecorded existing file"));
    assert!(review.contains("Permissions: 0640 -> 0600"));
    assert!(review.contains("Last deployed permissions: None recorded"));
    assert!(review.contains("Retain local file at"));
    assert!(review.contains("OLD | keep\\n"));
    assert!(review.contains("OLD | local\\n"));
    assert!(review.contains("NEW | proposed\\n"));
    w.press(KeyCode::Esc);
    assert_eq!(fs::read(&target).unwrap(), old);

    w.run(Task::PreviewGenerated("settings".into()));
    w.screen();
    w.press(KeyCode::Enter);
    w.screen();
    w.press(KeyCode::End);
    w.screen();
    w.approve();
    let screen = w.screen();
    assert!(
        screen.contains("Generated replacement recorded"),
        "{screen}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"proposed\n");
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o7777, 0o600);
    let artifact = fs::read_dir(&w.host.home)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap()
        .join("file");
    assert_eq!(fs::read(&artifact).unwrap(), old);
    let retained = fs::metadata(&artifact).unwrap();
    assert_eq!(retained.ino(), inode);
    assert_eq!(retained.mode() & 0o7777, 0o640);
    w.press(KeyCode::Esc);
    w.run(Task::PreviewGenerated("settings".into()));
    let screen = w.screen();
    assert!(screen.contains("Up to date"), "{screen}");
    assert!(!screen.contains("Review replacement"), "{screen}");
}

#[test]
fn update_refuses_when_the_full_review_exceeds_the_display_limit() {
    let mut w = Workshop::new(80, 24);
    let (source, target) = tracked(&mut w);
    fs::write(source, " ".repeat(20_000)).unwrap();
    w.screen();
    w.press(KeyCode::Enter);
    w.press(KeyCode::Enter);
    let screen = w.screen();
    assert!(screen.contains("too large to display"), "{screen}");
    w.press(KeyCode::End);
    w.press(KeyCode::Char('y'));
    assert_eq!(fs::read(&target).unwrap(), b"keep\nold value\n");
    assert_eq!(fs::read_dir(&w.host.home).unwrap().count(), 1);
}

#[test]
fn interrupted_generated_actions_have_explicit_recovery_and_truthful_effects() {
    use dort_core::generated::UpdateAction;
    for (action, notice, effect) in [
        (
            UpdateAction::Update,
            "Generated update needs recovery",
            "It does not replace either file.",
        ),
        (
            UpdateAction::Replace,
            "Generated replacement needs recovery",
            "It does not replace either file.",
        ),
        (
            UpdateAction::Recreate,
            "Generated recreation needs recovery",
            "Recovery never creates the file",
        ),
    ] {
        check_generated_recovery(action, notice, effect);
    }
}

fn check_generated_recovery(
    action: dort_core::generated::UpdateAction,
    notice: &str,
    effect: &str,
) {
    use crate::tui::actions::{Output, Pending};
    use dort_core::generated::{ExchangeStatus, UpdateLocation, UpdateOutcome};
    let mut w = Workshop::new(80, 24);
    let location = || UpdateLocation {
        destination: "/home/settings".into(),
        artifact: "/home/.saved/file".into(),
        stage_device: 12,
        stage_inode: 34,
        action,
    };
    w.app.complete(Ok(Output::GeneratedUpdated(Some(
        UpdateOutcome::NeedsRecovery {
            location: location(),
            exchange: ExchangeStatus::Unknown,
            reason: "The files changed.".into(),
        },
    ))));
    let screen = w.screen();
    assert!(
        screen.contains("The new file may already be visible"),
        "{screen}"
    );
    assert!(screen.contains("/home/.saved/file"), "{screen}");
    assert!(screen.contains("Enter Done"), "{screen}");
    assert!(!screen.contains("h Recovery") && !screen.contains("No changes were made"));

    assert!(w.app.key(key(KeyCode::Enter), w.width, w.height).is_none());
    w.app.key(key(KeyCode::Char('r')), w.width, w.height);
    assert!(w.app.tab == crate::tui::app::Tab::Recovery);
    w.app.complete(Ok(Output::History {
        operation_history: None,
        environments: Default::default(),
        conversion_recovery: None,
        rows: vec![],
        error: None,
        generated_recovery: Some(Ok(location())),
    }));
    let screen = w.screen();
    assert!(screen.contains(notice), "{screen}");
    assert!(screen.contains("Blocked writes: 1"), "{screen}");
    assert!(matches!(
        click_label(&mut w.app, w.width, w.height, "Review generated recovery"),
        Some(Task::ReviewGeneratedRecovery),
    ));
    w.app
        .complete(Ok(Output::Preview(Pending::GeneratedRecovery(location()))));
    assert!(
        w.app
            .key(key(KeyCode::Char('y')), w.width, w.height)
            .is_none()
    );
    let screen = w.screen();
    assert!(screen.contains(effect), "{screen}");
    assert!(matches!(
        crate::tui::tests::approve_ready(&mut w.app, w.width, w.height),
        Some(Task::Execute(_)),
    ));
    assert!(
        w.app
            .key(key(KeyCode::Char('y')), w.width, w.height)
            .is_none()
    );
}
