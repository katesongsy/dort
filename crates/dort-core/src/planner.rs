//! Pure preview planner over supplied facts.
use crate::{
    Error, Manifest, Result,
    context::HostContext,
    model::{FileMode, ManagedFile},
    observation::{self, Entry, Kind},
    pins::Inventory,
    profiles::selected,
    secrets::protection::ProtectedPaths,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize)]
#[allow(
    clippy::large_enum_variant,
    reason = "Keep the existing by-value adoption API."
)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Request {
    Apply,
    Adopt {
        mapping: ManagedFile,
    },
    Unmanage {
        id: String,
        mode: UnmanageMode,
        drift: DriftPolicy,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmanageMode {
    /// Replace the Home path with a local copy of the repository file.
    Keep,
    /// Delete the Home path.
    Remove,
}

/// How Unmanage or Delete resolves a Home path that is not the link Dort installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftPolicy {
    Refuse,
    /// Unmanage only: leave the regular file found there exactly as it is.
    KeepLocal,
    /// Back up what is there, then restore the repository copy (Unmanage) or delete it
    /// (Delete). A link is never followed.
    Replace,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileSnapshot {
    pub mapping: ManagedFile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<crate::pins::CommitOid>,
    pub source_path: Option<PathBuf>,
    pub target_path: PathBuf,
    pub source: Option<Entry>,
    pub destination: Option<Entry>,
    pub blockers: Vec<String>,
    /// Unmanage and Delete only: every repository source the mapping declares.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<DeclaredSource>,
}

impl FileSnapshot {
    pub(crate) fn live_link(&self) -> bool {
        self.pinned.is_none() && self.mapping.mode == FileMode::Link
    }
}

/// A repository source of a mapping being removed, for this or another platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredSource {
    pub path: PathBuf,
    /// Remaining mappings, on any profile or platform, whose sources overlap this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    /// Remaining mappings whose Home path still links here, even if their source changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_by: Vec<String>,
    /// Another platform's source, observed only when nothing keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry>,
}

impl DeclaredSource {
    pub fn retained(&self) -> bool {
        !self.used_by.is_empty() || !self.linked_by.is_empty()
    }

    /// Why Unmanage and Delete keep this source, if they do.
    pub fn kept_because(&self) -> Option<String> {
        let mut reasons = vec![];
        if !self.used_by.is_empty() {
            reasons.push(format!("still used by {}", self.used_by.join(", ")));
        }
        if !self.linked_by.is_empty() {
            reasons.push(format!(
                "the Home path of {} still links to it",
                self.linked_by.join(", ")
            ));
        }
        (!reasons.is_empty()).then(|| reasons.join("; "))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct InactiveLink {
    pub id: String,
    pub target: PathBuf,
    pub source: PathBuf,
    pub profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub user_id: u32,
    pub host: HostContext,
    pub repository: PathBuf,
    pub manifest: Entry,
    pub local_config: Entry,
    pub active_profiles: BTreeSet<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub temporary_profiles: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<crate::profiles::Row>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inactive_links: Vec<InactiveLink>,
    pub request: Request,
    pub files: Vec<FileSnapshot>,
}

/// Observe only explicitly selected mappings. Unsafe paths become per-file blockers.
/// This is not an atomic system-wide snapshot: a future executor must lock and revalidate.
pub fn observe(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    request: Request,
) -> Result<Snapshot> {
    observe_inner(host, repository, profiles, request, false, Selection::All)
}

pub(crate) fn observe_environment(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
) -> Result<Snapshot> {
    observe_inner(
        host,
        repository,
        profiles,
        Request::Apply,
        true,
        Selection::All,
    )
}

pub(crate) fn observe_unmanage(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    id: String,
    mode: UnmanageMode,
    drift: DriftPolicy,
    batch: &BTreeSet<String>,
) -> Result<Snapshot> {
    observe_inner(
        host,
        repository,
        profiles,
        Request::Unmanage { id, mode, drift },
        false,
        Selection::Except(batch),
    )
}

pub(crate) fn observe_file_apply(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    id: &str,
) -> Result<Snapshot> {
    observe_inner(
        host,
        repository,
        profiles,
        Request::Apply,
        false,
        Selection::One(id),
    )
}

/// Display observations only. Execution always rechecks the complete approved scope.
pub fn observe_changes(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    unchanged: &BTreeSet<String>,
) -> Result<Snapshot> {
    observe_inner(
        host,
        repository,
        profiles,
        Request::Apply,
        false,
        Selection::Except(unchanged),
    )
}

enum Selection<'a> {
    All,
    One(&'a str),
    Except(&'a BTreeSet<String>),
}

impl Selection<'_> {
    fn includes(&self, id: &str) -> bool {
        match self {
            Self::All => true,
            Self::One(selected) => id == *selected,
            Self::Except(unchanged) => !unchanged.contains(id),
        }
    }
}

fn observe_inner(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    mut request: Request,
    environment: bool,
    selection: Selection<'_>,
) -> Result<Snapshot> {
    observation::validate_output_path(repository)?;
    let (manifest, manifest_entry) = observation::read_manifest(&repository.join("dort.toml"))?;
    let config = observation::inspect(&host.local_config_path(), false)?;
    let rows = manifest.profile_rows(host, Some(repository), profiles)?;
    let active = crate::profiles::active(&rows);
    if environment {
        manifest.validate_file_targets(host, &active, Some(repository), None)?;
    } else {
        manifest.validate_selection(host, &active, Some(repository))?;
    }
    let protected = ProtectedPaths::load(host, Some(repository))?;
    if let Request::Adopt { mapping } = &mut request {
        guard_adoption_target(host, repository, mapping, &protected)?;
        mapping.target = host.portable_target(&mapping.target, repository)?;
        validate_adoption(&manifest, mapping, host, &active, repository)?;
    }
    let local = crate::local::LocalConfig::load(host)?;
    let repository_id = local.repository_id(repository);
    let observer = FileObserver::load(host, repository, &protected, repository_id)?;
    let group = observer.inventory.group(repository_id);
    let mappings: Vec<_> = match &request {
        Request::Adopt { mapping } => vec![mapping.clone()],
        Request::Apply => manifest
            .files
            .iter()
            .filter(|f| selection.includes(&f.id) && selected(&f.profiles, &active))
            .cloned()
            .collect(),
        Request::Unmanage { id, .. } => vec![
            manifest
                .files
                .iter()
                .find(|f| &f.id == id)
                .cloned()
                .ok_or_else(|| Error::Invalid(format!("no file mapping: {id}")))?,
        ],
    };
    if let Selection::One(id) = selection
        && mappings.is_empty()
    {
        return Err(Error::Invalid(format!("{id}: no active file mapping")));
    }
    let apply = matches!(request, Request::Apply);
    let mut files = mappings
        .into_iter()
        .map(|mapping| observer.observe(mapping, apply, environment))
        .collect::<Result<Vec<_>>>()?;
    if let Request::Unmanage { id, .. } = &request {
        let survives = |other: &str| other != id && selection.includes(other);
        let mut links = vec![];
        let mut link_blockers = vec![];
        for other in manifest.files.iter().filter(|other| survives(&other.id)) {
            match host
                .target_path(&other.target, Some(repository))
                .and_then(|target| observation::inspect(&target, false))
            {
                Ok(entry) => {
                    if let Some(link) = observation::link_path(&entry) {
                        links.push((other.id.as_str(), link));
                    }
                }
                Err(error) => link_blockers.push(format!(
                    "Could not check the destination for mapping {}: {error}. Check that path before removing repository files.",
                    other.id
                )),
            }
        }
        for file in files.iter_mut().filter(|file| file.pinned.is_none()) {
            file.sources = declared_sources(&manifest, &file.mapping, repository, survives);
            let hash = file.blockers.is_empty()
                && !requires_environment_review(&file.mapping, environment);
            for source in &mut file.sources {
                source.linked_by = links
                    .iter()
                    .filter(|(_, link)| *link == source.path)
                    .map(|(id, _)| (*id).to_owned())
                    .collect();
                if !source.retained() && file.source_path.as_ref() != Some(&source.path) {
                    match observer.capture(&source.path, hash, false) {
                        Ok(entry) => source.entry = Some(entry),
                        Err(error) => file
                            .blockers
                            .push(format!("{}: {error}", source.path.display())),
                    }
                }
            }
            if file.sources.iter().any(|source| {
                let entry = if file.source_path.as_ref() == Some(&source.path) {
                    file.source.as_ref()
                } else {
                    source.entry.as_ref()
                };
                !source.retained() && entry.is_some_and(|entry| entry.kind != Kind::Missing)
            }) {
                file.blockers.extend(link_blockers.iter().cloned());
            }
        }
    }
    let mut inactive_links = vec![];
    if matches!(request, Request::Apply) && !matches!(selection, Selection::One(_)) {
        for mapping in manifest.files.iter().filter(|f| {
            selection.includes(&f.id) && f.mode == FileMode::Link && !selected(&f.profiles, &active)
        }) {
            if let Some(source) =
                match group.and_then(|group| group.pins.get(&mapping.id).map(|pin| (group, pin))) {
                    Some((group, pin)) if pin.matches(host, repository, mapping) => {
                        Some(group.retained(host, repository_id.unwrap(), pin)?)
                    }
                    Some(_) => None,
                    None => mapping
                        .source_for(host.platform)
                        .map(|p| repository.join(p)),
                }
                && let Ok(target) = host.target_path(&mapping.target, Some(repository))
                && let Ok(entry) = observation::inspect(&target, false)
                && observation::link_path(&entry).as_ref() == Some(&source)
            {
                inactive_links.push(InactiveLink {
                    id: mapping.id.clone(),
                    target,
                    source,
                    profiles: mapping.profiles.clone(),
                });
            }
        }
        inactive_links.sort_by(|a, b| a.id.cmp(&b.id));
    }
    let after = observation::inspect(&host.local_config_path(), false)?;
    if !crate::adoption::same(&config, &after, true) {
        return Err(Error::Invalid(
            "local configuration changed during observation".into(),
        ));
    }
    files.sort_by(|a, b| a.mapping.id.cmp(&b.mapping.id));
    Ok(Snapshot {
        user_id: rustix::process::geteuid().as_raw(),
        host: host.clone(),
        repository: repository.to_owned(),
        manifest: manifest_entry,
        local_config: after,
        active_profiles: active,
        temporary_profiles: profiles.to_vec(),
        profiles: rows,
        inactive_links,
        request,
        files,
    })
}

pub(crate) fn declared_sources(
    manifest: &Manifest,
    mapping: &ManagedFile,
    repository: &Path,
    survives: impl Fn(&str) -> bool,
) -> Vec<DeclaredSource> {
    let paths: BTreeSet<&PathBuf> = mapping.source_paths().collect();
    paths
        .into_iter()
        .map(|source| DeclaredSource {
            path: repository.join(source),
            used_by: manifest
                .files
                .iter()
                .filter(|other| survives(&other.id))
                .filter(|other| {
                    other
                        .source_paths()
                        .any(|path| crate::manifest::paths_overlap(path, source))
                })
                .map(|other| other.id.clone())
                .collect(),
            linked_by: vec![],
            entry: None,
        })
        .collect()
}

pub(crate) fn guard_adoption_target(
    host: &HostContext,
    repository: &Path,
    mapping: &ManagedFile,
    protected: &ProtectedPaths,
) -> Result<()> {
    let path = host.target_path(&mapping.target, Some(repository))?;
    if protected.path(&path) || protected.entry(&observation::inspect(&path, false)?) {
        return Err(Error::Invalid(
            "This path is protected. Use dort secrets to manage secret files.".into(),
        ));
    }
    Ok(())
}

fn requires_environment_review(mapping: &ManagedFile, environment: bool) -> bool {
    !environment && !mapping.requires.is_empty()
}

pub(crate) struct FileObserver<'a> {
    host: &'a HostContext,
    repository: &'a Path,
    protected: &'a ProtectedPaths,
    repository_id: Option<&'a str>,
    inventory: Inventory,
}

impl<'a> FileObserver<'a> {
    pub(crate) fn load(
        host: &'a HostContext,
        repository: &'a Path,
        protected: &'a ProtectedPaths,
        repository_id: Option<&'a str>,
    ) -> Result<Self> {
        crate::pin_journal::guard_pending(host)?;
        Ok(Self {
            host,
            repository,
            protected,
            repository_id,
            inventory: Inventory::load(host)?,
        })
    }

    pub(crate) fn observe(
        &self,
        mapping: ManagedFile,
        apply: bool,
        environment: bool,
    ) -> Result<FileSnapshot> {
        let target_path = self
            .host
            .target_path(&mapping.target, Some(self.repository))?;
        let mut blockers = vec![];
        let group = self.inventory.group(self.repository_id);
        let pin = group.and_then(|g| g.pins.get(&mapping.id));
        if let (Some(group), Some(pin)) = (group, pin) {
            let source_path = group.retained(self.host, self.repository_id.unwrap(), pin)?;
            let mut source = None;
            let mut destination = None;
            let result: Result<()> = (|| {
                if !apply {
                    return Err(Error::Invalid(
                        "This file is pinned to a Git version. Switch to live in Files / Managed before changing how Dort manages it."
                            .into(),
                    ));
                }
                if !pin.matches(self.host, self.repository, &mapping) {
                    return Err(Error::Invalid(crate::pins::PIN_SETTINGS_CHANGED.into()));
                }
                source = Some(crate::pins::retained_entry(&source_path, &pin.blob)?);
                observation::checked_parent(&target_path)?;
                let entry = observation::inspect(&target_path, false)?;
                if !crate::pins::owned_link(&entry, &source_path) {
                    return Err(crate::pins::home_link_problem(&entry, &source_path));
                }
                destination = Some(entry);
                Ok(())
            })();
            return Ok(FileSnapshot {
                mapping,
                target_path,
                source_path: Some(source_path),
                source,
                destination,
                pinned: Some(group.active.clone()),
                blockers: result
                    .err()
                    .map(|error| error.to_string())
                    .into_iter()
                    .collect(),
                sources: vec![],
            });
        }
        if let Err(error) = self.inventory.guard_target(&target_path) {
            blockers.push(error.to_string());
        }
        let source_path = mapping
            .source_for(self.host.platform)
            .map(|p| self.repository.join(p));
        let hash = blockers.is_empty() && !requires_environment_review(&mapping, environment);
        let mut capture = |path: &Path, review_sensitive_name| match self.capture(
            path,
            hash,
            review_sensitive_name,
        ) {
            Ok(entry) => Some(entry),
            Err(error) => {
                blockers.push(error.to_string());
                None
            }
        };
        let source = source_path.as_deref().and_then(|path| capture(path, false));
        let destination = capture(&target_path, apply && !environment);
        Ok(FileSnapshot {
            mapping,
            source_path,
            target_path,
            pinned: None,
            source,
            destination,
            blockers,
            sources: vec![],
        })
    }

    fn capture(&self, path: &Path, hash: bool, review_sensitive_name: bool) -> Result<Entry> {
        let blocked = || {
            Error::Invalid(format!(
                "The path {path:?} overlaps a file Dort protects as a secret. Manage it in Files / Secrets or choose a different path."
            ))
        };
        if self.protected.path(path) {
            return Err(blocked());
        }
        observation::inspect_link_file_checked(path, hash, review_sensitive_name, |entry| {
            if self.protected.entry(entry) {
                return Err(blocked());
            }
            Ok(())
        })
    }
}

pub(crate) const ADOPTION_PATH_IN_USE: &str = "Dort already uses this repository path for another file. Choose a different place to save the adopted file.";

fn validate_adoption(
    manifest: &Manifest,
    mapping: &ManagedFile,
    host: &HostContext,
    active: &BTreeSet<String>,
    repository: &Path,
) -> Result<()> {
    let mut candidate = manifest.clone();
    candidate.files.push(mapping.clone());
    candidate.validate_selection(host, active, Some(repository))?;
    if !selected(&mapping.profiles, active) {
        return Err(Error::Invalid("This file's profiles are not selected. Select a profile for this file before adopting it.".into()));
    }
    if !mapping.overrides.is_empty() {
        return Err(Error::Invalid(
            "Adopting a file needs one repository path. Adopt it first, then edit its settings to add a path for another platform.".into(),
        ));
    }
    let source = mapping
        .source
        .as_deref()
        .filter(|_| mapping.mode == FileMode::Link)
        .ok_or_else(|| Error::Invalid("Adopting a file saves it in the repository and leaves a link here. Choose a repository path for the file.".into()))?;
    if manifest
        .files
        .iter()
        .flat_map(ManagedFile::source_paths)
        .any(|existing| crate::manifest::paths_overlap(existing, source))
    {
        return Err(Error::Invalid(ADOPTION_PATH_IN_USE.into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Effect {
    Backup {
        path: PathBuf,
    },
    EnsureParents {
        path: PathBuf,
        permissions: String,
    },
    CopySource {
        from: PathBuf,
        to: PathBuf,
        permissions: String,
    },
    AddMapping {
        manifest: PathBuf,
        mapping: ManagedFile,
    },
    RemoveMapping {
        manifest: PathBuf,
        id: String,
    },
    Link {
        target: PathBuf,
        source: PathBuf,
    },
    Materialize {
        source: PathBuf,
        target: PathBuf,
        permissions: String,
    },
    RemoveDestination {
        target: PathBuf,
    },
    RemoveSource {
        path: PathBuf,
    },
}

impl std::fmt::Display for Effect {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Backup { path } => write!(out, "Back up: {path:?}"),
            Self::EnsureParents { path, permissions } => write!(
                out,
                "Create missing parent folders for: {path:?}\n  Permissions: {permissions}"
            ),
            Self::CopySource {
                from,
                to,
                permissions,
            } => write!(
                out,
                "Copy into repository: {from:?} to {to:?} (permissions: {permissions})"
            ),
            Self::AddMapping { manifest, mapping } => write!(
                out,
                "Add file entry: {} in {manifest:?}\n  Profiles: {}\n  Required tools: {}",
                mapping.id,
                mapping.profiles.join(", "),
                if mapping.requires.is_empty() {
                    "None".into()
                } else {
                    mapping.requires.join(", ")
                },
            ),
            Self::RemoveMapping { manifest, id } => {
                write!(out, "Remove file entry: {id} from {manifest:?}")
            }
            Self::Link { target, source } => {
                write!(out, "Link: {target:?}\n  Points to: {source:?}")
            }
            Self::Materialize {
                source,
                target,
                permissions,
            } => write!(
                out,
                "Restore local copy: {source:?} to {target:?} (permissions: {permissions})"
            ),
            Self::RemoveDestination { target } => write!(out, "Delete local file: {target:?}"),
            Self::RemoveSource { path } => write!(out, "Remove repository file: {path:?}"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Change,
    NoOp,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilePlan {
    pub id: String,
    pub outcome: Outcome,
    pub effects: Vec<Effect>,
    pub blockers: Vec<String>,
    /// Where the user handles this mapping when it is not link work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
    pub destructive: bool,
    pub requires_removal_acknowledgement: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub requires_plain_text_confirmation: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub requires_sensitive_name_confirmation: bool,
    /// Unmanage found something other than the managed link at the Home path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<Drift>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drift {
    pub expected_link: PathBuf,
    pub found: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found_link: Option<PathBuf>,
    /// Resolutions a fresh review could approve. Empty when the user must fix it outside Dort.
    pub choices: Vec<DriftPolicy>,
}

impl Drift {
    pub fn found_label(&self) -> String {
        match (&self.found, &self.found_link) {
            (Kind::Symlink, Some(link)) => format!("a link to {}", link.display()),
            (Kind::Symlink, None) => "a link".into(),
            (Kind::Regular, _) => "a regular file".into(),
            (Kind::Directory, _) => "a folder".into(),
            (Kind::Special, _) => "a special file".into(),
            (Kind::Missing, _) => "nothing".into(),
        }
    }
}

impl FilePlan {
    /// Drift resolutions the user can choose for this blocked Unmanage or Delete review.
    pub fn drift_choices(&self) -> &[DriftPolicy] {
        match &self.drift {
            Some(drift) if !self.blockers.is_empty() => &drift.choices,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: u32,
    pub preview_only: bool,
    pub inputs: Snapshot,
    pub files: Vec<FilePlan>,
    pub warnings: Vec<String>,
}

pub(crate) fn regular(entry: &Entry, label: &str, user_id: u32, blockers: &mut Vec<String>) {
    check_regular(entry, label, user_id, true, blockers);
}

fn check_regular(
    entry: &Entry,
    label: &str,
    user_id: u32,
    require_content_fingerprint: bool,
    blockers: &mut Vec<String>,
) {
    let reason = match entry.kind {
        Kind::Regular => None,
        Kind::Missing => Some("is missing. Restore it or choose another file."),
        Kind::Directory => Some("is a folder. Choose a file instead."),
        Kind::Symlink => Some("is a link. Choose the file itself instead."),
        Kind::Special => Some("is not an ordinary file. Choose a different file."),
    };
    if let Some(reason) = reason {
        blockers.push(format!("{label} {reason}"));
        return;
    }
    let access = match &entry.fingerprint {
        None => Some("could not be checked. Open a fresh review."),
        Some(fp) if fp.mode & 0o7000 != 0 => {
            Some("has special permissions that Dort cannot preserve. Choose another file.")
        }
        Some(_) => ownership_problem(entry, user_id),
    };
    if let Some(reason) = access {
        blockers.push(format!("{label} {reason}"));
    }
    if entry.sha256.is_none() {
        if entry.sensitive {
            blockers.push(format!(
                "{label} may contain a secret. Use Files / Secrets to keep it encrypted."
            ));
        } else if require_content_fingerprint && access.is_none() {
            blockers.push(format!("Dort could not verify the contents of {}. Check that you can read it, then try again.", entry.path.display()));
        }
    }
}

fn ownership_problem(entry: &Entry, user_id: u32) -> Option<&'static str> {
    let metadata = entry.fingerprint.as_ref()?;
    if metadata.uid != user_id {
        Some("belongs to another user. Choose a file you own.")
    } else if metadata.links != 1 && entry.kind != Kind::Directory {
        // Directory link counts include subfolders.
        Some("is shared with another path. Use a separate copy of the file.")
    } else {
        None
    }
}

fn permissions(entry: &Entry) -> String {
    format!(
        "{:04o}",
        entry.fingerprint.as_ref().map_or(0, |f| f.mode & 0o777)
    )
}

/// Identical snapshots produce identical plans. No reads, writes, clocks or random IDs.
pub fn plan(snapshot: Snapshot) -> Plan {
    plan_inner(snapshot, false)
}

pub(crate) fn plan_environment(snapshot: Snapshot) -> Plan {
    plan_inner(snapshot, true)
}

fn plan_inner(snapshot: Snapshot, environment: bool) -> Plan {
    let mut files = vec![];
    let manifest = snapshot.manifest.path.clone();
    for file in &snapshot.files {
        let generated = file.mapping.mode != FileMode::Link;
        let mut result = FilePlan {
            id: file.mapping.id.clone(),
            outcome: if generated {
                Outcome::NoOp
            } else {
                Outcome::Change
            },
            effects: vec![],
            blockers: if generated {
                Vec::new()
            } else {
                file.blockers.clone()
            },
            note: generated.then_some(
                "Deploy from Files / Generated. Apply and environment runs do not touch this mapping.",
            ),
            destructive: false,
            requires_removal_acknowledgement: false,
            requires_plain_text_confirmation: false,
            requires_sensitive_name_confirmation: false,
            drift: None,
        };
        if file.pinned.is_some() || generated {
            if file.pinned.is_some() {
                result.blockers = file.blockers.clone();
                result.outcome = if result.blockers.is_empty() {
                    Outcome::NoOp
                } else {
                    Outcome::Blocked
                };
                result.note = Some("Pinned version. Use Files or Git to review pinned changes.");
            }
            files.push(result);
            continue;
        }
        let prerequisites_blocked = requires_environment_review(&file.mapping, environment);
        if prerequisites_blocked {
            result.blockers.push(format!(
                "This file needs these tools: {}. Choose Review environment in Files or run `dort environment plan` to check them.",
                file.mapping.requires.join(", ")
            ));
        }
        let regular = |entry: &Entry, label: &str, blockers: &mut Vec<String>| {
            check_regular(
                entry,
                label,
                snapshot.user_id,
                !prerequisites_blocked,
                blockers,
            );
        };
        if let (Some(source_path), Some(source), Some(destination)) =
            (&file.source_path, &file.source, &file.destination)
        {
            let sensitive_name =
                destination.sensitive && observation::sensitive_path(&file.target_path);
            if destination.sensitive
                && !matches!(snapshot.request, Request::Adopt { .. })
                && (environment || !sensitive_name || !matches!(snapshot.request, Request::Apply))
            {
                result
                    .blockers
                    .push("The local file may contain a secret. Use Files / Secrets to keep it encrypted.".into());
            }
            if let Some(reason) = ownership_problem(destination, snapshot.user_id) {
                result.blockers.push(format!("The local file {reason}"));
            }
            match &snapshot.request {
                Request::Adopt { .. } => {
                    if source.kind != Kind::Missing {
                        result
                            .blockers
                            .push("Something already exists at the repository path for this file. Choose a new path so Dort can save it without replacing anything.".into());
                    }
                    regular(destination, "The local file", &mut result.blockers);
                    if file
                        .mapping
                        .source_for(snapshot.host.platform)
                        .is_some_and(observation::sensitive_path)
                    {
                        result
                            .blockers
                            .push("The repository path looks like a place for a secret. Use Files / Secrets if this file contains passwords or keys, or choose another path.".into());
                    }
                    result.destructive = true;
                    result.requires_plain_text_confirmation = destination.sensitive;
                    result.effects = vec![
                        Effect::Backup {
                            path: manifest.clone(),
                        },
                        Effect::EnsureParents {
                            path: source_path.clone(),
                            permissions: "0700".into(),
                        },
                        Effect::CopySource {
                            from: file.target_path.clone(),
                            to: source_path.clone(),
                            permissions: permissions(destination),
                        },
                        Effect::AddMapping {
                            manifest: manifest.clone(),
                            mapping: file.mapping.clone(),
                        },
                        Effect::Backup {
                            path: file.target_path.clone(),
                        },
                        Effect::Link {
                            target: file.target_path.clone(),
                            source: source_path.clone(),
                        },
                    ];
                }
                Request::Apply => {
                    regular(source, "The repository file", &mut result.blockers);
                    if destination.kind == Kind::Symlink
                        && observation::link_path(destination).as_ref() == Some(source_path)
                    {
                        result.outcome = Outcome::NoOp;
                    } else {
                        result.requires_sensitive_name_confirmation = sensitive_name;
                        match destination.kind {
                            Kind::Missing => {},
                            Kind::Regular => {
                                regular(destination, "The local file", &mut result.blockers);
                                result.effects.push(Effect::Backup { path: file.target_path.clone() });
                                result.destructive = true;
                            }
                            Kind::Symlink => result.blockers.push("A link already exists at the destination and points somewhere else. Review a takeover if offered, or move the existing link aside before applying.".into()),
                            Kind::Directory => result.blockers.push("A folder already exists at the destination. Choose another destination for the link.".into()),
                            Kind::Special => result.blockers.push("The destination is not a file Dort can back up safely. Choose another destination for the link.".into()),
                        }
                        result.effects.push(Effect::EnsureParents {
                            path: file.target_path.clone(),
                            permissions: "0700".into(),
                        });
                        result.effects.push(Effect::Link {
                            target: file.target_path.clone(),
                            source: source_path.clone(),
                        });
                    }
                }
                Request::Unmanage { mode, drift, .. } => {
                    let keep = *mode == UnmanageMode::Keep;
                    let action = if keep { "Unmanage" } else { "Delete" };
                    let target = &file.target_path;
                    let clean = result.blockers.is_empty();
                    let source_missing = source.kind == Kind::Missing;
                    let mut source_problems = vec![];
                    if source_missing {
                        source_problems.push(format!(
                            "The repository file {} is missing, so Dort cannot restore a local copy. Restore the repository file, then review Unmanage again.",
                            source_path.display()
                        ));
                    } else {
                        regular(source, "The repository file", &mut source_problems);
                    }
                    let source_ok = source_problems.is_empty();
                    let source_usable = source_ok || (source_missing && !keep);
                    let managed = destination.kind == Kind::Symlink
                        && observation::link_path(destination).as_ref() == Some(source_path);
                    let mut replace_destination = true;
                    let drifted = !managed && destination.kind != Kind::Missing;
                    if !drifted && !source_usable {
                        result.blockers.extend(source_problems.iter().cloned());
                    }
                    match destination.kind {
                        Kind::Missing => {}
                        _ if managed => {}
                        Kind::Regular | Kind::Symlink => {
                            let mut problems = vec![];
                            if destination.kind == Kind::Regular {
                                regular(destination, "The local file", &mut problems);
                            }
                            let mut choices = vec![];
                            if clean && problems.is_empty() {
                                if keep
                                    && destination.kind == Kind::Regular
                                    && (source_ok || source_missing)
                                {
                                    choices.push(DriftPolicy::KeepLocal);
                                }
                                if source_usable {
                                    choices.push(DriftPolicy::Replace);
                                }
                            }
                            let found = Drift {
                                expected_link: source_path.clone(),
                                found: destination.kind.clone(),
                                found_link: destination.link_target.clone(),
                                choices,
                            };
                            let statement = format!(
                                "{} is not the link Dort installed. Expected a link to {}; found {}.",
                                target.display(),
                                source_path.display(),
                                found.found_label()
                            );
                            let hint = match (keep, found.choices.as_slice()) {
                                (_, []) if destination.kind == Kind::Symlink => format!(
                                    "Dort will not follow it. Move it aside, then review {action} again."
                                ),
                                (_, []) => format!("Move it aside, then review {action} again."),
                                (true, [DriftPolicy::Replace]) => "Dort will not follow it. Choose Use source copy to back it up and restore the repository copy, or move it aside.".into(),
                                (true, [DriftPolicy::KeepLocal]) => "The repository source is missing. Choose Keep local copy to leave this file unchanged.".into(),
                                (true, _) => "Choose Keep local copy to leave it unchanged, or Use source copy to back it up and restore the repository copy.".into(),
                                (false, _) => "Choose Back up and delete to remove it.".into(),
                            };
                            if *drift == DriftPolicy::Refuse || !found.choices.contains(drift) {
                                if found.choices.is_empty() {
                                    result.blockers.extend(problems);
                                    if !source_usable {
                                        result.blockers.extend(source_problems);
                                    }
                                }
                                result.blockers.push(format!("{statement} {hint}"));
                            } else if *drift == DriftPolicy::KeepLocal {
                                replace_destination = false;
                            }
                            result.drift = Some(found);
                        }
                        Kind::Directory | Kind::Special => {
                            let found = Drift {
                                expected_link: source_path.clone(),
                                found: destination.kind.clone(),
                                found_link: None,
                                choices: vec![],
                            };
                            result.blockers.push(format!(
                                "{} is {}, not the link Dort installed. Move it aside, then review {action} again.",
                                target.display(),
                                found.found_label()
                            ));
                            result.drift = Some(found);
                        }
                    }
                    let remove_source = !source_missing
                        && file
                            .sources
                            .iter()
                            .any(|s| &s.path == source_path && !s.retained());
                    let mut other_sources = vec![];
                    for declared in file
                        .sources
                        .iter()
                        .filter(|s| &s.path != source_path && !s.retained())
                    {
                        let Some(entry) = &declared.entry else {
                            if file.blockers.is_empty() {
                                result.blockers.push(format!("Dort could not check the repository file for another platform: {:?}. Open a fresh review.", declared.path));
                            }
                            continue;
                        };
                        if entry.kind == Kind::Missing {
                            continue;
                        }
                        let mut problems = vec![];
                        let label = format!("Repository file {}", declared.path.display());
                        regular(entry, &label, &mut problems);
                        if problems.is_empty() {
                            other_sources.push(&declared.path);
                        } else {
                            result.blockers.extend(problems);
                            result.blockers.push(format!(
                                "Dort removes another platform's unused source only when it can back it up. Move {} aside, then review {action} again.",
                                declared.path.display()
                            ));
                        }
                    }
                    let replaced = replace_destination && destination.kind != Kind::Missing;
                    result.destructive = replaced || remove_source || !other_sources.is_empty();
                    result.requires_removal_acknowledgement = !keep && result.destructive;
                    result.effects.push(Effect::Backup {
                        path: manifest.clone(),
                    });
                    if replaced {
                        result.effects.push(Effect::Backup {
                            path: target.clone(),
                        });
                    }
                    if remove_source {
                        result.effects.push(Effect::Backup {
                            path: source_path.clone(),
                        });
                    }
                    for path in &other_sources {
                        result.effects.push(Effect::Backup {
                            path: (*path).clone(),
                        });
                    }
                    if keep && destination.kind == Kind::Missing {
                        result.effects.push(Effect::EnsureParents {
                            path: target.clone(),
                            permissions: "0700".into(),
                        });
                    }
                    if replace_destination && keep {
                        result.effects.push(Effect::Materialize {
                            source: source_path.clone(),
                            target: target.clone(),
                            permissions: permissions(source),
                        });
                    } else if replaced {
                        result.effects.push(Effect::RemoveDestination {
                            target: target.clone(),
                        });
                    }
                    if remove_source {
                        result.effects.push(Effect::RemoveSource {
                            path: source_path.clone(),
                        });
                    }
                    for path in other_sources {
                        result
                            .effects
                            .push(Effect::RemoveSource { path: path.clone() });
                    }
                    result.effects.push(Effect::RemoveMapping {
                        manifest: manifest.clone(),
                        id: file.mapping.id.clone(),
                    });
                }
            }
        } else if result.blockers.is_empty() {
            result.blockers.push("Dort could not check the repository file or destination. Refresh and open a fresh review.".into());
        }
        if !result.blockers.is_empty() {
            result.outcome = Outcome::Blocked;
            result.effects.clear();
            result.destructive = false;
            result.requires_removal_acknowledgement = false;
            result.requires_plain_text_confirmation = false;
            result.requires_sensitive_name_confirmation = false;
        }
        files.push(result);
    }
    Plan {
        schema: 1,
        preview_only: true,
        inputs: snapshot,
        files,
        warnings: vec![
            "Preview only: planning creates no backups or journals. Core execution requires explicit approval, the writer lock and independent re-observation.".into(),
            "Backups must be durable and transaction intent persisted before destructive effects. Adoption's source copy, manifest edit and link replacement are one recoverable transaction, not independent writes.".into(),
            "Sensitivity checks are heuristic. Review content privately before adoption. Comparisons show file contents only on request.".into(),
        ],
    }
}

pub(crate) fn confirm_sensitive_names<'a>(
    required: impl Iterator<Item = &'a str>,
    confirmed: &[String],
) -> Result<()> {
    let mut required: Vec<_> = required.collect();
    let mut confirmed: Vec<_> = confirmed.iter().map(String::as_str).collect();
    required.sort_unstable();
    confirmed.sort_unstable();
    if confirmed != required {
        return Err(crate::Error::Invalid(if required.is_empty() {
            "No mapping needs sensitive-name confirmation in this review".into()
        } else {
            format!(
                "Confirm exactly these sensitive-looking mapping IDs: {}",
                required.join(", ")
            )
        }));
    }
    Ok(())
}

impl Plan {
    pub fn has_blockers(&self) -> bool {
        self.files.iter().any(|f| !f.blockers.is_empty())
    }

    pub fn requires_plain_text_confirmation(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.requires_plain_text_confirmation)
    }

    pub fn sensitive_name_ids(&self) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .filter(|file| file.requires_sensitive_name_confirmation)
            .map(|file| file.id.as_str())
    }

    pub fn human(&self) -> String {
        use std::fmt::Write;
        let mut text = String::from("File review. No changes made.\n");
        for row in &self.inputs.profiles {
            let _ = writeln!(text, "Profile {}", row.label());
        }
        for link in &self.inputs.inactive_links {
            let _ = writeln!(
                text,
                "{}: No longer selected. Keep {} in place. Profiles: {}",
                link.id,
                link.target.display(),
                link.profiles.join(", ")
            );
        }
        for file in &self.files {
            let status = match file.outcome {
                Outcome::Change => "Needs changes",
                Outcome::NoOp => "No change",
                Outcome::Blocked => "Blocked",
            };
            let _ = writeln!(text, "{}: {status}", file.id);
            if let Some(input) = self
                .inputs
                .files
                .iter()
                .find(|input| input.mapping.id == file.id)
            {
                if let Some(path) = &input.source_path {
                    let _ = writeln!(
                        text,
                        "  Source: {} (permissions: {})",
                        path.display(),
                        input
                            .source
                            .as_ref()
                            .filter(|e| e.fingerprint.is_some())
                            .map_or("absent/unknown".into(), permissions)
                    );
                } else {
                    let _ = writeln!(text, "  Template: Inline in dort.toml");
                }
                if file.requires_plain_text_confirmation {
                    let _ = writeln!(
                        text,
                        "Warning: {} may contain a secret. Adoption copies it into the repository as plain text.",
                        input.target_path.display()
                    );
                }
                let _ = writeln!(
                    text,
                    "  Destination: {} (permissions: {})",
                    input.target_path.display(),
                    input
                        .destination
                        .as_ref()
                        .filter(|e| e.fingerprint.is_some())
                        .map_or("absent/unknown".into(), permissions)
                );
            }
            if file.requires_sensitive_name_confirmation {
                let _ = writeln!(
                    text,
                    "  The destination name looks sensitive. Confirm mapping ID {} only if it is safe to link.",
                    file.id
                );
            }
            if let Some(note) = file.note {
                let _ = writeln!(text, "  {note}");
            }
            if let Some(drift) = &file.drift {
                let _ = writeln!(
                    text,
                    "  Expected: a link to {}\n  Found: {}",
                    drift.expected_link.display(),
                    drift.found_label()
                );
            }
            if file.blockers.is_empty()
                && file.drift.is_some()
                && let Request::Unmanage {
                    drift: DriftPolicy::KeepLocal,
                    ..
                } = self.inputs.request
            {
                text.push_str("  Keep the local file unchanged.\n");
            }
            for blocker in &file.blockers {
                let mut lines = blocker.lines();
                if let Some(reason) = lines.next() {
                    let _ = writeln!(text, "  BLOCKED: {reason}");
                }
                for line in lines {
                    let _ = writeln!(text, "  {line}");
                }
            }
            for effect in &file.effects {
                for line in effect.to_string().lines() {
                    let _ = writeln!(text, "  {line}");
                }
            }
            if file.destructive && !file.effects.is_empty() {
                text.push_str(
                    "  Dort backs up existing files before replacing or removing them.\n",
                );
            }
            if file.requires_removal_acknowledgement {
                text.push_str("  Deleting requires a separate confirmation.\n");
            }
            if let Request::Unmanage { mode, .. } = self.inputs.request
                && let Some(input) = self.inputs.files.iter().find(|i| i.mapping.id == file.id)
            {
                if input
                    .destination
                    .as_ref()
                    .is_some_and(|d| d.kind == Kind::Missing)
                {
                    let _ = writeln!(
                        text,
                        "  {} is missing; {}",
                        input.target_path.display(),
                        if mode == UnmanageMode::Keep {
                            "Unmanage recreates it as a local copy."
                        } else {
                            "it stays absent."
                        }
                    );
                }
                for source in &input.sources {
                    if let Some(reason) = source.kept_because() {
                        let _ = writeln!(
                            text,
                            "  Keep the repository source {}: {reason}.",
                            source.path.display()
                        );
                    }
                }
            }
        }
        if matches!(self.inputs.request, Request::Adopt { .. }) {
            text.push_str("Review the file privately before adopting it. If it contains passwords or keys, use Files / Secrets instead.\n");
        }
        text
    }
}
