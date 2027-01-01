use crate::{
    Error, Manifest, Result,
    adoption::transaction_id,
    backups::retention::{self, SecretOrigin, SecretVariant},
    context::HostContext,
    error::io_error,
    journal,
    local::LocalConfig,
    manifest::paths_overlap,
    model::SecretEntry,
    observation::{self, Entry, Kind, ParentHandle},
    state::{PrivateDir, WriterLock},
};
use age::{secrecy::ExposeSecret, x25519};
use rustix::fs;
use serde::Serialize;
use std::{
    ffi::OsStr,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use storage::{CIPHERTEXT_LIMIT, LIMIT, Slot, Snapshot};
use zeroize::Zeroizing;

pub(crate) mod protection;
pub mod removal;
mod storage;

const IDENTITY: &str = "age-identity.txt";
const STORE: &str = "secrets";
const RECIPIENTS: &str = "recipients.txt";
const BACKUPS: &str = "secret-backups";
const EDIT_FILE: &str = "secret";
const PUBLIC_LIMIT: u64 = 64 * 1024;
const MAX_RECIPIENTS: usize = 64;

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn stale() -> Error {
    invalid("Secret review changed. Open a new review before writing.")
}

struct Identity(x25519::Identity);

impl Identity {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let error = || {
            invalid(
                "Could not read this computer's private key. Restore a backup or set up a new key.",
            )
        };
        let text = std::str::from_utf8(bytes).map_err(|_| error())?;
        text.lines()
            .find(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .and_then(|line| line.trim().parse().ok())
            .map(Self)
            .ok_or_else(error)
    }

    fn load(host: &HostContext) -> Result<(Self, Snapshot)> {
        Self::find(host)?
            .ok_or_else(|| {
                invalid("This computer has no private key. Open Keys in Files / Secrets and choose Set up key, or run `dort secrets init`.")
            })
    }

    fn find(host: &HostContext) -> Result<Option<(Self, Snapshot)>> {
        let path = private_key_path(host);
        let parent = observation::checked_parent(&path)?;
        require_outside_git(&parent)?;
        if parent.missing {
            return Ok(None);
        }
        let slot = Slot::open(&path)?;
        slot.read(4096, true)?
            .map(|key| Ok((Self::parse(&key)?, slot.snapshot)))
            .transpose()
    }

    fn recipient(&self) -> String {
        self.0.to_public().to_string()
    }
}

#[derive(Default)]
struct Recipients(Vec<x25519::Recipient>);

impl Recipients {
    fn read(slot: &Slot) -> Result<Self> {
        let Some(bytes) = slot.read(PUBLIC_LIMIT, false)? else {
            return Ok(Self::default());
        };
        let mut recipients = Self::default();
        let error =
            || invalid("Use one public key starting with age1 per line in secrets/recipients.txt.");
        for line in std::str::from_utf8(&bytes)
            .map_err(|_| error())?
            .lines()
            .map(str::trim)
        {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            recipients.add(line)?;
        }
        Ok(recipients)
    }

    fn add(&mut self, text: &str) -> Result<bool> {
        let recipient: x25519::Recipient = text
            .parse()
            .map_err(|_| invalid("Enter a public key starting with age1."))?;
        if self.0.contains(&recipient) {
            return Ok(false);
        }
        if self.0.len() >= MAX_RECIPIENTS {
            return Err(invalid("A repository can have up to 64 public keys."));
        }
        self.0.push(recipient);
        Ok(true)
    }

    fn public(&self) -> Vec<String> {
        self.0.iter().map(ToString::to_string).collect()
    }

    fn encrypt(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        let error = || invalid("Could not encrypt the secret. Check the repository's public keys.");
        let mut ciphertext = Vec::new();
        let mut writer =
            age::Encryptor::with_recipients(self.0.iter().map(|key| key as &dyn age::Recipient))
                .map_err(|_| error())?
                .wrap_output(&mut ciphertext)
                .map_err(|_| error())?;
        writer.write_all(bytes).map_err(|_| error())?;
        writer.finish().map_err(|_| error())?;
        Ok(ciphertext)
    }
}

fn decrypt(id: &str, identity: &Identity, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let error = || {
        invalid(format!(
            "The encrypted copy of secret {id:?} could not be opened. Check that the file is intact or restore a private key it was encrypted for."
        ))
    };
    let mut reader = age::Decryptor::new_buffered(ciphertext)
        .map_err(|_| error())?
        .decrypt(std::iter::once(&identity.0 as &dyn age::Identity))
        .map_err(|_| error())?;
    let limit = (LIMIT + 1).min(ciphertext.len() as u64 + 1);
    let mut bytes = Zeroizing::new(vec![0; limit as usize]);
    let mut length = 0;
    while length < bytes.len() {
        let count = reader.read(&mut bytes[length..]).map_err(|_| error())?;
        if count == 0 {
            break;
        }
        length += count;
    }
    if length as u64 > LIMIT || length == bytes.len() {
        return Err(invalid("Secret file is too large."));
    }
    bytes.truncate(length);
    Ok(bytes)
}

fn write_lock(host: &HostContext) -> Result<WriterLock> {
    let lock = WriterLock::acquire(host)?;
    crate::journal::ensure_writable(host)?;
    Ok(lock)
}

pub fn public_recipient(host: &HostContext) -> Result<String> {
    Ok(Identity::load(host)?.0.recipient())
}

pub fn local_recipient(host: &HostContext) -> Result<Option<String>> {
    Ok(Identity::find(host)?.map(|(identity, _)| identity.recipient()))
}

pub fn parse_public_recipient(text: &str) -> Result<String> {
    text.trim()
        .parse::<x25519::Recipient>()
        .map(|key| key.to_string())
        .map_err(|_| invalid("Enter a public key starting with age1."))
}

pub fn init(host: &HostContext) -> Result<String> {
    let _lock = write_lock(host)?;
    private_dir(&host.config_dir)?;
    let path = private_key_path(host);
    let slot = Slot::open(&path)?;
    if let Some(bytes) = slot.read(4096, true)? {
        let recipient = Identity::parse(&bytes)?.recipient();
        crate::history::unchanged();
        return Ok(recipient);
    }
    let identity = Identity(x25519::Identity::generate());
    let key = identity.0.to_string();
    if !slot.publish(&path, key.expose_secret().as_bytes(), || Ok(()))? {
        crate::history::effect();
        return Err(invalid(
            "The private key was created, but Dort could not sync its folder. Check it before continuing.",
        ));
    }
    Ok(identity.recipient())
}

fn private_dir(path: &Path) -> Result<PrivateDir> {
    let probe = path.join(".dort-secret-check");
    require_outside_git(&observation::checked_parent(&probe)?)?;
    let dir = PrivateDir::open(path, true)?.expect("created private directory");
    require_outside_git(&observation::checked_parent(&probe)?)?;
    Ok(dir)
}

fn manifest(host: &HostContext, root: &Path) -> Result<(Manifest, Entry)> {
    if root == host.home
        || root.parent().is_none()
        || [&host.config_dir, &host.state_dir]
            .iter()
            .any(|path| paths_overlap(root, path))
    {
        return Err(invalid(
            "Choose a repository separate from Home and Dort config and state.",
        ));
    }
    let path = root.join("dort.toml");
    let handle = observation::checked_parent(&path)?;
    let (manifest, entry) = observation::read_manifest(&path)
        .map_err(|_| invalid("Could not read the repository manifest. Run dort manifest check."))?;
    if !observation::same_parent_identity_and_access(&entry.parents, &handle.parents) {
        return Err(stale());
    }
    Ok((manifest, entry.stable_parents()))
}

pub fn list(host: &HostContext, repository: &Path) -> Result<Vec<SecretEntry>> {
    let (manifest, _) = manifest(host, repository)?;
    manifest.validate_secret_targets(host, Some(repository))?;
    Ok(manifest.secrets)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SecretStage {
    Saved,
    Import,
    New,
    Unavailable(String),
}

pub fn stages(host: &HostContext, repo: &Path) -> Result<Vec<(SecretEntry, SecretStage)>> {
    let (manifest, _) = manifest(host, repo)?;
    Ok(manifest
        .secrets
        .iter()
        .map(|entry| {
            let stage = stage(host, repo, &manifest, entry)
                .unwrap_or_else(|error| SecretStage::Unavailable(error.to_string()));
            (entry.clone(), stage)
        })
        .collect())
}

pub fn editable_entry(host: &HostContext, repo: &Path, id: &str) -> Result<SecretEntry> {
    let (manifest, _) = manifest(host, repo)?;
    let entry = configured_entry(&manifest, id)?;
    match stage(host, repo, &manifest, entry)? {
        SecretStage::Import => Err(import_required(id)),
        _ => Ok(entry.clone()),
    }
}

fn configured_entry<'a>(manifest: &'a Manifest, id: &str) -> Result<&'a SecretEntry> {
    manifest
        .secrets
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| {
            invalid("Secret not found. Use Add secret in Files / Secrets or run dort secrets add.")
        })
}

fn import_required(id: &str) -> Error {
    invalid(format!(
        "Secret {id:?} already has a local file. Choose Import existing file or run `dort --dry-run secrets import {id}` to review saving an encrypted copy."
    ))
}

fn stage(
    host: &HostContext,
    repo: &Path,
    manifest: &Manifest,
    entry: &SecretEntry,
) -> Result<SecretStage> {
    let local = manifest.secret_target(host, Some(repo), entry)?;
    let parent = validate_destination(host, repo, &local)?;
    let ciphertext = Slot::observe(observation::checked_parent(&ciphertext_path(
        repo, &entry.id,
    ))?)?;
    if let Some(file) = ciphertext.snapshot.file {
        storage::check_size(file.size, CIPHERTEXT_LIMIT)?;
        return Ok(SecretStage::Saved);
    }
    if let Some(file) = Slot::observe(parent)?.snapshot.file {
        storage::check_size(file.size, LIMIT)?;
        return Ok(SecretStage::Import);
    }
    Ok(SecretStage::New)
}

fn ciphertext_path(repo: &Path, id: &str) -> PathBuf {
    repo.join(STORE).join(format!("{id}.age"))
}

pub fn private_key_path(host: &HostContext) -> PathBuf {
    host.config_dir.join(IDENTITY)
}

pub fn public_keys_path(repository: &Path) -> PathBuf {
    repository.join(STORE).join(RECIPIENTS)
}

pub fn recipients(host: &HostContext, repository: &Path) -> Result<Vec<String>> {
    manifest(host, repository)?;
    let path = public_keys_path(repository);
    if observation::checked_parent(&path)?.missing {
        return Ok(Vec::new());
    }
    Ok(Recipients::read(&Slot::open(&path)?)?.public())
}

pub fn add_recipient(
    host: &HostContext,
    repository: &Path,
    recipient: Option<&str>,
) -> Result<String> {
    let own;
    let input = match recipient {
        Some(input) => input,
        None => {
            own = public_recipient(host)?;
            &own
        }
    };
    let mut proposed = Recipients::default();
    proposed.add(input)?;
    let added = proposed.public().pop().expect("one recipient");
    let _lock = write_lock(host)?;
    let (configured, declaration) = manifest(host, repository)?;
    configured.validate_secret_targets(host, Some(repository))?;
    let dir = repository.join(STORE);
    let path = public_keys_path(repository);
    let parent = observation::checked_parent(&dir)?;
    if parent.missing {
        return Err(stale());
    }
    match rustix::fs::mkdirat(&parent.directory, &parent.name, rustix::fs::Mode::RWXU) {
        Ok(()) => parent
            .directory
            .sync_all()
            .map_err(|_| invalid("Could not sync the repository folder."))?,
        Err(rustix::io::Errno::EXIST) => (),
        Err(_) => return Err(invalid("Could not create the repository secrets folder.")),
    }
    let slot = Slot::open(&path)?;
    let mut recipients = Recipients::read(&slot)?;
    if !recipients.add(&added)? {
        crate::history::unchanged();
        return Ok(added);
    }
    let mut text = recipients.public().join("\n");
    text.push('\n');
    if !slot.publish(&path, text.as_bytes(), || {
        if manifest(host, repository).map_err(|_| stale())?.1 != declaration {
            return Err(stale());
        }
        Ok(())
    })? {
        crate::history::effect();
        return Err(invalid(
            "The public key was added, but Dort could not sync the secrets folder.",
        ));
    }
    Ok(added)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretAction {
    Create,
    Replace,
    UpdatePermissions,
    Unchanged,
}

impl SecretAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "Create",
            Self::Replace => "Replace",
            Self::UpdatePermissions => "Update permissions",
            Self::Unchanged => "Unchanged",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretOperation {
    Edit,
    Import,
    Deploy,
}

#[derive(Debug, Serialize)]
pub struct SecretReview {
    pub operation: SecretOperation,
    pub id: String,
    pub ciphertext: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    pub destination: PathBuf,
    pub permissions: &'static str,
    pub action: SecretAction,
    pub encrypted_backup: bool,
}

#[derive(Debug, Serialize)]
pub struct SecretResult {
    pub operation: SecretOperation,
    pub action: SecretAction,
    pub destination: PathBuf,
    pub backup: Option<PathBuf>,
    pub directory_synced: bool,
}

#[derive(PartialEq, Eq)]
struct Binding {
    manifest: Entry,
    identity: Snapshot,
    recipients: Snapshot,
    ciphertext: Snapshot,
    local: Option<Snapshot>,
}

struct Scope {
    host: HostContext,
    repo: PathBuf,
    binding: Binding,
    review: SecretReview,
}

struct Inputs {
    identity: Identity,
    recipients: Recipients,
    ciphertext: Option<Zeroizing<Vec<u8>>>,
    local: Option<Slot>,
    scope: Scope,
}

impl Inputs {
    fn open(
        host: &HostContext,
        repo: &Path,
        id: &str,
        operation: SecretOperation,
        read_ciphertext: bool,
    ) -> Result<Self> {
        let (manifest, declaration) = manifest(host, repo)?;
        let entry = configured_entry(&manifest, id)?;
        let destination_path = manifest.secret_target(host, Some(repo), entry)?;
        let local_parent = validate_destination(host, repo, &destination_path)?;
        let ciphertext_path = ciphertext_path(repo, &entry.id);
        let source = Slot::observe(observation::checked_parent(&ciphertext_path)?)?;
        let local = match (operation, source.snapshot.file.is_some()) {
            (SecretOperation::Edit, false) => {
                let local = Slot::observe(local_parent)?;
                if local.snapshot.file.is_some() {
                    return Err(import_required(id));
                }
                Some(local)
            }
            (SecretOperation::Edit, true) => None,
            (SecretOperation::Import, true) => {
                return Err(invalid(format!(
                    "Secret {id:?} already has an encrypted copy. Choose Edit encrypted copy or run `dort secrets edit {id}`."
                )));
            }
            (SecretOperation::Import, false) => {
                let local = Slot::observe(local_parent)?;
                if local.snapshot.file.is_none() {
                    return Err(invalid(format!(
                        "Secret {id:?} has no local file to import. Restore the local file or choose Create new secret."
                    )));
                }
                Some(local)
            }
            (SecretOperation::Deploy, _) => {
                Slot::require_parent(&destination_path, &local_parent)?;
                Some(Slot::observe(local_parent)?)
            }
        };
        let (identity, key) = Identity::load(host)?;
        let recipient_path = public_keys_path(repo);
        let missing_recipients = || {
            invalid(
                "This computer's public key is not listed in secrets/recipients.txt. Choose Add this key or run `dort secrets recipients add`. This lets the key unlock new saves.",
            )
        };
        if observation::checked_parent(&recipient_path)?.missing {
            return Err(missing_recipients());
        }
        let recipient_slot = Slot::open(&recipient_path)?;
        let recipients = Recipients::read(&recipient_slot)?;
        if !recipients.0.contains(&identity.0.to_public()) {
            return Err(missing_recipients());
        }
        let ciphertext = if read_ciphertext {
            source.read(CIPHERTEXT_LIMIT, false)?
        } else {
            None
        };
        let binding = Binding {
            manifest: declaration,
            identity: key,
            recipients: recipient_slot.snapshot,
            ciphertext: source.snapshot,
            local: local.as_ref().map(|slot| slot.snapshot.clone()),
        };
        let (source, destination) = if operation == SecretOperation::Import {
            (Some(destination_path), ciphertext_path.clone())
        } else {
            (None, destination_path)
        };
        let scope = Scope {
            host: host.clone(),
            repo: repo.to_owned(),
            binding,
            review: SecretReview {
                operation,
                id: entry.id.clone(),
                ciphertext: ciphertext_path,
                source,
                destination,
                permissions: "0600",
                action: SecretAction::Unchanged,
                encrypted_backup: false,
            },
        };
        Ok(Self {
            identity,
            recipients,
            ciphertext,
            local,
            scope,
        })
    }
}

pub(crate) fn validate_destination(
    host: &HostContext,
    repo: &Path,
    path: &Path,
) -> Result<ParentHandle> {
    crate::pins::guard_target(host, path)?;
    if path
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
        || is_stage(path)
    {
        return Err(invalid(
            "Choose a secret destination outside Git metadata and Dort work files.",
        ));
    }
    let local = LocalConfig::load(host)?;
    let destination = observation::checked_parent(path)?;
    require_outside_git(&destination)?;
    for root in [host.config_dir.as_path(), host.state_dir.as_path(), repo]
        .into_iter()
        .chain(
            local
                .repositories
                .values()
                .map(|record| record.root.as_path()),
        )
    {
        let same_folder = observation::inspect(root, false)
            .ok()
            .and_then(|entry| entry.fingerprint)
            .is_some_and(|fp| {
                destination.parents.iter().any(|parent| {
                    parent.fingerprint.device == fp.device && parent.fingerprint.inode == fp.inode
                })
            });
        if paths_overlap(path, root) || same_folder {
            return Err(invalid(
                "Choose a secret destination outside registered repositories.",
            ));
        }
    }
    Ok(destination)
}

fn require_outside_git(handle: &ParentHandle) -> Result<()> {
    for parent in &handle.parents {
        if observation::inspect(&parent.path.join(".git"), false)?.kind != Kind::Missing {
            return Err(invalid(
                "Keep private secret files outside Git repositories.",
            ));
        }
    }
    Ok(())
}

impl Scope {
    fn verify(&self) -> Result<()> {
        let changed = || {
            invalid(format!(
                "Secret {:?} no longer matches your review. Review the secret again before writing.",
                self.review.id,
            ))
        };
        let live = Inputs::open(
            &self.host,
            &self.repo,
            &self.review.id,
            self.review.operation,
            false,
        )
        .map_err(|_| changed())?;
        if live.scope.binding != self.binding
            || live.scope.review.source != self.review.source
            || live.scope.review.destination != self.review.destination
        {
            return Err(changed());
        }
        Ok(())
    }

    fn execute(
        self,
        payload: Option<&[u8]>,
        backup: Option<&[u8]>,
        mut progress: impl FnMut(&'static str),
    ) -> Result<SecretResult> {
        let operation = self.review.operation;
        crate::history::action(match operation {
            SecretOperation::Edit => crate::history::Action::EditSecret,
            SecretOperation::Import => crate::history::Action::ImportSecret,
            SecretOperation::Deploy => crate::history::Action::DeploySecret,
        });
        crate::history::repository(&self.repo);
        crate::history::affected(crate::history::Item::Id(self.review.id.clone()));
        let (path, reviewed) = match operation {
            SecretOperation::Edit | SecretOperation::Import => {
                (self.review.ciphertext.clone(), &self.binding.ciphertext)
            }
            SecretOperation::Deploy => (
                self.review.destination.clone(),
                self.binding
                    .local
                    .as_ref()
                    .expect("reviewed deployment target"),
            ),
        };
        let Some(payload) = payload else {
            self.verify()?;
            return Ok(SecretResult {
                operation,
                action: self.review.action,
                destination: path,
                backup: None,
                directory_synced: true,
            });
        };
        progress("Checking operation history");
        let lock = write_lock(&self.host)?;
        self.verify()?;
        let variant = match operation {
            SecretOperation::Edit | SecretOperation::Import => SecretVariant::Repository,
            SecretOperation::Deploy => SecretVariant::Home,
        };
        let backup = if let Some(bytes) = backup {
            progress("Saving encrypted backup");
            Some(save_backup(
                &self.host,
                &self.repo,
                &self.review.id,
                &self.review.destination,
                variant,
                bytes,
            )?)
        } else {
            None
        };
        let slot = Slot::open(&path)?;
        if slot.snapshot != *reviewed {
            return Err(stale());
        }
        progress(match operation {
            SecretOperation::Edit | SecretOperation::Import => "Saving encrypted secret",
            SecretOperation::Deploy => "Writing local secret file",
        });
        let directory_synced = slot.publish(&path, payload, || self.verify())?;
        let backup = backup.map(|backup| backup.finish(&self.host, directory_synced));
        if directory_synced {
            progress("Checking saved backups");
            retention::after_write(&self.host, &lock);
        }
        Ok(SecretResult {
            operation,
            action: self.review.action,
            destination: path,
            backup,
            directory_synced,
        })
    }
}

struct SavedBackup {
    path: PathBuf,
    record: Option<(PrivateDir, SecretOrigin, String)>,
}

impl SavedBackup {
    fn finish(self, host: &HostContext, completed: bool) -> PathBuf {
        let slot = if let Some((slot, origin, sha256)) = self.record {
            if completed {
                retention::complete_secret(&slot, origin, sha256);
            }
            slot.path
        } else {
            self.path.clone()
        };
        let _ = crate::backups::work::Work::slot(&slot).finish(host);
        self.path
    }
}

fn save_backup(
    host: &HostContext,
    repo: &Path,
    id: &str,
    target: &Path,
    variant: SecretVariant,
    bytes: &[u8],
) -> Result<SavedBackup> {
    let root = private_dir(&host.state_dir.join(BACKUPS))?;
    let name = format!("{id}-{}", transaction_id());
    let repository = LocalConfig::load(host)
        .ok()
        .and_then(|local| local.repository_id(repo).map(str::to_owned));
    let (path, record) = if let Some(repository) = repository {
        fs::mkdirat(&root.file, name.as_str(), fs::Mode::RWXU)
            .map_err(|e| io_error("create encrypted backup folder", root.path.join(&name), e))?;
        root.sync()?;
        let dir = root.child(OsStr::new(&name))?;
        let path = dir.path.join(retention::CIPHERTEXT);
        let origin = SecretOrigin {
            repository,
            id: id.into(),
            target: target.into(),
            variant,
        };
        (path, Some((dir, origin, journal::digest(bytes))))
    } else {
        (root.path.join(format!("{name}.age")), None)
    };
    let slot = Slot::open(&path)?;
    if slot.snapshot.file.is_some() {
        return Err(invalid("Could not allocate an encrypted backup file."));
    }
    let work_path = record
        .as_ref()
        .map_or(path.as_path(), |(dir, _, _)| &dir.path);
    crate::backups::work::Work::slot(work_path).reserve(host)?;
    if !slot.publish(&path, bytes, || Ok(()))? {
        return Err(invalid(
            "Could not sync the encrypted backup. The secret was not replaced.",
        ));
    }
    crate::backups::record_saved_copy(
        host,
        crate::backups::Kind::EncryptedSecret,
        &path,
        format!("Secret {id}"),
    );
    Ok(SavedBackup { path, record })
}

pub struct PreparedSecretEdit {
    scope: Scope,
    encrypted: Option<Vec<u8>>,
    previous: Option<Zeroizing<Vec<u8>>>,
}

impl PreparedSecretEdit {
    pub fn prepare(
        host: &HostContext,
        repo: &Path,
        id: &str,
        editor: &mut Command,
    ) -> Result<Self> {
        let Inputs {
            identity,
            recipients,
            ciphertext,
            mut scope,
            ..
        } = Inputs::open(host, repo, id, SecretOperation::Edit, true)?;
        let original = ciphertext
            .as_deref()
            .map(|bytes| decrypt(id, &identity, bytes))
            .transpose()?
            .unwrap_or_default();
        let edited = edit(host, editor, &original)?;
        scope.verify()?;
        if ciphertext.is_none() && edited.is_empty() {
            return Err(invalid(format!(
                "Secret {id:?} is empty. Dort did not save it. Open the editor again and add content."
            )));
        }
        scope.review.action = match &ciphertext {
            Some(_) if original == edited => SecretAction::Unchanged,
            Some(_) => SecretAction::Replace,
            None => SecretAction::Create,
        };
        let encrypted = (scope.review.action != SecretAction::Unchanged)
            .then(|| recipients.encrypt(&edited))
            .transpose()?;
        scope.review.encrypted_backup = encrypted.is_some() && ciphertext.is_some();
        Ok(Self {
            scope,
            encrypted,
            previous: ciphertext,
        })
    }

    pub fn prepare_import(host: &HostContext, repo: &Path, id: &str) -> Result<Self> {
        let Inputs {
            recipients,
            local,
            mut scope,
            ..
        } = Inputs::open(host, repo, id, SecretOperation::Import, false)?;
        let bytes = local
            .expect("import source")
            .read(LIMIT, false)?
            .ok_or_else(stale)?;
        let encrypted = recipients.encrypt(&bytes)?;
        scope.review.action = SecretAction::Create;
        Ok(Self {
            scope,
            encrypted: Some(encrypted),
            previous: None,
        })
    }

    pub fn review(&self) -> &SecretReview {
        &self.scope.review
    }
    pub fn approve(self) -> SecretEditApproval {
        SecretEditApproval(self)
    }
}

pub struct SecretEditApproval(PreparedSecretEdit);

impl SecretEditApproval {
    pub fn execute(self) -> Result<SecretResult> {
        self.execute_with_progress(|_| {})
    }

    pub fn execute_with_progress(self, progress: impl FnMut(&'static str)) -> Result<SecretResult> {
        let edit = self.0;
        let backup = edit
            .encrypted
            .as_ref()
            .and(edit.previous.as_deref())
            .map(Vec::as_slice);
        edit.scope
            .execute(edit.encrypted.as_deref(), backup, progress)
    }
}

fn edit(host: &HostContext, editor: &mut Command, original: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let error = || invalid("Could not open a private editor file. Check the Dort config folder.");
    let temp = tempfile::Builder::new()
        .prefix(storage::STAGE_PREFIX)
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(&host.config_dir)
        .map_err(|_| error())?;
    let path = temp.path().join(EDIT_FILE);
    let handle = observation::checked_parent(&path)?;
    let mut file = storage::create(&handle.directory, EDIT_FILE)?;
    storage::write_private(&mut file, original)?;
    drop(file);
    let status = editor
        .current_dir(temp.path())
        .arg(&path)
        .status()
        .map_err(|_| invalid("Could not start the editor. Check VISUAL or EDITOR."))?;
    if !status.success() {
        return Err(invalid(
            "Editor exited unsuccessfully. No secret was saved.",
        ));
    }
    let after = observation::checked_parent(&path)?;
    if !observation::same_parent_identity_and_access(&handle.parents, &after.parents) {
        return Err(stale());
    }
    let edited = Slot::open(&path)?
        .read(LIMIT, true)?
        .ok_or_else(|| invalid("The editor must leave a private regular file (0600)."))?;
    temp.close().map_err(|_| {
        invalid(
            "Could not clean up the private editor folder. Check Dort config before continuing.",
        )
    })?;
    Ok(edited)
}

pub struct PreparedSecretDeployment {
    scope: Scope,
    payload: Option<Zeroizing<Vec<u8>>>,
    backup: Option<Vec<u8>>,
}

impl PreparedSecretDeployment {
    pub fn prepare(host: &HostContext, repo: &Path, id: &str) -> Result<Self> {
        let Inputs {
            identity,
            recipients: _,
            ciphertext,
            local,
            mut scope,
        } = Inputs::open(host, repo, id, SecretOperation::Deploy, true)?;
        let destination = local.expect("deployment destination");
        let ciphertext = ciphertext.ok_or_else(|| {
            invalid(format!(
                "Secret {id:?} has no encrypted copy to deploy. In Files / Secrets, choose Import existing file or Create new secret. If the local file already exists, you can also run `dort secrets import {id}`."
            ))
        })?;
        let proposed = decrypt(id, &identity, &ciphertext)?;
        let existing = destination.read(LIMIT, false)?;
        scope.review.action = match &existing {
            None => SecretAction::Create,
            Some(bytes) if bytes != &proposed => SecretAction::Replace,
            Some(_) if !destination.private_mode()? => SecretAction::UpdatePermissions,
            Some(_) => SecretAction::Unchanged,
        };
        let payload = (scope.review.action != SecretAction::Unchanged).then_some(proposed);
        let backup = if payload.is_some() {
            existing
                .as_deref()
                .map(|b| Recipients(vec![identity.0.to_public()]).encrypt(b))
                .transpose()?
        } else {
            None
        };
        scope.review.encrypted_backup = backup.is_some();
        Ok(Self {
            scope,
            payload,
            backup,
        })
    }

    pub fn review(&self) -> &SecretReview {
        &self.scope.review
    }
    pub fn approve(self) -> SecretDeploymentApproval {
        SecretDeploymentApproval(self)
    }
}

pub struct SecretDeploymentApproval(PreparedSecretDeployment);

impl SecretDeploymentApproval {
    pub fn execute(self) -> Result<SecretResult> {
        self.execute_with_progress(|_| {})
    }

    pub fn execute_with_progress(self, progress: impl FnMut(&'static str)) -> Result<SecretResult> {
        let deploy = self.0;
        deploy.scope.execute(
            deploy.payload.as_deref().map(Vec::as_slice),
            deploy.backup.as_deref(),
            progress,
        )
    }
}

pub(crate) fn is_stage(path: &Path) -> bool {
    path.components().any(|part| {
        part.as_os_str()
            .as_encoded_bytes()
            .starts_with(storage::STAGE_PREFIX.as_bytes())
    })
}
