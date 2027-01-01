#[path = "cli/generated.rs"]
mod generated;

use assert_cmd::Command;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

struct Sandbox {
    _temporary: TempDir,
    home: PathBuf,
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        Self {
            _temporary: temporary,
            home,
            root,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dort"));
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("PATH", "/no-external-programs")
            .current_dir(&self.root);
        command
    }

    fn manifest(&self, text: &str) -> PathBuf {
        let repository = self.root.join("repository");
        fs::create_dir_all(&repository).unwrap();
        let path = repository.join("dort.toml");
        fs::write(&path, text).unwrap();
        path
    }

    fn assert_readonly(&self) {
        assert!(!self.home.join(".config").exists());
        assert!(!self.home.join(".local").exists());
        assert_eq!(fs::read_dir(&self.home).unwrap().count(), 0);
    }
}

#[test]
fn help_and_version_work_without_a_host_context() {
    let sandbox = Sandbox::new();
    sandbox
        .command()
        .env_remove("HOME")
        .arg("--help")
        .assert()
        .success();
    sandbox.command().arg("--version").assert().success();
    sandbox.assert_readonly();
}

#[test]
fn doctor_reports_host_without_creating_state_or_running_external_commands() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command()
        .args(["--json", "doctor"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["mode"], "read-only foundation");
    assert_eq!(json["registered_repositories"], 0);
    assert_eq!(json["host"]["home"], sandbox.home.to_str().unwrap());
    assert_eq!(json["host"]["architecture"], std::env::consts::ARCH);
    sandbox.assert_readonly();
}

#[test]
fn example_check_reports_unsupported_features_without_deployment() {
    let sandbox = Sandbox::new();
    let path = sandbox.manifest(include_str!("../examples/dort.toml"));
    let output = sandbox
        .command()
        .args(["--json", "manifest", "check", "--manifest"])
        .arg(&path)
        .args(["--profile", "dev"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["selected_tools"], 3);
    assert_eq!(json["filesystem_and_tools_inspected"], false);
    assert!(json["unsupported_capabilities"].as_array().unwrap().len() >= 3);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        include_str!("../examples/dort.toml")
    );
    sandbox.assert_readonly();
}

#[test]
fn invalid_manifest_returns_json_error_and_nonzero_exit() {
    let sandbox = Sandbox::new();
    let path = sandbox.manifest("schema=99");
    let assertion = sandbox
        .command()
        .args(["--json", "manifest", "check", "--manifest"])
        .arg(path)
        .assert()
        .code(2);
    let output = assertion.get_output();
    assert!(output.stdout.is_empty());
    let json: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(json["kind"], "validation");
    assert!(
        json["error"]
            .as_str()
            .unwrap()
            .contains("Configuration version 99 is not supported")
    );
    sandbox.assert_readonly();
}

#[test]
fn invalid_manifest_prints_the_same_syntax_error_for_manifest_and_environment_checks() {
    use dort_core::{
        context::HostContext,
        local::RepositoryRegistry,
        platform::{Architecture, Platform},
        state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let secret = "PRIVATE_CLI_SYNTAX_VALUE_2c4a";
    let manifest = sandbox.manifest("schema = 1");
    let repo = manifest.parent().unwrap();
    fs::create_dir(repo.join(".git")).unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    RepositoryRegistry::register(&host, &lock, repo).unwrap();
    drop(lock);
    fs::write(
        &manifest,
        format!(
            "schema = 1\n[[tools]]\nid = 'a'\n[tools.install]\nprovider = 'brew'\npackage = \"{secret}\n"
        ),
    )
    .unwrap();
    let manifest = manifest.to_str().unwrap();
    let results: Vec<_> = [
        vec!["manifest", "check", "--manifest", manifest],
        vec!["tools", "check", "--manifest", manifest],
        vec!["environment", "check"],
    ]
    .into_iter()
    .map(|args| {
        let output = sandbox.command().args(args).output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    })
    .collect();
    let expected = &results[0];
    assert_eq!(expected.0, Some(2));
    assert!(
        expected.1.contains("Invalid TOML near line 6."),
        "{expected:?}"
    );
    assert!(!expected.1.contains(secret) && !expected.1.contains("contents withheld"));
    for result in &results {
        assert_eq!(result, expected);
    }
}

#[test]
fn explicit_repository_override_does_not_register_or_write() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest("schema=1");
    sandbox
        .command()
        .arg("--repo")
        .arg(manifest.parent().unwrap())
        .args(["manifest", "check"])
        .assert()
        .success();
    sandbox.assert_readonly();
}

#[test]
fn missing_repository_and_relative_xdg_fail_without_writes() {
    let sandbox = Sandbox::new();
    sandbox
        .command()
        .args(["manifest", "check"])
        .assert()
        .code(2);
    sandbox
        .command()
        .env("XDG_STATE_HOME", "relative")
        .arg("doctor")
        .assert()
        .code(2);
    sandbox.assert_readonly();
}

#[test]
fn unknown_profile_and_conflicting_selection_flags_are_errors() {
    let sandbox = Sandbox::new();
    let path = sandbox.manifest("schema=1");
    sandbox
        .command()
        .args(["manifest", "check", "--manifest"])
        .arg(&path)
        .args(["--profile", "typo"])
        .assert()
        .code(2);
    sandbox
        .command()
        .arg("--repo")
        .arg(&sandbox.root)
        .args(["manifest", "check", "--manifest"])
        .arg(&path)
        .assert()
        .code(2);
    sandbox.assert_readonly();
}

#[test]
fn discovery_needs_no_repository_and_does_not_read_candidate_contents() {
    let sandbox = Sandbox::new();
    fs::write(sandbox.home.join(".zshrc"), "password=DO-NOT-PRINT").unwrap();
    fs::create_dir(sandbox.home.join(".ssh")).unwrap();
    fs::write(sandbox.home.join(".ssh/id_ed25519"), "DO-NOT-PRINT").unwrap();
    let output = sandbox
        .command()
        .args(["--json", "files", "discover"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["candidates"][0]["entry"]["sha256"],
        serde_json::Value::Null
    );
    assert!(!text.contains("DO-NOT-PRINT"));
    assert!(!text.contains("id_ed25519"));
    assert!(!sandbox.home.join(".config").exists());
    assert!(!sandbox.home.join(".local").exists());
}

#[test]
fn discovery_honors_persistent_ignores_without_writes_and_rejects_malformed_preferences() {
    let sandbox = Sandbox::new();
    fs::create_dir_all(sandbox.home.join(".tool/sub")).unwrap();
    fs::write(sandbox.home.join(".tool/sub/config"), "ordinary fixture").unwrap();
    fs::write(sandbox.home.join(".tool-other"), "other").unwrap();
    let config = sandbox.home.join(".config/dort");
    fs::create_dir_all(&config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o700)).unwrap();
    let path = config.join("discovery-ignore.toml");
    fs::write(&path, "paths = ['.tool']\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let output = sandbox
        .command()
        .args(["--json", "files", "discover"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let candidates = report["candidates"].as_array().unwrap();
    assert!(
        candidates
            .iter()
            .all(|c| !c["entry"]["path"].as_str().unwrap().contains(".tool/"))
    );
    assert!(candidates.iter().any(|c| {
        c["entry"]["path"]
            .as_str()
            .unwrap()
            .ends_with(".tool-other")
    }));
    assert!(!sandbox.home.join(".local").exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), "paths = ['.tool']\n");
    fs::write(&path, "paths = ['../outside']\n").unwrap();
    sandbox
        .command()
        .args(["--json", "files", "discover"])
        .assert()
        .failure();
    assert!(!sandbox.home.join(".local").exists());
}

#[test]
fn adoption_json_and_human_previews_do_not_write_any_files_or_print_contents() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest("schema=1\n");
    let target = sandbox.home.join(".zshrc");
    fs::write(&target, "ADOPTION-CONTENT-SENTINEL").unwrap();
    let root = manifest.parent().unwrap();
    let output = sandbox
        .command()
        .arg("--repo")
        .arg(root)
        .args(["--json", "files", "plan", "adopt"])
        .arg(&target)
        .args(["--id", "zshrc", "--source", "files/zshrc"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["preview_only"], true);
    assert_eq!(json["schema"], 1);
    assert_eq!(json["files"][0]["effects"][2]["action"], "copy_source");
    assert!(!text.contains("ADOPTION-CONTENT-SENTINEL"));
    let output = sandbox
        .command()
        .arg("--repo")
        .arg(root)
        .args(["files", "plan", "adopt"])
        .arg(&target)
        .args(["--id", "zshrc", "--source", "files/zshrc"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let human = String::from_utf8(output).unwrap();
    assert!(human.contains("Back up:"));
    assert!(human.contains("Add file entry:"));
    assert!(!human.contains("AddMapping"));
    assert!(human.contains("permissions"));
    assert!(!human.contains("ADOPTION-CONTENT-SENTINEL"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), "schema=1\n");
    assert_eq!(
        fs::read_to_string(target).unwrap(),
        "ADOPTION-CONTENT-SENTINEL"
    );
    assert!(!root.join("files").exists());
    assert!(!sandbox.home.join(".config").exists());
    assert!(!sandbox.home.join(".local").exists());
}

#[test]
fn adoption_checks_source_names_relative_to_the_repository() {
    let sandbox = Sandbox::new();
    let original = sandbox.manifest("schema=1\n");
    let root = sandbox.root.join("secrets/repository");
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::rename(original.parent().unwrap(), &root).unwrap();
    let target = sandbox.home.join(".editorrc");
    fs::write(&target, "theme=light\n").unwrap();

    for (source, code) in [("files/editorrc", 0), ("files/secrets/editorrc", 4)] {
        sandbox
            .command()
            .arg("--repo")
            .arg(&root)
            .args(["files", "plan", "adopt"])
            .arg(&target)
            .args(["--id", "editor", "--source", source])
            .assert()
            .code(code);
    }
    assert!(!root.join("files").exists());
}

#[test]
fn apply_name_only_risk_requires_each_id_and_never_overrides_sensitive_bytes() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema=1\n[[files]]\nid='session'\nsource='one'\ntarget='~/.session.conf'\nmode='link'\n\
         [[files]]\nid='parser'\nsource='two'\ntarget='~/.token-parser'\nmode='link'\n",
    );
    let root = manifest.parent().unwrap();
    let local = sandbox.home.join(".session.conf");
    let other = sandbox.home.join(".token-parser");
    fs::write(root.join("one"), "theme=light\n").unwrap();
    fs::write(root.join("two"), "theme=dark\n").unwrap();
    fs::write(&local, "DORT-BENIGN-CONTENT-SENTINEL\n").unwrap();
    let invoke = || {
        let mut command = sandbox.command();
        command
            .arg("--repo")
            .arg(root)
            .args(["--json", "--yes", "files", "apply"]);
        command
    };

    let preview = invoke().arg("--dry-run").assert().success();
    let report = String::from_utf8_lossy(&preview.get_output().stdout);
    assert!(!report.contains("DORT-BENIGN-CONTENT-SENTINEL"));
    let json: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert!(json["files"].as_array().unwrap().iter().all(|file| {
        file["outcome"] == "change" && file["requires_sensitive_name_confirmation"] == true
    }));
    for args in [vec![], vec!["--confirm-sensitive-name", "session"]] {
        let refusal = invoke().args(args).assert().code(2);
        let error = String::from_utf8_lossy(&refusal.get_output().stderr);
        assert!(error.contains("--confirm-sensitive-name"));
        assert!(error.contains("parser"));
        assert!(!local.is_symlink());
        assert!(!other.exists());
    }

    fs::write(&local, "PRIVATE KEY DORT-SECRET-CONTENT-SENTINEL").unwrap();
    let refusal = invoke()
        .args([
            "--confirm-sensitive-name",
            "session",
            "--confirm-sensitive-name",
            "parser",
        ])
        .assert()
        .code(4);
    let output = refusal.get_output();
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(!report.contains("DORT-SECRET-CONTENT-SENTINEL"));
    assert!(output.stderr.is_empty());
    assert!(!local.is_symlink());
    assert!(!other.exists());
}

#[test]
fn blocked_preview_uses_exit_four_with_complete_json_on_stdout() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema=1\n[[files]]\nid='zshrc'\nsource='missing'\ntarget='~/.zshrc'\nmode='link'\n",
    );
    let output = sandbox
        .command()
        .arg("--repo")
        .arg(manifest.parent().unwrap())
        .args(["--json", "files", "plan", "apply"])
        .assert()
        .code(4)
        .get_output()
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["files"][0]["outcome"], "blocked");
    assert!(json["files"][0]["effects"].as_array().unwrap().is_empty());
    assert!(output.stderr.is_empty());
    sandbox.assert_readonly();
}

#[test]
fn apply_preview_reports_one_actionable_tool_prerequisite_blocker() {
    let sandbox = Sandbox::new();
    let manifest_text = "schema=1
[[tools]]
id='git'
install={provider='brew', package='git'}
[[files]]
id='gitconfig'
source='gitconfig'
target='~/.gitconfig'
mode='link'
requires=['git']
";
    let manifest = sandbox.manifest(manifest_text);
    let root = manifest.parent().unwrap();
    let source = root.join("gitconfig");
    let source_text = "[core]\n\teditor = vim\n";
    fs::write(&source, source_text).unwrap();

    let assertion = sandbox
        .command()
        .arg("--repo")
        .arg(root)
        .args(["--json", "files", "plan", "apply"])
        .assert()
        .code(4);
    let output = assertion.get_output();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let file = &json["files"][0];
    assert_eq!(file["outcome"], "blocked");
    assert_eq!(
        file["blockers"],
        serde_json::json!([
            "This file needs these tools: git. Choose Review environment in Files or run `dort environment plan` to check them."
        ])
    );
    assert_eq!(file["effects"], serde_json::json!([]));
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), manifest_text);
    assert_eq!(fs::read_to_string(source).unwrap(), source_text);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    sandbox.assert_readonly();
}

#[test]
fn inventory_apply_noop_and_both_unmanage_modes_are_readonly() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema=1\n[[files]]\nid='zshrc'\nsource='zshrc'\ntarget='~/.zshrc'\nmode='link'\n",
    );
    let root = manifest.parent().unwrap();
    fs::write(root.join("zshrc"), "safe").unwrap();
    let target = sandbox.home.join(".zshrc");
    std::os::unix::fs::symlink(root.join("zshrc"), &target).unwrap();
    for arguments in [
        vec!["files", "list"],
        vec!["files", "plan", "apply"],
        vec!["files", "plan", "unmanage", "zshrc", "--mode", "keep"],
        vec!["files", "plan", "unmanage", "zshrc", "--mode", "remove"],
    ] {
        let output = sandbox
            .command()
            .arg("--repo")
            .arg(root)
            .arg("--json")
            .args(&arguments)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
        if arguments.last() == Some(&"apply") {
            assert_eq!(json["files"][0]["outcome"], "no_op");
        }
        if arguments.last() == Some(&"remove") {
            assert_eq!(json["files"][0]["requires_removal_acknowledgement"], true);
        }
    }
    assert!(target.is_symlink());
    assert_eq!(fs::read_to_string(root.join("zshrc")).unwrap(), "safe");
    assert!(!sandbox.home.join(".config").exists());
    assert!(!sandbox.home.join(".local").exists());
}

#[test]
fn plan_profile_selection_and_readonly_help_are_explicit() {
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest("schema=1\n[profiles]\navailable=['dev']\n");
    sandbox
        .command()
        .arg("--repo")
        .arg(manifest.parent().unwrap())
        .args(["files", "plan", "apply", "--profile", "dev"])
        .assert()
        .success();
    sandbox
        .command()
        .args(["files", "plan", "apply"])
        .assert()
        .code(2);
    // No approval flags or actual mutation commands are exposed in this slice.
    sandbox.command().args(["files", "apply"]).assert().code(2);
    sandbox
        .command()
        .env_remove("HOME")
        .args(["files", "plan", "--help"])
        .assert()
        .success();
    sandbox.assert_readonly();
}

#[test]
fn recovery_diagnosis_is_read_only_and_never_exposes_replay_commands() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command()
        .args(["--json", "recovery", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["read_only"], true);
    assert_eq!(report["write_blocked"], false);
    assert_eq!(report["transactions"].as_array().unwrap().len(), 0);
    sandbox
        .command()
        .args(["recovery", "rollback"])
        .assert()
        .code(2);
    sandbox.assert_readonly();
}

#[test]
fn malformed_transaction_diagnosis_retains_intent_and_redacts_record_contents() {
    let sandbox = Sandbox::new();
    let state = sandbox.home.join(".local/state/dort");
    let tx = state
        .join("repositories")
        .join("a".repeat(64))
        .join("transactions")
        .join("b".repeat(64));
    fs::create_dir_all(&tx).unwrap();
    for directory in tx.ancestors().take_while(|p| p.starts_with(&state)) {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let checkpoint = tx.join("000000.json");
    fs::write(&checkpoint, b"MALFORMED-SENSITIVE-SENTINEL").unwrap();
    fs::set_permissions(&checkpoint, fs::Permissions::from_mode(0o600)).unwrap();
    let output = sandbox
        .command()
        .args(["--json", "recovery", "list"])
        .assert()
        .code(4)
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["write_blocked"], true);
    assert_eq!(report["transactions"][0]["valid_checkpoints"], 0);
    assert!(
        !String::from_utf8(output)
            .unwrap()
            .contains("MALFORMED-SENSITIVE-SENTINEL")
    );
    assert_eq!(
        fs::read(checkpoint).unwrap(),
        b"MALFORMED-SENSITIVE-SENTINEL"
    );
    assert!(!state.join("lock").exists());
}

#[test]
fn resolve_damaged_operation_keeps_files_and_unblocks_recovery() {
    let sandbox = Sandbox::new();
    let state = sandbox.home.join(".local/state/dort");
    let repository = "a".repeat(64);
    let operation = "b".repeat(64);
    let repo_state = state.join("repositories").join(&repository);
    let tx = repo_state.join("transactions").join(&operation);
    fs::create_dir_all(&tx).unwrap();
    for directory in tx.ancestors().take_while(|p| p.starts_with(&state)) {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let checkpoint = tx.join("000000.json");
    let backup = tx.join("destination.backup");
    fs::write(&checkpoint, b"MALFORMED-SENSITIVE-SENTINEL").unwrap();
    fs::write(&backup, b"previous contents").unwrap();
    for file in [&checkpoint, &backup] {
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let home_file = sandbox.home.join(".keep-me");
    fs::write(&home_file, b"current contents").unwrap();
    sandbox
        .command()
        .args(["recovery", "list"])
        .assert()
        .code(4);
    let resolve = |flag| {
        let mut command = sandbox.command();
        command.args([flag, "recovery", "resolve", &repository, &operation]);
        command
    };
    let preview = resolve("--dry-run").assert().success();
    let preview = String::from_utf8_lossy(&preview.get_output().stdout);
    assert!(preview.contains("Partial changes may remain"));
    assert!(preview.contains("destination.backup"));
    assert!(!preview.contains("MALFORMED-SENSITIVE-SENTINEL"));
    resolve("--yes").assert().code(2);
    resolve("--yes")
        .args(["--confirm-operation", &repository])
        .assert()
        .code(2);
    assert!(checkpoint.is_file());
    assert!(!state.join("lock").exists());
    resolve("--yes")
        .args(["--confirm-operation", &operation])
        .assert()
        .success();
    let archived = repo_state.join("discarded").join(&operation);
    assert!(!tx.exists());
    assert_eq!(
        fs::read(archived.join("000000.json")).unwrap(),
        b"MALFORMED-SENSITIVE-SENTINEL"
    );
    assert_eq!(
        fs::read(archived.join("destination.backup")).unwrap(),
        b"previous contents"
    );
    assert_eq!(fs::read(home_file).unwrap(), b"current contents");
    for flags in [&[][..], &["--all"][..], &["--verify"][..]] {
        let list = sandbox
            .command()
            .args(["--json", "recovery", "list"])
            .args(flags)
            .assert()
            .success();
        assert!(!String::from_utf8_lossy(&list.get_output().stdout).contains(&operation));
    }
    let history = sandbox
        .command()
        .args(["--json", "history"])
        .assert()
        .success();
    let history = String::from_utf8_lossy(&history.get_output().stdout);
    assert!(history.contains("resolve_operation"));
    assert!(history.contains(&operation));
}

#[test]
fn schema2_history_is_reported_without_locking_replaying_or_creating_checkpoints() {
    use dort_core::{
        context::HostContext,
        lifecycle,
        local::{RepositoryRegistry, repository_state_path},
        planner::{self, Request},
        platform::{Architecture, Platform},
        state::WriterLock,
    };
    let sandbox = Sandbox::new();
    let manifest = sandbox.manifest(
        "schema=1\n[[files]]\nid='editor'\nsource='editor'\ntarget='~/.editor'\nmode='link'\n",
    );
    let repo = manifest.parent().unwrap();
    fs::create_dir(repo.join(".git")).unwrap();
    fs::write(repo.join("editor"), "SCHEMA2-CONTENT-SENTINEL").unwrap();
    let host = HostContext::new(
        sandbox.home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    let id = RepositoryRegistry::register(&host, &lock, repo).unwrap();
    let approval = lifecycle::Approval::from_plan(planner::plan(
        planner::observe(&host, repo, &[], Request::Apply).unwrap(),
    ))
    .unwrap();
    assert!(
        lifecycle::execute(&host, &lock, approval, |event| {
            if event.sequence == 2 {
                Err(dort_core::Error::Invalid("injected stop".into()))
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    let history = lifecycle::history(&host).unwrap();
    let tx = repository_state_path(&host, &id)
        .unwrap()
        .join("transactions")
        .join(&history[0].transaction_id);
    let before = fs::read_dir(&tx).unwrap().count();
    // Deliberately retain the writer lock: read-only diagnosis must still work.
    let output = sandbox
        .command()
        .args(["--json", "recovery", "list"])
        .assert()
        .code(4)
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["transactions"][0]["journal_schema"], 2);
    assert_eq!(report["write_blocked"], true);
    assert!(
        !String::from_utf8(output)
            .unwrap()
            .contains("SCHEMA2-CONTENT-SENTINEL")
    );
    sandbox
        .command()
        .args(["recovery", "list"])
        .assert()
        .code(4);
    assert!(!sandbox.home.join(".editor").exists());
    assert_eq!(fs::read_dir(tx).unwrap().count(), before);
    assert_eq!(
        fs::read_to_string(manifest).unwrap(),
        "schema=1\n[[files]]\nid='editor'\nsource='editor'\ntarget='~/.editor'\nmode='link'\n"
    );
}

#[test]
fn malformed_local_configuration_does_not_leak_variable_values() {
    let sandbox = Sandbox::new();
    let config = sandbox.home.join(".config/dort");
    fs::create_dir_all(&config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o700)).unwrap();
    let local = config.join("local.toml");
    fs::write(&local, "schema = 'SENSITIVE-SENTINEL'").unwrap();
    fs::set_permissions(&local, fs::Permissions::from_mode(0o600)).unwrap();
    let report = sandbox
        .command()
        .args(["--json", "doctor"])
        .assert()
        .code(4);
    let stdout = &report.get_output().stdout;
    assert!(!String::from_utf8_lossy(stdout).contains("SENSITIVE-SENTINEL"));
    assert!(report.get_output().stderr.is_empty());
    let json: serde_json::Value = serde_json::from_slice(stdout).unwrap();
    assert_eq!(json["config_issue"]["path"], local.to_str().unwrap());
    assert!(json["database_issue"].is_null());
    assert!(!sandbox.home.join(".local").exists());
}

fn tree(path: &Path, entries: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
    for entry in fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        entries.push((path.clone(), metadata.len(), metadata.modified().unwrap()));
        if metadata.is_dir() {
            tree(&path, entries);
        }
    }
    entries.sort();
}

#[test]
fn manifest_check_lists_unreferenced_source_files_without_writes() {
    let sandbox = Sandbox::new();
    let path = sandbox.manifest(
        "schema=1\n[profiles]\navailable=['work']\n\
         [[files]]\nid='zshrc'\nsource='files/zsh/.zshrc'\ntarget='~/.zshrc'\nmode='link'\n\
         [[files]]\nid='work'\nsource='files/work.conf'\ntarget='~/.work'\nmode='link'\n\
         profiles=['work']\noverrides={macos='files/mac.conf',linux='files/linux.conf'}\n\
         [[files]]\nid='gen'\nsource='templates/gen.jinja'\ntarget='~/.gen'\nmode='template'\n\
         [[files]]\nid='nvim'\nsource='nvim/lua/init.lua'\ntarget='~/.config/nvim/init.lua'\nmode='link'\n\
         [[secrets]]\nid='token'\ntarget='~/.token'\n",
    );
    let repository = path.parent().unwrap();
    for folder in [
        "files/zsh",
        "templates",
        "secrets",
        "nvim/lua",
        ".git",
        "docs",
    ] {
        fs::create_dir_all(repository.join(folder)).unwrap();
    }
    for file in [
        "files/zsh/.zshrc",
        "files/work.conf",
        "files/mac.conf",
        "files/linux.conf",
        "files/stale.txt",
        "files/bad\u{1b}[31mname",
        "templates/gen.jinja",
        "templates/old.jinja",
        "secrets/token.age",
        "secrets/recipients.txt",
        "secrets/gone.age",
        "nvim/lua/init.lua",
        "nvim/lua/extra.lua",
        "README.md",
        "docs/notes.txt",
        ".git/config",
    ] {
        fs::write(repository.join(file), "DO-NOT-PRINT").unwrap();
    }
    let mut before = vec![];
    tree(repository, &mut before);

    let output = sandbox
        .command()
        .args(["--json", "manifest", "check", "--manifest"])
        .arg(&path)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        json["repository_files"],
        serde_json::json!({
            "folders": ["files", "nvim/lua", "secrets", "templates"],
            "unreferenced": [
                "files/bad\u{1b}[31mname",
                "files/stale.txt",
                "nvim/lua/extra.lua",
                "secrets/gone.age",
                "templates/old.jinja",
            ],
            "incomplete": [],
        })
    );
    assert_eq!(json["filesystem_and_tools_inspected"], false);

    let text = sandbox
        .command()
        .args(["manifest", "check", "--manifest"])
        .arg(&path)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("Unreferenced files: 5 not named in dort.toml (left in place)\n"));
    assert!(text.contains("  files/bad\\u{1b}[31mname\n"), "{text}");
    assert!(text.contains("Checked folders: files/, nvim/lua/, secrets/, templates/\n"));
    assert!(!text.contains('\u{1b}') && !text.contains("DO-NOT-PRINT"));
    assert!(!text.contains("README") && !text.contains("docs/") && !text.contains(".git"));

    let mut after = vec![];
    tree(repository, &mut after);
    assert_eq!(before, after);
    sandbox.assert_readonly();
}

#[test]
fn manifest_check_respects_git_ignore_rules() {
    let Some(git) = [
        "/usr/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
    ]
    .into_iter()
    .map(Path::new)
    .find(|path| path.is_file()) else {
        eprintln!("skipping manifest ignore rules test: Git not installed");
        return;
    };
    let sandbox = Sandbox::new();
    let path = sandbox.manifest(
        "schema=1\n[[files]]\nid='extra'\nsource=':(glob)extras/managed'\ntarget='~/.extra'\nmode='link'\n",
    );
    let repository = path.parent().unwrap();
    let git_at = |root: &Path, args: &[&str]| {
        Command::new(git)
            .env_clear()
            .env("HOME", &sandbox.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(root)
            .args(args)
            .assert()
            .success();
    };
    let report = |git_dir: Option<&Path>| {
        let mut command = sandbox.command();
        if let Some(git_dir) = git_dir {
            command.env("PATH", git_dir);
        }
        let output = command
            .env("GIT_DIR", sandbox.root.join(".git"))
            .env("GIT_INDEX_FILE", sandbox.root.join("wrong-index"))
            .args(["--json", "manifest", "check", "--manifest"])
            .arg(&path)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(
            json["repository_files"]["incomplete"],
            serde_json::json!([])
        );
        json["repository_files"]["unreferenced"].clone()
    };

    for folder in [":(glob)extras", "files/.config/app", "files/logs"] {
        fs::create_dir_all(repository.join(folder)).unwrap();
    }
    let candidates = [
        ":(glob)extras/item.lock",
        "files/.config/app/.gitignore",
        "files/.config/app/kept.lock",
        "files/.config/app/settings.json.lock",
        "files/.config/app/tracked.lock",
        "files/global.txt",
        "files/local.txt",
        "files/logs/run.txt",
        "files/odd\t\nname.lock",
        "files/odd\t\nname.txt",
    ];
    for name in candidates.into_iter().chain([":(glob)extras/managed"]) {
        fs::write(repository.join(name), "").unwrap();
    }
    fs::write(repository.join(".gitignore"), "*.lock\nlogs/\n").unwrap();
    fs::write(
        repository.join("files/.config/app/.gitignore"),
        ".gitignore\n!kept.lock\n",
    )
    .unwrap();
    git_at(&sandbox.root, &["init"]);
    assert_eq!(report(git.parent()), serde_json::json!(candidates));

    git_at(repository, &["init"]);
    git_at(
        repository,
        &["add", "-f", "--", "files/.config/app/tracked.lock"],
    );
    fs::write(repository.join(".git/info/exclude"), "local.txt\n").unwrap();
    let global = sandbox.home.join(".config/git");
    fs::create_dir_all(&global).unwrap();
    fs::write(global.join("ignore"), "global.txt\n").unwrap();
    let monitor = sandbox.root.join("fsmonitor");
    fs::write(&monitor, "#!/bin/sh\nprintf invoked > fsmonitor-ran\n").unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o700)).unwrap();
    git_at(
        repository,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );

    let mut before = vec![];
    tree(repository, &mut before);
    assert_eq!(report(None), serde_json::json!(candidates));
    assert_eq!(
        report(git.parent()),
        serde_json::json!([
            "files/.config/app/kept.lock",
            "files/.config/app/tracked.lock",
            "files/odd\t\nname.txt",
        ])
    );
    let fake_bin = sandbox.root.join("bin");
    fs::create_dir(&fake_bin).unwrap();
    let fake_git = fake_bin.join("git");
    fs::write(
        &fake_git,
        "#!/bin/sh\n/bin/cat >/dev/null\nprintf './files/.config/app/settings.json.lock\\000truncated'\n",
    )
    .unwrap();
    fs::set_permissions(&fake_git, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(report(Some(&fake_bin)), serde_json::json!(candidates));

    let mut after = vec![];
    tree(repository, &mut after);
    assert_eq!(before, after);
}

#[test]
fn manifest_check_reports_unscanned_links_and_folders_as_incomplete() {
    let sandbox = Sandbox::new();
    let outside = sandbox.root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("external.txt"), "").unwrap();
    let path = sandbox.manifest(
        "schema=1\n[[files]]\nid='nvim'\nsource='nvim/init.lua'\ntarget='~/.vimrc'\nmode='link'\n",
    );
    let repository = path.parent().unwrap();
    std::os::unix::fs::symlink(&outside, repository.join("nvim")).unwrap();
    fs::create_dir_all(repository.join("files/locked")).unwrap();
    std::os::unix::fs::symlink(&outside, repository.join("files/linked")).unwrap();
    fs::write(repository.join("files/locked/hidden.txt"), "").unwrap();
    fs::set_permissions(
        repository.join("files/locked"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();

    let output = sandbox
        .command()
        .args(["--json", "manifest", "check", "--manifest"])
        .arg(&path)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    fs::set_permissions(
        repository.join("files/locked"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let files = &json["repository_files"];
    assert_eq!(files["folders"], serde_json::json!(["files"]));
    assert_eq!(files["unreferenced"], serde_json::json!([]));
    let incomplete: Vec<_> = files["incomplete"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning.as_str().unwrap())
        .collect();
    assert_eq!(incomplete.len(), 3, "{incomplete:?}");
    assert_eq!(
        incomplete[0],
        "files/linked: symbolic link not followed; not checked"
    );
    assert!(incomplete[1].starts_with("files/locked: could not scan: "));
    assert_eq!(
        incomplete[2],
        "nvim: symbolic link not followed; not checked"
    );
    assert!(!String::from_utf8(output).unwrap().contains("external.txt"));
    sandbox.assert_readonly();
}
