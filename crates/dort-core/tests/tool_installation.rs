mod support;
use dort_core::{
    context::HostContext,
    journal,
    local::RepositoryRegistry,
    state::WriterLock,
    tools::{
        inspection,
        install::{self, BinaryState, Event, PackageState, ProcessOutcome, Request},
    },
};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const MANIFEST: &str = "# PRIVATE_MANIFEST_BODY\nschema=1\n[[tools]]\nid='demo'\nbinary='demo'\n[tools.install]\nprovider='npm'\npackage='demo'\nversion='1.2.3'\nruntime_tool='node'\n[[tools]]\nid='node'\nbinary='node'\n[tools.install]\nprovider='brew'\npackage='node'\n";
const PROGRAM: &str = r##"#!/bin/sh
[ "$1" = "$HOME/npm-cli.js" ] || exit 90
shift
if [ "$1" = ls ]; then
  printf q >> "$HOME/calls"
  if [ -f "$HOME/unavailable" ]; then printf PRIVATE_PROVIDER_OUTPUT; exit 1; fi
  if [ -f "$HOME/installed" ]; then printf '{"dependencies":{"demo":{"version":"1.2.3"}}}'
  elif [ -f "$HOME/conflict" ]; then printf '{"dependencies":{"demo":{"version":"9.0.0"}}}'
  else printf '{}'; fi
  exit 0
fi
[ "$#" = 14 ] && [ "$1" = install ] && [ "$2" = --global ] && [ "$3" = --prefix ] && [ "$4" = "$HOME/prefix" ] || exit 91
[ "$PWD" = / ] && [ "$XDG_DATA_HOME" = "$HOME/.local/share" ] && [ -z "$DORT_TEST_PRIVATE_PARENT_SENTINEL" ] && [ -z "$NODE_OPTIONS" ] || exit 92
printf i >> "$HOME/calls"
printf PRIVATE_PROVIDER_OUTPUT
printf PRIVATE_PROVIDER_STDERR >&2
if [ -f "$HOME/fail" ]; then exit 3; fi
if [ -f "$HOME/unverified" ]; then exit 0; fi
printf installed > "$HOME/installed"
"##;
fn binding(host: &HostContext) -> inspection::NpmBinding {
    inspection::NpmBinding {
        runtime_tool: "node".into(),
        node: host.home.join("bin/node"),
        npm_cli: host.home.join("npm-cli.js"),
        prefix: host.home.join("prefix"),
    }
}
fn prepare(
    host: &HostContext,
    request: Request,
    target: &inspection::Report,
) -> dort_core::Result<install::Preview> {
    let runtime = inspection::Preview::new(
        inspection::Query::BrewFormulae,
        host.home.join("brew"),
        host.home.clone(),
        request.search_dirs.clone(),
    )
    .unwrap()
    .approve()
    .inspect();
    let catalogs = vec![
        install::npm::Catalog {
            tools: BTreeSet::from(["demo".into()]),
            query: inspection::Query::NpmGlobals,
            executable: request.executable.clone(),
            search_dirs: request.search_dirs.clone(),
            npm_binding: Some(binding(host)),
        },
        install::npm::Catalog {
            tools: BTreeSet::from(["node".into()]),
            query: inspection::Query::BrewFormulae,
            executable: host.home.join("brew"),
            search_dirs: request.search_dirs.clone(),
            npm_binding: None,
        },
    ];
    install::npm::prepare(
        host,
        request,
        install::npm::Scope {
            binding: binding(host),
            catalogs,
        },
        &[target, &runtime],
    )
}
struct Fixture {
    home: support::TestHome,
    repo: PathBuf,
    executable: PathBuf,
    lock: WriterLock,
}
impl Fixture {
    fn new() -> Self {
        let home = support::TestHome::new();
        let repo = home.repository("repo");
        fs::write(repo.join("dort.toml"), MANIFEST).unwrap();
        fs::create_dir(home.host.home.join("bin")).unwrap();
        let executable = home.host.home.join("bin/node");
        fs::write(home.host.home.join("npm-cli.js"), "PRIVATE_CLI_BODY").unwrap();
        let runtime = home.host.home.join("brew");
        fs::write(&runtime, "#!/bin/sh\nprintf '%s' '{\"formulae\":[{\"full_name\":\"node\",\"installed\":[{\"version\":\"24.0.0\"}]}]}'\n").unwrap();
        fs::set_permissions(runtime, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&executable, PROGRAM).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let lock = WriterLock::acquire(&home.host).unwrap();
        RepositoryRegistry::register(&home.host, &lock, &repo).unwrap();
        Self {
            home,
            repo,
            executable,
            lock,
        }
    }
    fn request(&self) -> Request {
        Request {
            repository: self.repo.clone(),
            profiles: vec![],
            tool: "demo".into(),
            executable: self.executable.clone(),
            search_dirs: vec![self.home.host.home.join("no-helper-programs")],
            tool_search_dirs: vec![self.home.host.home.join("bin")],
            bound_tools: BTreeSet::from(["demo".into(), "node".into()]),
        }
    }
    fn inspect(&self) -> inspection::Report {
        let r = self.request();
        let manifest = dort_core::Manifest::parse(MANIFEST).unwrap();
        inspection::Preview::npm(
            &manifest,
            binding(&self.home.host),
            self.home.host.home.clone(),
            r.search_dirs,
        )
        .unwrap()
        .approve()
        .inspect()
    }
    fn preview(&self) -> install::Preview {
        prepare(&self.home.host, self.request(), &self.inspect()).unwrap()
    }
    fn execute(&self) -> install::Report {
        install::execute(
            &self.home.host,
            &self.lock,
            self.preview().approve(),
            |_| {},
        )
        .unwrap()
    }
    fn mark(&self, name: &str) {
        fs::write(self.home.host.home.join(name), "fixture").unwrap();
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.home.host.home.join("calls")).unwrap_or_default()
    }
    fn db_path(&self) -> PathBuf {
        self.home.host.state_dir.join("state.db")
    }
    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.db_path()).unwrap()
    }
    fn attempts_empty(&self) -> bool {
        if !self.db_path().exists() {
            return true;
        }
        let db = self.db();
        let table: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'attempts')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        !table
            || db
                .query_row("SELECT count(*) FROM attempts", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
                == 0
    }
    fn intent(&self, id: &str) -> Vec<u8> {
        self.db()
            .query_row("SELECT intent FROM attempts WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap()
    }
    fn outcome(&self, id: &str) -> Vec<u8> {
        self.db()
            .query_row("SELECT outcome FROM attempts WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap()
    }
    fn closure(&self, id: &str, ordinal: i64) -> Vec<u8> {
        self.db()
            .query_row(
                "SELECT record FROM closures WHERE attempt_id = ?1 AND ordinal = ?2",
                rusqlite::params![id, ordinal],
                |row| row.get(0),
            )
            .unwrap()
    }
    fn set_intent(&self, id: &str, value: &[u8]) {
        self.db()
            .execute(
                "UPDATE attempts SET intent = ?1 WHERE id = ?2",
                rusqlite::params![value, id],
            )
            .unwrap();
    }
    fn set_outcome(&self, id: &str, value: Option<&[u8]>) {
        self.db()
            .execute(
                "UPDATE attempts SET outcome = ?1 WHERE id = ?2",
                rusqlite::params![value, id],
            )
            .unwrap();
    }
    fn damage(&self, id: &str) {
        self.db()
            .execute("UPDATE attempts SET damaged = 1 WHERE id = ?1", [id])
            .unwrap();
    }
    fn incomplete(&self) -> String {
        let p = self.preview();
        let result = install::execute(&self.home.host, &self.lock, p.approve(), |event| {
            if event == Event::IntentDurable {
                fs::write(&self.executable, "changed executable").unwrap();
            }
        });
        assert!(result.is_err());
        fs::write(&self.executable, PROGRAM).unwrap();
        let attempts = install::diagnose(&self.home.host).unwrap();
        assert!(attempts[0].unresolved);
        attempts[0].id.clone()
    }
    fn close(&self, id: &str) -> install::Attempt {
        let p = install::prepare_close(
            &self.home.host,
            install::CloseRequest {
                brew_prefix: None,
                id: id.into(),
                npm_binding: None,
                executable: None,
                search_dirs: vec![],
            },
        )
        .unwrap();
        install::close(&self.home.host, &self.lock, p.approve()).unwrap()
    }
}
#[test]
fn a_binary_appearing_after_durable_intent_is_reported_as_candidates() {
    let f = Fixture::new();
    let preview = f.preview();
    let result = install::execute(&f.home.host, &f.lock, preview.approve(), |event| {
        if event == Event::Installing {
            fs::write(f.home.host.home.join("bin/demo"), "unattributed candidate").unwrap();
        }
    })
    .unwrap();
    assert_eq!(f.calls(), "qqiq");
    assert!(f.home.host.home.join("installed").exists());
    let outcome = result.outcome.unwrap();
    assert_eq!(outcome.package, PackageState::ExactPresent);
    assert_eq!(outcome.binary, BinaryState::Candidates);
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 1);
    assert!(!attempts[0].unresolved);
}

#[test]
fn process_free_prepare_and_fixed_install_have_private_durable_metadata_only() {
    let f = Fixture::new();
    assert!(install::diagnose(&f.home.host).unwrap().is_empty());
    assert!(f.attempts_empty());
    assert!(!f.home.host.state_dir.join("tools-attempts").exists());
    let before = f.inspect();
    let p = prepare(&f.home.host, f.request(), &before).unwrap();
    assert_eq!(f.calls(), "q");
    assert!(f.attempts_empty());
    assert!(!f.home.host.state_dir.join("tools-attempts").exists());
    assert_eq!(p.review().timeout_seconds, 600);
    assert_eq!(p.review().arguments.last().unwrap(), "demo@1.2.3");
    let mut phases = vec![];
    let result = install::execute(&f.home.host, &f.lock, p.approve(), |event| {
        phases.push(event)
    })
    .unwrap();
    assert_eq!(f.calls(), "qqiq");
    assert_eq!(
        phases,
        [
            Event::FreshValidation,
            Event::FreshInspection,
            Event::IntentDurable,
            Event::Installing,
            Event::PostInspection,
            Event::OutcomeDurable
        ]
    );
    let outcome = result.outcome.unwrap();
    assert_eq!(outcome.process, ProcessOutcome::Success);
    assert_eq!(outcome.package, PackageState::ExactPresent);
    assert_eq!(outcome.binary, BinaryState::Missing);
    assert!(!result.readiness_verified && !result.no_op);
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert!(!attempts[0].unresolved && !attempts[0].explicitly_closed);
    assert!(journal::diagnose(&f.home.host).unwrap().is_empty());
    assert_eq!(
        fs::metadata(f.db_path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!f.home.host.state_dir.join("tools-attempts").exists());
    let id = result.attempt_id.as_ref().unwrap();
    for bytes in [f.intent(id), f.outcome(id)] {
        let text = String::from_utf8_lossy(&bytes);
        for private in [
            "PRIVATE_MANIFEST_BODY",
            "PRIVATE_PROVIDER_OUTPUT",
            "PRIVATE_PROVIDER_STDERR",
            "raw_stdout",
            "raw_stderr",
        ] {
            assert!(!text.contains(private));
        }
    }
}
#[test]
fn raw_payload_checksums_and_head_bound_closures_are_preserved() {
    let f = Fixture::new();
    let id = f.incomplete();
    let mut envelope: serde_json::Value = serde_json::from_slice(&f.intent(&id)).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
    assert_eq!(payload["schema"], 2);
    assert!(payload["scope"].get("npm").is_some() && payload["sources"].get("npm").is_some());
    let raw = format!(" \n{}\n ", serde_json::to_string(&payload).unwrap());
    use sha2::{Digest, Sha256};
    envelope["sha256"] = format!("{:x}", Sha256::digest(raw.as_bytes())).into();
    envelope["payload"] = raw.clone().into();
    let bytes = serde_json::to_vec(&envelope).unwrap();
    assert!(
        bytes.len() <= 64 * 1024,
        "fixture envelope: {} bytes",
        bytes.len()
    );
    f.set_intent(&id, &bytes);
    assert!(install::diagnose(&f.home.host).unwrap()[0].scope.is_some());
    assert!(f.close(&id).explicitly_closed);
    assert_eq!(f.intent(&id), bytes);
    // Same typed JSON, different raw payload, stale checksum: reject and invalidate closure.
    envelope["payload"] = format!("{raw}\n").into();
    f.set_intent(&id, &serde_json::to_vec(&envelope).unwrap());
    let a = install::diagnose(&f.home.host).unwrap();
    assert!(a[0].unresolved && a[0].scope.is_none());
}
#[test]
fn fresh_satisfaction_is_noop_and_fresh_conflict_or_unavailable_refuses() {
    for state in ["installed", "conflict", "unavailable"] {
        let f = Fixture::new();
        let p = f.preview();
        f.mark(state);
        let result = install::execute(&f.home.host, &f.lock, p.approve(), |_| {});
        if state == "installed" {
            let result = result.unwrap();
            assert!(result.no_op);
            assert_eq!(result.summary().status, install::Status::NoOp);
            assert_eq!(result.summary().binary, None);
            assert_eq!(
                serde_json::to_value(&result).unwrap()["summary"]["status"],
                "no_op"
            );
        } else {
            assert!(result.is_err());
        }
        assert_eq!(f.calls(), "qq");
        assert!(f.attempts_empty());
        assert!(!f.home.host.state_dir.join("tools-attempts").exists());
    }
}
#[test]
fn existing_unmanaged_command_does_not_block_install_and_is_reported_as_candidate() {
    let f = Fixture::new();
    let p = f.preview();
    fs::write(f.home.host.home.join("bin/demo"), "never execute").unwrap();
    let result = install::execute(&f.home.host, &f.lock, p.approve(), |_| {}).unwrap();
    assert_eq!(f.calls(), "qqiq");
    let outcome = result.outcome.unwrap();
    assert_eq!(outcome.package, PackageState::ExactPresent);
    assert_eq!(outcome.binary, BinaryState::Candidates);
    assert_eq!(
        fs::read_to_string(f.home.host.home.join("bin/demo")).unwrap(),
        "never execute"
    );
}
#[test]
fn stale_manifest_executable_registration_profile_and_wrong_lock_refuse_before_query() {
    for changed in ["manifest", "executable", "registration", "profiles", "lock"] {
        let f = Fixture::new();
        let p = f.preview();
        match changed {
            "manifest" => {
                fs::write(f.repo.join("dort.toml"), format!("{MANIFEST}\n# changed\n")).unwrap()
            }
            "executable" => fs::write(&f.executable, format!("{PROGRAM}\n# changed\n")).unwrap(),
            "registration" => fs::write(
                f.home.host.local_config_path(),
                "schema=1\n[repositories]\n",
            )
            .unwrap(),
            "profiles" => {
                let mut local = dort_core::local::LocalConfig::load(&f.home.host).unwrap();
                local.active_profiles = vec!["missing".into()];
                fs::write(
                    f.home.host.local_config_path(),
                    toml::to_string(&local).unwrap(),
                )
                .unwrap();
            }
            _ => (),
        }
        let other = support::TestHome::new();
        let wrong_lock = WriterLock::acquire(&other.host).unwrap();
        let lock = if changed == "lock" {
            &wrong_lock
        } else {
            &f.lock
        };
        assert!(install::execute(&f.home.host, lock, p.approve(), |_| {}).is_err());
        assert_eq!(f.calls(), "q");
    }
}
#[test]
fn failed_or_unverified_install_records_observed_partial_outcome_without_replay() {
    for state in ["fail", "unverified"] {
        let f = Fixture::new();
        f.mark(state);
        let r = f.execute();
        let o = r.outcome.unwrap();
        assert_eq!(
            o.process,
            if state == "fail" {
                ProcessOutcome::Failed
            } else {
                ProcessOutcome::Success
            }
        );
        assert_eq!(o.package, PackageState::Absent);
        assert!(r.possible_partial_effects && !r.readiness_verified);
        assert!(!install::diagnose(&f.home.host).unwrap()[0].unresolved);
        assert_eq!(f.calls(), "qqiq");
        let before = f.calls();
        let _ = f.preview();
        assert_eq!(f.calls(), format!("{before}q")); // Fresh inspection only, never an installer replay.
    }
}
#[test]
fn unresolved_attempt_is_informational_and_closure_is_guarded_and_fresh() {
    let f = Fixture::new();
    let id = f.incomplete();
    assert_eq!(f.calls(), "qq");
    assert!(journal::diagnose(&f.home.host).unwrap().is_empty());
    let p = f.preview();
    let out = install::execute(&f.home.host, &f.lock, p.approve(), |_| {}).unwrap();
    assert!(out.attempt_id.is_some());
    assert_eq!(f.calls(), "qqqqiq");
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(attempts.iter().any(|a| a.id == id && a.unresolved));
    // Tools attempt state does not silently block unrelated file writers.
    let mut declaration = dort_core::Manifest::parse(MANIFEST)
        .unwrap()
        .tools
        .remove(0);
    declaration.id = "other".into();
    declaration.binary = "other".into();
    let p =
        dort_core::tools::declaration::preview(&f.home.host, &f.repo, &[], declaration).unwrap();
    let a = dort_core::tools::declaration::Approval::from_preview(p).unwrap();
    dort_core::tools::declaration::execute(&f.home.host, &f.lock, a, |_| Ok(())).unwrap();
    let before = f.calls();
    let p = install::prepare_close(
        &f.home.host,
        install::CloseRequest {
            brew_prefix: None,
            id: id.clone(),
            npm_binding: None,
            executable: None,
            search_dirs: vec![],
        },
    )
    .unwrap();
    assert_eq!(f.calls(), before);
    assert!(p.review().original_scope_known);
    let a = install::close(&f.home.host, &f.lock, p.approve()).unwrap();
    assert!(a.explicitly_closed && !a.unresolved);
    assert_eq!(f.calls(), format!("{before}q"));
    assert!(
        install::prepare_close(
            &f.home.host,
            install::CloseRequest {
                brew_prefix: None,
                id: id.clone(),
                npm_binding: None,
                executable: None,
                search_dirs: vec![]
            }
        )
        .is_err()
    );
    // Later metadata damage invalidates closure. A new explicit fresh closure binds it,
    // without overwriting the damaged artifact or pretending the install succeeded.
    f.db()
        .execute(
            "UPDATE closures SET record = ?1 WHERE attempt_id = ?2 AND ordinal = 0",
            rusqlite::params![b"PRIVATE_BAD_CLOSURE".as_slice(), &id],
        )
        .unwrap();
    assert!(
        install::diagnose(&f.home.host)
            .unwrap()
            .iter()
            .any(|a| a.id == id && a.unresolved)
    );
    assert!(!f.close(&id).unresolved);
    assert_eq!(f.closure(&id, 0), b"PRIVATE_BAD_CLOSURE");
}

#[test]
fn damaged_intent_needs_explicit_scope_and_changed_head_or_failed_query_cannot_close() {
    let f = Fixture::new();
    let id = f.incomplete();
    f.set_intent(&id, b"PRIVATE_BAD_INTENT");
    assert!(install::diagnose(&f.home.host).unwrap()[0].scope.is_none());
    assert!(
        install::prepare_close(
            &f.home.host,
            install::CloseRequest {
                brew_prefix: None,
                id: id.clone(),
                npm_binding: None,
                executable: None,
                search_dirs: vec![]
            }
        )
        .is_err()
    );
    let request = install::CloseRequest {
        brew_prefix: None,
        id: id.clone(),
        npm_binding: Some(binding(&f.home.host)),
        executable: Some(f.executable.clone()),
        search_dirs: f.request().search_dirs,
    };
    let p = install::prepare_close(&f.home.host, request.clone()).unwrap();
    assert!(!p.review().original_scope_known);
    f.damage(&id);
    let before = f.calls();
    assert!(install::close(&f.home.host, &f.lock, p.approve()).is_err());
    assert_eq!(f.calls(), before);
    let p = install::prepare_close(&f.home.host, request.clone()).unwrap();
    f.mark("unavailable");
    assert!(install::close(&f.home.host, &f.lock, p.approve()).is_err());
    assert!(install::diagnose(&f.home.host).unwrap()[0].unresolved);
    fs::remove_file(f.home.host.home.join("unavailable")).unwrap();
    let p = install::prepare_close(&f.home.host, request).unwrap();
    assert!(
        !install::close(&f.home.host, &f.lock, p.approve())
            .unwrap()
            .unresolved
    );
}
#[test]
fn unsafe_provider_paths_and_unavailable_tool_directories_are_never_absence() {
    let f = Fixture::new();
    let report = f.inspect();
    let link = f.home.host.home.join("node-link");
    symlink(&f.executable, &link).unwrap();
    let mut request = f.request();
    request.executable = link;
    assert!(prepare(&f.home.host, request, &report).is_err());
    let mut request = f.request();
    request.tool_search_dirs = vec![f.home.host.home.join("missing-directory")];
    assert!(prepare(&f.home.host, request, &report).is_err());
    let mut request = f.request();
    request.bound_tools.clear();
    assert!(prepare(&f.home.host, request, &report).is_err());
    assert_eq!(f.calls(), "q");
}
#[test]
fn unenforceable_requests_mismatch_and_prerequisite_blocked_are_non_executable() {
    for replacement in ["version='latest'", "version='1'", "version='1.2'", ""] {
        let f = Fixture::new();
        fs::write(
            f.repo.join("dort.toml"),
            MANIFEST
                .replace("version='1.2.3'", replacement)
                .replace(",}", "}"),
        )
        .unwrap();
        assert!(prepare(&f.home.host, f.request(), &f.inspect()).is_err());
    }
    let f = Fixture::new();
    f.mark("conflict");
    assert!(prepare(&f.home.host, f.request(), &f.inspect()).is_err());
    fs::remove_file(f.home.host.home.join("conflict")).unwrap();
    let manifest = MANIFEST.replace("binary='demo'", "binary='demo'\nrequires=['dependency']");
    fs::write(f.repo.join("dort.toml"), format!("{manifest}\n[[tools]]\nid='dependency'\nbinary='dependency'\n[tools.install]\nprovider='brew'\npackage='dependency'\n")).unwrap();
    assert!(prepare(&f.home.host, f.request(), &f.inspect()).is_err());
}

#[test]
fn intent_guard_and_outcome_failure_never_claim_unpersisted_success() {
    let f = Fixture::new();
    let p = f.preview();
    let outside = f.home.host.home.join("outside");
    fs::create_dir(&outside).unwrap();
    let result = install::execute(&f.home.host, &f.lock, p.approve(), |event| {
        if event == Event::FreshInspection {
            fs::remove_file(f.db_path()).unwrap();
            symlink(&outside, f.db_path()).unwrap();
        }
    });
    assert!(result.is_err());
    assert_eq!(f.calls(), "qq");
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);

    let f = Fixture::new();
    let p = f.preview();
    let result = install::execute(&f.home.host, &f.lock, p.approve(), |event| {
        if event == Event::PostInspection {
            let id = install::diagnose(&f.home.host).unwrap().remove(0).id;
            f.damage(&id);
        }
    });
    let error = result.err().unwrap().to_string();
    assert!(error.contains("no durable outcome"));
    assert!(!error.contains("PRIVATE_PARTIAL_RECORD"));
    assert_eq!(f.calls(), "qqiq");
    let attempt = install::diagnose(&f.home.host).unwrap().remove(0);
    assert!(attempt.unresolved);
    assert!(!f.close(&attempt.id).unresolved);
}

#[test]
fn postinspection_never_runs_a_provider_whose_source_binding_changed() {
    let f = Fixture::new();
    let p = f.preview();
    let result = install::execute(&f.home.host, &f.lock, p.approve(), |event| {
        if event == Event::PostInspection {
            fs::write(
                &f.executable,
                r#"#!/bin/sh
printf BAD_REEXEC >> "$HOME/calls"
"#,
            )
            .unwrap();
        }
    })
    .unwrap();
    assert_eq!(f.calls(), "qqi");
    assert_eq!(result.outcome.unwrap().package, PackageState::Unavailable);
    assert!(result.possible_partial_effects);
}

#[test]
fn malformed_file_journals_block_installs_before_a_provider_query() {
    let f = Fixture::new();
    let p = f.preview();
    let repository_id = f.request().repository;
    let registered = dort_core::local::LocalConfig::load(&f.home.host).unwrap();
    let id = registered
        .repositories
        .iter()
        .find(|(_, r)| r.root == repository_id)
        .unwrap()
        .0;
    let parent = dort_core::local::repository_state_path(&f.home.host, id)
        .unwrap()
        .join("transactions");
    let path = parent.join("a".repeat(64));
    fs::create_dir_all(&path).unwrap();
    for directory in [
        path,
        parent.clone(),
        parent.parent().unwrap().to_path_buf(),
        f.home.host.state_dir.join("repositories"),
    ] {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(install::execute(&f.home.host, &f.lock, p.approve(), |_| {}).is_err());
    assert_eq!(f.calls(), "q");
    assert!(f.attempts_empty());
    assert!(!f.home.host.state_dir.join("tools-attempts").exists());
}

#[test]
fn install_crash_child() {
    let Some(base) = std::env::var_os("DORT_INSTALL_CRASH_ROOT") else {
        return;
    };
    let base = PathBuf::from(base);
    let platform = if cfg!(target_os = "macos") {
        dort_core::platform::Platform::Macos
    } else {
        dort_core::platform::Platform::Linux
    };
    let host = HostContext::new(
        base.join("home"),
        None,
        None,
        platform,
        dort_core::platform::Architecture::X86_64,
    )
    .unwrap();
    let request = Request {
        repository: base.join("repo"),
        profiles: vec![],
        tool: "demo".into(),
        executable: host.home.join("bin/node"),
        search_dirs: vec![host.home.join("no-helper-programs")],
        tool_search_dirs: vec![host.home.join("bin")],
        bound_tools: BTreeSet::from(["demo".into(), "node".into()]),
    };
    let lock = WriterLock::acquire(&host).unwrap();
    let report = inspection::Preview::npm(
        &dort_core::Manifest::parse(MANIFEST).unwrap(),
        binding(&host),
        host.home.clone(),
        request.search_dirs.clone(),
    )
    .unwrap()
    .approve()
    .inspect();
    let p = prepare(&host, request, &report).unwrap();
    let goal = std::env::var("DORT_INSTALL_CRASH_AT").unwrap();
    install::execute(&host, &lock, p.approve(), |event| {
        if format!("{event:?}") == goal {
            std::process::exit(88);
        }
    })
    .unwrap();
    panic!("crash boundary did not run");
}
#[test]
fn process_exit_leaves_explicit_attempts_and_never_replays_or_rolls_back() {
    for phase in [
        "IntentDurable",
        "Installing",
        "PostInspection",
        "OutcomeDurable",
    ] {
        let f = Fixture::new();
        let base = f.home.sandbox.path().canonicalize().unwrap();
        // Fixture registration is durable; release parent lock before isolated child.
        let host = f.home.host.clone();
        let repo = f.repo.clone();
        let executable = f.executable.clone();
        let home = f.home;
        drop(f.lock);
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "install_crash_child", "--test-threads=1"])
            .env_clear()
            .env("DORT_INSTALL_CRASH_ROOT", base)
            .env("DORT_INSTALL_CRASH_AT", phase)
            .env("DORT_TEST_PRIVATE_PARENT_SENTINEL", "PRIVATE_PARENT_VALUE")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(88), "{phase}");
        let a = install::diagnose(&host).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].unresolved, phase != "OutcomeDurable");
        let installed = host.home.join("installed").exists();
        assert_eq!(
            installed,
            matches!(phase, "PostInspection" | "OutcomeDurable")
        );
        let before = fs::read_to_string(host.home.join("calls")).unwrap();
        assert!(journal::diagnose(&host).unwrap().is_empty());
        assert_eq!(fs::read_to_string(host.home.join("calls")).unwrap(), before);
        assert_eq!(
            fs::read_to_string(repo.join("dort.toml")).unwrap(),
            MANIFEST
        );
        assert_eq!(fs::read_to_string(executable).unwrap(), PROGRAM);
        drop(home);
    }
}
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[test]
fn legacy_file_attempt_records_import_and_remain_visible() {
    let f = Fixture::new();
    let result = f.execute();
    let id = result.attempt_id.unwrap();
    let intent = f.intent(&id);
    let outcome = f.outcome(&id);
    fs::remove_file(f.db_path()).unwrap();
    let root = f.home.host.state_dir.join("tools-attempts");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = root.join(&id);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    for (name, bytes) in [("intent.json", &intent), ("outcome.json", &outcome)] {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].id, id);
    assert_eq!(attempts[0].summary().status, install::Status::ExactReported);
    assert!(!attempts[0].unresolved);
    assert_eq!(attempts[0].scope.as_ref().unwrap().tool, "demo");
    assert!(root.join(&id).is_dir());
    let other = "b".repeat(64);
    let extra = root.join(&other);
    fs::create_dir(&extra).unwrap();
    fs::set_permissions(&extra, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(install::diagnose(&f.home.host).unwrap().len(), 1);
}

#[test]
fn attempt_retention_prunes_expired_rows_and_closures_on_write() {
    let f = Fixture::new();
    let _ = f.execute();
    fs::remove_file(f.home.host.home.join("installed")).unwrap();
    let _ = f.execute();
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 2);
    let old_id = attempts[0].id.clone();
    let recent_id = attempts[1].id.clone();
    f.set_outcome(&old_id, None);
    assert!(f.close(&old_id).explicitly_closed);
    let old_started = now_millis() - 91 * 24 * 60 * 60 * 1000;
    f.db()
        .execute(
            "UPDATE attempts SET started_ms = ?1 WHERE id = ?2",
            rusqlite::params![old_started, &old_id],
        )
        .unwrap();
    let count =
        |sql: &str, id: &str| -> i64 { f.db().query_row(sql, [id], |row| row.get(0)).unwrap() };
    assert_eq!(
        count("SELECT count(*) FROM attempts WHERE id = ?1", &old_id),
        1
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM closures WHERE attempt_id = ?1",
            &old_id
        ),
        1
    );
    assert_eq!(install::diagnose(&f.home.host).unwrap().len(), 2);
    f.set_outcome(&recent_id, None);
    let closed = f.close(&recent_id);
    assert!(closed.explicitly_closed && !closed.unresolved);
    assert_eq!(
        count("SELECT count(*) FROM attempts WHERE id = ?1", &old_id),
        0
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM closures WHERE attempt_id = ?1",
            &old_id
        ),
        0
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM closures WHERE attempt_id = ?1",
            &recent_id
        ),
        1
    );
    let attempts = install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].id, recent_id);
}

#[test]
fn changed_record_head_is_reported_and_rejects_stale_closure() {
    let f = Fixture::new();
    let id = f.incomplete();
    let preview = install::prepare_close(
        &f.home.host,
        install::CloseRequest {
            brew_prefix: None,
            id: id.clone(),
            npm_binding: None,
            executable: None,
            search_dirs: vec![],
        },
    )
    .unwrap();
    let started: i64 = f
        .db()
        .query_row(
            "SELECT started_ms FROM attempts WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    f.db()
        .execute(
            "UPDATE attempts SET started_ms = ?1 WHERE id = ?2",
            rusqlite::params![started.saturating_sub(1), &id],
        )
        .unwrap();
    let attempt = install::diagnose(&f.home.host)
        .unwrap()
        .into_iter()
        .find(|attempt| attempt.id == id)
        .unwrap();
    assert_eq!(attempt.problem, Some(install::Problem::Changed));
    assert!(attempt.unresolved);
    assert!(install::close(&f.home.host, &f.lock, preview.approve()).is_err());
}

#[test]
fn corrupt_attempt_database_is_an_error_not_a_healthy_empty_inventory() {
    let f = Fixture::new();
    if let Some(parent) = f.db_path().parent() {
        fs::create_dir_all(parent).unwrap();
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(f.db_path(), "not a database").unwrap();
    fs::set_permissions(f.db_path(), fs::Permissions::from_mode(0o600)).unwrap();
    assert!(install::diagnose(&f.home.host).is_err());
    assert_eq!(fs::read(f.db_path()).unwrap(), b"not a database");
}
