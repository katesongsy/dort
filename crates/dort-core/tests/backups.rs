mod support;
use dort_core::{
    Manifest, adoption,
    backups::{self, Availability, Capacity, Index, Kind, VersionDestination},
    local::RepositoryRegistry,
    manifest_edit,
    planner::{self, Request},
    state::WriterLock,
    template_files,
};
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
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
                    Err(dort_core::Error::Locked(_))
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
    let secret = catalog
        .rows
        .iter()
        .find(|row| row.kind() == Kind::EncryptedSecret)
        .unwrap();
    assert!(backups::review_version(&f.host, secret.clone()).is_err());
    let row = catalog
        .rows
        .iter()
        .find(|b| b.kind() == Kind::OriginalFile)
        .unwrap();
    let identical = backups::review_version(&f.host, row.clone()).unwrap();
    assert_eq!(identical.current(), identical.saved());
    assert!(!identical.can_restore());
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
fn catalog_keeps_direct_copies_when_another_config_repairs_shared_state() {
    let f = support::TestHome::new();
    let root = f.repository("first-repository");
    let mut other = f.host.clone();
    other.config_dir = f.host.home.join("other-config");
    let other_root = f.repository("other-repository");
    for (host, root) in [(&f.host, &root), (&other, &other_root)] {
        let lock = WriterLock::acquire(host).unwrap();
        RepositoryRegistry::register(host, &lock, root).unwrap();
    }

    manifest_edit::Preview::prepare(
        &f.host,
        &root,
        &manifest_edit::Change::Profile {
            old: None,
            new: Some(manifest_edit::Profile {
                name: "work".into(),
                default: false,
                macos: false,
                linux: false,
            }),
        },
    )
    .unwrap()
    .approve()
    .execute(&f.host)
    .unwrap();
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
    let catalog = backups::catalog(&f.host).unwrap();
    let assert_copies = |host, scenario| {
        let index = Index::open(host).unwrap();
        for kind in [Kind::Manifest, Kind::Template] {
            let row = catalog.rows.iter().find(|b| b.kind() == kind).unwrap();
            let reference = row.reference();
            assert_eq!(
                index.status(&reference).unwrap(),
                Availability::Available,
                "{scenario}: {kind:?}"
            );
            assert!(index.lookup(&reference).unwrap().is_some());
        }
    };

    assert_copies(&other, "healthy catalog");
    let marker = f.host.state_dir.join("backup-index-pending");
    fs::write(&marker, "repair").unwrap();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();
    assert_copies(&other, "stale catalog");
    assert!(Index::open(&other).unwrap().is_stale().unwrap());
    assert!(marker.exists());
    assert!(!backups::rebuild(&other).unwrap().stale);
    assert!(!marker.exists());
    assert_copies(&f.host, "original config after explicit repair");

    support::reset_backup_catalog(&f.host);
    assert_copies(&other, "missing catalog");
    assert_copies(&f.host, "original config after missing catalog rebuild");
    let index = Index::open(&other).unwrap();
    for (kind, expected) in [
        (Kind::Manifest, b"schema = 1\n".as_slice()),
        (Kind::Template, b"initial template".as_slice()),
    ] {
        let reference = catalog
            .rows
            .iter()
            .find(|b| b.kind() == kind)
            .unwrap()
            .reference();
        let backup = index.lookup(&reference).unwrap().unwrap();
        let target = f.host.home.join(format!("shared-copy-{kind:?}"));
        let review = backups::preview(&other, backup, &target).unwrap();
        backups::copy(&other, review.approve()).unwrap();
        assert_eq!(fs::read(&target).unwrap(), expected);
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o600);
    }
    assert_eq!(fs::read(root.join(template)).unwrap(), b"updated template");
}

#[test]
fn catalog_imports_a_backup_folder_past_the_old_listing_limit() {
    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    let repairs = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&repairs).unwrap();
    fs::set_permissions(&repairs, fs::Permissions::from_mode(0o700)).unwrap();
    for n in 0..65_536 {
        fs::File::create(repairs.join(format!("unrecognized-{n}"))).unwrap();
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
fn indexed_copy_search_backfills_pages_and_omits_detached_copies() {
    use dort_core::search::Query;

    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    let repairs = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&repairs).unwrap();
    fs::set_permissions(&repairs, fs::Permissions::from_mode(0o700)).unwrap();
    let modified = std::time::SystemTime::now();
    for n in 1..=103 {
        let slot = repairs.join(format!("{n:064x}"));
        fs::create_dir(&slot).unwrap();
        fs::set_permissions(&slot, fs::Permissions::from_mode(0o700)).unwrap();
        let saved = slot.join("before.toml");
        fs::write(&saved, "private content needle").unwrap();
        fs::set_permissions(&saved, fs::Permissions::from_mode(0o600)).unwrap();
        fs::File::open(&saved)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }
    let expected = backups::rebuild(&f.host).unwrap().rows;
    assert_eq!(expected.len(), 103);
    let db = rusqlite::Connection::open(f.host.state_dir.join("state.db")).unwrap();
    db.execute_batch(
        "DROP TRIGGER backup_search_delete;
        DROP TABLE backup_search;
        DROP TABLE backup_documents;
        UPDATE state_components SET version = 4 WHERE component = 'backups';",
    )
    .unwrap();
    drop(db);

    let query = Query::parse("VIOUS MANI").unwrap().unwrap();
    let first = backups::search(&f.host, &query, None).unwrap();
    let second = backups::search(&f.host, &query, first.next.as_ref()).unwrap();
    assert_eq!((first.rows.len(), second.rows.len()), (100, 3));
    assert!(second.next.is_none());
    let sources = |rows: Vec<backups::Backup>| {
        rows.into_iter()
            .map(|row| row.source().to_owned())
            .collect::<Vec<_>>()
    };
    let oldest = expected.last().unwrap().reference();
    let id = oldest
        .path
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let query = Query::parse(id).unwrap().unwrap();
    assert!(!first.rows.iter().any(|row| row.reference() == oldest));
    assert_eq!(
        sources(first.rows.into_iter().chain(second.rows).collect()),
        sources(expected)
    );
    assert_eq!(
        sources(backups::search(&f.host, &query, None).unwrap().rows),
        vec![oldest.path.clone()]
    );
    let content = Query::parse("PRIVATE CONTENT NEEDLE").unwrap().unwrap();
    assert!(
        backups::search(&f.host, &content, None)
            .unwrap()
            .rows
            .is_empty()
    );
    fs::remove_file(&oldest.path).unwrap();
    assert_eq!(
        Index::open(&f.host).unwrap().status(&oldest).unwrap(),
        Availability::Missing
    );
    assert!(
        backups::search(&f.host, &query, None)
            .unwrap()
            .rows
            .is_empty()
    );
    backups::rebuild(&f.host).unwrap();
    assert!(
        backups::search(&f.host, &query, None)
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn catalog_marks_legacy_interrupted_writes_stale_until_explicit_repair() {
    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    assert!(backups::catalog(&f.host).unwrap().rows.is_empty());
    let root = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let slot = root.join("b".repeat(64));
    fs::create_dir(&slot).unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o700)).unwrap();
    let saved = slot.join("before.toml");
    fs::write(&saved, b"schema = 1\n").unwrap();
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o600)).unwrap();
    let marker = f.host.state_dir.join("backup-index-pending");
    fs::write(&marker, b"writing").unwrap();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();

    let warm = backups::catalog(&f.host).unwrap();
    assert!(warm.stale);
    assert!(warm.rows.is_empty());
    assert!(marker.exists());
    let catalog = backups::rebuild(&f.host).unwrap();
    assert!(!catalog.stale);
    assert_eq!(catalog.rows.len(), 1);
    assert_eq!(catalog.rows[0].source(), saved);
    assert!(!marker.exists());
    assert_eq!(fs::read(&saved).unwrap(), b"schema = 1\n");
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
    drop(lock);
    backups::rebuild(&f.host).unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    let db = f.host.state_dir.join("state.db");
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute_batch("ALTER TABLE backups RENAME TO broken_backups;")
        .unwrap();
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
    let preserved: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'broken_backups')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(preserved);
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

fn adopted_file() -> (
    support::TestHome,
    std::path::PathBuf,
    std::path::PathBuf,
    backups::Backup,
) {
    let f = support::TestHome::new();
    let repo = f.repository("repository");
    let target = f.host.home.join("settings.txt");
    fs::write(&target, b"old\r\nsettings\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &repo).unwrap();
    let mapping = Manifest::parse("schema=1\n[[files]]\nid='settings'\nsource='files/settings'\ntarget='~/settings.txt'\nmode='link'\n").unwrap().files.remove(0);
    let plan =
        planner::plan(planner::observe(&f.host, &repo, &[], Request::Adopt { mapping }).unwrap());
    adoption::execute(
        &f.host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
    )
    .unwrap();
    drop(lock);
    let backup = backups::catalog(&f.host)
        .unwrap()
        .rows
        .into_iter()
        .find(|b| b.kind() == Kind::OriginalFile)
        .unwrap();
    (f, target, repo, backup)
}

fn original_file() -> (
    support::TestHome,
    std::path::PathBuf,
    std::path::PathBuf,
    backups::Backup,
) {
    let (f, target, repo, backup) = adopted_file();
    fs::remove_file(&target).unwrap();
    fs::write(&target, b"local settings\nwithout trailing newline").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(backups::review_version(&f.host, backup.clone()).is_err());
    fs::write(repo.join("dort.toml"), b"schema=1\n").unwrap();
    (f, target, repo, backup)
}

#[test]
fn review_is_read_only_and_restore_retains_the_exact_previous_version() {
    let (f, target, _, backup) = original_file();
    let original = fs::read(&target).unwrap();
    let saved = fs::read(backup.source()).unwrap();
    let catalog_path = f.host.state_dir.join("state.db");
    let db = rusqlite::Connection::open(&catalog_path).unwrap();
    let decoy = f.host.home.join("decoy.txt");
    fs::write(&decoy, b"decoy").unwrap();
    db.execute(
        "UPDATE backups SET context = ?1 WHERE path = ?2",
        [decoy.to_str().unwrap(), backup.source().to_str().unwrap()],
    )
    .unwrap();
    drop(db);
    let backup = Index::open_existing(&f.host)
        .unwrap()
        .unwrap()
        .indexed_backup(&backup.reference())
        .unwrap()
        .unwrap();
    assert_eq!(backup.context(), decoy.to_str().unwrap());
    let catalog_bytes = fs::read(&catalog_path).unwrap();
    let review = backups::review_version(&f.host, backup.clone()).unwrap();
    assert_eq!(review.target(), target);
    assert_eq!(review.saved().as_bytes(), b"old\r\nsettings\n");
    assert_eq!(
        review.current().as_bytes(),
        b"local settings\nwithout trailing newline"
    );
    assert_eq!(fs::read(&target).unwrap(), original);
    assert_eq!(fs::read(backup.source()).unwrap(), saved);
    assert_eq!(fs::read(catalog_path).unwrap(), catalog_bytes);
    assert!(!f.host.state_dir.join("backup-restores").exists());

    let restored = backups::restore_version(&f.host, review.approve().unwrap()).unwrap();
    assert_eq!(restored.target, target);
    assert_eq!(fs::read(&target).unwrap(), saved);
    assert_eq!(fs::read(&decoy).unwrap(), b"decoy");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read(backup.source()).unwrap(), saved);
    assert_eq!(fs::read(&restored.saved_current).unwrap(), original);
    assert_eq!(
        fs::metadata(&restored.saved_current)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let identical = backups::review_version(&f.host, backup).unwrap();
    assert!(!identical.can_restore());
    assert!(identical.approve().is_err());

    let index = Index::open_existing(&f.host).unwrap().unwrap();
    let event = dort_core::history::read(&f.host)
        .unwrap()
        .events
        .into_iter()
        .find(|event| matches!(event.action, dort_core::history::Action::BackupRestore))
        .unwrap();
    assert_eq!(event.outcome, dort_core::history::Outcome::Succeeded);
    assert_eq!(event.backups.len(), 1);
    let prior = index.indexed_backup(&event.backups[0]).unwrap().unwrap();
    assert_eq!(prior.source(), restored.saved_current);
    let rebuilt = backups::rebuild(&f.host).unwrap();
    assert!(
        rebuilt
            .rows
            .iter()
            .any(|row| row.reference() == prior.reference())
    );
    let review = backups::review_version(&f.host, prior).unwrap();
    assert_eq!(review.target(), target);
    assert_eq!(review.saved().as_bytes(), original);
    assert_eq!(review.current().as_bytes(), saved);
}

#[test]
fn restore_refuses_changed_content_permissions_and_scope() {
    let (f, target, repo, backup) = original_file();
    let approve = || {
        backups::review_version(&f.host, backup.clone())
            .unwrap()
            .approve()
            .unwrap()
    };
    let token = approve();
    fs::write(&target, b"new content after review").unwrap();
    assert!(backups::restore_version(&f.host, token).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"new content after review");
    let token = approve();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(backups::restore_version(&f.host, token).is_err());
    let token = approve();
    let link = f.host.home.join("another-name.txt");
    fs::hard_link(&target, &link).unwrap();
    assert!(backups::restore_version(&f.host, token).is_err());
    assert!(backups::review_version(&f.host, backup.clone()).is_err());
    assert_eq!(fs::read(&link).unwrap(), b"new content after review");
    fs::remove_file(&link).unwrap();
    let token = approve();
    fs::write(repo.join("dort.toml"), "schema=1\n[[files]]\nid='settings'\nsource='files/settings'\ntarget='~/settings.txt'\nmode='link'\n").unwrap();
    assert!(backups::restore_version(&f.host, token).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"new content after review");
    assert!(!f.host.state_dir.join("backup-restores").exists());
}

#[test]
fn text_review_refuses_other_file_types_and_restore_rechecks_the_saved_bytes() {
    let (f, target, _, backup) = original_file();
    for contents in [b"token = example\n".as_slice(), b"binary\0data", &[0xff]] {
        fs::write(&target, contents).unwrap();
        assert!(backups::review_version(&f.host, backup.clone()).is_err());
        assert_eq!(fs::read(&target).unwrap(), contents);
    }
    fs::write(&target, vec![b'a'; 256 * 1024 + 1]).unwrap();
    assert!(backups::review_version(&f.host, backup.clone()).is_err());
    fs::write(&target, b"ordinary contents").unwrap();
    let approval = backups::review_version(&f.host, backup.clone())
        .unwrap()
        .approve()
        .unwrap();
    fs::write(backup.source(), b"replaced saved contents").unwrap();
    assert!(backups::restore_version(&f.host, approval).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"ordinary contents");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn restore_refuses_added_extended_attributes() {
    let (f, target, _, backup) = original_file();
    let approval = backups::review_version(&f.host, backup.clone())
        .unwrap()
        .approve()
        .unwrap();
    let file = fs::File::open(&target).unwrap();
    rustix::fs::fsetxattr(
        &file,
        "user.dort-test",
        b"keep this attribute",
        rustix::fs::XattrFlags::empty(),
    )
    .unwrap();
    assert!(backups::review_version(&f.host, backup).is_err());
    assert!(backups::restore_version(&f.host, approval).is_err());
    let mut bytes = [0; 30];
    let len = rustix::fs::fgetxattr(&file, "user.dort-test", bytes.as_mut_slice()).unwrap();
    assert_eq!(&bytes[..len], b"keep this attribute");
}

#[test]
fn restore_obeys_the_writer_lock_and_recovery_guards() {
    let (f, target, repo, backup) = original_file();
    let initial = fs::read(&target).unwrap();
    let approval = backups::review_version(&f.host, backup.clone())
        .unwrap()
        .approve()
        .unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    assert!(matches!(
        backups::restore_version(&f.host, approval),
        Err(dort_core::Error::Locked(_))
    ));
    fs::write(f.host.home.join("interrupted.txt"), b"another original").unwrap();
    let mapping = Manifest::parse("schema=1\n[[files]]\nid='interrupted'\nsource='files/interrupted'\ntarget='~/interrupted.txt'\nmode='link'\n").unwrap().files.remove(0);
    let plan =
        planner::plan(planner::observe(&f.host, &repo, &[], Request::Adopt { mapping }).unwrap());
    assert!(
        adoption::execute(
            &f.host,
            &lock,
            adoption::Approval::from_plan(plan).unwrap(),
            |_| Err(dort_core::Error::Invalid("interrupted".into()))
        )
        .is_err()
    );
    drop(lock);
    let approval = backups::review_version(&f.host, backup)
        .unwrap()
        .approve()
        .unwrap();
    assert!(matches!(
        backups::restore_version(&f.host, approval),
        Err(dort_core::Error::RecoveryRequired(_))
    ));
    assert_eq!(fs::read(target).unwrap(), initial);
    assert!(!f.host.state_dir.join("backup-restores").exists());
}

#[test]
fn live_link_review_restores_the_selected_source_and_saves_it_for_the_next_restore() {
    let (f, home, repo, backup) = adopted_file();
    let manifest = repo.join("dort.toml");
    let declared = format!(
        "{}\nlinux = 'files/linux-settings'\n[[files]]\nid='other'\nsource='files/linux-settings'\ntarget='~/other.txt'\nmode='link'\n",
        fs::read_to_string(&manifest).unwrap()
    );
    fs::write(&manifest, &declared).unwrap();
    let source = repo.join("files/linux-settings");
    let fallback = repo.join("files/settings");
    let alias = f.host.home.join("other.txt");
    fs::remove_file(&home).unwrap();
    symlink(&source, &home).unwrap();
    symlink(&source, &alias).unwrap();
    let home_inode = fs::symlink_metadata(&home).unwrap().ino();
    let alias_inode = fs::symlink_metadata(&alias).unwrap().ino();
    let git_index = repo.join(".git/index");
    fs::write(&git_index, b"index marker").unwrap();
    let current = b"edited\r\nwithout trailing newline";
    fs::write(&source, current).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o640)).unwrap();
    let group = fs::metadata(&source).unwrap().gid();

    let review = backups::review_version(&f.host, backup).unwrap();
    assert!(
        matches!(review.destination(), VersionDestination::LinkedSource {
        home_link, path, other_mapped_paths,
    } if *home_link == home && *path == source && other_mapped_paths == std::slice::from_ref(&alias))
    );
    assert_eq!(review.saved().as_bytes(), b"old\r\nsettings\n");
    assert_eq!(review.current().as_bytes(), current);
    assert_eq!(fs::read(&source).unwrap(), current);
    assert!(!f.host.state_dir.join("backup-restores").exists());

    let restored = backups::restore_version(&f.host, review.approve().unwrap()).unwrap();
    assert_eq!(restored.target, source);
    assert_eq!(fs::read(&source).unwrap(), b"old\r\nsettings\n");
    assert_eq!(fs::read(&home).unwrap(), b"old\r\nsettings\n");
    assert_eq!(fs::read(&alias).unwrap(), b"old\r\nsettings\n");
    assert_eq!(fs::read(&restored.saved_current).unwrap(), current);
    assert_eq!(
        fs::metadata(&restored.saved_current).unwrap().mode() & 0o777,
        0o600
    );
    let prior = backups::rebuild(&f.host)
        .unwrap()
        .rows
        .into_iter()
        .find(|row| row.source() == restored.saved_current)
        .unwrap();
    let review = backups::review_version(&f.host, prior.clone()).unwrap();
    assert_eq!(review.target(), source);
    assert_eq!(review.saved().as_bytes(), current);
    backups::restore_version(&f.host, review.approve().unwrap()).unwrap();
    assert_eq!(fs::read(&source).unwrap(), current);
    assert_eq!(fs::metadata(&source).unwrap().mode() & 0o777, 0o640);
    assert_eq!(fs::metadata(&source).unwrap().gid(), group);
    assert_eq!(fs::read_link(&home).unwrap(), source);
    assert_eq!(fs::read_link(&alias).unwrap(), source);
    assert_eq!(fs::symlink_metadata(&home).unwrap().ino(), home_inode);
    assert_eq!(fs::symlink_metadata(&alias).unwrap().ino(), alias_inode);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), declared);
    assert_eq!(fs::read(&git_index).unwrap(), b"index marker");
    assert_eq!(fs::read(&fallback).unwrap(), b"old\r\nsettings\n");

    fs::write(&manifest, declared.replace("linux-settings", "relocated")).unwrap();
    let relocated = repo.join("files/relocated");
    fs::write(&relocated, b"new mapping source").unwrap();
    fs::remove_file(&home).unwrap();
    symlink(&relocated, &home).unwrap();
    assert!(backups::review_version(&f.host, prior.clone()).is_err());
    fs::write(&manifest, b"schema = 1\n").unwrap();
    fs::remove_file(&home).unwrap();
    fs::write(&home, b"now unmanaged").unwrap();
    assert!(backups::review_version(&f.host, prior).is_err());
}

#[test]
fn live_link_restore_rechecks_source_home_link_manifest_and_other_paths() {
    let (f, home, repo, backup) = adopted_file();
    let source = repo.join("files/settings");
    let manifest = repo.join("dort.toml");
    let declared = fs::read_to_string(&manifest).unwrap();
    fs::write(&source, b"edited checkout").unwrap();
    let approve = || {
        backups::review_version(&f.host, backup.clone())
            .unwrap()
            .approve()
            .unwrap()
    };
    let approval = approve();
    fs::write(&source, b"another edit").unwrap();
    assert!(backups::restore_version(&f.host, approval).is_err());

    let approval = approve();
    fs::rename(&home, home.with_extension("previous")).unwrap();
    symlink(&source, &home).unwrap();
    assert!(backups::restore_version(&f.host, approval).is_err());

    let approval = approve();
    let alias = f.host.home.join("another.txt");
    let with_alias = format!(
        "{declared}\n[[files]]\nid='another'\nsource='files/settings'\ntarget='~/another.txt'\nmode='link'\n"
    );
    fs::write(&manifest, &with_alias).unwrap();
    assert!(backups::restore_version(&f.host, approval).is_err());

    let approval = approve();
    symlink(&source, &alias).unwrap();
    assert!(backups::restore_version(&f.host, approval).is_err());
    assert_eq!(fs::read(&source).unwrap(), b"another edit");
    assert_eq!(fs::read_link(&home).unwrap(), source);
    assert_eq!(fs::read_link(&alias).unwrap(), source);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), with_alias);
    assert!(!f.host.state_dir.join("backup-restores").exists());
}

#[test]
fn live_link_review_refuses_wrong_links_unsafe_sources_and_ambiguous_mappings() {
    let (f, home, repo, backup) = adopted_file();
    let source = repo.join("files/settings");
    let manifest = repo.join("dort.toml");
    let declared = fs::read_to_string(&manifest).unwrap();
    let refuse = || assert!(backups::review_version(&f.host, backup.clone()).is_err());
    fs::write(&source, b"edited checkout").unwrap();
    let decoy = f.host.home.join("decoy.txt");
    fs::write(&decoy, b"unrelated content").unwrap();
    for wrong in [&decoy, &format!("{}/", source.display()).into()] {
        fs::remove_file(&home).unwrap();
        symlink(wrong, &home).unwrap();
        refuse();
    }
    fs::remove_file(&home).unwrap();
    symlink(&source, &home).unwrap();
    fs::remove_file(&source).unwrap();
    symlink(&decoy, &source).unwrap();
    refuse();
    fs::remove_file(&source).unwrap();
    fs::write(&source, b"edited checkout").unwrap();
    fs::create_dir(source.parent().unwrap().join(".git")).unwrap();
    refuse();
    fs::remove_dir(source.parent().unwrap().join(".git")).unwrap();
    fs::write(&source, b"token = example\n").unwrap();
    refuse();
    fs::write(&source, b"edited checkout").unwrap();
    fs::write(&manifest, format!("{declared}\n[[files]]\nid='duplicate'\nsource='files/settings'\ntarget='{}'\nmode='link'\n", home.display())).unwrap();
    refuse();
    fs::write(&manifest, format!("{declared}\n[[files]]\nid='generated'\nsource='files/settings'\ntarget='~/generated.txt'\nmode='template'\n")).unwrap();
    refuse();
    fs::write(&manifest, b"schema = 1\n").unwrap();
    refuse();
    assert_eq!(fs::read(&source).unwrap(), b"edited checkout");
    assert_eq!(fs::read(&decoy).unwrap(), b"unrelated content");
    assert!(!f.host.state_dir.join("backup-restores").exists());
}

#[test]
fn live_link_restore_refuses_a_pin_added_after_review() {
    let (f, home, repo, backup) = adopted_file();
    let source = repo.join("files/settings");
    fs::write(&source, b"edited source").unwrap();
    let review = backups::review_version(&f.host, backup.clone()).unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    let id = RepositoryRegistry::register(&f.host, &lock, &repo).unwrap();
    drop(lock);
    let root = dort_core::local::repository_state_path(&f.host, &id).unwrap();
    let pins = root.join("pins");
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&pins).unwrap();
    let commit = "a".repeat(40);
    let oid = "b".repeat(40);
    let digest = "c".repeat(64);
    let target = serde_json::to_string(&home).unwrap();
    let record = format!(
        r#"{{"schema":1,"active":"{commit}","pins":{{"settings":{{"source":"files/settings","target":{target},"blob":{{"oid":"{oid}","executable":false,"size":12,"sha256":"{digest}"}}}}}}}}"#
    );
    let active = pins.join("active.json");
    fs::write(&active, &record).unwrap();
    fs::set_permissions(&active, fs::Permissions::from_mode(0o600)).unwrap();
    let err = backups::restore_version(&f.host, review.approve().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("reserved by a pin"), "{err}");
    let retained = pins
        .join("versions")
        .join(commit)
        .join(format!("{oid}-regular"));
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(retained.parent().unwrap())
        .unwrap();
    fs::write(&retained, b"pin version\n").unwrap();
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o400)).unwrap();
    fs::remove_file(&home).unwrap();
    symlink(&retained, &home).unwrap();
    assert!(backups::review_version(&f.host, backup.clone()).is_err());
    assert_eq!(fs::read(&source).unwrap(), b"edited source");
    assert_eq!(fs::read_link(&home).unwrap(), retained);
    assert_eq!(fs::read(&retained).unwrap(), b"pin version\n");
    assert_eq!(fs::read_to_string(&active).unwrap(), record);
    assert!(!f.host.state_dir.join("backup-restores").exists());

    let alias = f.host.home.join("pinned.txt");
    fs::rename(&home, &alias).unwrap();
    symlink(&source, &home).unwrap();
    let manifest = repo.join("dort.toml");
    let declared = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{declared}\n[[files]]\nid='pinned'\nsource='files/settings'\ntarget='~/pinned.txt'\nmode='link'\n")).unwrap();
    let record = record
        .replace("\"settings\":", "\"pinned\":")
        .replace(&target, &serde_json::to_string(&alias).unwrap());
    fs::write(&active, &record).unwrap();
    let review = backups::review_version(&f.host, backup).unwrap();
    backups::restore_version(&f.host, review.approve().unwrap()).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"old\r\nsettings\n");
    assert_eq!(fs::read_link(&alias).unwrap(), retained);
    assert_eq!(fs::read(&alias).unwrap(), b"pin version\n");
    assert_eq!(fs::read_to_string(&active).unwrap(), record);
}
