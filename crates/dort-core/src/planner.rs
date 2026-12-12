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
use serde::Serialize;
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
    Adopt { mapping: ManagedFile },
    Unmanage { id: String, mode: UnmanageMode },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmanageMode {
    Keep,
    Remove,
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
                        "Pinned links cannot be adopted or unmanaged. Use Files to review the pin."
                            .into(),
                    ));
                }
                if !pin.matches(self.host, self.repository, &mapping) {
                    return Err(Error::Invalid(
                        "Pin no longer matches its file mapping.".into(),
                    ));
                }
                source = Some(crate::pins::retained_entry(&source_path, &pin.blob)?);
                observation::checked_parent(&target_path)?;
                let entry = observation::inspect(&target_path, false)?;
                if !crate::pins::owned_link(&entry, &source_path) {
                    return Err(Error::Invalid(
                        "Pinned Home link needs repair. Use Files to repair it.".into(),
                    ));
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
            });
        }
        if let Err(error) = self.inventory.guard_target(&target_path) {
            blockers.push(error.to_string());
        }
        let source_path = mapping
            .source_for(self.host.platform)
            .map(|p| self.repository.join(p));
        if !environment && !mapping.requires.is_empty() {
            blockers.push(format!(
                "Requires {}. Choose Review environment in Files, or run dort environment plan.",
                mapping.requires.join(", ")
            ));
        }
        let hash = blockers.is_empty();
        let mut capture = |path: &Path| match (|| {
            let blocked = || Error::Invalid("Path overlaps a protected secret file.".into());
            if self.protected.path(path) {
                return Err(blocked());
            }
            observation::inspect_link_file_checked(path, hash, |entry| {
                if self.protected.entry(entry) {
                    return Err(blocked());
                }
                Ok(())
            })
        })() {
            Ok(entry) => Some(entry),
            Err(error) => {
                blockers.push(error.to_string());
                None
            }
        };
        let source = source_path.as_deref().and_then(&mut capture);
        let destination = capture(&target_path);
        Ok(FileSnapshot {
            mapping,
            source_path,
            target_path,
            pinned: None,
            source,
            destination,
            blockers,
        })
    }
}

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
        return Err(Error::Invalid("adoption mapping must be active".into()));
    }
    if !mapping.overrides.is_empty() {
        return Err(Error::Invalid(
            "adoption cannot create platform overrides".into(),
        ));
    }
    let source = mapping
        .source
        .as_deref()
        .filter(|_| mapping.mode == FileMode::Link)
        .ok_or_else(|| Error::Invalid("Adoption requires a link and repository source.".into()))?;
    if manifest
        .files
        .iter()
        .flat_map(ManagedFile::source_paths)
        .any(|existing| crate::manifest::paths_overlap(existing, source))
    {
        return Err(Error::Invalid(
            "Source overlaps an existing mapping. Choose a different repository source.".into(),
        ));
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
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: u32,
    pub preview_only: bool,
    pub inputs: Snapshot,
    pub files: Vec<FilePlan>,
    pub warnings: Vec<String>,
}

fn regular(entry: &Entry, label: &str, user_id: u32, blockers: &mut Vec<String>) {
    if entry.kind != Kind::Regular {
        blockers.push(format!(
            "{label} must be a regular file (found {:?})",
            entry.kind
        ));
        return;
    }
    if entry
        .fingerprint
        .as_ref()
        .is_none_or(|f| f.links != 1 || f.uid != user_id || f.mode & 0o7000 != 0)
    {
        blockers.push(format!(
            "{label} must be owned by this user, single-link, without special permission bits"
        ));
    }
    if entry.sha256.is_none() {
        if entry.sensitive {
            blockers.push(format!("{label} appears sensitive; use Secrets in Files"));
        } else {
            blockers.push(format!("{label} has no safe content fingerprint"));
        }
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
        if !environment && !file.mapping.requires.is_empty() {
            result
                .blockers
                .push("tool prerequisite verification is unsupported".into());
        }
        if let (Some(source_path), Some(source), Some(destination)) =
            (&file.source_path, &file.source, &file.destination)
        {
            if !matches!(snapshot.request, Request::Adopt { .. }) && destination.sensitive {
                result
                    .blockers
                    .push("destination appears sensitive; use Secrets in Files".into());
            }
            if destination
                .fingerprint
                .as_ref()
                .is_some_and(|f| f.links != 1 || f.uid != snapshot.user_id)
            {
                result
                    .blockers
                    .push("destination must be owned by this user and not hard-linked".into());
            }
            match &snapshot.request {
                Request::Adopt { .. } => {
                    if source.kind != Kind::Missing {
                        result
                            .blockers
                            .push("adoption source must not exist".into());
                    }
                    regular(
                        destination,
                        "destination",
                        snapshot.user_id,
                        &mut result.blockers,
                    );
                    if observation::sensitive_path(source_path) {
                        result
                            .blockers
                            .push("adoption source path appears sensitive".into());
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
                    regular(source, "source", snapshot.user_id, &mut result.blockers);
                    if destination.kind == Kind::Symlink
                        && observation::link_path(destination).as_ref() == Some(source_path)
                    {
                        result.outcome = Outcome::NoOp;
                    } else {
                        match destination.kind {
                            Kind::Missing => {},
                            Kind::Regular => {
                                regular(destination, "destination", snapshot.user_id, &mut result.blockers);
                                result.effects.push(Effect::Backup { path: file.target_path.clone() });
                                result.destructive = true;
                            }
                            _ => result.blockers.push("destination is a foreign/broken link, directory or special file; replacement is refused".into()),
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
                Request::Unmanage { mode, .. } => {
                    regular(source, "source", snapshot.user_id, &mut result.blockers);
                    if destination.kind != Kind::Symlink
                        || observation::link_path(destination).as_ref() != Some(source_path)
                    {
                        result.blockers.push("unmanage requires the currently correct managed link; destination drift is refused".into());
                    }
                    result.destructive = true;
                    result.requires_removal_acknowledgement = *mode == UnmanageMode::Remove;
                    result.effects.push(Effect::Backup {
                        path: manifest.clone(),
                    });
                    result.effects.push(Effect::Backup {
                        path: file.target_path.clone(),
                    });
                    result.effects.push(match mode {
                        UnmanageMode::Keep => Effect::Materialize {
                            source: source_path.clone(),
                            target: file.target_path.clone(),
                            permissions: permissions(source),
                        },
                        UnmanageMode::Remove => Effect::RemoveDestination {
                            target: file.target_path.clone(),
                        },
                    });
                    result.effects.push(Effect::RemoveMapping {
                        manifest: manifest.clone(),
                        id: file.mapping.id.clone(),
                    });
                }
            }
        } else if result.blockers.is_empty() {
            result.blockers.push("incomplete observation".into());
        }
        if !result.blockers.is_empty() {
            result.outcome = Outcome::Blocked;
            result.effects.clear();
            result.destructive = false;
            result.requires_removal_acknowledgement = false;
            result.requires_plain_text_confirmation = false;
        }
        files.push(result);
    }
    Plan { schema: 1, preview_only: true, inputs: snapshot, files, warnings: vec!["Preview only: planning creates no backups or journals. Core execution requires explicit approval, the writer lock and independent re-observation.".into(), "Backups must be durable and transaction intent persisted before destructive effects. Adoption's source copy, manifest edit and link replacement are one recoverable transaction, not independent writes.".into(), "Sensitivity checks are heuristic. Review content privately before adoption; no file contents are printed. Unmanage always retains the repository source.".into()] }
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

    pub fn human(&self) -> String {
        use std::fmt::Write;
        let mut text = String::from("Read-only plan (schema 1; not executable)\n");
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
            let _ = writeln!(text, "{}: {:?}", file.id, file.outcome);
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
            if let Some(note) = file.note {
                let _ = writeln!(text, "  {note}");
            }
            for blocker in &file.blockers {
                let _ = writeln!(text, "  BLOCKED: {blocker}");
            }
            for effect in &file.effects {
                let _ = writeln!(text, "  {effect:?}");
            }
            if file.destructive {
                text.push_str(
                    "  Destructive destination replacement/removal; durable backup required.\n",
                );
            }
            if file.requires_removal_acknowledgement {
                text.push_str("  Separate destructive-removal acknowledgement required.\n");
            }
        }
        for warning in &self.warnings {
            let _ = writeln!(text, "Warning: {warning}");
        }
        text
    }
}
