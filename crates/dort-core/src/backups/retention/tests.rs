use super::*;
use crate::{
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
};
use std::{fs as stdfs, io::Write, os::unix::fs::symlink, time::Duration};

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

fn manifest(root: &Path, n: usize, saved: Timestamp, displaced: &str) -> PathBuf {
    let slot = dir(&root.join(format!("{n:064x}")));
    slot.create("before.toml", b"schema=1\n").unwrap();
    slot.create(displaced, b"schema=1\n").unwrap();
    for name in ["before.toml", displaced] {
        stdfs::File::open(slot.path.join(name))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::new(saved.0 as u64, saved.1 as u32))
            .unwrap();
    }
    slot.path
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
    sweep(&host, &state, today).unwrap();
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
    sweep(&host, &state, (today.0 + DAY, today.1)).unwrap();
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
    sweep(&host, &state, today).unwrap();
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
    sweep(&host, &state, (now().0 + 100 * DAY, 0)).unwrap();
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
    let (_temp, host, _id) = setup();
    let root = dir(&host.state_dir.join("fixtures"));
    let state = dir(&host.state_dir.join("retired-backups"));
    let path = manifest(&root.path, 1, (10, 0), "previous-entry.toml");
    let open = || root.child(path.file_name().unwrap()).unwrap();
    let inspect_live = || {
        let mut budget = READ_BUDGET;
        verified_version(&open(), Store::Manifests("test"), &mut budget).unwrap()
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
    assert!(retire(&root, &state, &version.unit, || Err(unsafe_slot())).is_err());
    assert!(!path.exists());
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
