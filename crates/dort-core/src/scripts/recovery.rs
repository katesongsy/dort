//! Reviewed acknowledgement of unknown effects and bounded private-snapshot cleanup.
use super::*;
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use std::{ffi::OsStr, fs::File};

const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 32;
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRef {
    pub name: String,
    device: u64,
    inode: u64,
}
impl SnapshotRef {
    pub(super) fn capture(path: &Path) -> Result<Self> {
        let directory =
            PrivateDir::open(path, false)?.ok_or_else(|| invalid("Script snapshot missing."))?;
        let stat =
            fs::fstat(&directory.file).map_err(|e| io_error("inspect script snapshot", path, e))?;
        let fp = observation::Fingerprint::from_stat(&stat);
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .filter(|s| valid_name(s))
            .ok_or_else(|| invalid("Invalid script snapshot name."))?;
        Ok(Self {
            name: name.to_owned(),
            device: fp.device,
            inode: fp.inode,
        })
    }
    fn open(&self, state: &PrivateDir) -> Result<Option<PrivateDir>> {
        if !valid_name(&self.name) {
            return Err(invalid("Invalid recorded snapshot name."));
        }
        match fs::statat(&state.file, self.name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(io_error("inspect snapshot", state.path.join(&self.name), e)),
            Ok(_) => (),
        }
        let dir = state.child(OsStr::new(&self.name))?;
        let stat = fs::fstat(&dir.file).map_err(|e| io_error("inspect snapshot", &dir.path, e))?;
        let fp = observation::Fingerprint::from_stat(&stat);
        if fp.device != self.device || fp.inode != self.inode {
            return Err(invalid(
                "Recorded snapshot was replaced. Do not remove it automatically.",
            ));
        }
        Ok(Some(dir))
    }
}
fn valid_name(name: &str) -> bool {
    name.starts_with("script-")
        && name.len() <= 128
        && name.len() > 7
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct TreeEntry {
    path: PathBuf,
    fingerprint: observation::Fingerprint,
    directory: bool,
}
fn fingerprint(stat: &fs::Stat) -> observation::Fingerprint {
    observation::Fingerprint::from_stat(stat)
}
fn same_identity(a: &observation::Fingerprint, b: &observation::Fingerprint) -> bool {
    a.device == b.device
        && a.inode == b.inode
        && a.uid == b.uid
        && a.gid == b.gid
        && a.mode == b.mode
}
fn observe_tree(dir: &PrivateDir, device: u64) -> Result<Vec<TreeEntry>> {
    let mut rows = Vec::new();
    walk(&dir.file, &dir.path, Path::new(""), device, 0, &mut rows)?;
    Ok(rows)
}
fn walk(
    dir: &File,
    root: &Path,
    relative: &Path,
    device: u64,
    depth: usize,
    rows: &mut Vec<TreeEntry>,
) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid("Snapshot nesting exceeds the cleanup limit."));
    }
    for name in observation::directory_names(
        dir,
        &root.join(relative),
        MAX_ENTRIES.saturating_sub(rows.len()),
    )? {
        if rows.len() >= MAX_ENTRIES {
            return Err(invalid("Snapshot exceeds the cleanup entry limit."));
        }
        let path = relative.join(&name);
        if path.to_str().is_none() {
            return Err(invalid(
                "Snapshot contains a non-UTF-8 name; inspect it manually.",
            ));
        }
        let stat = fs::statat(dir, &name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("inspect snapshot entry", root.join(&path), e))?;
        let fp = fingerprint(&stat);
        let kind = FileType::from_raw_mode(stat.st_mode);
        let directory = kind == FileType::Directory;
        if fp.device != device
            || fp.uid != rustix::process::geteuid().as_raw()
            || !matches!(
                kind,
                FileType::Directory | FileType::RegularFile | FileType::Symlink
            )
            || (!directory && fp.links != 1)
        {
            return Err(invalid(
                "Snapshot contains a mount, shared link, special file or unowned entry. Inspect it manually.",
            ));
        }
        rows.push(TreeEntry {
            path: path.clone(),
            fingerprint: fp.clone(),
            directory,
        });
        if directory {
            let child = File::from(
                fs::openat(dir, &name, DIRECTORY, Mode::empty())
                    .map_err(|e| io_error("open snapshot folder", root.join(&path), e))?,
            );
            if fingerprint(
                &fs::fstat(&child)
                    .map_err(|e| io_error("inspect snapshot folder", root.join(&path), e))?,
            ) != fp
            {
                return Err(invalid("Snapshot changed during review."));
            }
            walk(&child, root, &path, device, depth + 1, rows)?;
        }
    }
    Ok(())
}
fn remove_reviewed(dir: &PrivateDir, rows: &[TreeEntry]) -> Result<()> {
    // Each descendant is opened through its reviewed ancestors; remove only
    // reviewed objects, bottom-up. No traversal follows symlinks.
    let by_path: BTreeMap<_, _> = rows.iter().map(|row| (&row.path, row)).collect();
    for row in rows.iter().rev() {
        let mut handle = dir
            .file
            .try_clone()
            .map_err(|e| io_error("open snapshot", &dir.path, e))?;
        let mut relative = PathBuf::new();
        for component in row.path.parent().unwrap_or(Path::new("")).components() {
            let name = component.as_os_str();
            relative.push(name);
            let ancestor = by_path
                .get(&relative)
                .ok_or_else(|| invalid("Snapshot directory was not reviewed."))?;
            let child = File::from(
                fs::openat(&handle, name, DIRECTORY, Mode::empty())
                    .map_err(|e| io_error("open snapshot folder", dir.path.join(&relative), e))?,
            );
            let live =
                fingerprint(&fs::fstat(&child).map_err(|e| {
                    io_error("inspect snapshot folder", dir.path.join(&relative), e)
                })?);
            if !same_identity(&live, &ancestor.fingerprint) {
                return Err(invalid("Snapshot folder changed; cleanup stopped."));
            }
            handle = child;
        }
        let name = row
            .path
            .file_name()
            .ok_or_else(|| invalid("Invalid snapshot entry."))?;
        let live = fingerprint(
            &fs::statat(&handle, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|e| io_error("recheck snapshot entry", dir.path.join(&row.path), e))?,
        );
        if (row.directory && !same_identity(&live, &row.fingerprint))
            || (!row.directory && live != row.fingerprint)
        {
            return Err(invalid("Snapshot entry changed; cleanup stopped."));
        }
        fs::unlinkat(
            &handle,
            name,
            if row.directory {
                AtFlags::REMOVEDIR
            } else {
                AtFlags::empty()
            },
        )
        .map_err(|e| {
            io_error(
                "remove reviewed snapshot entry",
                dir.path.join(&row.path),
                e,
            )
        })?;
        handle
            .sync_all()
            .map_err(|e| io_error("sync snapshot folder", dir.path.join(&row.path), e))?;
    }
    Ok(())
}
fn cleanup(state: &PrivateDir, reference: &SnapshotRef, reviewed: &[TreeEntry]) -> Result<()> {
    let Some(dir) = reference.open(state)? else {
        return Ok(());
    };
    if observe_tree(&dir, reference.device)? != reviewed {
        return Err(invalid("Snapshot changed. Review cleanup again."));
    }
    remove_reviewed(&dir, reviewed)?;
    // Recheck named directory after removing exact contents.
    if reference.open(state)?.is_none() {
        return Err(invalid("Snapshot moved during cleanup."));
    }
    fs::unlinkat(&state.file, reference.name.as_str(), AtFlags::REMOVEDIR)
        .map_err(|e| io_error("remove empty snapshot", &dir.path, e))?;
    state.sync()
}
pub(super) fn cleanup_after_run(state: &PrivateDir, reference: &SnapshotRef) -> Result<()> {
    let Some(dir) = reference.open(state)? else {
        return Ok(());
    };
    let tree = observe_tree(&dir, reference.device)?;
    cleanup(state, reference, &tree)
}

#[derive(Serialize)]
pub struct RecoveryReview {
    pub attempt: String,
    pub script: String,
    pub status: Status,
    pub reconcile: bool,
    pub snapshot: Option<PathBuf>,
    pub entries: Vec<PathBuf>,
    pub cleanup: bool,
    pub warning: &'static str,
}
pub struct RecoveryPreview {
    root: PathBuf,
    original: String,
    attempt: Attempt,
    review: RecoveryReview,
    tree: Vec<TreeEntry>,
}
impl RecoveryPreview {
    pub fn prepare(
        host: &HostContext,
        root: &Path,
        id: &str,
        reconcile: bool,
        clean: bool,
    ) -> Result<Self> {
        if !crate::journal::valid_id(id) || (!reconcile && !clean) {
            return Err(invalid("Choose an attempt and recovery action."));
        }
        let config = LocalConfig::load(host)?;
        let repository_id = config
            .repository_id(root)
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        let state = PrivateDir::open(&host.state_dir.join("scripts-attempts"), false)?
            .ok_or_else(|| invalid("Script history unavailable."))?;
        let original = state
            .read_bounded(&format!("{id}.json"), 64 * 1024)?
            .ok_or_else(|| invalid("Script attempt not found."))?;
        let attempt = super::history_attempt(host, root, id)?
            .ok_or_else(|| invalid("Script attempt not found in the history index."))?;
        let current: Attempt =
            serde_json::from_str(&original).map_err(|_| invalid("Invalid script attempt."))?;
        if super::encode(&current)? != super::encode(&attempt)? {
            return Err(invalid("Script attempt changed. Review recovery again."));
        }
        if attempt.id != id || attempt.repository_id != repository_id || attempt.schema != 1 {
            return Err(invalid("Attempt does not belong to this repository."));
        }
        if reconcile && (attempt.status == Status::Succeeded || attempt.reconciled_at.is_some()) {
            return Err(invalid(
                "This attempt either succeeded or was already reviewed for changes. If a private snapshot remains, review its cleanup instead.",
            ));
        }
        let mut snapshot = None;
        let mut tree = vec![];
        if clean {
            if attempt.status != Status::Succeeded && attempt.reconciled_at.is_none() && !reconcile
            {
                return Err(invalid(
                    "The script did not succeed and may have changed this machine. Review and acknowledge any changes before cleaning up its private snapshot.",
                ));
            }
            let reference = attempt.snapshot.as_ref().ok_or_else(|| invalid("This older attempt has no verified snapshot identity. Inspect old leftovers manually."))?;
            if let Some(dir) = reference.open(&state)? {
                tree = observe_tree(&dir, reference.device)?;
                snapshot = Some(dir.path);
            }
        }
        let review = RecoveryReview {
            attempt: id.to_owned(),
            script: attempt.script.clone(),
            status: attempt.status,
            reconcile,
            snapshot,
            entries: tree.iter().map(|r| r.path.clone()).collect(),
            cleanup: clean,
            warning: "Confirm the script and any processes it left running have stopped. Check and address any changes the script made before approving. Dort does not undo changes or mark the run successful. Cleanup removes only the reviewed private snapshot.",
        };
        Ok(Self {
            root: root.to_owned(),
            original,
            attempt,
            review,
            tree,
        })
    }
    pub fn review(&self) -> &RecoveryReview {
        &self.review
    }
    pub fn approve(self) -> RecoveryApproval {
        RecoveryApproval(self)
    }
}
pub struct RecoveryApproval(RecoveryPreview);
#[derive(Serialize)]
pub struct RecoveryResult {
    pub attempt: Attempt,
    pub cleanup_error: Option<String>,
}
impl RecoveryApproval {
    pub fn execute(self, host: &HostContext) -> Result<RecoveryResult> {
        let _lock = WriterLock::acquire(host)?;
        let old = self.0;
        let fresh = RecoveryPreview::prepare(
            host,
            &old.root,
            &old.attempt.id,
            old.review.reconcile,
            old.review.cleanup,
        )?;
        if fresh.original != old.original
            || fresh.tree != old.tree
            || fresh.review.snapshot != old.review.snapshot
        {
            return Err(invalid(
                "Attempt or snapshot changed. Review recovery again.",
            ));
        }
        let state = PrivateDir::open(&host.state_dir.join("scripts-attempts"), false)?
            .ok_or_else(|| invalid("Script history unavailable."))?;
        let mut attempt = fresh.attempt;
        if fresh.review.reconcile {
            attempt.reconciled_at = Some(now());
            super::store::Store::persist(host, &attempt, false)?;
        }
        let mut cleanup_error = None;
        if fresh.review.cleanup {
            let reference = attempt
                .snapshot
                .as_ref()
                .ok_or_else(|| invalid("Snapshot identity missing."))?;
            match cleanup(&state, reference, &fresh.tree) {
                Ok(()) => {
                    attempt.snapshot_cleaned = true;
                    super::store::Store::persist(host, &attempt, false)?;
                }
                Err(error) => cleanup_error = Some(error.to_string()),
            }
        }
        Ok(RecoveryResult {
            attempt,
            cleanup_error,
        })
    }
}
