mod support;
use dort_core::{
    Manifest, adoption,
    backups::{self, Availability, Capacity, Index, Kind},
    local::RepositoryRegistry,
    planner::{self, Request},
    state::WriterLock,
    template_files,
};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

#[test]
fn catalog_finds_retained_adoption_template_and_secret_copies() {
    let f = support::TestHome::new();
    let root = f.repository("repository");
    let manifest = root.join("dort.toml");
    fs::write(&manifest, "schema = 1\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &root).unwrap();
    drop(lock);
    assert!(backups::catalog(&f.host).unwrap().rows.is_empty());
    let lock = WriterLock::acquire(&f.host).unwrap();
    let original = f.host.home.join(".settings");
    fs::write(&original, "original settings\n").unwrap();
    let mapping = Manifest::parse("schema=1\n[[files]]\nid='settings'\nsource='files/settings'\ntarget='~/.settings'\nmode='link'\n").unwrap().files.remove(0);
    let plan =
        planner::plan(planner::observe(&f.host, &root, &[], Request::Adopt { mapping }).unwrap());
    adoption::execute(
        &f.host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |event| {
            if event.action == "Preparing recovery record" {
                assert!(backups::catalog(&f.host).unwrap().rows.is_empty());
                assert!(matches!(
                    backups::rebuild(&f.host),
                    Err(dort_core::Error::Locked)
                ));
            }
            Ok(())
        },
    )
    .unwrap();
    drop(lock);
    let template = Path::new("templates/sample.jinja");
    template_files::Preview::prepare(
        &f.host,
        &root,
        template_files::Change::Create(template.into()),
        "initial template".into(),
    )
    .unwrap()
    .approve()
    .execute(&f.host)
    .unwrap();
    let prior = template_files::show(&f.host, &root, template).unwrap();
    template_files::Preview::prepare(
        &f.host,
        &root,
        template_files::Change::Edit(prior),
        "updated template".into(),
    )
    .unwrap()
    .approve()
    .execute(&f.host)
    .unwrap();
    let encrypted = f.host.state_dir.join("secret-backups");
    fs::create_dir(&encrypted).unwrap();
    fs::set_permissions(&encrypted, fs::Permissions::from_mode(0o700)).unwrap();
    let identity = age::x25519::Identity::generate();
    let recipient = identity.to_public();
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .unwrap();
    let mut bytes = Vec::new();
    let mut writer = encryptor.wrap_output(&mut bytes).unwrap();
    writer.write_all(b"private content").unwrap();
    writer.finish().unwrap();
    let stored_secret = encrypted.join(format!("sample-{}.age", "1".repeat(64)));
    fs::write(&stored_secret, &bytes).unwrap();
    let catalog = backups::catalog(&f.host).unwrap();
    assert_eq!(catalog.rows.len(), 3);
    assert!(
        !catalog
            .rows
            .iter()
            .any(|row| row.kind() == Kind::EncryptedSecret)
    );
    let key = catalog
        .rows
        .iter()
        .find_map(|row| row.journal().cloned())
        .unwrap();
    let index = Index::open(&f.host).unwrap();
    let journal = index.journal_references(&key).unwrap();
    assert_eq!(journal.len(), 2);
    assert!(
        journal
            .iter()
            .any(|reference| reference.kind == Kind::OriginalFile)
    );
    assert!(
        journal
            .iter()
            .all(|reference| index.lookup(reference).unwrap().is_some())
    );
    let before = catalog
        .rows
        .iter()
        .map(|backup| backup.reference())
        .collect::<Vec<_>>();
    let catalog = backups::rebuild(&f.host).unwrap();
    assert!(
        before
            .iter()
            .all(|reference| catalog.rows.iter().any(|row| row.reference() == *reference))
    );
    assert!(
        catalog
            .rows
            .iter()
            .any(|b| b.kind() == Kind::Manifest && b.context().ends_with("dort.toml"))
    );
    for (kind, expected) in [
        (Kind::OriginalFile, b"original settings\n".as_slice()),
        (Kind::Template, b"initial template".as_slice()),
        (Kind::EncryptedSecret, bytes.as_slice()),
    ] {
        let row = catalog
            .rows
            .iter()
            .find(|b| b.kind() == kind)
            .unwrap()
            .clone();
        let target = f.host.home.join(format!("copy-{kind:?}"));
        let preview = backups::preview(&f.host, row, &target).unwrap();
        assert!(!target.exists());
        assert_eq!(backups::copy(&f.host, preview.approve()).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), expected);
        let metadata = fs::symlink_metadata(&target).unwrap();
        assert!(metadata.is_file());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    }
    assert!(
        catalog
            .rows
            .iter()
            .any(|b| b.kind() == Kind::Template && b.context().ends_with("templates/sample.jinja"))
    );
    assert!(original.is_symlink());
    let row = catalog
        .rows
        .iter()
        .find(|b| b.kind() == Kind::OriginalFile)
        .unwrap();
    let managed = f.host.home.join("not-yet-deployed");
    let reviewed = backups::preview(&f.host, row.clone(), &managed).unwrap();
    fs::write(&manifest, "schema=1\n[[files]]\nid='other'\nsource='files/other'\ntarget='~/not-yet-deployed'\nmode='link'\n").unwrap();
    assert!(backups::copy(&f.host, reviewed.approve()).is_err());
    assert!(backups::preview(&f.host, row.clone(), &managed).is_err());
    assert!(!managed.exists());
    assert_eq!(fs::read(root.join(template)).unwrap(), b"updated template");
    assert_eq!(fs::read(stored_secret).unwrap(), bytes);
}

#[test]
fn catalog_imports_a_backup_folder_past_the_old_listing_limit() {
    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    let repairs = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&repairs).unwrap();
    fs::set_permissions(&repairs, fs::Permissions::from_mode(0o700)).unwrap();
    for n in 0..4096 {
        fs::write(repairs.join(format!("unrecognized-{n}")), b"keep").unwrap();
    }
    let slot = repairs.join("a".repeat(64));
    fs::create_dir(&slot).unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o700)).unwrap();
    let saved = slot.join("before.toml");
    fs::write(&saved, "schema = 1").unwrap();
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o600)).unwrap();
    let catalog = backups::catalog(&f.host).unwrap();
    assert_eq!(catalog.capacity, Capacity::Normal);
    assert_eq!(catalog.skipped, 0);
    assert_eq!(catalog.rows.len(), 1);
    assert_eq!(catalog.rows[0].source(), saved);
    assert_eq!(backups::rebuild(&f.host).unwrap().rows.len(), 1);
}

#[test]
fn copy_refuses_changed_paths_and_keeps_racing_files() {
    let f = support::TestHome::new();
    let lock = WriterLock::acquire(&f.host).unwrap();
    drop(lock);
    let repairs = f.host.state_dir.join("manifest-repairs");
    for folder in [
        repairs.clone(),
        repairs.join("a".repeat(64)),
        repairs.join("b".repeat(64)),
        repairs.join("c".repeat(64)),
    ] {
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let source = repairs.join("a".repeat(64)).join("before.toml");
    fs::write(&source, "saved manifest").unwrap();
    let outside = f.host.home.join("existing");
    fs::write(&outside, "existing bytes").unwrap();
    symlink(&outside, repairs.join("b".repeat(64)).join("before.toml")).unwrap();
    fs::hard_link(&outside, repairs.join("c".repeat(64)).join("before.toml")).unwrap();
    let rows = backups::catalog(&f.host).unwrap().rows;
    assert_eq!(rows.len(), 1);
    let row = rows.into_iter().next().unwrap();
    assert_eq!(row.source(), source);
    let inspect = |path: &Path| backups::preview(&f.host, row.clone(), path);
    assert!(inspect(&outside).is_err());
    assert!(inspect(&f.host.state_dir.join("new-record")).is_err());
    let target = f.host.home.join("copy");
    let reviewed = inspect(&target).unwrap();
    fs::write(&target, "racing file").unwrap();
    assert!(backups::copy(&f.host, reviewed.approve()).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"racing file");
    let parent = f.host.home.join("parent");
    let moved = f.host.home.join("moved");
    fs::create_dir(&parent).unwrap();
    let reviewed = inspect(&parent.join("copy")).unwrap();
    fs::rename(&parent, &moved).unwrap();
    symlink(&moved, &parent).unwrap();
    assert!(inspect(&parent.join("copy")).is_err());
    assert!(backups::copy(&f.host, reviewed.approve()).is_err());
    assert!(!moved.join("copy").exists());
    let dangling = f.host.home.join("dangling");
    symlink(f.host.home.join("no-file"), &dangling).unwrap();
    assert!(inspect(&dangling).is_err());
    let fresh = f.host.home.join("fresh");
    let reviewed = inspect(&fresh).unwrap();
    fs::write(&source, "changed after review").unwrap();
    assert!(backups::copy(&f.host, reviewed.approve()).is_err());
    assert!(!fresh.exists());
    assert_eq!(fs::read(&outside).unwrap(), b"existing bytes");
}

#[test]
fn detached_rows_are_checked_on_selection_without_rescanning_other_sources() {
    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    let repairs = f.host.state_dir.join("manifest-repairs");
    let private_dir = |path: &Path| {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    private_dir(&repairs);
    let put = |id: &str| {
        let slot = repairs.join(id.repeat(64));
        private_dir(&slot);
        let path = slot.join("before.toml");
        fs::write(&path, "schema = 1\n# saved copy\n").unwrap();
        path
    };
    let changed = put("a");
    let removed = put("b");
    let catalog = backups::catalog(&f.host).unwrap();
    let changed_row = catalog
        .rows
        .iter()
        .find(|row| row.source() == changed)
        .unwrap();
    let removed_row = catalog
        .rows
        .iter()
        .find(|row| row.source() == removed)
        .unwrap();
    let unexpected = put("c");
    fs::remove_file(&removed).unwrap();
    fs::write(&changed, "new bytes at the original path").unwrap();
    let reader = Index::open(&f.host).unwrap();
    assert_eq!(backups::catalog(&f.host).unwrap().rows.len(), 2);
    assert_eq!(
        reader.status(&removed_row.reference()).unwrap(),
        Availability::Missing
    );
    assert!(reader.lookup(&removed_row.reference()).unwrap().is_none());
    assert!(backups::preview(&f.host, changed_row.clone(), &f.host.home.join("copy")).is_err());
    drop(reader);
    let reader = Index::open(&f.host).unwrap();
    assert_eq!(
        reader.status(&changed_row.reference()).unwrap(),
        Availability::Unreadable
    );
    let detached = backups::catalog(&f.host).unwrap();
    assert!(detached.rows.is_empty());
    assert_eq!(detached.skipped, 2);
    let rebuilt = backups::rebuild(&f.host).unwrap();
    assert_eq!(rebuilt.skipped, 0);
    assert!(rebuilt.rows.iter().any(|row| row.source() == unexpected));
    assert!(
        !rebuilt
            .rows
            .iter()
            .any(|row| row.reference() == changed_row.reference())
    );
}

#[test]
fn bad_catalog_does_not_stop_adoption_or_recovery() {
    let f = support::TestHome::new();
    let repo = f.repository("repository");
    fs::write(repo.join("dort.toml"), "schema = 1\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &repo).unwrap();
    let db = f.host.state_dir.join("backup-catalog.sqlite3");
    fs::write(&db, b"not a database").unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
    let target = f.host.home.join(".settings");
    fs::write(&target, "settings retained during catalog failure").unwrap();
    let mapping = Manifest::parse("schema=1\n[[files]]\nid='settings'\nsource='files/settings'\ntarget='~/.settings'\nmode='link'\n").unwrap().files.remove(0);
    let plan =
        planner::plan(planner::observe(&f.host, &repo, &[], Request::Adopt { mapping }).unwrap());
    adoption::execute(
        &f.host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap();
    assert!(target.is_symlink());
    assert!(backups::catalog(&f.host).is_err());
    assert_eq!(fs::read(&db).unwrap(), b"not a database");
    let records = dort_core::journal::diagnose(&f.host).unwrap();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    adoption::rollback(
        &f.host,
        &lock,
        &record.repository_id,
        &record.transaction_id,
        |_| Ok(()),
    )
    .unwrap();
    assert!(!target.is_symlink());
    assert_eq!(
        fs::read_to_string(target).unwrap(),
        "settings retained during catalog failure"
    );
}
