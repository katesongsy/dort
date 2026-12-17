mod support;
use dort_core::history::{self, Action, Item, Outcome, Recorder};
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn private_independent_records_survive_unfinished_work_and_bad_neighbors() {
    let f = support::TestHome::new();
    assert!(history::read(&f.host).unwrap().events.is_empty());
    assert!(!f.host.state_dir.exists());
    let root = f.repository("repo");
    std::thread::scope(|threads| {
        for (name, outcome) in [("one", Some(Outcome::Succeeded)), ("two", None)] {
            let host = &f.host;
            let root = &root;
            threads.spawn(move || {
                let record = Recorder::start(
                    host,
                    Action::FileChange,
                    Some(root),
                    vec![Item::Id(name.into())],
                );
                if let Some(outcome) = outcome {
                    record.finish(outcome);
                }
            });
        }
    });
    let folder = f.host.state_dir.join("history-v1");
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let malformed = folder.join("a".repeat(64));
    fs::create_dir(&malformed).unwrap();
    fs::set_permissions(&malformed, fs::Permissions::from_mode(0o700)).unwrap();
    let contents = malformed.join("event.json");
    fs::write(&contents, "not a record").unwrap();
    fs::set_permissions(&contents, fs::Permissions::from_mode(0o600)).unwrap();
    let log = history::read(&f.host).unwrap();
    assert_eq!(log.skipped, 1);
    assert_eq!(log.events.len(), 2);
    for (id, outcome) in [("one", Outcome::Succeeded), ("two", Outcome::Interrupted)] {
        let row = log
            .events
            .iter()
            .find(|event| event.items == [Item::Id(id.into())])
            .unwrap();
        assert_eq!(row.outcome, outcome);
        assert_eq!(row.repository.as_deref(), Some(root.as_path()));
        assert_eq!(
            fs::metadata(folder.join(&row.id).join("event.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}
