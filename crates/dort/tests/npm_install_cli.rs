#[path = "support/attempts.rs"]
mod attempts;
use assert_cmd::Command;
use dort_core::{
    context::HostContext,
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
    state::WriterLock,
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
struct Fixture {
    _temp: tempfile::TempDir,
    host: HostContext,
    repo: PathBuf,
    bin: PathBuf,
    node: PathBuf,
    cli: PathBuf,
    brew: PathBuf,
    prefix: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        let repo = root.join("repo");
        let bin = root.join("home/runtime/bin");
        for p in [&home, &repo, &bin] {
            fs::create_dir_all(p).unwrap();
        }
        fs::create_dir(repo.join(".git")).unwrap();
        fs::write(repo.join("dort.toml"), "schema=1\n[[tools]]\nid='node'\n[tools.install]\nprovider='brew'\npackage='node'\n[[tools]]\nid='demo'\nrequires=['node']\n[tools.install]\nprovider='npm'\npackage='demo'\nversion='1.2.3'\nruntime_tool='node'\n").unwrap();
        let host = HostContext::new(
            home,
            None,
            None,
            Platform::detect().unwrap(),
            Architecture::detect().unwrap(),
        )
        .unwrap();
        let lock = WriterLock::acquire(&host).unwrap();
        RepositoryRegistry::register(&host, &lock, &repo).unwrap();
        drop(lock);
        let node = bin.join("node");
        let cli = bin
            .parent()
            .unwrap()
            .join("lib/node_modules/npm/bin/npm-cli.js");
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        let brew = root.join("brew");
        let prefix = host.home.join("globals");
        fs::write(&node, r##"#!/bin/sh
shift
if [ "$1" = ls ]; then
 printf N >> "$HOME/calls"
 if [ -f "$HOME/installed" ]; then printf '{"dependencies":{"demo":{"version":"1.2.3"}}}'; else printf '{"dependencies":{}}'; fi
 exit 0
fi
printf I >> "$HOME/calls"
printf '%s\n' "$@" > "$HOME/argv"
printf PRIVATE_NPM_OUTPUT; printf PRIVATE_NPM_ERROR >&2
if [ -f "$HOME/collision" ]; then exit 9; fi
printf installed > "$HOME/installed"
"##).unwrap();
        fs::write(&brew, "#!/bin/sh\nprintf M >> \"$HOME/calls\"\nprintf '{\"formulae\":[{\"full_name\":\"node\",\"installed\":[{\"version\":\"20.1.0\"}]}]}'\n").unwrap();
        fs::write(&cli, "TRUSTED_SCRIPT_NOT_LAUNCHED_DIRECTLY").unwrap();
        for p in [&node, &brew] {
            fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self {
            _temp: temp,
            host,
            repo,
            bin,
            node,
            cli,
            brew,
            prefix,
        }
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dort"));
        c.env_clear()
            .env("HOME", &self.host.home)
            .env(
                "PATH",
                std::env::join_paths([self.brew.parent().unwrap(), self.bin.as_path()]).unwrap(),
            )
            .current_dir(&self.repo);
        c
    }
    fn install(&self) -> Command {
        let mut c = self.cmd();
        c.args(["--json", "tools", "install-missing", "--npm-prefix"])
            .arg(format!("demo={}", self.prefix.display()));
        c
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.host.home.join("calls")).unwrap_or_default()
    }
    fn attempts(&self) -> serde_json::Value {
        serde_json::from_slice(
            &self
                .cmd()
                .args(["--json", "tools", "attempts"])
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap()
    }
    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.host.state_dir.join("state.db")).unwrap()
    }
}
#[test]
fn npm_dry_run_is_process_free_and_exact_install_uses_independent_runtime_catalog() {
    let f = Fixture::new();
    f.install().args(["--dry-run", "--yes"]).assert().success();
    assert_eq!(f.calls(), "");
    assert!(!f.host.home.join("installed").exists());
    assert!(attempts::empty(&f.host));
    f.install().assert().code(2);
    assert_eq!(f.calls(), "");
    let output = f
        .install()
        .arg("--yes")
        .assert()
        .success()
        .get_output()
        .clone();
    let text = String::from_utf8(output.stdout).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(&text).unwrap();
    let r = &decoded["installation"]["results"][0]["report"];
    assert_eq!(r["outcome"]["package"], "exact_present");
    assert!(r["scope"]["npm"]["binding"].get("runtime_tool").is_none());
    assert!(
        !text.contains("PRIVATE_NPM")
            && !String::from_utf8(output.stderr)
                .unwrap()
                .contains("PRIVATE_NPM")
    );
    assert_eq!(f.calls(), "MNMNIMN"); // Check M,N; fresh catalogs M,N; install; post M,N.
    let argv = fs::read_to_string(f.host.home.join("argv")).unwrap();
    for arg in [
        "--global",
        "--ignore-scripts",
        "--registry=https://registry.npmjs.org/",
        "--userconfig=/dev/null",
        "--globalconfig=/dev/fd/0",
        "demo@1.2.3",
    ] {
        assert!(argv.lines().any(|a| a == arg));
    }
    assert!(!f.attempts()[0]["unresolved"].as_bool().unwrap());
}
#[test]
fn npm_attempts_have_known_and_damaged_scope_closure_without_current_manifest() {
    let f = Fixture::new();
    fs::write(f.host.home.join("collision"), "fixture").unwrap();
    f.install().arg("--yes").assert().code(1);
    let id = f.attempts()[0]["id"].as_str().unwrap().to_owned();
    f.db()
        .execute(
            "UPDATE attempts SET outcome = ?1 WHERE id = ?2",
            rusqlite::params![b"bad".as_slice(), &id],
        )
        .unwrap();
    let a = f.attempts();
    assert_eq!(a[0]["unresolved"], true);
    fs::write(f.repo.join("dort.toml"), "INVALID_CURRENT_MANIFEST").unwrap();
    let calls = f.calls();
    f.cmd()
        .args(["--json", "--dry-run", "tools", "close-attempt", &id])
        .assert()
        .success();
    assert_eq!(calls, f.calls());
    f.cmd()
        .args(["--json", "--yes", "tools", "close-attempt", &id])
        .assert()
        .success();
    assert_eq!(f.attempts()[0]["explicitly_closed"], true);
    f.db()
        .execute(
            "UPDATE attempts SET intent = ?1 WHERE id = ?2",
            rusqlite::params![b"PRIVATE_DAMAGE".as_slice(), &id],
        )
        .unwrap();
    f.cmd()
        .args(["--json", "--yes", "tools", "close-attempt", &id])
        .assert()
        .code(2);
    f.cmd()
        .args([
            "--json",
            "--yes",
            "tools",
            "close-attempt",
            &id,
            "--provider",
            "npm",
            "--executable",
        ])
        .arg(&f.node)
        .arg("--search-dir")
        .arg(&f.bin)
        .arg("--npm-cli")
        .arg(&f.cli)
        .arg("--prefix")
        .arg(&f.prefix)
        .assert()
        .success();
    assert_eq!(f.attempts()[0]["unresolved"], false);
}

#[test]
fn npm_check_uses_the_homebrew_keg_cli_and_outer_prefix() {
    for (formula, version, has_outer_cli) in
        [("node@22", "22.0.0", true), ("node@24", "24.0.0", false)]
    {
        let f = Fixture::new();
        let manifest = f.repo.join("dort.toml");
        fs::write(&manifest, "schema=1\n[[tools]]\nid='demo'\n[tools.install]\nprovider='npm'\npackage='demo'\nversion='1.2.3'\n").unwrap();
        let prefix = f.host.home.join("linuxbrew/.linuxbrew");
        let keg = prefix.join("Cellar").join(formula).join(version);
        let opt = prefix.join("opt").join(formula);
        let node = keg.join("bin/node");
        let cli = keg.join("lib/node_modules/npm/bin/npm-cli.js");
        fs::create_dir_all(node.parent().unwrap()).unwrap();
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        fs::create_dir_all(opt.parent().unwrap()).unwrap();
        fs::rename(&f.node, &node).unwrap();
        fs::rename(&f.cli, &cli).unwrap();
        std::os::unix::fs::symlink(
            "../lib/node_modules/npm/bin/npm-cli.js",
            keg.join("bin/npm"),
        )
        .unwrap();
        std::os::unix::fs::symlink(&keg, &opt).unwrap();
        if has_outer_cli {
            let outer = prefix.join("lib/node_modules/npm/bin/npm-cli.js");
            fs::create_dir_all(outer.parent().unwrap()).unwrap();
            fs::write(outer, "UNRELATED_OUTER_CLI").unwrap();
        }
        let output = f
            .cmd()
            .env("PATH", opt.join("bin"))
            .args(["tools", "check", "--dry-run", "--json", "--manifest"])
            .arg(&manifest)
            .assert()
            .success();
        let value: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        let review = &value["check_review"];
        assert_eq!(review["needs_setup"], serde_json::json!([]), "{formula}");
        assert_eq!(
            review["inspections"][0]["query"]["provider"]["npm_binding"],
            serde_json::json!({"node": node, "npm_cli": cli, "prefix": prefix}),
            "{formula}"
        );
        assert!(f.calls().is_empty());
    }
}

#[test]
fn npm_only_manifest_detects_and_persists_the_native_runtime_without_a_node_tool() {
    use dort_core::local::{LocalConfig, NPM_SETTINGS_ID};
    let f = Fixture::new();
    let manifest = f.repo.join("dort.toml");
    fs::write(&manifest, "schema=1\n[[tools]]\nid='demo'\n[tools.install]\nprovider='npm'\npackage='demo'\nversion='1.2.3'\n").unwrap();
    let original_node = fs::read(&f.node).unwrap();
    let root = f.bin.parent().unwrap();
    f.cmd()
        .args(["--json", "--dry-run", "tools", "check"])
        .assert()
        .success();
    assert!(
        LocalConfig::load(&f.host)
            .unwrap()
            .tool_settings(&manifest)
            .is_empty()
    );
    assert!(f.calls().is_empty());
    f.cmd()
        .args(["--yes", "--json", "tools", "check"])
        .assert()
        .code(4);
    let local = LocalConfig::load(&f.host).unwrap();
    let settings = local.tool_settings(&manifest);
    assert_eq!(settings.len(), 1);
    assert_eq!(settings[0].scope.id, NPM_SETTINGS_ID);
    assert_eq!(settings[0].prefix.as_deref(), Some(root));
    assert!(settings[0].npm_identity.is_some());
    let output = f
        .cmd()
        .args(["--yes", "--json", "tools", "install-missing"])
        .assert()
        .success()
        .get_output()
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let report = &value["installation"]["results"][0]["report"];
    assert_eq!(report["outcome"]["package"], "exact_present");
    assert_eq!(report["scope"]["bound_tools"], serde_json::json!(["demo"]));
    assert_eq!(
        report["scope"]["npm"]["binding"]["prefix"],
        root.to_str().unwrap()
    );
    assert!(
        report["scope"]["npm"]["binding"]
            .get("runtime_tool")
            .is_none()
    );
    assert_eq!(fs::read(&f.node).unwrap(), original_node);
    assert_eq!(
        fs::read_to_string(&manifest)
            .unwrap()
            .matches("[[tools]]")
            .count(),
        1
    );
    let calls = f.calls();
    fs::write(&f.node, "#!/bin/sh\nprintf REPLACED >> \"$HOME/calls\"\n").unwrap();
    let output = f
        .cmd()
        .args(["--dry-run", "--json", "tools", "check"])
        .assert()
        .success()
        .get_output()
        .clone();
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        result["check_review"]["inspections"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        result["check_review"]["needs_setup"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(f.calls(), calls);
}

#[test]
fn explicit_external_prefix_is_session_only_and_read_only_prefix_can_be_checked() {
    let f = Fixture::new();
    let manifest = f.repo.join("dort.toml");
    fs::write(&manifest, "schema=1\n[[tools]]\nid='demo'\n[tools.install]\nprovider='npm'\npackage='demo'\nversion='1.2.3'\n").unwrap();
    let external = f.repo.parent().unwrap().join("external-globals");
    fs::create_dir(&external).unwrap();
    let run = |subcommand: &str| {
        let mut command = f.cmd();
        command
            .args(["--yes", "--json", "tools", subcommand, "--npm-node"])
            .arg(&f.node)
            .arg("--npm-cli")
            .arg(&f.cli)
            .arg("--npm-prefix")
            .arg(&external);
        command
    };
    fs::set_permissions(&external, fs::Permissions::from_mode(0o555)).unwrap();
    run("check").assert().code(4);
    let before = f.calls();
    let result = run("install-missing").output().unwrap();
    assert!(!f.calls()[before.len()..].contains('I'));
    assert!(
        String::from_utf8_lossy(&result.stdout).contains("writable")
            || String::from_utf8_lossy(&result.stderr).contains("writable")
    );
    fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).unwrap();
    run("install-missing").assert().success();
    assert!(
        dort_core::local::LocalConfig::load(&f.host)
            .unwrap()
            .tool_settings(&manifest)
            .is_empty()
    );
}
