mod support;

use dort_core::{
    Error,
    adoption::Boundary,
    batch,
    handoff::{self, Approval, Comparison, Request},
    journal::{self, Phase},
    local::{LocalConfig, RepositoryRegistry},
    recovery,
    state::WriterLock,
    sync,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture {
    home: support::TestHome,
    old: PathBuf,
    new: PathBuf,
    old_id: String,
    new_id: String,
}

impl Fixture {
    fn new() -> Self {
        let home = support::TestHome::new();
        let old = home.repository("previous");
        let new = home.repository("replacement");
        for (repo, contents) in [(&old, "original\n"), (&new, "incoming\n")] {
            let mut manifest = String::from("schema=1\n[profiles]\navailable=['dev']\n");
            for id in ["live", "pin", "keep", "inactive"] {
                fs::write(repo.join(id), contents).unwrap();
                manifest += &format!(
                    "\n[[files]]\nid='{id}'\nsource='{id}'\ntarget='~/.{id}'\nmode='link'\n"
                );
                if id == "inactive" {
                    manifest += "profiles=['dev']\n";
                }
            }
            fs::write(repo.join("dort.toml"), manifest).unwrap();
        }
        let lock = WriterLock::acquire(&home.host).unwrap();
        let old_id = RepositoryRegistry::register(&home.host, &lock, &old).unwrap();
        let new_id = RepositoryRegistry::register(&home.host, &lock, &new).unwrap();
        let snapshot = batch::observe(
            &home.host,
            &old,
            &["dev".into()],
            batch::Request::Apply(["live", "pin", "keep", "inactive"].map(String::from).into()),
        )
        .unwrap();
        batch::execute(
            &home.host,
            &lock,
            batch::Approval::from_plan(batch::plan(snapshot)).unwrap(),
            |_| Ok(()),
        )
        .unwrap();
        drop(lock);
        let f = Self {
            home,
            old,
            new,
            old_id,
            new_id,
        };
        f.git(&["init", "--initial-branch=main"]);
        f.git(&["add", "--all"]);
        f.git(&["commit", "-m", "fixture"]);
        sync::Preview::pin_marked(
            &f.home.host,
            &f.old,
            Path::new("/usr/bin/git"),
            vec!["pin".into(), "keep".into()],
        )
        .unwrap()
        .approve()
        .execute()
        .unwrap();
        f
    }
    fn git(&self, args: &[&str]) {
        let result = Command::new("/usr/bin/git")
            .current_dir(&self.old)
            .env_clear()
            .env("HOME", &self.home.host.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fn target(&self, id: &str) -> PathBuf {
        self.home.host.home.join(format!(".{id}"))
    }
    fn take(&self, ids: &[&str]) -> Request {
        Request::TakeOver {
            repository: self.new_id.clone(),
            profiles: vec![],
            ids: ids.iter().map(|id| (*id).into()).collect(),
        }
    }
    fn unmanage(&self) -> Request {
        Request::Unmanage {
            repository: self.old_id.clone(),
        }
    }
    fn approve(&self, request: Request) -> Approval {
        let preview = handoff::preview(&self.home.host, request).unwrap();
        assert!(
            preview.can_approve(),
            "{:?} {:?}",
            preview.blockers(),
            preview.rows()
        );
        Approval::from_preview(preview).unwrap()
    }
    fn rollback(&self, tx: &str, lock: &WriterLock) {
        let preview = recovery::preview(&self.home.host, &self.old_id, tx).unwrap();
        recovery::execute(
            &self.home.host,
            lock,
            recovery::Approval::from_preview(preview).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn unmanage_copies_active_pinned_bytes_and_inactive_links_and_can_undo_without_checkout() {
    let f = Fixture::new();
    let host = &f.home.host;
    let formerly_pinned = fs::read_link(f.target("pin")).unwrap();
    fs::write(f.old.join("pin"), "newer checkout\n").unwrap();
    fs::set_permissions(f.old.join("inactive"), fs::Permissions::from_mode(0o751)).unwrap();
    let old_manifest = fs::read(f.old.join("dort.toml")).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    let tx = handoff::execute(host, &lock, f.approve(f.unmanage())).unwrap();
    assert!(!f.target("pin").is_symlink());
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"original\n");
    assert_eq!(fs::metadata(f.target("pin")).unwrap().mode() & 0o777, 0o600);
    assert!(!f.target("inactive").is_symlink());
    assert_eq!(
        fs::metadata(f.target("inactive")).unwrap().mode() & 0o777,
        0o751
    );
    assert_eq!(fs::read(f.old.join("dort.toml")).unwrap(), old_manifest);
    assert_eq!(fs::read(f.old.join("pin")).unwrap(), b"newer checkout\n");
    assert!(
        LocalConfig::load(host)
            .unwrap()
            .repositories
            .contains_key(&f.old_id)
    );
    let protects_pins = || {
        let cleanup = sync::CleanupPreview::prepare(host, &f.old).unwrap();
        assert!(
            cleanup
                .review()
                .keep
                .iter()
                .any(|row| formerly_pinned.starts_with(&row.path))
        );
    };
    protects_pins();
    let db = rusqlite::Connection::open(host.state_dir.join("state.db")).unwrap();
    let changed = db.execute(
        "UPDATE records SET fingerprint = '[]', payload = 'null', checksum = ?1 WHERE transaction_id = ?2",
        [format!("{:x}", Sha256::digest(b"null")), tx.clone()],
    ).unwrap();
    assert_eq!(changed, 1);
    drop(db);
    protects_pins();
    fs::rename(&f.old, f.old.with_extension("unavailable")).unwrap();
    f.rollback(&tx, &lock);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), formerly_pinned);
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"original\n");
    assert_eq!(
        fs::read_link(f.target("inactive")).unwrap(),
        f.old.join("inactive")
    );
}

#[test]
fn takeover_uses_exact_prior_live_and_pin_evidence_with_missing_checkout() {
    let f = Fixture::new();
    let host = &f.home.host;
    let kept = fs::read_link(f.target("keep")).unwrap();
    let previous_pin = fs::read_link(f.target("pin")).unwrap();
    fs::rename(&f.old, f.old.with_extension("unavailable")).unwrap();
    let seek = f.take(&["live", "pin"]);
    let review = handoff::preview(host, seek.clone()).unwrap();
    assert_eq!(review.rows()[0].comparison, Some(Comparison::Unavailable));
    assert_eq!(review.rows()[1].comparison, Some(Comparison::Different));
    assert!(review.rows()[1].release.is_some());
    drop(review);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.old.join("live"));
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), previous_pin);
    let lock = WriterLock::acquire(host).unwrap();
    let tx = handoff::execute(host, &lock, f.approve(seek)).unwrap();
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.new.join("live"));
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), f.new.join("pin"));
    assert_eq!(fs::read_link(f.target("keep")).unwrap(), kept);
    f.rollback(&tx, &lock);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.old.join("live"));
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), previous_pin);
    assert_eq!(fs::read_link(f.target("keep")).unwrap(), kept);
}

#[test]
fn rejects_stale_approval_foreign_links_and_protected_targets() {
    let f = Fixture::new();
    let host = &f.home.host;
    let approval = f.approve(f.take(&["live", "pin"]));
    fs::write(f.new.join("pin"), "changed after review\n").unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    assert!(handoff::execute(host, &lock, approval).is_err());
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.old.join("live"));
    fs::remove_file(f.target("live")).unwrap();
    symlink(f.old.join("unmapped"), f.target("live")).unwrap();
    let review = handoff::preview(host, f.take(&["live"])).unwrap();
    assert!(
        review.rows()[0]
            .blocker
            .as_deref()
            .unwrap()
            .contains("No verified repository")
    );
    assert!(Approval::from_preview(review).is_err());
    let scope = f.home.repository("protection");
    RepositoryRegistry::register(host, &lock, &scope).unwrap();
    fs::write(
        scope.join("dort.toml"),
        "schema=1\n[[files]]\nid='private'\nmode='secret'\nsource='private'\ntarget='~/.pin'\n",
    )
    .unwrap();
    let review = handoff::preview(host, f.take(&["pin"])).unwrap();
    assert!(
        review.rows()[0]
            .blocker
            .as_deref()
            .unwrap()
            .contains("protected")
    );
    assert!(Approval::from_preview(review).is_err());
}

#[test]
fn unmanage_copies_ambiguous_ordinary_text_without_rejecting_it() {
    let f = Fixture::new();
    let host = &f.home.host;
    fs::write(f.old.join("live"), "api_key = ordinary docs\n").unwrap();
    let review = handoff::preview(host, f.unmanage()).unwrap();
    assert!(review.can_approve(), "{:?}", review.blockers());
    let lock = WriterLock::acquire(host).unwrap();
    handoff::execute(host, &lock, Approval::from_preview(review).unwrap()).unwrap();
    assert_eq!(
        fs::read(f.target("live")).unwrap(),
        b"api_key = ordinary docs\n"
    );
}

#[test]
fn unmanage_reports_and_copies_an_installed_link_removed_from_the_manifest() {
    let f = Fixture::new();
    let host = &f.home.host;
    fs::write(
        f.old.join("dort.toml"),
        "schema=1\n[profiles]\navailable=['dev']\n[[files]]\nid='live'\nsource='live'\ntarget='~/.live'\nmode='link'\n[[files]]\nid='pin'\nsource='pin'\ntarget='~/.pin'\nmode='link'\n[[files]]\nid='keep'\nsource='keep'\ntarget='~/.keep'\nmode='link'\n",
    )
    .unwrap();
    let review = handoff::preview(host, f.unmanage()).unwrap();
    assert!(
        review.can_approve(),
        "{:?} {:?}",
        review.blockers(),
        review.rows()
    );
    assert!(review.rows().iter().any(|row| row.id == "inactive"));
    let lock = WriterLock::acquire(host).unwrap();
    handoff::execute(host, &lock, Approval::from_preview(review).unwrap()).unwrap();
    assert!(f.target("inactive").is_file());
    assert_eq!(fs::read(f.target("inactive")).unwrap(), b"original\n");
}

#[test]
fn takeover_accepts_completed_switch_to_live_history_without_old_checkout() {
    let f = Fixture::new();
    let host = &f.home.host;
    sync::Preview::switch_to_live(host, &f.old, "pin")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    fs::rename(&f.old, f.old.with_extension("unavailable")).unwrap();
    let review = handoff::preview(host, f.take(&["pin"])).unwrap();
    assert!(
        review.can_approve(),
        "{:?} {:?}",
        review.blockers(),
        review.rows()
    );
    let lock = WriterLock::acquire(host).unwrap();
    handoff::execute(host, &lock, Approval::from_preview(review).unwrap()).unwrap();
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), f.new.join("pin"));
}

#[test]
fn completed_handoff_cannot_be_undone_while_a_newer_handoff_is_pending() {
    let f = Fixture::new();
    let host = &f.home.host;
    let third = f.home.repository("third");
    fs::write(third.join("live"), "third live\n").unwrap();
    fs::write(
        third.join("dort.toml"),
        "schema=1\n[profiles]\navailable=['dev']\n[[files]]\nid='live'\nsource='live'\ntarget='~/.live'\nmode='link'\n",
    )
    .unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    let third_id = RepositoryRegistry::register(host, &lock, &third).unwrap();
    let first = handoff::execute(host, &lock, f.approve(f.take(&["live"]))).unwrap();
    let second_request = Request::TakeOver {
        repository: third_id.clone(),
        profiles: vec![],
        ids: ["live".to_string()].into_iter().collect(),
    };
    let second = handoff::preview(host, second_request.clone()).unwrap();
    assert!(second.can_approve(), "{:?}", second.blockers());
    let mut interrupted = String::new();
    let result = handoff::execute_with_observer(
        host,
        &lock,
        Approval::from_preview(second).unwrap(),
        |event| {
            interrupted.clone_from(&event.transaction_id);
            if event.boundary == Boundary::Mutation && event.sequence == 0 {
                Err(Error::Invalid("interrupt after moving live".into()))
            } else {
                Ok(())
            }
        },
    );
    assert!(result.is_err());
    drop(lock);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), third.join("live"));
    let transactions = host
        .state_dir
        .join("repositories")
        .join("0".repeat(64))
        .join("transactions");
    for n in 0..30 {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(transactions.join(format!("{n:064x}")))
            .unwrap();
    }
    support::reset_recovery_index(host);
    let mut rows = journal::diagnose_gate(host).unwrap();
    assert!(rows.iter().all(|row| row.transaction_id != interrupted));
    assert!(recovery::preview(host, &f.old_id, &first).is_err());
    recovery::check_actions(host, &mut rows);
    let earlier = rows.iter().find(|row| row.transaction_id == first).unwrap();
    assert!(matches!(
        earlier.actions.undo,
        recovery::Eligibility::Unavailable(_)
    ));
    let pending = recovery::preview(host, &f.new_id, &interrupted).unwrap();
    let lock = WriterLock::acquire(host).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(pending).unwrap(),
    )
    .unwrap();
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.new.join("live"));
    assert!(recovery::preview(host, &f.old_id, &first).is_ok());
}

#[test]
fn partial_handoff_undo_ignores_changes_to_unplaced_targets() {
    let f = Fixture::new();
    let host = &f.home.host;
    let lock = WriterLock::acquire(host).unwrap();
    let mut interrupted = String::new();
    let result =
        handoff::execute_with_observer(host, &lock, f.approve(f.take(&["live", "pin"])), |event| {
            interrupted.clone_from(&event.transaction_id);
            if event.boundary == Boundary::Mutation && event.sequence == 0 {
                Err(Error::Invalid("interrupt after moving live".into()))
            } else {
                Ok(())
            }
        });
    assert!(result.is_err());
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.new.join("live"));
    fs::remove_file(f.target("pin")).unwrap();
    fs::write(f.target("pin"), "later local file\n").unwrap();
    let pending = recovery::preview(host, &f.old_id, &interrupted).unwrap();
    recovery::execute(
        host,
        &lock,
        recovery::Approval::from_preview(pending).unwrap(),
    )
    .unwrap();
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.old.join("live"));
    assert_eq!(fs::read(f.target("pin")).unwrap(), b"later local file\n");
}

#[test]
fn resolve_unblocks_an_interrupted_handoff_without_replaying_it() {
    let f = Fixture::new();
    let host = &f.home.host;
    let lock = WriterLock::acquire(host).unwrap();
    let mut interrupted = String::new();
    assert!(
        handoff::execute_with_observer(host, &lock, f.approve(f.take(&["live", "pin"])), |event| {
            interrupted.clone_from(&event.transaction_id);
            if event.boundary == Boundary::Mutation && event.sequence == 0 {
                Err(Error::Invalid("interrupt after moving live".into()))
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    let base = host.state_dir.join("repositories").join(&f.old_id);
    let other = "b".repeat(64);
    let damaged = base.join("transactions").join(&other);
    fs::DirBuilder::new().mode(0o700).create(&damaged).unwrap();
    let checkpoint = damaged.join("000000.json");
    fs::write(&checkpoint, b"damaged").unwrap();
    fs::set_permissions(checkpoint, fs::Permissions::from_mode(0o600)).unwrap();
    let other_row = recovery::details(host, &f.old_id, &other).unwrap();
    assert!(other_row.actions.resolve.available());
    let archive = recovery::resolve_preview(host, &f.old_id, &other)
        .unwrap()
        .approve(&other)
        .unwrap()
        .execute(host, &lock)
        .unwrap();
    assert!(archive.join("000000.json").is_file());
    assert!(
        journal::diagnose_gate(host)
            .unwrap()
            .iter()
            .any(|row| row.transaction_id == interrupted && row.blocks_writes())
    );
    let target = f.target("live");
    assert_eq!(fs::read_link(&target).unwrap(), f.new.join("live"));
    fs::remove_file(&target).unwrap();
    fs::write(&target, b"local edit\n").unwrap();
    let pin = fs::read_link(f.target("pin")).unwrap();
    assert!(recovery::preview(host, &f.old_id, &interrupted).is_err());
    let archive = recovery::resolve_preview(host, &f.old_id, &interrupted)
        .unwrap()
        .approve(&interrupted)
        .unwrap()
        .execute(host, &lock)
        .unwrap();
    assert!(archive.join("handoff-intent.json").is_file());
    assert_eq!(fs::read(&target).unwrap(), b"local edit\n");
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), pin);
    assert!(
        !journal::diagnose_gate(host)
            .unwrap()
            .iter()
            .any(journal::Diagnosis::blocks_writes)
    );
    drop(lock);
    assert!(!matches!(
        handoff::preview(host, f.unmanage()),
        Err(Error::RecoveryRequired(_))
    ));
}

#[test]
fn interruption_blocks_writes_and_undo_resumes_without_overwriting_later_changes() {
    let f = Fixture::new();
    let host = &f.home.host;
    let lock = WriterLock::acquire(host).unwrap();
    let old_pin = fs::read_link(f.target("pin")).unwrap();
    let approval = f.approve(f.take(&["live", "pin"]));
    let mut tx = String::new();
    let result = handoff::execute_with_observer(host, &lock, approval, |event| {
        tx.clone_from(&event.transaction_id);
        if event.boundary == Boundary::Mutation && event.sequence == 2 {
            Err(Error::Invalid("interrupt after releasing pins".into()))
        } else {
            Ok(())
        }
    });
    assert!(result.is_err());
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), f.new.join("pin"));
    assert!(matches!(
        handoff::preview(host, f.unmanage()),
        Err(Error::RecoveryRequired(_))
    ));
    let review = recovery::preview(host, &f.old_id, &tx).unwrap();
    let failure = recovery::execute_with_observer(
        host,
        &lock,
        recovery::Approval::from_preview(review).unwrap(),
        |_| Err(Error::Invalid("interrupt rollback".into())),
    );
    assert!(failure.is_err());
    assert!(
        journal::diagnose(host)
            .unwrap()
            .iter()
            .any(|row| row.transaction_id == tx && row.phase == Some(Phase::RollingBack))
    );
    f.rollback(&tx, &lock);
    assert_eq!(fs::read_link(f.target("pin")).unwrap(), old_pin);
    assert_eq!(fs::read_link(f.target("live")).unwrap(), f.old.join("live"));
    let tx = handoff::execute(host, &lock, f.approve(f.unmanage())).unwrap();
    fs::write(f.target("live"), "later edit\n").unwrap();
    assert!(recovery::preview(host, &f.old_id, &tx).is_err());
    assert_eq!(fs::read(f.target("live")).unwrap(), b"later edit\n");
}
