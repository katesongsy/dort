use super::super::Store as CatalogStore;
use super::*;
use crate::{
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
};
use std::{
    fs as stdfs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    time::Duration,
};

fn setup() -> (tempfile::TempDir, HostContext, String) {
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
    let repo = home.join("repo");
    stdfs::create_dir_all(repo.join(".git")).unwrap();
    stdfs::write(repo.join("dort.toml"), "schema = 1\n").unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    let id = RepositoryRegistry::register(&host, &lock, &repo).unwrap();
    (temp, host, id)
}

fn dir(path: &Path) -> PrivateDir {
    PrivateDir::open(path, true).unwrap().unwrap()
}

fn set_time(path: &Path, saved: Timestamp) {
    stdfs::File::open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::new(saved.0 as u64, saved.1 as u32))
        .unwrap();
}

fn manifest(root: &Path, n: usize, saved: Timestamp, displaced: &str) -> PathBuf {
    let slot = dir(&root.join(format!("{n:064x}")));
    slot.create("before.toml", b"schema=1\n").unwrap();
    slot.create(displaced, b"schema=1\n").unwrap();
    for name in ["before.toml", displaced] {
        set_time(&slot.path.join(name), saved);
    }
    slot.path
}

#[test]
fn older_pages_and_retention_use_bounded_batches() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 0);
    let slots: Vec<_> = (1..=112)
        .map(|i| manifest(&root, i, (800 * DAY + i as i64, 0), "previous-entry.toml"))
        .collect();
    let full = crate::backups::rebuild(&host).unwrap();
    let first = crate::backups::page(&host, None).unwrap();
    let second = crate::backups::page(&host, first.next.as_ref()).unwrap();
    assert_eq!(first.rows.len(), 100);
    assert_eq!(second.rows.len(), 12);
    assert!(second.next.is_none());
    assert_eq!(
        first
            .rows
            .iter()
            .chain(&second.rows)
            .map(|row| row.reference())
            .collect::<Vec<_>>(),
        full.rows
            .iter()
            .map(|row| row.reference())
            .collect::<Vec<_>>()
    );

    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(slots[..64].iter().all(|slot| !slot.exists()));
    assert!(slots[64..].iter().all(|slot| slot.exists()));
    sweep(&host, &lock, &state, today).unwrap();
    assert!(slots[..107].iter().all(|slot| !slot.exists()));
    assert!(slots[107..].iter().all(|slot| slot.exists()));
}

#[test]
fn sweep_keeps_five_and_inclusive_age_boundary_without_counting_damaged_slots() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 42);
    let boundary = (910 * DAY, 42);
    let protected: Vec<_> = (1..=6)
        .map(|i| manifest(&root, i, boundary, "previous-entry.toml"))
        .collect();
    let stale = manifest(&root, 7, (boundary.0, 0), "previous-entry.toml");
    let incomplete = manifest(&root, 8, (1, 0), "replacement.toml");
    let damaged = manifest(&root, 9, (1, 0), "previous-entry.toml");
    let corrupt = damaged.join("previous-entry.toml");
    stdfs::write(&corrupt, "different manifest").unwrap();
    stdfs::File::open(corrupt)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(boundary.0 as u64 + 1))
        .unwrap();
    let unknown = manifest(&root, 10, (1, 0), "previous-entry.toml");
    stdfs::write(unknown.join("unrecognized"), "keep").unwrap();
    let link_slot = root.join(format!("{:064x}", 11));
    symlink(&stale, &link_slot).unwrap();
    let hard_link = manifest(&root, 12, (1, 0), "previous-entry.toml");
    let outside = host.home.join("hardlinked-original");
    stdfs::hard_link(hard_link.join("before.toml"), &outside).unwrap();
    let linked_file = manifest(&root, 13, (1, 0), "previous-entry.toml");
    stdfs::remove_file(linked_file.join("before.toml")).unwrap();
    symlink(&outside, linked_file.join("before.toml")).unwrap();
    let future = manifest(&root, 14, (today.0 + 2 * DAY, 0), "previous-entry.toml");
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(!stale.exists());
    assert!(link_slot.is_symlink());
    assert_eq!(stdfs::read(&outside).unwrap(), b"schema=1\n");
    for path in protected.iter().chain([
        &incomplete,
        &damaged,
        &unknown,
        &hard_link,
        &linked_file,
        &future,
    ]) {
        assert!(path.is_dir(), "{}", path.display());
    }
    sweep(&host, &lock, &state, (today.0 + DAY, today.1)).unwrap();
    assert!(protected[..5].iter().all(|path| path.is_dir()));
    assert!(!protected[5].exists());
}

#[test]
fn exact_template_origin_combines_edit_and_delete_but_protects_unconfirmed_copies() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("template-edits");
    let template = Path::new("templates/one.jinja");
    let other = Path::new("templates/other.jinja");
    let today = (now().0 + 100 * DAY, 0);
    let put = |n: usize, path: &Path, deleted: bool, valid: bool| {
        let slot = dir(&root.join(format!("{n:064x}")));
        slot.create(ORIGIN, &serde_json::to_vec(path).unwrap())
            .unwrap();
        if deleted {
            slot.create("removed", b"template text").unwrap();
        } else {
            slot.create("reviewed-before", b"template text").unwrap();
            slot.create("previous-entry", b"template text").unwrap();
        }
        if valid {
            complete_template(&slot, path, deleted, b"template text");
        }
        slot.path
    };
    let mut versions: Vec<_> = (0..6).map(|n| put(n, template, n % 2 == 0, true)).collect();
    let only_other = put(6, other, true, true);
    let unconfirmed = put(7, template, true, false);
    let wrong_origin = put(8, template, false, true);
    stdfs::write(
        wrong_origin.join(ORIGIN),
        serde_json::to_vec(other).unwrap(),
    )
    .unwrap();
    let damaged = put(9, template, false, true);
    stdfs::write(damaged.join("previous-entry"), b"interrupted edit").unwrap();
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    versions.retain(|path| path.is_dir());
    assert_eq!(versions.len(), 5);
    assert!(
        [only_other, unconfirmed, wrong_origin, damaged]
            .iter()
            .all(|path| path.is_dir())
    );
}

fn ciphertext() -> Vec<u8> {
    let recipient = age::x25519::Identity::generate().to_public();
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .unwrap();
    let mut out = vec![];
    let mut writer = encryptor.wrap_output(&mut out).unwrap();
    writer.write_all(b"test secret").unwrap();
    writer.finish().unwrap();
    out
}

#[test]
fn secret_retention_requires_the_registered_repository_target_and_variant() {
    let (_temp, host, id) = setup();
    let lock = WriterLock::acquire(&host).unwrap();
    let other_repo = host.home.join("other-repo");
    stdfs::create_dir_all(other_repo.join(".git")).unwrap();
    stdfs::write(other_repo.join("dort.toml"), "schema = 1\n").unwrap();
    let other_id = RepositoryRegistry::register(&host, &lock, &other_repo).unwrap();
    let root = dir(&host.state_dir.join("secret-backups"));
    let legacy = format!("sample-{}.age", "a".repeat(64));
    let bytes = ciphertext();
    root.create(&legacy, &bytes).unwrap();
    let a = host.home.join("sample");
    let b = host.home.join("another-target");
    let put = |n: usize, repo: &str, target: &Path, variant, completed: bool| {
        let slot = dir(&root.path.join(format!("sample-{n:064x}")));
        slot.create(CIPHERTEXT, &bytes).unwrap();
        if completed {
            complete_secret(
                &slot,
                SecretOrigin {
                    repository: repo.into(),
                    id: "sample".into(),
                    target: target.into(),
                    variant,
                },
                journal::digest(&bytes),
            );
        }
        slot.path
    };
    let originals: Vec<_> = (0..6)
        .map(|n| put(n, &id, &a, SecretVariant::Repository, true))
        .collect();
    let others = [
        put(6, &id, &a, SecretVariant::Home, true),
        put(7, &id, &b, SecretVariant::Repository, true),
        put(8, &other_id, &a, SecretVariant::Repository, true),
        put(9, &id, &a, SecretVariant::Repository, false),
    ];
    let state = dir(&host.state_dir.join("retired-backups"));
    drop(lock);
    let before = crate::backups::catalog(&host).unwrap();
    assert_eq!(before.rows.len(), 11);
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, (now().0 + 100 * DAY, 0)).unwrap();
    drop(lock);
    assert_eq!(originals.iter().filter(|path| path.is_dir()).count(), 5);
    assert!(others.iter().all(|path| path.is_dir()));
    assert_eq!(stdfs::read(root.path.join(legacy)).unwrap(), bytes);
    let catalog = crate::backups::catalog(&host).unwrap();
    assert_eq!(catalog.rows.len(), 10);
    assert_eq!(catalog.skipped, 0);
    assert!(catalog.rows.iter().all(|row| row.source().is_file()));
}

#[test]
fn changed_slots_are_preserved_and_interrupted_detach_keeps_the_entire_unit() {
    let (_temp, host, id) = setup();
    let root = dir(&repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits"));
    let state = dir(&host.state_dir.join("retired-backups"));
    let path = manifest(&root.path, 1, (10, 0), "previous-entry.toml");
    assert_eq!(crate::backups::page(&host, None).unwrap().rows.len(), 1);
    let unrelated = manifest(&root.path, 2, (20, 0), "previous-entry.toml");
    let lock = WriterLock::acquire(&host).unwrap();
    let open = || root.child(path.file_name().unwrap()).unwrap();
    let inspect_live = || {
        let mut budget = READ_BUDGET;
        verified_version(&open(), Store::Manifests(&id), &mut budget).unwrap()
    };
    let version = inspect_live();
    let outside = host.home.join("keep");
    stdfs::write(&outside, "keep").unwrap();
    stdfs::remove_file(path.join("previous-entry.toml")).unwrap();
    symlink(&outside, path.join("previous-entry.toml")).unwrap();
    assert!(retire(&root, &state, &version.unit, || Ok(())).is_err());
    assert_eq!(stdfs::read(&outside).unwrap(), b"keep");
    assert!(path.join("previous-entry.toml").is_symlink());
    stdfs::remove_file(path.join("previous-entry.toml")).unwrap();
    open().create("previous-entry.toml", b"schema=1\n").unwrap();
    let version = inspect_live();
    super::super::work::Work::slot(&path)
        .reserve(&host)
        .unwrap();
    assert!(retire(&root, &state, &version.unit, || Err(unsafe_slot())).is_err());
    assert!(!path.exists());
    drop(lock);
    let page = crate::backups::page(&host, None).unwrap();
    assert!(page.rows.is_empty());
    assert!(!page.stale);
    assert!(unrelated.is_dir());
    let retired = stdfs::read_dir(&state.path)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for name in ["before.toml", "previous-entry.toml"] {
        assert_eq!(stdfs::read(retired.join(name)).unwrap(), b"schema=1\n");
    }
}

fn manifest_sweep(indexed: bool) -> (Vec<bool>, Option<bool>) {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 42);
    let paths: Vec<_> = (1..=12)
        .map(|n| manifest(&root, n, ((800 + n as i64) * DAY, 0), "previous-entry.toml"))
        .collect();
    if indexed {
        crate::backups::rebuild(&host).unwrap();
    }
    let orphan = indexed.then(|| manifest(&root, 20, (1, 0), "previous-entry.toml"));
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    (
        paths.iter().map(|path| path.is_dir()).collect(),
        orphan.map(|path| path.is_dir()),
    )
}

#[test]
fn index_sweep_retires_same_set_as_full_scan_and_leaves_orphans() {
    let (scanned, _) = manifest_sweep(false);
    let expected: Vec<_> = (1..=12).map(|n| n >= 8).collect();
    assert_eq!(scanned, expected);
    let (indexed, orphan) = manifest_sweep(true);
    assert_eq!(indexed, expected);
    assert_eq!(orphan, Some(true));
}

#[test]
fn index_sweep_skips_corrupt_candidate_and_keeps_its_row() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 0);
    let saved = |n: usize| (100 * DAY + n as i64, 0);
    let paths: Vec<_> = (1..=7)
        .map(|n| manifest(&root, n, saved(n), "previous-entry.toml"))
        .collect();
    let corrupt = &paths[0];
    for name in ["before.toml", "previous-entry.toml"] {
        let file = corrupt.join(name);
        stdfs::write(&file, b"not a manifest\n").unwrap();
        set_time(&file, saved(1));
    }
    crate::backups::rebuild(&host).unwrap();
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Manifest, Some(&id))
        .unwrap();
    assert_eq!(rows.len(), 7);
    assert!(rows.iter().any(|row| row.slot == *corrupt));
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(corrupt.is_dir());
    assert!(!paths[1].exists());
    assert!(paths[2..].iter().all(|path| path.is_dir()));
    drop(lock);
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Manifest, Some(&id))
        .unwrap();
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().any(|row| row.slot == *corrupt));
    assert!(!rows.iter().any(|row| row.slot == paths[1]));
}

#[test]
fn index_sweep_keeps_slot_whose_saved_timestamp_changed() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 0);
    let saved = |n: usize| (100 * DAY + n as i64, 0);
    let paths: Vec<_> = (1..=7)
        .map(|n| manifest(&root, n, saved(n), "previous-entry.toml"))
        .collect();
    crate::backups::rebuild(&host).unwrap();
    let moved = &paths[0];
    for name in ["before.toml", "previous-entry.toml"] {
        set_time(&moved.join(name), today);
    }
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(moved.is_dir());
    assert!(!paths[1].exists());
    assert!(paths[2..].iter().all(|path| path.is_dir()));
}

#[test]
fn retention_waits_for_explicit_repair_of_legacy_dirty_catalog() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 0);
    let paths: Vec<_> = (1..=7)
        .map(|n| manifest(&root, n, (100 * DAY + n as i64, 0), "previous-entry.toml"))
        .collect();
    crate::backups::rebuild(&host).unwrap();
    let recent = &paths[6];
    for name in ["before.toml", "previous-entry.toml"] {
        set_time(&recent.join(name), today);
    }
    let orphan = manifest(&root, 8, (50 * DAY, 0), "previous-entry.toml");
    dir(&host.state_dir)
        .create("backup-index-pending", b"repair")
        .unwrap();
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(orphan.is_dir());
    assert!(paths.iter().all(|path| path.is_dir()));
    drop(lock);
    let warm = crate::backups::page(&host, None).unwrap();
    assert!(warm.stale);
    assert_eq!(warm.rows.len(), paths.len());
    let repaired = crate::backups::rebuild(&host).unwrap();
    assert!(!repaired.stale);
    assert_eq!(repaired.rows.len(), paths.len() + 1);
    assert!(orphan.is_dir());
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(recent.is_dir());
    assert!(!orphan.exists());
    assert!(!paths[0].exists());
    assert!(!paths[1].exists());
    assert!(paths[2..].iter().all(|path| path.is_dir()));
}

#[test]
fn interrupted_backup_write_defers_cleanup() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 0);
    for n in 1..=7 {
        manifest(&root, n, (100 * DAY + n as i64, 0), "previous-entry.toml");
    }
    crate::backups::rebuild(&host).unwrap();
    let orphan = manifest(&root, 8, (50 * DAY, 0), "previous-entry.toml");
    let state_dir = PrivateDir::open(&host.state_dir, false).unwrap().unwrap();
    state_dir
        .create("backup-index-pending", b"writing")
        .unwrap();
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    assert!(crate::backups::page(&host, None).unwrap().stale);
    sweep(&host, &lock, &state, today).unwrap();
    assert!(orphan.is_dir());
}

#[test]
fn index_sweep_groups_template_edits_and_deletes() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("template-edits");
    let template = Path::new("templates/one.jinja");
    let other = Path::new("templates/other.jinja");
    let put = |n: usize, path: &Path, deleted: bool| {
        let slot = dir(&root.join(format!("{n:064x}")));
        slot.create(ORIGIN, &serde_json::to_vec(path).unwrap())
            .unwrap();
        if deleted {
            slot.create("removed", b"template text").unwrap();
        } else {
            slot.create("reviewed-before", b"template text").unwrap();
            slot.create("previous-entry", b"template text").unwrap();
        }
        assert!(complete_template(&slot, path, deleted, b"template text"));
        slot.path
    };
    let versions: Vec<_> = (0..6).map(|n| put(n, template, n % 2 == 0)).collect();
    let only_other = put(6, other, true);
    crate::backups::rebuild(&host).unwrap();
    let store = CatalogStore::open(&host, false).unwrap().unwrap();
    let rows = store.slots(SlotKind::Template, Some(&id)).unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(
        rows.iter()
            .filter(|row| row.key
                == VersionKey::Template {
                    repository: id.clone(),
                    path: template.into(),
                })
            .count(),
        6
    );
    drop(store);
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, (now().0 + 100 * DAY, 0)).unwrap();
    assert_eq!(versions.iter().filter(|path| path.is_dir()).count(), 5);
    assert!(only_other.is_dir());
}

#[test]
fn index_sweep_keeps_future_dated_versions_and_version_floor() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let today = (1000 * DAY, 42);
    let boundary = (910 * DAY, 42);
    let past: Vec<_> = (1..=6)
        .map(|n| manifest(&root, n, boundary, "previous-entry.toml"))
        .collect();
    let future = manifest(&root, 7, (today.0 + 2 * DAY, 0), "previous-entry.toml");
    crate::backups::rebuild(&host).unwrap();
    let state = dir(&host.state_dir.join("retired-backups"));
    let lock = WriterLock::acquire(&host).unwrap();
    sweep(&host, &lock, &state, today).unwrap();
    assert!(past.iter().all(|path| path.is_dir()));
    assert!(future.is_dir());
    sweep(&host, &lock, &state, (today.0 + DAY, today.1)).unwrap();
    assert!(past[..5].iter().all(|path| path.is_dir()));
    assert!(!past[5].exists());
    assert!(future.is_dir());
}

const V1_SCHEMA: &str = "
    CREATE TABLE backups (
        path TEXT PRIMARY KEY,
        id TEXT NOT NULL,
        kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 4),
        context TEXT NOT NULL,
        modified_seconds INTEGER NOT NULL,
        modified_nanos INTEGER NOT NULL,
        fingerprint TEXT NOT NULL,
        parents TEXT NOT NULL,
        expected TEXT,
        repository_id TEXT,
        transaction_id TEXT,
        availability INTEGER NOT NULL DEFAULT 0 CHECK(availability BETWEEN 0 AND 2),
        CHECK((repository_id IS NULL) = (transaction_id IS NULL))
    ) STRICT;
    CREATE INDEX backups_id ON backups(id);
    CREATE INDEX backups_order ON backups(modified_seconds DESC, modified_nanos DESC, path)
        WHERE availability = 0;
    CREATE INDEX backups_journal ON backups(repository_id, transaction_id);
    CREATE INDEX backups_detached ON backups(availability) WHERE availability != 0;
    CREATE TABLE catalog_meta (
        singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
        skipped INTEGER NOT NULL CHECK(skipped >= 0),
        capacity INTEGER NOT NULL CHECK(capacity BETWEEN 0 AND 2)
    ) STRICT;
";

fn write_catalog_version(host: &HostContext, version: i32, schema: Option<&str>) {
    let path = host.state_dir.join("state.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP TABLE IF EXISTS backups;
         DROP TABLE IF EXISTS catalog_meta;
         DROP TABLE IF EXISTS retention_slots;
         DROP TABLE IF EXISTS backup_counts;",
    )
    .unwrap();
    if let Some(schema) = schema {
        db.execute_batch(schema).unwrap();
        db.execute("INSERT INTO catalog_meta VALUES (1, 0, 0)", [])
            .unwrap();
    }
    db.execute(
        "INSERT INTO state_components VALUES ('backups', ?1)
         ON CONFLICT(component) DO UPDATE SET version = excluded.version",
        [version],
    )
    .unwrap();
    drop(db);
}

#[test]
fn v1_catalog_migrates_and_rebuild_indexes_retention_slots() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let paths: Vec<_> = (1..=2)
        .map(|n| manifest(&root, n, (10 + n as i64, 0), "previous-entry.toml"))
        .collect();
    write_catalog_version(&host, 1, Some(V1_SCHEMA));
    assert!(CatalogStore::open(&host, false).unwrap().is_none());
    let store = CatalogStore::open(&host, true).unwrap().unwrap();
    assert!(store.summary().unwrap().is_none());
    assert!(store.retention_empty().unwrap());
    assert!(store.slots(SlotKind::Manifest, None).unwrap().is_empty());
    drop(store);
    assert!(CatalogStore::open(&host, false).unwrap().is_some());
    let catalog = crate::backups::rebuild(&host).unwrap();
    assert_eq!(catalog.rows.len(), 2);
    let store = CatalogStore::open(&host, false).unwrap().unwrap();
    let rows = store.slots(SlotKind::Manifest, Some(&id)).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.key == VersionKey::Manifest(id.clone()))
    );
    for path in &paths {
        let row = rows.iter().find(|row| row.slot == *path).unwrap();
        assert!(valid_timestamp(row.saved));
    }
}

#[test]
fn upgrading_a_warm_v3_catalog_keeps_indexed_copies_without_scanning() {
    let (_temp, host, id) = setup();
    let root = repository_state_path(&host, &id)
        .unwrap()
        .join("manifest-edits");
    let indexed = manifest(&root, 1, (1, 0), "previous-entry.toml");
    let page = crate::backups::page(&host, None).unwrap();
    let reference = page.rows[0].reference();
    let (db, _) = crate::state_db::shared(&host, true).unwrap().unwrap();
    db.execute_batch(
        "DROP TRIGGER backup_search_delete; DROP TABLE backup_search; DROP TABLE backup_documents;
         DROP TABLE backup_work; UPDATE state_components SET version = 3 WHERE component = 'backups'",
    )
    .unwrap();
    drop(db);
    let unindexed = manifest(&root, 2, (2, 0), "previous-entry.toml");

    let upgraded = crate::backups::page(&host, None).unwrap();
    assert!(!upgraded.stale);
    assert_eq!(upgraded.rows.len(), 1);
    assert_eq!(upgraded.rows[0].reference(), reference);
    let query = crate::search::Query::parse("manifest").unwrap().unwrap();
    let found = crate::backups::search(&host, &query, None).unwrap();
    assert_eq!(found.rows.len(), 1);
    assert_eq!(found.rows[0].reference(), reference);
    assert!(indexed.is_dir());
    assert!(unindexed.is_dir());
}

#[test]
fn unsupported_catalog_version_is_invalid() {
    let (_temp, host, _id) = setup();
    write_catalog_version(&host, 99, None);
    assert!(CatalogStore::open(&host, false).is_err());
    assert!(CatalogStore::open(&host, true).is_err());
}

#[test]
fn rebuild_excludes_manifest_repair_slots_from_retention_index() {
    let (_temp, host, _id) = setup();
    let repairs = host.state_dir.join("manifest-repairs");
    let slot = dir(&repairs.join(format!("{:064x}", 1)));
    slot.create("before.toml", b"schema=1\n").unwrap();
    slot.create("previous-entry.toml", b"schema=1\n").unwrap();
    for name in ["before.toml", "previous-entry.toml"] {
        set_time(&slot.path.join(name), (10, 0));
    }
    crate::backups::rebuild(&host).unwrap();
    let store = CatalogStore::open(&host, false).unwrap().unwrap();
    assert!(store.slots(SlotKind::Manifest, None).unwrap().is_empty());
}

#[test]
fn manifest_edit_push_records_retention_slot() {
    let (_temp, host, id) = setup();
    let repo = host.home.join("repo");
    let change = crate::manifest_edit::Change::Profile {
        old: None,
        new: Some(crate::manifest_edit::Profile {
            name: "work".into(),
            default: true,
            macos: true,
            linux: false,
        }),
    };
    crate::manifest_edit::Preview::prepare(&host, &repo, &change)
        .unwrap()
        .approve()
        .execute(&host)
        .unwrap();
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Manifest, Some(&id))
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, VersionKey::Manifest(id.clone()));
    assert!(
        rows[0].slot.starts_with(
            repository_state_path(&host, &id)
                .unwrap()
                .join("manifest-edits")
        )
    );
    assert!(valid_timestamp(rows[0].saved));
}

#[test]
fn template_edit_and_delete_push_record_retention_slots() {
    let (_temp, host, id) = setup();
    let repo = host.home.join("repo");
    stdfs::create_dir_all(repo.join("templates")).unwrap();
    stdfs::write(repo.join("templates/one.jinja"), "hello\n").unwrap();
    let template = Path::new("templates/one.jinja");
    let key = VersionKey::Template {
        repository: id.clone(),
        path: template.into(),
    };
    let source = crate::template_files::show(&host, &repo, template).unwrap();
    crate::template_files::Preview::prepare(
        &host,
        &repo,
        crate::template_files::Change::Edit(source),
        "updated\n".into(),
    )
    .unwrap()
    .approve()
    .execute(&host)
    .unwrap();
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Template, Some(&id))
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, key);
    let first = rows[0].slot.clone();
    let source = crate::template_files::show(&host, &repo, template).unwrap();
    crate::template_files::Preview::prepare(
        &host,
        &repo,
        crate::template_files::Change::Delete(source),
        String::new(),
    )
    .unwrap()
    .approve()
    .execute(&host)
    .unwrap();
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Template, Some(&id))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.key == key));
    assert!(rows.iter().any(|row| row.slot == first));
    assert!(rows.iter().any(|row| row.slot != first));
}

#[test]
fn secret_backup_push_records_retention_slots() {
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
    let repo = home.join("repo");
    stdfs::create_dir_all(repo.join(".git")).unwrap();
    stdfs::write(
        repo.join("dort.toml"),
        "schema = 1\n[[secrets]]\nid = 'sample'\ntarget = '~/.sample'\n",
    )
    .unwrap();
    let lock = WriterLock::acquire(&host).unwrap();
    let id = RepositoryRegistry::register(&host, &lock, &repo).unwrap();
    drop(lock);
    crate::secrets::init(&host).unwrap();
    crate::secrets::add_recipient(&host, &repo, None).unwrap();
    let target = host.home.join(".sample");
    stdfs::write(&target, b"old secret").unwrap();
    stdfs::set_permissions(&target, stdfs::Permissions::from_mode(0o644)).unwrap();
    crate::secrets::PreparedSecretEdit::prepare_import(&host, &repo, "sample")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    stdfs::write(&target, b"new secret").unwrap();
    stdfs::set_permissions(&target, stdfs::Permissions::from_mode(0o644)).unwrap();
    crate::secrets::PreparedSecretDeployment::prepare(&host, &repo, "sample")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    crate::secrets::removal::Preview::prepare(&host, &repo, "sample")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let rows = CatalogStore::open(&host, false)
        .unwrap()
        .unwrap()
        .slots(SlotKind::Secret, None)
        .unwrap();
    assert_eq!(rows.len(), 2);
    let origin = |variant| {
        VersionKey::Secret(SecretOrigin {
            repository: id.clone(),
            id: "sample".into(),
            target: target.clone(),
            variant,
        })
    };
    assert!(
        rows.iter()
            .any(|row| row.key == origin(SecretVariant::Home))
    );
    assert!(
        rows.iter()
            .any(|row| row.key == origin(SecretVariant::Repository))
    );
}
