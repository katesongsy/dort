use super::{TEXT_LIMIT, changed, invalid, ordinary_only, stat};
use crate::{
    Result,
    context::HostContext,
    journal,
    local::LocalConfig,
    model::{FileMode, ManagedFile},
    observation::{self, Entry, Fingerprint, Kind, ParentHandle},
    pins::{self, Inventory},
    secrets::protection::ProtectedPaths,
};
use rustix::{fs::FileType, process};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::backups) enum Origin {
    RecordedHome(PathBuf),
    Ordinary(PathBuf),
    Linked(PathBuf, Box<LinkBinding>),
}

impl Origin {
    pub(super) fn home(&self) -> &Path {
        match self {
            Self::RecordedHome(path) | Self::Ordinary(path) | Self::Linked(path, _) => path,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::backups) struct LinkBinding {
    repository_id: String,
    repository: PathBuf,
    checkout: (u64, u64),
    mapping_hash: String,
    source: PathBuf,
}

impl LinkBinding {
    pub(super) fn valid(&self) -> bool {
        journal::valid_id(&self.repository_id)
            && journal::valid_id(&self.mapping_hash)
            && [&self.repository, &self.source].into_iter().all(|path| {
                path.to_str().is_some_and(|p| p.len() <= 4096)
                    && observation::validate_output_path(path).is_ok()
            })
            && self.source != self.repository
            && self.source.starts_with(&self.repository)
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum Destination {
    Ordinary(PathBuf),
    Linked(Box<LiveSource>),
}

#[derive(PartialEq, Eq)]
pub(super) struct LiveSource {
    binding: LinkBinding,
    declaration: Entry,
    home: Entry,
    others: Vec<(Entry, bool)>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VersionDestination {
    Ordinary {
        path: PathBuf,
    },
    LinkedSource {
        home_link: PathBuf,
        path: PathBuf,
        other_mapped_paths: Vec<PathBuf>,
    },
}

impl VersionDestination {
    pub fn path(&self) -> &Path {
        match self {
            Self::Ordinary { path } | Self::LinkedSource { path, .. } => path,
        }
    }
}

struct Mapping<'a> {
    repository_id: &'a str,
    repository: &'a Path,
    declaration: &'a Entry,
    file: &'a ManagedFile,
}

struct Target<'a> {
    path: PathBuf,
    mapping: Option<Mapping<'a>>,
}

impl Destination {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Ordinary(path) => path,
            Self::Linked(live) => &live.binding.source,
        }
    }

    pub(super) fn view(&self) -> VersionDestination {
        match self {
            Self::Ordinary(path) => VersionDestination::Ordinary { path: path.clone() },
            Self::Linked(live) => VersionDestination::LinkedSource {
                home_link: live.home.path.clone(),
                path: live.binding.source.clone(),
                other_mapped_paths: live
                    .others
                    .iter()
                    .map(|(entry, _)| entry.path.clone())
                    .collect(),
            },
        }
    }

    pub(super) fn linked(&self) -> Option<&LinkBinding> {
        match self {
            Self::Ordinary(_) => None,
            Self::Linked(live) => Some(&live.binding),
        }
    }

    pub(super) fn observe(
        host: &HostContext,
        origin: &Origin,
    ) -> Result<(Self, ParentHandle, Fingerprint)> {
        let home = origin.home();
        if !home.starts_with(&host.home) || home == host.home {
            return Err(invalid("Only original files inside Home can be restored."));
        }
        guard_path(home)?;
        let (handle, fp) = open(home)?;
        let local = LocalConfig::load(host)?;
        for path in [&host.config_dir, &host.state_dir]
            .into_iter()
            .chain(local.repositories.values().map(|r| &r.root))
        {
            if overlaps_entry(home, path, &handle, &fp)? {
                return Err(invalid(
                    "The original is inside Dort state, configuration, or a registered repository.",
                ));
            }
        }
        let inventory = Inventory::load(host)?;
        inventory.guard_target(home)?;
        let mut manifests = vec![];
        for (id, repo) in &local.repositories {
            let path = repo.root.join("dort.toml");
            if observation::inspect(&path, false)?.kind == Kind::Missing {
                continue;
            }
            let (manifest, entry) = observation::read_manifest(&path)?;
            manifests.push((id, &repo.root, manifest, entry.stable_parents()));
        }
        let mut targets = vec![];
        for (id, repository, manifest, entry) in &manifests {
            for file in &manifest.files {
                targets.push(Target {
                    path: host.target_path(&file.target, Some(repository))?,
                    mapping: Some(Mapping {
                        repository_id: id,
                        repository,
                        declaration: entry,
                        file,
                    }),
                });
            }
            for secret in &manifest.secrets {
                targets.push(Target {
                    path: host.target_path(&secret.target, Some(repository))?,
                    mapping: None,
                });
            }
        }
        let mut matched = None;
        for target in &targets {
            if overlaps_entry(home, &target.path, &handle, &fp)? {
                if matched.is_some() || target.path != home {
                    return Err(invalid(
                        "More than one path or mapping may refer to this original.",
                    ));
                }
                matched = Some(target);
            }
        }
        let Some(target) = matched else {
            if matches!(origin, Origin::Linked(..)) {
                return Err(changed());
            }
            require_ordinary(&handle, &fp)?;
            return Ok((Self::Ordinary(home.to_owned()), handle, fp));
        };
        let mapping = target
            .mapping
            .as_ref()
            .filter(|mapping| mapping.file.mode == FileMode::Link);
        let Some(mapping) = mapping.filter(|_| !matches!(origin, Origin::Ordinary(_))) else {
            return Err(invalid(
                "Dort manages the original path. Use Files or Secrets to change it.",
            ));
        };
        let source = mapping
            .file
            .source_for(host.platform)
            .map(|source| mapping.repository.join(source))
            .ok_or_else(changed)?;
        let direct: PathBuf = source.components().collect();
        let link = observation::inspect(home, false)?.stable_parents();
        if source.as_os_str() != direct.as_os_str()
            || !pins::owned_link(&link, &source)
            || link.link_target.as_deref().map(Path::as_os_str) != Some(source.as_os_str())
            || link.fingerprint.as_ref() != Some(&fp)
            || !observation::same_parent_identity_and_access(&link.parents, &handle.parents)
        {
            return Err(invalid(
                "The original must be an owned Home link to its live repository source.",
            ));
        }
        let checkout = mapping
            .declaration
            .parents
            .last()
            .filter(|p| p.path == mapping.repository)
            .ok_or_else(changed)?;
        let binding = LinkBinding {
            repository_id: mapping.repository_id.into(),
            repository: mapping.repository.to_owned(),
            checkout: (checkout.fingerprint.device, checkout.fingerprint.inode),
            mapping_hash: journal::digest(journal::encode(mapping.file)?.as_bytes()),
            source,
        };
        if let Origin::Linked(_, expected) = origin
            && **expected != binding
        {
            return Err(changed());
        }
        let source = &binding.source;
        guard_path(source)?;
        inventory.guard_target(source)?;
        let (source_handle, source_fp) = open(source)?;
        require_ordinary(&source_handle, &source_fp)?;
        guard_checkout(mapping.repository, source)?;
        for repo in local
            .repositories
            .values()
            .filter(|r| r.root != mapping.repository)
        {
            if overlaps_entry(source, &repo.root, &source_handle, &source_fp)? {
                return Err(invalid(
                    "The live source overlaps another registered repository.",
                ));
            }
        }
        let protected = ProtectedPaths::load_with_config(host, &local, None)?;
        if protected.pin_path(home) || protected.entry(&link) {
            return Err(invalid("The Home link is in a protected path."));
        }
        let current_checkout = source_handle
            .parents
            .iter()
            .find(|p| p.path == mapping.repository)
            .ok_or_else(changed)?;
        if !observation::same_parent_identity_and_access(
            std::slice::from_ref(current_checkout),
            std::slice::from_ref(checkout),
        ) || mapping
            .declaration
            .fingerprint
            .as_ref()
            .is_none_or(|fp| fp.mode & 0o7022 != 0)
        {
            return Err(changed());
        }
        let live = pins::live_source(mapping.repository, source, &protected)?;
        if live.fingerprint.as_ref() != Some(&source_fp)
            || !observation::same_parent_identity_and_access(&live.parents, &source_handle.parents)
        {
            return Err(changed());
        }
        let mut others = vec![];
        for other in &targets {
            if overlaps_entry(source, &other.path, &source_handle, &source_fp)? {
                return Err(invalid("The live source overlaps a managed destination."));
            }
            let Some(other_mapping) = &other.mapping else {
                continue;
            };
            let file = other_mapping.file;
            let repo = other_mapping.repository;
            if file.mode != FileMode::Link {
                for path in file.source_paths() {
                    if overlaps_entry(source, &repo.join(path), &source_handle, &source_fp)? {
                        return Err(invalid(
                            "Another mapping uses the live source to generate a file.",
                        ));
                    }
                }
                continue;
            }
            let Some(path) = file.source_for(host.platform).map(|path| repo.join(path)) else {
                continue;
            };
            if std::ptr::eq(target, other)
                || !overlaps_entry(source, &path, &source_handle, &source_fp)?
            {
                continue;
            }
            if path != *source
                || targets.iter().any(|candidate| {
                    !std::ptr::eq(candidate, other) && pins::overlap(&candidate.path, &other.path)
                })
            {
                return Err(invalid(
                    "Another mapping aliases the live source or its Home path.",
                ));
            }
            guard_path(&other.path)?;
            pins::guard_target_scope(&other.path, &local, &protected)?;
            let handle = observation::checked_parent(&other.path)?;
            let entry = observation::inspect(&other.path, false)?.stable_parents();
            if !observation::same_parent_identity_and_access(&handle.parents, &entry.parents) {
                return Err(changed());
            }
            let pinned = if let Some((id, file)) = inventory.reservation(&other.path) {
                let retained = inventory
                    .group(Some(id))
                    .and_then(|group| {
                        let pin = group.pins.get(file)?;
                        (id == other_mapping.repository_id
                            && file == other_mapping.file.id
                            && pin.matches(host, repo, other_mapping.file))
                        .then(|| group.retained(host, id, pin))
                    })
                    .ok_or_else(changed)??;
                if !pins::owned_link(&entry, &retained) {
                    return Err(invalid(
                        "Another Home path mapped to this source has a changed pin.",
                    ));
                }
                true
            } else {
                false
            };
            others.push((entry, pinned));
        }
        others.sort_by(|a, b| a.0.path.cmp(&b.0.path));
        Ok((
            Self::Linked(Box::new(LiveSource {
                binding,
                declaration: mapping.declaration.clone(),
                home: link,
                others,
            })),
            source_handle,
            source_fp,
        ))
    }
}

fn guard_path(path: &Path) -> Result<()> {
    if observation::sensitive_path(path)
        || path.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_ascii_lowercase();
            name == ".git"
                || name == "dort.toml"
                || name.starts_with(".dort-")
                || name.ends_with(".age")
        })
    {
        return Err(invalid(
            "This file is in a protected path. Use copy to export the saved file.",
        ));
    }
    Ok(())
}

fn open(path: &Path) -> Result<(ParentHandle, Fingerprint)> {
    let handle = observation::checked_parent(path)?;
    if handle.missing {
        return Err(invalid(
            "The file's folder is missing. Use copy to export the saved file.",
        ));
    }
    let fp = stat(&handle.directory, &handle.name, path)?;
    if fp.size < 0 || fp.size as u64 > TEXT_LIMIT {
        return Err(invalid("Text review supports files up to 256 KiB."));
    }
    Ok((handle, fp))
}

fn require_ordinary(handle: &ParentHandle, fp: &Fingerprint) -> Result<()> {
    if FileType::from_raw_mode(fp.mode as _) != FileType::RegularFile
        || fp.uid != process::geteuid().as_raw()
        || fp.links != 1
        || fp.mode & 0o7022 != 0
        || !handle
            .parents
            .last()
            .is_some_and(|p| p.fingerprint.uid == fp.uid)
    {
        return Err(ordinary_only());
    }
    Ok(())
}

fn overlaps_entry(
    path: &Path,
    other: &Path,
    handle: &ParentHandle,
    fp: &Fingerprint,
) -> Result<bool> {
    Ok(pins::overlap(path, other)
        || observation::inspect(other, false)?
            .fingerprint
            .is_some_and(|other| {
                let same_inode = |candidate: &Fingerprint| {
                    candidate.device == other.device && candidate.inode == other.inode
                };
                same_inode(fp) || handle.parents.iter().any(|p| same_inode(&p.fingerprint))
            }))
}

fn guard_checkout(repository: &Path, source: &Path) -> Result<()> {
    if !matches!(
        observation::inspect(&repository.join(".git"), false)?.kind,
        Kind::Directory | Kind::Regular
    ) {
        return Err(invalid("The live source needs a registered Git checkout."));
    }
    for parent in source.ancestors().skip(1).take_while(|p| *p != repository) {
        if observation::inspect(&parent.join(".git"), false)?.kind != Kind::Missing {
            return Err(invalid("The live source is inside another Git checkout."));
        }
    }
    Ok(())
}
