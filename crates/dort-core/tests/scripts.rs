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
        format!("{SCRIPT}policy='on-change'\n"),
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
