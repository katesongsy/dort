mod support;
use dort_core::{
    Error, adoption, journal, lifecycle,
    local::RepositoryRegistry,
    planner::{self, Request},
    recovery,
    state::WriterLock,
};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
};

#[test]
fn rollback_previews_are_readonly_tamper_checked_and_head_bound() {
    let t = support::TestHome::new();
    let root = t.repository("repo");
    fs::write(root.join("source"), "ordinary settings\n").unwrap();
    fs::write(
        root.join("dort.toml"),
        "schema=1\n[[files]]\nid='a'\nsource='source'\ntarget='~/.a'\nmode='link'\n",
    )
    .unwrap();
    fs::write(t.host.home.join(".a"), "original\n").unwrap();
    let original = fs::metadata(t.host.home.join(".a")).unwrap().ino();
    let lock = WriterLock::acquire(&t.host).unwrap();
    let id = RepositoryRegistry::register(&t.host, &lock, &root).unwrap();
    let plan = planner::plan(planner::observe(&t.host, &root, &[], Request::Apply).unwrap());
    let tid = lifecycle::execute(
        &t.host,
        &lock,
        lifecycle::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    let tx = t
        .host
        .state_dir
        .join("repositories")
        .join(&id)
        .join("transactions")
        .join(&tid);
    let count = fs::read_dir(&tx).unwrap().count();
    let mut p = recovery::preview(&t.host, &id, &tid).unwrap();
    assert!(!p.effects.is_empty());
    assert_eq!(p.journal_schema, 2);
    assert_eq!(count, fs::read_dir(&tx).unwrap().count());
    p.effects.clear();
    assert!(recovery::Approval::from_preview(p).is_err());
    let a =
        recovery::Approval::from_preview(recovery::preview(&t.host, &id, &tid).unwrap()).unwrap();
    // Change only the journal head by interrupting an otherwise safe rollback.
    let interrupted =
        recovery::Approval::from_preview(recovery::preview(&t.host, &id, &tid).unwrap()).unwrap();
    let mut events = 0;
    recovery::execute_with_observer(&t.host, &lock, interrupted, |_| {
        events += 1;
        Err(Error::Invalid("stop".into()))
    })
    .unwrap_err();
    assert_eq!(events, 1);
    assert!(recovery::execute(&t.host, &lock, a).is_err());
    let a =
        recovery::Approval::from_preview(recovery::preview(&t.host, &id, &tid).unwrap()).unwrap();
    recovery::execute(&t.host, &lock, a).unwrap();
    assert_eq!(
        original,
        fs::metadata(t.host.home.join(".a")).unwrap().ino()
    );
    assert!(
        recovery::preview(&t.host, &id, &tid)
            .unwrap()
            .effects
            .is_empty()
    );
}
#[test]
fn schema_one_preview_revalidates_source_edits_without_mutations() {
    let t = support::TestHome::new();
    let root = t.repository("repo");
    let dest = t.host.home.join(".a");
    fs::write(&dest, "ordinary settings\n").unwrap();
    let lock = WriterLock::acquire(&t.host).unwrap();
    let id = RepositoryRegistry::register(&t.host, &lock, &root).unwrap();
    let mapping = dort_core::model::ManagedFile {
        id: "a".into(),
        source: Some("source".into()),
        template: None,
        target: "~/.a".into(),
        mode: dort_core::model::FileMode::Link,
        profiles: vec!["base".into()],
        requires: vec![],
        overrides: Default::default(),
        inputs: Default::default(),
        syntax: None,
        host_inputs: None,
        local_inputs: None,
        permissions: None,
    };
    let plan =
        planner::plan(planner::observe(&t.host, &root, &[], Request::Adopt { mapping }).unwrap());
    let tid = adoption::execute(
        &t.host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap();
    let p = recovery::preview(&t.host, &id, &tid).unwrap();
    assert_eq!(p.journal_schema, 1);
    let a = recovery::Approval::from_preview(p).unwrap();
    fs::write(&dest, "edited via live link\n").unwrap();
    assert!(recovery::execute(&t.host, &lock, a).is_err());
    assert!(recovery::preview(&t.host, &id, &tid).is_err());
    assert_eq!(fs::read_to_string(&dest).unwrap(), "edited via live link\n");
}

fn apply_transaction(t: &support::TestHome) -> (PathBuf, String, String) {
    let root = t.repository("repo");
    fs::write(root.join("source"), "ordinary settings\n").unwrap();
    fs::write(
        root.join("dort.toml"),
        "schema=1\n[[files]]\nid='a'\nsource='source'\ntarget='~/.a'\nmode='link'\n",
    )
    .unwrap();
    fs::write(t.host.home.join(".a"), "original\n").unwrap();
    let lock = WriterLock::acquire(&t.host).unwrap();
    let id = RepositoryRegistry::register(&t.host, &lock, &root).unwrap();
    let plan = planner::plan(planner::observe(&t.host, &root, &[], Request::Apply).unwrap());
    let tid = lifecycle::execute(
        &t.host,
        &lock,
        lifecycle::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    let path = t
        .host
        .state_dir
        .join("repositories")
        .join(&id)
        .join("transactions")
        .join(&tid);
    (path, id, tid)
}

#[test]
fn indexed_completed_operation_needs_no_directory_listing() {
    let t = support::TestHome::new();
    let (tx, id, tid) = apply_transaction(&t);
    let index = t.host.state_dir.join("state.db");
    assert!(index.exists());
    support::reset_recovery_index(&t.host);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].phase, Some(journal::Phase::Completed));
    assert!(index.exists());

    fs::create_dir(tx.parent().unwrap().join("unindexed-operation")).unwrap();
    fs::write(tx.join("000000.json"), b"changed after verification").unwrap();
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].blocks_writes());
    assert!(
        journal::diagnose_transaction(&t.host, &id, &tid)
            .unwrap()
            .blocks_writes()
    );
    assert!(
        journal::diagnose(&t.host)
            .unwrap()
            .iter()
            .all(|row| row.blocks_writes())
    );
}

#[test]
fn interrupted_undo_reopens_the_indexed_operation_until_it_finishes() {
    let t = support::TestHome::new();
    let (_, repo, tx) = apply_transaction(&t);
    let lock = WriterLock::acquire(&t.host).unwrap();
    assert!(
        lifecycle::rollback(&t.host, &lock, &repo, &tx, |_| Err(Error::Invalid(
            "interrupt undo".into()
        )))
        .is_err()
    );
    drop(lock);

    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].transaction_id, tx);
    assert_eq!(rows[0].phase, Some(journal::Phase::RollingBack));
    assert!(rows[0].blocks_writes());

    let lock = WriterLock::acquire(&t.host).unwrap();
    lifecycle::rollback(&t.host, &lock, &repo, &tx, |_| Ok(())).unwrap();
    drop(lock);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows[0].phase, Some(journal::Phase::RolledBack));
    assert!(!rows[0].blocks_writes());
    assert_eq!(
        fs::read_to_string(t.host.home.join(".a")).unwrap(),
        "original\n"
    );
}

#[test]
fn gate_keeps_observed_non_terminal_or_damaged_transactions_blocking() {
    let t = support::TestHome::new();
    let root = t.repository("interrupted");
    fs::write(root.join("source"), "ordinary settings\n").unwrap();
    fs::write(
        root.join("dort.toml"),
        "schema=1\n[[files]]\nid='a'\nsource='source'\ntarget='~/.a'\nmode='link'\n",
    )
    .unwrap();
    fs::write(t.host.home.join(".a"), "original\n").unwrap();
    let lock = WriterLock::acquire(&t.host).unwrap();
    RepositoryRegistry::register(&t.host, &lock, &root).unwrap();
    let plan = planner::plan(planner::observe(&t.host, &root, &[], Request::Apply).unwrap());
    assert!(
        lifecycle::execute(
            &t.host,
            &lock,
            lifecycle::Approval::from_plan(plan).unwrap(),
            |_| Err(Error::Invalid("interrupt".into())),
        )
        .is_err()
    );
    for _ in 0..2 {
        let rows = journal::diagnose_gate(&t.host).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].phase.is_some_and(|phase| !phase.terminal()));
        assert!(rows[0].blocks_writes());
    }

    let damaged = support::TestHome::new();
    let (tx, _id, _tid) = apply_transaction(&damaged);
    fs::write(tx.join("000000.json"), b"damaged before verification").unwrap();
    support::reset_recovery_index(&damaged.host);
    for _ in 0..2 {
        let rows = journal::diagnose_gate(&damaged.host).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
    }
}

#[test]
fn resolve_refuses_a_changed_record_and_keeps_later_file_edits() {
    let t = support::TestHome::new();
    let (tx, repo, id) = apply_transaction(&t);
    let host = &t.host;
    assert!(recovery::resolve_preview(host, &repo, &id).is_err());
    let lock = WriterLock::acquire(host).unwrap();
    let preview = recovery::preview(host, &repo, &id).unwrap();
    assert!(
        recovery::execute_with_observer(
            host,
            &lock,
            recovery::Approval::from_preview(preview).unwrap(),
            |_| Err(Error::Invalid("interrupt undo".into())),
        )
        .is_err()
    );
    let home_file = host.home.join(".a");
    fs::remove_file(&home_file).unwrap();
    fs::write(&home_file, "later edit\n").unwrap();
    assert!(recovery::preview(host, &repo, &id).is_err());
    let approval = recovery::resolve_preview(host, &repo, &id)
        .unwrap()
        .approve(&id)
        .unwrap();
    let checkpoint = tx.join("000000.json");
    let saved = fs::read(&checkpoint).unwrap();
    let replacement = tx.join("replacement");
    fs::copy(&checkpoint, &replacement).unwrap();
    fs::rename(replacement, &checkpoint).unwrap();
    assert!(matches!(
        approval.execute(host, &lock),
        Err(Error::Invalid(_))
    ));
    assert!(checkpoint.exists());
    let report = recovery::resolve_preview(host, &repo, &id).unwrap();
    let archive = report.approve(&id).unwrap().execute(host, &lock).unwrap();
    assert_eq!(fs::read(archive.join("000000.json")).unwrap(), saved);
    assert_eq!(fs::read(&home_file).unwrap(), b"later edit\n");
    assert!(
        !journal::diagnose_gate(host)
            .unwrap()
            .iter()
            .any(journal::Diagnosis::blocks_writes)
    );
    assert!(
        !journal::indexed_diagnoses(host)
            .unwrap()
            .iter()
            .any(|row| row.transaction_id == id)
    );
}

#[test]
fn recent_recovery_bounds_known_blockers_without_forgetting_them() {
    let t = support::TestHome::new();
    let (tx, repository, _) = apply_transaction(&t);
    let transactions = tx.parent().unwrap();
    for number in 0..64 {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(transactions.join(format!("{number:064x}")))
            .unwrap();
    }
    support::reset_recovery_index(&t.host);
    let recent = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(recent.iter().filter(|row| row.blocks_writes()).count(), 25);
    assert_eq!(recent.iter().filter(|row| !row.blocks_writes()).count(), 1);
    assert_eq!(journal::operation_counts(&t.host).unwrap(), (65, 64));
    assert_eq!(journal::indexed_diagnoses(&t.host).unwrap().len(), 65);

    let first = &recent[0];
    assert_eq!(first.transaction_id, format!("{:064x}", 0));
    fs::remove_dir(transactions.join(&first.transaction_id)).unwrap();
    let lock = WriterLock::acquire(&t.host).unwrap();
    assert!(matches!(
        RepositoryRegistry::register(&t.host, &lock, &t.host.home),
        Err(Error::RecoveryRequired(blocker)) if blocker.transaction.problem == first.problem
    ));
    drop(lock);
    assert_eq!(journal::operation_counts(&t.host).unwrap(), (65, 64));
    assert_eq!(
        journal::diagnose_gate(&t.host).unwrap()[0].problem,
        first.problem
    );
    let current =
        journal::diagnose_transaction(&t.host, &repository, &first.transaction_id).unwrap();
    assert!(current.blocks_writes());
    assert_ne!(current.problem, first.problem);
    assert_eq!(journal::diagnose(&t.host).unwrap().len(), 64);
}

#[test]
fn manual_journal_restoration_does_not_clear_a_saved_blocker_on_read() {
    let t = support::TestHome::new();
    let (path, repository, tx) = apply_transaction(&t);
    let header = path.join("000000.json");
    let saved = fs::read(&header).unwrap();
    fs::write(&header, b"damaged checkpoint").unwrap();
    support::reset_recovery_index(&t.host);
    assert!(journal::diagnose_gate(&t.host).unwrap()[0].blocks_writes());
    fs::write(header, saved).unwrap();
    assert!(
        !journal::diagnose_transaction(&t.host, &repository, &tx)
            .unwrap()
            .blocks_writes()
    );
    let lock = WriterLock::acquire(&t.host).unwrap();
    assert!(matches!(
        RepositoryRegistry::register(&t.host, &lock, &t.host.home),
        Err(Error::RecoveryRequired(blocker)) if blocker.transaction.transaction_id == tx
    ));
    assert_eq!(journal::operation_counts(&t.host).unwrap(), (1, 1));
}

#[test]
fn lock_settles_a_terminal_journal_left_live_by_a_crash() {
    let t = support::TestHome::new();
    let (path, _, _) = apply_transaction(&t);
    let db = rusqlite::Connection::open(t.host.state_dir.join("state.db")).unwrap();
    db.execute("UPDATE operations SET state = 1, needs_check = 1", [])
        .unwrap();
    assert_eq!(journal::operation_counts(&t.host).unwrap(), (1, 1));
    let lock = WriterLock::acquire(&t.host).unwrap();
    assert_eq!(journal::operation_counts(&t.host).unwrap(), (1, 0));
    drop(lock);
    fs::write(path.join("000000.json"), b"damaged after settlement").unwrap();
    assert!(!journal::diagnose_gate(&t.host).unwrap()[0].blocks_writes());
    assert!(journal::diagnose(&t.host).unwrap()[0].blocks_writes());
}

#[test]
fn unreadable_index_blocks_writes_but_full_verification_still_works() {
    let t = support::TestHome::new();
    let (tx, _id, _tid) = apply_transaction(&t);
    let index = t.host.state_dir.join("state.db");
    fs::write(&index, b"not a database").unwrap();
    assert!(journal::diagnose_gate(&t.host).is_err());
    assert!(!journal::diagnose(&t.host).unwrap()[0].blocks_writes());
    fs::write(tx.join("000000.json"), b"damaged").unwrap();
    assert!(journal::diagnose(&t.host).unwrap()[0].blocks_writes());
}

#[test]
fn gate_does_not_create_state_or_index_without_transactions() {
    let t = support::TestHome::new();
    assert!(journal::diagnose_gate(&t.host).unwrap().is_empty());
    assert!(!t.host.state_dir.exists());
    let root = t.repository("repo");
    let lock = WriterLock::acquire(&t.host).unwrap();
    RepositoryRegistry::register(&t.host, &lock, &root).unwrap();
    assert!(journal::diagnose_gate(&t.host).unwrap().is_empty());
}
