//! Package-manager checks. Passive reads and planning do not call them.
//! Checks can run configuration and plugin code and change caches.
use super::install::brew::Launcher;
use crate::model::Provider;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    os::unix::process::CommandExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

mod catalog;
mod npm_discovery;

const LIMIT: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
pub const WARNING: &str = "Runs a local package-manager program. It can run configuration and plugin code, and change caches or logs. No packages are installed. Results are what the package manager reports; Dort does not verify ownership or command identity.";

/// Fixed provider inventory protocols.
/// Managed npm checks require an explicit Node/CLI/prefix binding.
/// Standalone npm inventory has a separate read-only PATH-based capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
    BrewFormulae,
    NpmGlobals,
}
impl Query {
    pub fn provider(self) -> Provider {
        match self {
            Self::BrewFormulae => Provider::Brew,
            Self::NpmGlobals => Provider::Npm,
        }
    }
    fn arguments(self) -> Vec<String> {
        let args: &[&str] = match self {
            Self::BrewFormulae => &["info", "--json=v2", "--installed", "--formula"],
            Self::NpmGlobals => &[
                "ls",
                "--global",
                "--json",
                "--depth=0",
                "--offline",
                "--ignore-scripts",
                "--logs-max=0",
                "--update-notifier=false",
                "--audit=false",
                "--fund=false",
            ],
        };
        args.iter().map(|s| (*s).to_owned()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    #[error("inspection requires absolute UTF-8 paths without dot components")]
    InvalidPath,
    #[error("inspection requires an explicit nonempty trusted executable search path")]
    InvalidSearchPath,
    #[error("npm inspection requires Node, npm CLI and install location")]
    InvalidNpmBinding,
    #[error(
        "Dort could not find or start the package manager. Check Tools / Settings and try again."
    )]
    Unavailable,
    #[error("provider pipe setup/read failed")]
    Pipe,
    #[error("provider wait failed")]
    Wait,
    #[error(
        "The package manager did not finish in time. Check that the package manager responds, then try again."
    )]
    Timeout,
    #[error(
        "The package manager returned too much data. Check the selected package manager and install location in Tools / Settings."
    )]
    OutputLimit,
    #[error(
        "The package manager check failed. Dort does not show raw output. Check the package manager before trying again."
    )]
    QueryFailed,
    #[error(
        "Dort could not read the package manager's results. Dort does not show raw output. Check the package manager version in Tools / Settings."
    )]
    Malformed,
    #[error("package database contains incomplete or repair-required packages")]
    IncompletePackages,
}

/// Whitelisted metadata only. No raw stdout/stderr, configuration or environment values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installation {
    /// Provider-reported identifier, not inferred from a binary name.
    pub package: String,
    pub version: String,
}

/// A failed observation is never represented as a healthy empty catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Observation {
    Complete { installations: Vec<Installation> },
    Unavailable { reason: Failure },
}
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub description: Description,
    pub observation: Observation,
}
/// Explicit caller-selected scope, not proof that Node is installed/owned by Dort.
/// The npm launcher is never run: the selected Node executes the selected CLI script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpmBinding {
    /// Legacy label in durable attempt records. New live bindings leave it empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub runtime_tool: String,
    pub node: PathBuf,
    pub npm_cli: PathBuf,
    pub prefix: PathBuf,
}

/// Inspectable description; deserializing a report never grants execution authority.
#[derive(Debug, Clone, Serialize)]
pub struct Description {
    pub query: Query,
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub working_directory: &'static str,
    pub home: PathBuf,
    pub trusted_search_path: Vec<PathBuf>,
    pub npm_binding: Option<NpmBinding>,
    /// Reported global prefix for standalone inventory, never a runtime binding.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm_global_prefix: Option<PathBuf>,
    pub warning: &'static str,
    pub output_limit_bytes: usize,
    pub timeout_seconds: u64,
    #[serde(skip)]
    brew_launcher: Option<Launcher>,
    #[serde(skip)]
    pub npm_identity: Option<super::npm_runtime::Identity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm_install_writable: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub npm_location_not_created: bool,
}
impl Description {
    pub fn physical_executable(&self) -> &Path {
        self.brew_launcher
            .as_ref()
            .map_or(&self.executable, Launcher::script)
    }

    pub(crate) fn same_brew_launch(&self, other: &Self) -> bool {
        match (&self.brew_launcher, &other.brew_launcher) {
            (Some(a), Some(b)) => a.same_native_link(b),
            (None, None) => true,
            _ => false,
        }
    }

    pub(crate) fn brew_current(&self) -> bool {
        match &self.brew_launcher {
            Some(launcher) => launcher.program() == self.executable && launcher.current(&self.home),
            None => true,
        }
    }
}
/// An in-memory capability with fixed arguments and no arbitrary environment/command API.
/// Preparing or describing it never starts a process.
pub struct Preview {
    description: Description,
    prefix_probe: Option<Description>,
}
/// Single-use authority, deliberately not Clone/Debug/Serialize/Deserialize.
pub struct Approval(Preview);

pub(super) fn absolute(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some()
        && path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        // Path::components normalizes interior '.'; reject it in the supplied spelling too.
        && !path.to_str().unwrap_or("").split('/').any(|c| c == "." || c == "..")
}
impl Preview {
    /// All paths are explicit application-boundary trust decisions, never manifest strings.
    /// The query runs at /, not in a repository. The caller must not probe PATH candidates
    /// to decide whether they are trustworthy. No trust is persisted here.
    pub fn new(
        query: Query,
        executable: PathBuf,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        Self::unbound_brew(query, executable, home, trusted_search_path)?.bind_brew()
    }

    pub(super) fn unbound_brew(
        query: Query,
        executable: PathBuf,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        if query == Query::NpmGlobals {
            return Err(Failure::InvalidNpmBinding);
        }
        Self::with_binding(query, executable, home, trusted_search_path, None)
    }

    pub(super) fn bind_brew(mut self) -> Result<Self, Failure> {
        let d = &mut self.description;
        if d.query == Query::BrewFormulae && Launcher::split_prefix(&d.executable).is_some() {
            let launcher =
                Launcher::observe(&d.executable, &d.home).map_err(|_| Failure::Unavailable)?;
            d.executable = launcher.program().to_owned();
            d.brew_launcher = Some(launcher);
        }
        Ok(self)
    }
    /// Standalone inventory through a trusted npm program from the application PATH.
    /// Approval covers prefix discovery and a global list scoped to that reported prefix.
    /// It grants no declared-runtime or installation authority.
    pub fn npm_inventory(
        executable: PathBuf,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        let mut preview = Self::with_binding(
            Query::NpmGlobals,
            executable,
            home,
            trusted_search_path,
            None,
        )?;
        preview.description.warning = npm_discovery::WARNING;
        let mut probe = preview.description.clone();
        probe.arguments = npm_discovery::prefix_arguments();
        probe.output_limit_bytes = npm_discovery::PREFIX_LIMIT;
        preview.prefix_probe = Some(probe);
        Ok(preview)
    }
    /// The manifest does not choose the local Node installation.
    pub fn npm(
        _manifest: &crate::Manifest,
        binding: NpmBinding,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        Self::npm_probe(binding, home, trusted_search_path)
    }
    pub fn bound_npm(
        binding: NpmBinding,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        if binding.prefix == home {
            return Err(Failure::InvalidNpmBinding);
        }
        let identity =
            super::npm_runtime::Identity::observe(&binding).map_err(|_| Failure::Unavailable)?;
        let writable = super::install::npm::install_location(&home, &binding.prefix).is_ok();
        let mut result = Self::npm_probe(binding, home, trusted_search_path)?;
        result.description.npm_location_not_created =
            identity.location.kind == crate::observation::Kind::Missing;
        result.description.npm_identity = Some(identity);
        result.description.npm_install_writable = Some(writable);
        Ok(result)
    }
    /// Historical metadata inspection only. Does not assert a current declaration,
    /// runtime satisfaction or installation eligibility. Never an install capability.
    pub(crate) fn npm_probe(
        binding: NpmBinding,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        if binding.runtime_tool.len() > 256
            || !binding
                .runtime_tool
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(Failure::InvalidNpmBinding);
        }
        if !absolute(&binding.node) || !absolute(&binding.npm_cli) || !absolute(&binding.prefix) {
            return Err(Failure::InvalidPath);
        }
        Self::with_binding(
            Query::NpmGlobals,
            binding.node.clone(),
            home,
            trusted_search_path,
            Some(binding),
        )
    }
    fn with_binding(
        query: Query,
        executable: PathBuf,
        home: PathBuf,
        trusted_search_path: Vec<PathBuf>,
        npm_binding: Option<NpmBinding>,
    ) -> Result<Self, Failure> {
        if !absolute(&executable) || !absolute(&home) {
            return Err(Failure::InvalidPath);
        }
        if trusted_search_path.is_empty()
            || trusted_search_path.iter().any(|p| !absolute(p))
            || std::env::join_paths(&trusted_search_path).is_err()
        {
            return Err(Failure::InvalidSearchPath);
        }
        let mut arguments = query.arguments();
        if let Some(binding) = &npm_binding {
            arguments.insert(
                0,
                binding
                    .npm_cli
                    .to_str()
                    .ok_or(Failure::InvalidPath)?
                    .to_owned(),
            );
            arguments.extend([
                super::npm_runtime::USER_CONFIG.into(),
                super::npm_runtime::GLOBAL_CONFIG.into(),
                "--force=false".into(),
            ]);
            arguments.push("--prefix".into());
            arguments.push(
                binding
                    .prefix
                    .to_str()
                    .ok_or(Failure::InvalidPath)?
                    .to_owned(),
            );
        }
        Ok(Self {
            prefix_probe: None,
            description: Description {
                query,
                executable,
                arguments,
                working_directory: "/",
                home,
                trusted_search_path,
                npm_binding,
                npm_global_prefix: None,
                warning: WARNING,
                output_limit_bytes: LIMIT,
                timeout_seconds: TIMEOUT.as_secs(),
                brew_launcher: None,
                npm_identity: None,
                npm_install_writable: None,
                npm_location_not_created: false,
            },
        })
    }
    pub fn description(&self) -> &Description {
        &self.description
    }
    pub fn prefix_probe(&self) -> Option<&Description> {
        self.prefix_probe.as_ref()
    }
    /// Presentation calls this only after deliberate approval of this exact live preview.
    /// This is inspection authority only, never installation/mutation approval.
    pub fn approve(self) -> Approval {
        Approval(self)
    }
}
impl Approval {
    pub fn inspect(self) -> Report {
        self.0.inspect_approved()
    }
}
impl Preview {
    pub(super) fn inspect_approved(&self) -> Report {
        let mut description = self.description.clone();
        let npm_current = || {
            self.description
                .npm_identity
                .as_ref()
                .is_none_or(|expected| {
                    self.description
                        .npm_binding
                        .as_ref()
                        .is_some_and(|binding| {
                            super::npm_runtime::Identity::observe(binding)
                                .is_ok_and(|current| current == *expected)
                        })
                })
        };
        let result = if !npm_current() {
            Err(Failure::Unavailable)
        } else if let Some(probe) = &self.prefix_probe {
            npm_discovery::inspect(probe, &mut description)
        } else if !description.brew_current() {
            Err(Failure::Unavailable)
        } else {
            let missing = description.npm_binding.as_ref().and_then(missing_prefix);
            let result = run_bounded_status(command(&description), LIMIT, TIMEOUT);
            if !description.brew_current() || !npm_current() {
                Err(Failure::Unavailable)
            } else {
                match result {
                    Ok((bytes, true)) => catalog::parse(description.query, &bytes),
                    // npm 11 returns ENOENT for a not-yet-created global prefix.
                    // Only this exact provider diagnostic plus independent stable
                    // absence evidence is an empty scope. Never hide generic errors.
                    Ok((bytes, false))
                        if missing.as_ref().is_some_and(|before| {
                            description.npm_binding.as_ref().is_some_and(|binding| {
                                missing_prefix(binding).as_ref() == Some(before)
                                    && catalog::absent_npm_prefix(&bytes, &binding.prefix)
                            })
                        }) =>
                    {
                        description.npm_location_not_created = true;
                        Ok(vec![])
                    }
                    Ok((_, false)) => Err(Failure::QueryFailed),
                    Err(reason) => Err(reason),
                }
            }
        };
        Report {
            description,
            observation: match result {
                Ok(installations) => Observation::Complete { installations },
                Err(reason) => Observation::Unavailable { reason },
            },
        }
    }
}
fn missing_prefix(binding: &NpmBinding) -> Option<crate::observation::Entry> {
    let entry = crate::observation::inspect(&binding.prefix, false)
        .ok()?
        .stable_parents();
    if entry.kind != crate::observation::Kind::Missing {
        return None;
    }
    crate::observation::trusted_parents(&entry.parents).ok()?;
    Some(entry)
}

fn command(d: &Description) -> Command {
    let mut command = crate::platform::command(&d.executable);
    command
        .env_clear()
        .env("HOME", &d.home)
        .env("XDG_CONFIG_HOME", d.home.join(".config"))
        .env("XDG_CACHE_HOME", d.home.join(".cache"))
        .env("XDG_DATA_HOME", d.home.join(".local/share"))
        .env("XDG_STATE_HOME", d.home.join(".local/state"))
        .env(
            "PATH",
            std::env::join_paths(&d.trusted_search_path).expect("validated search path"),
        )
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("NO_COLOR", "1")
        .current_dir(d.working_directory)
        .args(&d.arguments);
    match d.query {
        Query::BrewFormulae => {
            command
                .env_remove("XDG_CONFIG_HOME")
                .env("HOMEBREW_NO_AUTO_UPDATE", "1")
                .env("HOMEBREW_NO_ANALYTICS", "1")
                .env("HOMEBREW_NO_ENV_HINTS", "1");
        }
        Query::NpmGlobals => {}
    }
    command
}

/// Explicitly approved discovery of the native default for a concrete Node/npm
/// pair. The reported path is a suggestion only; no packages are inspected or installed.
pub struct PrefixPreview {
    description: Description,
    programs: NpmBinding,
    identity: super::npm_runtime::Identity,
}
pub struct PrefixApproval(PrefixPreview);
impl PrefixPreview {
    pub fn new(
        node: PathBuf,
        cli: PathBuf,
        home: PathBuf,
        dirs: Vec<PathBuf>,
    ) -> Result<Self, Failure> {
        let programs = NpmBinding {
            runtime_tool: String::new(),
            node: node.clone(),
            npm_cli: cli.clone(),
            prefix: home.clone(),
        };
        let identity =
            super::npm_runtime::Identity::observe(&programs).map_err(|_| Failure::Unavailable)?;
        let mut description =
            Preview::with_binding(Query::NpmGlobals, node, home, dirs, None)?.description;
        let mut args = npm_discovery::prefix_arguments();
        args.insert(0, cli.to_str().ok_or(Failure::InvalidPath)?.to_owned());
        args.extend([
            super::npm_runtime::USER_CONFIG.into(),
            super::npm_runtime::GLOBAL_CONFIG.into(),
            "--force=false".into(),
        ]);
        description.arguments = args;
        description.output_limit_bytes = npm_discovery::PREFIX_LIMIT;
        Ok(Self {
            description,
            programs,
            identity,
        })
    }
    pub fn approve(self) -> PrefixApproval {
        PrefixApproval(self)
    }
}
impl PrefixApproval {
    pub fn discover(self) -> Result<PathBuf, Failure> {
        let p = self.0;
        let current = || {
            super::npm_runtime::Identity::observe(&p.programs).is_ok_and(|now| now == p.identity)
        };
        if !current() {
            return Err(Failure::Unavailable);
        }
        let bytes = run_bounded(
            command(&p.description),
            npm_discovery::PREFIX_LIMIT,
            TIMEOUT,
        )?;
        if !current() {
            return Err(Failure::Unavailable);
        }
        npm_discovery::prefix(&bytes)
    }
}

// Private raw payloads never implement Debug/Serialize or escape on errors. Concurrent,
// nonblocking drains bound combined stdout/stderr even if a descendant holds a pipe.
pub(crate) fn run_bounded(
    command: Command,
    limit: usize,
    timeout: Duration,
) -> Result<Vec<u8>, Failure> {
    let (bytes, success) = run_bounded_status(command, limit, timeout)?;
    if success {
        Ok(bytes)
    } else {
        Err(Failure::QueryFailed)
    }
}

fn run_bounded_status(
    mut command: Command,
    limit: usize,
    timeout: Duration,
) -> Result<(Vec<u8>, bool), Failure> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command.spawn().map_err(|_| Failure::Unavailable)?;
    let result = (|| {
        let mut stdout = child.stdout.take().ok_or(Failure::Pipe)?;
        let mut stderr = child.stderr.take().ok_or(Failure::Pipe)?;
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        for pipe in [&stdout as &dyn std::os::fd::AsFd, &stderr] {
            let flags = fcntl_getfl(pipe).map_err(|_| Failure::Pipe)?;
            fcntl_setfl(pipe, flags | OFlags::NONBLOCK).map_err(|_| Failure::Pipe)?;
        }
        let start = Instant::now();
        let mut bytes = Vec::new();
        let mut total = 0usize;
        let (mut out_done, mut err_done) = (false, false);
        loop {
            if start.elapsed() >= timeout {
                return Err(Failure::Timeout);
            }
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
                            return Err(Failure::OutputLimit);
                        }
                        if keep {
                            bytes.extend_from_slice(&buffer[..count]);
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => return Err(Failure::Pipe),
                }
            }
            if let Some(status) = child.try_wait().map_err(|_| Failure::Wait)?
                && out_done
                && err_done
            {
                return Ok((bytes, status.success()));
            }
            thread::sleep(Duration::from_millis(1));
        }
    })();
    // Kill remaining descendants on success too; an inspection never owns a background job.
    if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.wait();
    result
}

#[cfg(test)]
mod tests;
