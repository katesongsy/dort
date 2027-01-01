use crate::{
    Error, Manifest, Result,
    adoption::transaction_id,
    backups::retention,
    context::HostContext,
    error::io_error,
    journal,
    local::{LocalConfig, repository_state_path},
    model::FileMode,
    observation::{self, Entry, Fingerprint, Parent, ParentHandle},
    state::{PrivateDir, WriterLock},
    template::{SOURCE_LIMIT, Template},
};
use rustix::{fs, io::Errno, process};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::File,
    io::Write,
    path::{Component, Path, PathBuf},
};

#[cfg(test)]
mod tests;

const DIRECTORY: &str = "templates";
const FOLDER_PERMISSIONS: u32 = 0o755;
const BEFORE: &str = "reviewed-before";
const DISPLACED: &str = "previous-entry";
const REMOVED: &str = "removed";
const INVENTORY_LIMIT: usize = 4096;
/// Shared guarded repository-source writer; script text is not a Jinja template.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Template,
    Script,
}
impl SourceKind {
    fn directory(self) -> &'static str {
        match self {
            Self::Template => DIRECTORY,
            Self::Script => "scripts",
        }
    }
    fn limit(self) -> usize {
        match self {
            Self::Template => SOURCE_LIMIT,
            Self::Script => crate::scripts::MAX_SOURCE as usize,
        }
    }
    fn writable(self, path: &Path) -> bool {
        match self {
            Self::Template => writable_name(path),
            Self::Script => crate::scripts::valid_script_path(path),
        }
    }
}

const DIRECTORY_FLAGS: fs::OFlags = fs::OFlags::RDONLY
    .union(fs::OFlags::DIRECTORY)
    .union(fs::OFlags::NOFOLLOW)
    .union(fs::OFlags::CLOEXEC);

#[derive(Clone)]
pub struct Source {
    row: Row,
    text: String,
    fingerprint: Fingerprint,
    parents: Vec<Parent>,
}

impl Source {
    pub fn row(&self) -> &Row {
        &self.row
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn permissions(&self) -> u32 {
        self.fingerprint.mode & 0o777
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub mappings: usize,
    /// Path permits edits. Open it with `show` to validate its contents.
    pub editable: bool,
}

struct Repository<'a> {
    root: &'a Path,
    manifest: Entry,
    mappings: Manifest,
    protected: Vec<PathBuf>,
    kind: SourceKind,
}

impl<'a> Repository<'a> {
    fn open(host: &HostContext, root: &'a Path) -> Result<Self> {
        Self::open_kind(host, root, SourceKind::Template)
    }
    fn open_kind(host: &HostContext, root: &'a Path, kind: SourceKind) -> Result<Self> {
        if root.parent().is_none()
            || may_overlap(root, &host.config_dir)
            || may_overlap(root, &host.state_dir)
            || root == host.home
        {
            return Err(invalid(
                "Use a repository separate from Home and Dort state.",
            ));
        }
        let path = root.join("dort.toml");
        let handle = trusted_parent(root, &path)?;
        entry(&handle, &path)?.ok_or_else(|| invalid("Repository manifest is missing."))?;
        let (mappings, manifest) = observation::read_manifest(&path)?;
        if !observation::same_parent_identity_and_access(&handle.parents, &manifest.parents)
            || entry(&handle, &path)? != manifest.fingerprint
        {
            return Err(stale());
        }
        let mut protected = vec![path, root.join("recipients.toml"), root.join("secrets")];
        protected.extend(crate::secrets::protection::targets(host, root, &mappings));
        for file in &mappings.files {
            protected.push(
                file.target
                    .strip_prefix("~")
                    .map_or_else(|_| file.target.clone(), |path| host.home.join(path)),
            );
            if kind == SourceKind::Script || file.mode != FileMode::Template {
                protected.extend(file.source_paths().map(|path| root.join(path)));
            }
        }
        if kind == SourceKind::Template {
            protected.extend(
                mappings
                    .scripts
                    .iter()
                    .flat_map(|s| std::iter::once(&s.source).chain(&s.inputs))
                    .map(|path| root.join(path)),
            );
        }
        Ok(Self {
            root,
            kind,
            manifest: manifest.stable_parents(),
            mappings,
            protected,
        })
    }

    fn references(&self, path: &Path) -> usize {
        if self.kind == SourceKind::Script {
            return self
                .mappings
                .scripts
                .iter()
                .filter(|s| s.source == path || s.inputs.iter().any(|p| p == path))
                .count();
        }
        self.mappings
            .files
            .iter()
            .filter(|file| {
                file.mode == FileMode::Template && file.source_paths().any(|source| source == path)
            })
            .count()
    }

    /// Every mapping in every mode that declares this path, by ID and field.
    fn referencing(&self, path: &Path) -> Vec<String> {
        let mut found = vec![];
        for file in &self.mappings.files {
            if file.source.as_deref() == Some(path) {
                found.push(format!("{} (source)", file.id));
            }
            for (platform, override_path) in &file.overrides {
                if override_path == path {
                    found.push(format!("{} ({} override)", file.id, platform.as_str()));
                }
            }
        }
        found
    }

    fn checked_path(&self, path: &Path) -> Result<PathBuf> {
        if self.kind == SourceKind::Script && !self.kind.writable(path) {
            return Err(invalid("Choose a safe file under scripts/."));
        }
        let valid = path.to_str().is_some_and(|text| {
            !text.is_empty()
                && safe_text(text)
                && !text.chars().any(char::is_control)
                && text.split('/').all(|part| {
                    !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git")
                })
        }) && !path.starts_with("~")
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        let absolute = self.root.join(path);
        if !valid
            || observation::sensitive_path(&absolute)
            || (absolute.extension() == Some(OsStr::new("jinja"))
                && observation::sensitive_path(&absolute.with_extension("")))
        {
            return Err(invalid("Use a safe repository-relative template path."));
        }
        if self
            .protected
            .iter()
            .any(|other| may_overlap(other, &absolute))
        {
            return Err(invalid(
                "Choose a path outside reserved files and other file mappings.",
            ));
        }
        Ok(absolute)
    }

    fn inspect(&self, path: &Path) -> Result<(Row, ParentHandle, Fingerprint)> {
        let absolute = self.checked_path(path)?;
        let mappings = self.references(path);
        let editable = self.kind.writable(path);
        if !editable && mappings == 0 {
            return Err(invalid(
                "Choose a declared template or a .jinja file under templates/.",
            ));
        }
        let handle = trusted_parent(self.root, &absolute)?;
        let fingerprint = entry(&handle, &absolute)?.ok_or_else(|| {
            if self.kind == SourceKind::Template {
                invalid(&format!(
                    "Template file {path:?} is missing. Restore it in the repository or check the path."
                ))
            } else {
                invalid("Template file is missing.")
            }
        })?;
        if !(0..=self.kind.limit() as i64).contains(&fingerprint.size) {
            return Err(if self.kind == SourceKind::Template {
                invalid(&format!(
                    "Template file {path:?} exceeds 64 KiB. Shorten it before opening it in Dort."
                ))
            } else {
                invalid("Script exceeds 1 MiB.")
            });
        }
        Ok((
            Row {
                path: path.to_owned(),
                mappings,
                editable,
            },
            handle,
            fingerprint,
        ))
    }

    fn read(&self, path: &Path) -> Result<Source> {
        let (row, handle, fingerprint) = self.inspect(path)?;
        let bytes = observation::read_checked_bounded(
            &handle,
            &self.root.join(path),
            &fingerprint,
            self.kind.limit() as u64,
        )?;
        if observation::sensitive_content(&bytes) {
            return Err(invalid("Template may contain sensitive content."));
        }
        let text = String::from_utf8(bytes).map_err(|_| invalid("Template must be UTF-8."))?;
        if !safe_text(&text) {
            return Err(invalid("Template must be plain text."));
        }
        Ok(Source {
            row,
            text,
            fingerprint,
            parents: handle.parents,
        })
    }
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}

fn stale() -> Error {
    invalid("Repository, mappings or template changed. Open the template and review again.")
}

fn registered<'a>(config: &'a LocalConfig, root: &Path) -> Result<&'a str> {
    config
        .repository_id(root)
        .ok_or_else(|| invalid("Register the repository before opening templates."))
}

fn writable_name(path: &Path) -> bool {
    path.starts_with(DIRECTORY) && path.extension() == Some(OsStr::new("jinja"))
}

// Fail closed on aliases on case- or normalization-insensitive volumes.
fn may_overlap(a: &Path, b: &Path) -> bool {
    a.components().zip(b.components()).all(|(a, b)| {
        let a = a.as_os_str().as_encoded_bytes();
        let b = b.as_os_str().as_encoded_bytes();
        !a.is_ascii() || !b.is_ascii() || a.eq_ignore_ascii_case(b)
    })
}

fn safe_text(text: &str) -> bool {
    text.chars().all(|c| {
        (!c.is_control() || matches!(c, '\n' | '\r' | '\t'))
            && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

fn trusted_parent(root: &Path, path: &Path) -> Result<ParentHandle> {
    observation::parent_handle_with(path, |dir, path| {
        let stat = fs::fstat(dir).map_err(|e| io_error("inspect folder", path, e))?;
        let fp = observation::Fingerprint::from_stat(&stat);
        let trusted = if path.starts_with(root) {
            observation::trusted_folder(&fp, true, false) && fp.mode & 0o7000 == 0
        } else {
            observation::trusted_folder(&fp, false, fp.mode & 0o1000 != 0)
        };
        if !trusted {
            return Err(invalid(
                "Use an owned repository and Dort state with trusted folders.",
            ));
        }
        Ok(())
    })
}

fn entry(handle: &ParentHandle, path: &Path) -> Result<Option<Fingerprint>> {
    if handle.missing {
        return Ok(None);
    }
    match fs::statat(
        &handle.directory,
        &handle.name,
        fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(stat) => {
            let fingerprint = Fingerprint::from_stat(&stat);
            if observation::trusted_file(&fingerprint) {
                Ok(Some(fingerprint))
            } else {
                Err(invalid(
                    "Use an owned regular file without links or unsafe permissions.",
                ))
            }
        }
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(io_error("inspect file", path, e)),
    }
}

pub fn list(host: &HostContext, root: &Path) -> Result<Vec<Row>> {
    registered(&LocalConfig::load(host)?, root)?;
    let repo = Repository::open(host, root)?;
    let mut candidates = BTreeSet::new();
    for file in repo
        .mappings
        .files
        .iter()
        .filter(|file| file.mode == FileMode::Template)
    {
        for path in file.source_paths() {
            candidates.insert(path);
            if candidates.len() > INVENTORY_LIMIT {
                return Err(invalid("Too many template paths to list."));
            }
        }
    }
    Ok(candidates
        .into_iter()
        .filter_map(|path| repo.inspect(path).ok().map(|(row, _, _)| row))
        .collect())
}

/// List safe existing sources under scripts/, including files not yet declared.
pub fn list_scripts(host: &HostContext, root: &Path) -> Result<Vec<Row>> {
    registered(&LocalConfig::load(host)?, root)?;
    let repo = Repository::open_kind(host, root, SourceKind::Script)?;
    let base = root.join("scripts");
    let handle = trusted_parent(root, &base)?;
    let dir = match fs::openat(
        &handle.directory,
        &handle.name,
        DIRECTORY_FLAGS,
        fs::Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(Errno::NOENT) => return Ok(vec![]),
        Err(error) => return Err(io_error("open scripts folder", &base, error)),
    };
    let mut rows = vec![];
    let mut remaining = INVENTORY_LIMIT;
    script_rows(
        &repo,
        &dir,
        Path::new("scripts"),
        0,
        &mut remaining,
        &mut rows,
    )?;
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(rows)
}

fn script_rows(
    repo: &Repository<'_>,
    directory: &File,
    relative: &Path,
    depth: usize,
    remaining: &mut usize,
    rows: &mut Vec<Row>,
) -> Result<()> {
    let absolute = repo.root.join(relative);
    let stat =
        fs::fstat(directory).map_err(|e| io_error("inspect scripts folder", &absolute, e))?;
    let fp = Fingerprint::from_stat(&stat);
    if !observation::trusted_folder(&fp, true, false) || fp.mode & 0o7000 != 0 {
        return Ok(());
    }
    if depth >= 32 {
        return Err(invalid("Script folders are nested too deeply."));
    }
    let names = observation::directory_names(directory, &absolute, *remaining)?;
    *remaining -= names.len();
    for name in names {
        let path = relative.join(&name);
        if repo.checked_path(&path).is_err() {
            continue;
        }
        let Ok(stat) = fs::statat(directory, &name, fs::AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        match fs::FileType::from_raw_mode(stat.st_mode) {
            fs::FileType::Directory => {
                if let Ok(fd) = fs::openat(directory, &name, DIRECTORY_FLAGS, fs::Mode::empty()) {
                    script_rows(repo, &File::from(fd), &path, depth + 1, remaining, rows)?;
                }
            }
            fs::FileType::RegularFile => {
                if let Ok((row, _, _)) = repo.inspect(&path) {
                    rows.push(row);
                }
            }
            _ => (),
        }
    }
    Ok(())
}

pub fn show(host: &HostContext, root: &Path, path: &Path) -> Result<Source> {
    registered(&LocalConfig::load(host)?, root)?;
    Repository::open(host, root)?.read(path)
}

/// Read one existing script source through the shared no-follow source boundary.
pub fn show_script(host: &HostContext, root: &Path, path: &Path) -> Result<Source> {
    registered(&LocalConfig::load(host)?, root)?;
    Repository::open_kind(host, root, SourceKind::Script)?.read(path)
}

pub enum Change {
    Create(PathBuf),
    Edit(Source),
    Delete(Source),
}

impl Change {
    pub fn action(&self) -> Action {
        match self {
            Self::Create(_) => Action::Create,
            Self::Edit(_) => Action::Edit,
            Self::Delete(_) => Action::Delete,
        }
    }

    fn path(&self) -> &Path {
        match self {
            Self::Create(path) => path,
            Self::Edit(source) | Self::Delete(source) => &source.row.path,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Edit,
    Delete,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "Create",
            Self::Edit => "Edit",
            Self::Delete => "Delete",
        }
    }
}

/// The folder a reviewed create makes before the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub permissions: u32,
}

pub struct Preview {
    root: PathBuf,
    home: PathBuf,
    state_dir: PathBuf,
    config: Entry,
    manifest: Entry,
    backup: PathBuf,
    change: Change,
    text: String,
    parents: Vec<Parent>,
    mappings: usize,
    folder: Option<Folder>,
    kind: SourceKind,
}

pub struct Review<'a> {
    pub action: Action,
    pub path: &'a Path,
    /// Set when the review creates `templates/` first.
    pub folder: Option<Folder>,
    pub before: Option<&'a str>,
    pub after: Option<&'a str>,
    pub permissions: u32,
    pub mappings: usize,
    pub retained: Option<Retained>,
    /// Private path the removed file moves to.
    pub removed: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Retained {
    pub reviewed: PathBuf,
    pub displaced: PathBuf,
}

/// A removed template file, moved into private Dort state instead of unlinked.
#[derive(Debug, Clone)]
pub struct Removed {
    pub path: PathBuf,
}

pub struct Approval(Preview);

#[derive(Debug)]
pub enum Outcome {
    Created {
        folder_created: bool,
    },
    Edited(Retained),
    Deleted(Removed),
    NeedsAttention {
        retained: Option<Retained>,
        removed: Option<Removed>,
        folder_created: bool,
        competing_change: bool,
        durability_unknown: bool,
    },
}

impl Preview {
    pub fn prepare(host: &HostContext, root: &Path, change: Change, text: String) -> Result<Self> {
        Self::prepare_kind(host, root, change, text, SourceKind::Template)
    }

    pub fn prepare_script(
        host: &HostContext,
        root: &Path,
        change: Change,
        text: String,
    ) -> Result<Self> {
        if matches!(change, Change::Delete(_)) {
            return Err(invalid(
                "Remove the script declaration; delete source files through Git.",
            ));
        }
        Self::prepare_kind(host, root, change, text, SourceKind::Script)
    }

    fn prepare_kind(
        host: &HostContext,
        root: &Path,
        change: Change,
        text: String,
        kind: SourceKind,
    ) -> Result<Self> {
        let (config, binding) = LocalConfig::load_bound(host)?;
        let id = registered(&config, root)?;
        let repo = Repository::open_kind(host, root, kind)?;
        let path = change.path();
        let absolute = repo.checked_path(path)?;
        if !kind.writable(path) {
            return Err(invalid(
                "Only .jinja files under templates/ can be changed.",
            ));
        }
        let handle = trusted_parent(root, &absolute)?;
        let folder = match (handle.missing, path.parent()) {
            (false, _) => None,
            (true, Some(parent)) if parent == Path::new(kind.directory()) => Some(Folder {
                path: PathBuf::from(kind.directory()),
                permissions: FOLDER_PERMISSIONS,
            }),
            (true, parent) => {
                return Err(if kind == SourceKind::Script {
                    invalid(
                        "Create scripts/ and any needed subfolder before reviewing this source.",
                    )
                } else {
                    let folder = parent.unwrap_or_else(|| Path::new(kind.directory()));
                    invalid(&format!(
                        "Template folder {folder:?} is missing. Create it in the repository, then review again."
                    ))
                });
            }
        };
        check_entry(&repo, &change, &handle, &absolute)?;
        match &change {
            Change::Delete(_) => unreferenced(&repo, path)?,
            _ => {
                if !safe_text(&text) {
                    return Err(invalid(if kind == SourceKind::Script {
                        "Script must be plain text."
                    } else {
                        "Template must be plain text."
                    }));
                }
                if kind == SourceKind::Script && text.len() > kind.limit() {
                    return Err(invalid("Script exceeds 1 MiB."));
                }
                if kind == SourceKind::Template {
                    Template::compile(path.to_str().expect("checked path"), &text)
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                } else if observation::sensitive_content(text.as_bytes()) {
                    return Err(invalid(
                        "Script may contain sensitive content. Keep credentials out of Git.",
                    ));
                }
            }
        }
        let backup = repository_state_path(host, id)?
            .join("template-edits")
            .join(transaction_id());
        let mappings = repo.references(path);
        Ok(Self {
            root: root.to_owned(),
            home: host.home.clone(),
            state_dir: host.state_dir.clone(),
            config: binding.stable_parents(),
            manifest: repo.manifest,
            backup,
            change,
            text,
            parents: handle.parents,
            mappings,
            folder,
            kind,
        })
    }

    pub fn review(&self) -> Review<'_> {
        let (path, before, permissions, retained, removed) = match &self.change {
            Change::Create(path) => (path.as_path(), None, 0o644, None, None),
            Change::Edit(source) => (
                source.row.path.as_path(),
                Some(source.text()),
                source.permissions(),
                Some(self.retained()),
                None,
            ),
            Change::Delete(source) => (
                source.row.path.as_path(),
                Some(source.text()),
                source.permissions(),
                None,
                Some(self.backup.join(REMOVED)),
            ),
        };
        Review {
            action: self.change.action(),
            path,
            folder: self.folder.clone(),
            before,
            after: match &self.change {
                Change::Delete(_) => None,
                _ => Some(&self.text),
            },
            permissions,
            mappings: self.mappings,
            retained,
            removed,
        }
    }

    fn retained(&self) -> Retained {
        Retained {
            reviewed: self.backup.join(BEFORE),
            displaced: self.backup.join(DISPLACED),
        }
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }

    fn recheck_base(&self, host: &HostContext) -> Result<Repository<'_>> {
        let (config, binding) = LocalConfig::load_bound(host)?;
        registered(&config, &self.root)?;
        let repo = Repository::open_kind(host, &self.root, self.kind)?;
        if binding.stable_parents() != self.config || repo.manifest != self.manifest {
            return Err(stale());
        }
        Ok(repo)
    }

    fn recheck<'a>(
        &'a self,
        host: &HostContext,
        path: &Path,
        absolute: &Path,
    ) -> Result<(Repository<'a>, ParentHandle)> {
        let repo = self.recheck_base(host)?;
        repo.checked_path(path)?;
        let handle = trusted_parent(&self.root, absolute)?;
        if handle.missing || !reviewed_parents(&self.parents, &handle.parents) {
            return Err(stale());
        }
        Ok((repo, handle))
    }

    /// Refuse when the reviewed folder is no longer absent.
    fn check_folder(&self, folder: &Folder) -> Result<ParentHandle> {
        let absolute = self.root.join(&folder.path);
        let handle = trusted_parent(&self.root, &absolute)?;
        if !reviewed_parents(&self.parents, &handle.parents) {
            return Err(stale());
        }
        match fs::statat(
            &handle.directory,
            &handle.name,
            fs::AtFlags::SYMLINK_NOFOLLOW,
        ) {
            Err(Errno::NOENT) => Ok(handle),
            Ok(_) => Err(invalid(
                "Something now exists at templates/. Review the change again.",
            )),
            Err(e) => Err(io_error("inspect template folder", &absolute, e)),
        }
    }

    /// Create the reviewed folder. Returns whether it reached disk.
    fn create_folder(&self, folder: &Folder) -> Result<bool> {
        let absolute = self.root.join(&folder.path);
        let handle = self.check_folder(folder)?;
        let mode = fs::Mode::from_bits_truncate(folder.permissions as _);
        fs::mkdirat(&handle.directory, &handle.name, mode).map_err(|e| match e {
            Errno::EXIST => invalid("Something now exists at templates/. Review the change again."),
            e => io_error("create template folder", &absolute, e),
        })?;
        let dir = File::from(
            fs::openat(
                &handle.directory,
                &handle.name,
                DIRECTORY_FLAGS,
                fs::Mode::empty(),
            )
            .map_err(|e| io_error("open new template folder", &absolute, e))?,
        );
        fs::fchmod(&dir, mode)
            .map_err(|e| io_error("set template folder permissions", &absolute, e))?;
        let stat =
            fs::fstat(&dir).map_err(|e| io_error("inspect new template folder", &absolute, e))?;
        if fs::FileType::from_raw_mode(stat.st_mode) != fs::FileType::Directory
            || stat.st_uid != process::geteuid().as_raw()
            || (stat.st_mode as u32) & 0o7777 != folder.permissions
        {
            return Err(invalid(
                "The new templates/ folder has unexpected permissions or owner.",
            ));
        }
        Ok(handle.directory.sync_all().is_ok())
    }
}

fn check_entry(
    repo: &Repository<'_>,
    change: &Change,
    handle: &ParentHandle,
    absolute: &Path,
) -> Result<()> {
    match change {
        Change::Create(_) if entry(handle, absolute)?.is_none() => Ok(()),
        Change::Create(path) if repo.kind == SourceKind::Template => Err(invalid(&format!(
            "A file already exists at {path:?}. Choose a different path."
        ))),
        Change::Create(_) => Err(invalid(
            "A file already exists at this path. Choose a different path.",
        )),
        Change::Edit(before) | Change::Delete(before) => {
            let current = repo.read(&before.row.path)?;
            if before.fingerprint != current.fingerprint
                || before.text != current.text
                || !observation::same_parent_identity_and_access(&before.parents, &current.parents)
                || !observation::same_parent_identity_and_access(&before.parents, &handle.parents)
            {
                return Err(if repo.kind == SourceKind::Template {
                    invalid(&format!(
                        "Template file {:?} or its folder changed. Reopen the template and review again.",
                        before.row.path,
                    ))
                } else {
                    stale()
                });
            }
            Ok(())
        }
    }
}

/// Compare the reviewed parents with the live ones, which may now include the folder the review creates.
fn reviewed_parents(reviewed: &[Parent], live: &[Parent]) -> bool {
    reviewed.len() <= live.len()
        && observation::same_parent_identity_and_access(reviewed, &live[..reviewed.len()])
}

fn unreferenced(repo: &Repository<'_>, path: &Path) -> Result<()> {
    let referencing = repo.referencing(path);
    if referencing.is_empty() {
        return Ok(());
    }
    Err(invalid(&format!(
        "Template file {path:?} is still used by these generated file mappings: {}. Change their template source or remove those mappings in Files / Generated, then review deletion again.",
        referencing.join(", ")
    )))
}

impl Approval {
    pub fn execute(self, host: &HostContext) -> Result<Outcome> {
        self.execute_with_progress(host, |_| {})
    }

    pub fn execute_with_progress(
        self,
        host: &HostContext,
        mut progress: impl FnMut(&'static str),
    ) -> Result<Outcome> {
        let lock = WriterLock::acquire(host)?;
        let outcome = self.execute_with_context(host, || {}, &mut progress)?;
        if !matches!(outcome, Outcome::NeedsAttention { .. }) {
            progress("Checking saved backups");
            retention::after_write(host, &lock);
        }
        Ok(outcome)
    }

    #[cfg(test)]
    fn execute_before_publish(
        self,
        host: &HostContext,
        before_publish: impl FnOnce(),
    ) -> Result<Outcome> {
        let _lock = WriterLock::acquire(host)?;
        self.execute_with_context(host, before_publish, |_| {})
    }

    /// Apply the reviewed change under a writer lock the caller already holds.
    pub(crate) fn execute_locked(self, host: &HostContext) -> Result<Outcome> {
        self.execute_with_context(host, || {}, |_| {})
    }

    fn execute_with_context(
        self,
        host: &HostContext,
        before_publish: impl FnOnce(),
        mut progress: impl FnMut(&'static str),
    ) -> Result<Outcome> {
        let p = self.0;
        crate::history::action(if p.kind == SourceKind::Script {
            crate::history::Action::ScriptSource
        } else {
            match p.change.action() {
                Action::Create => crate::history::Action::CreateTemplate,
                Action::Edit => crate::history::Action::EditTemplate,
                Action::Delete => crate::history::Action::DeleteTemplate,
            }
        });
        crate::history::repository(&p.root);
        crate::history::affected(crate::history::Item::Path(p.change.path().to_owned()));
        if host.home != p.home
            || host.state_dir != p.state_dir
            || host.local_config_path() != p.config.path
        {
            return Err(stale());
        }
        progress("Checking operation history");
        journal::ensure_writable(host)?;
        let review = p.review();
        let absolute = p.root.join(review.path);
        let repo = p.recheck_base(host)?;
        repo.checked_path(review.path)?;
        progress(match &p.change {
            Change::Delete(_) => "Deleting template file",
            _ => "Saving template file",
        });
        let mut durability_unknown = false;
        if let Some(folder) = &p.folder {
            durability_unknown = !p.create_folder(folder)?;
        }
        let check = || {
            let (repo, handle) = p.recheck(host, review.path, &absolute)?;
            check_entry(&repo, &p.change, &handle, &absolute)?;
            Ok::<_, Error>(handle)
        };
        if let Change::Delete(source) = &p.change {
            let handle = check()?;
            unreferenced(&p.recheck_base(host)?, review.path)?;
            return delete(
                host,
                &p,
                source,
                &handle,
                &absolute,
                durability_unknown,
                before_publish,
            );
        }
        let folder_created = p.folder.is_some();
        let handle = check()?;
        let state = stage_dir(host, &p.backup, &handle, p.change.path())?;
        let old = match &p.change {
            Change::Edit(old) => Some(old),
            _ => None,
        };
        let work = crate::backups::work::Work::slot(&state.path);
        if let Some(old) = old {
            work.reserve(host)?;
            state.create_backup(BEFORE, old.text.as_bytes())?;
        }
        let mut file = File::from(
            fs::openat(
                &state.file,
                DISPLACED,
                fs::OFlags::WRONLY
                    | fs::OFlags::CREATE
                    | fs::OFlags::EXCL
                    | fs::OFlags::NOFOLLOW
                    | fs::OFlags::CLOEXEC,
                fs::Mode::RUSR | fs::Mode::WUSR,
            )
            .map_err(|e| io_error("stage template", &absolute, e))?,
        );
        file.write_all(p.text.as_bytes())
            .map_err(|e| io_error("write staged template", &absolute, e))?;
        if let Some(old) = old {
            fs::fchown(
                &file,
                None,
                Some(process::Gid::from_raw(old.fingerprint.gid)),
            )
            .map_err(|e| io_error("preserve template group", &absolute, e))?;
        }
        fs::fchmod(&file, fs::Mode::from_bits_truncate(review.permissions as _))
            .map_err(|e| io_error("set staged template permissions", &absolute, e))?;
        file.sync_all()
            .map_err(|e| io_error("sync staged template", &absolute, e))?;
        let staged =
            fs::fstat(&file).map_err(|e| io_error("inspect staged template", &absolute, e))?;
        let staged = Fingerprint::from_stat(&staged);
        state.sync()?;
        if !stage_matches(host, &state)
            || !matches_file(
                &state.file,
                OsStr::new(DISPLACED),
                &state.path.join(DISPLACED),
                &staged,
                &p.text,
                false,
            )
        {
            return Err(stale());
        }
        let handle = check()?;
        before_publish();
        let flag = if old.is_some() {
            fs::RenameFlags::EXCHANGE
        } else {
            fs::RenameFlags::NOREPLACE
        };
        match fs::renameat_with(
            &state.file,
            DISPLACED,
            &handle.directory,
            &handle.name,
            flag,
        ) {
            Ok(()) => (),
            Err(Errno::EXIST) if old.is_none() => {
                return Err(invalid(
                    "A file appeared at this path. Choose a different path.",
                ));
            }
            Err(e) => return Err(io_error("publish reviewed template", &absolute, e)),
        }
        let destination_synced = handle.directory.sync_all().is_ok();
        let stage_synced = state.sync().is_ok();
        let durability_unknown = durability_unknown || !destination_synced || !stage_synced;
        let competing_change = !stage_matches(host, &state)
            || old.is_some_and(|old| {
                !matches_file(
                    &state.file,
                    OsStr::new(DISPLACED),
                    &state.path.join(DISPLACED),
                    &old.fingerprint,
                    &old.text,
                    true,
                )
            })
            || !p
                .recheck(host, review.path, &absolute)
                .is_ok_and(|(_, live)| {
                    matches_file(
                        &live.directory,
                        &live.name,
                        &absolute,
                        &staged,
                        &p.text,
                        true,
                    )
                });
        let retained = old.map(|_| p.retained());
        if let Some(old) = old {
            if !competing_change && !durability_unknown {
                retention::complete_template(&state, p.change.path(), false, old.text.as_bytes());
            }
            work.finish_with_history(host);
        }
        if competing_change || durability_unknown {
            Ok(Outcome::NeedsAttention {
                retained,
                removed: None,
                folder_created,
                competing_change,
                durability_unknown,
            })
        } else {
            Ok(retained.map_or(Outcome::Created { folder_created }, Outcome::Edited))
        }
    }
}

/// Move the reviewed file into private state. Never overwrite an earlier copy.
fn delete(
    host: &HostContext,
    p: &Preview,
    source: &Source,
    handle: &ParentHandle,
    absolute: &Path,
    durability_unknown: bool,
    before_publish: impl FnOnce(),
) -> Result<Outcome> {
    let state = stage_dir(host, &p.backup, handle, p.change.path())?;
    let kept = state.path.join(REMOVED);
    let work = crate::backups::work::Work::slot(&state.path);
    work.reserve(host)?;
    before_publish();
    if !matches_file(
        &handle.directory,
        &handle.name,
        absolute,
        &source.fingerprint,
        &source.text,
        false,
    ) {
        return Err(stale());
    }
    match fs::renameat_with(
        &handle.directory,
        &handle.name,
        &state.file,
        REMOVED,
        fs::RenameFlags::NOREPLACE,
    ) {
        Ok(()) => (),
        Err(Errno::NOENT) => {
            return Err(invalid("The template file moved. Choose the file again."));
        }
        Err(Errno::EXIST) => {
            return Err(invalid(
                "A retained copy already exists for this change. Review it again.",
            ));
        }
        Err(e) => return Err(io_error("move template file", absolute, e)),
    }
    let moved = matches_file(
        &state.file,
        OsStr::new(REMOVED),
        &kept,
        &source.fingerprint,
        &source.text,
        true,
    );
    let gone = matches!(entry(handle, absolute), Ok(None));
    let destination_synced = handle.directory.sync_all().is_ok();
    let stage_synced = state.sync().is_ok();
    let durability_unknown = durability_unknown || !destination_synced || !stage_synced;
    let removed = Removed { path: kept };
    if moved && gone && !durability_unknown {
        retention::complete_template(&state, p.change.path(), true, source.text.as_bytes());
        work.finish_with_history(host);
        return Ok(Outcome::Deleted(removed));
    }
    if moved && stage_synced {
        work.finish_with_history(host);
    }
    Ok(Outcome::NeedsAttention {
        retained: None,
        removed: Some(removed),
        folder_created: false,
        competing_change: !moved || !gone,
        durability_unknown,
    })
}

fn stage_dir(
    host: &HostContext,
    path: &Path,
    handle: &ParentHandle,
    template: &Path,
) -> Result<PrivateDir> {
    trusted_parent(&host.state_dir, path)?;
    let base = PrivateDir::open(path.parent().expect("stage parent"), true)?
        .expect("created stage parent");
    let parent = fs::fstat(&handle.directory).map_err(|e| {
        io_error(
            "inspect template folder",
            &handle.parents.last().expect("template parent").path,
            e,
        )
    })?;
    let stage =
        fs::fstat(&base.file).map_err(|e| io_error("inspect staging folder", &base.path, e))?;
    if parent.st_dev != stage.st_dev {
        return Err(invalid(
            "Templates and Dort state must be on the same filesystem.",
        ));
    }
    let name = path.file_name().expect("stage name");
    fs::mkdirat(
        &base.file,
        name,
        fs::Mode::RUSR | fs::Mode::WUSR | fs::Mode::XUSR,
    )
    .map_err(|e| io_error("create private template staging folder", path, e))?;
    let file = fs::openat(&base.file, name, DIRECTORY_FLAGS, fs::Mode::empty())
        .map(File::from)
        .map_err(|e| io_error("open private template staging folder", path, e))?;
    base.sync()?;
    let dir = PrivateDir {
        file,
        path: path.to_owned(),
    };
    if !stage_matches(host, &dir) {
        return Err(stale());
    }
    dir.create(
        "origin.json",
        &serde_json::to_vec(template)
            .map_err(|_| invalid("Could not save the template backup path."))?,
    )?;
    Ok(dir)
}

fn stage_matches(host: &HostContext, dir: &PrivateDir) -> bool {
    let Ok(handle) = trusted_parent(&host.state_dir, &dir.path.join(DISPLACED)) else {
        return false;
    };
    if handle.missing {
        return false;
    }
    let (Ok(open), Ok(named)) = (fs::fstat(&dir.file), fs::fstat(&handle.directory)) else {
        return false;
    };
    open.st_dev == named.st_dev
        && open.st_ino == named.st_ino
        && named.st_uid == process::geteuid().as_raw()
        && named.st_mode & 0o7777 == 0o700
}

fn matches_file(
    directory: &File,
    name: &OsStr,
    path: &Path,
    expected: &Fingerprint,
    text: &str,
    renamed: bool,
) -> bool {
    let Ok(stat) = fs::statat(directory, name, fs::AtFlags::SYMLINK_NOFOLLOW) else {
        return false;
    };
    let actual = Fingerprint::from_stat(&stat);
    let mut expected = expected.clone();
    if renamed {
        expected.changed = actual.changed;
    }
    actual == expected
        && observation::read_at_checked(directory, name, path, &actual, SOURCE_LIMIT as u64)
            .is_ok_and(|bytes| bytes == text.as_bytes())
}
