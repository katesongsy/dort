mod support;
use dort_core::{
    Error, Result,
    backups::{self, Availability, Index, Kind},
    generated::{
        Deployment, DriftStatus, Preview, Update, UpdateAction, UpdateOutcome, pending_update,
        recover_update,
    },
    local::{LocalConfig, RepositoryRegistry, repository_state_path},
    state::WriterLock,
};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use support::TestHome;

const FILE: &str = r#"
[[files]]
id = "settings"
mode = "template"
source = "settings.tmpl"
target = "~/app/settings"
inputs = { theme = "青" }
"#;
const SOURCE: &[u8] = "  theme={{ theme }}\t\r\n next=\\value\0".as_bytes();
const RENDERED: &[u8] = "  theme=青\t\r\n next=\\value\0".as_bytes();

struct Fixture {
    home: TestHome,
    repo: PathBuf,
    folder: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let home = TestHome::new();
        let repo = home.repository("repo");
        let folder = home.host.home.join("app");
        fs::create_dir(&folder).unwrap();
        let f = Self { home, repo, folder };
        f.manifest(&format!("schema = 1\n{FILE}"));
        fs::write(f.repo.join("settings.tmpl"), SOURCE).unwrap();
        let lock = WriterLock::acquire(&f.home.host).unwrap();
        RepositoryRegistry::register(&f.home.host, &lock, &f.repo).unwrap();
        f
    }
    fn manifest(&self, text: &str) {
        fs::write(self.repo.join("dort.toml"), text).unwrap();
    }
    fn prepare(&self) -> Result<Deployment> {
        Deployment::prepare(&self.home.host, None, "settings", &[])
    }
    fn update(&self) -> Result<Update> {
        Update::prepare(&self.home.host, None, "settings", &[])
    }
    fn blocked(&self) -> String {
        let Err(Error::Invalid(reason)) = self.prepare() else {
            panic!("expected deployment to be blocked");
        };
        reason
    }
    fn destination(&self) -> PathBuf {
        self.folder.join("settings")
    }
    fn status(&self) -> DriftStatus {
        Preview::prepare(&self.home.host, &self.repo, "settings")
            .unwrap()
            .drift_status
            .unwrap()
    }
    fn deploy(&self) {
        let published = self.prepare().unwrap().approve().execute().unwrap();
        assert!(published.record_warning.is_none());
    }
    fn records(&self) -> PathBuf {
        let local = LocalConfig::load(&self.home.host).unwrap();
        repository_state_path(&self.home.host, local.active_repository.as_deref().unwrap())
            .unwrap()
            .join("generated")
    }
}

#[test]
fn review_and_cancel_write_nothing_then_approval_writes_exact_bytes_and_mode() {
    for (extra, label, mode) in [("", "0600", 0o600), ("permissions = '0644'", "0644", 0o644)] {
        let f = Fixture::new();
        f.manifest(&format!("schema = 1\n{FILE}{extra}\n"));
        let canceled = f.prepare().unwrap();
        assert_eq!(canceled.review().repository, f.repo);
        assert_eq!(canceled.review().destination, f.destination());
        assert_eq!(canceled.review().permissions, label);
        assert_eq!(canceled.review().rendered.as_bytes(), RENDERED);
        drop(canceled);
        assert!(!f.records().exists());
        assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
        let result = f.prepare().unwrap().approve().execute().unwrap();
        assert_eq!(result.destination, f.destination());
        assert!(result.directory_synced);
        assert_eq!(fs::read(&result.destination).unwrap(), RENDERED);
        assert_eq!(
            fs::metadata(&result.destination)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            mode
        );
        assert!(f.blocked().contains("already exists"));
        assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 1);
    }
}

#[test]
fn drift_distinguishes_proposed_changes_from_local_edits_permissions_and_deletion() {
    let f = Fixture::new();
    assert_eq!(f.status(), DriftStatus::Missing);
    assert!(!f.records().exists());
    f.deploy();
    assert_eq!(f.status(), DriftStatus::UpToDate);
    f.manifest(&format!("schema = 1\n{FILE}permissions = '0600'\n"));
    assert_eq!(f.status(), DriftStatus::UpToDate);
    f.manifest(&format!("schema = 1\n{FILE}permissions = '0644'\n"));
    assert_eq!(f.status(), DriftStatus::UpdateAvailable);
    let path = f.destination();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(f.status(), DriftStatus::LocalPermissionsChanged);
    fs::write(f.repo.join("settings.tmpl"), "changed").unwrap();
    fs::write(&path, "changed").unwrap();
    assert_eq!(f.status(), DriftStatus::LocallyEditedAndPermissionsChanged);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(f.status(), DriftStatus::LocallyEdited);
    fs::write(&path, RENDERED).unwrap();
    assert_eq!(f.status(), DriftStatus::UpdateAvailable);
    fs::remove_file(&path).unwrap();
    assert_eq!(f.status(), DriftStatus::LocallyDeleted);
    let missing = f.blocked();
    assert!(
        missing.contains("The previously deployed file"),
        "{missing}"
    );
    assert!(missing.contains("Review recreation"), "{missing}");
    fs::remove_dir(&f.folder).unwrap();
    assert_eq!(f.status(), DriftStatus::MissingParent);
    let missing_folder = f.blocked();
    assert!(
        missing_folder.contains("Destination folder"),
        "{missing_folder}"
    );
    assert!(missing_folder.contains("Create it"), "{missing_folder}");
    assert!(
        !missing_folder.contains("Review recreation"),
        "{missing_folder}"
    );
}

#[test]
fn reviewed_update_publishes_exact_bytes_and_mode_and_keeps_the_old_inode() {
    for proposed in [RENDERED, b" next=update\x00\r\n"] {
        let f = Fixture::new();
        f.deploy();
        let old = fs::metadata(f.destination()).unwrap();
        if proposed != RENDERED {
            fs::write(f.repo.join("settings.tmpl"), proposed).unwrap();
        }
        f.manifest(&format!("schema = 1\n{FILE}permissions = '0644'\n"));
        assert_eq!(f.status(), DriftStatus::UpdateAvailable);
        let update = f.update().unwrap();
        let view = update.review();
        assert_eq!(view.repository, f.repo);
        assert_eq!(view.deployed, RENDERED);
        assert_eq!(view.deployed_permissions.as_deref(), Some("0600"));
        assert_eq!(view.proposed.as_bytes(), proposed);
        assert_eq!(view.proposed_permissions, "0644");
        drop(update);
        assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 1);

        let UpdateOutcome::Updated { location } = f.update().unwrap().approve().execute().unwrap()
        else {
            panic!("expected completed update");
        };
        assert_eq!(fs::read(&location.destination).unwrap(), proposed);
        assert_eq!(
            fs::metadata(&location.destination).unwrap().mode() & 0o7777,
            0o644
        );
        assert_eq!(fs::read(&location.artifact).unwrap(), RENDERED);
        let retained = fs::metadata(&location.artifact).unwrap();
        assert_eq!((retained.dev(), retained.ino()), (old.dev(), old.ino()));
        assert_eq!(retained.mode() & 0o7777, 0o600);
        assert_eq!(
            fs::metadata(location.artifact.parent().unwrap())
                .unwrap()
                .mode()
                & 0o7777,
            0o700
        );
        assert_eq!(f.status(), DriftStatus::UpToDate);
        assert!(pending_update(&f.home.host).unwrap().is_none());
        assert!(recover_update(&f.home.host).unwrap().is_none());
        assert!(f.update().is_err());

        fs::write(f.repo.join("settings.tmpl"), b"third generation").unwrap();
        let UpdateOutcome::Updated { location: next } =
            f.update().unwrap().approve().execute().unwrap()
        else {
            panic!("expected second update");
        };
        assert_eq!(fs::read(&next.artifact).unwrap(), proposed);
        assert_eq!(fs::read(&location.artifact).unwrap(), RENDERED);
        assert_eq!(f.status(), DriftStatus::UpToDate);
    }
}

#[test]
fn shared_state_recovers_current_and_archived_generated_copies() {
    let f = Fixture::new();
    f.deploy();
    let mut copies = Vec::new();
    for next in [b"second generation".as_slice(), b"third generation"] {
        let expected = fs::read(f.destination()).unwrap();
        fs::write(f.repo.join("settings.tmpl"), next).unwrap();
        let UpdateOutcome::Updated { location } = f.update().unwrap().approve().execute().unwrap()
        else {
            panic!("expected completed update");
        };
        let backup = backups::catalog(&f.home.host)
            .unwrap()
            .rows
            .into_iter()
            .find(|row| row.kind() == Kind::Generated && row.source() == location.artifact)
            .unwrap();
        copies.push((backup.reference(), expected));
    }

    let mut other = f.home.host.clone();
    other.config_dir = f.home.host.home.join("other-config");
    let root = f.home.repository("other-repository");
    let lock = WriterLock::acquire(&other).unwrap();
    RepositoryRegistry::register(&other, &lock, &root).unwrap();
    drop(lock);
    support::reset_backup_catalog(&other);
    let index = Index::open(&other).unwrap();
    for (i, (reference, expected)) in copies.iter().enumerate() {
        assert_eq!(index.status(reference).unwrap(), Availability::Available);
        let backup = index.lookup(reference).unwrap().unwrap();
        assert_eq!(backup.context(), f.destination().to_str().unwrap());
        let target = other.home.join(format!("prior-generated-{i}"));
        let review = backups::preview(&other, backup, &target).unwrap();
        backups::copy(&other, review.approve()).unwrap();
        assert_eq!(&fs::read(&target).unwrap(), expected);
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o600);
    }
    assert_eq!(fs::read(f.destination()).unwrap(), b"third generation");

    let archive = f.records().with_file_name("generated-copies");
    let receipt = fs::read_dir(archive)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::set_permissions(receipt, fs::Permissions::from_mode(0o644)).unwrap();
    backups::rebuild(&other).unwrap();
    let index = Index::open(&other).unwrap();
    let (archived, bytes) = &copies[0];
    assert_eq!(index.status(archived).unwrap(), Availability::Missing);
    assert_eq!(&fs::read(&archived.path).unwrap(), bytes);
    assert_eq!(index.status(&copies[1].0).unwrap(), Availability::Available);
}

#[test]
fn only_tracked_current_files_can_be_updated_and_same_bytes_do_not_make_a_stale_inode_current() {
    let f = Fixture::new();
    assert!(f.update().is_err());
    fs::write(f.destination(), RENDERED).unwrap();
    assert!(f.update().is_err());
    fs::remove_file(f.destination()).unwrap();
    f.deploy();
    assert!(f.update().is_err());
    fs::write(f.repo.join("settings.tmpl"), b"new recipe").unwrap();
    let approval = f.update().unwrap().approve();
    let sibling = f.folder.join("local-temp");
    fs::write(&sibling, RENDERED).unwrap();
    fs::set_permissions(&sibling, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(sibling, f.destination()).unwrap();
    assert!(matches!(approval.execute(), Err(Error::Invalid(_))));
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 1);
    assert_eq!(fs::read(f.destination()).unwrap(), RENDERED);

    let approval = f.update().unwrap().approve();
    fs::write(f.repo.join("settings.tmpl"), b"changed since review").unwrap();
    assert!(matches!(approval.execute(), Err(Error::Invalid(_))));
    fs::set_permissions(f.destination(), fs::Permissions::from_mode(0o640)).unwrap();
    assert!(f.update().is_err());
    fs::write(f.destination(), b"locally edited").unwrap();
    assert!(f.update().is_err());
    fs::remove_file(f.destination()).unwrap();
    assert!(f.update().is_err());
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
}

#[test]
fn receipt_scope_uses_the_repository_mapping_id_and_normalized_destination() {
    let f = Fixture::new();
    fs::write(f.destination(), RENDERED).unwrap();
    assert_eq!(f.status(), DriftStatus::UnrecordedExisting);
    assert!(f.blocked().contains("already exists"));
    fs::remove_file(f.destination()).unwrap();
    f.deploy();
    let absolute_alias = format!("{}//app/settings/", f.home.host.home.display());
    f.manifest(&format!(
        "schema = 1\n{}",
        FILE.replace("~/app/settings", &absolute_alias)
    ));
    assert_eq!(f.status(), DriftStatus::UpToDate);
    let unrelated_repo = f.home.repository("unregistered");
    fs::copy(f.repo.join("dort.toml"), unrelated_repo.join("dort.toml")).unwrap();
    fs::write(unrelated_repo.join("settings.tmpl"), SOURCE).unwrap();
    for register in [false, true] {
        if register {
            let lock = WriterLock::acquire(&f.home.host).unwrap();
            RepositoryRegistry::register(&f.home.host, &lock, &unrelated_repo).unwrap();
        }
        let unrelated = Preview::prepare(&f.home.host, &unrelated_repo, "settings").unwrap();
        assert_eq!(
            unrelated.drift_status,
            Some(DriftStatus::UnrecordedExisting)
        );
    }
    f.manifest(&format!(
        "schema = 1\n{}",
        FILE.replace("id = \"settings\"", "id = \"other\"")
    ));
    let other = Preview::prepare(&f.home.host, &f.repo, "other").unwrap();
    assert_eq!(other.drift_status, Some(DriftStatus::UnrecordedExisting));
    f.manifest(&format!(
        "schema = 1\n{}",
        FILE.replace("~/app/settings", "~/app/elsewhere")
    ));
    assert_eq!(f.status(), DriftStatus::Missing);
}

#[test]
fn drift_fails_closed_for_replacements_sensitive_content_and_unreadable_or_large_files() {
    let f = Fixture::new();
    f.deploy();
    let path = f.destination();
    fs::write(&path, "token=do-not-report-this").unwrap();
    assert_eq!(f.status(), DriftStatus::Unsafe);
    let json = serde_json::to_string(&Preview::prepare(&f.home.host, &f.repo, "settings").unwrap())
        .unwrap();
    assert!(!json.contains("do-not-report-this") && !json.contains("sha256"));
    fs::write(&path, vec![b'x'; 128 * 1024 + 1]).unwrap();
    assert_eq!(f.status(), DriftStatus::Unverifiable);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(f.status(), DriftStatus::Unverifiable);
    fs::remove_file(&path).unwrap();
    let credential = f.home.host.home.join(".netrc");
    fs::write(&credential, b"private").unwrap();
    symlink(&credential, &path).unwrap();
    assert_eq!(f.status(), DriftStatus::Unsafe);
    fs::remove_file(&path).unwrap();
    fs::hard_link(&credential, &path).unwrap();
    assert_eq!(f.status(), DriftStatus::Unsafe);
    fs::remove_file(&path).unwrap();
    f.manifest(&format!(
        "schema = 1\n{}",
        FILE.replace("~/app/settings", "~/.netrc")
    ));
    assert_eq!(f.status(), DriftStatus::Unsafe);
    assert_eq!(fs::read(&credential).unwrap(), b"private");
}

#[test]
fn unrecorded_replacement_retains_the_exact_file_and_records_the_deployment() {
    let f = Fixture::new();
    let path = f.destination();
    let old = b"unrecorded local \xff\tbytes\r\n";
    fs::write(&path, old).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let inode = fs::metadata(&path).unwrap().ino();
    assert_eq!(f.status(), DriftStatus::UnrecordedExisting);
    assert!(f.blocked().contains("already exists"));
    for action in [UpdateAction::Update, UpdateAction::Recreate] {
        assert!(
            Update::prepare_action(&f.home.host, None, "settings", &[], action).is_err(),
            "{action:?}"
        );
    }

    let update =
        Update::prepare_action(&f.home.host, None, "settings", &[], UpdateAction::Replace).unwrap();
    let view = update.review();
    assert_eq!(view.detected, DriftStatus::UnrecordedExisting);
    assert_eq!(view.deployed, old);
    assert_eq!(view.deployed_permissions.as_deref(), Some("0640"));
    assert_eq!(view.recorded_permissions, None);
    assert_eq!(view.proposed.as_bytes(), RENDERED);
    assert_eq!(view.proposed_permissions, "0600");
    let retained = view.retained.clone().unwrap();
    assert!(!retained.exists());
    let UpdateOutcome::Updated { location } = update.approve().execute().unwrap() else {
        panic!("expected completed replacement");
    };
    assert_eq!(location.action, UpdateAction::Replace);
    assert_eq!(location.artifact, retained);
    assert_eq!(fs::read(&retained).unwrap(), old);
    let retained_meta = fs::metadata(&retained).unwrap();
    assert_eq!(retained_meta.ino(), inode);
    assert_eq!(retained_meta.mode() & 0o7777, 0o640);
    assert_eq!(fs::read(&path).unwrap(), RENDERED);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o600);
    assert_eq!(f.status(), DriftStatus::UpToDate);
    assert!(pending_update(&f.home.host).unwrap().is_none());
    assert!(recover_update(&f.home.host).unwrap().is_none());
    assert!(f.blocked().contains("already exists"));
    for action in [
        UpdateAction::Update,
        UpdateAction::Recreate,
        UpdateAction::Replace,
    ] {
        assert!(
            Update::prepare_action(&f.home.host, None, "settings", &[], action).is_err(),
            "{action:?}"
        );
    }

    let catalog = backups::catalog(&f.home.host).unwrap();
    let saved = catalog
        .rows
        .into_iter()
        .find(|row| row.kind() == Kind::Generated && row.source() == retained)
        .unwrap();
    let copy = f.home.host.home.join("previous-settings");
    let review = backups::preview(&f.home.host, saved, &copy).unwrap();
    backups::copy(&f.home.host, review.approve()).unwrap();
    assert_eq!(fs::read(copy).unwrap(), old);
    assert_eq!(fs::read(&path).unwrap(), RENDERED);
}

#[test]
fn unrecorded_replacement_refuses_sensitive_unreadable_unsafe_and_changed_files() {
    let f = Fixture::new();
    let path = f.destination();
    let prepare =
        || Update::prepare_action(&f.home.host, None, "settings", &[], UpdateAction::Replace);
    fs::write(&path, "token=do-not-report-this").unwrap();
    assert!(prepare().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"token=do-not-report-this");
    fs::write(&path, b"safe local bytes").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(prepare().is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"safe local bytes");

    let other = f.home.host.home.join("other");
    fs::write(&other, b"untouched").unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&other, &path).unwrap();
    assert!(prepare().is_err());
    assert_eq!(fs::read_link(&path).unwrap(), other);
    assert_eq!(fs::read(&other).unwrap(), b"untouched");
    fs::remove_file(&path).unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert!(prepare().is_err());
    fs::remove_file(&path).unwrap();

    fs::write(&path, b"safe local bytes").unwrap();
    let approval = prepare().unwrap().approve();
    fs::write(&path, b"changed after review").unwrap();
    assert!(matches!(approval.execute(), Err(Error::Invalid(_))));
    assert_eq!(fs::read(&path).unwrap(), b"changed after review");
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 1);
    assert_eq!(f.status(), DriftStatus::UnrecordedExisting);
}

#[test]
fn explicit_local_actions_require_matching_drift_and_a_safe_destination() {
    use dort_core::generated::UpdateAction::{Recreate, Replace};
    let f = Fixture::new();
    let path = f.destination();
    let prepare = |action| Update::prepare_action(&f.home.host, None, "settings", &[], action);
    for action in [UpdateAction::Update, Replace, Recreate] {
        let Err(error) = prepare(action) else {
            panic!("expected missing destination to refuse {action:?}");
        };
        assert!(error.to_string().contains("Review first deployment"));
    }
    fs::write(&path, b"unrecorded local file").unwrap();
    assert_eq!(
        prepare(Replace).unwrap().review().detected,
        DriftStatus::UnrecordedExisting
    );
    assert!(prepare(UpdateAction::Update).is_err());
    assert!(prepare(Recreate).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"unrecorded local file");
    fs::remove_file(&path).unwrap();
    f.deploy();
    assert!(prepare(Replace).is_err());
    assert!(prepare(Recreate).is_err());

    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(
        prepare(Replace).unwrap().review().detected,
        DriftStatus::LocalPermissionsChanged
    );
    for mode in [0o000, 0o666, 0o4600] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert!(prepare(Replace).is_err(), "accepted mode {mode:o}");
        assert!(prepare(Recreate).is_err());
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&path, "token=do-not-report-this").unwrap();
    assert!(prepare(Replace).is_err());
    fs::remove_file(&path).unwrap();
    let other = f.home.host.home.join("other");
    fs::write(&other, b"untouched").unwrap();
    symlink(&other, &path).unwrap();
    assert!(prepare(Replace).is_err());
    assert!(prepare(Recreate).is_err());
    assert_eq!(fs::read_link(&path).unwrap(), other);
    assert_eq!(fs::read(&other).unwrap(), b"untouched");
    fs::remove_file(&path).unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert!(prepare(Replace).is_err());
    fs::remove_file(&path).unwrap();

    assert!(prepare(Recreate).is_ok());
    f.manifest(&format!("schema = 1\n[profiles]\navailable = ['work']\n{FILE}\n[[files]]\nid = 'secret'\nmode = 'secret'\nprofiles = ['work']\ntarget = '~/app/settings'\n"));
    assert!(prepare(Recreate).is_err());
    assert!(!path.exists());
    f.manifest(&format!("schema = 1\n{FILE}"));
    fs::remove_dir(&f.folder).unwrap();
    assert!(prepare(Recreate).is_err());
    assert!(!f.folder.exists());
}

#[test]
fn invalid_or_oversized_private_records_are_not_used_or_overwritten() {
    let f = Fixture::new();
    f.deploy();
    let file = fs::read_dir(f.records())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = fs::read(&file).unwrap();
    let text = std::str::from_utf8(&original).unwrap();
    for private in ["theme=", "{{", "青"] {
        assert!(!text.contains(private));
    }
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let valid: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let mut bad_id = valid.clone();
    bad_id["identity"]["mapping_id"] = "other".into();
    let mut bad_mode = valid.clone();
    bad_mode["deployed"]["mode"] = 0o777.into();
    let mut wrong_version = valid;
    wrong_version["schema"] = 2.into();
    for bad in [
        vec![b' '; 32 * 1024 + 1],
        b"unfinished".to_vec(),
        serde_json::to_vec(&bad_id).unwrap(),
        serde_json::to_vec(&bad_mode).unwrap(),
        serde_json::to_vec(&wrong_version).unwrap(),
    ] {
        fs::write(&file, &bad).unwrap();
        assert_eq!(f.status(), DriftStatus::Unverifiable);
        assert!(f.blocked().contains("local state"));
        assert_eq!(fs::read(&file).unwrap(), bad);
    }
    fs::remove_file(&file).unwrap();
    symlink(f.destination(), &file).unwrap();
    assert_eq!(f.status(), DriftStatus::Unverifiable);
    fs::remove_file(f.destination()).unwrap();
    assert!(f.blocked().contains("local state"));
}

#[test]
fn a_post_publish_record_error_keeps_the_file_and_warns() {
    if rustix::process::geteuid().as_raw() == 0 {
        return; // Root can write to the read-only test directory.
    }
    let f = Fixture::new();
    let folder = f.records();
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
    let result = f.prepare().unwrap().approve().execute();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let result = result.unwrap();
    assert!(result.directory_synced);
    assert!(result.record_warning.unwrap().contains("Future previews"));
    assert_eq!(fs::read(result.destination).unwrap(), RENDERED);
    assert_eq!(f.status(), DriftStatus::UnrecordedExisting);
    assert!(f.blocked().contains("already exists"));
}

#[test]
fn changed_declaration_template_parent_target_or_preferences_invalidate_approval() {
    for (change, kept) in [
        ("manifest", None),
        ("source", None),
        ("parent", None),
        ("target", Some(b"racer".as_slice())),
        ("preferences", None),
    ] {
        let f = Fixture::new();
        let approval = f.prepare().unwrap().approve();
        match change {
            "manifest" => f.manifest(&format!("schema = 1\n{FILE}# edited\n")),
            "source" => fs::write(
                f.repo.join("settings.tmpl"),
                b"  theme={{theme}}\t\r\n next=\\value\0",
            )
            .unwrap(),
            "parent" => {
                fs::rename(&f.folder, f.folder.with_extension("old")).unwrap();
                fs::create_dir(&f.folder).unwrap();
            }
            "target" => fs::write(f.destination(), b"racer").unwrap(),
            "preferences" => {
                let lock = WriterLock::acquire(&f.home.host).unwrap();
                let sibling = f.home.repository("another");
                RepositoryRegistry::register(&f.home.host, &lock, &sibling).unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            matches!(approval.execute(), Err(Error::Invalid(_))),
            "{change}"
        );
        assert_eq!(fs::read(f.destination()).ok().as_deref(), kept, "{change}");
        assert_eq!(
            fs::read_dir(&f.folder).unwrap().count(),
            usize::from(kept.is_some()),
            "{change}"
        );
        if change == "parent" {
            assert_eq!(
                fs::read_dir(f.folder.with_extension("old"))
                    .unwrap()
                    .count(),
                0
            );
        }
    }
}

#[test]
fn existing_symlinks_and_untrusted_or_missing_folders_are_never_written() {
    let f = Fixture::new();
    let path = f.destination();
    symlink("nowhere", &path).unwrap();
    assert!(f.blocked().contains("already exists"));
    assert_eq!(fs::read_link(path).unwrap(), Path::new("nowhere"));
    fs::remove_file(f.destination()).unwrap();
    fs::set_permissions(&f.folder, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(f.blocked().contains("not trusted"));
    fs::remove_dir(&f.folder).unwrap();
    let error = f.blocked();
    assert!(error.contains(f.folder.to_str().unwrap()) && error.contains("Create it"));
    symlink(&f.repo, &f.folder).unwrap();
    assert!(f.prepare().err().unwrap().to_string().contains("symlink"));
    assert!(!f.repo.join("settings").exists());
}

#[test]
fn protected_destinations_secret_contents_and_scope_blocks_do_not_offer_approval() {
    let f = Fixture::new();
    for target in [
        "~/.ssh/settings",
        "~/.config/dort/other",
        "~/proj/.git/settings",
    ] {
        let declaration = FILE.replace("~/app/settings", target);
        f.manifest(&format!("schema = 1\n{declaration}"));
        assert!(f.prepare().is_err(), "{target}");
    }
    let declaration = FILE.replace("~/app/settings", "~/APP-CONFLICT");
    f.manifest(&format!(
        "schema = 1\n{declaration}\n[[files]]\nid='other'\nmode='link'\nsource='other'\ntarget={:?}\n",
        f.home.host.home.join("APP-CONFLICT").to_str().unwrap(),
    ));
    assert!(f.blocked().contains("conflicting expanded destinations"));
    f.manifest(&format!(
        "schema = 1\n[profiles]\navailable=['work']\n{FILE}profiles=['work']\n"
    ));
    assert!(f.blocked().contains("inactive profile"));
    f.manifest(&format!(
        "schema = 1\n[[tools]]\nid='editor'\ninstall={{provider='brew', package='editor'}}\n{FILE}requires=['editor']\n"
    ));
    assert!(f.blocked().contains("requires declared tools"));
    f.manifest(&format!("schema = 1\n{FILE}"));
    fs::write(f.repo.join("settings.tmpl"), b"password=do-not-display").unwrap();
    let error = f.blocked();
    assert!(
        error.contains("template looks like it contains credentials")
            && !error.contains("do-not-display"),
        "{error}"
    );
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
}

#[test]
fn held_lock_and_unresolved_recovery_block_approved_deployment() {
    let f = Fixture::new();
    let deployment = f.prepare().unwrap();
    let lock = WriterLock::acquire(&f.home.host).unwrap();
    assert!(matches!(
        deployment.approve().execute(),
        Err(Error::Locked(_))
    ));
    let id = RepositoryRegistry::register(&f.home.host, &lock, &f.repo).unwrap();
    drop(lock);
    let approval = f.prepare().unwrap().approve();
    let transactions = f
        .home
        .host
        .state_dir
        .join("repositories")
        .join(id)
        .join("transactions");
    fs::create_dir_all(&transactions).unwrap();
    for path in [
        transactions.parent().unwrap().parent().unwrap(),
        transactions.parent().unwrap(),
        &transactions,
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(transactions.join("unknown"), b"unfinished state").unwrap();
    assert!(matches!(
        approval.execute(),
        Err(Error::RecoveryRequired(_))
    ));
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_write_acl_is_blocked_even_when_unix_mode_is_private() {
    let f = Fixture::new();
    fs::set_permissions(&f.folder, fs::Permissions::from_mode(0o700)).unwrap();
    let chmod = |args: &[&str]| {
        assert!(
            std::process::Command::new("/bin/chmod")
                .args(args)
                .arg(&f.folder)
                .status()
                .unwrap()
                .success()
        );
    };
    chmod(&["+a", "group:everyone deny delete"]);
    let approval = f.prepare().unwrap().approve();
    chmod(&["+a", "group:everyone allow add_file,delete_child"]);
    assert_eq!(
        fs::metadata(&f.folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(f.blocked().contains("extra write permissions"));
    assert!(matches!(approval.execute(), Err(Error::Invalid(_))));
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_inherited_file_access_blocks_deployment_and_removes_the_stage() {
    let f = Fixture::new();
    assert!(
        std::process::Command::new("/bin/chmod")
            .args(["+a", "group:everyone allow read,file_inherit,only_inherit"])
            .arg(&f.folder)
            .status()
            .unwrap()
            .success()
    );
    let result = f.prepare().unwrap().approve().execute();
    let Err(Error::Invalid(reason)) = result else {
        panic!("expected inherited file access to block deployment");
    };
    assert!(reason.contains("grants extra access"));
    assert_eq!(fs::read_dir(&f.folder).unwrap().count(), 0);
}
