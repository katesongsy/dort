//! Bounded discovery under hidden HOME entries.
use crate::{
    Result,
    context::HostContext,
    local::LocalConfig,
    observation::{self, DiscoveryDirectory, Entry, Kind, LinkState},
    pins::{self, CommitOid},
    secrets::protection::ProtectedPaths,
};
use serde::Serialize;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

pub(crate) const MAX_DEPTH: usize = 8;
pub(crate) const MAX_ENTRIES: usize = 100_000;
const PREVIEW_LIMIT: u64 = 64 * 1024;
const LARGE_CONTENT: &str = "Content withheld: exceeds 64 KiB preview limit";

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub entry: Entry,
    pub link_state: Option<LinkState>,
    pub supported_for_adoption: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub warnings: Vec<String>,
    pub sensitivity_notice: &'static str,
}

/// Ephemeral selected-file disclosure. Deliberately not Debug, Clone or Serialize.
pub struct SelectedContent {
    text: String,
    followed: Option<PathBuf>,
}
impl SelectedContent {
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Link target whose content these bytes came from, when preview followed one.
    pub fn followed(&self) -> Option<&Path> {
        self.followed.as_deref()
    }
}

fn preview(
    path: &Path,
    entry: &observation::Entry,
) -> std::result::Result<SelectedContent, &'static str> {
    let fp = entry.fingerprint.as_ref().ok_or("File unavailable")?;
    if fp.mode & 0o7000 != 0 {
        return Err("Special permission bits; content withheld");
    }
    if fp.size < 0 || fp.size as u64 > PREVIEW_LIMIT {
        return Err(LARGE_CONTENT);
    }
    let handle = observation::parent_handle(path).map_err(|_| "Unsafe parent; content withheld")?;
    if !observation::same_parent_identity_and_access(&handle.parents, &entry.parents) {
        return Err("Parent changed; content withheld");
    }
    let bytes = observation::read_checked_bounded(&handle, path, fp, PREVIEW_LIMIT)
        .map_err(|_| "File changed or unavailable; content withheld")?;
    if observation::inspect(path, false).ok().is_none_or(|after| {
        after.kind != Kind::Regular
            || after.fingerprint.as_ref() != Some(fp)
            || !observation::same_parent_identity_and_access(&after.parents, &entry.parents)
    }) {
        return Err("File or parent changed; content withheld");
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "Binary/non-UTF-8 content withheld")?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{1b}'))
    {
        return Err("Binary content withheld");
    }
    Ok(SelectedContent {
        text: text.to_owned(),
        followed: None,
    })
}

/// Both copies behind an Unmanage copy choice, read only for display.
/// Deliberately not Debug, Clone or Serialize, so plans, journals and logs never hold them.
pub struct DriftCopies {
    local: String,
    source: String,
}
impl DriftCopies {
    pub fn local(&self) -> &str {
        &self.local
    }
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// Read the regular Home file and repository source exactly as the review observed them.
/// Links are never followed; changed, large, binary or protected content is withheld.
pub fn drift_copies(
    host: &HostContext,
    repository: &Path,
    file: &crate::planner::FileSnapshot,
) -> std::result::Result<DriftCopies, String> {
    let (Some(local), Some(source)) = (&file.destination, &file.source) else {
        return Err("Not observed; review again".into());
    };
    let reason = match (&local.kind, &source.kind) {
        (Kind::Regular, Kind::Regular) => None,
        (Kind::Missing, _) => Some("The local file is missing; nothing to compare"),
        (Kind::Symlink, _) => Some("The Home path is a link; Dort does not follow it"),
        (Kind::Directory | Kind::Special, _) => {
            Some("The Home path is not a regular file; nothing to compare")
        }
        (_, Kind::Missing) => Some("The repository source is missing; nothing to compare"),
        _ => Some("The repository source is not a regular file; content withheld"),
    };
    if let Some(reason) = reason {
        return Err(reason.into());
    }
    let protected = preview_protection(host, Some(repository))?;
    let read = |entry: &Entry| {
        if protected.path(&entry.path) || protected.entry(entry) {
            return Err(SECRET_CONTENT);
        }
        if entry.sensitive {
            return Err("Sensitive-looking path; content withheld");
        }
        let fp = entry.fingerprint.as_ref().ok_or("File unavailable")?;
        if fp.links != 1 || fp.uid != rustix::process::geteuid().as_raw() {
            return Err("Only owned, single-link ordinary files can be compared");
        }
        let reviewed = entry
            .sha256
            .as_deref()
            .ok_or("No reviewed content fingerprint; content withheld")?;
        let content = preview(&entry.path, entry)?;
        if crate::journal::digest(content.text.as_bytes()) != reviewed {
            return Err("File changed since the review; review again");
        }
        Ok(content.text)
    };
    Ok(DriftCopies {
        local: read(local).map_err(|e| format!("Local copy: {e}"))?,
        source: read(source).map_err(|e| format!("Source copy: {e}"))?,
    })
}

/// Preview any selected path, following one link so its target content is shown.
pub fn selected_content_path(
    host: &HostContext,
    repository: Option<&Path>,
    path: &Path,
) -> std::result::Result<SelectedContent, &'static str> {
    let protected = preview_protection(host, repository)?;
    let entry =
        observation::inspect(path, false).map_err(|_| "File unavailable; content withheld")?;
    if protected.entry(&entry) {
        return Err(SECRET_CONTENT);
    }
    match entry.kind {
        Kind::Regular => preview(path, &entry),
        Kind::Symlink => {
            let target =
                observation::link_path(&entry).ok_or("Unreadable link; content withheld")?;
            let followed =
                observation::inspect(&target, false).map_err(|_| "Link target unavailable")?;
            if protected.entry(&followed) {
                return Err(SECRET_CONTENT);
            }
            if followed.kind != Kind::Regular {
                return Err("Link target is not a regular file");
            }
            let mut content = preview(&target, &followed)?;
            content.followed = Some(target);
            Ok(content)
        }
        Kind::Missing => Err("File missing; content withheld"),
        _ => Err("Only regular files or links to them can be previewed"),
    }
}

pub fn selected_pinned_content(
    host: &HostContext,
    repository: &Path,
    mapping_id: &str,
    target: &Path,
    commit: &CommitOid,
) -> std::result::Result<SelectedContent, &'static str> {
    const CHANGED: &str = "Pin or file settings changed; content withheld";
    const HOME_LINK: &str = "Home link does not match the pin; content withheld";
    const SAVED_COPY: &str = "Saved copy could not be verified; content withheld";
    let (local, config) = LocalConfig::load_bound(host).map_err(|_| CHANGED)?;
    let repository_id = local.repository_id(repository).ok_or(CHANGED)?;
    let (group, record) = pins::active(host, repository_id).map_err(|_| CHANGED)?;
    let group = group
        .filter(|group| &group.active == commit)
        .ok_or(CHANGED)?;
    let pin = group
        .pins
        .get(mapping_id)
        .filter(|pin| pin.target == target)
        .ok_or(CHANGED)?;
    let (manifest, declaration) =
        observation::read_manifest(&repository.join("dort.toml")).map_err(|_| CHANGED)?;
    if !manifest
        .files
        .iter()
        .any(|mapping| mapping.id == mapping_id && pin.matches(host, repository, mapping))
    {
        return Err(CHANGED);
    }
    let protected =
        ProtectedPaths::load_with_config(host, &local, Some((repository, Some(&manifest))))
            .map_err(|_| "Could not check protected files; content withheld")?;
    pins::guard_target_scope(target, &local, &protected).map_err(|_| SECRET_CONTENT)?;

    let saved = group
        .retained(host, repository_id, pin)
        .map_err(|_| SAVED_COPY)?;
    let parent = observation::checked_parent(target).map_err(|_| HOME_LINK)?;
    let link = observation::inspect(target, false).map_err(|_| HOME_LINK)?;
    if !pins::owned_link(&link, &saved)
        || link.link_target.as_deref().map(Path::as_os_str) != Some(saved.as_os_str())
        || !observation::same_parent_identity_and_access(&parent.parents, &link.parents)
    {
        return Err(HOME_LINK);
    }
    if pin.blob.size > PREVIEW_LIMIT {
        return Err(LARGE_CONTENT);
    }
    let entry = pins::retained_entry(&saved, &pin.blob).map_err(|_| SAVED_COPY)?;
    let mut content = preview(&saved, &entry)?;
    if crate::journal::digest(content.text.as_bytes()) != pin.blob.sha256 {
        return Err(SAVED_COPY);
    }
    for (mut before, reason) in [
        (config, CHANGED),
        (declaration, CHANGED),
        (record, CHANGED),
        (link, HOME_LINK),
    ] {
        let after = observation::inspect(&before.path, false).map_err(|_| reason)?;
        before.sha256 = None;
        if before.stable_parents() != after.stable_parents() {
            return Err(reason);
        }
    }
    content.followed = Some(saved);
    Ok(content)
}
/// Only the selected eligible discovery entry may be read. Errors never contain bytes.
pub fn selected_content(
    host: &HostContext,
    repository: Option<&Path>,
    expected: &Entry,
) -> std::result::Result<SelectedContent, &'static str> {
    let protected = preview_protection(host, repository)?;
    let path = &expected.path;
    if protected.entry(expected) {
        return Err(SECRET_CONTENT);
    }
    let relative = path.strip_prefix(&host.home).map_err(|_| "Outside HOME")?;
    if crate::discovery_ignore::Rules::load(host)
        .map_err(|_| "Discovery preferences unavailable; content withheld")?
        .excludes(relative)
    {
        return Err("Ignored path; content withheld");
    }
    let count = relative.components().count();
    if count == 0
        || count > MAX_DEPTH
        || !relative.as_os_str().as_encoded_bytes().starts_with(b".")
        || excluded(path, &host.home)
        || path.starts_with(&host.config_dir)
        || path.starts_with(&host.state_dir)
        || host.target_path(path, repository).is_err()
    {
        return Err("Protected or excluded path; content withheld");
    }
    let current =
        observation::inspect(path, false).map_err(|_| "File unavailable; content withheld")?;
    if current.path != expected.path
        || current.kind != expected.kind
        || current.fingerprint != expected.fingerprint
        || current.link_target != expected.link_target
        || !observation::same_parent_identity_and_access(&current.parents, &expected.parents)
    {
        return Err("Changed or ineligible file; content withheld");
    }
    match current.kind {
        Kind::Regular => {
            let fp = current.fingerprint.as_ref().ok_or("File unavailable")?;
            if fp.links != 1 || fp.uid != rustix::process::geteuid().as_raw() {
                return Err("Only owned, single-link ordinary files can be previewed");
            }
            preview(path, &current)
        }
        Kind::Symlink => {
            let target =
                observation::link_path(&current).ok_or("Unreadable link; content withheld")?;
            let followed =
                observation::inspect(&target, false).map_err(|_| "Link target unavailable")?;
            if protected.entry(&followed) {
                return Err(SECRET_CONTENT);
            }
            if followed.kind != Kind::Regular {
                return Err("Link target is not a regular file");
            }
            let mut content = preview(&target, &followed)?;
            content.followed = Some(target);
            Ok(content)
        }
        _ => Err("Changed or ineligible file; content withheld"),
    }
}

const SECRET_CONTENT: &str = "Protected secret path; content withheld";

fn preview_protection(
    host: &HostContext,
    repository: Option<&Path>,
) -> std::result::Result<ProtectedPaths, &'static str> {
    ProtectedPaths::load(host, repository)
        .map_err(|_| "Could not check protected files; content withheld")
}

pub fn discover(host: &HostContext, repository: Option<&Path>) -> Result<Discovery> {
    let ignores = crate::discovery_ignore::Rules::load(host)?;
    let protected = ProtectedPaths::load(host, repository)?;
    let mut report = Discovery {
        candidates: vec![],
        warnings: vec![],
        sensitivity_notice: "Metadata-only exclusions are a heuristic, not a guarantee that files contain no secrets. Adoption requires a separate content review.",
    };
    if let Some(directory) = DiscoveryDirectory::open(&host.home, None)?
        && !observation::sensitive_path(&host.home)
    {
        Walker {
            host,
            repository,
            ignores: &ignores,
            remaining: MAX_ENTRIES,
            report: &mut report,
        }
        .walk(&directory, 0)?;
    }
    report
        .candidates
        .retain(|candidate| !protected.entry(&candidate.entry));
    report
        .candidates
        .sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
    report.warnings.sort();
    Ok(report)
}

fn excluded(path: &Path, home: &Path) -> bool {
    observation::sensitive_path(path)
        || path
            .strip_prefix(home)
            .unwrap_or(path)
            .components()
            .any(|part| excluded_name(part.as_os_str()))
}

fn excluded_name(name: &OsStr) -> bool {
    let name = name.as_encoded_bytes();
    let lower;
    let name = if name.iter().any(u8::is_ascii_uppercase) {
        lower = name.to_ascii_lowercase();
        lower.as_slice()
    } else {
        name
    };
    [
        ".cache",
        "cache",
        "caches",
        ".local",
        ".git",
        ".cargo",
        ".rustup",
        ".npm",
        "node_modules",
        "target",
        "dist",
        "build",
        "logs",
        "history",
        ".zsh_history",
        ".bash_history",
        ".docker",
        "google",
        "chromium",
        "chrome",
        "firefox",
        "bravesoftware",
        "microsoft-edge",
        "opera",
        "vivaldi",
        "librewolf",
        "safari",
        ".mozilla",
        ".vscode",
        "browser",
        "browsers",
        "keyring",
        "keyrings",
        ".ds_store",
        "generated",
        "__pycache__",
        ".venv",
        "venv",
        "tmp",
        "temp",
    ]
    .iter()
    .any(|excluded| excluded.as_bytes() == name)
}

struct Walker<'a> {
    host: &'a HostContext,
    repository: Option<&'a Path>,
    ignores: &'a crate::discovery_ignore::Rules,
    remaining: usize,
    report: &'a mut Discovery,
}

impl Walker<'_> {
    fn walk(&mut self, directory: &DiscoveryDirectory, depth: usize) -> Result<()> {
        let candidates = self.report.candidates.len();
        let warnings = self.report.warnings.len();
        let result = self.walk_children(directory, depth);
        if let Err(error) = directory.verify_named() {
            self.report.candidates.truncate(candidates);
            self.report.warnings.truncate(warnings);
            return Err(error);
        }
        result
    }

    fn walk_children(&mut self, directory: &DiscoveryDirectory, depth: usize) -> Result<()> {
        let host = self.host;
        let repository = self.repository;
        for name in directory.names(MAX_ENTRIES)? {
            if self.remaining == 0 {
                return Err(crate::Error::Invalid(
                    "discovery entry limit exceeded".into(),
                ));
            }
            self.remaining -= 1;
            if depth == 0 && !name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if excluded_name(&name) || observation::sensitive_name(&name) {
                continue;
            }
            let path = directory.path().join(name);
            if self
                .ignores
                .excludes(path.strip_prefix(&host.home).expect("discovery under HOME"))
                || path.starts_with(&host.config_dir)
                || path.starts_with(&host.state_dir)
                || repository.is_some_and(|repo| path.starts_with(repo))
            {
                continue;
            }
            let protected_container = host.target_path(&path, repository).is_err();
            observation::validate_output_path(&path)?;
            let entry = match directory.inspect_child(&path) {
                Ok(entry) => entry,
                Err(error) => {
                    self.report.warnings.push(error.to_string());
                    continue;
                }
            };
            let link_state = if entry.kind == Kind::Symlink {
                Some(observation::link_state(&entry)?)
            } else {
                None
            };
            let supported_for_adoption = entry.kind == Kind::Regular
                && entry.fingerprint.as_ref().is_some_and(|f| {
                    f.links == 1
                        && f.uid == rustix::process::geteuid().as_raw()
                        && f.mode & 0o7000 == 0
                });
            if entry.kind == Kind::Directory && depth + 1 < MAX_DEPTH {
                let result = DiscoveryDirectory::open(&path, Some(&entry)).and_then(|child| {
                    if let Some(child) = child {
                        self.walk(&child, depth + 1)?;
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    self.report.warnings.push(error.to_string());
                }
            }
            if !protected_container {
                self.report.candidates.push(Candidate {
                    entry,
                    link_state,
                    supported_for_adoption,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Architecture, Platform};

    #[test]
    fn larger_scan_still_enforces_directory_and_shared_recursive_budgets() {
        let sandbox = tempfile::tempdir().unwrap();
        let home = sandbox.path().canonicalize().unwrap().join("home");
        for directory in [".a", ".b"] {
            std::fs::create_dir_all(home.join(directory)).unwrap();
            std::fs::write(home.join(directory).join("settings"), "ordinary settings").unwrap();
        }
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let mut report = discover(&host, None).unwrap();
        assert_eq!(report.candidates.len(), 4);
        report.candidates.clear();
        // Exercise exhaustion with a small shared budget, not 100,001 fixture files.
        let directory = DiscoveryDirectory::open(&host.home, None).unwrap().unwrap();
        let ignores = crate::discovery_ignore::Rules::default();
        let mut walker = Walker {
            host: &host,
            repository: None,
            ignores: &ignores,
            remaining: 3,
            report: &mut report,
        };
        walker.walk(&directory, 0).unwrap();
        assert_eq!(walker.remaining, 0);
        assert_eq!(report.candidates.len(), 3);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("limit"))
        );
        assert!(directory.names(1).is_err());
        assert_eq!(directory.names(2).unwrap().len(), 2);
    }

    #[test]
    fn replaced_directory_does_not_publish_entries_from_its_old_location() {
        let sandbox = tempfile::tempdir().unwrap();
        let home = sandbox.path().canonicalize().unwrap().join("home");
        std::fs::create_dir(&home).unwrap();
        let keep = home.join(".keep");
        std::fs::write(&keep, "settings").unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let mut report = discover(&host, None).unwrap();

        let path = host.home.join(".plugins");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("old"), "settings").unwrap();
        let entry = observation::inspect(&path, false).unwrap();
        let directory = DiscoveryDirectory::open(&path, Some(&entry))
            .unwrap()
            .unwrap();
        std::fs::rename(&path, host.home.join(".moved")).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("new"), "settings").unwrap();
        assert!(DiscoveryDirectory::open(&path, Some(&entry)).is_err());

        let result = Walker {
            host: &host,
            repository: None,
            ignores: &crate::discovery_ignore::Rules::default(),
            remaining: MAX_ENTRIES,
            report: &mut report,
        }
        .walk(&directory, 1);
        assert!(matches!(result, Err(crate::Error::Invalid(_))));
        assert_eq!(report.candidates.len(), 1);
        assert_eq!(report.candidates[0].entry.path, keep);
    }
}
