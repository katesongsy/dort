//! Reviewed, explicitly invoked user-level scripts.
mod change;
mod process;
mod recovery;
use crate::{
    Error, Manifest, Result,
    context::HostContext,
    error::io_error,
    git::Git,
    local::LocalConfig,
    model::{FileMode, base_profiles},
    observation::{self, Entry, Kind},
    pins::{self, CommitOid},
    profiles,
    state::{PrivateDir, WriterLock},
};
pub(crate) use change::{AutoCandidate, auto_candidates, validate_graph};
pub use change::{ChangeStatus, ToolFacts, predecessor_evidence, verified_tool_facts};
pub use recovery::{
    RecoveryApproval, RecoveryPreview, RecoveryResult, RecoveryReview, SnapshotRef,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const MAX_SOURCE: u64 = 1024 * 1024;
pub const WARNING: &str = "This script runs with your ordinary filesystem and network access. It can read credentials and make irreversible changes. Dort does not sandbox or roll back scripts.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interpreter {
    #[default]
    Sh,
    Bash,
}
impl Interpreter {
    fn path(self) -> &'static Path {
        Path::new(match self {
            Self::Sh => "/bin/sh",
            Self::Bash => "/bin/bash",
        })
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Policy {
    #[default]
    Manual,
    OnChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub id: String,
    pub source: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub interpreter: Interpreter,
    #[serde(default = "base_profiles")]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub requires_files: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
}
fn default_timeout() -> u64 {
    300
}
fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid(reason.into())
}
impl Declaration {
    pub(crate) fn issues(&self) -> Vec<String> {
        let mut issues = Vec::new();
        if !crate::manifest::identifier(&self.id) || self.id.len() > 128 {
            issues.push("Invalid script ID.".into());
        }
        if !valid_script_path(&self.source) {
            issues.push(format!(
                "{}: choose a regular file under scripts/.",
                self.id
            ));
        }
        if self.inputs.len() > 16 || self.inputs.iter().any(|path| !valid_script_path(path)) {
            issues.push(format!(
                "{}: choose up to 16 input files under scripts/.",
                self.id
            ));
        }
        let mut paths = BTreeSet::new();
        paths.insert(&self.source);
        for path in &self.inputs {
            if paths
                .iter()
                .any(|other| crate::manifest::paths_overlap(other, path))
            {
                issues.push(format!(
                    "{}: source and input paths must not overlap.",
                    self.id
                ));
            }
            paths.insert(path);
        }
        if self.policy == Policy::Manual && !self.after.is_empty() {
            issues.push(format!("{}: after requires policy = on-change.", self.id));
        }
        if self.args.len() > 64 || self.args.iter().any(|a| a.len() > 4096 || a.contains('\0')) {
            issues.push(format!(
                "{}: too many or invalid script arguments.",
                self.id
            ));
        }
        if !(1..=3600).contains(&self.timeout_seconds) {
            issues.push(format!("{}: timeout must be 1–3600 seconds.", self.id));
        }
        issues
    }
}

pub(crate) fn valid_script_path(path: &Path) -> bool {
    crate::manifest::valid_source(path)
        && path.starts_with("scripts")
        && path != Path::new("scripts")
        && !path
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
        && path
            .to_str()
            .is_some_and(|p| !p.split('/').any(str::is_empty))
}

#[derive(Clone, Serialize)]
pub struct InputFile {
    pub path: PathBuf,
    pub sha256: String,
    pub text: String,
    pub dirty: bool,
}

#[derive(Serialize)]
pub struct Listing {
    pub declaration: Declaration,
    pub active: bool,
}
fn scope(
    host: &HostContext,
    root: &Path,
    temporary: &[String],
) -> Result<(LocalConfig, Manifest, Entry, BTreeSet<String>)> {
    let local = LocalConfig::load(host)?;
    let (manifest, entry) = observation::read_manifest(&root.join("dort.toml"))?;
    let active = profiles::active(&local.profile_rows(
        &manifest.profiles,
        host.platform,
        Some(root),
        temporary,
    )?);
    Ok((local, manifest, entry, active))
}
pub fn list(host: &HostContext, root: &Path, temporary: &[String]) -> Result<Vec<Listing>> {
    let (_, manifest, _, active) = scope(host, root, temporary)?;
    Ok(manifest
        .scripts
        .into_iter()
        .map(|declaration| Listing {
            active: profiles::selected(&declaration.profiles, &active),
            declaration,
        })
        .collect())
}

#[derive(Serialize)]
pub struct Review {
    pub repository: PathBuf,
    pub repository_id: String,
    pub declaration: Declaration,
    pub active_profiles: BTreeSet<String>,
    pub revision: Vec<String>,
    pub dirty_source: bool,
    pub source_sha256: String,
    pub source_text: String,
    pub inputs: Vec<InputFile>,
    pub interpreter: PathBuf,
    pub search_dirs: Vec<PathBuf>,
    pub required_files: Vec<Entry>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pinned_required_files: BTreeMap<String, CommitOid>,
    pub warning: &'static str,
}
pub struct Preview {
    review: Review,
    manifest: Entry,
    config: Entry,
    interpreter: Entry,
    source: Entry,
    input_entries: Vec<Entry>,
    temporary: Vec<String>,
    required_targets: Vec<Entry>,
    pinned_sources: BTreeMap<PathBuf, PathBuf>,
    fingerprint: String,
}
impl Preview {
    pub fn prepare(
        host: &HostContext,
        root: &Path,
        temporary: &[String],
        id: &str,
        git: &Git,
        search_dirs: &[PathBuf],
    ) -> Result<Self> {
        let (local, manifest, entry, active) = scope(host, root, temporary)?;
        let declaration = manifest
            .scripts
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| invalid("Script not found."))?;
        if !profiles::selected(&declaration.profiles, &active) {
            return Err(invalid("Script profile is inactive."));
        }
        for id in &declaration.after {
            if !manifest
                .scripts
                .iter()
                .any(|s| &s.id == id && profiles::selected(&s.profiles, &active))
            {
                return Err(invalid(format!("Required script {id} is inactive.")));
            }
        }
        let tool_order = manifest.dependency_order(host.platform, &active)?;
        for id in &declaration.requires {
            if !tool_order.contains(id) {
                return Err(invalid(format!("Required tool {id} is inactive.")));
            }
        }
        // An unfinished transition still needs recovery before using deployed links.
        crate::pin_journal::guard_pending(host)?;
        let repository_id = local
            .repository_id(root)
            .ok_or_else(|| invalid("Register the repository before reviewing scripts."))?;
        let path = root.join(&declaration.source);
        git.script_tracked(root, &declaration.source)?;
        let status = git.status(root)?;
        let source = observation::inspect(&path, true)?.stable_parents();
        let bytes = source_bytes(&source)?;
        let source_text =
            String::from_utf8(bytes).map_err(|_| invalid("Script must be UTF-8 text."))?;
        if source_text.contains('\0') {
            return Err(invalid("Script must be text, without NUL bytes."));
        }
        let mut inputs = Vec::new();
        let mut input_entries = Vec::new();
        let mut total_bytes = source_text.len();
        for relative in &declaration.inputs {
            git.script_tracked(root, relative)?;
            let observed = observation::inspect(&root.join(relative), true)?.stable_parents();
            let bytes = source_bytes(&observed)?;
            total_bytes += bytes.len();
            if total_bytes > 16 * 1024 * 1024 {
                return Err(invalid("Script and inputs exceed 16 MiB."));
            }
            let text = String::from_utf8(bytes)
                .map_err(|_| invalid("Script inputs must be UTF-8 text."))?;
            if text.contains('\0') {
                return Err(invalid("Script inputs must be text, without NUL bytes."));
            }
            inputs.push(InputFile {
                path: relative.clone(),
                sha256: crate::journal::digest(text.as_bytes()),
                text,
                dirty: status.entries.iter().any(|e| {
                    Path::new(&e.path) == relative
                        || e.original_path
                            .as_deref()
                            .is_some_and(|p| Path::new(p) == relative)
                }),
            });
            input_entries.push(observed);
        }
        inputs.sort_by(|a, b| a.path.cmp(&b.path));
        let executable = declaration
            .interpreter
            .path()
            .canonicalize()
            .map_err(|_| invalid("Shell interpreter not found."))?;
        // System executables are not user-owned dotfiles; hash their bytes
        // through the checked descriptor instead of the dotfile classifier.
        let mut interpreter = observation::inspect(&executable, false)?.stable_parents();
        let effective = rustix::process::geteuid().as_raw();
        let fingerprint = interpreter
            .fingerprint
            .as_ref()
            .filter(|f| {
                interpreter.kind == Kind::Regular
                    && f.mode & 0o111 != 0
                    && f.mode & 0o7022 == 0
                    && f.uid != effective
            })
            .ok_or_else(|| invalid("Shell interpreter must be a trusted system executable."))?;
        let handle = observation::parent_handle(&executable)?;
        let bytes =
            observation::read_checked_bounded(&handle, &executable, fingerprint, 16 * 1024 * 1024)?;
        interpreter.sha256 = Some(crate::journal::digest(&bytes));
        let mut required_files = Vec::new();
        let mut required_targets = Vec::new();
        let mut pinned_required_files = BTreeMap::new();
        let mut pinned_sources = BTreeMap::new();
        let group = if declaration.requires_files.is_empty() {
            None
        } else {
            pins::active(host, repository_id)?.0
        };
        for id in &declaration.requires_files {
            let file = manifest
                .files
                .iter()
                .find(|f| &f.id == id)
                .ok_or_else(|| invalid("Required file not found."))?;
            if !profiles::selected(&file.profiles, &active) {
                return Err(invalid(format!("Required file {id} is inactive.")));
            }
            if let Some((group, pin)) = group
                .as_ref()
                .and_then(|group| group.pins.get(id).map(|pin| (group, pin)))
            {
                if !pin.matches(host, root, file) {
                    return Err(invalid(format!(
                        "Pin {id} no longer matches its required file mapping."
                    )));
                }
                let expected = group.retained(host, repository_id, pin)?;
                let source = pins::retained_entry(&expected, &pin.blob)
                    .map_err(|error| invalid(format!("Required pinned file {id}: {error}")))?;
                observation::checked_parent(&pin.target)?;
                let deployed = observation::inspect(&pin.target, false)?.stable_parents();
                if !pins::owned_link(&deployed, &expected) {
                    return Err(invalid(format!(
                        "Required pinned file {id} needs repair. Use Files to repair its Home link."
                    )));
                }
                pinned_required_files.insert(id.clone(), group.active.clone());
                pinned_sources.insert(deployed.path.clone(), root.join(&pin.source));
                required_files.push(source);
                required_targets.push(deployed);
                continue;
            }
            if file.mode == FileMode::Template {
                let generated = crate::generated::Preview::prepare(host, root, id)?;
                if generated.drift_status != Some(crate::generated::DriftStatus::UpToDate) {
                    return Err(invalid(format!(
                        "Deploy the current generated file {id} before running this script."
                    )));
                }
                let target = observation::inspect(&generated.destination, true)?.stable_parents();
                if target.sha256.is_none() {
                    return Err(invalid("Required generated file cannot be verified."));
                }
                required_files.push(target.clone());
                required_targets.push(target);
                continue;
            }
            if file.mode != FileMode::Link {
                return Err(invalid("Secret files cannot be script prerequisites."));
            }
            let relative = file
                .source_for(host.platform)
                .ok_or_else(|| invalid("Required file has no source."))?;
            let expected = root.join(relative);
            let target = host.target_path(&file.target, Some(root))?;
            let source = observation::inspect(&expected, true)?.stable_parents();
            let mut blockers = Vec::new();
            crate::planner::regular(
                &source,
                id,
                rustix::process::geteuid().as_raw(),
                &mut blockers,
            );
            let deployed = observation::inspect(&target, false)?.stable_parents();
            if !blockers.is_empty() || observation::link_path(&deployed).as_ref() != Some(&expected)
            {
                return Err(invalid(format!(
                    "Deploy required file {id} before running this script."
                )));
            }
            required_files.push(source);
            required_targets.push(deployed);
        }
        let mut paths = Vec::new();
        for path in search_dirs {
            if crate::context::validate_absolute(path).is_ok() && !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        crate::tools::validate_tool_search_dirs(&paths)?;
        let review = Review {
            repository: root.to_owned(),
            repository_id: repository_id.to_owned(),
            dirty_source: status.entries.iter().any(|e| {
                Path::new(&e.path) == declaration.source
                    || e.original_path
                        .as_deref()
                        .is_some_and(|p| Path::new(p) == declaration.source)
            }),
            declaration,
            active_profiles: active,
            revision: status.branch,
            source_sha256: source
                .sha256
                .clone()
                .ok_or_else(|| invalid("Script cannot be fingerprinted."))?,
            source_text,
            inputs,
            interpreter: executable,
            search_dirs: paths,
            required_files,
            pinned_required_files,
            warning: WARNING,
        };
        let manifest = entry.stable_parents();
        let config = observation::inspect(&host.local_config_path(), false)?.stable_parents();
        let fingerprint = crate::journal::digest(
            &serde_json::to_vec(&(
                &review,
                &manifest,
                &config,
                &interpreter,
                &source,
                &input_entries,
                &required_targets,
            ))
            .map_err(|_| invalid("Could not encode script review."))?,
        );
        Ok(Self {
            review,
            manifest,
            config,
            source,
            input_entries,
            interpreter,
            temporary: temporary.to_vec(),
            required_targets,
            pinned_sources,
            fingerprint,
        })
    }
    pub fn review(&self) -> &Review {
        &self.review
    }
    pub(crate) fn approval_fingerprint(&self) -> &str {
        &self.fingerprint
    }
    pub fn change_fingerprint(
        &self,
        tools: &ToolFacts,
        after: &BTreeMap<String, String>,
    ) -> Result<String> {
        change::fingerprint(self, tools, after)
    }
    pub fn approve(self) -> Approval {
        Approval(self)
    }
}
/// Observe a new declaration's source before saving (without running Git).
pub(crate) fn validate_source(root: &Path, script: &Declaration) -> Result<()> {
    let issues = script.issues();
    if !issues.is_empty() {
        return Err(Error::Validation(issues));
    }
    for path in std::iter::once(&script.source).chain(&script.inputs) {
        let entry = observation::inspect(&root.join(path), true)?;
        let bytes = source_bytes(&entry)?;
        if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
            return Err(invalid("Script and input files must be UTF-8 text."));
        }
    }
    Ok(())
}

fn source_bytes(entry: &Entry) -> Result<Vec<u8>> {
    let mut blockers = Vec::new();
    crate::planner::regular(
        entry,
        "Script",
        rustix::process::geteuid().as_raw(),
        &mut blockers,
    );
    if !blockers.is_empty() {
        return Err(invalid(blockers.join("\n")));
    }
    let handle = observation::parent_handle(&entry.path)?;
    let fingerprint = entry
        .fingerprint
        .as_ref()
        .ok_or_else(|| invalid("Script missing."))?;
    let bytes = observation::read_checked_bounded(&handle, &entry.path, fingerprint, MAX_SOURCE)?;
    if entry.sha256.as_deref() != Some(&crate::journal::digest(&bytes)) {
        return Err(invalid("Script changed during review."));
    }
    Ok(bytes)
}
pub struct ExecutionEvidence<'a> {
    pub tools: &'a ToolFacts,
    pub after: &'a BTreeMap<String, String>,
    pub environment_run: Option<&'a str>,
}
pub struct Approval(Preview);
impl Approval {
    /// Re-observe under the host mutation lock. The service must check provider
    /// prerequisites using the dedicated provider review before calling this.
    pub fn execute(
        self,
        host: &HostContext,
        git: &Git,
        lock: &WriterLock,
        verified_tools: &BTreeSet<String>,
        cancelled: impl Fn() -> bool,
    ) -> Result<RunResult> {
        self.execute_inner(host, git, lock, verified_tools, None, None, cancelled)
    }
    /// Explicitly reviewed run with stable package and predecessor evidence.
    pub fn execute_with_evidence(
        self,
        host: &HostContext,
        git: &Git,
        lock: &WriterLock,
        evidence: ExecutionEvidence<'_>,
        cancelled: impl Fn() -> bool,
    ) -> Result<RunResult> {
        let ExecutionEvidence {
            tools,
            after,
            environment_run,
        } = evidence;
        let marker = if self.0.review.declaration.policy == Policy::OnChange {
            Some(self.0.change_fingerprint(tools, after)?)
        } else {
            None
        };
        let verified = tools.keys().cloned().collect();
        self.execute_inner(
            host,
            git,
            lock,
            &verified,
            marker,
            environment_run,
            cancelled,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_inner(
        self,
        host: &HostContext,
        git: &Git,
        lock: &WriterLock,
        verified_tools: &BTreeSet<String>,
        change_fingerprint: Option<String>,
        environment_run: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<RunResult> {
        lock.check_context(host)?;
        if rustix::process::geteuid().as_raw() == 0 {
            return Err(invalid("Run Dort as a normal user, not root."));
        }
        let old = self.0;
        let current = Preview::prepare(
            host,
            &old.review.repository,
            &old.temporary,
            &old.review.declaration.id,
            git,
            &old.review.search_dirs,
        )?;
        if old.fingerprint != current.fingerprint
            || old.manifest != current.manifest
            || old.config != current.config
            || old.source != current.source
            || old.interpreter != current.interpreter
            || old.input_entries != current.input_entries
            || old.required_targets != current.required_targets
        {
            return Err(invalid("Script review changed. Review it again."));
        }
        if !old
            .review
            .declaration
            .requires
            .iter()
            .all(|id| verified_tools.contains(id))
        {
            return Err(invalid("Check required tools before running this script."));
        }
        if old.review.declaration.policy == Policy::OnChange && change_fingerprint.is_none() {
            return Err(invalid("On-change scripts need verified change evidence."));
        }
        let state = PrivateDir::open(&host.state_dir.join("scripts-attempts"), true)?
            .ok_or_else(|| invalid("Script history unavailable."))?;
        let id = crate::adoption::transaction_id();
        use std::os::unix::fs::PermissionsExt;
        let snapshot = tempfile::Builder::new()
            .prefix("script-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(&state.path)
            .map_err(|e| io_error("create private script snapshot", &state.path, e))?;
        let reference = SnapshotRef::capture(snapshot.path())?;
        let file = snapshot.path().join(&old.review.declaration.source);
        write_snapshot_file(&file, old.review.source_text.as_bytes())?;
        for input in &old.review.inputs {
            write_snapshot_file(&snapshot.path().join(&input.path), input.text.as_bytes())?;
        }
        let mut attempt = Attempt {
            schema: 1,
            id,
            repository: old.review.repository.clone(),
            repository_id: old.review.repository_id.clone(),
            script: old.review.declaration.id.clone(),
            fingerprint: old.fingerprint,
            change_fingerprint,
            environment_run: environment_run.map(str::to_owned),
            started_ns: Some(now_ns()),
            snapshot: Some(reference.clone()),
            snapshot_cleaned: false,
            reconciled_at: None,
            revision: old.review.revision.clone(),
            dirty_source: old.review.dirty_source,
            interpreter: old.review.interpreter.clone(),
            started: now(),
            ended: None,
            status: Status::Interrupted,
            exit_code: None,
            signal: None,
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let record = format!("{}.json", attempt.id);
        state.create(&record, encode(&attempt)?.as_bytes())?;
        let snapshot = snapshot.keep();
        let outcome = process::run(host, &old.review, &snapshot, &file, cancelled);
        attempt.ended = Some(now());
        attempt.status = outcome.status;
        attempt.exit_code = outcome.exit_code;
        attempt.signal = outcome.signal;
        attempt.stdout_truncated = outcome.stdout.truncated;
        attempt.stderr_truncated = outcome.stderr.truncated;
        state.replace(&record, &encode(&attempt)?)?;
        if attempt.status != Status::Interrupted
            && recovery::cleanup_after_run(&state, &reference).is_ok()
        {
            attempt.snapshot_cleaned = true;
            state.replace(&record, &encode(&attempt)?)?;
        }
        Ok(RunResult {
            attempt,
            stdout: outcome.stdout.safe_text(),
            stderr: outcome.stderr.safe_text(),
        })
    }
}
fn write_snapshot_file(file: &Path, bytes: &[u8]) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    std::fs::create_dir_all(file.parent().expect("validated script path"))
        .map_err(|e| io_error("create script folder", file, e))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| io_error("write approved script snapshot", file, e))
}
fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u64::MAX as u128) as u64
}
fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| invalid("Could not encode script history."))
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Succeeded,
    Failed,
    SpawnFailed,
    TimedOut,
    Cancelled,
    Interrupted,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub schema: u32,
    pub id: String,
    pub repository: PathBuf,
    pub repository_id: String,
    pub script: String,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<SnapshotRef>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snapshot_cleaned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciled_at: Option<u64>,
    pub revision: Vec<String>,
    pub dirty_source: bool,
    pub interpreter: PathBuf,
    pub started: u64,
    pub ended: Option<u64>,
    pub status: Status,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}
#[derive(Serialize)]
pub struct RunResult {
    pub attempt: Attempt,
    pub stdout: String,
    pub stderr: String,
}
pub fn history(host: &HostContext, root: &Path) -> Result<Vec<Attempt>> {
    let Some(state) = PrivateDir::open(&host.state_dir.join("scripts-attempts"), false)? else {
        return Ok(vec![]);
    };
    let local = LocalConfig::load(host)?;
    let id = local
        .repository_id(root)
        .ok_or_else(|| invalid("Choose a registered repository."))?;
    let mut attempts = Vec::new();
    for entry in std::fs::read_dir(&state.path)
        .map_err(|e| io_error("list script history", &state.path, e))?
    {
        let entry = entry.map_err(|e| io_error("read script history entry", &state.path, e))?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|s| s.ends_with(".json")) else {
            continue;
        };
        let Some(text) = state.read_bounded(name, 64 * 1024)? else {
            continue;
        };
        let attempt: Attempt =
            serde_json::from_str(&text).map_err(|_| invalid("Invalid script history record."))?;
        if attempt.schema != 1 {
            return Err(invalid("Unsupported script history version."));
        }
        if attempt.repository_id == id {
            attempts.push(attempt);
        }
    }
    attempts.sort_by(|a, b| {
        b.started_ns
            .unwrap_or_else(|| b.started.saturating_mul(1_000_000_000))
            .cmp(
                &a.started_ns
                    .unwrap_or_else(|| a.started.saturating_mul(1_000_000_000)),
            )
            .then(b.id.cmp(&a.id))
    });
    Ok(attempts)
}
