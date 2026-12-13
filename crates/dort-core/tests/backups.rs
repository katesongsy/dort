mod support;
use dort_core::{
    Manifest, adoption,
    backups::{self, Capacity, Kind},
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
    let original = f.host.home.join(".settings");
    fs::write(&original, "original settings\n").unwrap();
    let mapping = Manifest::parse("schema=1\n[[files]]\nid='settings'\nsource='files/settings'\ntarget='~/.settings'\nmode='link'\n").unwrap().files.remove(0);
    let plan =
        planner::plan(planner::observe(&f.host, &root, &[], Request::Adopt { mapping }).unwrap());
    adoption::execute(
        &f.host,
        &lock,
        adoption::Approval::from_plan(plan).unwrap(),
        |_| Ok(()),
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
fn catalog_warns_before_a_backup_folder_reaches_its_listing_limit() {
    let f = support::TestHome::new();
    drop(WriterLock::acquire(&f.host).unwrap());
    let repairs = f.host.state_dir.join("manifest-repairs");
    fs::create_dir(&repairs).unwrap();
    fs::set_permissions(&repairs, fs::Permissions::from_mode(0o700)).unwrap();
    for n in 0..3700 {
        fs::write(repairs.join(format!("unrecognized-{n}")), b"keep").unwrap();
    }
    let catalog = backups::catalog(&f.host).unwrap();
    assert_eq!(catalog.capacity, Capacity::NearLimit);
    assert_eq!(catalog.skipped, 0);
    for n in 3700..4097 {
        fs::write(repairs.join(format!("unrecognized-{n}")), b"keep").unwrap();
    }
    let catalog = backups::catalog(&f.host).unwrap();
    assert_eq!(catalog.capacity, Capacity::AtLimit);
    assert_eq!(catalog.skipped, 1);
    assert_eq!(fs::read_dir(repairs).unwrap().count(), 4097);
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
