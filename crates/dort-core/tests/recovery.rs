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
    os::unix::fs::{MetadataExt, PermissionsExt},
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

fn set_directory_mtime(path: &std::path::Path, seconds: u64) {
    let directory = fs::File::open(path).unwrap();
    directory
        .set_times(
            fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)),
        )
        .unwrap();
}

#[test]
fn gate_caches_terminal_transactions_and_full_scan_catches_later_tampering() {
    let t = support::TestHome::new();
    let (tx, _id, _tid) = apply_transaction(&t);
    let index = t.host.state_dir.join("recovery-index.sqlite3");
    assert!(!index.exists());
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].phase, Some(journal::Phase::Completed));
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
    assert!(index.exists());
    fs::remove_file(&index).unwrap();
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
    assert!(index.exists());
    let dir_mtime = fs::metadata(&tx).unwrap().modified().unwrap();
    fs::write(tx.join("000000.json"), b"changed after verification").unwrap();
    assert_eq!(fs::metadata(&tx).unwrap().modified().unwrap(), dir_mtime);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows[0].phase, Some(journal::Phase::Completed));
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
    let full = journal::diagnose(&t.host).unwrap();
    assert!(full[0].problem.is_some() && full[0].blocks_writes());
    fs::remove_file(&index).unwrap();
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
}

#[test]
fn gate_revalidates_changed_transaction_directories() {
    let t = support::TestHome::new();
    let (tx, _id, _tid) = apply_transaction(&t);
    assert!(
        journal::diagnose_gate(&t.host).unwrap()[0]
            .problem
            .is_none()
    );
    fs::write(tx.join("unexpected"), b"changed").unwrap();
    set_directory_mtime(&tx, 1_700_000_001);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
    fs::remove_file(tx.join("unexpected")).unwrap();
    set_directory_mtime(&tx, 1_700_000_002);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
    let checkpoint = fs::read(tx.join("000000.json")).unwrap();
    fs::remove_file(tx.join("000000.json")).unwrap();
    set_directory_mtime(&tx, 1_700_000_003);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
    fs::write(tx.join("000000.json"), checkpoint).unwrap();
    fs::set_permissions(tx.join("000000.json"), fs::Permissions::from_mode(0o600)).unwrap();
    set_directory_mtime(&tx, 1_700_000_004);
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
}

#[test]
fn gate_never_caches_non_terminal_or_damaged_transactions() {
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
    for _ in 0..2 {
        let rows = journal::diagnose_gate(&damaged.host).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
    }
}

#[test]
fn gate_falls_back_to_full_scan_when_the_index_is_unreadable() {
    let t = support::TestHome::new();
    let (tx, _id, _tid) = apply_transaction(&t);
    assert!(
        journal::diagnose_gate(&t.host).unwrap()[0]
            .problem
            .is_none()
    );
    let index = t.host.state_dir.join("recovery-index.sqlite3");
    fs::write(&index, b"not a database").unwrap();
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].problem.is_none() && !rows[0].blocks_writes());
    fs::write(tx.join("000000.json"), b"damaged").unwrap();
    let rows = journal::diagnose_gate(&t.host).unwrap();
    assert!(rows[0].problem.is_some() && rows[0].blocks_writes());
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
    assert!(!t.host.state_dir.join("recovery-index.sqlite3").exists());
}
