mod support;

use dort_core::{
    Error,
    adoption::Boundary,
    context::HostContext,
    journal::{self, Phase},
    lifecycle,
    local::{LocalConfig, RepositoryRegistry, registry_edit},
    pins::CommitOid,
    planner::{self, Request},
    platform::{Architecture, Platform},
    recovery,
    state::WriterLock,
    sync::{self, FetchPreview, Incoming, Preview},
};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture {
    home: support::TestHome,
    repo: PathBuf,
    remote: PathBuf,
    git: PathBuf,
    repo_id: String,
}

impl Fixture {
    fn new() -> Option<Self> {
        let git = [
            "/usr/bin/git",
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())?;
        let home = support::TestHome::new();
        let repo = home.sandbox.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&repo).unwrap();
        let remote = home.repository("upstream");
        let mut fixture = Self {
            home,
            repo,
            remote,
            git,
            repo_id: String::new(),
        };
        fixture.run(&fixture.remote, &["init", "--initial-branch=main"]);
        fs::write(
            fixture.remote.join("dort.toml"),
            r#"schema = 1
[[files]]
id = "live"
source = "settings"
target = "~/.live"
mode = "link"
[[files]]
id = "pin"
source = "settings"
target = "~/.pin"
mode = "link"
"#,
        )
        .unwrap();
        fs::write(fixture.remote.join("settings"), "first\n").unwrap();
        fixture.commit();
        fixture.run(
            &fixture.repo,
            &["clone", "--no-local", fixture.remote.to_str().unwrap(), "."],
        );
        let host = &fixture.home.host;
        let lock = WriterLock::acquire(host).unwrap();
        fixture.repo_id = RepositoryRegistry::register(host, &lock, &fixture.repo).unwrap();
        let plan =
            planner::plan(planner::observe(host, &fixture.repo, &[], Request::Apply).unwrap());
        lifecycle::execute(
            host,
            &lock,
            lifecycle::Approval::from_plan(plan).unwrap(),
            |_| Ok(()),
        )
        .unwrap();
        Some(fixture)
    }
    fn run(&self, root: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new(&self.git)
            .current_dir(root)
            .env_clear()
            .env("HOME", &self.home.host.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
        assert!(
            output.status.success(),
            "Git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn head(&self, root: &Path) -> String {
        String::from_utf8(self.run(root, &["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .into()
    }
    fn commit(&self) {
        self.run(&self.remote, &["add", "--all"]);
        self.run(&self.remote, &["commit", "-m", "fixture"]);
    }
    fn target(&self, name: &str) -> PathBuf {
        self.home.host.home.join(format!(".{name}"))
    }
    fn pin(&self) -> Preview {
        Preview::pin(&self.home.host, &self.repo, &self.git, "pin").unwrap()
    }
    fn fetch(&self) -> FetchPreview {
        FetchPreview::prepare(&self.home.host, &self.repo, &self.git, None, None).unwrap()
    }
    fn unpin(&self) -> dort_core::Result<Preview> {
        Preview::switch_to_live(&self.home.host, &self.repo, "pin")
    }
    fn state(&self) -> PathBuf {
        dort_core::local::repository_state_path(&self.home.host, &self.repo_id).unwrap()
    }
    fn pin_record(&self) -> PathBuf {
        self.state().join("pins/active.json")
    }
    fn activate(&self, content: &str) -> CommitOid {
        self.change(content);
        let Incoming::Available { review } = self.fetch().approve().execute().unwrap() else {
            panic!("expected a fast-forward update");
        };
        review.approve().execute().unwrap().review.candidate
    }
    fn restore(&self, commit: &CommitOid) -> dort_core::Result<Preview> {
        Preview::restore_version(&self.home.host, &self.repo, commit.clone())
    }
    fn cleanup(&self) -> dort_core::Result<sync::CleanupPreview> {
        sync::CleanupPreview::prepare(&self.home.host, &self.repo)
    }
    fn retained(&self, commit: &CommitOid) -> PathBuf {
        self.state().join("pins/versions").join(commit.as_str())
    }
    fn inbox(&self, commit: &CommitOid) -> PathBuf {
        self.state().join("inbox").join(commit.as_str())
    }
    fn versions(&self) -> sync::Versions {
        sync::versions(&self.home.host, &self.repo, None).unwrap()
    }
    fn change(&self, content: &str) {
        fs::write(self.remote.join("settings"), content).unwrap();
        self.commit();
    }
}

#[test]
fn pin_survives_history_creating_fresh_state_after_review() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    fs::remove_dir_all(&host.state_dir).unwrap();
    let preview = f.pin();
    let recorder = dort_core::history::Recorder::start(
        host,
        dort_core::history::Action::Sync,
        Some(&f.repo),
        vec![],
    );
    let applied = preview.approve().execute().unwrap();
    recorder.finish(dort_core::history::Outcome::Succeeded);
    let target = fs::read_link(f.target("pin")).unwrap();
    assert!(target.starts_with(f.retained(&applied.review.candidate)));
    assert_eq!(fs::read(&target).unwrap(), b"first\n");
    assert!(host.state_dir.join("state.db").is_file());
}

#[test]
fn pin_marked_uses_one_commit_and_refuses_an_invalid_member_without_changes() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let preview = || Preview::pin_marked(host, &f.repo, &f.git, vec!["pin".into(), "live".into()]);
    let expected = f.repo.join("settings");
    let manifest = fs::read(f.repo.join("dort.toml")).unwrap();
    fs::remove_file(f.target("live")).unwrap();
    fs::write(f.target("live"), "independent local settings").unwrap();
    let error = preview().err().expect("one invalid mark blocks the set");
    assert!(error.to_string().contains("live"));
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), expected);
    assert!(!f.pin_record().exists());
    fs::remove_file(f.target("live")).unwrap();
    std::os::unix::fs::symlink(&expected, f.target("live")).unwrap();

    let plan = preview().unwrap();
    assert_eq!(plan.review().candidate.as_str(), f.head(&f.repo));
    assert_eq!(plan.review().pinned_links.len(), 2);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), expected);
    assert!(!f.pin_record().exists());
    let applied = plan.approve().execute().unwrap();
    for name in ["live", "pin"] {
        let link = fs::read_link(f.target(name)).unwrap();
        assert!(link.starts_with(f.retained(&applied.review.candidate)));
        assert_eq!(fs::read(f.target(name)).unwrap(), b"first\n");
    }
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), manifest);

    assert!(journal::diagnose(host).unwrap().iter().any(|operation| {
        Some(operation.transaction_id.as_str()) == applied.transaction_id.as_deref()
            && operation.phase == Some(Phase::Completed)
    }));
}

#[test]
fn interrupted_pin_marked_recovers_both_live_links() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let expected = f.repo.join("settings");
    let plan =
        Preview::pin_marked(host, &f.repo, &f.git, vec!["pin".into(), "live".into()]).unwrap();
    let stopped = plan.approve().execute_with_observer(|event| {
        if event.boundary == Boundary::Mutation {
            Err(Error::Invalid("interrupted".into()))
        } else {
            Ok(())
        }
    });
    assert!(stopped.is_err());
    let pending = journal::diagnose(host)
        .unwrap()
        .into_iter()
        .find(|row| row.blocks_writes())
        .unwrap();
    let undo = recovery::preview(host, &f.repo_id, &pending.transaction_id).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    recovery::execute(host, &lock, recovery::Approval::from_preview(undo).unwrap()).unwrap();
    for name in ["live", "pin"] {
        assert_eq!(fs::read_link(f.target(name)).unwrap(), expected);
    }
}

#[test]
fn exact_commit_changes_only_the_pin_and_fetch_never_touches_checkout_or_home() {
    let Some(f) = Fixture::new() else { return };
    let old_live = fs::read_link(f.target("pin")).unwrap();
    let preview = f.pin();
    assert!(!preview.review().pinned_links[0].contents_or_mode_change);
    drop(preview);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), old_live);
    f.pin().approve().execute().unwrap();
    let retained = fs::read_link(f.target("pin")).unwrap();
    assert_ne!(retained, old_live);
    assert_eq!(fs::read(&retained).unwrap(), b"first\n");
    let head = f.head(&f.repo);
    let refs = f.run(&f.repo, &["show-ref"]);
    let index = fs::read(f.repo.join(".git/index")).unwrap();
    f.change("second\n");
    let fetched = f.fetch().approve().execute().unwrap();
    let Incoming::Available { review } = fetched else {
        panic!("{}", fetched.human())
    };
    let candidate = review.review().candidate.clone();
    assert_eq!(review.review().live_links, vec![f.target("live")]);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), retained);
    assert_eq!(fs::read(f.target("live")).unwrap(), b"first\n");
    assert_eq!(f.head(&f.repo), head);
    assert_eq!(f.run(&f.repo, &["show-ref"]), refs);
    assert_eq!(fs::read(f.repo.join(".git/index")).unwrap(), index);
    fs::write(f.repo.join("settings"), "checkout edit\n").unwrap();
    assert_eq!(fs::read(f.target("live")).unwrap(), b"checkout edit\n");
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
    f.change("third\n");
    f.fetch().approve().execute().unwrap();
    review.approve().execute().unwrap();
    assert_eq!(fs::read(f.target("live")).unwrap(), b"checkout edit\n");
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"second\n");
    assert_eq!(fs::read(&retained).unwrap(), b"first\n");
    assert_eq!(
        sync::status(&f.home.host, &f.repo).unwrap()[0].active,
        candidate
    );
    assert_eq!(f.run(&f.repo, &["show-ref"]), refs);
    assert_eq!(fs::read(f.repo.join(".git/index")).unwrap(), index);
    let plan = planner::plan(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).unwrap());
    assert!(!plan.has_blockers());
    assert!(matches!(plan.files[1].outcome, planner::Outcome::NoOp));
}

#[test]
fn repeated_fetch_negotiates_with_previous_tip_and_keeps_independent_copies() {
    let Some(mut f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    for n in 0..8 {
        f.change(&format!("revision {n}\n"));
    }
    let legacy = f.inbox(&CommitOid::parse(&f.head(&f.remote)).unwrap());
    fs::create_dir_all(&legacy).unwrap();
    for path in [legacy.parent().unwrap(), &legacy] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    f.run(&legacy, &["init", "--bare", "--template="]);
    f.run(
        &legacy,
        &[
            "fetch",
            "--no-tags",
            "--no-auto-maintenance",
            "--no-write-fetch-head",
            f.remote.to_str().unwrap(),
            "+refs/heads/main:refs/dort/incoming",
        ],
    );
    let legacy_inode = fs::metadata(&legacy).unwrap().ino();
    let trace = f.repo.with_file_name("pack.trace");
    let packets = f.repo.with_file_name("packets.trace");
    let traced_git = f.repo.with_file_name("git-with-trace");
    let quote = |path: &Path| format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"));
    fs::write(
        &traced_git,
        format!(
            "#!/bin/sh\nfor arg do\n  if [ \"$arg\" = fetch ]; then\n    export GIT_TRACE_PACKFILE={} GIT_TRACE_PACKET={}\n    break\n  fi\ndone\nexec {} \"$@\"\n",
            quote(&trace),
            quote(&packets),
            quote(&f.git)
        ),
    )
    .unwrap();
    fs::set_permissions(&traced_git, fs::Permissions::from_mode(0o700)).unwrap();
    f.git = traced_git;
    let fetch = |branch| {
        for path in [&trace, &packets] {
            if path.exists() {
                fs::remove_file(path).unwrap();
            }
        }
        let result = FetchPreview::prepare(&f.home.host, &f.repo, &f.git, None, branch)
            .unwrap()
            .approve()
            .execute()
            .unwrap();
        let Incoming::Available { review } = result else {
            panic!("expected a fast-forward update: {}", result.human());
        };
        let sent = if trace.exists() {
            let pack = fs::read(&trace).unwrap();
            assert_eq!(&pack[..4], b"PACK");
            u32::from_be_bytes(pack[8..12].try_into().unwrap())
        } else {
            0
        };
        let packets = fs::read_to_string(&packets).unwrap();
        assert!(
            packets.contains("refs/heads/"),
            "fetch did not reach the remote"
        );
        (review.review().candidate.clone(), sent, packets)
    };

    let (previous, cold, _) = fetch(None);
    assert_eq!(previous.as_str(), f.head(&f.remote));
    assert!(cold > 3);
    let (unchanged, sent, _) = fetch(None);
    assert_eq!(unchanged, previous);
    assert_eq!(sent, 0, "unchanged fetch received an object pack");
    assert_eq!(fs::metadata(&legacy).unwrap().ino(), legacy_inode);

    f.change("new tip\n");
    let (next, warm, negotiation) = fetch(None);
    assert_eq!(next.as_str(), f.head(&f.remote));
    assert!(negotiation.contains(&format!("fetch> have {previous}")));
    assert!(
        warm > 0 && warm < cold,
        "changed fetch sent {warm} objects, cold sent {cold}"
    );
    f.run(&f.remote, &["branch", "other"]);
    let (other, other_cold, negotiation) = fetch(Some("other"));
    assert_eq!(other, next);
    assert!(
        other_cold > cold,
        "a different branch must not reuse the main branch seed"
    );
    assert!(!negotiation.contains("fetch> have "));
    eprintln!(
        "Objects sent: cold {cold}, unchanged {sent}, changed {warm}, same changed tip cold {other_cold}"
    );

    for (commit, contents) in [(&previous, "revision 7\n"), (&next, "new tip\n")] {
        let inbox = f.inbox(commit);
        assert!(!inbox.join("objects/info/alternates").exists());
        f.run(&inbox, &["fsck", "--full", "--no-reflogs"]);
        assert_eq!(
            f.run(&inbox, &["cat-file", "blob", "refs/dort/incoming:settings"]),
            contents.as_bytes()
        );
    }
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");

    let cleanup = f.cleanup().unwrap().approve().unwrap().execute().unwrap();
    assert!(cleanup.failure.is_none());
    assert!(!f.inbox(&next).exists());
    let (after_cleanup, sent, negotiation) = fetch(Some("other"));
    assert_eq!(after_cleanup, next);
    assert_eq!(sent, other_cold);
    assert!(!negotiation.contains("fetch> have "));
}

#[test]
fn restores_a_completed_version_offline_without_changing_membership_or_checkout() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let target = f.target("pin");
    let live = f.target("live");
    assert!(f.versions().previous.is_empty());
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let first_link = fs::read_link(&target).unwrap();
    Preview::pin(host, &f.repo, &f.git, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    assert!(f.versions().previous.is_empty());
    let second = f.activate("second\n");
    let third = f.activate("third\n");
    let third_link = fs::read_link(&target).unwrap();
    Preview::switch_to_live(host, &f.repo, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let checkout = f.repo.join("settings");
    fs::write(&checkout, "uncommitted checkout edit\n").unwrap();
    let manifest = f.repo.join("dort.toml");
    let content = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("# Later manifest edit\n{content}")).unwrap();
    let manifest_bytes = fs::read(&manifest).unwrap();
    let refs = f.run(&f.repo, &["show-ref"]);
    let index = fs::read(f.repo.join(".git/index")).unwrap();
    let head = f.head(&f.repo);
    fs::rename(f.repo.join(".git"), f.repo.join("git-away")).unwrap();
    fs::rename(f.state().join("inbox"), f.state().join("inbox-away")).unwrap();
    fs::rename(&f.remote, f.remote.with_extension("offline")).unwrap();

    let versions = f.versions();
    assert_eq!(versions.active.as_ref(), Some(&third));
    assert_eq!(
        versions
            .previous
            .iter()
            .map(|row| &row.commit)
            .collect::<Vec<_>>(),
        [&second, &first]
    );
    assert!(f.restore(&second).is_ok());
    let preview = f.restore(&first).unwrap();
    let review = preview.review();
    assert_eq!(review.action, sync::Action::RestoreVersion);
    assert_eq!(review.active.as_ref(), Some(&third));
    assert_eq!(review.candidate, first);
    assert_eq!(review.pinned_links.len(), 1);
    assert_eq!(review.pinned_links[0].target, target);
    assert_eq!(review.pinned_links[0].before.as_ref(), Some(&third_link));
    assert_eq!(review.pinned_links[0].after, first_link);
    drop(preview);
    assert_eq!(fs::read_link(&target).unwrap(), third_link);
    assert_eq!(fs::read(&target).unwrap(), b"third\n");
    let applied = f.restore(&first).unwrap().approve().execute().unwrap();
    assert!(
        recovery::preview(host, &f.repo_id, applied.transaction_id.as_deref().unwrap()).is_err()
    );
    assert_eq!(fs::read_link(&target).unwrap(), first_link);
    assert_eq!(fs::read(&target).unwrap(), b"first\n");
    assert_eq!(fs::read_link(&live).unwrap(), checkout);
    assert_eq!(fs::read(&live).unwrap(), b"uncommitted checkout edit\n");
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(sync::status(host, &f.repo).unwrap().len(), 1);
    assert_eq!(f.versions().active, Some(first));
    fs::rename(f.repo.join("git-away"), f.repo.join(".git")).unwrap();
    assert_eq!(f.head(&f.repo), head);
    assert_eq!(f.run(&f.repo, &["show-ref"]), refs);
    assert_eq!(fs::read(f.repo.join(".git/index")).unwrap(), index);
}

#[test]
fn cleanup_keeps_active_and_latest_usable_prior_and_removes_only_reviewed_copies() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let oldest = f.activate("second\n");
    let prior = f.activate("third\n");
    let active = f.activate("fourth\n");
    f.change("fetch only\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    let unused = &review.review().candidate;
    let pin = fs::read_link(f.target("pin")).unwrap();
    let record = fs::read(f.pin_record()).unwrap();
    let manifest = fs::read(f.repo.join("dort.toml")).unwrap();
    let index = fs::read(f.repo.join(".git/index")).unwrap();
    let refs = f.run(&f.repo, &["show-ref"]);
    let history = journal::diagnose(&f.home.host).unwrap().len();
    let staged = f.state().join("inbox/.fetch-test01");
    fs::create_dir(&staged).unwrap();
    fs::write(staged.join("keep"), "staged").unwrap();
    let preview = f.cleanup().unwrap();
    assert_eq!(
        preview.review().protected,
        [active.clone(), prior.clone()].into()
    );
    let kept = |path| {
        preview
            .review()
            .keep
            .iter()
            .any(|target| target.path == path)
    };
    for commit in [&active, &prior] {
        assert!(kept(f.retained(commit)));
        assert!(kept(f.inbox(commit)));
    }
    assert!(
        preview
            .review()
            .remove
            .iter()
            .any(|target| target.path == f.inbox(unused))
    );
    drop(preview);
    assert!(f.retained(&oldest).exists());
    assert!(f.inbox(&oldest).exists());
    assert!(f.inbox(unused).exists());
    let preview = f.cleanup().unwrap();
    let targets = preview.review().remove.clone();
    let result = preview.approve().unwrap().execute().unwrap();
    assert_eq!(result.removed, targets);
    assert!(result.failure.is_none());
    assert!(targets.iter().all(|target| !target.path.exists()));
    assert_eq!(fs::read(staged.join("keep")).unwrap(), b"staged");
    assert!(f.cleanup().unwrap().approve().is_none());
    assert_eq!(fs::read(f.pin_record()).unwrap(), record);
    assert_eq!(fs::read(f.repo.join("dort.toml")).unwrap(), manifest);
    assert_eq!(fs::read(f.repo.join(".git/index")).unwrap(), index);
    assert_eq!(f.run(&f.repo, &["show-ref"]), refs);
    assert_eq!(journal::diagnose(&f.home.host).unwrap().len(), history);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin);
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"fourth\n");
    assert_eq!(fs::read(f.target("live")).unwrap(), b"first\n");
    assert!(f.restore(&oldest).is_err());
    assert_eq!(f.versions().previous[0].commit, prior);
    f.restore(&prior).unwrap().approve().execute().unwrap();
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"third\n");
    assert!(matches!(
        f.fetch().approve().execute().unwrap(),
        Incoming::Available { .. }
    ));
    assert!(f.inbox(unused).exists());
}

#[test]
fn cleanup_runs_while_an_unresolved_tool_attempt_exists() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    f.activate("second\n");
    let prior = f.activate("third\n");
    let active = f.activate("fourth\n");
    f.change("fetch only\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    let unused = review.review().candidate.clone();
    let root = f.home.host.state_dir.join("tools-attempts");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let attempt = root.join("a".repeat(64));
    fs::create_dir(&attempt).unwrap();
    fs::set_permissions(&attempt, fs::Permissions::from_mode(0o700)).unwrap();
    let attempts = dort_core::tools::install::diagnose(&f.home.host).unwrap();
    assert_eq!(attempts.len(), 1);
    assert!(attempts[0].unresolved);
    let preview = f.cleanup().unwrap();
    assert!(
        preview
            .review()
            .keep
            .iter()
            .any(|t| t.path == f.retained(&prior))
    );
    assert!(
        preview
            .review()
            .keep
            .iter()
            .any(|t| t.path == f.retained(&active))
    );
    assert!(
        preview
            .review()
            .remove
            .iter()
            .any(|t| t.path == f.inbox(&unused))
    );
    let outcome = preview.approve().unwrap().execute().unwrap();
    assert!(outcome.failure.is_none());
    assert!(!outcome.removed.is_empty());
    assert!(!f.inbox(&unused).exists());
    assert_eq!(
        dort_core::tools::install::diagnose(&f.home.host)
            .unwrap()
            .iter()
            .filter(|a| a.unresolved)
            .count(),
        1
    );
}

#[test]
fn cleanup_refuses_redirected_swapped_or_stale_targets_and_recovery() {
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let second = f.activate("second\n");
    let third = f.activate("third\n");
    let oldest = f.retained(&first);
    let prior = f.retained(&second);
    let active = f.retained(&third);
    let away = f.state().join("retained-away");
    let approval = f.cleanup().unwrap().approve().unwrap();
    fs::rename(&oldest, &away).unwrap();
    std::os::unix::fs::symlink(&active, &oldest).unwrap();
    assert!(f.cleanup().is_err());
    assert!(approval.execute().is_err());
    assert!(active.exists());
    fs::remove_file(&oldest).unwrap();
    fs::rename(&prior, &oldest).unwrap();
    fs::rename(&away, &prior).unwrap();
    assert!(f.cleanup().is_err());
    fs::rename(&prior, &away).unwrap();
    fs::rename(&oldest, &prior).unwrap();
    fs::rename(&away, &oldest).unwrap();

    f.change("fetch only\n");
    let approval = f.cleanup().unwrap().approve().unwrap();
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    assert!(approval.execute().is_err());
    let unused = f.inbox(&review.review().candidate);
    let wrong = unused.with_file_name("a".repeat(40));
    fs::rename(&unused, &wrong).unwrap();
    assert!(f.cleanup().is_err());
    fs::rename(&wrong, &unused).unwrap();
    let approval = f.cleanup().unwrap().approve().unwrap();
    assert!(
        review
            .approve()
            .execute_with_observer(|_| Err(Error::Invalid("interrupted".into())))
            .is_err()
    );
    assert!(matches!(f.cleanup(), Err(Error::RecoveryRequired(_))));
    assert!(matches!(
        approval.execute(),
        Err(Error::RecoveryRequired(_))
    ));
    for path in [oldest, prior, active, unused] {
        assert!(path.exists());
    }
}

#[test]
fn cleanup_skips_a_newer_incompatible_version_when_choosing_what_to_keep() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let pin_live = || {
        Preview::pin(host, &f.repo, &f.git, "live")
            .unwrap()
            .approve()
            .execute()
            .unwrap()
    };
    pin_live();
    Preview::switch_to_live(host, &f.repo, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let second = f.activate("second\n");
    let third = f.activate("third\n");
    fs::write(f.repo.join("settings"), "third\n").unwrap();
    pin_live();
    let versions = f.versions();
    assert_eq!(versions.previous[0].commit, second);
    assert!(f.restore(&second).is_err());
    assert!(f.restore(&first).is_ok());
    let preview = f.cleanup().unwrap();
    assert_eq!(preview.review().protected, [first.clone(), third].into());
    assert_eq!(
        preview
            .review()
            .remove
            .iter()
            .map(|row| row.path.clone())
            .collect::<Vec<_>>(),
        [f.retained(&second), f.inbox(&second)]
    );
    assert!(
        preview
            .approve()
            .unwrap()
            .execute()
            .unwrap()
            .failure
            .is_none()
    );
    f.restore(&first).unwrap().approve().execute().unwrap();
    assert_eq!(fs::read(f.target("live")).unwrap(), b"first\n");
}

#[test]
fn cleanup_reports_partial_removal_and_a_fresh_review_can_retry() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let prior = f.activate("second\n");
    f.activate("third\n");
    f.change("fetch only\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    let unused = f.inbox(&review.review().candidate);
    let objects = unused.join("objects");
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = f.cleanup().unwrap().approve().unwrap().execute().unwrap();
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.target.path, unused);
    assert!(failure.removed_entries.contains(&unused.join("HEAD")));
    assert!(failure.removed_entries.iter().all(|path| !path.exists()));
    assert_eq!(outcome.removed[0].path, f.retained(&first));
    assert!(!f.retained(&first).exists());
    assert!(unused.join("refs/dort/incoming").exists());
    assert!(f.inbox(&prior).exists());
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o755)).unwrap();
    let retry = f.cleanup().unwrap().approve().unwrap().execute().unwrap();
    assert!(retry.failure.is_none());
    assert_eq!(retry.removed[0].path, unused);
    assert!(f.cleanup().unwrap().approve().is_none());
}

#[test]
fn cleanup_can_remove_a_stored_copy_after_recovery_rolls_back_activation() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let active = f.pin().approve().execute().unwrap().review.candidate;
    f.change("reverted\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    let rolled_back = review.review().candidate.clone();
    assert!(
        review
            .approve()
            .execute_with_observer(|event| {
                if event.sequence == 1 {
                    return Err(Error::Invalid("interrupted".into()));
                }
                Ok(())
            })
            .is_err()
    );
    assert!(f.retained(&rolled_back).exists());
    assert!(matches!(f.cleanup(), Err(Error::RecoveryRequired(_))));
    let operation = journal::diagnose(host)
        .unwrap()
        .into_iter()
        .find(|row| row.blocks_writes())
        .unwrap();
    let rollback = recovery::preview(host, &f.repo_id, &operation.transaction_id).unwrap();
    {
        let lock = WriterLock::acquire(host).unwrap();
        recovery::execute(
            host,
            &lock,
            recovery::Approval::from_preview(rollback).unwrap(),
        )
        .unwrap();
    }
    assert!(f.versions().previous.is_empty());
    let preview = f.cleanup().unwrap();
    assert_eq!(preview.review().protected, [active.clone()].into());
    assert!(
        preview
            .approve()
            .unwrap()
            .execute()
            .unwrap()
            .failure
            .is_none()
    );
    assert!(!f.retained(&rolled_back).exists());
    assert!(!f.inbox(&rolled_back).exists());
    assert!(f.retained(&active).exists());
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
}

#[test]
fn last_unpin_makes_old_versions_eligible_but_missing_pin_record_blocks_cleanup() {
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let second = f.activate("second\n");
    f.unpin().unwrap().approve().execute().unwrap();
    assert_eq!(
        fs::read_link(f.target("pin")).unwrap(),
        f.repo.join("settings")
    );
    let approval = f.cleanup().unwrap().approve().unwrap();
    let record = f.pin_record();
    let away = record.with_extension("away");
    fs::rename(&record, &away).unwrap();
    assert!(f.cleanup().is_err());
    assert!(approval.execute().is_err());
    assert!(f.retained(&first).exists() && f.retained(&second).exists());
    fs::rename(&away, &record).unwrap();
    let preview = f.cleanup().unwrap();
    assert!(preview.review().protected.is_empty());
    assert!(
        preview
            .approve()
            .unwrap()
            .execute()
            .unwrap()
            .failure
            .is_none()
    );
    assert!(!f.retained(&first).exists() && !f.retained(&second).exists());
    assert!(!f.inbox(&second).exists());
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
}

#[test]
fn old_version_without_all_current_bindings_is_unavailable() {
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap().review.candidate;
    f.activate("second\n");
    fs::write(f.repo.join("settings"), "second\n").unwrap();
    Preview::pin(&f.home.host, &f.repo, &f.git, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let before = fs::read(f.pin_record()).unwrap();
    let versions = f.versions();
    assert_eq!(versions.previous[0].commit, first);
    assert!(
        f.restore(&first)
            .err()
            .unwrap()
            .to_string()
            .contains("pinned file live")
    );
    assert_eq!(fs::read(f.pin_record()).unwrap(), before);
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"second\n");
    assert_eq!(fs::read(f.target("live")).unwrap(), b"second\n");
}

#[test]
fn refuses_stale_target_missing_or_changed_bytes_and_removed_history() {
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap();
    let old = fs::read_link(f.target("pin")).unwrap();
    f.activate("second\n");
    let target = f.target("pin");
    let current = fs::read_link(&target).unwrap();
    let record = fs::read(f.pin_record()).unwrap();
    let first_commit = &first.review.candidate;
    let preview = f.restore(first_commit).unwrap();
    fs::remove_file(&target).unwrap();
    fs::write(&target, "conflicting Home file\n").unwrap();
    assert!(preview.approve().execute().is_err());
    assert_eq!(fs::read(&target).unwrap(), b"conflicting Home file\n");
    assert_eq!(&f.versions().previous[0].commit, first_commit);
    assert!(f.restore(first_commit).is_err());
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&current, &target).unwrap();

    let preview = f.restore(first_commit).unwrap();
    let saved = old.with_extension("saved");
    fs::rename(&old, &saved).unwrap();
    assert!(preview.approve().execute().is_err());
    assert!(f.restore(first_commit).is_err());
    fs::write(&old, "wrong retained bytes\n").unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(f.restore(first_commit).is_err());
    fs::rename(&saved, &old).unwrap();

    let preview = f.restore(first_commit).unwrap();
    let tx = f
        .state()
        .join("transactions")
        .join(first.transaction_id.as_ref().unwrap());
    fs::rename(&tx, f.state().join("history-away")).unwrap();
    assert_eq!(&f.versions().previous[0].commit, first_commit);
    assert!(f.restore(first_commit).is_err());
    assert!(preview.approve().execute().is_err());
    assert_eq!(fs::read_link(&target).unwrap(), current);
    assert_eq!(fs::read(f.pin_record()).unwrap(), record);
}

#[test]
fn version_pages_import_existing_index_rows_and_list_each_commit_once() {
    let Some(f) = Fixture::new() else { return };
    let active = f.pin().approve().execute().unwrap().review.candidate;
    let mut db = rusqlite::Connection::open(f.home.host.state_dir.join("state.db")).unwrap();
    let tx = db.transaction().unwrap();
    tx.execute_batch(
        "DROP TRIGGER pin_version_added; DROP TRIGGER pin_version_changed; DROP TRIGGER pin_version_removed;
         DROP VIEW selectable_pins; DROP TABLE pin_versions; DROP INDEX pin_version_candidates;
         UPDATE state_components SET version = 4 WHERE component = 'recovery';",
    )
    .unwrap();
    let completed = r#"{"phase":"completed"}"#;
    let insert = "INSERT INTO operations (repository_id, transaction_id, state, diagnosis, updated, pin_commit)
                  VALUES (?1, ?2, 0, ?3, ?4, ?5)";
    for value in 1..=105 {
        tx.execute(
            insert,
            rusqlite::params![
                f.repo_id,
                format!("{value:064x}"),
                completed,
                value,
                format!("{value:040x}")
            ],
        )
        .unwrap();
    }
    let repeat_id = format!("{:064x}", 106);
    let repeat_commit = format!("{:040x}", 1);
    tx.execute(
        insert,
        rusqlite::params![f.repo_id, repeat_id, completed, 106, repeat_commit],
    )
    .unwrap();
    tx.commit().unwrap();

    let page = f.versions();
    assert_eq!(page.active, Some(active));
    assert_eq!(page.previous.len(), 100);
    assert_eq!(page.previous[0].commit.as_str(), repeat_commit);
    assert_eq!(page.previous[1].commit.as_str(), format!("{:040x}", 105));
    let older = sync::versions(&f.home.host, &f.repo, page.next.as_ref()).unwrap();
    assert_eq!(older.previous.len(), 5);
    assert_eq!(
        older.previous.last().unwrap().commit.as_str(),
        format!("{:040x}", 2)
    );
    assert!(older.next.is_none());

    db.execute(
        "UPDATE operations SET diagnosis = ?1 WHERE transaction_id = ?2",
        rusqlite::params![r#"{"phase":"rolled_back"}"#, repeat_id],
    )
    .unwrap();
    assert_eq!(
        f.versions().previous[0].commit.as_str(),
        format!("{:040x}", 105)
    );
}

#[test]
fn version_list_uses_the_index_and_restore_checks_the_selected_journal() {
    let Some(f) = Fixture::new() else { return };
    let first = f.pin().approve().execute().unwrap();
    f.activate("second\n");
    let expected = first.review.candidate;
    let previous = || f.versions().previous[0].commit.clone();
    assert_eq!(previous(), expected);
    assert_eq!(previous(), expected);
    support::reset_pin_cache(&f.home.host);
    assert_eq!(previous(), expected);
    let completed = f
        .state()
        .join("transactions")
        .join(first.transaction_id.unwrap())
        .join("completed");
    let original = fs::read(&completed).unwrap();
    let mut damaged = original.clone();
    damaged[0] = b'!';
    fs::write(&completed, damaged).unwrap();
    assert_eq!(previous(), expected);
    assert!(f.restore(&expected).is_err());
    assert!(f.cleanup().is_err());
    fs::write(completed, original).unwrap();
    let db = rusqlite::Connection::open(f.home.host.state_dir.join("state.db")).unwrap();
    db.execute("UPDATE records SET checksum = 'damaged cache'", [])
        .unwrap();
    assert_eq!(previous(), expected);
}

#[test]
fn interrupted_restore_returns_to_exact_before_state() {
    for stop in 0..=2 {
        let Some(f) = Fixture::new() else { return };
        let host = &f.home.host;
        let first = f.pin().approve().execute().unwrap().review.candidate;
        let old_link = fs::read_link(f.target("pin")).unwrap();
        let active = f.activate("second\n");
        let target = f.target("pin");
        let retained = fs::read_link(&target).unwrap();
        let inode = fs::symlink_metadata(&target).unwrap().ino();
        let record = fs::read(f.pin_record()).unwrap();
        let result = f
            .restore(&first)
            .unwrap()
            .approve()
            .execute_with_observer(|event| {
                if event.sequence == stop {
                    Err(Error::Invalid("interrupted".into()))
                } else {
                    Ok(())
                }
            });
        assert!(result.is_err());
        assert_eq!(
            fs::read_link(&target).unwrap(),
            if stop == 0 { &retained } else { &old_link }.as_path()
        );
        assert!(sync::versions(host, &f.repo, None).is_err());
        let pending = journal::diagnose(host)
            .unwrap()
            .into_iter()
            .find(|row| row.blocks_writes())
            .unwrap();
        fs::remove_file(&old_link).unwrap();
        let rollback = recovery::preview(host, &f.repo_id, &pending.transaction_id).unwrap();
        let lock = WriterLock::acquire(host).unwrap();
        recovery::execute(
            host,
            &lock,
            recovery::Approval::from_preview(rollback).unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read_link(&target).unwrap(), retained);
        assert_eq!(fs::symlink_metadata(&target).unwrap().ino(), inode);
        assert_eq!(fs::read(&target).unwrap(), b"second\n");
        assert_eq!(fs::read(f.pin_record()).unwrap(), record);
        let versions = f.versions();
        assert_eq!(versions.active, Some(active));
        for row in versions.previous {
            assert!(f.restore(&row.commit).is_err());
        }
    }
}

#[test]
fn conflicts_block_and_repair_only_recreates_a_missing_link() {
    let Some(f) = Fixture::new() else { return };
    let stale = f.pin().approve();
    fs::remove_file(f.target("pin")).unwrap();
    fs::write(f.target("pin"), "unrelated\n").unwrap();
    assert!(stale.execute().is_err());
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"unrelated\n");
    fs::remove_file(f.target("pin")).unwrap();
    std::os::unix::fs::symlink(f.repo.join("settings"), f.target("pin")).unwrap();
    f.pin().approve().execute().unwrap();
    f.change("second\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    fs::remove_file(f.target("pin")).unwrap();
    let plan = planner::plan(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).unwrap());
    assert!(plan.has_blockers());
    assert!(review.approve().execute().is_err());
    let repair = Preview::repair(&f.home.host, &f.repo, "pin").unwrap();
    fs::write(f.target("pin"), "another unrelated file\n").unwrap();
    assert!(repair.approve().execute().is_err());
    assert_eq!(
        fs::read(f.target("pin")).unwrap(),
        b"another unrelated file\n"
    );
    fs::remove_file(f.target("pin")).unwrap();
    Preview::repair(&f.home.host, &f.repo, "pin")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
}

#[test]
fn repair_preserves_changed_copy_and_restores_exact_commit_without_rewriting_home_link() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let checkout = f.repo.join("settings");
    fs::set_permissions(&checkout, fs::Permissions::from_mode(0o755)).unwrap();
    f.run(&f.repo, &["add", "settings"]);
    f.run(&f.repo, &["commit", "-m", "Make pin executable"]);
    let commit = f.head(&f.repo);
    f.pin().approve().execute().unwrap();
    let home = f.target("pin");
    let inode = fs::symlink_metadata(&home).unwrap().ino();
    let record_inode = fs::metadata(f.pin_record()).unwrap().ino();
    let retained = fs::read_link(&home).unwrap();
    fs::write(&checkout, b"new checkout commit\n").unwrap();
    f.run(&f.repo, &["add", "settings"]);
    f.run(&f.repo, &["commit", "-m", "Advance checkout"]);
    fs::write(&checkout, b"dirty checkout\n").unwrap();
    let repair = || Preview::repair_with_git(host, &f.repo, Some(&f.git), "pin");
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o700)).unwrap();
    let Err(Error::Invalid(reason)) = repair() else {
        panic!("accepted changed saved copy permissions")
    };
    assert!(reason.starts_with("The saved copy's permissions no longer match"));
    assert_eq!(fs::read(&retained).unwrap(), b"first\n");

    fs::write(&retained, b"local\n").unwrap();
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o500)).unwrap();
    let Err(Error::Invalid(reason)) = repair() else {
        panic!("accepted changed saved copy")
    };
    assert!(
        reason.starts_with("The saved copy has different contents from the pinned Git version.")
    );
    assert!(
        reason
            .lines()
            .nth(1)
            .unwrap()
            .contains("Move the saved copy")
    );
    assert!(reason.contains(retained.to_str().unwrap()));
    assert_eq!(fs::read(&retained).unwrap(), b"local\n");
    let aside = f.target("saved-changes");
    fs::rename(&retained, &aside).unwrap();
    let preview = repair().unwrap();
    let review = preview.review().human();
    assert!(review.contains("settings"));
    assert!(review.contains(retained.to_str().unwrap()));
    assert!(review.contains(&commit));
    assert!(!retained.exists());
    let applied = preview.approve().execute().unwrap();
    assert!(applied.transaction_id.is_none());
    assert_eq!(fs::read(&home).unwrap(), b"first\n");
    assert_eq!(fs::metadata(&retained).unwrap().mode() & 0o7777, 0o500);
    assert_eq!(fs::read_link(&home).unwrap(), retained);
    assert_eq!(fs::symlink_metadata(&home).unwrap().ino(), inode);
    assert_eq!(fs::metadata(f.pin_record()).unwrap().ino(), record_inode);
    assert_eq!(fs::read(&checkout).unwrap(), b"dirty checkout\n");
    assert_eq!(fs::read(&aside).unwrap(), b"local\n");
    assert!(sync::status(host, &f.repo).unwrap()[0].problem.is_none());
}

#[test]
fn repair_missing_copy_and_home_link_refuses_unexpected_entries_before_writing() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    f.pin().approve().execute().unwrap();
    let commit = f.activate("from inbox\n");
    let home = f.target("pin");
    let retained = fs::read_link(&home).unwrap();
    fs::remove_file(&home).unwrap();
    fs::remove_file(&retained).unwrap();
    let repair = || Preview::repair_with_git(host, &f.repo, Some(&f.git), "pin");

    let preview = repair().unwrap();
    fs::write(&home, b"unexpected Home file\n").unwrap();
    assert!(preview.approve().execute().is_err());
    let Err(Error::Invalid(reason)) = repair() else {
        panic!("accepted file in place of the pin link")
    };
    assert!(reason.starts_with("A file is in the place where Dort expects the link for this pin."));
    assert_eq!(fs::read(&home).unwrap(), b"unexpected Home file\n");
    assert!(!retained.exists());
    fs::remove_file(&home).unwrap();

    let preview = repair().unwrap();
    fs::write(&retained, b"unexpected saved copy\n").unwrap();
    assert!(preview.approve().execute().is_err());
    assert!(!home.exists());
    assert_eq!(fs::read(&retained).unwrap(), b"unexpected saved copy\n");
    fs::remove_file(&retained).unwrap();

    let applied = repair().unwrap().approve().execute().unwrap();
    assert_eq!(applied.review.candidate, commit);
    assert!(applied.transaction_id.is_some());
    assert_eq!(fs::read_link(&home).unwrap(), retained);
    assert_eq!(fs::read(&home).unwrap(), b"from inbox\n");
    assert_eq!(fs::read(f.repo.join("settings")).unwrap(), b"first\n");
}

#[test]
fn repair_when_exact_commit_is_unavailable_names_the_commit_and_saved_copy() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let first = f.pin().approve().execute().unwrap().review.candidate;
    let home = f.target("pin");
    let retained = fs::read_link(&home).unwrap();
    let aside = f.target("verified-backup");
    fs::rename(&retained, &aside).unwrap();
    let objects = f.repo.join(".git/objects");
    fs::rename(&objects, objects.with_extension("away")).unwrap();
    fs::create_dir(&objects).unwrap();
    let repair = || Preview::repair_with_git(host, &f.repo, Some(&f.git), "pin");

    let Err(Error::Invalid(reason)) = repair() else {
        panic!("accepted unavailable commit")
    };
    assert!(reason.contains(first.as_str()));
    assert!(reason.starts_with("The saved copy is missing."));
    assert!(reason.contains("Make that exact commit available on this machine"));
    assert!(reason.contains(retained.to_str().unwrap()));
    assert_eq!(fs::read_link(&home).unwrap(), retained);
    assert!(!retained.exists());

    fs::rename(&aside, &retained).unwrap();
    fs::remove_file(&home).unwrap();
    repair().unwrap().approve().execute().unwrap();
    assert_eq!(fs::read(&home).unwrap(), b"first\n");
}

#[test]
fn forget_reviews_every_pin_then_leaves_live_links_to_the_checkout() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    Preview::pin_marked(host, &f.repo, &f.git, vec!["live".into(), "pin".into()])
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let checkout = f.repo.join("settings");
    fs::write(&checkout, "checkout edits\n").unwrap();
    let live_before = fs::read_link(f.target("live")).unwrap();
    let pin_before = fs::read_link(f.target("pin")).unwrap();
    let preview =
        registry_edit::Preview::prepare(host, registry_edit::Change::Forget(f.repo.clone()))
            .unwrap();
    let review = preview.human();
    assert!(review.contains(".live") && review.contains(".pin"));
    assert!(review.contains("unregistered"));
    assert!(review.contains("content or executable permission changes"));
    assert_eq!(fs::read_link(f.target("live")).unwrap(), live_before);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin_before);
    assert!(
        LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.repo_id)
    );

    preview.approve().execute(host).unwrap();

    assert!(
        !LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.repo_id)
    );
    assert_eq!(fs::read_link(f.target("live")).unwrap(), checkout);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), checkout);
    assert_eq!(fs::read(f.target("live")).unwrap(), b"checkout edits\n");
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"checkout edits\n");
    assert!(LocalConfig::load(host).unwrap().active_repository.is_none());
    assert!(f.repo.join("dort.toml").is_file());
}

#[test]
fn forget_does_not_switch_a_pin_added_after_review() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    f.pin().approve().execute().unwrap();
    let preview =
        registry_edit::Preview::prepare(host, registry_edit::Change::Forget(f.repo.clone()))
            .unwrap();
    Preview::pin(host, &f.repo, &f.git, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let live_before = fs::read_link(f.target("live")).unwrap();
    let pin_before = fs::read_link(f.target("pin")).unwrap();

    assert!(preview.approve().execute(host).is_err());

    assert!(
        LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.repo_id)
    );
    assert_eq!(fs::read_link(f.target("live")).unwrap(), live_before);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin_before);
    assert_eq!(sync::status(host, &f.repo).unwrap().len(), 2);
}

#[test]
fn forget_keeps_a_pin_when_the_reviewed_checkout_changes() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    f.pin().approve().execute().unwrap();
    let before = fs::read_link(f.target("pin")).unwrap();
    let preview =
        registry_edit::Preview::prepare(host, registry_edit::Change::Forget(f.repo.clone()))
            .unwrap();
    fs::write(f.repo.join("settings"), "unreviewed edits\n").unwrap();

    let error = preview.approve().execute(host).unwrap_err();
    assert!(error.to_string().contains("\"pin\""));
    assert!(
        LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.repo_id)
    );
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), before);
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
}

#[test]
fn forget_stops_at_a_changed_home_entry_and_keeps_the_earlier_live_switch() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    Preview::pin_marked(host, &f.repo, &f.git, vec!["live".into(), "pin".into()])
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let preview =
        registry_edit::Preview::prepare(host, registry_edit::Change::Forget(f.repo.clone()))
            .unwrap();
    fs::remove_file(f.target("pin")).unwrap();
    fs::write(f.target("pin"), "user content\n").unwrap();

    let error = preview.approve().execute(host).unwrap_err();
    assert!(matches!(error, Error::Invalid(_)));
    assert!(error.to_string().contains("\"pin\""));
    assert!(
        LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.repo_id)
    );
    assert_eq!(
        fs::read_link(f.target("live")).unwrap(),
        f.repo.join("settings")
    );
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"user content\n");
    let remaining = sync::status(host, &f.repo).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "pin");

    let rows = journal::diagnose(host).unwrap();
    assert!(!rows.iter().any(|row| row.blocks_writes()));
    assert!(rows.iter().any(|row| {
        row.repository_id == f.repo_id
            && row.phase == Some(Phase::Completed)
            && recovery::details(host, &f.repo_id, &row.transaction_id)
                .unwrap()
                .summary
                .is_some_and(|summary| {
                    matches!(summary.operation, recovery::Operation::Pin { live: true })
                        && summary.targets.contains(&f.target("live"))
                })
    }));
}

#[test]
fn switch_last_pin_is_read_only_until_approved_and_next_pin_reads_current_head() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let target = f.target("pin");
    let manifest = f.repo.join("dort.toml");
    let checkout = f.repo.join("settings");
    let index = f.repo.join(".git/index");
    f.pin().approve().execute().unwrap();
    let retained = fs::read_link(&target).unwrap();
    let old = f.head(&f.repo);
    fs::write(&checkout, "new head\n").unwrap();
    f.run(&f.repo, &["add", "settings"]);
    f.run(&f.repo, &["commit", "-m", "advance checkout"]);
    let (manifest_bytes, index_bytes, record_bytes) = (
        fs::read(&manifest).unwrap(),
        fs::read(&index).unwrap(),
        fs::read(f.pin_record()).unwrap(),
    );
    let transactions = journal::diagnose(host).unwrap().len();
    let preview = f.unpin().unwrap();
    let review = preview.review();
    assert_eq!(review.action, sync::Action::SwitchToLive);
    let effect = &review.pinned_links[0];
    assert_eq!(effect.target, target);
    assert_eq!(effect.before.as_ref(), Some(&retained));
    assert_eq!(effect.after, checkout);
    assert!(effect.contents_or_mode_change);
    assert!(review.human().contains("Future checkout edits"));
    assert_eq!(fs::read_link(&target).unwrap(), retained);
    assert_eq!(fs::read(&target).unwrap(), b"first\n");
    assert_eq!(fs::read(&checkout).unwrap(), b"new head\n");
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(fs::read(f.pin_record()).unwrap(), record_bytes);
    assert_eq!(journal::diagnose(host).unwrap().len(), transactions);

    preview.approve().execute().unwrap();
    assert_eq!(fs::read_link(&target).unwrap(), checkout);
    assert_eq!(fs::read(&target).unwrap(), b"new head\n");
    assert_eq!(fs::read(&retained).unwrap(), b"first\n");
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(fs::read(&index).unwrap(), index_bytes);
    assert!(sync::status(host, &f.repo).unwrap().is_empty());
    let Err(error) = FetchPreview::prepare(host, &f.repo, &f.git, None, None) else {
        panic!("fetch is not available without pins")
    };
    assert!(error.to_string().contains("Pin a file"));
    let new = f.head(&f.repo);
    assert!(sync::incoming(host, &f.repo, &f.git, CommitOid::parse(&new).unwrap()).is_err());

    let active = f.pin_record();
    let saved = active.with_extension("saved");
    fs::rename(&active, &saved).unwrap();
    assert!(sync::status(host, &f.repo).is_err());
    assert!(planner::observe(host, &f.repo, &[], Request::Apply).is_err());
    fs::rename(&saved, &active).unwrap();

    let preview = f.pin();
    assert_eq!(preview.review().active, None);
    assert_ne!(preview.review().candidate.as_str(), old);
    assert_eq!(preview.review().candidate.as_str(), new);
    preview.approve().execute().unwrap();
    assert_ne!(fs::read_link(&target).unwrap(), checkout);
    assert_eq!(fs::read(&target).unwrap(), b"new head\n");
}

#[test]
fn switch_only_releases_one_pin_and_apply_uses_live_source() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let target = f.target("pin");
    let other = f.target("live");
    let checkout = f.repo.join("settings");
    f.pin().approve().execute().unwrap();
    Preview::pin(host, &f.repo, &f.git, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let retained = fs::read_link(&other).unwrap();
    let before = sync::status(host, &f.repo).unwrap();
    assert_eq!(before.len(), 2);
    f.unpin().unwrap().approve().execute().unwrap();
    let after = sync::status(host, &f.repo).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, "live");
    assert_eq!(after[0].active, before[0].active);
    fs::write(&checkout, "later edits\n").unwrap();
    let check_links = || {
        assert_eq!(fs::read_link(&target).unwrap(), checkout);
        assert_eq!(fs::read(&target).unwrap(), b"later edits\n");
        assert_eq!(fs::read_link(&other).unwrap(), retained);
        assert_eq!(fs::read(&other).unwrap(), b"first\n");
    };
    check_links();
    {
        let lock = WriterLock::acquire(host).unwrap();
        let plan = planner::plan(planner::observe(host, &f.repo, &[], Request::Apply).unwrap());
        lifecycle::execute(
            host,
            &lock,
            lifecycle::Approval::from_plan(plan).unwrap(),
            |_| Ok(()),
        )
        .unwrap();
        check_links();
        let plan = dort_core::batch::plan(
            dort_core::batch::observe(
                host,
                &f.repo,
                &[],
                dort_core::batch::Request::Apply(vec!["live".into(), "pin".into()]),
            )
            .unwrap(),
        );
        dort_core::batch::execute(
            host,
            &lock,
            dort_core::batch::Approval::from_plan(plan).unwrap(),
            |_| Ok(()),
        )
        .unwrap();
        check_links();
    }
    fs::remove_file(&target).unwrap();
    let run = dort_core::environment::Preview::prepare(host, &f.repo, &[], false, None)
        .unwrap()
        .approve()
        .unwrap()
        .execute(host, |_| Ok(()), |_| Ok(()), |_, _| {})
        .unwrap();
    assert!(run.complete(), "{}", run.human());
    check_links();
}

#[test]
fn marked_switch_to_live_releases_every_marked_pin_in_one_transaction() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let checkout = f.repo.join("settings");
    f.pin().approve().execute().unwrap();
    Preview::pin(host, &f.repo, &f.git, "live")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let pin_before = fs::read_link(f.target("pin")).unwrap();
    let live_before = fs::read_link(f.target("live")).unwrap();
    fs::write(&checkout, "checkout edits\n").unwrap();
    let preview =
        Preview::switch_to_live_marked(host, &f.repo, vec!["pin".into(), "live".into()]).unwrap();
    let review = preview.review();
    assert_eq!(review.action, sync::Action::SwitchToLive);
    assert_eq!(review.pinned_links.len(), 2);
    assert!(review.human().contains("Switch marked files to live"));
    for link in &review.pinned_links {
        assert_eq!(link.after, checkout);
        assert!(link.contents_or_mode_change);
    }
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin_before);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), live_before);
    assert!(
        preview
            .approve()
            .execute_with_observer(|event| {
                if event.boundary == Boundary::Mutation && event.sequence == 1 {
                    Err(Error::Invalid("interrupted".into()))
                } else {
                    Ok(())
                }
            })
            .is_err()
    );
    let pending = journal::diagnose(host)
        .unwrap()
        .into_iter()
        .find(journal::Diagnosis::blocks_writes)
        .unwrap();
    assert_eq!(pending.journal_schema, Some(9));
    let rollback = recovery::preview(host, &f.repo_id, &pending.transaction_id).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(rollback).unwrap(),
    )
    .unwrap();
    drop(lock);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin_before);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), live_before);
    assert_eq!(sync::status(host, &f.repo).unwrap().len(), 2);
    let preview =
        Preview::switch_to_live_marked(host, &f.repo, vec!["pin".into(), "live".into()]).unwrap();
    let applied = preview.approve().execute().unwrap();
    assert_eq!(applied.review.action, sync::Action::SwitchToLive);
    for name in ["live", "pin"] {
        assert_eq!(fs::read_link(f.target(name)).unwrap(), checkout);
        assert_eq!(fs::read(f.target(name)).unwrap(), b"checkout edits\n");
    }
    assert!(sync::status(host, &f.repo).unwrap().is_empty());
}

#[test]
fn marked_switch_requires_intact_marked_pins_and_a_bounded_set() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    f.pin().approve().execute().unwrap();
    assert!(Preview::switch_to_live_marked(host, &f.repo, vec![]).is_err());
    assert!(
        Preview::switch_to_live_marked(
            host,
            &f.repo,
            (0..=dort_core::batch::MAX_FILES)
                .map(|i| format!("marked-{i}"))
                .collect(),
        )
        .is_err()
    );
    assert!(
        Preview::switch_to_live_marked(host, &f.repo, vec!["pin".into(), "live".into()]).is_err()
    );
    let retained = fs::read_link(f.target("pin")).unwrap();
    fs::remove_file(f.target("pin")).unwrap();
    fs::write(f.target("pin"), "local edit\n").unwrap();
    assert!(Preview::switch_to_live_marked(host, &f.repo, vec!["pin".into()]).is_err());
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"local edit\n");
    assert_eq!(fs::read(&retained).unwrap(), b"first\n");
    assert_eq!(sync::status(host, &f.repo).unwrap()[0].id, "pin");
}

#[test]
fn switch_rechecks_source_and_home_and_refuses_unsafe_or_missing_entries() {
    let Some(f) = Fixture::new() else { return };
    let target = f.target("pin");
    let source = f.repo.join("settings");
    f.pin().approve().execute().unwrap();
    let retained = fs::read_link(&target).unwrap();
    let before_source_edit = f.unpin().unwrap().approve();
    fs::write(&source, "edited\n").unwrap();
    assert!(before_source_edit.execute().is_err());
    assert_eq!(fs::read_link(&target).unwrap(), retained);

    fs::remove_file(&source).unwrap();
    std::os::unix::fs::symlink(f.remote.join("settings"), &source).unwrap();
    assert!(f.unpin().is_err());
    fs::remove_file(&source).unwrap();
    fs::write(&source, "edited\n").unwrap();

    let before_target_edit = f.unpin().unwrap().approve();
    fs::remove_file(&target).unwrap();
    assert!(f.unpin().is_err());
    std::os::unix::fs::symlink(&source, &target).unwrap();
    assert!(before_target_edit.execute().is_err());
    assert!(f.unpin().is_err());
    assert_eq!(fs::read_link(&target).unwrap(), source);
    fs::remove_file(&target).unwrap();
    fs::write(&target, "unrelated\n").unwrap();
    assert!(f.unpin().is_err());
    assert_eq!(fs::read(&target).unwrap(), b"unrelated\n");
    assert_eq!(fs::read(retained).unwrap(), b"first\n");
}

#[test]
fn interrupted_switch_restores_exact_link_and_pin_record() {
    for stop in 0..=2 {
        let Some(f) = Fixture::new() else { return };
        let host = &f.home.host;
        let source = f.repo.join("settings");
        let target = f.target("pin");
        f.pin().approve().execute().unwrap();
        let retained = fs::read_link(&target).unwrap();
        let link_inode = fs::symlink_metadata(&target).unwrap().ino();
        let record = fs::read(f.pin_record()).unwrap();
        fs::write(&source, "checkout\n").unwrap();
        let result = f.unpin().unwrap().approve().execute_with_observer(|event| {
            if event.sequence == stop {
                return Err(Error::Invalid("interrupted".into()));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read_link(&target).unwrap(),
            if stop == 0 { &retained } else { &source }.as_path()
        );
        assert_eq!(fs::read(f.pin_record()).unwrap() == record, stop < 2);
        assert!(sync::status(host, &f.repo).is_err());
        let pending = journal::diagnose(host)
            .unwrap()
            .into_iter()
            .find(|item| item.blocks_writes())
            .unwrap();
        assert_eq!(pending.journal_schema, Some(9));
        fs::remove_file(&source).unwrap();
        let rollback = recovery::preview(host, &f.repo_id, &pending.transaction_id).unwrap();
        let lock = WriterLock::acquire(host).unwrap();
        recovery::execute(
            host,
            &lock,
            recovery::Approval::from_preview(rollback).unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read_link(&target).unwrap(), retained);
        assert_eq!(fs::symlink_metadata(&target).unwrap().ino(), link_inode);
        assert_eq!(fs::read(&target).unwrap(), b"first\n");
        assert_eq!(fs::read(f.pin_record()).unwrap(), record);
        assert_eq!(sync::status(host, &f.repo).unwrap()[0].id, "pin");
    }
}

#[test]
fn resolve_interrupted_pin_keeps_the_current_link_and_pin_record() {
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let target = f.target("pin");
    f.pin().approve().execute().unwrap();
    assert!(
        f.unpin()
            .unwrap()
            .approve()
            .execute_with_observer(|event| {
                if event.sequence == 1 {
                    Err(Error::Invalid("interrupted".into()))
                } else {
                    Ok(())
                }
            })
            .is_err()
    );
    assert!(sync::status(host, &f.repo).is_err());
    let pending = journal::diagnose_gate(host)
        .unwrap()
        .into_iter()
        .find(journal::Diagnosis::blocks_writes)
        .unwrap();
    assert_eq!(pending.journal_schema, Some(9));
    let id = pending.transaction_id;
    fs::remove_file(&target).unwrap();
    fs::write(&target, b"keep this local edit\n").unwrap();
    assert!(recovery::preview(host, &f.repo_id, &id).is_err());
    let record = fs::read(f.pin_record()).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    let archive = recovery::resolve_preview(host, &f.repo_id, &id)
        .unwrap()
        .approve(&id)
        .unwrap()
        .execute(host, &lock)
        .unwrap();
    assert!(archive.join("pin-intent.json").is_file());
    assert_eq!(fs::read(&target).unwrap(), b"keep this local edit\n");
    assert_eq!(fs::read(f.pin_record()).unwrap(), record);
    assert!(
        !journal::diagnose_gate(host)
            .unwrap()
            .iter()
            .any(journal::Diagnosis::blocks_writes)
    );
}

#[test]
fn a_stranded_pin_blocks_switch_and_editing_its_unbound_mapping() {
    use dort_core::manifest_edit::{Change, FileChange};
    let Some(f) = Fixture::new() else { return };
    let host = &f.home.host;
    let target = f.target("pin");
    f.pin().approve().execute().unwrap();
    let retained = fs::read_link(&target).unwrap();
    let path = f.repo.join("dort.toml");
    let original = fs::read_to_string(&path).unwrap();
    let moved = original.replace("~/.pin", "~/.stranded");
    fs::write(&path, &moved).unwrap();
    assert!(f.unpin().is_err());
    let original = dort_core::Manifest::parse(&original)
        .unwrap()
        .files
        .remove(1);
    let current = dort_core::Manifest::parse(&moved).unwrap().files.remove(1);
    let edit = Change::File(Box::new(FileChange {
        mapping: original,
        before: Some(current),
    }));
    assert!(dort_core::manifest_edit::Preview::prepare(host, &f.repo, &edit).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), moved);
    assert_eq!(fs::read_link(target).unwrap(), retained);
    assert!(!f.target("stranded").exists());
}

#[test]
fn pin_requires_the_reviewed_live_link() {
    let Some(f) = Fixture::new() else { return };
    let target = f.target("pin");
    let source = f.repo.join("settings");
    let alternate = Path::new("../repo/settings");
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(alternate, &target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"first\n");
    assert!(Preview::pin(&f.home.host, &f.repo, &f.git, "pin").is_err());
    assert_eq!(fs::read_link(&target).unwrap(), alternate);
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(source, &target).unwrap();
    f.pin().approve().execute().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"first\n");
}

#[test]
fn refuses_unreadable_history_missing_source_and_content_filters() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    assert!(matches!(
        f.fetch().approve().execute().unwrap(),
        Incoming::AlreadyCurrent { .. }
    ));
    fs::remove_file(f.remote.join("settings")).unwrap();
    f.commit();
    let report = f.fetch().approve().execute().unwrap();
    assert!(matches!(report, Incoming::NeedsAttention { .. }));
    assert!(report.human().contains("missing"));
    fs::write(f.remote.join(".gitattributes"), "settings filter=blocked\n").unwrap();
    f.change("third\n");
    let report = f.fetch().approve().execute().unwrap();
    assert!(report.human().contains("external content filter"));
    f.run(&f.remote, &["checkout", "--orphan", "other"]);
    fs::remove_file(f.remote.join(".gitattributes")).unwrap();
    f.change("unrelated commit\n");
    let report = FetchPreview::prepare(&f.home.host, &f.repo, &f.git, None, Some("other"))
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    assert!(
        report
            .human()
            .contains("does not contain the active commit")
    );
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
    f.run(
        &f.repo,
        &["config", "url.ext::unsafe.insteadOf", "https://"],
    );
    assert!(FetchPreview::prepare(&f.home.host, &f.repo, &f.git, None, None).is_err());
}

#[test]
fn pin_index_crash_child() {
    let Some(home) = std::env::var_os("DORT_TEST_PIN_CRASH_HOME") else {
        return;
    };
    let repository = PathBuf::from(std::env::var_os("DORT_TEST_PIN_CRASH_REPO").unwrap());
    let host = HostContext::new(
        home.into(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    Preview::switch_to_live(&host, &repository, "pin")
        .unwrap()
        .approve()
        .execute_with_observer(|event| {
            if event.boundary == Boundary::Mutation && event.sequence == 2 {
                use rustix::process::{Signal, getpid, kill_process};
                kill_process(getpid(), Signal::KILL).unwrap();
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn killed_pin_operation_requires_recovery_with_a_warm_index() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let host = &f.home.host;
    let before = fs::read_link(f.target("pin")).unwrap();
    let pinned = f.versions().active.unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "pin_index_crash_child"])
        .env("DORT_TEST_PIN_CRASH_HOME", &host.home)
        .env("DORT_TEST_PIN_CRASH_REPO", &f.repo)
        .output()
        .unwrap();
    assert_eq!(
        status.status.signal(),
        Some(rustix::process::Signal::KILL.as_raw())
    );
    assert!(sync::versions(host, &f.repo, None).is_err());
    let pending = journal::diagnose(host)
        .unwrap()
        .into_iter()
        .find(|row| row.blocks_writes())
        .unwrap();
    assert_eq!(pending.journal_schema, Some(9));
    let preview = recovery::preview(host, &f.repo_id, &pending.transaction_id).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(preview).unwrap(),
    )
    .unwrap();
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), before);
    assert_eq!(f.versions().active, Some(pinned));
}

#[test]
fn interruption_after_home_or_record_exchange_rolls_back_and_reserves_the_target() {
    for boundary in [1, 2] {
        let Some(f) = Fixture::new() else { return };
        let initial = f.pin().approve().execute().unwrap();
        let old = fs::read_link(f.target("pin")).unwrap();
        f.change("second\n");
        let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
            panic!()
        };
        let candidate = review.review().candidate.clone();
        let result = review.approve().execute_with_observer(|event| {
            if event.boundary == Boundary::Mutation && event.sequence == boundary {
                return Err(Error::Invalid("interrupted".into()));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(f.target("pin")).unwrap(), b"second\n");
        assert_eq!(fs::read(&old).unwrap(), b"first\n");
        let pending = journal::diagnose(&f.home.host)
            .unwrap()
            .into_iter()
            .find(|d| d.blocks_writes())
            .unwrap();
        assert_eq!(pending.journal_schema, Some(9));
        assert!(sync::status(&f.home.host, &f.repo).is_err());
        assert!(
            recovery::preview(
                &f.home.host,
                &f.repo_id,
                initial.transaction_id.as_deref().unwrap()
            )
            .is_err()
        );
        let intent_path = f
            .state()
            .join("transactions")
            .join(&pending.transaction_id)
            .join("pin-intent.json");
        let intent = fs::read(&intent_path).unwrap();
        let envelope: serde_json::Value = serde_json::from_slice(&intent).unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
        assert!(payload.get("transition").is_none());
        let preview = recovery::preview(&f.home.host, &f.repo_id, &pending.transaction_id).unwrap();
        let lock = WriterLock::acquire(&f.home.host).unwrap();
        recovery::execute(
            &f.home.host,
            &lock,
            recovery::Approval::from_preview(preview).unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read_link(f.target("pin")).unwrap(), old);
        assert_eq!(fs::read(intent_path).unwrap(), intent);
        assert!(
            journal::diagnose(&f.home.host)
                .unwrap()
                .into_iter()
                .any(|d| d.phase == Some(Phase::RolledBack))
        );
        let report = sync::incoming(
            &f.home.host,
            &f.repo,
            &f.git,
            CommitOid::parse(candidate.as_str()).unwrap(),
        )
        .unwrap();
        assert!(matches!(report, Incoming::Available { .. }));
        let older_apply = journal::diagnose(&f.home.host)
            .unwrap()
            .into_iter()
            .find(|d| d.journal_schema == Some(2))
            .unwrap();
        assert!(recovery::preview(&f.home.host, &f.repo_id, &older_apply.transaction_id).is_err());
    }
}

#[test]
fn mixed_apply_and_marked_apply_leave_the_pin_alone_and_remain_recoverable() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let host = &f.home.host;
    let pinned = fs::read_link(f.target("pin")).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    fs::remove_file(f.target("live")).unwrap();
    let plan = planner::plan(planner::observe(host, &f.repo, &[], Request::Apply).unwrap());
    let receipt = lifecycle::execute(
        host,
        &lock,
        lifecycle::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pinned);
    assert_eq!(
        fs::read_link(f.target("live")).unwrap(),
        f.repo.join("settings")
    );
    let rollback = recovery::preview(host, &f.repo_id, &receipt).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(rollback).unwrap(),
    )
    .unwrap();
    assert!(!f.target("live").exists());
    let plan = dort_core::batch::plan(
        dort_core::batch::observe(
            host,
            &f.repo,
            &[],
            dort_core::batch::Request::Apply(vec!["live".into(), "pin".into()]),
        )
        .unwrap(),
    );
    let receipt = dort_core::batch::execute(
        host,
        &lock,
        dort_core::batch::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pinned);
    assert_eq!(
        fs::read_link(f.target("live")).unwrap(),
        f.repo.join("settings")
    );
    let rollback = recovery::preview(host, &f.repo_id, &receipt).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(rollback).unwrap(),
    )
    .unwrap();
    assert!(!f.target("live").exists());
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pinned);
}

#[test]
fn planning_protects_pins_in_shared_state_without_walking_old_repositories() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let host = &f.home.host;
    let mut other = host.clone();
    other.config_dir = host.home.join("other-dort-config");
    let repositories = host.state_dir.join("repositories");
    for n in 0..4096 {
        fs::create_dir(repositories.join(format!("{n:064x}"))).unwrap();
    }
    let observe = |host| planner::observe(host, &f.repo, &[], Request::Apply);
    assert!(!planner::plan(observe(host).unwrap()).has_blockers());
    let other_snapshot = observe(&other).unwrap();
    assert!(
        other_snapshot
            .files
            .iter()
            .flat_map(|file| &file.blockers)
            .any(|reason| reason.contains("reserved by a pin"))
    );
    assert!(planner::plan(other_snapshot).has_blockers());
    fs::remove_file(f.pin_record()).unwrap();
    let Err(error) = observe(&other) else {
        panic!("Missing owner record did not block planning");
    };
    assert!(error.to_string().contains("active pin record is missing"));
}

#[test]
fn opening_the_previous_index_restores_shared_pin_protection() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let host = &f.home.host;
    let mut other = host.clone();
    other.config_dir = host.home.join("other-dort-config");
    support::reset_recovery_index(host);
    let apply = || planner::observe(&other, &f.repo, &[], Request::Apply).map(planner::plan);
    assert!(apply().unwrap().has_blockers());
    f.unpin().unwrap().approve().execute().unwrap();
    assert!(!apply().unwrap().has_blockers());
    fs::remove_file(f.pin_record()).unwrap();
    assert!(!apply().unwrap().has_blockers());
}

#[test]
fn apply_checks_active_pins_with_or_without_the_index() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let host = &f.home.host;
    let apply = || planner::observe(host, &f.repo, &[], Request::Apply).map(planner::plan);
    let index = host.state_dir.join("state.db");
    assert!(!apply().unwrap().has_blockers());
    assert!(index.is_file());
    assert!(!apply().unwrap().has_blockers());
    support::reset_recovery_index(host);
    assert!(!apply().unwrap().has_blockers());

    let path = f.pin_record();
    let mut bytes = fs::read(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    bytes[0] = b'!';
    fs::write(&path, bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let Err(error) = apply() else {
        panic!("Apply accepted a damaged pin record")
    };
    assert!(error.to_string().contains("Unreadable local pin record"));
    fs::remove_file(path).unwrap();
    let Err(error) = apply() else {
        panic!("Apply ignored a missing pin record")
    };
    assert!(error.to_string().contains("active pin record is missing"));
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
}

#[test]
fn deleted_local_pin_state_does_not_fall_back_to_live() {
    let Some(f) = Fixture::new() else { return };
    f.pin().approve().execute().unwrap();
    let retained = fs::read_link(f.target("pin")).unwrap();
    fs::remove_file(f.target("pin")).unwrap();
    assert!(dort_core::bootstrap::preview(&f.home.host, &f.target("pin"), &f.git).is_err());
    Preview::repair(&f.home.host, &f.repo, "pin")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    fs::remove_file(&retained).unwrap();
    let plan = planner::plan(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).unwrap());
    assert!(plan.has_blockers());
    assert!(!f.target("pin").exists());
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), retained);
    let pin_state = dort_core::local::repository_state_path(&f.home.host, &f.repo_id)
        .unwrap()
        .join("pins");
    fs::rename(&pin_state, pin_state.with_extension("lost")).unwrap();
    assert!(planner::observe(&f.home.host, &f.repo, &[], Request::Apply).is_err());
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), retained);
}

#[test]
fn rewind_divergence_and_conflicting_retained_bytes_never_replace_the_active_pin() {
    let Some(f) = Fixture::new() else { return };
    let first = f.head(&f.remote);
    f.pin().approve().execute().unwrap();
    f.change("second\n");
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    let destination = review.review().pinned_links[0].after.clone();
    fs::create_dir(destination.parent().unwrap()).unwrap();
    fs::set_permissions(
        destination.parent().unwrap(),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    fs::write(&destination, "different private bytes\n").unwrap();
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(review.approve().execute().is_err());
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"different private bytes\n"
    );
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"first\n");
    fs::remove_file(&destination).unwrap();
    let Incoming::Available { review } = f.fetch().approve().execute().unwrap() else {
        panic!()
    };
    review.approve().execute().unwrap();
    f.run(&f.remote, &["branch", "rewound", &first]);
    f.run(&f.remote, &["checkout", "-b", "divergent", &first]);
    f.change("divergent\n");
    for branch in ["rewound", "divergent"] {
        let incoming = FetchPreview::prepare(&f.home.host, &f.repo, &f.git, None, Some(branch))
            .unwrap()
            .approve()
            .execute()
            .unwrap();
        assert!(matches!(incoming, Incoming::NeedsAttention { .. }));
        assert_eq!(fs::read(f.target("pin")).unwrap(), b"second\n");
    }
}
