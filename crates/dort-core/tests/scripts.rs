mod support;
use dort_core::{
    Manifest,
    git::Git,
    local::RepositoryRegistry,
    scripts::{self, Preview, Status},
    state::WriterLock,
};
use std::{collections::BTreeSet, fs, path::PathBuf, process::Command};
use support::TestHome;

const SCRIPT: &str = "schema=1\n[[scripts]]\nid='setup'\nsource='scripts/setup.sh'\n";
#[test]
fn strict_script_manifest() {
    let manifest = Manifest::parse(SCRIPT).unwrap();
    assert_eq!(manifest.scripts[0].timeout_seconds, 300);
    for text in [
        SCRIPT.replace("scripts/setup.sh", "../setup.sh"),
        SCRIPT.replace("scripts/setup.sh", "scripts/.git/setup.sh"),
        SCRIPT.replace("scripts/setup.sh", "scripts//setup.sh"),
        format!("{SCRIPT}interpreter='python'\n"),
        format!("{SCRIPT}requires=['missing']\n"),
        format!("{SCRIPT}requires_files=['missing']\n"),
        format!("{SCRIPT}profiles=['unknown']\n"),
        format!("{SCRIPT}timeout_seconds=0\n"),
        format!("{SCRIPT}bogus=true\n"),
        format!("{SCRIPT}{}", SCRIPT.trim_start_matches("schema=1\n")),
    ] {
        assert!(Manifest::parse(&text).is_err(), "{text}");
    }
    assert!(Manifest::parse("schema=1").unwrap().scripts.is_empty());
}
struct Fixture {
    home: TestHome,
    root: PathBuf,
    git: Git,
    executable: PathBuf,
}
impl Fixture {
    fn new(body: &str, fields: &str) -> Option<Self> {
        let executable = [
            "/usr/bin/git",
            "/usr/local/bin/git",
            "/opt/homebrew/bin/git",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())?;
        // The production executor refuses root.
        if rustix::process::geteuid().as_raw() == 0 {
            return None;
        }
        let home = TestHome::new();
        let root = home.sandbox.path().canonicalize().unwrap().join("repo");
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("dort.toml"), format!("{SCRIPT}{fields}")).unwrap();
        fs::write(root.join("scripts/setup.sh"), body).unwrap();
        let git = Git::new(executable.clone()).unwrap();
        let fixture = Self {
            home,
            root,
            git,
            executable,
        };
        fixture.git(&["init", "--initial-branch=main"]);
        fixture.git(&["add", "--all"]);
        fixture.git(&["commit", "-m", "fixture"]);
        let lock = WriterLock::acquire(&fixture.home.host).unwrap();
        RepositoryRegistry::register(&fixture.home.host, &lock, &fixture.root).unwrap();
        drop(lock);
        Some(fixture)
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new(&self.executable)
            .env_clear()
            .env("HOME", &self.home.host.home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(&self.root)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
    }
    fn preview(&self) -> dort_core::Result<Preview> {
        Preview::prepare(
            &self.home.host,
            &self.root,
            &[],
            "setup",
            &self.git,
            &["/usr/bin".into(), "/bin".into()],
        )
    }
    fn run(&self, preview: Preview, cancel: bool) -> dort_core::Result<scripts::RunResult> {
        let lock = WriterLock::acquire(&self.home.host).unwrap();
        preview
            .approve()
            .execute(&self.home.host, &self.git, &lock, &BTreeSet::new(), || {
                cancel
            })
    }
}
#[test]
fn preview_is_read_only_and_approved_run_uses_literal_args_and_private_snapshot() {
    let Some(f) = Fixture::new(
        "printf '%s' \"$1\" > \"$HOME/sentinel\"\nprintf '%s' \"$PWD\"\n",
        "args=['hello; $HOME']\n",
    ) else {
        return;
    };
    let preview = f.preview().unwrap();
    assert!(!f.home.host.home.join("sentinel").exists());
    assert!(!preview.review().dirty_source);
    let result = f.run(preview, false).unwrap();
    assert_eq!(result.attempt.status, Status::Succeeded);
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "hello; $HOME"
    );
    assert!(result.stdout.contains("scripts-attempts/script-"));
    assert!(!std::path::Path::new(&result.stdout).exists());
    let history = scripts::history(&f.home.host, &f.root).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, Status::Succeeded);
    let record = fs::read_to_string(
        f.home
            .host
            .state_dir
            .join(format!("scripts-attempts/{}.json", history[0].id)),
    )
    .unwrap();
    assert!(!record.contains("hello; $HOME"));
    assert!(!record.contains("sentinel"));
}
#[test]
fn changed_and_untracked_source_cannot_run() {
    let Some(f) = Fixture::new("true\n", "") else {
        return;
    };
    let preview = f.preview().unwrap();
    fs::write(
        f.root.join("scripts/setup.sh"),
        "touch \"$HOME/sentinel\"\n",
    )
    .unwrap();
    assert!(f.run(preview, false).is_err());
    assert!(!f.home.host.home.join("sentinel").exists());
    assert!(f.preview().unwrap().review().dirty_source);
    f.git(&["rm", "--cached", "scripts/setup.sh"]);
    assert!(f.preview().is_err());
}
#[test]
fn hardlinks_and_symlinks_are_rejected() {
    let Some(f) = Fixture::new("true\n", "") else {
        return;
    };
    let source = f.root.join("scripts/setup.sh");
    let other = f.root.join("other");
    fs::hard_link(&source, &other).unwrap();
    assert!(f.preview().is_err());
    fs::remove_file(&source).unwrap();
    std::os::unix::fs::symlink(&other, &source).unwrap();
    assert!(f.preview().is_err());
}
#[test]
fn failure_timeout_and_cancel_are_durable() {
    let Some(f) = Fixture::new("printf '\\033[31m'; exit 7\n", "timeout_seconds=1\n") else {
        return;
    };
    let result = f.run(f.preview().unwrap(), false).unwrap();
    assert_eq!(result.attempt.status, Status::Failed);
    assert_eq!(result.attempt.exit_code, Some(7));
    assert!(!result.stdout.contains('\x1b'));
    fs::write(f.root.join("scripts/setup.sh"), "sleep 30\n").unwrap();
    let result = f.run(f.preview().unwrap(), false).unwrap();
    assert_eq!(result.attempt.status, Status::TimedOut);
    let result = f.run(f.preview().unwrap(), true).unwrap();
    assert_eq!(result.attempt.status, Status::Cancelled);
    assert_eq!(scripts::history(&f.home.host, &f.root).unwrap().len(), 3);
}
#[test]
fn output_is_bounded_and_both_streams_drained() {
    let Some(f) = Fixture::new(
        "head -c 100000 /dev/zero; head -c 100000 /dev/zero >&2\n",
        "",
    ) else {
        return;
    };
    let result = f.run(f.preview().unwrap(), false).unwrap();
    assert_eq!(result.attempt.status, Status::Succeeded);
    assert!(result.attempt.stdout_truncated && result.attempt.stderr_truncated);
}

#[test]
fn missing_required_link_and_inactive_profiles_block_review() {
    let Some(f) = Fixture::new(
        "true\n",
        "requires_files=['config']\n[[files]]\nid='config'\nsource='files/config'\ntarget='~/config'\nmode='link'\n",
    ) else {
        return;
    };
    fs::create_dir(f.root.join("files")).unwrap();
    fs::write(f.root.join("files/config"), "setting=true\n").unwrap();
    assert!(f.preview().is_err());
    std::os::unix::fs::symlink(f.root.join("files/config"), f.home.host.home.join("config"))
        .unwrap();
    assert!(f.preview().is_ok());
    let declaration = fs::read_to_string(f.root.join("dort.toml")).unwrap();
    let declaration = declaration
        .replace("schema=1\n", "schema=1\n[profiles]\navailable=['dev']\n")
        .replace("requires_files", "profiles=['dev']\nrequires_files");
    fs::write(f.root.join("dort.toml"), declaration).unwrap();
    assert!(f.preview().is_err());
}

const PIN_FILE: &str =
    "[[files]]\nid='config'\nsource='files/config'\ntarget='~/config'\nmode='link'\n";

fn install_pin_fixture(f: &Fixture) {
    fs::create_dir(f.root.join("files")).unwrap();
    fs::write(f.root.join("files/config"), "first\n").unwrap();
    f.git(&["add", "files/config"]);
    f.git(&["commit", "-m", "config"]);
    std::os::unix::fs::symlink(f.root.join("files/config"), f.home.host.home.join("config"))
        .unwrap();
}

fn pin_config(f: &Fixture) {
    dort_core::sync::Preview::pin(&f.home.host, &f.root, &f.executable, "config")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
}

fn release_pin(f: &Fixture) {
    dort_core::sync::Preview::switch_to_live(&f.home.host, &f.root, "config")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
}

#[test]
fn unrelated_pinned_file_does_not_block_a_script() {
    let Some(f) = Fixture::new("printf ready\n", PIN_FILE) else {
        return;
    };
    install_pin_fixture(&f);
    pin_config(&f);

    let preview = f.preview().unwrap();
    assert!(preview.review().pinned_required_files.is_empty());
    assert_eq!(f.run(preview, false).unwrap().stdout, "ready");

    // Repair of an unrelated link belongs to Files, not script prerequisites.
    fs::remove_file(f.home.host.home.join("config")).unwrap();
    assert_eq!(f.run(f.preview().unwrap(), false).unwrap().stdout, "ready");
}

#[test]
fn unrelated_pin_does_not_block_an_independent_required_live_file() {
    let Some(f) = Fixture::new(
        "cat \"$HOME/other\"\n",
        &format!(
            "requires_files=['other']\n{PIN_FILE}[[files]]\nid='other'\nsource='files/other'\ntarget='~/other'\nmode='link'\n"
        ),
    ) else {
        return;
    };
    install_pin_fixture(&f);
    fs::write(f.root.join("files/other"), "other file\n").unwrap();
    std::os::unix::fs::symlink(f.root.join("files/other"), f.home.host.home.join("other")).unwrap();
    pin_config(&f);
    fs::remove_file(f.home.host.home.join("config")).unwrap();
    let preview = f.preview().unwrap();
    assert!(preview.review().pinned_required_files.is_empty());
    assert_eq!(
        preview.review().required_files[0].path,
        f.root.join("files/other")
    );
    assert_eq!(f.run(preview, false).unwrap().stdout, "other file\n");
}

#[test]
fn required_pin_uses_verified_retained_content_and_rechecks_the_link() {
    let Some(f) = Fixture::new(
        "cat \"$HOME/config\"\n",
        &format!("requires_files=['config']\n{PIN_FILE}"),
    ) else {
        return;
    };
    install_pin_fixture(&f);
    pin_config(&f);
    let target = f.home.host.home.join("config");
    let retained = fs::read_link(&target).unwrap();
    fs::write(f.root.join("files/config"), "live edit\n").unwrap();

    let preview = f.preview().unwrap();
    assert_eq!(preview.review().required_files[0].path, retained);
    assert!(
        preview
            .review()
            .pinned_required_files
            .contains_key("config")
    );
    assert_eq!(f.run(preview, false).unwrap().stdout, "first\n");

    // A deleted checkout copy also leaves a verified pin usable.
    fs::remove_file(f.root.join("files/config")).unwrap();
    let preview = f.preview().unwrap();
    fs::remove_file(&target).unwrap();
    assert!(f.preview().is_err());
    assert!(f.run(preview, false).is_err());
    // A live link is not the approved retained link, even if it is owned.
    std::os::unix::fs::symlink(f.root.join("files/config"), &target).unwrap();
    assert!(f.preview().is_err());
    assert_eq!(scripts::history(&f.home.host, &f.root).unwrap().len(), 1);
}

#[test]
fn required_pin_rejects_tampered_retained_file_and_stale_review() {
    use std::os::unix::fs::PermissionsExt;
    let Some(f) = Fixture::new(
        "cat \"$HOME/config\"\n",
        &format!("requires_files=['config']\n{PIN_FILE}"),
    ) else {
        return;
    };
    install_pin_fixture(&f);
    pin_config(&f);
    let preview = f.preview().unwrap();
    let retained = fs::read_link(f.home.host.home.join("config")).unwrap();
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&retained, "changed retained bytes\n").unwrap();
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o400)).unwrap();

    assert!(f.preview().is_err());
    assert!(f.run(preview, false).is_err());
    assert!(scripts::history(&f.home.host, &f.root).unwrap().is_empty());
}

#[test]
fn on_change_tracks_deployed_pin_bytes_not_checkout_edits_or_retained_paths() {
    let Some(f) = Fixture::new(
        "cat \"$HOME/config\" >> \"$HOME/sentinel\"\n",
        &format!("policy='on-change'\nrequires_files=['config']\n{PIN_FILE}"),
    ) else {
        return;
    };
    install_pin_fixture(&f);
    assert!(apply(&f, false, true).complete());
    let fingerprint = || {
        f.preview()
            .unwrap()
            .change_fingerprint(&Default::default(), &Default::default())
            .unwrap()
    };
    let live = fingerprint();
    pin_config(&f);
    assert_eq!(fingerprint(), live);
    assert!(apply(&f, false, false).complete());
    fs::write(f.root.join("files/config"), "second\n").unwrap();
    assert_eq!(fingerprint(), live);
    assert!(apply(&f, false, false).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "first\n"
    );
    release_pin(&f);
    assert_ne!(fingerprint(), live);
    assert!(environment(&f, false).has_script_review());
    assert!(apply(&f, false, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "first\nsecond\n"
    );
}

#[test]
fn on_change_distinguishes_shared_source_links_with_different_effective_bytes() {
    let Some(f) = Fixture::new(
        "true\n",
        &format!(
            "policy='on-change'\nrequires_files=['config','other']\n{PIN_FILE}[[files]]\nid='other'\nsource='files/config'\ntarget='~/other'\nmode='link'\n"
        ),
    ) else {
        return;
    };
    install_pin_fixture(&f);
    std::os::unix::fs::symlink(f.root.join("files/config"), f.home.host.home.join("other"))
        .unwrap();
    let fingerprint = || {
        f.preview()
            .unwrap()
            .change_fingerprint(&Default::default(), &Default::default())
            .unwrap()
    };
    let live = fingerprint();
    pin_config(&f);
    // Both bindings still contain identical bytes.
    assert_eq!(fingerprint(), live);
    fs::write(f.root.join("files/config"), "second\n").unwrap();
    let mixed = fingerprint();
    assert_ne!(mixed, live);
    let manifest = f.root.join("dort.toml");
    let declarations = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        declarations.replace(
            "requires_files=['config','other']",
            "requires_files=['other','config']",
        ),
    )
    .unwrap();
    assert_eq!(fingerprint(), mixed);
    fs::write(&manifest, declarations).unwrap();
    // Changing the retained and live bindings to the opposite versions is
    // still a material change: each Home target's effective content matters.
    release_pin(&f);
    assert_ne!(fingerprint(), mixed);
    f.git(&["add", "files/config"]);
    f.git(&["commit", "-m", "second config"]);
    pin_config(&f);
    fs::write(f.root.join("files/config"), "first\n").unwrap();
    assert_ne!(fingerprint(), mixed);
    // Only the unpinned Home target changes here; the retained hash is stable.
    let swapped = fingerprint();
    fs::write(f.root.join("files/config"), "third\n").unwrap();
    assert_ne!(fingerprint(), swapped);
}

fn environment(f: &Fixture, resume: bool) -> dort_core::environment::Preview {
    let context = dort_core::environment::ScriptContext::new(
        Some(f.executable.clone()),
        vec!["/usr/bin".into(), "/bin".into()],
    );
    dort_core::environment::Preview::prepare_with_scripts(
        &f.home.host,
        &f.root,
        &[],
        resume,
        None,
        Some(&context),
    )
    .unwrap()
}
fn apply(f: &Fixture, resume: bool, scripts: bool) -> dort_core::environment::Run {
    let preview = environment(f, resume);
    let approval = if scripts {
        preview.approve_script()
    } else {
        preview.approve()
    }
    .unwrap();
    approval
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap()
}
#[test]
fn on_change_runs_after_review_and_skips_same_content_even_after_git_commit() {
    let Some(f) = Fixture::new("printf x >> \"$HOME/sentinel\"\n", "policy='on-change'\n") else {
        return;
    };
    assert!(environment(&f, false).has_script_review());
    let pending = apply(&f, false, false);
    assert!(pending.awaiting_script_review());
    assert!(!f.home.host.home.join("sentinel").exists());
    assert!(apply(&f, true, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    assert!(!environment(&f, false).has_script_review());
    assert!(apply(&f, false, false).complete());
    fs::write(f.root.join("unrelated"), "new").unwrap();
    f.git(&["add", "unrelated"]);
    f.git(&["commit", "-m", "unrelated"]);
    assert!(apply(&f, false, false).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    fs::write(
        f.root.join("scripts/setup.sh"),
        "printf y >> \"$HOME/sentinel\"\n",
    )
    .unwrap();
    assert!(environment(&f, false).has_script_review());
    assert!(apply(&f, false, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "xy"
    );
    let history = scripts::history(&f.home.host, &f.root).unwrap();
    assert_eq!(history.len(), 2);
    assert!(
        history
            .iter()
            .all(|a| a.environment_run.is_some() && a.change_fingerprint.is_some())
    );
}
#[test]
fn input_bytes_are_snapshotted_and_input_change_makes_script_pending() {
    let Some(f) = Fixture::new(
        "cat scripts/config.txt >> \"$HOME/sentinel\"\n",
        "policy='on-change'\ninputs=['scripts/config.txt']\n",
    ) else {
        return;
    };
    fs::write(f.root.join("scripts/config.txt"), "one").unwrap();
    f.git(&["add", "scripts/config.txt"]);
    assert!(apply(&f, false, true).complete());
    assert!(apply(&f, false, false).complete());
    fs::write(f.root.join("scripts/config.txt"), "two").unwrap();
    let preview = environment(&f, false);
    assert!(preview.has_script_review());
    let approval = preview.approve_script().unwrap();
    fs::write(f.root.join("scripts/config.txt"), "three").unwrap();
    assert!(
        approval
            .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
            .is_err()
    );
    assert!(apply(&f, false, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "onethree"
    );
}
#[test]
fn on_change_waits_for_links_and_orders_scripts_by_after() {
    let Some(f) = Fixture::new(
        "test -L \"$HOME/config\"; printf a >> \"$HOME/sentinel\"\n",
        "policy='on-change'\nrequires_files=['config']\n[[files]]\nid='config'\nsource='files/config'\ntarget='~/config'\nmode='link'\n[[scripts]]\nid='second'\nsource='scripts/second.sh'\npolicy='on-change'\nafter=['setup']\n",
    ) else {
        return;
    };
    fs::create_dir(f.root.join("files")).unwrap();
    fs::write(f.root.join("files/config"), "setting=true\n").unwrap();
    fs::write(
        f.root.join("scripts/second.sh"),
        "printf b >> \"$HOME/sentinel\"\n",
    )
    .unwrap();
    f.git(&["add", "--all"]);
    assert!(!environment(&f, false).has_script_review());
    let run = apply(&f, false, false);
    assert!(run.awaiting_script_review());
    assert!(f.home.host.home.join("config").is_symlink());
    assert!(!f.home.host.home.join("sentinel").exists());
    let run = apply(&f, true, true);
    assert!(run.awaiting_script_review());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "a"
    );
    assert!(apply(&f, true, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "ab"
    );
    assert!(apply(&f, false, false).complete());
}
#[test]
fn failed_script_stops_run_and_cannot_be_replayed_on_resume() {
    let Some(f) = Fixture::new(
        "printf x >> \"$HOME/sentinel\"; exit 4\n",
        "policy='on-change'\n[[scripts]]\nid='second'\nsource='scripts/second.sh'\npolicy='on-change'\nafter=['setup']\n",
    ) else {
        return;
    };
    fs::write(
        f.root.join("scripts/second.sh"),
        "printf y >> \"$HOME/sentinel\"\n",
    )
    .unwrap();
    f.git(&["add", "--all"]);
    let run = apply(&f, false, true);
    assert!(!run.complete());
    assert!(!run.awaiting_script_review());
    assert!(environment(&f, true).blocked());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    let history = scripts::history(&f.home.host, &f.root).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, Status::Failed);
    assert!(environment(&f, false).blocked());
}
#[test]
fn invalid_automatic_dependency_graphs_are_rejected() {
    let second = "[[scripts]]\nid='second'\nsource='scripts/second.sh'\npolicy='on-change'\n";
    for text in [
        format!("{SCRIPT}policy='on-change'\nafter=['missing']\n"),
        format!("{SCRIPT}policy='on-change'\nafter=['setup']\n"),
        format!("{SCRIPT}policy='on-change'\nafter=['second']\n{second}after=['setup']\n"),
        format!("{SCRIPT}policy='manual'\n{second}after=['setup']\n"),
        format!("{SCRIPT}inputs=['scripts/setup.sh']\n"),
    ] {
        assert!(Manifest::parse(&text).is_err(), "{text}");
    }
}

#[test]
fn interrupted_record_blocks_automatic_retry_until_explicit_reviewed_run() {
    let Some(f) = Fixture::new("printf x >> \"$HOME/sentinel\"\n", "policy='on-change'\n") else {
        return;
    };
    assert!(apply(&f, false, true).complete());
    let attempt = scripts::history(&f.home.host, &f.root).unwrap().remove(0);
    let path = f
        .home
        .host
        .state_dir
        .join("scripts-attempts")
        .join(format!("{}.json", attempt.id));
    let mut record: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["status"] = "interrupted".into();
    record["ended"] = serde_json::Value::Null;
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(scripts::history_attempt(&f.home.host, &f.root, &attempt.id).is_err());
    scripts::rebuild_history(&f.home.host).unwrap();
    assert!(!environment(&f, false).has_script_review());
    let run = apply(&f, false, false);
    assert!(!run.complete());
    assert!(!run.awaiting_script_review());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    let preview = f.preview().unwrap();
    let lock = WriterLock::acquire(&f.home.host).unwrap();
    let result = preview
        .approve()
        .execute_with_evidence(
            &f.home.host,
            &f.git,
            &lock,
            scripts::ExecutionEvidence {
                tools: &Default::default(),
                after: &Default::default(),
                environment_run: None,
            },
            || false,
        )
        .unwrap();
    drop(lock);
    assert_eq!(result.attempt.status, Status::Succeeded);
    assert!(apply(&f, true, false).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "xx"
    );
}
#[test]
fn stable_fingerprint_changes_with_verified_tool_facts_not_unrelated_tool_facts() {
    let Some(f) = Fixture::new(
        "true\n",
        "policy='on-change'\nrequires=['rg']\n[[tools]]\nid='rg'\n[tools.install]\nprovider='brew'\npackage='ripgrep'\n",
    ) else {
        return;
    };
    let preview = f.preview().unwrap();
    let mut facts = scripts::ToolFacts::from([("rg".into(), "claim-one".into())]);
    let before = preview
        .change_fingerprint(&facts, &Default::default())
        .unwrap();
    facts.insert("unrelated".into(), "other".into());
    assert_eq!(
        preview
            .change_fingerprint(&facts, &Default::default())
            .unwrap(),
        before
    );
    facts.insert("rg".into(), "claim-two".into());
    assert_ne!(
        preview
            .change_fingerprint(&facts, &Default::default())
            .unwrap(),
        before
    );
}

#[test]
fn script_source_creation_and_edit_use_reviewed_writes() {
    use dort_core::template_files::{self, Change, Outcome};
    let Some(f) = Fixture::new("true\n", "") else {
        return;
    };
    let path = std::path::Path::new("scripts/new.sh");
    let review = template_files::Preview::prepare_script(
        &f.home.host,
        &f.root,
        Change::Create(path.into()),
        "#!/bin/sh\ntrue\n".into(),
    )
    .unwrap();
    assert!(!f.root.join(path).exists());
    assert!(matches!(
        review.approve().execute(&f.home.host).unwrap(),
        Outcome::Created { .. }
    ));
    assert_eq!(
        fs::read_to_string(f.root.join(path)).unwrap(),
        "#!/bin/sh\ntrue\n"
    );
    let before = template_files::show_script(&f.home.host, &f.root, path).unwrap();
    let review = template_files::Preview::prepare_script(
        &f.home.host,
        &f.root,
        Change::Edit(before),
        "false\n".into(),
    )
    .unwrap();
    fs::write(f.root.join(path), "# competing\n").unwrap();
    assert!(review.approve().execute(&f.home.host).is_err());
    assert_eq!(
        fs::read_to_string(f.root.join(path)).unwrap(),
        "# competing\n"
    );
    let before = template_files::show_script(&f.home.host, &f.root, path).unwrap();
    let outcome = template_files::Preview::prepare_script(
        &f.home.host,
        &f.root,
        Change::Edit(before),
        "printf ok\n".into(),
    )
    .unwrap()
    .approve()
    .execute(&f.home.host)
    .unwrap();
    assert!(matches!(outcome, Outcome::Edited(_)));
    assert_eq!(
        fs::read_to_string(f.root.join(path)).unwrap(),
        "printf ok\n"
    );
    assert!(
        template_files::Preview::prepare_script(
            &f.home.host,
            &f.root,
            Change::Create("files/no.sh".into()),
            "true\n".into()
        )
        .is_err()
    );
    assert!(!f.home.host.home.join("sentinel").exists());
}

fn interrupted_snapshot(f: &Fixture) -> (String, PathBuf) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let attempt = scripts::history(&f.home.host, &f.root).unwrap().remove(0);
    let id = attempt.id.clone();
    let state = f.home.host.state_dir.join("scripts-attempts");
    let snapshot = state.join("script-synthetic-orphan");
    fs::create_dir(&snapshot).unwrap();
    fs::set_permissions(&snapshot, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(snapshot.join("scripts")).unwrap();
    fs::write(snapshot.join("scripts/setup.sh"), "true\n").unwrap();
    let metadata = fs::metadata(&snapshot).unwrap();
    let path = state.join(format!("{id}.json"));
    let mut record: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let proof = record["change_fingerprint"].clone();
    record["status"] = "interrupted".into();
    record["ended"] = serde_json::Value::Null;
    record["snapshot"] = serde_json::json!({"name":"script-synthetic-orphan","device":metadata.dev(),"inode":metadata.ino()});
    record["snapshot_cleaned"] = false.into();
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    scripts::rebuild_history(&f.home.host).unwrap();
    let run = dort_core::local::repository_state_path(&f.home.host, &attempt.repository_id)
        .unwrap()
        .join("environment/run.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&run).unwrap()).unwrap();
    saved["scripts"][0]["progress"] = serde_json::json!({"state":"uncertain","check":proof});
    saved["problem"] = "Interrupted".into();
    fs::write(run, serde_json::to_vec(&saved).unwrap()).unwrap();
    (id, snapshot)
}
#[test]
fn reconcile_interrupted_attempt_does_not_mark_success_and_resume_needs_review() {
    let Some(f) = Fixture::new("printf x >> \"$HOME/sentinel\"\n", "policy='on-change'\n") else {
        return;
    };
    assert!(apply(&f, false, true).complete());
    let (id, snapshot) = interrupted_snapshot(&f);
    assert!(environment(&f, true).blocked());
    let review = scripts::RecoveryPreview::prepare(&f.home.host, &f.root, &id, true, true).unwrap();
    assert!(snapshot.exists());
    let result = review.approve().execute(&f.home.host).unwrap();
    assert_eq!(result.attempt.status, Status::Interrupted);
    assert!(result.attempt.reconciled_at.is_some());
    assert!(result.attempt.snapshot_cleaned);
    assert!(result.cleanup_error.is_none());
    assert!(!snapshot.exists());
    let preview = environment(&f, true);
    assert!(!preview.blocked() && preview.has_script_review());
    assert!(apply(&f, true, false).awaiting_script_review()); // generic approval still cannot run it
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    assert!(apply(&f, true, true).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "xx"
    );
}
#[test]
fn stale_snapshot_review_refuses_cleanup_before_mutating_record_or_tree() {
    let Some(f) = Fixture::new("true\n", "policy='on-change'\n") else {
        return;
    };
    assert!(apply(&f, false, true).complete());
    let (id, snapshot) = interrupted_snapshot(&f);
    let review = scripts::RecoveryPreview::prepare(&f.home.host, &f.root, &id, true, true).unwrap();
    fs::write(snapshot.join("new-file"), "keep").unwrap();
    assert!(review.approve().execute(&f.home.host).is_err());
    assert!(snapshot.join("scripts/setup.sh").exists());
    assert!(snapshot.join("new-file").exists());
    let attempt = scripts::history(&f.home.host, &f.root).unwrap().remove(0);
    assert!(attempt.reconciled_at.is_none());
}
#[test]
fn snapshot_cleanup_unlinks_symlink_without_touching_external_target() {
    let Some(f) = Fixture::new(
        "ln -s \"$HOME/precious\" tmp/link\nprintf safe > tmp/log\n",
        "",
    ) else {
        return;
    };
    fs::write(f.home.host.home.join("precious"), "keep").unwrap();
    let result = f.run(f.preview().unwrap(), false).unwrap();
    assert_eq!(result.attempt.status, Status::Succeeded);
    assert!(result.attempt.snapshot_cleaned);
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("precious")).unwrap(),
        "keep"
    );
}

#[test]
fn indexed_history_and_on_change_ignore_unindexed_files_until_explicit_rebuild() {
    let Some(f) = Fixture::new("printf x >> \"$HOME/sentinel\"\n", "policy='on-change'\n") else {
        return;
    };
    assert!(apply(&f, false, true).complete());
    let attempt = scripts::history(&f.home.host, &f.root).unwrap().remove(0);
    let poison = f
        .home
        .host
        .state_dir
        .join("scripts-attempts")
        .join(format!("{}.json", "f".repeat(64)));
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&poison)
        .unwrap()
        .write_all(b"not JSON")
        .unwrap();
    assert_eq!(scripts::history(&f.home.host, &f.root).unwrap().len(), 1);
    assert_eq!(
        scripts::history_attempt(&f.home.host, &f.root, &attempt.id)
            .unwrap()
            .unwrap()
            .status,
        Status::Succeeded
    );
    assert!(apply(&f, false, false).complete());
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
        "x"
    );
    assert!(scripts::rebuild_history(&f.home.host).is_err());
    assert_eq!(scripts::history(&f.home.host, &f.root).unwrap().len(), 1);
    fs::remove_file(poison).unwrap();
    assert_eq!(scripts::rebuild_history(&f.home.host).unwrap(), 1);
}

#[test]
fn interactive_is_opt_in_independent_of_policy_and_strictly_boolean() {
    use scripts::{ExecutionMode, Policy};
    let original = Manifest::parse(SCRIPT).unwrap();
    assert_eq!(original.scripts[0].execution, ExecutionMode::Captured);
    let captured = serde_json::to_string(&original.scripts[0]).unwrap();
    assert!(!captured.contains("interactive"));
    for policy in ["manual", "on-change"] {
        let manifest =
            Manifest::parse(&format!("{SCRIPT}interactive=true\npolicy='{policy}'\n")).unwrap();
        let d = &manifest.scripts[0];
        assert_eq!(d.execution, ExecutionMode::Terminal);
        assert_eq!(
            d.policy,
            if policy == "manual" {
                Policy::Manual
            } else {
                Policy::OnChange
            }
        );
        let encoded = toml::to_string(d).unwrap();
        assert!(encoded.contains("interactive = true"));
        assert_eq!(
            toml::from_str::<scripts::Declaration>(&encoded).unwrap(),
            *d
        );
    }
    for value in ["'true'", "1", "'terminal'"] {
        assert!(Manifest::parse(&format!("{SCRIPT}interactive={value}\n")).is_err());
    }
}

#[test]
fn execution_mode_changes_invalidate_approval_and_on_change_evidence() {
    let Some(f) = Fixture::new("touch \"$HOME/sentinel\"\n", "policy='on-change'\n") else {
        return;
    };
    let preview = f.preview().unwrap();
    let old = preview
        .change_fingerprint(&scripts::ToolFacts::new(), &Default::default())
        .unwrap();
    let path = f.root.join("dort.toml");
    fs::write(
        &path,
        format!("{}interactive=true\n", fs::read_to_string(&path).unwrap()),
    )
    .unwrap();
    let interactive = f.preview().unwrap();
    let new = interactive
        .change_fingerprint(&scripts::ToolFacts::new(), &Default::default())
        .unwrap();
    assert_ne!(old, new);
    assert!(
        interactive
            .review()
            .human()
            .contains("Terminal output is not captured or exported")
    );
    assert!(
        f.run(preview, false)
            .err()
            .unwrap()
            .to_string()
            .contains("Script review changed")
    );
    assert!(!f.home.host.home.join("sentinel").exists());
    assert!(scripts::history(&f.home.host, &f.root).unwrap().is_empty());
}

#[test]
fn terminal_execution_child() {
    let Ok(case) = std::env::var("DORT_TEST_TERMINAL_CASE") else {
        return;
    };
    let body = match case.as_str() {
        "input" => {
            "[ -t 0 ] && [ -t 1 ] && [ -t 2 ] || exit 90\n[ -z \"${DORT_TEST_TERMINAL_CASE+x}\" ] || exit 91\nprintf 'INPUT READY\\n'\nread -r answer\nprintf '%s' \"$answer\" > \"$HOME/sentinel\"\nprintf 'private terminal output\\n'\n"
        }
        "interrupt" | "interrupt-blocked" => "printf 'INPUT READY\\n'; sleep 30\n",
        "timeout" => "stty -echo; sleep 30\n",
        "stopped" => "stty -echo; kill -STOP $$\n",
        "failure" => "stty -echo; exit 7\n",
        "no-tty" => "touch \"$HOME/sentinel\"\n",
        _ => panic!("unknown terminal case"),
    };
    let Some(f) = Fixture::new(body, "interactive=true\ntimeout_seconds=1\n") else {
        return;
    };
    if case == "no-tty" {
        let error = f.run(f.preview().unwrap(), false).err().unwrap();
        assert!(
            error
                .to_string()
                .contains("Script setup needs a foreground terminal")
        );
        assert!(!f.home.host.state_dir.join("scripts-attempts").exists());
        assert!(!f.home.host.home.join("sentinel").exists());
        return;
    }
    use std::os::fd::AsRawFd;
    let tty = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .unwrap();
    let before = rustix::termios::tcgetattr(&tty).unwrap();
    let foreground = unsafe { libc::tcgetpgrp(tty.as_raw_fd()) };
    let result = f.run(f.preview().unwrap(), false).unwrap();
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGINT, std::ptr::null(), &mut action),
            0
        );
        assert_eq!(action.sa_sigaction, libc::SIG_IGN);
        let mut signals = std::mem::zeroed();
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut signals),
            0
        );
        assert_eq!(
            libc::sigismember(&signals, libc::SIGINT),
            i32::from(case == "interrupt-blocked")
        );
    }
    assert_eq!(unsafe { libc::tcgetpgrp(tty.as_raw_fd()) }, foreground);
    assert_eq!(
        format!("{:?}", rustix::termios::tcgetattr(&tty).unwrap()),
        format!("{before:?}")
    );
    assert!(result.stdout.is_empty() && result.stderr.is_empty());
    assert_eq!(result.attempt.execution, scripts::ExecutionMode::Terminal);
    assert!(
        result
            .human()
            .contains("Terminal output was not captured or exported")
    );
    match case.as_str() {
        "input" => {
            assert_eq!(result.attempt.status, Status::Succeeded);
            assert_eq!(
                fs::read_to_string(f.home.host.home.join("sentinel")).unwrap(),
                "typed secret"
            );
        }
        "interrupt" | "interrupt-blocked" => {
            assert_eq!(result.attempt.status, Status::Cancelled);
            assert_eq!(result.attempt.signal, Some(libc::SIGINT));
        }
        "timeout" => assert_eq!(result.attempt.status, Status::TimedOut),
        "stopped" => assert_eq!(result.attempt.status, Status::Interrupted),
        "failure" => {
            assert_eq!(result.attempt.status, Status::Failed);
            assert_eq!(result.attempt.exit_code, Some(7));
        }
        _ => unreachable!(),
    }
    let record = fs::read_to_string(
        f.home
            .host
            .state_dir
            .join(format!("scripts-attempts/{}.json", result.attempt.id)),
    )
    .unwrap();
    assert!(!record.contains("typed secret") && !record.contains("private terminal output"));
}

#[test]
fn terminal_process_restores_ownership_and_modes_on_all_outcomes() {
    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    use std::{
        io::{Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::process::CommandExt,
        },
        process::Stdio,
        time::{Duration, Instant},
    };
    for case in [
        "input",
        "interrupt",
        "interrupt-blocked",
        "timeout",
        "stopped",
        "failure",
    ] {
        let (mut master, mut slave) = (-1, -1);
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let mut master = unsafe { fs::File::from_raw_fd(master) };
        let slave = unsafe { fs::File::from_raw_fd(slave) };
        let fd = slave.as_raw_fd();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "terminal_execution_child", "--nocapture"])
            .env("DORT_TEST_TERMINAL_CASE", case)
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave.try_clone().unwrap()));
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() < 0 || libc::ioctl(fd, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = libc::SIG_IGN;
                libc::sigemptyset(&mut action.sa_mask);
                if libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let mut signals = std::mem::zeroed();
                libc::sigemptyset(&mut signals);
                libc::sigaddset(&mut signals, libc::SIGINT);
                let how = if case == "interrupt-blocked" {
                    libc::SIG_BLOCK
                } else {
                    libc::SIG_UNBLOCK
                };
                if libc::sigprocmask(how, &signals, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        drop(slave);
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        fcntl_setfl(&master, fcntl_getfl(&master).unwrap() | OFlags::NONBLOCK).unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut output = String::new();
        let mut replied = false;
        loop {
            let mut bytes = [0; 8192];
            if let Ok(count) = master.read(&mut bytes) {
                output.push_str(&String::from_utf8_lossy(&bytes[..count]));
            }
            if !replied && output.contains("INPUT READY") {
                master
                    .write_all(if matches!(case, "interrupt" | "interrupt-blocked") {
                        b"\x03"
                    } else {
                        b"typed secret\n"
                    })
                    .unwrap();
                replied = true;
            }
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{case}: {output}");
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{case} hung: {output}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn terminal_mode_refuses_missing_controlling_tty_without_an_attempt() {
    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "terminal_execution_child", "--nocapture"])
        .env("DORT_TEST_TERMINAL_CASE", "no-tty");
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}
