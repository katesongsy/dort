use super::*;
use crate::{
    backups::Index,
    platform::{Architecture, Platform},
};
use std::fs;

#[test]
fn restore_keeps_an_entry_that_replaces_the_original_at_exchange() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let host = HostContext::new(
        home.clone(),
        None,
        None,
        Platform::Linux,
        Architecture::X86_64,
    )
    .unwrap();
    let target = home.join("settings.txt");
    let saved = b"saved version\n";
    let current = b"reviewed live version\n";
    let racing = b"new user edit just before the exchange\n";
    fs::write(&target, current).unwrap();
    let slot = PrivateDir::open(&root(&host).join("a".repeat(64)), true)
        .unwrap()
        .unwrap();
    slot.create(BEFORE, saved).unwrap();
    slot.create(
        RECEIPT,
        &serde_json::to_vec(&Receipt {
            schema: 1,
            target: target.clone(),
            sha256: journal::digest(saved),
            mode: 0o644,
            linked: None,
        })
        .unwrap(),
    )
    .unwrap();
    let backup = receipt_backup(&host, &slot.path).unwrap().unwrap();
    let review = review_version(&host, backup).unwrap();
    let mut prior = None;
    let result = restore_at(&host, review.approve().unwrap(), || {
        let index = Index::open_existing(&host).unwrap().unwrap();
        let event = history::read(&host)
            .unwrap()
            .events
            .into_iter()
            .find(|event| matches!(event.action, Action::BackupRestore))
            .unwrap();
        let row = index.indexed_backup(&event.backups[0]).unwrap().unwrap();
        assert_eq!(fs::read(row.source()).unwrap(), current);
        assert_eq!(fs::read(&target).unwrap(), current);
        prior = Some(row.source().to_owned());
        let replaced = home.join("racing.txt");
        fs::write(&replaced, racing).unwrap();
        fs::rename(replaced, &target).unwrap();
    });
    let Err(error) = result else {
        panic!("restore must report the interleaving");
    };
    let prior = prior.unwrap();
    let displaced = prior.with_file_name(DISPLACED);
    assert!(error.to_string().contains(displaced.to_str().unwrap()));
    assert_eq!(fs::read(displaced).unwrap(), racing);
    assert_eq!(fs::read(prior).unwrap(), current);
    assert_eq!(fs::read(&target).unwrap(), saved);
    assert_eq!(
        history::read(&host).unwrap().events[0].outcome,
        Outcome::Partial
    );
}
