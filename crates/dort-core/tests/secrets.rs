use dort_core::{
    Manifest, backups,
    context::HostContext,
    discovery,
    local::RepositoryRegistry,
    manifest_edit::{Change, Preview},
    model::SecretEntry,
    observation,
    planner::{self, Request},
    platform::{Architecture, Platform},
    secrets::{self, PreparedSecretDeployment, PreparedSecretEdit, SecretAction, SecretStage},
    state::WriterLock,
};
use std::{
    fs,
    io::Read,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const DECLARATION: &str = "schema = 1\n[[secrets]]\nid = 'settings'\ntarget = '~/.ordinary'\n";
const OLD: &[u8] = b"synthetic-one-04";
const NEW: &[u8] = b"synthetic-two-05";

struct Fixture {
    _temp: TempDir,
    host: HostContext,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        let repo = root.join("repo");
        fs::create_dir(&home).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join("dort.toml"), DECLARATION).unwrap();
        let host = HostContext::new(
            home,
            None,
            None,
            Platform::detect().unwrap(),
            Architecture::detect().unwrap(),
        )
        .unwrap();
        Self {
            _temp: temp,
            host,
            repo,
        }
    }

    fn setup(&self) -> String {
        let public = secrets::init(&self.host).unwrap();
        assert_eq!(public, secrets::init(&self.host).unwrap());
        assert_eq!(
            public,
            secrets::add_recipient(&self.host, &self.repo, None).unwrap()
        );
        assert_eq!(
            public,
            secrets::add_recipient(&self.host, &self.repo, None).unwrap()
        );
        assert_eq!(
            secrets::recipients(&self.host, &self.repo).unwrap(),
            std::slice::from_ref(&public)
        );
        public
    }

    fn edit(&self, body: &str) -> dort_core::Result<PreparedSecretEdit> {
        let runner = self.repo.parent().unwrap().join("test-editor");
        fs::write(&runner, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = Command::new(runner);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        PreparedSecretEdit::prepare(&self.host, &self.repo, "settings", &mut command)
    }

    fn import(&self) -> dort_core::Result<PreparedSecretEdit> {
        PreparedSecretEdit::prepare_import(&self.host, &self.repo, "settings")
    }

    fn deploy(&self) -> dort_core::Result<PreparedSecretDeployment> {
        PreparedSecretDeployment::prepare(&self.host, &self.repo, "settings")
    }

    fn cipher(&self) -> PathBuf {
        self.repo.join("secrets/settings.age")
    }
    fn target(&self) -> PathBuf {
        self.host.home.join(".ordinary")
    }
    fn key(&self) -> PathBuf {
        self.host.config_dir.join("age-identity.txt")
    }

    fn decrypt_file(&self, path: &Path) -> Vec<u8> {
        let key: age::x25519::Identity = fs::read_to_string(self.key()).unwrap().parse().unwrap();
        let ciphertext = fs::read(path).unwrap();
        assert!(ciphertext.starts_with(b"age-encryption.org/v1\n"));
        let mut plaintext = Vec::new();
        age::Decryptor::new_buffered(ciphertext.as_slice())
            .unwrap()
            .decrypt(std::iter::once(&key as &dyn age::Identity))
            .unwrap()
            .read_to_end(&mut plaintext)
            .unwrap();
        plaintext
    }
}

fn add_secret(f: &Fixture, id: &str, target: impl Into<PathBuf>) -> dort_core::Result<Preview> {
    Preview::prepare(
        &f.host,
        &f.repo,
        &Change::AddSecret(SecretEntry {
            id: id.into(),
            target: target.into(),
        }),
    )
}

#[test]
fn register_secret_only_updates_manifest_after_approval() {
    let f = Fixture::new();
    let path = f.repo.join("dort.toml");
    let original = format!("# Keep this heading\n{DECLARATION}# Keep this note\n");
    fs::write(&path, &original).unwrap();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    let target = f.host.home.join(".config/app/token with \"quotes\"");
    let preview = add_secret(&f, "app-token", &target).unwrap();
    assert!(preview.human().contains("~/.config/app/token"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let backup = preview.approve().execute(&f.host).unwrap().unwrap();
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    let saved = fs::read_to_string(path).unwrap();
    assert!(saved.contains(DECLARATION));
    assert!(saved.contains("# Keep this heading"));
    assert!(saved.contains("# Keep this note"));
    assert_eq!(saved.matches("[[secrets]]").count(), 2);
    assert_eq!(
        secrets::list(&f.host, &f.repo).unwrap()[1],
        SecretEntry {
            id: "app-token".into(),
            target: PathBuf::from("~/.config/app/token with \"quotes\""),
        }
    );
    assert!(!target.parent().unwrap().exists());
    assert!(!f.repo.join("secrets").exists());
    assert!(!f.key().exists());
}

#[test]
fn delete_secret_backs_up_the_encrypted_copy_and_leaves_local_file() {
    let f = Fixture::new();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    f.setup();
    fs::write(f.target(), OLD).unwrap();
    f.import().unwrap().approve().execute().unwrap();
    let original = fs::read(f.cipher()).unwrap();
    let prepare = || secrets::removal::Preview::prepare(&f.host, &f.repo, "settings").unwrap();
    let preview = prepare();
    assert!(preview.human().contains("Leave the local file"));
    assert_eq!(fs::read(f.cipher()).unwrap(), original);
    assert_eq!(secrets::list(&f.host, &f.repo).unwrap().len(), 1);

    fs::remove_file(f.cipher()).unwrap();
    fs::write(f.cipher(), &original).unwrap();
    assert!(preview.approve().execute().is_err());
    assert_eq!(fs::read(f.cipher()).unwrap(), original);
    assert_eq!(secrets::list(&f.host, &f.repo).unwrap().len(), 1);

    let backup = prepare().approve().execute().unwrap().unwrap();
    assert!(!f.cipher().exists());
    assert!(secrets::list(&f.host, &f.repo).unwrap().is_empty());
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
    assert_eq!(mode(&backup), 0o600);
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert_eq!(f.decrypt_file(&backup), OLD);
}

#[test]
fn delete_unsaved_secret_does_not_need_a_key_or_touch_the_local_file() {
    let f = Fixture::new();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    fs::write(f.target(), OLD).unwrap();
    let result = secrets::removal::Preview::prepare(&f.host, &f.repo, "settings")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    assert!(result.is_none());
    assert!(secrets::list(&f.host, &f.repo).unwrap().is_empty());
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
    assert!(!f.key().exists());
}

#[test]
fn register_secret_rejects_invalid_or_unsafe_declarations() {
    let f = Fixture::new();
    let other = f.host.home.join("checkout");
    fs::create_dir_all(other.join(".git")).unwrap();
    fs::write(other.join("dort.toml"), "schema = 1\n").unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &other).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &f.repo).unwrap();
    drop(lock);
    fs::remove_dir(other.join(".git")).unwrap();
    let original = format!(
        "{DECLARATION}\n[[files]]\nid = 'linked'\nmode = 'link'\nsource = 'file'\ntarget = {:?}\n",
        f.host.home.join(".linked")
    );
    let path = f.repo.join("dort.toml");
    fs::write(&path, &original).unwrap();
    fs::create_dir_all(f.host.home.join("project/.git")).unwrap();
    symlink(&f.repo, f.host.home.join("redirect")).unwrap();
    for (id, target, expected) in [
        ("", "~/.token", "Enter a secret ID"),
        ("bad name", "~/.token", "Enter a secret ID"),
        ("SETTINGS", "~/.token", "Duplicate secret ID"),
        ("new", "", "Enter a file path under Home"),
        ("new", "/outside", "must be below HOME"),
        ("new", "~/.config/../token", "Do not use . or .."),
        ("new", "~/.ordinary/token", "Conflicting destinations"),
        ("new", "~/.linked/token", "Conflicting destinations"),
        ("new", "~/.config/dort/token", "Dort state"),
        ("new", "~/checkout/token", "registered repositories"),
        ("new", "~/project/token", "outside Git repositories"),
        ("new", "~/.git/token", "Git metadata"),
        ("new", "~/redirect/token", "symlink"),
    ] {
        let error = add_secret(&f, id, target).err().unwrap().to_string();
        assert!(error.contains(expected), "{id:?} {target:?}: {error}");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[test]
fn secret_approval_rejects_manifest_changes_and_unsafe_parents() {
    let f = Fixture::new();
    let path = f.repo.join("dort.toml");
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    let plan = add_secret(&f, "new", "~/parent/token").unwrap();
    let changed = format!("# New comment\n{DECLARATION}");
    fs::write(&path, &changed).unwrap();
    let error = plan.approve().execute(&f.host).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Manifest changed. Review again.")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);

    let plan = add_secret(&f, "new", "~/parent/token").unwrap();
    symlink(&f.repo, f.host.home.join("parent")).unwrap();
    assert!(
        plan.approve()
            .execute(&f.host)
            .unwrap_err()
            .to_string()
            .contains("symlink")
    );
    assert_eq!(fs::read_to_string(path).unwrap(), changed);
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn stages_report_each_secret_without_keys_or_contents() {
    let f = Fixture::new();
    fs::write(f.target(), OLD).unwrap();
    fs::write(
        f.repo.join("dort.toml"),
        format!("{DECLARATION}\n[[secrets]]\nid = 'new'\ntarget = '~/missing/file'\n\n[[secrets]]\nid = 'unsafe'\ntarget = '~/.alias'\n\n[[secrets]]\nid = 'saved'\ntarget = '~/.saved'\n"),
    )
    .unwrap();
    symlink(f.target(), f.host.home.join(".alias")).unwrap();
    fs::create_dir(f.repo.join("secrets")).unwrap();
    fs::write(f.repo.join("secrets/saved.age"), "not a valid age file").unwrap();
    let stages = secrets::stages(&f.host, &f.repo).unwrap();
    assert_eq!(stages[0].1, SecretStage::Import);
    assert_eq!(stages[1].1, SecretStage::New);
    assert!(matches!(stages[2].1, SecretStage::Unavailable(_)));
    assert_eq!(stages[3].1, SecretStage::Saved);
    assert!(!f.key().exists());
    assert!(!f.cipher().exists());
}

#[test]
fn import_only_saves_ciphertext_and_leaves_local_file_unchanged() {
    let f = Fixture::new();
    f.setup();
    fs::write(f.target(), OLD).unwrap();
    fs::set_permissions(f.target(), fs::Permissions::from_mode(0o644)).unwrap();

    let prepared = f.import().unwrap();
    let review = prepared.review();
    assert_eq!(review.source.as_deref(), Some(f.target().as_path()));
    assert_eq!(review.destination, f.cipher());
    assert_eq!(review.action, SecretAction::Create);
    assert!(
        !serde_json::to_string(review)
            .unwrap()
            .contains("synthetic-one-04")
    );
    assert!(!f.cipher().exists());
    let result = prepared.approve().execute().unwrap();
    assert_eq!(result.destination, f.cipher());
    assert!(result.backup.is_none());
    assert_eq!(f.decrypt_file(&f.cipher()), OLD);
    assert_eq!(mode(&f.cipher()), 0o600);
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
    assert_eq!(mode(&f.target()), 0o644);
    assert_eq!(fs::read_dir(&f.host.config_dir).unwrap().count(), 1);
    let already_saved = f.import().err().unwrap().to_string();
    assert!(
        already_saved.contains("Secret \"settings\" already has an encrypted copy"),
        "{already_saved}"
    );
    assert!(
        already_saved.contains("Edit encrypted copy"),
        "{already_saved}"
    );
    assert_eq!(
        f.edit(":").unwrap().review().action,
        SecretAction::Unchanged
    );
    let deployment = f.deploy().unwrap();
    assert_eq!(deployment.review().action, SecretAction::UpdatePermissions);
    assert!(deployment.review().encrypted_backup);
}

#[test]
fn import_refuses_stale_source_keys_manifest_or_ciphertext() {
    let f = Fixture::new();
    let public = f.setup();
    fs::write(f.target(), OLD).unwrap();
    for (path, changed) in [
        (f.target(), NEW.to_vec()),
        (
            f.repo.join("dort.toml"),
            format!("{DECLARATION}# comment\n").into_bytes(),
        ),
        (
            f.repo.join("secrets/recipients.txt"),
            format!("{public}\n# comment\n").into_bytes(),
        ),
    ] {
        let original = fs::read(&path).unwrap();
        let approved = f.import().unwrap().approve();
        fs::write(&path, &changed).unwrap();
        assert!(approved.execute().is_err());
        assert!(!f.cipher().exists());
        assert_eq!(fs::read(&path).unwrap(), changed);
        fs::write(&path, original).unwrap();
    }
    let approved = f.import().unwrap().approve();
    f.import().unwrap().approve().execute().unwrap();
    let ciphertext = fs::read(f.cipher()).unwrap();
    assert!(approved.execute().is_err());
    assert_eq!(fs::read(f.cipher()).unwrap(), ciphertext);
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
}

#[test]
fn import_rejects_unsafe_and_oversized_local_files() {
    let f = Fixture::new();
    f.setup();
    let other = f.host.home.join("other");
    fs::write(&other, OLD).unwrap();
    symlink(&other, f.target()).unwrap();
    assert!(f.import().is_err());
    fs::remove_file(f.target()).unwrap();
    fs::hard_link(&other, f.target()).unwrap();
    assert!(f.import().is_err());
    fs::remove_file(f.target()).unwrap();
    fs::File::create(f.target())
        .unwrap()
        .set_len(17 * 1024 * 1024)
        .unwrap();
    assert!(f.import().is_err());
    assert!(!f.cipher().exists());
}

#[test]
fn edit_never_opens_a_blank_editor_for_an_existing_local_file() {
    let f = Fixture::new();
    f.setup();
    fs::write(f.target(), OLD).unwrap();
    let marker = f.host.home.join("opened");
    let error = f
        .edit(&format!("touch '{}'", marker.display()))
        .err()
        .unwrap();
    let reason = error.to_string();
    assert!(
        reason.starts_with("Secret \"settings\" already has a local file."),
        "{reason}"
    );
    assert!(
        reason.contains("dort --dry-run secrets import settings"),
        "{reason}"
    );
    assert!(!marker.exists());
    assert!(!f.cipher().exists());

    fs::remove_file(f.target()).unwrap();
    let error = f.edit(":").err().unwrap();
    assert!(error.to_string().contains("Secret \"settings\" is empty"));
    assert!(!f.cipher().exists());
    let approved = f
        .edit("printf synthetic-two-05 > \"$1\"")
        .unwrap()
        .approve();
    fs::write(f.target(), OLD).unwrap();
    assert!(approved.execute().is_err());
    assert!(!f.cipher().exists());
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
}

#[test]
fn redact_edit_and_deployment_round_trip_with_encrypted_backups() {
    let f = Fixture::new();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    assert!(backups::catalog(&f.host).unwrap().rows.is_empty());
    assert!(f.deploy().err().unwrap().to_string().contains("Set up"));
    f.setup();
    assert_eq!(mode(&f.key()), 0o600);
    assert_eq!(mode(&f.host.config_dir), 0o700);
    let config_count = fs::read_dir(&f.host.config_dir).unwrap().count();
    let plan = f
        .edit("test ! -s \"$1\" || exit 1; printf synthetic-one-04 > \"$1\"")
        .unwrap();
    assert_eq!(plan.review().action, SecretAction::Create);
    assert!(!plan.review().encrypted_backup);
    assert!(
        !serde_json::to_string(plan.review())
            .unwrap()
            .contains("synthetic-one-04")
    );
    assert!(!f.cipher().exists());
    assert_eq!(
        fs::read_dir(&f.host.config_dir).unwrap().count(),
        config_count
    );
    assert!(plan.approve().execute().unwrap().backup.is_none());
    assert_eq!(f.decrypt_file(&f.cipher()), OLD);
    assert_eq!(mode(&f.cipher()), 0o600);
    let before = fs::read(f.cipher()).unwrap();
    let plan = f.edit(":").unwrap();
    assert_eq!(plan.review().action, SecretAction::Unchanged);
    assert!(plan.approve().execute().unwrap().backup.is_none());
    assert_eq!(fs::read(f.cipher()).unwrap(), before);
    let deployment = f.deploy().unwrap();
    assert_eq!(deployment.review().action, SecretAction::Create);
    assert!(!format!("{:?}", deployment.review()).contains("synthetic-one-04"));
    assert!(!f.target().exists());
    assert!(deployment.approve().execute().unwrap().backup.is_none());
    assert_eq!(fs::read(f.target()).unwrap(), OLD);
    assert_eq!(mode(&f.target()), 0o600);
    assert_eq!(
        f.deploy().unwrap().approve().execute().unwrap().action,
        SecretAction::Unchanged
    );

    let result = f
        .edit("printf synthetic-two-05 > \"$1\"")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    assert_eq!(result.action, SecretAction::Replace);
    let backup = result.backup.unwrap();
    assert_eq!(fs::read(&backup).unwrap(), before);
    assert_eq!(mode(&backup), 0o600);
    assert_eq!(mode(backup.parent().unwrap()), 0o700);
    let plan = f.deploy().unwrap();
    assert!(plan.review().encrypted_backup);
    let result = plan.approve().execute().unwrap();
    assert_eq!(result.action, SecretAction::Replace);
    let deployed_backup = result.backup.unwrap();
    assert_eq!(f.decrypt_file(&deployed_backup), OLD);
    let catalog = backups::catalog(&f.host).unwrap();
    assert!(
        catalog
            .rows
            .iter()
            .any(|row| row.source() == deployed_backup)
    );
    let repository_backup = catalog
        .rows
        .into_iter()
        .find(|row| row.source() == backup)
        .unwrap();
    let export = f.host.home.join("export.age");
    let reviewed = backups::preview(&f.host, repository_backup, &export).unwrap();
    backups::copy(&f.host, reviewed.approve()).unwrap();
    assert_eq!(fs::read(&export).unwrap(), before);
    assert_eq!(fs::read(f.target()).unwrap(), NEW);
    fs::set_permissions(f.target(), fs::Permissions::from_mode(0o644)).unwrap();
    let plan = f.deploy().unwrap();
    assert_eq!(plan.review().action, SecretAction::UpdatePermissions);
    plan.approve().execute().unwrap();
    assert_eq!(mode(&f.target()), 0o600);
}

#[test]
fn setup_errors_and_wrong_key_never_echo_input() {
    let f = Fixture::new();
    let missing_key = f.deploy().err().unwrap().to_string();
    assert!(
        missing_key.contains("This computer has no private key"),
        "{missing_key}"
    );
    assert!(missing_key.contains("dort secrets init"), "{missing_key}");
    secrets::init(&f.host).unwrap();
    let key_not_listed = f.deploy().err().unwrap().to_string();
    assert!(
        key_not_listed.contains("public key is not listed in secrets/recipients.txt"),
        "{key_not_listed}"
    );
    assert!(key_not_listed.contains("Add this key"), "{key_not_listed}");
    let bad = secrets::add_recipient(&f.host, &f.repo, Some("never-echo-this"))
        .unwrap_err()
        .to_string();
    assert!(!bad.contains("never-echo-this"));
    f.setup();
    f.edit("printf synthetic-one-04 > \"$1\"")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    let key = f.key();
    fs::remove_file(key).unwrap();
    secrets::init(&f.host).unwrap();
    assert!(
        f.deploy()
            .err()
            .unwrap()
            .to_string()
            .contains("Add this key")
    );
    secrets::add_recipient(&f.host, &f.repo, None).unwrap();
    let error = f.deploy().err().unwrap().to_string();
    assert!(
        error.contains("encrypted copy of secret \"settings\" could not be opened"),
        "{error}"
    );
    assert!(
        error.contains("restore a private key it was encrypted for"),
        "{error}"
    );
    assert!(!error.contains("synthetic-one-04"));
    assert!(!f.target().exists());
}

#[test]
fn stale_source_recipients_manifest_and_destination_do_not_publish() {
    let f = Fixture::new();
    let public = f.setup();
    f.edit("printf synthetic-one-04 > \"$1\"")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    for (artifact, replacement) in [
        (f.cipher(), b"corrupt".to_vec()),
        (
            f.repo.join("dort.toml"),
            format!("{DECLARATION}# aside\n").into_bytes(),
        ),
        (
            f.repo.join("secrets/recipients.txt"),
            format!("{public}\n# aside\n").into_bytes(),
        ),
    ] {
        let original = fs::read(&artifact).unwrap();
        let plan = f.deploy().unwrap();
        fs::write(&artifact, replacement).unwrap();
        assert!(plan.approve().execute().is_err());
        assert!(!f.target().exists());
        fs::write(&artifact, original).unwrap();
    }
    let plan = f.deploy().unwrap();
    fs::write(f.target(), "unreviewed").unwrap();
    assert!(plan.approve().execute().is_err());
    assert_eq!(fs::read(f.target()).unwrap(), b"unreviewed");
    assert!(!f.host.state_dir.join("secret-backups").exists());
}

#[test]
fn reject_unsafe_files_and_editor_replacements() {
    let f = Fixture::new();
    f.setup();
    assert!(f.edit("rm \"$1\"; ln -s /etc/passwd \"$1\"").is_err());
    assert!(f.edit("chmod 0644 \"$1\"").is_err());
    assert!(f.edit("exit 1").is_err());
    assert!(!f.cipher().exists());
    assert_eq!(fs::read_dir(&f.host.config_dir).unwrap().count(), 1);
    f.edit("printf synthetic-one-04 > \"$1\"")
        .unwrap()
        .approve()
        .execute()
        .unwrap();
    symlink("/etc/passwd", f.target()).unwrap();
    assert!(f.deploy().is_err());
    fs::remove_file(f.target()).unwrap();
    let other = f.host.home.join("other");
    fs::write(&other, b"synthetic").unwrap();
    fs::hard_link(other, f.target()).unwrap();
    assert!(f.deploy().is_err());
    fs::remove_file(f.target()).unwrap();
    fs::write(
        f.repo.join("dort.toml"),
        DECLARATION.replace("~/.ordinary", "~/folder/file"),
    )
    .unwrap();
    assert!(f.deploy().err().unwrap().to_string().contains("Create it"));
    symlink(&f.repo, f.host.home.join("folder")).unwrap();
    assert!(f.deploy().is_err());
    fs::remove_file(f.host.home.join("folder")).unwrap();
    fs::create_dir(f.host.home.join("folder")).unwrap();
    fs::set_permissions(
        f.host.home.join("folder"),
        fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    assert!(f.deploy().is_err());
}

#[test]
fn neutral_secret_and_its_link_cannot_be_previewed_or_adopted_in_any_registered_repo() {
    let f = Fixture::new();
    let active = f.repo.parent().unwrap().join("other-repo");
    fs::create_dir(&active).unwrap();
    fs::write(active.join("dort.toml"), "schema = 1\n").unwrap();
    fs::create_dir(active.join(".git")).unwrap();
    let lock = WriterLock::acquire(&f.host).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &f.repo).unwrap();
    RepositoryRegistry::register(&f.host, &lock, &active).unwrap();
    drop(lock);
    let alias = f.host.home.join(".alias");
    let control = f.host.home.join(".control");
    fs::write(f.target(), OLD).unwrap();
    fs::write(&control, "ordinary setting").unwrap();
    symlink(".ordinary", &alias).unwrap();
    let report = discovery::discover(&f.host, Some(&active)).unwrap();
    assert!(
        report
            .candidates
            .iter()
            .any(|row| row.entry.path == control)
    );
    assert_eq!(
        discovery::selected_content_path(&f.host, Some(&active), &control)
            .unwrap()
            .text(),
        "ordinary setting"
    );
    for path in [f.target(), alias] {
        assert!(!report.candidates.iter().any(|row| row.entry.path == path));
        assert!(
            discovery::selected_content(
                &f.host,
                Some(&active),
                &observation::inspect(&path, false).unwrap()
            )
            .is_err()
        );
        assert!(discovery::selected_content_path(&f.host, Some(&active), &path).is_err());
        let mapping = Manifest::parse(&format!(
            "schema = 1\n[[files]]\nid = 'plain'\nsource = 'plain'\ntarget = '{}'\nmode = 'link'\n",
            path.display()
        ))
        .unwrap()
        .files
        .remove(0);
        assert!(planner::observe(&f.host, &active, &[], Request::Adopt { mapping }).is_err());
    }
}

#[test]
fn manifest_rejects_invalid_or_conflicting_secrets() {
    assert!(Manifest::parse("schema = 1").unwrap().secrets.is_empty());
    for invalid in [
        DECLARATION.replace("settings", "../settings"),
        DECLARATION.replace("settings", "CON"),
        DECLARATION.replace("~/.ordinary", "/tmp/settings"),
        format!("{DECLARATION}source = 'other.age'\n"),
        format!("{DECLARATION}\n[[secrets]]\nid = 'SETTINGS'\ntarget = '~/.other'\n"),
        format!(
            "{DECLARATION}\n[[files]]\nid = 'plain'\nsource = 'plain'\ntarget = '~/.ordinary/child'\nmode = 'link'\n"
        ),
    ] {
        assert!(Manifest::parse(&invalid).is_err(), "accepted {invalid}");
    }
    let f = Fixture::new();
    for target in ["~/.config/dort/key", "~/repo/secret"] {
        let repo = f.host.home.join("repo");
        fs::create_dir_all(&repo).unwrap();
        fs::write(
            repo.join("dort.toml"),
            DECLARATION.replace("~/.ordinary", target),
        )
        .unwrap();
        assert!(secrets::list(&f.host, &repo).is_err());
    }
}

#[test]
fn secret_writes_stream_progress_phases() {
    let f = Fixture::new();
    RepositoryRegistry::register(&f.host, &WriterLock::acquire(&f.host).unwrap(), &f.repo).unwrap();
    f.setup();
    let mut labels = Vec::new();
    f.edit("printf synthetic-one-04 > \"$1\"")
        .unwrap()
        .approve()
        .execute_with_progress(|label| labels.push(label))
        .unwrap();
    assert_eq!(
        labels,
        [
            "Checking operation history",
            "Saving encrypted secret",
            "Checking saved backups"
        ]
    );

    labels.clear();
    f.edit("printf synthetic-two-05 > \"$1\"")
        .unwrap()
        .approve()
        .execute_with_progress(|label| labels.push(label))
        .unwrap();
    assert_eq!(
        labels,
        [
            "Checking operation history",
            "Saving encrypted backup",
            "Saving encrypted secret",
            "Checking saved backups"
        ]
    );

    fs::write(f.target(), OLD).unwrap();
    labels.clear();
    f.deploy()
        .unwrap()
        .approve()
        .execute_with_progress(|label| labels.push(label))
        .unwrap();
    assert_eq!(
        labels,
        [
            "Checking operation history",
            "Saving encrypted backup",
            "Writing local secret file",
            "Checking saved backups"
        ]
    );

    labels.clear();
    let backup = secrets::removal::Preview::prepare(&f.host, &f.repo, "settings")
        .unwrap()
        .approve()
        .execute_with_progress(|label| labels.push(label))
        .unwrap();
    assert!(backup.is_some());
    assert_eq!(
        labels,
        [
            "Checking operation history",
            "Saving encrypted backup",
            "Removing encrypted secret",
            "Checking saved backups"
        ]
    );
}
