use assert_cmd::Command;
use dort_core::{
    context::HostContext,
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
    state::WriterLock,
};
use std::{fs, path::PathBuf, process::Command as GitCommand};

#[test]
fn scripts_cli_read_only_and_noninteractive_run_refused() {
    let Some(git) = [
        "/usr/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file()) else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let home = root.join("home");
    let repo = root.join("repo");
    fs::create_dir(&home).unwrap();
    fs::create_dir_all(repo.join("scripts")).unwrap();
    fs::write(
        repo.join("dort.toml"),
        "schema=1\n[[scripts]]\nid='setup'\nsource='scripts/setup.sh'\n",
    )
    .unwrap();
    fs::write(repo.join("scripts/setup.sh"), "touch \"$HOME/sentinel\"\n").unwrap();
    for args in [
        &["init", "--initial-branch=main"][..],
        &["add", "--all"],
        &["commit", "-m", "fixture"],
    ] {
        assert!(
            GitCommand::new(&git)
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgSign=false"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let host = HostContext::new(
        home.clone(),
        None,
        None,
        Platform::detect().unwrap(),
        Architecture::detect().unwrap(),
    )
    .unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    RepositoryRegistry::register(&host, &lock, &repo).unwrap();
    drop(lock);
    let cmd = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dort"));
        c.env_clear()
            .env("HOME", &home)
            .env(
                "PATH",
                std::env::join_paths([git.parent().unwrap(), std::path::Path::new("/bin")])
                    .unwrap(),
            )
            .current_dir(&repo);
        c
    };
    cmd().args(["--json", "scripts", "list"]).assert().success();
    cmd()
        .args(["--json", "scripts", "show", "setup"])
        .assert()
        .success();
    cmd()
        .args(["--json", "scripts", "run", "setup", "--dry-run"])
        .assert()
        .success();
    cmd()
        .args(["scripts", "run", "setup", "--yes"])
        .assert()
        .code(2);
    cmd().args(["scripts", "run", "setup"]).assert().code(2);
    assert!(!home.join("sentinel").exists());
    assert!(!host.state_dir.join("scripts-attempts").exists());
    let empty_history = cmd().args(["scripts", "history"]).assert().success();
    let text = String::from_utf8_lossy(&empty_history.get_output().stdout);
    assert!(text.contains("No script runs recorded"), "{text}");
    assert!(text.contains("dort scripts list"), "{text}");
    let json_history = cmd()
        .args(["--json", "scripts", "history"])
        .assert()
        .success();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&json_history.get_output().stdout).unwrap(),
        serde_json::json!([])
    );
    cmd()
        .args([
            "scripts",
            "add",
            "second",
            "scripts/setup.sh",
            "--interactive",
            "--yes",
        ])
        .assert()
        .success();
    let declared =
        dort_core::Manifest::parse(&fs::read_to_string(repo.join("dort.toml")).unwrap()).unwrap();
    assert_eq!(
        declared
            .scripts
            .iter()
            .find(|s| s.id == "second")
            .unwrap()
            .execution,
        dort_core::scripts::ExecutionMode::Terminal
    );
    cmd()
        .args(["scripts", "run", "second", "--yes"])
        .assert()
        .code(2);
    assert!(!home.join("sentinel").exists());
    assert!(!host.state_dir.join("scripts-attempts").exists());
    cmd()
        .args([
            "scripts",
            "edit",
            "second",
            "scripts/setup.sh",
            "--timeout-seconds",
            "3",
            "--interactive",
            "--yes",
        ])
        .assert()
        .success();
    cmd()
        .args(["scripts", "remove", "second", "--yes"])
        .assert()
        .success();
    assert!(repo.join("scripts/setup.sh").exists());
    cmd()
        .args([
            "scripts",
            "edit",
            "setup",
            "scripts/setup.sh",
            "--policy",
            "on-change",
            "--interactive",
            "--yes",
        ])
        .assert()
        .success();
    cmd()
        .args(["--json", "environment", "plan"])
        .assert()
        .success();
    cmd()
        .args(["--json", "--yes", "environment", "apply", "--skip-scripts"])
        .assert()
        .code(4);
    assert!(!home.join("sentinel").exists());
    cmd()
        .args(["--json", "--yes", "environment", "resume"])
        .assert()
        .code(4);
    assert!(!home.join("sentinel").exists());
    cmd()
        .args(["--json", "--yes", "environment", "check"])
        .assert()
        .success();
    assert!(!home.join("sentinel").exists());
}
