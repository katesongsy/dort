mod support;

use dort_core::{
    Error,
    environment::{AbandonPreview, Check, Item, Preview, Run, StepEvent, observe_check},
    local::{RepositoryRegistry, repository_state_path},
    platform::Platform,
    state::WriterLock,
    tools::inspection::{self, Query},
};
use serde_json::Value;
use std::{collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::PathBuf};

const MANIFEST: &str = r#"
schema = 1

[profiles]
available = ['work']
default = ['work']

[[tools]]
id = 'demo'
[tools.install]
provider = 'brew'
package = 'demo'

[[files]]
id = 'editor'
source = 'settings'
target = '~/.editor'
mode = 'link'
requires = ['demo']
"#;

const BREW: &str = r#"#!/bin/sh
case "$*" in
'help install') printf '%s' '--formula --no-ask --skip-post-install HOMEBREW_NO_INSTALL_UPGRADE HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK HOMEBREW_NO_INSTALL_CLEANUP';;
'--prefix') printf '%s\n' "$HOME/prefix";;
'--repository') printf '%s\n' "$HOME/prefix/Homebrew";;
'--cellar') printf '%s\n' "$HOME/prefix/Cellar";;
'info --json=v2 --installed --formula')
  printf Q >> "$HOME/calls"
  [ ! -f "$HOME/unavailable" ] || exit 3
  if [ -f "$HOME/installed" ]; then
    printf '{"formulae":[{"full_name":"demo","installed":[{"version":"1.2.3"}]}]}'
  else
    printf '{"formulae":[]}'
  fi;;
'info --json=v2 --formula homebrew/core/demo')
  printf '{"formulae":[{"name":"demo","full_name":"demo","tap":"homebrew/core","disabled":false,"versions":{"stable":"1.2.3"},"installed":['
  if [ -f "$HOME/installed" ]; then printf '{"version":"1.2.3"}'; fi
  printf ']}]}';;
'install --formula --no-ask --skip-post-install homebrew/core/demo')
  printf I >> "$HOME/calls"
  keg="$HOME/prefix/Cellar/demo/1.2.3/bin"
  /bin/mkdir -p "$keg" || exit 12
  printf '#!/bin/sh\nexit 0\n' > "$keg/demo"
  /bin/chmod 700 "$keg/demo" || exit 12
  /bin/ln -s "$keg/demo" "${PATH%%:*}/demo" || exit 12
  printf installed > "$HOME/installed"
  [ ! -f "$HOME/fail-install" ] || exit 9;;
*) exit 90;;
esac
"#;

struct Fixture {
    home: support::TestHome,
    repo: PathBuf,
    records: PathBuf,
    brew: PathBuf,
    bin: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let mut home = support::TestHome::new();
        home.host.platform = Platform::Macos;
        let repo = home.repository("repo");
        fs::write(repo.join("dort.toml"), MANIFEST).unwrap();
        fs::write(repo.join("settings"), "editor settings\n").unwrap();
        let lock = WriterLock::acquire(&home.host).unwrap();
        let id = RepositoryRegistry::register(&home.host, &lock, &repo).unwrap();
        let records = repository_state_path(&home.host, &id)
            .unwrap()
            .join("environment");
        let prefix = home.host.home.join("prefix");
        for dir in [
            "Homebrew/bin",
            "Homebrew/Library",
            "Cellar",
            "bin",
            "etc",
            "include",
            "lib",
            "opt",
            "sbin",
            "share",
            "var/homebrew",
        ] {
            fs::create_dir_all(prefix.join(dir)).unwrap();
        }
        let brew = prefix.join("Homebrew/bin/brew");
        fs::write(&brew, BREW).unwrap();
        fs::set_permissions(&brew, fs::Permissions::from_mode(0o700)).unwrap();
        let bin = prefix.join("bin");
        Self {
            home,
            repo,
            records,
            brew,
            bin,
        }
    }

    fn report(&self) -> inspection::Report {
        inspection::Preview::new(
            Query::BrewFormulae,
            self.brew.clone(),
            self.home.host.home.clone(),
            vec![self.bin.clone()],
        )
        .unwrap()
        .approve()
        .inspect()
    }

    fn observe(
        &self,
        still_current: impl FnOnce() -> dort_core::Result<()>,
    ) -> dort_core::Result<Check> {
        observe_check(
            &self.home.host,
            &self.repo,
            &[],
            vec![self.bin.clone()],
            [(BTreeSet::from(["demo".into()]), self.report())],
            still_current,
        )
    }

    fn check(&self) -> Check {
        self.observe(|| Ok(())).unwrap()
    }

    fn preview(&self, resume: bool, check: Option<&Check>) -> Preview {
        Preview::prepare(&self.home.host, &self.repo, &[], resume, check).unwrap()
    }

    fn fail_install(&self, check: &Check) -> Value {
        self.flag("fail-install");
        let run = self
            .preview(false, Some(check))
            .approve()
            .unwrap()
            .execute(&self.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
            .unwrap();
        let run = serde_json::to_value(run).unwrap();
        assert_eq!(run["steps"][0]["progress"]["state"], "uncertain", "{run:#}");
        assert_eq!(run["steps"][1]["progress"]["state"], "pending");
        assert!(!self.home.host.home.join(".editor").exists());
        run
    }

    fn flag(&self, name: &str) {
        fs::write(self.home.host.home.join(name), "").unwrap();
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.home.host.home.join("calls")).unwrap()
    }
}

fn review(preview: &Preview) -> Value {
    serde_json::to_value(preview.review()).unwrap()
}

#[test]
fn installed_package_without_a_command_is_already_correct() {
    let f = Fixture::new();
    f.flag("installed");
    let check = f.check();
    let preview = f.preview(false, Some(&check));
    assert!(!preview.blocked(), "{}", preview.human());
    assert_eq!(review(&preview)["rows"][0]["status"], "Already correct");
    let mut actions = Vec::new();
    let run = preview
        .approve()
        .unwrap()
        .execute(
            &f.home.host,
            |_| Ok(()),
            |event| {
                if let StepEvent::Applying { item, .. } = event {
                    actions.push(item.clone());
                }
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    assert_eq!(actions, [Item::File("editor".into())]);
}

#[test]
fn checks_need_explicit_evidence_and_never_open_legacy_files() {
    let f = Fixture::new();
    let lock = WriterLock::acquire(&f.home.host).unwrap();
    let check = f.check();
    assert!(matches!(
        f.observe(|| Err(Error::Locked(None))),
        Err(Error::Locked(None))
    ));
    drop(lock);
    assert!(!f.records.exists());
    fs::create_dir_all(&f.records).unwrap();
    let legacy = f.records.join("check.json");
    fs::write(&legacy, "not an environment record").unwrap();
    fs::set_permissions(&f.records, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600)).unwrap();
    let calls = f.calls();
    let no_evidence = f.preview(false, None);
    assert!(no_evidence.blocked());
    assert_eq!(review(&no_evidence)["rows"][0]["status"], "Unknown");
    let text = no_evidence.human();
    assert!(text.contains("This package has not been checked"), "{text}");
    assert!(text.contains("Run Environment check"), "{text}");
    let in_memory = f.preview(false, Some(&check));
    assert!(!in_memory.blocked(), "{}", in_memory.human());
    assert_eq!(review(&in_memory)["rows"][0]["status"], "Install");
    assert_eq!(f.calls(), calls);
    let run = in_memory
        .approve()
        .unwrap()
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    assert_eq!(
        fs::read_to_string(legacy).unwrap(),
        "not an environment record"
    );
}

#[test]
fn checks_are_ignored_after_scope_changes() {
    let f = Fixture::new();
    let other = f.home.repository("other");
    fs::write(other.join("dort.toml"), MANIFEST).unwrap();
    fs::write(other.join("settings"), "editor settings\n").unwrap();
    let lock = WriterLock::acquire(&f.home.host).unwrap();
    RepositoryRegistry::register(&f.home.host, &lock, &other).unwrap();
    drop(lock);
    let check = f.check();
    assert!(!f.preview(false, Some(&check)).blocked());

    let other_repo = Preview::prepare(&f.home.host, &other, &[], false, Some(&check)).unwrap();
    assert_eq!(review(&other_repo)["rows"][0]["status"], "Unknown");
    let other_profiles =
        Preview::prepare(&f.home.host, &f.repo, &["work".into()], false, Some(&check)).unwrap();
    assert_eq!(review(&other_profiles)["rows"][0]["status"], "Unknown");
    let mut other_host = f.home.host.clone();
    other_host.platform = Platform::Linux;
    let other_host = Preview::prepare(&other_host, &f.repo, &[], false, Some(&check)).unwrap();
    assert_eq!(review(&other_host)["rows"][0]["status"], "Unknown");
    fs::write(f.repo.join("dort.toml"), format!("{MANIFEST}\n# changed\n")).unwrap();
    assert_eq!(
        review(&f.preview(false, Some(&check)))["rows"][0]["status"],
        "Unknown"
    );
    assert_eq!(f.calls(), "Q");
}

#[test]
fn execution_keeps_approved_evidence_but_rechecks_live_before_installing() {
    let f = Fixture::new();
    let approval = f.preview(false, Some(&f.check())).approve().unwrap();
    f.flag("unavailable");
    let run = approval
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(!run.complete());
    assert_eq!(f.calls(), "QQ");
    assert!(!f.home.host.home.join("installed").exists());
    assert!(!f.home.host.home.join(".editor").exists());
    assert!(f.records.join("run.json").exists());
    assert!(!f.records.join("check.json").exists());
}

#[test]
fn resuming_uncertain_install_needs_a_new_check_and_package_report() {
    let f = Fixture::new();
    let before = f.check();
    let saved = f.fail_install(&before);
    assert_eq!(
        serde_json::to_value(Run::latest(&f.home.host, &f.repo).unwrap().unwrap()).unwrap(),
        saved
    );
    assert!(f.preview(true, None).blocked());
    assert!(f.preview(true, Some(&before.clone())).blocked());
    fs::remove_file(f.bin.join("demo")).unwrap();
    let resumed = f
        .preview(true, Some(&f.check()))
        .approve()
        .unwrap()
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(resumed.complete(), "{}", resumed.human());
    assert_eq!(f.calls().replace('Q', ""), "I");
    assert_eq!(
        fs::read_link(f.home.host.home.join(".editor")).unwrap(),
        f.repo.join("settings")
    );
    assert!(!f.records.join("check.json").exists());
}

#[test]
fn abandoning_uncertain_install_archives_run_and_invalidates_current_evidence() {
    let f = Fixture::new();
    let original = f.check();
    let saved = f.fail_install(&original);
    let current = f.check();
    let calls = f.calls();
    let abandon = AbandonPreview::prepare(&f.home.host, &f.repo, Some(&current)).unwrap();
    let reviewed = serde_json::to_value(&abandon).unwrap();
    let abandoned = abandon.approve().execute(&f.home.host).unwrap();
    assert!(abandoned.abandoned());
    let archive = reviewed["archive"].as_str().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(archive).unwrap()).unwrap(),
        saved
    );
    assert_eq!(f.calls(), calls);
    for stale in [None, Some(&current), Some(&original)] {
        assert!(
            review(&f.preview(false, stale))["blockers"]
                .to_string()
                .contains("Run Environment check again")
        );
    }
    assert!(!f.preview(false, Some(&f.check())).blocked());
    assert!(f.preview(true, Some(&f.check())).blocked());
    assert!(!f.records.join("check.json").exists());
}

#[test]
fn long_environment_run_settles_completed_file_steps() {
    let f = Fixture::new();
    let mut manifest = String::from("schema = 1\n\n");
    for n in 0..30 {
        fs::write(f.repo.join(format!("source-{n}")), format!("content {n}\n")).unwrap();
        manifest.push_str(&format!(
            "[[files]]\nid = 'file-{n}'\nsource = 'source-{n}'\ntarget = '~/.file-{n}'\nmode = 'link'\n\n"
        ));
    }
    fs::write(f.repo.join("dort.toml"), manifest).unwrap();
    let run = f
        .preview(false, None)
        .approve()
        .unwrap()
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    for n in 0..30 {
        assert_eq!(
            fs::read_link(f.home.host.home.join(format!(".file-{n}"))).unwrap(),
            f.repo.join(format!("source-{n}"))
        );
    }
}

#[test]
fn plan_blocker_is_shown_before_long_rows() {
    let f = Fixture::new();
    let check = f.check();
    f.fail_install(&check);
    let mut manifest = String::from("schema = 1\n\n");
    for n in 0..30 {
        fs::write(f.repo.join(format!("source-{n}")), format!("content {n}\n")).unwrap();
        manifest.push_str(&format!(
            "[[files]]\nid = 'file-{n}'\nsource = 'source-{n}'\ntarget = '~/.file-{n}'\nmode = 'link'\n\n"
        ));
    }
    fs::write(f.repo.join("dort.toml"), manifest).unwrap();
    let preview = f.preview(false, None);
    assert!(preview.blocked());
    let text = preview.human();
    let blocker = text
        .find("Blocked: The previous environment run did not finish.")
        .unwrap_or_else(|| panic!("{text}"));
    let first_row = text.find("1. file-0:").unwrap_or_else(|| panic!("{text}"));
    assert!(blocker < first_row, "{text}");
}

#[test]
fn run_human_shows_problem_before_rows() {
    let steps: Vec<_> = (0..30)
        .map(|n| {
            serde_json::json!({
                "item": {"kind": "file", "id": format!("file-{n}")},
                "approved": "approved",
                "progress": {"state": "confirmed", "proof": "proof"},
            })
        })
        .collect();
    let run: Run = serde_json::from_value(serde_json::json!({
        "id": "run-id",
        "input": "stamp",
        "steps": steps,
        "problem": "Install result is uncertain.",
    }))
    .unwrap();
    let text = run.human();
    let heading = text.find("Environment run run-id").unwrap();
    let problem = text.find("Install result is uncertain.").unwrap();
    let first_row = text.find("file-0: Confirmed").unwrap();
    assert!(heading < problem, "{text}");
    assert!(problem < first_row, "{text}");
}

#[test]
fn file_only_run_reports_the_file_change_without_a_tool_check() {
    let f = Fixture::new();
    fs::write(
        f.repo.join("dort.toml"),
        r#"
schema = 1

[[files]]
id = 'editor'
source = 'settings'
target = '~/.editor'
mode = 'link'
"#,
    )
    .unwrap();
    let mut steps = Vec::new();
    let run = f
        .preview(false, None)
        .approve()
        .unwrap()
        .execute(
            &f.home.host,
            |_| Ok(()),
            |event| {
                steps.push(event.clone());
                Ok(())
            },
            |_, _| {},
        )
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    assert_eq!(
        steps,
        [StepEvent::Applying {
            item: Item::File("editor".into()),
            position: 1,
            total: 1,
        }]
    );
    assert_eq!(
        fs::read_link(f.home.host.home.join(".editor")).unwrap(),
        f.repo.join("settings")
    );
}

#[test]
fn environment_file_steps_keep_environment_progress_and_drop_nested_file_progress() {
    let f = Fixture::new();
    let check = f.check();
    let mut events = Vec::new();
    let mut steps = Vec::new();
    let mut installs = Vec::new();
    let run = f
        .preview(false, Some(&check))
        .approve()
        .unwrap()
        .execute(
            &f.home.host,
            |event| {
                events.push((event.action, event.progress));
                Ok(())
            },
            |step| {
                steps.push((step.clone(), f.calls()));
                Ok(())
            },
            |tool, event| installs.push((tool.to_owned(), event)),
        )
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    assert_eq!(steps[0], (StepEvent::CheckingInstalledTools, "Q".into()));
    assert_eq!(
        steps[1],
        (
            StepEvent::Applying {
                item: Item::Tool("demo".into()),
                position: 1,
                total: 2,
            },
            "QQ".into(),
        )
    );
    assert!(steps[2..].iter().any(|(event, calls)| {
        *event == StepEvent::CheckingInstalledTools && calls.contains('I')
    }));
    assert_eq!(
        steps.last().unwrap().0,
        StepEvent::Applying {
            item: Item::File("editor".into()),
            position: 2,
            total: 2,
        }
    );
    assert!(!events.is_empty());
    assert!(events.iter().any(|(action, _)| *action == "Create link"));
    assert!(
        events.iter().all(|(_, progress)| progress.is_none()),
        "{events:?}"
    );
    assert!(
        installs.iter().any(|(tool, event)| tool == "demo"
            && *event == dort_core::tools::install::Event::Installing),
        "{installs:?}"
    );
    assert!(
        installs.iter().all(|(tool, _)| tool == "demo"),
        "{installs:?}"
    );
}

#[test]
fn npm_only_environment_installs_missing_prefix_and_applies_dependent_file() {
    let f = Fixture::new();
    let home = &f.home.host.home;
    let runtime = home.join("external-node");
    fs::create_dir(&runtime).unwrap();
    let node = runtime.join("node");
    let cli = runtime.join("npm-cli.js");
    fs::write(&cli, "fixture CLI").unwrap();
    fs::write(
        &node,
        r#"#!/bin/sh
shift
if [ "$1" = ls ]; then
  if [ -f "$HOME/npm-installed" ]; then printf '{"dependencies":{"formatter":{"version":"3.3.3"}}}'
  else printf '{"dependencies":{}}'; fi
  exit 0
fi
[ "$1" = install ] || exit 9
printf installed > "$HOME/npm-installed"
"#,
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(f.repo.join("dort.toml"), "schema=1\n[[tools]]\nid='formatter'\n[tools.install]\nprovider='npm'\npackage='formatter'\nversion='3.3.3'\n[[files]]\nid='editor'\nsource='settings'\ntarget='~/.editor'\nmode='link'\nrequires=['formatter']\n").unwrap();
    let prefix = home.join("npm-globals");
    let binding = inspection::NpmBinding {
        runtime_tool: String::new(),
        node,
        npm_cli: cli,
        prefix: prefix.clone(),
    };
    let dirs = vec![runtime];
    let report = inspection::Preview::bound_npm(binding, home.clone(), dirs.clone())
        .unwrap()
        .approve()
        .inspect();
    assert!(!prefix.exists());
    let check = observe_check(
        &f.home.host,
        &f.repo,
        &[],
        dirs,
        [(BTreeSet::from(["formatter".into()]), report)],
        || Ok(()),
    )
    .unwrap();
    let preview = f.preview(false, Some(&check));
    assert!(!preview.blocked());
    let run = preview
        .approve()
        .unwrap()
        .execute(&f.home.host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    assert!(prefix.join("bin").is_dir());
    assert!(home.join(".editor").is_symlink());
}
