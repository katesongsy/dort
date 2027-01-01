use crate::{
    Error, Manifest, Result,
    context::HostContext,
    journal,
    local::{LocalConfig, repository_state_path},
    manifest::{identifier, paths_overlap, valid_source},
    model::{FileMode, ManagedFile},
    observation::{self, Entry, Kind},
    pin_index::{Index, Record},
    secrets::protection::ProtectedPaths,
    state::PrivateDir,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct CommitOid(String);

impl CommitOid {
    pub fn parse(value: &str) -> Result<Self> {
        if !matches!(value.len(), 40 | 64)
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid("Enter a full Git commit ID, not a branch or tag"));
        }
        Ok(Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CommitOid {
    type Error = Error;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}

impl std::fmt::Display for CommitOid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinGroup {
    pub schema: u32,
    pub active: CommitOid,
    pub pins: BTreeMap<String, Pin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    pub source: PathBuf,
    pub target: PathBuf,
    pub blob: Blob,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Blob {
    pub oid: CommitOid,
    pub executable: bool,
    pub size: u64,
    pub sha256: String,
}

pub(crate) const MAX_BLOB: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_PINS: usize = 128;
const ACTIVE: &str = "active.json";

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

pub(crate) fn root(host: &HostContext, id: &str) -> Result<PathBuf> {
    Ok(repository_state_path(host, id)?.join("pins"))
}

pub(crate) fn active_path(host: &HostContext, id: &str) -> Result<PathBuf> {
    Ok(root(host, id)?.join(ACTIVE))
}

fn ascii_target(path: &Path) -> bool {
    path.to_str().is_some_and(str::is_ascii)
}

pub(crate) fn fold_path(path: &Path) -> PathBuf {
    let mut folded = String::new();
    for c in path.to_string_lossy().chars() {
        match c {
            'ß' | 'ẞ' => folded.push_str("ss"),
            'ſ' => folded.push('s'),
            'ﬀ' => folded.push_str("ff"),
            'ﬁ' => folded.push_str("fi"),
            'ﬂ' => folded.push_str("fl"),
            'ﬃ' => folded.push_str("ffi"),
            'ﬄ' => folded.push_str("ffl"),
            'ﬅ' | 'ﬆ' => folded.push_str("st"),
            _ => folded.extend(c.to_lowercase()),
        }
    }
    folded.into()
}

pub(crate) fn overlap(a: &Path, b: &Path) -> bool {
    paths_overlap(a, b) || paths_overlap(&fold_path(a), &fold_path(b))
}

pub(crate) fn guard_target_scope(
    target: &Path,
    local: &LocalConfig,
    protected: &ProtectedPaths,
) -> Result<()> {
    if protected.pin_path(target)
        || observation::sensitive_path(target)
        || target
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
        || local
            .repositories
            .values()
            .any(|record| overlap(target, &record.root))
    {
        return Err(invalid(
            "Pin a Home link outside protected paths and registered repositories",
        ));
    }
    Ok(())
}

impl PinGroup {
    pub(crate) fn validate(&self, host: &HostContext) -> Result<()> {
        if self.schema != 1 || self.pins.len() > MAX_PINS {
            return Err(invalid("Invalid local pin group"));
        }
        let mut targets = Vec::new();
        for (id, pin) in &self.pins {
            if !identifier(id)
                || !valid_source(&pin.source)
                || !pin.target.is_absolute()
                || !ascii_target(&pin.target)
                || host.target_path(&pin.target, None)? != pin.target
                || targets.iter().any(|p: &&Path| overlap(p, &pin.target))
                || pin.blob.oid.as_str().len() != self.active.as_str().len()
                || !journal::valid_id(&pin.blob.sha256)
                || pin.blob.size > MAX_BLOB
            {
                return Err(invalid("Invalid local pin binding"));
            }
            targets.push(pin.target.as_path());
        }
        Ok(())
    }

    pub(crate) fn retained(&self, host: &HostContext, id: &str, pin: &Pin) -> Result<PathBuf> {
        Ok(root(host, id)?
            .join("versions")
            .join(self.active.as_str())
            .join(retained_name(&pin.blob)))
    }
}

pub(crate) fn retained_name(blob: &Blob) -> String {
    format!(
        "{}-{}",
        blob.oid,
        if blob.executable { "exec" } else { "regular" }
    )
}

impl Pin {
    pub(crate) fn matches(
        &self,
        host: &HostContext,
        repository: &Path,
        mapping: &ManagedFile,
    ) -> bool {
        mapping.mode == FileMode::Link
            && mapping.source_for(host.platform) == Some(&self.source)
            && host
                .target_path(&mapping.target, Some(repository))
                .is_ok_and(|target| target == self.target)
    }
}

pub(crate) fn active(host: &HostContext, id: &str) -> Result<(Option<PinGroup>, Entry)> {
    let (group, entry) = pin_record(host, id)?;
    Ok((group.filter(|group| !group.pins.is_empty()), entry))
}

pub(crate) fn pin_record(host: &HostContext, id: &str) -> Result<(Option<PinGroup>, Entry)> {
    load_record(host, id, None)
}

#[derive(Serialize, Deserialize)]
struct ActiveRecord {
    group: PinGroup,
    checksum: String,
}

fn load_record(
    host: &HostContext,
    id: &str,
    index: Option<&mut Index<'_>>,
) -> Result<(Option<PinGroup>, Entry)> {
    let (group, entry) = observe_record(host, id, index)?;
    if group.is_none() && crate::recovery_index::pin_record_expected(host, id)? {
        return Err(invalid(
            "The active pin record is missing. Restore it before writing.",
        ));
    }
    Ok((group, entry))
}

pub(crate) enum PinClaim {
    Missing,
    Released,
    Active,
}

pub(crate) fn observed_claim(host: &HostContext, id: &str) -> Result<PinClaim> {
    Ok(match observe_record(host, id, None)?.0 {
        None => PinClaim::Missing,
        Some(group) if group.pins.is_empty() => PinClaim::Released,
        Some(_) => PinClaim::Active,
    })
}

fn observe_record(
    host: &HostContext,
    id: &str,
    index: Option<&mut Index<'_>>,
) -> Result<(Option<PinGroup>, Entry)> {
    let path = active_path(host, id)?;
    let before = observation::inspect(&path, false)?.stable_parents();
    if before.kind == Kind::Missing {
        return Ok((None, before));
    }
    let directory = PrivateDir::open(path.parent().unwrap(), false)?
        .ok_or_else(|| invalid("Missing local pin directory"))?;
    let record = Record::Active(id);
    let fingerprint = [before.fingerprint.clone()];
    if before.kind == Kind::Regular
        && let Some(cached) = index
            .as_ref()
            .and_then(|index| index.get::<ActiveRecord>(record, &fingerprint))
        && cached.group.validate(host).is_ok()
        && journal::valid_id(&cached.checksum)
    {
        return Ok((
            Some(cached.group),
            Entry {
                sha256: Some(cached.checksum),
                ..before
            },
        ));
    }
    let bytes = journal::read_bytes(&directory, ACTIVE)?;
    let mut after = observation::inspect(&path, false)?.stable_parents();
    if before != after {
        return Err(invalid("The active pin record changed. Review again."));
    }
    let group: PinGroup =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Unreadable local pin record"))?;
    group.validate(host)?;
    if journal::encode(&group)?.as_bytes() != bytes {
        return Err(invalid("Invalid local pin record format"));
    }
    let checksum = journal::digest(&bytes);
    let verified = ActiveRecord { group, checksum };
    if let Some(index) = index {
        index.remember(record, &directory, &[ACTIVE], &fingerprint, &verified);
    }
    after.sha256 = Some(verified.checksum);
    Ok((Some(verified.group), after))
}

#[derive(Default)]
pub(crate) struct Inventory(BTreeMap<String, PinGroup>);

impl Inventory {
    pub(crate) fn load(host: &HostContext) -> Result<Self> {
        let mut ids = BTreeSet::from_iter(LocalConfig::load(host)?.repositories.into_keys());
        ids.extend(crate::recovery_index::pin_candidates(host)?);
        let mut inventory = Self::default();
        let mut index = Index::open(host);
        for id in ids {
            if let (Some(group), _) = load_record(host, &id, Some(&mut index))?
                && !group.pins.is_empty()
            {
                for pin in group.pins.values() {
                    inventory.guard_target(&pin.target)?;
                }
                inventory.0.insert(id, group);
            }
        }
        index.flush();
        Ok(inventory)
    }

    pub(crate) fn group(&self, id: Option<&str>) -> Option<&PinGroup> {
        self.0.get(id?)
    }

    pub(crate) fn guard_target(&self, path: &Path) -> Result<()> {
        if self.reservation(path).is_some() {
            return Err(invalid(
                "This Home path is reserved by a pin. Use Files to review or repair the pin.",
            ));
        }
        Ok(())
    }

    pub(crate) fn reservation(&self, path: &Path) -> Option<(&str, &str)> {
        self.0.iter().find_map(|(repo, group)| {
            group.pins.iter().find_map(|(id, pin)| {
                overlap(&pin.target, path).then_some((repo.as_str(), id.as_str()))
            })
        })
    }

    pub(crate) fn verify_manifest(
        &self,
        host: &HostContext,
        repository: &Path,
        repo_id: Option<&str>,
        manifest: &Manifest,
    ) -> Result<()> {
        if let Some(group) = self.group(repo_id) {
            for (id, pin) in &group.pins {
                if !manifest
                    .files
                    .iter()
                    .any(|file| file.id == *id && pin.matches(host, repository, file))
                {
                    return Err(invalid(format!(
                        "Pin {id} no longer matches its file mapping. Restore its original source and Home path."
                    )));
                }
            }
        }
        for file in &manifest.files {
            let path = host.target_path(&file.target, Some(repository))?;
            if let Some((owner, id)) = self.reservation(&path)
                && (Some(owner) != repo_id || file.id != id)
            {
                return Err(invalid(format!(
                    "{} overlaps the Home path reserved by pin {id}.",
                    file.id
                )));
            }
        }
        for secret in &manifest.secrets {
            self.guard_target(&host.target_path(&secret.target, Some(repository))?)?;
        }
        Ok(())
    }
}

pub(crate) fn guard_target(host: &HostContext, path: &Path) -> Result<()> {
    Inventory::load(host)?.guard_target(path)
}

pub(crate) fn guard_manifest(
    host: &HostContext,
    repository: &Path,
    manifest: &Manifest,
) -> Result<()> {
    let inventory = Inventory::load(host)?;
    if inventory.0.is_empty() {
        return Ok(());
    }
    let local = LocalConfig::load(host)?;
    let id = local.repository_id(repository);
    if inventory.group(id).is_some() {
        let (current, _) = observation::read_manifest(&repository.join("dort.toml"))?;
        inventory.verify_manifest(host, repository, id, &current)?;
    }
    inventory.verify_manifest(host, repository, id, manifest)
}

pub(crate) fn live_source(
    repository: &Path,
    path: &Path,
    protected: &ProtectedPaths,
) -> Result<Entry> {
    if !path
        .strip_prefix(repository)
        .is_ok_and(|relative| valid_source(&fold_path(relative)))
        || protected.pin_path(path)
        || observation::sensitive_path(path)
    {
        return Err(invalid("Choose a checkout source outside protected paths"));
    }
    let handle = observation::checked_parent(path)?;
    let entry = observation::inspect(path, true)?.stable_parents();
    if !is_live_source(&entry)
        || protected.entry(&entry)
        || !observation::same_parent_identity_and_access(&handle.parents, &entry.parents)
    {
        return Err(invalid(
            "Restore a safe, owned regular checkout source before switching to live",
        ));
    }
    Ok(entry)
}

pub(crate) fn is_live_source(entry: &Entry) -> bool {
    entry.kind == Kind::Regular
        && !entry.sensitive
        && entry.link_target.is_none()
        && entry.sha256.as_deref().is_some_and(journal::valid_id)
        && entry.fingerprint.as_ref().is_some_and(|fp| {
            fp.links == 1 && fp.uid == rustix::process::geteuid().as_raw() && fp.mode & 0o7022 == 0
        })
}

pub(crate) enum Retained {
    Valid(Entry),
    Missing(Entry),
    Unusable(SavedCopyProblem),
}

pub(crate) enum SavedCopyProblem {
    Contents,
    Permissions,
    Type,
    Owner,
    Shared,
    NotVerified,
}

pub(crate) const REPAIR_PIN: &str =
    "Choose Repair pin in Files / Managed or run `dort files repair-pin <id>`.";

pub(crate) const PIN_SETTINGS_CHANGED: &str =
    "The file settings no longer match the repository file and home path recorded for this pin.";

impl SavedCopyProblem {
    pub(crate) fn error(self, path: &Path) -> Error {
        let reason = match self {
            Self::Contents => "The saved copy has different contents from the pinned Git version.",
            Self::Permissions => {
                "The saved copy's permissions no longer match the private, read-only copy Dort made for this pin."
            }
            Self::Type => {
                "The saved copy is no longer an ordinary file. Dort cannot use it for this pin."
            }
            Self::Owner => {
                "The saved copy belongs to another user. Dort cannot use it for this pin."
            }
            Self::Shared => {
                "Another path shares the saved file. Dort won't use a copy that can be edited through another path."
            }
            Self::NotVerified => {
                "Dort could not verify the saved copy against the pinned Git version."
            }
        };
        invalid(format!(
            "{reason}\nMove the saved copy below to a safe place before restoring the pinned version. {REPAIR_PIN}\nSaved copy: {path:?}"
        ))
    }
}

pub(crate) fn home_link_problem(entry: &Entry, saved_copy: &Path) -> Error {
    let reason = match entry.kind {
        Kind::Missing => "The link for this pin is missing from your home folder.",
        Kind::Symlink if entry.link_target.as_deref() != Some(saved_copy) => {
            "The link in your home folder points somewhere else instead of to the saved copy."
        }
        Kind::Symlink => {
            "Dort could not confirm that this link belongs to you and is safe to replace."
        }
        Kind::Regular => "A file is in the place where Dort expects the link for this pin.",
        Kind::Directory => "A folder is in the place where Dort expects the link for this pin.",
        Kind::Special => {
            "Dort found an unsupported file type where it expects a link for this pin."
        }
    };
    let move_existing = if entry.kind == Kind::Missing {
        ""
    } else {
        "Move the item at the home path below to a safe place first. "
    };
    invalid(format!(
        "{reason}\n{move_existing}{REPAIR_PIN}\nHome path: {:?}",
        entry.path
    ))
}

pub(crate) fn retained(path: &Path, blob: &Blob) -> Result<Retained> {
    let handle = observation::checked_parent(path)?;
    let mut entry = observation::inspect(path, false)?.stable_parents();
    let folder_changed = || {
        invalid("The folder for the saved copy changed while Dort checked it. Open a fresh review.")
    };
    if !observation::same_parent_identity_and_access(&handle.parents, &entry.parents) {
        return Err(folder_changed());
    }
    for parent in path.ancestors().skip(1).take(3) {
        if PrivateDir::open(parent, false)?.is_none() && entry.kind != Kind::Missing {
            return Err(folder_changed());
        }
    }
    if entry.kind == Kind::Missing {
        return Ok(Retained::Missing(entry));
    }
    use SavedCopyProblem as Problem;
    let unusable = |problem| Ok(Retained::Unusable(problem));
    let fp = match entry.fingerprint.as_ref() {
        _ if entry.kind != Kind::Regular => return unusable(Problem::Type),
        _ if entry.sensitive => return unusable(Problem::NotVerified),
        None => return unusable(Problem::NotVerified),
        Some(fp) if fp.uid != rustix::process::geteuid().as_raw() => {
            return unusable(Problem::Owner);
        }
        Some(fp) if fp.links != 1 => return unusable(Problem::Shared),
        Some(fp) if fp.size != blob.size as i64 => return unusable(Problem::Contents),
        Some(fp) if fp.mode & 0o7777 != if blob.executable { 0o500 } else { 0o400 } => {
            return unusable(Problem::Permissions);
        }
        Some(fp) => fp,
    };
    let bytes = observation::read_checked_bounded(&handle, path, fp, blob.size.min(MAX_BLOB))?;
    let sha256 = journal::digest(&bytes);
    if sha256 != blob.sha256 {
        return unusable(Problem::Contents);
    }
    if observation::sensitive_content(&bytes) {
        return unusable(Problem::NotVerified);
    }
    entry.sha256 = Some(sha256);
    Ok(Retained::Valid(entry))
}

pub(crate) fn retained_entry(path: &Path, blob: &Blob) -> Result<Entry> {
    match retained(path, blob)? {
        Retained::Valid(entry) => Ok(entry),
        Retained::Missing(_) => Err(invalid(format!(
            "The saved copy for this pin is missing. {REPAIR_PIN}\nSaved copy: {path:?}"
        ))),
        Retained::Unusable(problem) => Err(problem.error(path)),
    }
}

pub(crate) fn owned_link(entry: &Entry, source: &Path) -> bool {
    entry.kind == Kind::Symlink
        && entry.link_target.as_deref() == Some(source)
        && entry
            .fingerprint
            .as_ref()
            .is_some_and(|fp| fp.uid == rustix::process::geteuid().as_raw() && fp.links == 1)
}
