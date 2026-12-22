//! Bounded, metadata-only listing of repository files that `dort.toml` never names.
use crate::{
    Error, Manifest,
    discovery::{MAX_DEPTH, MAX_ENTRIES},
    git::Git,
    observation::{self, DiscoveryDirectory, ENTRY_LIMIT_ERROR, Kind},
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const FOLDERS: [&str; 3] = ["files", "templates", "secrets"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RepositoryFileCheck {
    /// Repository-relative folders whose entries were listed.
    pub folders: Vec<PathBuf>,
    /// Repository-relative regular files that no mapping, override or secret names.
    pub unreferenced: Vec<PathBuf>,
    /// Any warning means the listing may be missing files.
    pub incomplete: Vec<String>,
}

/// Lists names only. Never reads contents, follows symbolic links or writes.
pub fn check(root: &Path, manifest: &Manifest) -> RepositoryFileCheck {
    check_with_git(root, manifest, None)
}

/// Uses Git ignore rules when Git is available. Ignore check failures keep the full listing.
pub fn check_with_git(root: &Path, manifest: &Manifest, git: Option<&Git>) -> RepositoryFileCheck {
    let sources: BTreeSet<&Path> = manifest
        .files
        .iter()
        .flat_map(|file| file.source_paths())
        .map(PathBuf::as_path)
        .collect();
    let mut referenced: BTreeSet<PathBuf> = sources.iter().map(|path| path.to_path_buf()).collect();
    referenced.insert("secrets/recipients.txt".into());
    referenced.extend(
        manifest
            .scripts
            .iter()
            .flat_map(|script| std::iter::once(script.source.clone()).chain(script.inputs.clone())),
    );
    referenced.extend(
        manifest
            .secrets
            .iter()
            .map(|secret| Path::new("secrets").join(format!("{}.age", secret.id))),
    );
    let folders: BTreeSet<&Path> = FOLDERS
        .iter()
        .map(Path::new)
        .chain(sources.iter().filter_map(|path| path.parent()))
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    let mut scan = Scan {
        root,
        referenced: &referenced,
        remaining: MAX_ENTRIES,
        report: RepositoryFileCheck::default(),
    };
    for folder in folders.iter().copied().filter(|folder| {
        !folder
            .ancestors()
            .skip(1)
            .any(|parent| folders.contains(parent))
    }) {
        scan.folder(folder);
    }
    let mut report = scan.report;
    report.unreferenced.sort();
    report.unreferenced.dedup();
    if let Some(git) = git
        && let Ok(ignored) = git.ignored_paths(root, &report.unreferenced)
    {
        report.unreferenced.retain(|path| !ignored.contains(path));
    }
    report.incomplete.sort();
    report.incomplete.dedup();
    report
}

struct Scan<'a> {
    root: &'a Path,
    referenced: &'a BTreeSet<PathBuf>,
    remaining: usize,
    report: RepositoryFileCheck,
}

impl Scan<'_> {
    fn folder(&mut self, relative: &Path) {
        if self.referenced.contains(relative) {
            return;
        }
        let path = self.root.join(relative);
        let entry = match observation::inspect(&path, false) {
            Ok(entry) => entry,
            Err(error) => return self.warn(relative, &error),
        };
        match entry.kind {
            Kind::Directory => {}
            Kind::Symlink => return self.skip(relative, "symbolic link not followed"),
            Kind::Missing | Kind::Regular | Kind::Special => return,
        }
        match DiscoveryDirectory::open(&path, Some(&entry)) {
            Ok(Some(directory)) => {
                self.report.folders.push(relative.to_owned());
                self.walk(&directory, relative, 0);
            }
            Ok(None) => {}
            Err(error) => self.warn(relative, &error),
        }
    }

    fn walk(&mut self, directory: &DiscoveryDirectory, relative: &Path, depth: usize) {
        let listed = self.report.unreferenced.len();
        let names = match directory.names(self.remaining) {
            Ok(names) => names,
            Err(error) => return self.warn(relative, &error),
        };
        self.remaining -= names.len();
        for name in names {
            let Some(text) = name.to_str() else {
                let lossy = relative.join(&name).to_string_lossy().into_owned();
                self.report
                    .incomplete
                    .push(format!("{lossy}: name is not UTF-8; not checked"));
                continue;
            };
            let child = relative.join(text);
            if self.referenced.contains(&child) {
                continue;
            }
            let path = directory.path().join(text);
            let entry = match directory.inspect_child(&path) {
                Ok(entry) => entry,
                Err(error) => {
                    self.warn(&child, &error);
                    continue;
                }
            };
            match entry.kind {
                Kind::Regular => self.report.unreferenced.push(child),
                Kind::Directory if depth + 1 < MAX_DEPTH => {
                    match DiscoveryDirectory::open(&path, Some(&entry)) {
                        Ok(Some(folder)) => self.walk(&folder, &child, depth + 1),
                        Ok(None) => {}
                        Err(error) => self.warn(&child, &error),
                    }
                }
                Kind::Directory => self.skip(&child, "folder nesting limit reached"),
                Kind::Symlink => self.skip(&child, "symbolic link not followed"),
                Kind::Special => self.skip(&child, "not a regular file"),
                Kind::Missing => {}
            }
        }
        if let Err(error) = directory.verify_named() {
            self.report.unreferenced.truncate(listed);
            self.warn(relative, &error);
        }
    }

    fn skip(&mut self, path: &Path, reason: &str) {
        self.report
            .incomplete
            .push(format!("{}: {reason}; not checked", path.display()));
    }

    fn warn(&mut self, path: &Path, error: &Error) {
        let reason = match error {
            Error::Io { source, .. } => source.to_string(),
            Error::Invalid(message) if message == ENTRY_LIMIT_ERROR => {
                format!("stopped after {MAX_ENTRIES} entries")
            }
            other => other.to_string(),
        };
        self.report
            .incomplete
            .push(format!("{}: could not scan: {reason}", path.display()));
    }
}
