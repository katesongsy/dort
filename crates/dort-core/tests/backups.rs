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
    assert!(backups::review_version(&f.host, row.clone()).is_err());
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
fn catalog_repairs_an_interrupted_write_on_open() {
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

    let catalog = backups::catalog(&f.host).unwrap();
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

fn original_file() -> (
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
    assert!(backups::review_version(&f.host, backup.clone()).is_err());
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
    let catalog_path = f.host.state_dir.join("backup-catalog.sqlite3");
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
        Err(dort_core::Error::Locked)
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
