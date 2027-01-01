//! Read-only Git adapter with a trusted absolute executable.
use crate::{Error, Result, context::HostContext};
use serde::Serialize;
use std::{
    collections::{BTreeSet, HashSet},
    ffi::OsStr,
    io::{ErrorKind, Read, Write},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

mod sync;
pub(crate) use sync::{Endpoint, RemoteSource, TreeEntry};

const LIMIT: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
const DIFF_ARGS: &[&str] = &[
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
    "--ignore-submodules=all",
    "--submodule=short",
];
const PATCH_ARGS: &[&str] = &["--patch", "--unified=3", "--"];
const FILTER_CONFIG: &str =
    "Git has a configured content filter. Dort stops rather than risk running it.";
const FILTER_ATTRIBUTE: &str =
    "Git attributes declare an external content filter. Dort stops rather than risk running it.";
const ATTRIBUTE_READ: &str = "Dort could not check the repository's Git attributes for external filters. Check that Git is up to date and the attributes are readable.";

pub fn folder_open_error(path: &Path) -> Error {
    let folder = if path
        .to_str()
        .is_some_and(|text| !text.chars().any(char::is_control))
    {
        format!("Git folder {path:?}")
    } else {
        "The selected Git folder".into()
    };
    Error::Invalid(format!(
        "{folder} could not be opened. Check the path and permissions."
    ))
}

fn failure(message: &'static str) -> Error {
    Error::Invalid(message.into())
}

/// Fixed-operation backend; intentionally no arbitrary arguments/revisions or write API.
pub struct Git {
    executable: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub schema: u32,
    pub read_only: bool,
    pub branch: Vec<String>,
    pub entries: Vec<StatusEntry>,
}

#[derive(Debug, Serialize)]
pub struct StatusEntry {
    pub kind: String,
    pub xy: Option<String>,
    pub path: String,
    pub original_path: Option<String>,
}

#[derive(Serialize)]
pub struct Diff {
    pub schema: u32,
    pub read_only: bool,
    pub staged: bool,
    pub entries: Vec<DiffEntry>,
    /// Only populated after an explicit content-disclosure request. Bytes are escaped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
}

// Debug output must not accidentally turn an explicitly disclosed report into
// patch content in diagnostics/logs.
impl std::fmt::Debug for Diff {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Diff")
            .field("schema", &self.schema)
            .field("read_only", &self.read_only)
            .field("staged", &self.staged)
            .field("entries", &self.entries)
            .field("patch_requested", &self.patch.is_some())
            .finish()
    }
}

#[derive(Debug, Serialize)]
pub struct DiffEntry {
    pub change: String,
    pub old_mode: String,
    pub new_mode: String,
    pub path: String,
}

impl Git {
    pub fn new(executable: PathBuf) -> Result<Self> {
        if !executable.is_absolute() {
            return Err(failure("Git executable must be an absolute trusted path"));
        }
        Ok(Self { executable })
    }

    pub(crate) fn ignored_paths(
        &self,
        root: &Path,
        sorted_candidates: &[PathBuf],
    ) -> Result<BTreeSet<PathBuf>> {
        let mut input = Vec::new();
        for path in sorted_candidates {
            // A leading colon otherwise introduces Git pathspec magic.
            input.extend_from_slice(b"./");
            input.extend_from_slice(path.as_os_str().as_bytes());
            input.push(0);
        }
        if input.is_empty() {
            return Ok(BTreeSet::new());
        }
        let mut command = self.base_command(root);
        for name in ["HOME", "XDG_CONFIG_HOME"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command.args([
            "--git-dir=.git",
            "--work-tree=.",
            "check-ignore",
            "--stdin",
            "-z",
        ]);
        let output = run_bounded_with_input(command, &input, LIMIT, TIMEOUT)?;
        match output.code {
            Some(1) if output.stdout.is_empty() && !output.had_stderr => return Ok(BTreeSet::new()),
            Some(0) if !output.stdout.is_empty() && !output.had_stderr => {}
            _ => return Err(failure("Git ignore check failed")),
        }
        let mut ignored = BTreeSet::new();
        for record in records(&output.stdout)? {
            let invalid = || failure("malformed Git ignore path");
            let path = Path::new(OsStr::from_bytes(
                record.strip_prefix(b"./").ok_or_else(invalid)?,
            ));
            let index = sorted_candidates
                .binary_search_by(|candidate| candidate.as_path().cmp(path))
                .map_err(|_| invalid())?;
            let candidate = &sorted_candidates[index];
            if candidate.as_os_str() != path.as_os_str() || !ignored.insert(candidate.clone()) {
                return Err(invalid());
            }
        }
        Ok(ignored)
    }

    /// Require a single, resolved, regular-file index entry for a literal path.
    pub(crate) fn script_tracked(&self, root: &Path, path: &Path) -> Result<()> {
        let root = self.preflight(root)?;
        let literal = format!(
            ":(literal){}",
            path.to_str()
                .ok_or_else(|| failure("Invalid script path"))?
        );
        let bytes = self.checked(&root, &["ls-files", "--stage", "-z", "--", &literal])?;
        let records = records(&bytes)?;
        if records.len() != 1 {
            return Err(failure(
                "Track the script in Git and resolve any conflicts first.",
            ));
        }
        let split = records[0]
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| failure("Invalid Git index entry"))?;
        let (header, name) = (&records[0][..split], &records[0][split + 1..]);
        if !(header.starts_with(b"100644 ") || header.starts_with(b"100755 "))
            || !header.ends_with(b" 0")
            || name != path.as_os_str().as_bytes()
        {
            return Err(failure("Script must be a tracked regular file."));
        }
        Ok(())
    }

    pub fn status(&self, repository: &Path) -> Result<Status> {
        let root = self.guard_review_inputs(repository, false)?;
        let output = self.run(
            &root,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--untracked-files=all",
                "--ignore-submodules=all",
            ],
        )?;
        if output.code != Some(0) {
            return Err(Error::Invalid(format!(
                "Git could not read status for {root:?}. Check access to the folder and your Git installation, then refresh."
            )));
        }
        parse_status(&output.stdout)
    }

    pub fn diff(&self, repository: &Path, staged: bool, patch: bool) -> Result<Diff> {
        let root = self.guard_review_inputs(repository, staged)?;
        let mut args = DIFF_ARGS.to_vec();
        if staged {
            args.push("--cached");
        }
        args.extend(["--raw", "-z", "--abbrev=64", "--"]);
        let entries = parse_diff(&self.checked(&root, &args)?)?;
        let patch = if patch {
            self.guard_review_inputs(&root, staged)?;
            args.truncate(args.len() - 4);
            // Do not request --binary; Git emits only a binary-change marker.
            args.extend_from_slice(PATCH_ARGS);
            Some(escape_patch(&self.checked(&root, &args)?))
        } else {
            None
        };
        Ok(Diff {
            schema: 1,
            read_only: true,
            staged,
            entries,
            patch,
        })
    }

    pub fn selected_patch(
        &self,
        repository: &Path,
        staged: bool,
        path: &str,
        original_path: Option<&str>,
    ) -> Result<String> {
        if let Some(old) = original_path
            && (path.strip_prefix(old).is_some_and(|p| p.starts_with('/'))
                || old.strip_prefix(path).is_some_and(|p| p.starts_with('/')))
        {
            let mut patch = self.selected_patch(repository, staged, old, None)?;
            patch.push_str(&self.selected_patch(repository, staged, path, None)?);
            return Ok(patch);
        }
        let mut pathspecs = Vec::new();
        for path in [Some(path), original_path].into_iter().flatten() {
            if path.contains('\0') || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
                return Err(failure("invalid Git file path"));
            }
            pathspecs.push(format!(":(top,literal){path}"));
            // A positive literal pathspec also matches a directory. Exclude
            // descendants if the selected file has become a directory.
            pathspecs.push(format!(":(top,exclude,literal){path}/"));
        }
        let root = self.guard_review_inputs(repository, staged)?;
        let mut args = DIFF_ARGS.to_vec();
        if staged {
            args.push("--cached");
        }
        args.extend_from_slice(PATCH_ARGS);
        args.extend(pathspecs.iter().map(String::as_str));
        Ok(escape_patch(&self.checked(&root, &args)?))
    }
    // Only bootstrap may initialize Git, and only in its newly allocated private stage.
    pub(crate) fn initialize_private(executable: PathBuf, stage: &Path) -> Result<()> {
        let backend = Self::new(executable)?;
        let output = backend.run(
            stage,
            &[
                "init",
                "--quiet",
                "--template=",
                "--initial-branch=main",
                "--object-format=sha1",
                ".",
            ],
        )?;
        if output.code != Some(0) {
            return Err(failure("private Git initialization failed"));
        }
        backend.preflight(stage)?;
        Ok(())
    }

    pub(crate) fn preflight(&self, repository: &Path) -> Result<PathBuf> {
        if !repository.is_absolute() {
            return Err(Error::Invalid(format!(
                "Git folder {repository:?} is not an absolute path. Use the full path to the checkout."
            )));
        }
        let root = repository
            .canonicalize()
            .map_err(|_| folder_open_error(repository))?;
        if !root.is_dir() {
            return Err(Error::Invalid(format!(
                "Git path {root:?} is not a folder. Choose the top-level folder of the checkout."
            )));
        }
        self.guard_config(&root, None)?;
        let top = self.run(&root, &["rev-parse", "--show-toplevel"])?;
        if top.code != Some(0) {
            return Err(Error::Invalid(format!(
                "Git could not find an accessible checkout at {root:?}. Choose an existing checkout with working files."
            )));
        }
        // Strip exactly Git's terminating LF, not whitespace in the actual path.
        let top = top.stdout.strip_suffix(b"\n").ok_or_else(|| {
            failure("Git did not return a readable checkout path. Check your Git installation.")
        })?;
        if top != root.as_os_str().as_bytes() {
            return Err(Error::Invalid(format!(
                "Git folder {root:?} is not the top-level folder of the checkout. Choose the top-level folder."
            )));
        }
        Ok(root)
    }

    fn guard_review_inputs(&self, repository: &Path, staged: bool) -> Result<PathBuf> {
        let root = self.preflight(repository)?;
        let (index, path) = thread::scope(|scope| -> Result<_> {
            let attributes = scope.spawn(|| {
                self.guard_attributes(
                    &root,
                    &["--no-index", "--no-exclude-standard"],
                    &[":(top,glob,icase)**/.gitattributes"],
                )
            });
            let info = scope
                .spawn(|| self.policy_read(&root, &["rev-parse", "--git-path", "info/attributes"]));
            // Git's path-based grep skips unmerged and symlink-mode attribute blobs.
            let index = self.policy_read(&root, &["ls-files", "--stage", "-z"]);
            attributes.join().map_err(|_| failure(ATTRIBUTE_READ))??;
            Ok((index?, info.join().map_err(|_| failure(ATTRIBUTE_READ))??))
        })?;
        let head = if staged {
            self.head(&root)?
                .map(|oid| self.tree_entries(&root, &oid))
                .transpose()?
        } else {
            None
        };
        let mut attributes = AttributeFiles::default();
        attributes.add(&index, AttributeListing::Index)?;
        if let Some(tree) = &head {
            attributes.add(tree, AttributeListing::Tree)?;
        }
        attributes.guard_directory_aliases(&root)?;
        self.guard_attribute_blobs(&root, &attributes)?;
        let path = path
            .strip_suffix(b"\n")
            .filter(|path| !path.is_empty())
            .ok_or_else(|| failure(ATTRIBUTE_READ))?;
        guard_info_attributes(&root.join(std::ffi::OsStr::from_bytes(path)))?;
        Ok(root)
    }

    fn guard_config(&self, root: &Path, git_dir: Option<&str>) -> Result<()> {
        let mut args = Vec::new();
        args.extend(git_dir);
        args.extend([
            "config",
            "--includes",
            "--null",
            "--name-only",
            "--get-regexp",
            "^filter\\.|^extensions\\.partialclone$|^remote\\..*\\.promisor$",
        ]);
        let config = self.run(root, &args)?;
        match config.code {
            Some(1) if config.stdout.is_empty() && !config.had_stderr => Ok(()),
            Some(0) if !config.stdout.is_empty() && !config.had_stderr => {
                let keys = records(&config.stdout)?;
                Err(failure(
                    if keys.iter().any(|key| key.starts_with(b"filter.")) {
                        FILTER_CONFIG
                    } else {
                        "Git has settings to fetch missing files on demand. Dort stops to avoid an automatic fetch. Choose a full clone without those settings."
                    },
                ))
            }
            _ => Err(failure(
                "Dort could not read the Git configuration to check it for external filters and automatic fetches. Check the repository and your Git installation.",
            )),
        }
    }

    fn guard_local_clone_source(&self, source: &Path) -> Result<()> {
        // Do not discover a parent repository or let clone try a sibling with a .git suffix.
        for git_dir in ["--git-dir=.git", "--git-dir=."] {
            let result = self.run(source, &[git_dir, "rev-parse", "--absolute-git-dir"])?;
            if result.code == Some(0) {
                return self.guard_config(source, Some(git_dir));
            }
        }
        Err(failure(
            "Git clone source must name an accessible local repository",
        ))
    }

    fn guarded_tree(&self, root: &Path, object_id: &str) -> Result<Vec<u8>> {
        self.guard_config(root, None)?;
        let format = self.policy_read(root, &["rev-parse", "--show-object-format"])?;
        let width = match format.as_slice() {
            b"sha1\n" => 40,
            b"sha256\n" => 64,
            _ => {
                return Err(failure(
                    "Git tree inspection requires a supported Git object format",
                ));
            }
        };
        if object_id.len() != width || !valid_hash(object_id) {
            return Err(failure("Git tree inspection requires a full object ID"));
        }
        let tree = self.tree_entries(root, object_id)?;
        let mut attributes = AttributeFiles::default();
        attributes.add(&tree, AttributeListing::Tree)?;
        self.guard_attribute_blobs(root, &attributes)?;
        Ok(tree)
    }

    fn tree_entries(&self, root: &Path, object_id: &str) -> Result<Vec<u8>> {
        self.policy_read(
            root,
            &[
                "ls-tree",
                "-r",
                "-z",
                "--full-tree",
                &format!("{object_id}^{{tree}}"),
            ],
        )
    }

    fn guard_attribute_blobs(&self, root: &Path, attributes: &AttributeFiles<'_>) -> Result<()> {
        // Bound argv well below the host limit. Only attribute blobs go to grep.
        if attributes.blobs.len() > 1024 {
            return Err(failure("Git attribute inspection exceeded object limit"));
        }
        if attributes.blobs.is_empty() {
            return Ok(());
        }
        let blobs: Vec<_> = attributes
            .blobs
            .iter()
            .map(|id| format!("{id}^{{blob}}"))
            .collect();
        let args: Vec<_> = blobs.iter().map(String::as_str).collect();
        self.guard_attributes(root, &args, &[])
    }

    fn guard_attributes(&self, root: &Path, scope: &[&str], paths: &[&str]) -> Result<()> {
        let mut args = vec![
            "grep",
            "--no-recurse-submodules",
            "--no-textconv",
            "--no-line-number",
            "--no-column",
            "--no-heading",
            "--no-break",
            "--no-ignore-case",
            "--fixed-strings",
            "--text",
            "-h",
            "-e",
            "filter=",
        ];
        args.extend_from_slice(scope);
        args.push("--");
        args.extend_from_slice(paths);
        let output = self.run(root, &args)?;
        match output.code {
            Some(1) if output.stdout.is_empty() && !output.had_stderr => Ok(()),
            Some(0) if !output.stdout.is_empty() && !output.had_stderr => {
                reject_filter_declarations(&output.stdout)
            }
            _ => Err(failure(ATTRIBUTE_READ)),
        }
    }

    fn policy_read(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.run(root, args)?;
        if output.code != Some(0) || output.had_stderr {
            return Err(failure(ATTRIBUTE_READ));
        }
        Ok(output.stdout)
    }

    fn head(&self, root: &Path) -> Result<Option<String>> {
        let head = self.run(root, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
        match head.code {
            Some(1) if head.stdout.is_empty() && !head.had_stderr => Ok(None),
            Some(0) if !head.had_stderr => text(&head.stdout)?
                .strip_suffix('\n')
                .filter(|oid| valid_hash(oid))
                .map(|oid| Some(oid.to_owned()))
                .ok_or_else(|| failure("Git returned an invalid HEAD object ID")),
            _ => Err(failure("Git could not inspect HEAD")),
        }
    }

    fn checked(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.run(root, args)?;
        if output.code != Some(0) {
            // Never echo stderr: it may contain configuration values or file bodies.
            return Err(failure(
                "Git read failed (invalid repository, unsupported Git, or read error)",
            ));
        }
        Ok(output.stdout)
    }

    pub(crate) fn clone_private(
        &self,
        host: &HostContext,
        stage: &Path,
        source: &str,
        origin: &RemoteSource,
    ) -> Result<()> {
        if let RemoteSource::Local(entry) = origin {
            self.guard_local_clone_source(&entry.path)?;
        }
        let (mut command, ssh) = match origin {
            RemoteSource::Ssh(trust) => {
                let keys = tempfile::Builder::new()
                    .prefix("dort-ssh-clone-")
                    .tempdir()
                    .map_err(|_| failure("Could not stage trusted SSH host keys."))?;
                let mut command = self.command(stage);
                command.env_remove("GIT_EXEC_PATH");
                command.args([
                    "-c",
                    "protocol.allow=never",
                    "-c",
                    "protocol.ssh.allow=always",
                ]);
                let file = trust.configure(host, keys.path(), &mut command)?;
                command.current_dir(keys.path());
                (command, Some((file, keys)))
            }
            RemoteSource::Https => (self.transport(stage, true), None),
            RemoteSource::Local(_) => (self.transport(stage, false), None),
        };
        command
            .arg("clone")
            .args([
                "--quiet",
                "--no-local",
                "--no-recurse-submodules",
                "--no-checkout",
                "--template=",
                "--",
                source,
            ])
            .arg(stage);
        let output = run_bounded(command, LIMIT, Duration::from_secs(120))?;
        if let Some((file, _keys)) = ssh {
            file.close()
                .map_err(|_| failure("Could not remove staged SSH host keys."))?;
        }
        if output.code != Some(0) {
            return Err(failure(match origin {
                RemoteSource::Ssh(_) => {
                    "SSH Git clone failed. Verify the server key in ~/.ssh/known_hosts, load your key with ssh-add, and check the source."
                }
                _ => "Git clone failed. Check the source and access.",
            }));
        }
        let root = self.preflight(stage)?;
        let Some(object_id) = self.head(&root)? else {
            return Ok(());
        };
        self.guarded_tree(&root, &object_id)?;
        let mut checkout = self.command(&root);
        checkout.args(["read-tree", "--reset", "-u", &object_id]);
        if run_bounded(checkout, LIMIT, Duration::from_secs(120))?.code != Some(0) {
            return Err(failure("Git clone checkout failed"));
        }
        Ok(())
    }

    fn transport(&self, stage: &Path, https: bool) -> Command {
        let mut command = self.command(stage);
        command.env_remove("GIT_EXEC_PATH");
        command.args([
            "-c",
            "protocol.allow=never",
            "-c",
            if https {
                "protocol.https.allow=always"
            } else {
                "protocol.file.allow=always"
            },
            "-c",
            "http.followRedirects=false",
            "-c",
            "credential.helper=",
        ]);
        command
    }

    fn run(&self, root: &Path, args: &[&str]) -> Result<Output> {
        let mut command = self.command(root);
        command.args(args);
        run_bounded(command, LIMIT, TIMEOUT)
    }

    fn command(&self, root: &Path) -> Command {
        let mut command = self.base_command(root);
        command
            .env("HOME", "/no-external-programs")
            .env("XDG_CONFIG_HOME", "/no-external-programs")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "core.excludesFile=/dev/null"]);
        command
    }

    fn base_command(&self, root: &Path) -> Command {
        let mut command = crate::platform::command(&self.executable);
        command
            .env_clear()
            .env("PATH", "/no-external-programs")
            .env("GIT_EXEC_PATH", "/no-external-programs")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .current_dir(root)
            .args(["--no-pager", "--no-optional-locks"]);
        for setting in [
            "core.fsmonitor=false",
            "core.untrackedCache=false",
            "core.hooksPath=/dev/null",
            "core.attributesFile=/dev/null",
            "diff.external=",
            "diff.autoRefreshIndex=false",
            "diff.ignoreSubmodules=all",
            "submodule.recurse=false",
            "core.quotePath=true",
            "color.ui=false",
        ] {
            command.args(["-c", setting]);
        }
        command
    }
}

enum AttributeListing {
    Index,
    Tree,
}

#[derive(Default)]
struct AttributeFiles<'a> {
    blobs: BTreeSet<&'a str>,
    directories: BTreeSet<&'a Path>,
}

impl<'a> AttributeFiles<'a> {
    fn add(&mut self, bytes: &'a [u8], listing: AttributeListing) -> Result<()> {
        for record in records(bytes)? {
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| failure(ATTRIBUTE_READ))?;
            let path = Path::new(std::ffi::OsStr::from_bytes(&record[tab + 1..]));
            if path.as_os_str().is_empty()
                || path
                    .as_os_str()
                    .as_bytes()
                    .split(|byte| *byte == b'/')
                    .any(|part| matches!(part, b"" | b"." | b".."))
            {
                return Err(failure(ATTRIBUTE_READ));
            }
            for directory in path
                .ancestors()
                .skip(1)
                .take_while(|directory| !directory.as_os_str().is_empty())
            {
                if !self.directories.insert(directory) {
                    break;
                }
            }
            if path
                .file_name()
                .is_some_and(|name| name.as_bytes().eq_ignore_ascii_case(b".gitattributes"))
            {
                let mut fields = text(&record[..tab])?.split(' ');
                let mode = fields.next().ok_or_else(|| failure(ATTRIBUTE_READ))?;
                if mode == "160000" {
                    continue;
                }
                if !valid_mode(mode) || !(mode.starts_with("100") || mode == "120000") {
                    return Err(failure(ATTRIBUTE_READ));
                }
                let object_id = match listing {
                    AttributeListing::Index => fields.next(),
                    AttributeListing::Tree => fields.nth(1),
                }
                .filter(|id| valid_hash(id))
                .ok_or_else(|| failure(ATTRIBUTE_READ))?;
                self.blobs.insert(object_id);
            }
        }
        Ok(())
    }

    fn guard_directory_aliases(&self, root: &Path) -> Result<()> {
        // Git can read attributes through a symlink in a tracked path's parent.
        // Discover those sources without reading outside the working tree.
        let mut aliases = HashSet::new();
        for directory in &self.directories {
            let path = root.join(directory);
            if directory
                .parent()
                .is_some_and(|parent| aliases.contains(parent))
                || attribute_metadata(&path)?.is_some_and(|metadata| metadata.is_symlink())
            {
                aliases.insert(*directory);
                if attribute_metadata(&path.join(".gitattributes"))?
                    .is_some_and(|metadata| !metadata.is_symlink())
                {
                    return Err(failure(
                        "Git review refused: attributes are behind a directory symlink",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn attribute_metadata(path: &Path) -> Result<Option<std::fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(_) => Err(failure(ATTRIBUTE_READ)),
    }
}

fn guard_info_attributes(path: &Path) -> Result<()> {
    use rustix::fs::{self, Mode, OFlags};
    let file = match fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => std::fs::File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(_) => return Err(failure(ATTRIBUTE_READ)),
    };
    if !file
        .metadata()
        .map_err(|_| failure(ATTRIBUTE_READ))?
        .is_file()
    {
        return Err(failure(ATTRIBUTE_READ));
    }
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| failure(ATTRIBUTE_READ))?;
    if bytes.len() > LIMIT {
        return Err(failure("Git attribute inspection exceeded input limit"));
    }
    reject_filter_declarations(&bytes)
}

fn reject_filter_declarations(bytes: &[u8]) -> Result<()> {
    if bytes.split(|byte| *byte == b'\n').any(declares_filter) {
        Err(failure(FILTER_ATTRIBUTE))
    } else {
        Ok(())
    }
}

fn declares_filter(line: &[u8]) -> bool {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\r');
    let line = line.split(|byte| *byte == 0).next().unwrap_or_default();
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    let line = &line[line
        .iter()
        .position(|byte| !blank(byte))
        .unwrap_or(line.len())..];
    if line.starts_with(b"#") {
        return false;
    }
    // Git allows the first attribute to start immediately after a quoted pattern.
    let start = quoted_pattern_end(line)
        .or_else(|| line.iter().position(blank))
        .unwrap_or(line.len());
    line[start..]
        .split(blank)
        .any(|attr| attr.starts_with(b"filter="))
}

fn quoted_pattern_end(line: &[u8]) -> Option<usize> {
    let mut rest = line.strip_prefix(b"\"")?;
    while let Some((byte, tail)) = rest.split_first() {
        rest = tail;
        match byte {
            b'"' => return Some(line.len() - rest.len()),
            b'\\' => {
                let (escape, tail) = rest.split_first()?;
                rest = match escape {
                    b'a' | b'b' | b't' | b'n' | b'v' | b'f' | b'r' | b'\\' | b'"' => tail,
                    b'0'..=b'3' if tail.get(..2)?.iter().all(|b| matches!(b, b'0'..=b'7')) => {
                        &tail[2..]
                    }
                    _ => return None,
                };
            }
            _ => {}
        }
    }
    None
}

struct Output {
    code: Option<i32>,
    stdout: Vec<u8>,
    had_stderr: bool,
}

fn run_bounded(command: Command, limit: usize, timeout: Duration) -> Result<Output> {
    run_bounded_with_input(command, &[], limit, timeout)
}

// Nonblocking pipe I/O shares one deadline, even if a descendant retains a pipe.
fn run_bounded_with_input(
    mut command: Command,
    mut input: &[u8],
    limit: usize,
    timeout: Duration,
) -> Result<Output> {
    command
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command.spawn().map_err(|_| {
        failure(
            "The Git executable is unavailable or could not start. Check your Git installation.",
        )
    })?;
    let result = (|| {
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| failure("Git stdout unavailable"))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| failure("Git stderr unavailable"))?;
        let mut stdin = child.stdin.take();
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        let nonblocking = |pipe: &dyn std::os::fd::AsFd| {
            let flags = fcntl_getfl(pipe).map_err(|_| failure("Git pipe setup failed"))?;
            fcntl_setfl(pipe, flags | OFlags::NONBLOCK)
                .map_err(|_| failure("Git pipe setup failed"))
        };
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        if let Some(pipe) = &stdin {
            nonblocking(pipe)?;
        }
        let start = Instant::now();
        let mut bytes = Vec::new();
        let mut total = 0usize;
        let mut had_stderr = false;
        let mut out_done = false;
        let mut err_done = false;
        loop {
            if start.elapsed() >= timeout {
                return Err(failure("Git read exceeded time limit"));
            }
            let previous = total;
            let mut wrote = false;
            if let Some(pipe) = &mut stdin {
                match pipe.write(&input[..input.len().min(8192)]) {
                    Ok(0) => return Err(failure("Git pipe write failed")),
                    Ok(count) => {
                        input = &input[count..];
                        wrote = true;
                        if input.is_empty() {
                            stdin = None;
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::WouldBlock | ErrorKind::Interrupted
                        ) => {}
                    Err(_) => return Err(failure("Git pipe write failed")),
                }
            }
            // One chunk per pipe per iteration prevents starvation.
            for (pipe, done, keep) in [
                (&mut stdout as &mut dyn Read, &mut out_done, true),
                (&mut stderr as &mut dyn Read, &mut err_done, false),
            ] {
                if *done {
                    continue;
                }
                let mut buffer = [0; 8192];
                match pipe.read(&mut buffer) {
                    Ok(0) => *done = true,
                    Ok(count) => {
                        total += count;
                        if total > limit {
                            return Err(failure("Git read exceeded output limit"));
                        }
                        if keep {
                            bytes.extend_from_slice(&buffer[..count]);
                        } else {
                            had_stderr = true;
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => return Err(failure("Git pipe read failed")),
                }
            }
            if let Some(status) = child.try_wait().map_err(|_| failure("Git wait failed"))?
                && out_done
                && err_done
            {
                if !input.is_empty() {
                    return Err(failure("Git did not receive all input"));
                }
                return Ok(Output {
                    code: status.code(),
                    stdout: bytes,
                    had_stderr,
                });
            }
            if previous == total && !wrote {
                thread::sleep(Duration::from_millis(1));
            }
        }
    })();
    // Kill the group even when the direct child already exited: descendants may
    // still hold pipes. We never use external kill helpers or a shell here.
    if result.is_err()
        && let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.wait();
    result
}

fn text(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| failure("Git report contains non-UTF-8 metadata/path"))
}

fn records(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.ends_with(&[0]) {
        return Err(failure("malformed Git NUL protocol"));
    }
    Ok(bytes[..bytes.len() - 1].split(|b| *b == 0).collect())
}

fn parse_status(bytes: &[u8]) -> Result<Status> {
    let records = records(bytes)?;
    let mut branch = Vec::new();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < records.len() {
        let record = text(records[index])?;
        index += 1;
        if let Some(header) = record.strip_prefix("# branch.") {
            branch.push(header.to_owned());
            continue;
        }
        let (kind, fields) = match record.as_bytes().first() {
            Some(b'1') => ("ordinary", 8),
            Some(b'2') => ("rename_or_copy", 9),
            Some(b'u') => ("unmerged", 10),
            Some(b'?') => ("untracked", 1),
            _ => return Err(failure("malformed Git status record")),
        };
        let parts: Vec<_> = record.splitn(fields + 1, ' ').collect();
        if parts.len() != fields + 1 || parts[fields].is_empty() || parts[..fields].contains(&"") {
            return Err(failure("malformed Git status fields"));
        }
        let xy = if fields > 1 {
            let sub = parts[2].as_bytes();
            let valid_sub = sub == b"N..."
                || (sub.len() == 4
                    && sub[0] == b'S'
                    && b".C".contains(&sub[1])
                    && b".M".contains(&sub[2])
                    && b".U".contains(&sub[3]));
            let (modes, hashes) = if kind == "unmerged" {
                (&parts[3..7], &parts[7..10])
            } else {
                (&parts[3..6], &parts[6..8])
            };
            if !valid_sub
                || !modes.iter().all(|m| valid_mode(m))
                || !hashes.iter().all(|h| valid_hash(h))
            {
                return Err(failure("malformed Git status metadata"));
            }
            if kind == "rename_or_copy" {
                let score = parts[8];
                if !score.starts_with(['R', 'C'])
                    || score[1..].parse::<u8>().ok().is_none_or(|n| n > 100)
                {
                    return Err(failure("malformed Git rename score"));
                }
            }
            let xy = parts[1];
            if xy.len() != 2 || !xy.bytes().all(|b| b".MADRCUT?!".contains(&b)) {
                return Err(failure("malformed Git status change code"));
            }
            Some(xy.to_owned())
        } else {
            None
        };
        let original_path = if kind == "rename_or_copy" {
            let old = records
                .get(index)
                .ok_or_else(|| failure("missing Git rename path"))?;
            index += 1;
            let old = text(old)?;
            if old.is_empty() {
                return Err(failure("empty Git rename path"));
            }
            Some(old.to_owned())
        } else {
            None
        };
        entries.push(StatusEntry {
            kind: kind.into(),
            xy,
            path: parts[fields].into(),
            original_path,
        });
    }
    Ok(Status {
        schema: 1,
        read_only: true,
        branch,
        entries,
    })
}

fn valid_mode(mode: &str) -> bool {
    mode.len() == 6 && mode.bytes().all(|b| (b'0'..=b'7').contains(&b))
}

fn valid_hash(hash: &str) -> bool {
    matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_diff(bytes: &[u8]) -> Result<Vec<DiffEntry>> {
    let records = records(bytes)?;
    if records.len() % 2 != 0 {
        return Err(failure("malformed Git raw diff"));
    }
    records
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let header = text(pair[0])?
                .strip_prefix(':')
                .ok_or_else(|| failure("malformed Git raw header"))?;
            let parts: Vec<_> = header.split(' ').collect();
            if parts.len() != 5
                || !parts[0..2].iter().all(|m| valid_mode(m))
                || !parts[2..4].iter().all(|h| valid_hash(h))
                || parts[4].len() != 1
                || !b"ACDMTUXB".contains(&parts[4].as_bytes()[0])
            {
                return Err(failure("malformed Git raw diff fields"));
            }
            let path = text(pair[1])?;
            if path.is_empty() {
                return Err(failure("empty Git diff path"));
            }
            Ok(DiffEntry {
                change: parts[4].into(),
                old_mode: parts[0].into(),
                new_mode: parts[1].into(),
                path: path.into(),
            })
        })
        .collect()
}

/// Preserve patch line breaks, escape every other control/non-ASCII byte and
/// backslash. The same safe representation is used for JSON and terminal output.
fn escape_patch(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for byte in bytes {
        match byte {
            b'\n' => output.push('\n'),
            b'\\' => output.push_str("\\\\"),
            0x20..=0x7e => output.push(char::from(*byte)),
            _ => {
                let _ = write!(output, "\\x{byte:02x}");
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nul_parsers_and_escaping_fail_closed() {
        let status = parse_status(b"# branch.head (detached)\0? line\nname\0").unwrap();
        assert_eq!(status.entries[0].path, "line\nname");
        assert!(parse_status(b"? x").is_err());
        assert!(parse_status(b"? \xff\0").is_err());
        assert!(parse_status(b"2 R. N... 100644 100644 100644 a b R100 new\0").is_err());
        assert!(parse_diff(b":100644 100644 bad bad M\0x\0").is_err());
        assert_eq!(
            escape_patch(b"a\x1b\r\t\xff\\\n"),
            "a\\x1b\\x0d\\x09\\xff\\\\\n"
        );
    }

    #[test]
    fn runner_bounds_stdin_with_the_same_deadline() {
        let input = vec![b'x'; 1024 * 1024];
        let output =
            run_bounded_with_input(Command::new("/bin/cat"), &input, LIMIT, TIMEOUT).unwrap();
        assert_eq!(output.code, Some(0));
        assert_eq!(output.stdout, input);

        let mut child = Command::new("/bin/sh");
        child.args(["-c", "while :; do :; done"]);
        let start = Instant::now();
        let error = run_bounded_with_input(child, &input, LIMIT, Duration::from_millis(30))
            .err()
            .unwrap();
        assert!(error.to_string().contains("time limit"));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn runner_bounds_both_streams_deadlines_and_redacts_errors() {
        let command = |script: &str| {
            let mut command = Command::new("/bin/sh");
            command.env_clear().args(["-c", script]);
            command
        };
        for script in [
            "while :; do printf secret; done",
            "while :; do printf secret >&2; done",
        ] {
            let error = run_bounded(command(script), 1024, Duration::from_secs(2))
                .err()
                .unwrap();
            assert!(error.to_string().contains("output limit"));
            assert!(!error.to_string().contains("secret"));
        }
        let start = Instant::now();
        assert!(
            run_bounded(
                command("while :; do :; done"),
                1024,
                Duration::from_millis(30)
            )
            .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(2));
        // Descendant retains pipes after the direct child exits.
        assert!(
            run_bounded(
                command("(while :; do :; done) & exit 0"),
                1024,
                Duration::from_millis(30)
            )
            .is_err()
        );
    }
}
