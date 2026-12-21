mod support;
use dort_core::{
    context::HostContext,
    history::{self, Action, Item, Outcome, Recorder},
    state::WriterLock,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::Barrier,
    time::{SystemTime, UNIX_EPOCH},
};

const OLD_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const FIRST_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SECOND_ID: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn recent(offset_ms: u64) -> u64 {
    now_millis().saturating_sub(offset_ms)
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

fn private_folder(path: &Path) {
    fs::create_dir_all(path).unwrap();
    mode(path, 0o700);
}

fn legacy(host: &HostContext) -> PathBuf {
    let root = host.state_dir.join("history-v1");
    private_folder(&root);
    mode(&host.state_dir, 0o700);
    root
}

fn legacy_event(root: &Path, id: &str, time: u64) -> PathBuf {
    let folder = root.join(id);
    private_folder(&folder);
    let file = folder.join("event.json");
    fs::write(
        &file,
        format!(
            r#"{{"schema":1,"id":"{id}","started_unix_millis":{time},"action":"file_change",
            "outcome":"interrupted","repository":null,"items":[{{"kind":"id","value":"old"}},
            {{"kind":"id","value":"invalid id"}}],"backups":[],"journals":[
            {{"repository_id":"bad","transaction_id":"bad"}}]}}"#
        ),
    )
    .unwrap();
    mode(&file, 0o600);
    file
}

fn record(host: &HostContext, item: &str) -> Recorder {
    Recorder::start(host, Action::FileChange, None, vec![Item::Id(item.into())])
}

#[test]
fn history_pages_are_bounded_and_continue_after_the_last_seen_event() {
    let f = support::TestHome::new();
    for _ in 0..205 {
        record(&f.host, "test").finish(Outcome::Succeeded);
    }
    let expected = history::read(&f.host)
        .unwrap()
        .events
        .into_iter()
        .map(|event| event.id)
        .collect::<Vec<_>>();
    let first = history::page(&f.host, None).unwrap();
    assert_eq!(first.log.events.len(), 100);
    record(&f.host, "another").finish(Outcome::Succeeded);
    let second = history::page(&f.host, first.next.as_ref()).unwrap();
    let third = history::page(&f.host, second.next.as_ref()).unwrap();
    assert_eq!(second.log.events.len(), 100);
    assert_eq!(third.log.events.len(), 5);
    assert!(third.next.is_none());
    let ids = first
        .log
        .events
        .into_iter()
        .chain(second.log.events)
        .chain(third.log.events)
        .map(|event| event.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);
}

#[test]
fn indexed_search_paginates_literal_unicode_matches_past_newer_events() {
    use dort_core::search::Query;

    let f = support::TestHome::new();
    for _ in 0..103 {
        Recorder::start(
            &f.host,
            Action::FileChange,
            None,
            vec![Item::Path("/work/CAFÉ \"%_ config".into())],
        )
        .finish(Outcome::Succeeded);
    }
    for _ in 0..101 {
        record(&f.host, "other").finish(Outcome::Succeeded);
    }
    let ordinary = history::page(&f.host, None).unwrap();
    assert!(
        ordinary
            .log
            .events
            .iter()
            .all(|event| event.items == [Item::Id("other".into())])
    );
    let query = Query::parse("fé \"%_").unwrap().unwrap();
    let first = history::search(&f.host, &query, None).unwrap();
    let second = history::search(&f.host, &query, first.next.as_ref()).unwrap();
    assert_eq!((first.log.events.len(), second.log.events.len()), (100, 3));
    assert!(second.next.is_none());
    let expected = history::read(&f.host)
        .unwrap()
        .events
        .into_iter()
        .filter(|event| event.items == [Item::Path("/work/CAFÉ \"%_ config".into())])
        .map(|event| event.id)
        .collect::<Vec<_>>();
    let matched = first
        .log
        .events
        .into_iter()
        .chain(second.log.events)
        .map(|event| event.id)
        .collect::<Vec<_>>();
    assert_eq!(matched, expected);

    let db = rusqlite::Connection::open(f.host.state_dir.join("state.db")).unwrap();
    db.execute("DELETE FROM events WHERE id = ?1", [&matched[0]])
        .unwrap();
    assert!(
        !history::search(&f.host, &query, None)
            .unwrap()
            .log
            .events
            .iter()
            .any(|event| event.id == matched[0])
    );
    for literal in ["\" OR \"", "change succeeded", "unfinished"] {
        let query = Query::parse(literal).unwrap().unwrap();
        assert!(
            history::search(&f.host, &query, None)
                .unwrap()
                .log
                .events
                .is_empty()
        );
    }
    assert!(Query::parse("é🙂").is_err());
    assert!(Query::parse("ab\0cd").is_err());
}

#[test]
fn search_backfill_migrates_existing_history_and_new_events_remain_searchable() {
    use dort_core::search::Query;

    let f = support::TestHome::new();
    record(&f.host, "old-needle").finish(Outcome::Succeeded);
    let db = rusqlite::Connection::open(f.host.state_dir.join("state.db")).unwrap();
    db.execute_batch(
        "DROP TRIGGER history_search_delete;
         DROP TABLE history_search;
         DROP TABLE history_documents;
         UPDATE state_components SET version = 4 WHERE component = 'history';",
    )
    .unwrap();
    drop(db);

    let query = Query::parse("old-needle").unwrap().unwrap();
    let found = history::search(&f.host, &query, None).unwrap();
    assert_eq!(found.log.events.len(), 1);
    assert_eq!(found.log.events[0].items, [Item::Id("old-needle".into())]);
    record(&f.host, "new-needle").finish(Outcome::Succeeded);
    let query = Query::parse("new-needle").unwrap().unwrap();
    assert_eq!(
        history::search(&f.host, &query, None)
            .unwrap()
            .log
            .events
            .len(),
        1
    );
}

#[test]
fn empty_reads_create_no_state_or_database() {
    let f = support::TestHome::new();
    assert!(history::read(&f.host).unwrap().events.is_empty());
    assert!(history::read_event(&f.host, OLD_ID).unwrap().is_none());
    assert!(!f.host.state_dir.exists());

    let root = legacy(&f.host);
    assert!(history::read(&f.host).unwrap().events.is_empty());
    assert!(history::read_event(&f.host, OLD_ID).unwrap().is_none());
    assert_eq!(fs::read_dir(&f.host.state_dir).unwrap().count(), 1);
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn retention_prunes_expired_events_and_keeps_recent_on_write() {
    const DAY_MS: u64 = 24 * 60 * 60 * 1000;
    let f = support::TestHome::new();
    let root = legacy(&f.host);
    legacy_event(&root, OLD_ID, recent(91 * DAY_MS));
    legacy_event(&root, FIRST_ID, recent(DAY_MS));
    let log = history::read(&f.host).unwrap();
    assert_eq!(log.events.len(), 2);
    record(&f.host, "new").finish(Outcome::Succeeded);
    let log = history::read(&f.host).unwrap();
    assert_eq!(log.events.len(), 2);
    assert!(log.events.iter().all(|event| event.id != OLD_ID));
    assert!(log.events.iter().any(|event| event.id == FIRST_ID));
    assert!(
        log.events
            .iter()
            .any(|event| event.items == [Item::Id("new".into())])
    );
}

#[test]
fn records_updates_interruption_no_effect_and_partial_without_taking_writer_lock() {
    let f = support::TestHome::new();
    let root = f.repository("repo");
    let _lock = WriterLock::acquire(&f.host).unwrap();
    let finished = Recorder::start(&f.host, Action::FileChange, Some(&root), vec![]);
    let live = history::read(&f.host).unwrap();
    let [event] = live.events.as_slice() else {
        panic!("expected one event")
    };
    assert_eq!(event.outcome, Outcome::Interrupted);
    assert_eq!(event.repository.as_deref(), Some(root.as_path()));
    history::affected(Item::Id("finished".into()));
    assert_eq!(
        history::read_event(&f.host, &event.id)
            .unwrap()
            .unwrap()
            .items,
        [Item::Id("finished".into())]
    );
    finished.finish(Outcome::Succeeded);
    assert_eq!(
        history::read_event(&f.host, &event.id)
            .unwrap()
            .unwrap()
            .outcome,
        Outcome::Succeeded
    );
    assert!(
        history::read_event(&f.host, &event.id[..63])
            .unwrap()
            .is_none()
    );
    drop(record(&f.host, "interrupted"));
    let no_effect = record(&f.host, "no-effect");
    history::unchanged();
    no_effect.finish(Outcome::Succeeded);
    let partial = record(&f.host, "partial");
    history::effect();
    partial.finish(Outcome::Failed);

    let log = history::read(&f.host).unwrap();
    assert_eq!(log.skipped, 0);
    assert_eq!(log.events.len(), 3);
    for (item, outcome) in [
        ("finished", Outcome::Succeeded),
        ("interrupted", Outcome::Interrupted),
        ("partial", Outcome::Partial),
    ] {
        assert!(
            log.events
                .iter()
                .any(|row| row.items == [Item::Id(item.into())] && row.outcome == outcome)
        );
    }
    let db = f.host.state_dir.join("state.db");
    assert_eq!(
        fs::metadata(&db).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!f.host.state_dir.join("history-v1").exists());
    mode(&db, 0o400);
    assert_eq!(history::read(&f.host).unwrap().events.len(), 3);
}

#[test]
fn legacy_import_preserves_ids_validates_events_and_never_scans_again() {
    let f = support::TestHome::new();
    let root = legacy(&f.host);
    let old = legacy_event(&root, OLD_ID, recent(3000));
    let old_bytes = fs::read(&old).unwrap();
    legacy_event(&root, FIRST_ID, recent(2000));
    legacy_event(&root, SECOND_ID, recent(1000));
    fs::write(root.join("invalid-neighbor"), "not an event").unwrap();
    let event = history::read_event(&f.host, OLD_ID).unwrap().unwrap();
    assert_eq!(event.id, OLD_ID);
    assert_eq!(event.outcome, Outcome::Interrupted);
    assert_eq!(event.items, [Item::Id("old".into())]);
    assert!(event.journals.is_empty());
    let log = history::read(&f.host).unwrap();
    let ids: Vec<_> = log.events.iter().map(|event| event.id.as_str()).collect();
    assert_eq!(ids, [SECOND_ID, FIRST_ID, OLD_ID]);
    assert_eq!(log.skipped, 1);
    assert_eq!(fs::read(&old).unwrap(), old_bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 4);

    // A later legacy write and an unsafe legacy root must not affect the canonical log.
    legacy_event(&root, &"d".repeat(64), 0);
    mode(&root, 0o755);
    assert!(
        history::read_event(&f.host, &"d".repeat(64))
            .unwrap()
            .is_none()
    );
    record(&f.host, "new").finish(Outcome::Succeeded);
    let log = history::read(&f.host).unwrap();
    assert_eq!(log.skipped, 1);
    assert_eq!(log.events.len(), 4);
    assert!(
        log.events
            .iter()
            .any(|event| event.items == [Item::Id("new".into())])
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 5);
}

#[test]
fn failed_import_is_retryable_and_recording_remains_advisory() {
    let f = support::TestHome::new();
    let root = legacy(&f.host);
    legacy_event(&root, OLD_ID, recent(1000));
    mode(&root, 0o755);
    record(&f.host, "during failure").finish(Outcome::Succeeded);
    assert!(history::read(&f.host).is_err());

    mode(&root, 0o700);
    assert_eq!(
        history::read_event(&f.host, OLD_ID).unwrap().unwrap().id,
        OLD_ID
    );
    record(&f.host, "after retry").finish(Outcome::Succeeded);
    assert_eq!(history::read(&f.host).unwrap().events.len(), 2);
    assert_eq!(history::read(&f.host).unwrap().skipped, 0);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
}

#[test]
fn concurrent_import_and_recording_keep_all_events() {
    let f = support::TestHome::new();
    legacy_event(&legacy(&f.host), OLD_ID, recent(1000));
    let workers = 6;
    let barrier = Barrier::new(workers + 1);
    let host = &f.host;
    std::thread::scope(|threads| {
        for index in 0..workers {
            let barrier = &barrier;
            threads.spawn(move || {
                barrier.wait();
                record(host, &format!("writer-{index}")).finish(Outcome::Succeeded);
            });
        }
        barrier.wait();
        assert_eq!(
            history::read_event(host, OLD_ID).unwrap().unwrap().id,
            OLD_ID
        );
    });
    let log = history::read(host).unwrap();
    assert_eq!(
        log.events.len(),
        workers + 1,
        "{:?}",
        log.events
            .iter()
            .map(|event| (&event.id, &event.items))
            .collect::<Vec<_>>()
    );
    assert_eq!(log.skipped, 0);
    for index in 0..workers {
        assert!(
            log.events
                .iter()
                .any(|event| event.items == [Item::Id(format!("writer-{index}"))]
                    && event.outcome == Outcome::Succeeded)
        );
    }
}

#[test]
fn bad_database_is_not_overwritten_or_hidden_by_legacy_history() {
    let f = support::TestHome::new();
    legacy_event(&legacy(&f.host), OLD_ID, recent(1000));
    let db = f.host.state_dir.join("state.db");
    for contents in ["not a database", ""] {
        fs::write(&db, contents).unwrap();
        mode(&db, 0o600);
        assert!(history::read(&f.host).is_err());
        assert!(history::read_event(&f.host, OLD_ID).is_err());
        record(&f.host, "advisory").finish(Outcome::Succeeded);
        assert_eq!(fs::read_to_string(&db).unwrap(), contents);
    }
    fs::remove_file(&db).unwrap();
    assert_eq!(history::read(&f.host).unwrap().events.len(), 1);
    let connection = rusqlite::Connection::open(f.host.state_dir.join("state.db")).unwrap();
    connection
        .execute(
            "UPDATE state_components SET version = 99 WHERE component = 'history'",
            [],
        )
        .unwrap();
    drop(connection);
    let Err(error) = history::read(&f.host) else {
        panic!("expected an unsupported-version error")
    };
    assert!(
        error
            .to_string()
            .contains("Unsupported history database version 99")
    );
    record(&f.host, "advisory").finish(Outcome::Succeeded);
    assert!(history::read_event(&f.host, OLD_ID).is_err());
}

#[test]
fn history_rejects_symlinks_and_nonprivate_database_files() {
    let f = support::TestHome::new();
    record(&f.host, "original").finish(Outcome::Succeeded);
    let db = f.host.state_dir.join("state.db");
    mode(&db, 0o644);
    assert!(history::read(&f.host).is_err());
    mode(&db, 0o600);
    let other = db.with_file_name("other.db");
    fs::rename(&db, &other).unwrap();
    symlink(&other, &db).unwrap();
    assert!(history::read(&f.host).is_err());
    record(&f.host, "advisory").finish(Outcome::Succeeded);
    assert!(db.is_symlink());
    fs::remove_file(&db).unwrap();
    fs::hard_link(&other, &db).unwrap();
    assert!(history::read(&f.host).is_err());
    fs::remove_file(&other).unwrap();
    let journal = db.with_file_name("state.db-journal");
    symlink(&db, &journal).unwrap();
    assert!(history::read(&f.host).is_err());
    fs::remove_file(&journal).unwrap();
    let log = history::read(&f.host).unwrap();
    assert_eq!(log.events.len(), 1);
    assert_eq!(log.events[0].items, [Item::Id("original".into())]);
}

#[cfg(target_os = "macos")]
#[test]
fn history_accepts_the_macos_tmp_alias_but_not_arbitrary_symlinks() {
    let f = support::TestHome::new();
    let temp = tempfile::tempdir_in("/private/tmp").unwrap();
    let mut host = f.host.clone();
    host.state_dir = Path::new("/tmp")
        .join(temp.path().file_name().unwrap())
        .join("state");
    record(&host, "alias").finish(Outcome::Succeeded);
    assert_eq!(history::read(&host).unwrap().events.len(), 1);
    let link = temp.path().join("link");
    symlink(&host.state_dir, &link).unwrap();
    host.state_dir = link;
    assert!(history::read(&host).is_err());
}

#[test]
fn database_check_finds_unreadable_history_rows_without_changing_state() {
    let f = support::TestHome::new();
    assert!(history::check_database(&f.host).is_ok());
    assert!(!f.host.state_dir.exists());
    record(&f.host, "test").finish(Outcome::Succeeded);
    assert!(history::check_database(&f.host).is_ok());
    let path = f.host.state_dir.join("state.db");
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch("DROP TRIGGER timeline_update; UPDATE events SET event = 'damaged';")
        .unwrap();
    drop(connection);
    let before = fs::read(&path).unwrap();
    assert!(history::check_database(&f.host).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
}
