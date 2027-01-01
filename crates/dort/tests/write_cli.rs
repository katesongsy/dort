use assert_cmd::Command;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    time::{Duration, UNIX_EPOCH},
};
use tempfile::TempDir;
struct Sandbox {
    _temp: TempDir,
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
}
impl Sandbox {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        let repo = root.join("repo");
        let bin = root.join("bin");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&repo).unwrap();
        fs::create_dir(repo.join(".git")).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::write(repo.join("dort.toml"), "schema = 1\n").unwrap();
        fs::write(bin.join("git"),"#!/bin/sh\nfor arg do\ncase \"$arg\" in\nconfig|grep|--verify) exit 1;;\nls-files) exit 0;;\n--show-toplevel) pwd -P; exit 0;;\n--git-path) printf '.git/info/attributes\\n'; exit 0;;\nstatus) printf '# branch.head main\\000';exit 0;;\nesac\ndone\nexit 94\n").unwrap();
        fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            _temp: temp,
            root,
            home,
            repo,
            bin,
        }
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dort"));
        c.env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("PATH", &self.bin)
            .current_dir(&self.root);
        c
    }
    fn repo(&self) -> Command {
        let mut c = self.cmd();
        c.arg("--repo").arg(&self.repo);
        c
    }
    fn init(&self) {
        self.cmd()
            .args(["--json", "--yes", "init"])
            .arg(&self.repo)
            .assert()
            .success();
    }
    fn assert_no_state(&self) {
        assert!(!self.home.join(".config").exists());
        assert!(!self.home.join(".local").exists());
    }
    fn add(&self) {
        fs::write(self.home.join(".a"), "ordinary settings\n").unwrap();
        self.repo()
            .args([
                "--json", "--yes", "files", "add", "~/.a", "--id", "a", "--source", "files/a",
            ])
            .assert()
            .success();
    }
    fn events(&self) -> Vec<serde_json::Value> {
        let output = self.cmd().args(["--json", "history"]).assert().success();
        let history: serde_json::Value =
            serde_json::from_slice(&output.get_output().stdout).unwrap();
        history["events"].as_array().unwrap().clone()
    }

    fn history(&self) -> serde_json::Value {
        let o = self
            .cmd()
            .args(["--json", "recovery", "list"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&o).unwrap()
    }
}
#[test]
fn approved_template_write_retires_old_backups_but_reads_and_previews_do_not() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let history = s.history();
    let states = s.home.join(".local/state/dort/repositories");
    let repo_state = fs::read_dir(&states)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifests = repo_state.join("manifest-edits");
    let private_dir = |path: &std::path::Path| {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    private_dir(&manifests);
    let slot = |n: u64, second| {
        let slot = manifests.join(format!("{n:064x}"));
        private_dir(&slot);
        for name in ["before.toml", "previous-entry.toml"] {
            let backup = slot.join(name);
            fs::write(&backup, format!("schema = 1\n# Version {n}\n")).unwrap();
            fs::File::open(&backup)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(second))
                .unwrap();
        }
        slot
    };
    let old: Vec<_> = (1..=6).map(|n| slot(n, n)).collect();
    let pending = manifests.join("f".repeat(64));
    private_dir(&pending);
    fs::write(pending.join("before.toml"), "schema = 1\n").unwrap();
    fs::write(
        pending.join("replacement.toml"),
        "schema = 1\n# Interrupted\n",
    )
    .unwrap();
    let input = s.home.join("template-input");
    fs::write(&input, "first template\n").unwrap();
    let create_args = [
        "files",
        "templates",
        "create",
        "templates/example.jinja",
        "--from",
    ];
    s.history();
    s.repo()
        .args(["--json", "--dry-run"])
        .args(create_args)
        .arg(&input)
        .assert()
        .success();
    assert!(old.iter().all(|p| p.is_dir()));
    assert!(!s.repo.join("templates/example.jinja").exists());
    s.repo()
        .args(["--json", "--yes"])
        .args(create_args)
        .arg(&input)
        .assert()
        .success();
    assert!(!old[0].exists());
    assert!(old[1..].iter().all(|p| p.is_dir()));
    assert_eq!(
        fs::read(pending.join("replacement.toml")).unwrap(),
        b"schema = 1\n# Interrupted\n"
    );
    assert_eq!(
        fs::read(s.repo.join("templates/example.jinja")).unwrap(),
        b"first template\n"
    );
    assert_eq!(s.history(), history);
    assert!(s.home.join(".a").is_symlink());

    let next_stale = slot(7, 1);
    fs::write(&input, "second template\n").unwrap();
    s.repo()
        .args([
            "--json",
            "--yes",
            "files",
            "templates",
            "edit",
            "templates/example.jinja",
            "--from",
        ])
        .arg(&input)
        .assert()
        .success();
    assert!(
        next_stale.is_dir(),
        "a second write must not sweep the same day"
    );
    assert_eq!(
        fs::read(s.repo.join("templates/example.jinja")).unwrap(),
        b"second template\n"
    );
}

#[test]
fn dry_run_and_noninteractive_missing_approval_never_create_state() {
    let s = Sandbox::new();
    s.cmd()
        .args(["--json", "--dry-run", "init"])
        .arg(&s.repo)
        .assert()
        .success();
    s.assert_no_state();
    s.cmd()
        .args(["--json", "init"])
        .arg(&s.repo)
        .assert()
        .code(2);
    s.assert_no_state();
    s.cmd().arg("init").arg(&s.repo).assert().code(2);
    s.assert_no_state();
    // Missing destinations can be previewed without invoking Git init.
    s.cmd()
        .args(["--json", "--dry-run", "--yes", "init"])
        .arg(s.root.join("new-repo"))
        .assert()
        .success();
    assert!(!s.root.join("new-repo").exists());
    s.assert_no_state();
    fs::write(s.home.join(".a"), "ordinary settings\n").unwrap();
    for flags in [vec!["--json", "--dry-run"], vec!["--dry-run", "--yes"]] {
        s.repo()
            .args(flags)
            .args(["files", "add", "~/.a", "--id", "a", "--source", "files/a"])
            .assert()
            .success();
        s.assert_no_state();
    }
    s.repo()
        .args([
            "--json", "files", "add", "~/.a", "--id", "a", "--source", "files/a",
        ])
        .assert()
        .code(2);
    s.assert_no_state();
    assert!(!s.repo.join("files").exists());
}
#[test]
fn secrets_add_previews_without_approval_and_saves_only_the_declaration() {
    let s = Sandbox::new();
    s.init();
    let manifest = s.repo.join("dort.toml");
    let original = "schema = 1 # Keep this comment\n";
    fs::write(&manifest, original).unwrap();
    let target = s.home.join(".config/missing/token");
    let run = |flags: &[&str]| {
        let mut command = s.repo();
        command
            .args(flags)
            .args(["secrets", "add", "app-token"])
            .arg(&target);
        command
    };
    for flags in [vec!["--json"], vec!["--json", "--yes", "--dry-run"]] {
        let assertion = run(&flags).assert().success();
        let review: serde_json::Value =
            serde_json::from_slice(&assertion.get_output().stdout).unwrap();
        assert_eq!(review["read_only"], true);
        assert_eq!(review["entry"]["id"], "app-token");
        assert_eq!(review["entry"]["target"], "~/.config/missing/token");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    }
    let assertion = run(&["--json", "--yes"]).assert().success();
    let result: serde_json::Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    assert_eq!(
        fs::read_to_string(result["backup"].as_str().unwrap()).unwrap(),
        original
    );
    let saved = fs::read_to_string(&manifest).unwrap();
    assert!(saved.contains(original));
    assert!(
        saved.contains("[[secrets]]\nid = \"app-token\"\ntarget = \"~/.config/missing/token\"")
    );
    let duplicate = run(&["--yes"]).assert().code(2);
    let error = std::str::from_utf8(&duplicate.get_output().stderr).unwrap();
    assert!(error.contains("Duplicate secret ID"), "{error}");
    assert_eq!(fs::read_to_string(&manifest).unwrap(), saved);
    assert!(!target.parent().unwrap().exists());
    assert!(!s.home.join(".config/dort/age-identity.txt").exists());
    assert!(!s.repo.join("secrets").exists());
}

#[test]
fn secrets_import_previews_and_saves_only_the_encrypted_copy() {
    let s = Sandbox::new();
    s.init();
    let target = s.home.join(".ordinary");
    let cipher = s.repo.join("secrets/settings.age");
    let marker = "synthetic-credentials-42";
    fs::write(&target, marker).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    let original = fs::metadata(&target).unwrap();
    for args in [
        vec!["secrets", "add", "settings", "~/.ordinary"],
        vec!["secrets", "init"],
        vec!["secrets", "recipients", "add"],
    ] {
        s.repo().arg("--yes").args(args).assert().success();
    }
    let refused = s
        .repo()
        .args(["--yes", "secrets", "edit", "settings"])
        .assert()
        .code(2);
    let reason = String::from_utf8_lossy(&refused.get_output().stderr);
    assert!(
        reason.contains("Secret \"settings\" already has a local file."),
        "{reason}"
    );
    assert!(
        reason.contains("dort --dry-run secrets import settings"),
        "{reason}"
    );
    for flags in [vec!["--json"], vec!["--json", "--dry-run", "--yes"]] {
        let assertion = s
            .repo()
            .args(flags)
            .args(["secrets", "import", "settings"])
            .assert()
            .success();
        let text = String::from_utf8_lossy(&assertion.get_output().stdout);
        assert!(!text.contains(marker));
        let review: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(review["operation"], "import");
        assert_eq!(review["action"], "create");
        assert_eq!(review["source"], target.to_str().unwrap());
        assert_eq!(review["destination"], cipher.to_str().unwrap());
        assert!(!cipher.exists());
    }
    let assertion = s
        .repo()
        .args(["--yes", "secrets", "import", "settings"])
        .assert()
        .success();
    let text = String::from_utf8_lossy(&assertion.get_output().stdout);
    assert!(
        text.contains("Local file (unchanged)")
            && text.contains("Encrypted copy saved. Local file unchanged.")
    );
    assert!(!text.contains(marker));
    let saved = fs::read(&cipher).unwrap();
    assert!(saved.starts_with(b"age-encryption.org/v1\n"));
    assert!(
        !saved
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), marker);
    let after = fs::metadata(&target).unwrap();
    assert_eq!(after.ino(), original.ino());
    assert_eq!(after.mode(), original.mode());
    assert_eq!(after.modified().unwrap(), original.modified().unwrap());

    fs::write(&target, "other private contents").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    s.repo()
        .args(["--yes", "secrets", "deploy", "settings"])
        .assert()
        .success();
    s.repo()
        .args(["--yes", "secrets", "recipients", "add"])
        .assert()
        .success();
    let events = s.events();
    for action in [
        "setup_key",
        "add_recipient",
        "add_secret",
        "import_secret",
        "deploy_secret",
    ] {
        assert_eq!(
            events.iter().filter(|e| e["action"] == action).count(),
            1,
            "{action}"
        );
    }
    let deploy = events
        .iter()
        .find(|e| e["action"] == "deploy_secret")
        .unwrap();
    let copies = deploy["saved_copies"].as_array().unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0]["available"], true);
    assert_eq!(copies[0]["reference"]["kind"], "encrypted_secret");
    let log = serde_json::to_string(&events).unwrap();
    assert!(!log.contains(marker) && !log.contains("other private contents"));
}

#[test]
fn attach_adopt_status_apply_keep_and_guarded_rollback_work_end_to_end() {
    let s = Sandbox::new();
    s.init();
    let manifest_inode = fs::metadata(s.repo.join("dort.toml")).unwrap().ino();
    s.add();
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        fs::read(s.repo.join("files/a")).unwrap(),
        b"ordinary settings\n"
    );
    assert_ne!(
        manifest_inode,
        fs::metadata(s.repo.join("dort.toml")).unwrap().ino()
    );
    s.cmd().args(["--json", "status"]).assert().success();
    s.cmd().args(["--json", "plan"]).assert().success();
    let count = s.history()["transactions"].as_array().unwrap().len();
    let output = s
        .repo()
        .args(["--json", "--yes", "files", "apply"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&output).unwrap()["transaction_id"].is_null()
    );
    assert_eq!(s.history()["transactions"].as_array().unwrap().len(), count);
    s.repo()
        .args([
            "--json",
            "--dry-run",
            "files",
            "remove",
            "a",
            "--mode",
            "keep",
        ])
        .assert()
        .success();
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    s.repo()
        .args(["--json", "--yes", "files", "remove", "a", "--mode", "keep"])
        .assert()
        .success();
    assert!(fs::symlink_metadata(s.home.join(".a")).unwrap().is_file());
    assert!(!s.repo.join("files/a").exists());
    let history = s.history();
    let tx = history["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["journal_schema"] == 4)
        .unwrap();
    let rid = tx["repository_id"].as_str().unwrap();
    let tid = tx["transaction_id"].as_str().unwrap();
    let before = fs::read_to_string(s.repo.join("dort.toml")).unwrap();
    s.cmd()
        .args(["--json", "--dry-run", "rollback", rid, tid])
        .assert()
        .success();
    assert_eq!(
        before,
        fs::read_to_string(s.repo.join("dort.toml")).unwrap()
    );
    s.cmd()
        .args(["--json", "rollback", rid, tid])
        .assert()
        .code(2);
    s.cmd()
        .args(["--json", "--yes", "rollback", rid, tid])
        .assert()
        .success();
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        fs::read(s.repo.join("files/a")).unwrap(),
        b"ordinary settings\n"
    );
}
#[test]
fn files_apply_does_not_link_template_mappings() {
    let s = Sandbox::new();
    s.init();
    fs::create_dir(s.repo.join("files")).unwrap();
    fs::create_dir(s.repo.join("templates")).unwrap();
    fs::write(s.repo.join("files/a"), "link settings\n").unwrap();
    fs::write(s.repo.join("templates/b.jinja"), "template settings\n").unwrap();
    fs::write(
        s.repo.join("dort.toml"),
        "schema = 1\n[[files]]\nid = \"a\"\nmode = \"link\"\nsource = \"files/a\"\ntarget = \"~/.a\"\n[[files]]\nid = \"b\"\nmode = \"template\"\nsource = \"templates/b.jinja\"\ntarget = \"~/.b\"\npermissions = \"0644\"\n",
    )
    .unwrap();
    s.repo()
        .args(["--json", "--yes", "files", "apply"])
        .assert()
        .success();
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    assert!(!s.home.join(".b").exists());
    let history = s.history();
    let tx = history["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tx| tx["journal_schema"] == 2)
        .expect("files apply records a lifecycle journal");
    s.cmd()
        .args(["--json", "--yes", "rollback"])
        .args([
            tx["repository_id"].as_str().unwrap(),
            tx["transaction_id"].as_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(fs::symlink_metadata(s.home.join(".a")).is_err());
    assert!(!s.home.join(".b").exists());
}

#[test]
fn remove_binds_selected_id_and_optional_guard_must_match_and_removes_unused_source() {
    let s = Sandbox::new();
    s.init();
    s.add();
    s.repo()
        .args([
            "--json",
            "--yes",
            "--confirm-remove",
            "other",
            "files",
            "remove",
            "a",
            "--mode",
            "remove",
        ])
        .assert()
        .code(2);
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    s.repo()
        .args([
            "--json", "--yes", "files", "remove", "a", "--mode", "remove",
        ])
        .assert()
        .success();
    assert!(!s.home.join(".a").exists());
    assert!(!s.repo.join("files/a").exists());
    let events = s.events();
    let event = events
        .iter()
        .find(|event| event["operation"] == "Stop managing (remove files)")
        .unwrap();
    let copies = event["saved_copies"].as_array().unwrap();
    let source = copies
        .iter()
        .find(|copy| copy["reference"]["kind"] == "original_file" && copy["available"] == true)
        .expect("the removed repository source is linked to the event");
    let backup = source["reference"]["path"].as_str().unwrap();
    assert_eq!(fs::read(backup).unwrap(), b"ordinary settings\n");
}
#[test]
fn changed_destinations_need_an_explicit_named_choice() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let home = s.home.join(".a");
    fs::remove_file(&home).unwrap();
    fs::write(&home, "ordinary local edit\n").unwrap();
    let inode = fs::metadata(&home).unwrap().ino();
    let blocked = |args: &[&str], hint: &str| {
        let out = s
            .repo()
            .args(args)
            .assert()
            .code(4)
            .get_output()
            .stdout
            .clone();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Found: a regular file"), "{text}");
        assert!(text.contains(hint), "{text}");
    };
    blocked(
        &["--yes", "files", "unmanage", "a", "--mode", "keep"],
        "To continue, review again with --keep-local or --use-source.",
    );
    blocked(
        &["files", "plan", "unmanage", "a", "--mode", "remove"],
        "To continue, review again with --accept-drift.",
    );
    for wrong in [
        &["files", "remove", "a", "--mode", "keep", "--accept-drift"][..],
        &["files", "remove", "a", "--mode", "remove", "--keep-local"],
        &["files", "remove", "a", "--mode", "remove", "--use-source"],
        &[
            "files",
            "remove",
            "a",
            "--mode",
            "keep",
            "--keep-local",
            "--use-source",
        ],
    ] {
        s.repo().args(wrong).assert().code(2);
    }
    assert_eq!(fs::metadata(&home).unwrap().ino(), inode);
    assert!(s.repo.join("files/a").is_file());
    s.repo()
        .args([
            "--json",
            "--yes",
            "files",
            "unmanage",
            "a",
            "--mode",
            "keep",
            "--keep-local",
        ])
        .assert()
        .success();
    assert_eq!(fs::metadata(&home).unwrap().ino(), inode);
    assert_eq!(fs::read_to_string(&home).unwrap(), "ordinary local edit\n");
    assert!(!s.repo.join("files/a").exists());
}
#[test]
fn unmanage_diff_shows_contents_only_when_asked_and_only_as_text() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let home = s.home.join(".a");
    fs::remove_file(&home).unwrap();
    fs::write(&home, "ordinary \x1b[31mlocal edit\n").unwrap();
    let plan = |extra: &[&str]| {
        let mut command = s.repo();
        command.args(["files", "plan", "unmanage", "a", "--mode", "keep"]);
        let out = command
            .args(extra)
            .assert()
            .code(4)
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out).unwrap()
    };
    let plain = plan(&[]);
    assert!(!plain.contains("local edit"), "{plain}");
    assert!(
        plain.contains(
            "To compare the copies first, run: dort files plan unmanage a --mode keep --diff"
        ),
        "{plain}"
    );
    let compared = plan(&["--diff"]);
    for expected in [
        "Compare copies (read only). This shows file contents.",
        "Source | ordinary settings",
        r"Local | ordinary \u{1b}[31mlocal edit",
        "End of comparison",
    ] {
        assert!(compared.contains(expected), "{expected}\n{compared}");
    }
    assert!(
        !compared.contains('\x1b') && !compared.contains("To compare"),
        "{compared}"
    );
    for wrong in [
        &[
            "--json", "files", "plan", "unmanage", "a", "--mode", "keep", "--diff",
        ][..],
        &[
            "files", "plan", "unmanage", "a", "--mode", "remove", "--diff",
        ],
        &["files", "remove", "a", "--mode", "keep", "--diff"],
    ] {
        let out = s.repo().args(wrong).assert().code(2).get_output().clone();
        assert!(!String::from_utf8_lossy(&out.stdout).contains("local edit"));
    }
    fs::write(&home, [0, 1, 2]).unwrap();
    let binary = plan(&["--diff"]);
    assert!(
        binary.contains("No diff shown. Local copy: Binary"),
        "{binary}"
    );
}
#[test]
fn accepted_delete_drift_backs_up_and_removes_the_local_file() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let home = s.home.join(".a");
    fs::remove_file(&home).unwrap();
    fs::write(&home, "ordinary local edit\n").unwrap();
    s.repo()
        .args([
            "--json",
            "--yes",
            "files",
            "remove",
            "a",
            "--mode",
            "remove",
            "--accept-drift",
        ])
        .assert()
        .success();
    assert!(fs::symlink_metadata(&home).is_err());
    assert!(!s.repo.join("files/a").exists());
    let history = s.history();
    let tx = history["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["journal_schema"] == 4)
        .unwrap();
    s.cmd()
        .args(["--json", "--yes", "rollback"])
        .arg(tx["repository_id"].as_str().unwrap())
        .arg(tx["transaction_id"].as_str().unwrap())
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&home).unwrap(), "ordinary local edit\n");
    assert_eq!(
        fs::read(s.repo.join("files/a")).unwrap(),
        b"ordinary settings\n"
    );
}
#[test]
fn interrupted_conversion_blocks_normal_init_until_explicit_recovery() {
    use dort_core::{
        context::HostContext,
        local::{LocalConfig, repository_state_path},
    };
    let s = Sandbox::new();
    s.init();
    fs::write(s.repo.join("dort.toml"), "schema = 1\n[[files]]\nid = 'settings'\nmode = 'link'\nsource = 'settings.sh'\ntarget = '~/settings'\n").unwrap();
    let source = s.repo.join("settings.sh");
    fs::write(&source, "keep\n").unwrap();
    std::os::unix::fs::symlink(&source, s.home.join("settings")).unwrap();
    let host = HostContext::new(
        s.home.clone(),
        None,
        None,
        dort_core::platform::Platform::detect().unwrap(),
        dort_core::platform::Architecture::detect().unwrap(),
    )
    .unwrap();
    let local = LocalConfig::load(&host).unwrap();
    let id = local.repositories.keys().next().unwrap();
    let generated = repository_state_path(&host, id).unwrap().join("generated");
    fs::create_dir_all(&generated).unwrap();
    fs::set_permissions(&generated, fs::Permissions::from_mode(0o755)).unwrap();
    let stopped = s
        .repo()
        .args(["--json", "--yes", "files", "convert-generated", "settings"])
        .assert()
        .code(4);
    let status: serde_json::Value = serde_json::from_slice(&stopped.get_output().stdout).unwrap();
    assert_eq!(status["outcome"], "needs_recovery");
    fs::set_permissions(&generated, fs::Permissions::from_mode(0o700)).unwrap();

    let list = s
        .cmd()
        .args(["--json", "recovery", "list"])
        .assert()
        .code(4);
    let list: serde_json::Value = serde_json::from_slice(&list.get_output().stdout).unwrap();
    assert_eq!(list["write_blocked"], true);
    assert!(list["pending_conversion"].is_object());
    let other = s.root.join("other");
    fs::create_dir_all(other.join(".git")).unwrap();
    fs::write(other.join("dort.toml"), "schema = 1\n").unwrap();
    let register = || {
        s.cmd()
            .args(["--json", "--yes", "init"])
            .arg(&other)
            .assert()
    };
    register().code(2);
    let registered = || {
        LocalConfig::load(&host)
            .unwrap()
            .repositories
            .values()
            .any(|record| record.root == other)
    };
    assert!(!registered());
    let review = s
        .cmd()
        .args(["--json", "recovery", "recover-conversion", "--dry-run"])
        .assert()
        .success();
    let review: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(review["pending_conversion"], list["pending_conversion"]);
    assert_eq!(review["pending_conversion"].as_object().unwrap().len(), 4);
    let recover = || {
        s.cmd()
            .args(["--json", "--yes", "recovery", "recover-conversion"])
            .assert()
            .success()
    };
    recover();
    let repeat = recover();
    let repeat: serde_json::Value = serde_json::from_slice(&repeat.get_output().stdout).unwrap();
    assert_eq!(repeat["outcome"], "no_pending_conversion");
    register().success();
    assert!(registered());
    assert_eq!(
        fs::read_to_string(s.home.join("settings")).unwrap(),
        "keep\n"
    );
}

#[test]
fn failed_bootstrap_blocks_writes_until_explicit_abandon_and_dry_runs_stay_readonly() {
    let s = Sandbox::new();
    let missing = s.root.join("new");
    // Fake Git deliberately fails its init operation, leaving only private preparation.
    s.cmd()
        .args(["--json", "--yes", "init"])
        .arg(&missing)
        .assert()
        .code(2);
    assert!(!missing.exists());
    let h = s
        .cmd()
        .args(["--json", "recovery", "list"])
        .assert()
        .code(4)
        .get_output()
        .stdout
        .clone();
    let h: serde_json::Value = serde_json::from_slice(&h).unwrap();
    let d = &h["transactions"][0];
    assert_eq!(d["journal_schema"], 3);
    let rid = d["repository_id"].as_str().unwrap();
    let tid = d["transaction_id"].as_str().unwrap();
    let blocked = s
        .cmd()
        .args(["--json", "--yes", "init"])
        .arg(&s.repo)
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let blocked: serde_json::Value = serde_json::from_slice(&blocked).unwrap();
    assert_eq!(blocked["kind"], "validation");
    let message = blocked["error"].as_str().unwrap();
    for fact in [
        "Repository setup did not finish.",
        "New changes are paused",
        rid,
        tid,
        "dort recovery list",
    ] {
        assert!(message.contains(fact), "{message}");
    }
    let human = s
        .cmd()
        .args(["--yes", "init"])
        .arg(&s.repo)
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let human = String::from_utf8(human).unwrap();
    assert!(human.contains(tid) && human.contains("Open History / Interruptions"));
    assert!(
        !human.contains("incomplete or malformed") && !human.contains("Possible partial effects")
    );
    s.cmd()
        .args(["--json", "--dry-run", "recovery", "resume", rid, tid])
        .assert()
        .code(2);
    s.cmd()
        .args(["--json", "--dry-run", "recovery", "abandon", rid, tid])
        .assert()
        .success();
    s.cmd()
        .args(["--json", "recovery", "list"])
        .assert()
        .code(4);
    s.cmd()
        .args(["--json", "recovery", "abandon", rid, tid])
        .assert()
        .code(2);
    s.cmd()
        .args(["--json", "--yes", "recovery", "abandon", rid, tid])
        .assert()
        .success();
    s.cmd()
        .args(["--json", "recovery", "list"])
        .assert()
        .success();
    assert!(!missing.exists());
    s.init();
}

#[test]
fn blocked_plans_and_lock_contention_do_not_execute() {
    let s = Sandbox::new();
    s.init();
    s.repo()
        .args([
            "--json",
            "--yes",
            "files",
            "add",
            "~/.missing",
            "--id",
            "a",
            "--source",
            "files/a",
        ])
        .assert()
        .code(4);
    assert!(!s.repo.join("files").exists());
    let host = dort_core::context::HostContext::new(
        s.home.clone(),
        None,
        None,
        dort_core::platform::Platform::Linux,
        dort_core::platform::Architecture::X86_64,
    )
    .unwrap();
    let _lock = dort_core::state::WriterLock::acquire(&host).unwrap();
    s.repo()
        .args(["--json", "--yes", "files", "apply"])
        .assert()
        .code(3);
    s.repo()
        .args(["--json", "--dry-run", "files", "apply"])
        .assert()
        .success();
    s.cmd()
        .args(["--json", "recovery", "list"])
        .assert()
        .success();
}

#[test]
fn saved_profile_off_keeps_installed_link_and_temporary_flag_wins_once() {
    let s = Sandbox::new();
    fs::write(s.repo.join("source"), "settings\n").unwrap();
    fs::write(s.repo.join("dort.toml"), "schema=1\n[profiles]\navailable=['work']\ndefault=['work']\n[[files]]\nid='workrc'\nsource='source'\ntarget='~/.workrc'\nmode='link'\nprofiles=['work']\n").unwrap();
    s.init();
    s.cmd().args(["--yes", "files", "apply"]).assert().success();
    let link = s.home.join(".workrc");
    let target = fs::read_link(&link).unwrap();
    s.cmd()
        .args(["--yes", "profiles", "set", "work", "off"])
        .assert()
        .success();
    assert!(
        String::from_utf8_lossy(
            &s.cmd()
                .args(["profiles", "list"])
                .assert()
                .success()
                .get_output()
                .stdout
        )
        .contains("work: Off (saved choice)")
    );
    assert!(
        String::from_utf8_lossy(&s.cmd().arg("plan").assert().success().get_output().stdout)
            .contains("workrc: No longer selected")
    );
    assert!(
        String::from_utf8_lossy(
            &s.cmd()
                .args(["plan", "--profile", "work"])
                .assert()
                .success()
                .get_output()
                .stdout
        )
        .contains("work: On (temporary for this run)")
    );
    assert!(
        String::from_utf8_lossy(
            &s.cmd()
                .args(["profiles", "list"])
                .assert()
                .success()
                .get_output()
                .stdout
        )
        .contains("work: Off (saved choice)")
    );
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(fs::read_to_string(&link).unwrap(), "settings\n");
    s.cmd()
        .args(["--yes", "profiles", "set", "base", "off"])
        .assert()
        .code(2);
}

#[test]
fn clone_review_and_invalid_manifest_keep_home_targets_untouched() {
    let s = Sandbox::new();
    let git = std::process::Command::new("git")
        .arg("--version")
        .output()
        .unwrap();
    assert!(git.status.success());
    let source = s.root.join("remote");
    fs::create_dir(&source).unwrap();
    let run = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(&source)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    run(&["init", "-q"]);
    fs::write(source.join("dort.toml"), "schema=999\n").unwrap();
    run(&["add", "."]);
    run(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "invalid",
    ]);
    let invoke = |flags: &[&str], name: &str| {
        let mut c = s.cmd();
        c.env("PATH", std::env::var_os("PATH").unwrap())
            .args(flags)
            .arg("clone")
            .arg(&source)
            .arg(s.root.join(name));
        c
    };
    invoke(&["--dry-run"], "invalid").assert().success();
    invoke(&[], "invalid").assert().code(2);
    assert!(!s.root.join("invalid").exists());
    s.assert_no_state();
    invoke(&["--yes"], "invalid").assert().code(2);
    assert!(s.root.join("invalid/.git").is_dir());
    assert!(!s.home.join(".config").exists());
    fs::write(
        source.join("dort.toml"),
        "schema=1\n[[files]]\nid='editor'\nsource='settings'\ntarget='~/.editor'\nmode='link'\n",
    )
    .unwrap();
    fs::write(source.join("settings"), "settings\n").unwrap();
    run(&["add", "."]);
    run(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "valid",
    ]);
    invoke(&["--yes"], "valid").assert().success();
    invoke(&["--yes"], "valid").assert().code(2);
    assert!(!s.home.join(".editor").exists());
    s.cmd().args(["profiles", "list"]).assert().success();
}

#[test]
fn local_input_cli_reviews_private_values_and_keeps_repository_and_mapping_scope() {
    let s = Sandbox::new();
    s.init();
    let manifest = r#"schema = 1
[[files]]
id = "editor"
mode = "template"
target = "~/settings"
syntax = "jinja"
local_inputs = ["name", "unused"]
template = "editor={{ local.name }}"
[[files]]
id = "other"
mode = "template"
target = "~/other"
syntax = "jinja"
local_inputs = ["name"]
template = "{{ local.name }}"
"#;
    let path = s.repo.join("dort.toml");
    fs::write(&path, manifest).unwrap();
    let alternate = s.root.join("alternate");
    fs::create_dir_all(alternate.join(".git")).unwrap();
    fs::write(alternate.join("dort.toml"), manifest).unwrap();
    let output = s
        .cmd()
        .arg("--repo")
        .arg(&alternate)
        .args(["files", "local-inputs", "editor"])
        .assert()
        .failure();
    assert!(
        String::from_utf8_lossy(&output.get_output().stderr).contains("Register this repository")
    );
    s.cmd()
        .args(["--yes", "init"])
        .arg(&alternate)
        .assert()
        .success();
    let json = |mut cmd: Command, args: &[&str]| {
        let output = cmd.args(args).assert().success();
        serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap()
    };
    let rows = |id| json(s.repo(), &["--json", "files", "local-inputs", id]);
    assert_eq!(
        rows("editor")["inputs"][0]["value"],
        serde_json::Value::Null
    );
    s.repo()
        .args([
            "--yes",
            "files",
            "set-local-input",
            "editor",
            "name",
            "--dry-run",
        ])
        .assert()
        .failure();
    assert_eq!(
        rows("editor")["inputs"][0]["value"],
        serde_json::Value::Null
    );
    let proposal = json(
        s.repo(),
        &[
            "--json",
            "--dry-run",
            "--yes",
            "files",
            "set-local-input",
            "editor",
            "name",
            "",
        ],
    );
    assert_eq!(proposal["previous"], serde_json::Value::Null);
    assert_eq!(proposal["proposed"], "");
    assert_eq!(
        rows("editor")["inputs"][0]["value"],
        serde_json::Value::Null
    );
    let set = [
        "files",
        "set-local-input",
        "editor",
        "name",
        "a\tprivate\nvalue",
    ];
    let denied = s.repo().args(set).assert().failure().stdout("");
    assert!(String::from_utf8_lossy(&denied.get_output().stderr).contains("write requires --yes"));
    let mut set_cmd = s.repo();
    set_cmd.args(["--yes", "--json"]);
    let result = json(set_cmd, &set);
    assert_eq!(result["changed"], true);
    assert!(!result.to_string().contains("private"));
    assert_eq!(rows("editor")["inputs"][0]["value"], "a\tprivate\nvalue");
    assert_eq!(
        rows("editor")["inputs"][1]["value"],
        serde_json::Value::Null
    );
    assert_eq!(rows("other")["inputs"][0]["value"], serde_json::Value::Null);
    let mut alt_cmd = s.cmd();
    alt_cmd.arg("--repo").arg(&alternate);
    assert_eq!(
        json(alt_cmd, &["--json", "files", "local-inputs", "editor"])["inputs"][0]["value"],
        serde_json::Value::Null
    );
    let output = s
        .repo()
        .args(["files", "local-inputs", "editor"])
        .assert()
        .success();
    assert!(
        String::from_utf8_lossy(&output.get_output().stdout).contains("\"a\\tprivate\\nvalue\"")
    );
    let rendered = json(
        s.repo(),
        &["--json", "files", "preview-generated", "editor"],
    );
    assert_eq!(rendered["rendered"], "editor=a\tprivate\nvalue");
    assert_eq!(
        rendered["resolved_inputs"]["local.name"]["provenance"],
        "machine_local"
    );
    let output = s
        .repo()
        .args([
            "--yes",
            "files",
            "set-local-input",
            "editor",
            "undeclared",
            "not-recorded",
        ])
        .assert()
        .failure();
    assert!(String::from_utf8_lossy(&output.get_output().stderr).contains("Declare the input"));
    s.repo()
        .args(["--yes", "files", "set-local-input", "editor", "name", ""])
        .assert()
        .success();
    assert_eq!(rows("editor")["inputs"][0]["value"], "");
    assert_eq!(
        json(
            s.repo(),
            &[
                "--json",
                "--dry-run",
                "files",
                "clear-local-input",
                "editor",
                "name"
            ]
        )["proposed"],
        serde_json::Value::Null
    );
    assert_eq!(rows("editor")["inputs"][0]["value"], "");
    s.repo()
        .args(["--yes", "files", "clear-local-input", "editor", "name"])
        .assert()
        .success();
    assert_eq!(
        rows("editor")["inputs"][0]["value"],
        serde_json::Value::Null
    );
    assert_eq!(fs::read_to_string(path).unwrap(), manifest);
    assert_eq!(
        fs::read_to_string(alternate.join("dort.toml")).unwrap(),
        manifest
    );
    assert!(!s.home.join("settings").exists());
    assert!(!s.home.join("other").exists());
}

#[test]
fn template_files_cli_reviews_exact_bytes_and_keeps_displaced_copies() {
    let s = Sandbox::new();
    s.init();
    let source = s.root.join("draft.txt");
    let path = "templates/editor.jinja";
    let destination = s.repo.join(path);
    let original = "key=1 \r\nlast";
    fs::write(&source, original).unwrap();
    let write = |verb: &str, flags: &[&str]| {
        s.repo()
            .args(flags)
            .args(["files", "templates", verb, path, "--from"])
            .arg(&source)
            .assert()
    };
    let missing = write("create", &["--dry-run"]).success();
    let review = String::from_utf8_lossy(&missing.get_output().stdout).to_string();
    assert!(
        review.contains("Create folder: templates | permissions 0755")
            && review.contains("Create template file: templates/editor.jinja"),
        "{review}"
    );
    assert!(!s.repo.join("templates").exists());
    let review = write("create", &["--json", "--dry-run", "--yes"]).success();
    let review: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(review["action"], "create");
    assert_eq!(review["folder"]["path"], "templates");
    assert_eq!(review["folder"]["permissions"], 0o755);
    assert_eq!(review["after"], original);
    assert!(!destination.exists());
    write("create", &[]).code(2);
    assert!(!destination.exists());
    write("create", &["--yes"])
        .success()
        .stdout("Created templates/ with permissions 0755.\nCreated template file.\n");
    assert_eq!(
        fs::metadata(s.repo.join("templates"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(fs::read(&destination).unwrap(), original.as_bytes());
    s.repo()
        .args(["files", "templates", "list"])
        .assert()
        .success()
        .stdout("No template files found.\n");
    let shown = s
        .repo()
        .args(["files", "templates", "show", path])
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&shown.get_output().stdout).contains("|key=1 \\r\\n|\n|last|"));

    fs::write(&source, "key=2\n").unwrap();
    let result = write("edit", &["--json", "--yes"]).success();
    let result: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(result["outcome"], "edited");
    let events = s.events();
    let edit = events
        .iter()
        .find(|e| e["action"] == "edit_template")
        .unwrap();
    assert_eq!(edit["saved_copies"][0]["available"], true);
    assert_eq!(
        edit["saved_copies"][0]["reference"]["path"],
        result["retained"]["displaced"]
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e["action"] == "create_template")
            .count(),
        1
    );
    assert!(!serde_json::to_string(&events).unwrap().contains("key="));
    assert_eq!(fs::read(&destination).unwrap(), b"key=2\n");
    for name in ["reviewed", "displaced"] {
        assert_eq!(
            fs::read(result["retained"][name].as_str().unwrap()).unwrap(),
            original.as_bytes()
        );
    }
    assert_eq!(fs::read(s.repo.join("dort.toml")).unwrap(), b"schema = 1\n");
}

#[test]
fn template_files_cli_delete_reviews_moves_and_refuses_referenced_files() {
    let s = Sandbox::new();
    s.init();
    fs::create_dir(s.repo.join("templates")).unwrap();
    fs::write(s.repo.join("templates/unused.jinja"), "keep me\n").unwrap();
    fs::write(s.repo.join("templates/used.jinja"), "used\n").unwrap();
    fs::write(
        s.repo.join("dort.toml"),
        "schema = 1\n[[files]]\nid = \"used\"\nmode = \"template\"\nsource = \"templates/used.jinja\"\ntarget = \"~/used\"\n",
    )
    .unwrap();
    let delete = |path: &str, flags: &[&str]| {
        s.repo()
            .args(flags)
            .args(["files", "templates", "delete", path])
            .assert()
    };
    let refused = delete("templates/used.jinja", &["--dry-run"]).code(2);
    assert!(
        String::from_utf8_lossy(&refused.get_output().stderr)
            .contains("Template file \"templates/used.jinja\" is still used"),
        "{}",
        String::from_utf8_lossy(&refused.get_output().stderr)
    );
    assert!(s.repo.join("templates/used.jinja").exists());

    let review = delete("templates/unused.jinja", &["--json", "--dry-run"]).success();
    let review: serde_json::Value = serde_json::from_slice(&review.get_output().stdout).unwrap();
    assert_eq!(review["action"], "delete");
    assert_eq!(review["before"], "keep me\n");
    assert!(review["after"].is_null() && review["retained"].is_null());
    assert_eq!(review["mappings"], 0);
    assert_eq!(review["permissions"], 0o644);
    let removed = review["removed"].as_str().unwrap().to_string();
    assert!(!std::path::Path::new(&removed).exists());
    assert!(s.repo.join("templates/unused.jinja").exists());

    let text = delete("templates/unused.jinja", &["--dry-run"]).success();
    let text = String::from_utf8_lossy(&text.get_output().stdout).to_string();
    assert!(
        text.starts_with("Delete template file: templates/unused.jinja\n")
            && text.contains("Removed file kept at: ")
            && text.contains("|keep me\\n|"),
        "{text}"
    );

    delete("templates/unused.jinja", &[]).code(2);
    assert!(s.repo.join("templates/unused.jinja").exists());

    let done = delete("templates/unused.jinja", &["--json", "--yes"]).success();
    let done: serde_json::Value = serde_json::from_slice(&done.get_output().stdout).unwrap();
    assert_eq!(done["outcome"], "deleted");
    let removed = done["removed"].as_str().unwrap();
    assert_eq!(fs::read(removed).unwrap(), b"keep me\n");
    assert!(!s.repo.join("templates/unused.jinja").exists());
    assert_eq!(
        fs::read_to_string(s.repo.join("dort.toml")).unwrap(),
        "schema = 1\n[[files]]\nid = \"used\"\nmode = \"template\"\nsource = \"templates/used.jinja\"\ntarget = \"~/used\"\n"
    );
}

#[test]
fn action_history_links_exact_backups_without_replaying_or_disclosing_content() {
    let s = Sandbox::new();
    let history = |args: &[&str]| {
        let output = s
            .cmd()
            .args(["--json", "history"])
            .args(args)
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap()
    };
    assert!(history(&[])["events"].as_array().unwrap().is_empty());
    s.assert_no_state();
    s.init();
    fs::write(s.home.join(".a"), "not-for-history-plaintext").unwrap();
    for options in [&["--dry-run"][..], &[]] {
        let mut command = s.repo();
        command
            .args(options)
            .args(["files", "add", "~/.a", "--id", "a", "--source", "files/a"]);
        if options.is_empty() {
            command.assert().failure();
        } else {
            command.assert().success();
        }
    }
    assert_eq!(history(&[])["events"].as_array().unwrap().len(), 1);
    s.repo()
        .args([
            "--yes", "files", "add", "~/.a", "--id", "a", "--source", "files/a",
        ])
        .assert()
        .success();
    let report = history(&[]);
    let events = report["events"].as_array().unwrap();
    assert_eq!(events.len(), 2, "setup and adoption each appear once");
    let event = events
        .iter()
        .find(|event| event["action"] == "file_change")
        .unwrap();
    assert_eq!(event["outcome"], "succeeded");
    assert_eq!(event["legacy"], false);
    assert!(!event["items"].as_array().unwrap().is_empty());
    let copies = event["saved_copies"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    let original = copies
        .iter()
        .find(|copy| copy["reference"]["kind"] == "original_file")
        .unwrap();
    assert_eq!(original["available"], true);
    let id = original["reference"]["id"].as_str().unwrap();
    let reverse = history(&["--backup", id]);
    assert_eq!(
        reverse["events"].as_array().unwrap(),
        std::slice::from_ref(event)
    );
    let event_id = event["id"].as_str().unwrap();
    let state = s.home.join(".local/state/dort");
    let db = rusqlite::Connection::open(state.join("state.db")).unwrap();
    db.execute(
        "INSERT INTO events VALUES (?1, ?2, 'unreadable event')",
        rusqlite::params!["f".repeat(64), [0u8; 8]],
    )
    .unwrap();
    let marker = state.join("backup-index-pending");
    fs::write(&marker, "repair").unwrap();
    let exact = history(&["--backup", id]);
    assert_eq!(exact["events"], reverse["events"]);
    assert_eq!(exact["events_unavailable"], false);
    assert_eq!(exact["legacy_unavailable"], false);
    assert_eq!(fs::read_to_string(marker).unwrap(), "repair");

    fs::remove_file(original["reference"]["path"].as_str().unwrap()).unwrap();
    let missing = history(&[event_id]);
    assert_eq!(history(&["--backup", id])["events"], missing["events"]);
    assert!(
        history(&["--backup", &id[..63]])["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let copy = missing["events"][0]["saved_copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|copy| copy["reference"]["id"] == id)
        .unwrap();
    assert_eq!(copy["available"], false);
    assert!(s.home.join(".a").is_symlink());
    assert_eq!(report["skipped"], 0);
    assert!(!report.to_string().contains("not-for-history-plaintext"));
}

#[test]
fn history_search_defaults_to_one_page_and_all_lists_only_matches() {
    use dort_core::{
        context::HostContext,
        history::{Action, Item, Outcome, Recorder},
        platform::{Architecture, Platform},
    };
    let s = Sandbox::new();
    let host = HostContext::new(
        s.home.clone(),
        None,
        None,
        Platform::detect().unwrap(),
        Architecture::detect().unwrap(),
    )
    .unwrap();
    for _ in 0..102 {
        Recorder::start(
            &host,
            Action::FileChange,
            None,
            vec![Item::Path("/work/CAFÉ \"%_ settings".into())],
        )
        .finish(Outcome::Succeeded);
    }
    for _ in 0..101 {
        Recorder::start(&host, Action::Sync, None, Vec::new()).finish(Outcome::Succeeded);
    }
    assert!(s.events().iter().all(|event| event["action"] == "sync"));
    let run = |all| {
        let mut cmd = s.cmd();
        cmd.args(["--json", "history", "--search", "fé \"%_"]);
        if all {
            cmd.arg("--all");
        }
        let output = cmd.assert().success();
        serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap()
    };
    let page = run(false);
    let all = run(true);
    let every = all["events"].as_array().unwrap();
    assert_eq!(every.len(), 102);
    assert!(every.iter().all(|event| event["action"] == "file_change"));
    assert_eq!(page["events"].as_array().unwrap(), &every[..100]);
    assert_eq!(page["older_available"], true);
    assert_eq!(all["older_available"], false);
    let more = s
        .cmd()
        .args(["history", "--search", "fé \"%_"])
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&more.get_output().stderr).contains("Add `--all`"));
    let short = s
        .cmd()
        .args(["history", "--search", "é🙂"])
        .assert()
        .code(2);
    assert!(String::from_utf8_lossy(&short.get_output().stderr).contains("at least 3 characters"));
    s.cmd()
        .args(["--json", "history", every[101]["id"].as_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn exact_backup_history_migrates_version_three_links() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let events = s.events();
    let event = events
        .iter()
        .find(|event| event["action"] == "file_change")
        .unwrap();
    let event_id = event["id"].as_str().unwrap();
    let copies = event["saved_copies"].as_array().unwrap();
    let copy = |kind| {
        copies
            .iter()
            .find(|copy| copy["reference"]["kind"] == kind)
            .unwrap()
    };
    let original = &copy("original_file")["reference"];
    let manifest = &copy("manifest")["reference"];
    let original_id = original["id"].as_str().unwrap();
    let manifest_id = manifest["id"].as_str().unwrap();
    let state = s.home.join(".local/state/dort");
    let db = rusqlite::Connection::open(state.join("state.db")).unwrap();
    db.execute_batch(
        "DROP TRIGGER event_links_delete;
         DROP TRIGGER history_search_delete;
         DROP TABLE history_search;
         DROP TABLE history_documents;
         DROP TABLE event_backups;
         DROP TABLE event_journals;
         UPDATE state_components SET version = 3 WHERE component = 'history';",
    )
    .unwrap();
    db.execute(
        "UPDATE events SET event = json_set(event, '$.outcome', 'interrupted', '$.backups', json(?1))
         WHERE id = ?2",
        rusqlite::params![serde_json::json!([manifest]).to_string(), event_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO events VALUES (?1, ?2, 'unreadable event')",
        rusqlite::params!["f".repeat(64), [0u8; 8]],
    )
    .unwrap();
    fs::remove_file(original["path"].as_str().unwrap()).unwrap();
    let exact = |id| {
        let output = s
            .cmd()
            .args(["--json", "history", "--backup", id])
            .assert()
            .success();
        let report: serde_json::Value =
            serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(report["events_unavailable"], false);
        assert_eq!(report["events"].as_array().unwrap().len(), 1);
        assert_eq!(report["events"][0]["id"], event_id);
        assert_eq!(report["events"][0]["legacy"], false);
        report["events"][0].clone()
    };
    let matched = exact(original_id);
    let original_copy = matched["saved_copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|copy| copy["reference"]["id"] == original_id)
        .unwrap();
    assert_eq!(original_copy["available"], false);
    assert_eq!(
        db.query_row(
            "SELECT version FROM state_components WHERE component = 'history'",
            [],
            |row| row.get::<_, i32>(0)
        )
        .unwrap(),
        5
    );

    db.execute(
        "UPDATE events SET event = json_set(event, '$.outcome', 'succeeded') WHERE id = ?1",
        [event_id],
    )
    .unwrap();
    let matched = exact(manifest_id);
    assert_eq!(
        matched["saved_copies"],
        serde_json::json!([{"reference": manifest, "available": true}])
    );
}

#[test]
fn earlier_journal_history_is_imported_once_and_can_be_found_by_id() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let state = s.home.join(".local/state/dort");
    let modern = s.events();
    let original = modern
        .iter()
        .flat_map(|event| event["saved_copies"].as_array().unwrap())
        .find(|copy| copy["reference"]["kind"] == "original_file")
        .unwrap();
    let backup_id = original["reference"]["id"].as_str().unwrap();
    let db = rusqlite::Connection::open(state.join("state.db")).unwrap();
    db.execute_batch(
        "DROP TABLE events;
         DROP TABLE history_search;
         DROP TABLE history_documents;
         DROP TABLE history_meta;
         DROP TABLE past_journals;
         DROP TABLE journal_import;
         DROP TABLE timeline;
         DROP TABLE event_backups;
         DROP TABLE event_journals;
         DELETE FROM state_components WHERE component = 'history';",
    )
    .unwrap();
    let exact = || {
        let output = s
            .cmd()
            .args(["--json", "history", "--backup", backup_id])
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&output.get_output().stdout).unwrap()
    };
    let unarchived = exact();
    assert!(
        !db.query_row(
            "SELECT EXISTS (SELECT 1 FROM state_components WHERE component = 'history')",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );
    let before = s.events();
    let adoption = before
        .iter()
        .find(|event| event["operation"] == "Adopt files")
        .unwrap();
    assert_eq!(adoption["legacy"], true);
    assert_eq!(adoption["outcome"], "succeeded");
    let matched = s
        .cmd()
        .args(["--json", "history", "--search", "doPt fil"])
        .assert()
        .success();
    let matched: serde_json::Value = serde_json::from_slice(&matched.get_output().stdout).unwrap();
    assert_eq!(matched["events"], serde_json::json!([adoption]));
    assert_eq!(unarchived["events"], serde_json::json!([adoption]));
    assert_eq!(exact(), unarchived);
    fs::create_dir(state.join("repositories").join("unrelated-invalid-id")).unwrap();
    assert_eq!(s.events(), before);
    let output = s
        .cmd()
        .args(["--json", "history", adoption["id"].as_str().unwrap()])
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(report["legacy_unavailable"], false);
    assert_eq!(
        report["events"].as_array().unwrap(),
        std::slice::from_ref(adoption)
    );
}

#[test]
fn action_history_leaves_recovery_available_when_the_database_is_unreadable() {
    let s = Sandbox::new();
    s.init();
    let db = rusqlite::Connection::open(s.home.join(".local/state/dort/state.db")).unwrap();
    db.execute("DROP TABLE events", []).unwrap();
    s.add();
    assert!(s.home.join(".a").is_symlink());
    assert!(
        !db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'events')",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );
    let output = s.cmd().args(["--json", "history"]).assert().success();
    let report: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(report["events_unavailable"], true);
    assert_eq!(report["legacy_unavailable"], false);
    assert!(
        report["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| { event["legacy"] == true && event["outcome"] == "succeeded" })
    );
}

#[test]
fn action_history_never_persists_local_values_or_clone_errors() {
    let s = Sandbox::new();
    s.init();
    fs::write(s.repo.join("dort.toml"), "schema = 1\n[[files]]\nid='settings'\nmode='template'\ntarget='~/settings'\nsyntax='jinja'\nlocal_inputs=['name']\ntemplate='{{ local.name }}'\n").unwrap();
    for _ in 0..2 {
        s.repo()
            .args([
                "--yes",
                "files",
                "set-local-input",
                "settings",
                "name",
                "private-value-not-in-history",
            ])
            .assert()
            .success();
    }
    s.cmd()
        .args([
            "--yes",
            "clone",
            "https://example.invalid/raw-clone-input",
            "clone",
        ])
        .assert()
        .failure();
    let output = s.cmd().args(["--json", "history"]).assert().success();
    let bytes = &output.get_output().stdout;
    let text = std::str::from_utf8(bytes).unwrap();
    assert!(!text.contains("private-value-not-in-history") && !text.contains("raw-clone-input"));
    let report: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    let entries = report["events"].as_array().unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry["action"] == "settings_change")
            .count(),
        1
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["action"] == "repository_setup" && entry["outcome"] == "failed")
    );
}

#[test]
fn corrupt_config_and_shared_database_have_independent_recovery_paths() {
    let s = Sandbox::new();
    s.init();
    s.add();
    let config = s.home.join(".config/dort/local.toml");
    let database = s.home.join(".local/state/dort/state.db");
    let broken = b"private-value = [\"do-not-print-this\"\n";
    let broken_db = b"not a SQLite database";
    fs::write(&config, broken).unwrap();

    fn diagnose(s: &Sandbox) -> serde_json::Value {
        let output = s.cmd().args(["--json", "doctor"]).assert().code(4);
        let stdout = &output.get_output().stdout;
        assert!(!String::from_utf8_lossy(stdout).contains("do-not-print-this"));
        serde_json::from_slice(stdout).unwrap()
    }

    let report = diagnose(&s);
    assert_eq!(report["config_issue"]["path"], config.to_str().unwrap());
    assert!(report["database_issue"].is_null());
    fs::write(&database, broken_db).unwrap();
    let report = diagnose(&s);
    assert_eq!(report["database_issue"]["path"], database.to_str().unwrap());
    assert!(report["registered_repositories"].is_null());

    let preview = s
        .cmd()
        .args(["--json", "--dry-run", "config", "reset"])
        .assert()
        .success();
    let preview: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    let saved = PathBuf::from(preview["save_to"].as_str().unwrap());
    assert!(!saved.exists());
    s.cmd().args(["--json", "config", "reset"]).assert().code(2);
    assert_eq!(fs::read(&config).unwrap(), broken);
    assert!(!saved.exists());

    for arguments in [
        vec!["history"],
        vec!["history", "--all"],
        vec!["history", "--search", "adopt"],
    ] {
        let output = s.cmd().arg("--json").args(arguments).assert().success();
        let history: serde_json::Value =
            serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(history["events_unavailable"], true);
        assert_eq!(history["legacy_unavailable"], false);
        assert!(
            history["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["operation"] == "Adopt files")
        );
    }

    s.cmd()
        .args(["--json", "--yes", "config", "reset"])
        .assert()
        .success();
    assert_eq!(fs::read(&saved).unwrap(), broken);
    assert_eq!(fs::metadata(&saved).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::read(&database).unwrap(), broken_db);
    assert!(
        fs::symlink_metadata(s.home.join(".a"))
            .unwrap()
            .is_symlink()
    );
    let report = diagnose(&s);
    assert!(report["config_issue"].is_null());
    assert_eq!(report["registered_repositories"], 0);
    assert!(!report["database_issue"].is_null());
    s.cmd()
        .args(["--json", "--yes", "config", "reset"])
        .assert()
        .code(2);
}
