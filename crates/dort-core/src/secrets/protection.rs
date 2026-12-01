use super::{STORE, is_stage};
use crate::{
    Manifest, Result,
    context::HostContext,
    local::LocalConfig,
    manifest::paths_overlap,
    model::FileMode,
    observation::{self, Entry, Kind},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub(crate) struct ProtectedPaths {
    paths: Vec<PathBuf>,
    files: BTreeSet<(u64, u64)>,
}

impl ProtectedPaths {
    pub(crate) fn load(host: &HostContext, repository: Option<&Path>) -> Result<Self> {
        let config = LocalConfig::load(host)?;
        let roots: BTreeSet<_> = repository
            .into_iter()
            .chain(config.repositories.values().map(|r| r.root.as_path()))
            .collect();
        let mut this = Self {
            paths: vec![host.config_dir.clone(), host.state_dir.clone()],
            files: BTreeSet::new(),
        };
        for root in roots {
            this.paths.push(root.join(STORE));
            let path = root.join("dort.toml");
            if observation::inspect(&path, false)?.kind == Kind::Missing {
                continue;
            }
            let (manifest, _) = observation::read_manifest(&path)?;
            this.paths.extend(targets(host, root, &manifest));
        }
        for path in &this.paths {
            if let Ok(entry) = observation::inspect(path, false)
                && entry.kind == Kind::Regular
                && let Some(fp) = entry.fingerprint
            {
                this.files.insert((fp.device, fp.inode));
            }
        }
        Ok(this)
    }

    pub(crate) fn path(&self, path: &Path) -> bool {
        is_stage(path) || self.paths.iter().any(|secret| paths_overlap(path, secret))
    }

    pub(crate) fn entry(&self, entry: &Entry) -> bool {
        self.path(&entry.path)
            || entry
                .fingerprint
                .as_ref()
                .is_some_and(|f| self.files.contains(&(f.device, f.inode)))
            || observation::link_path(entry).is_some_and(|linked| {
                is_stage(&linked) || self.paths.iter().any(|secret| linked.starts_with(secret))
            })
    }
}

pub(crate) fn targets(
    host: &HostContext,
    repository: &Path,
    manifest: &Manifest,
) -> impl Iterator<Item = PathBuf> {
    manifest
        .secrets
        .iter()
        .map(|entry| &entry.target)
        .chain(
            manifest
                .files
                .iter()
                .filter(|entry| entry.mode == FileMode::Secret)
                .map(|entry| &entry.target),
        )
        .filter_map(|target| host.target_path(target, Some(repository)).ok())
}
