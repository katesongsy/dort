//! Application dispatch shared by CLI and TUI. Callers approve writes first.
pub mod compose;
pub mod declaration;
pub mod declared_tools;
#[cfg(test)]
pub(crate) mod declared_tools_tests;
pub mod drift_diff;
pub mod generated_convert;
pub mod generated_delete;
pub mod generated_recovery;
pub mod generated_update;
pub mod history;
pub mod inspection_defaults;
#[cfg(test)]
mod inspection_defaults_tests;
pub mod installation;
pub mod installed_tools;
pub mod presentation;
pub mod reconciliation;
pub mod recovery;

pub mod scripts;
pub mod secrets;
pub mod sync;
pub mod template_files;
pub mod tools;
use dort_core::{
    Manifest, Result, adoption, bootstrap,
    context::HostContext,
    discovery,
    git::Git,
    lifecycle,
    local::LocalConfig,
    model::{FileMode, ManagedFile},
    planner::{self, Plan, Request, Snapshot, UnmanageMode},
    profiles::selected,
    repository_files::{self, RepositoryFileCheck},
    state::WriterLock,
};

use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const STATE_RECOVERY: &str = "Keep the saved files and finish Recovery first. To start fresh, close Dort and move state.db and any state.db-* files aside. Dort creates a new database and rebuilds history from saved operation and script records. Tool install records saved only in the old database stay there.";

#[derive(Serialize)]
pub struct DoctorIssue {
    pub path: PathBuf,
    pub recommendation: &'static str,
}

/// Shared doctor metadata; never includes local variable values.
#[derive(Serialize)]
pub struct DoctorReport {
    pub host: HostContext,
    pub registered_repositories: Option<usize>,
    pub active_repository: Option<String>,
    pub config_issue: Option<DoctorIssue>,
    pub database_issue: Option<DoctorIssue>,
    pub mode: &'static str,
}
pub fn doctor(host: &HostContext) -> DoctorReport {
    let local = LocalConfig::load(host).ok();
    let config_issue = local.is_none().then(|| DoctorIssue {
        path: host.local_config_path(),
        recommendation: if dort_core::local::repair::Preview::prepare(host).is_ok() {
            "Restore a known-good local.toml or review `dort config reset` to save the original and start with default settings."
        } else {
            "Keep local.toml. Check its permissions, use the Dort version that wrote it, or restore a known-good copy."
        },
    });
    let database_issue = dort_core::history::check_database(host)
        .err()
        .map(|_| DoctorIssue {
            path: host.state_dir.join("state.db"),
            recommendation: STATE_RECOVERY,
        });
    DoctorReport {
        host: host.clone(),
        registered_repositories: local.as_ref().map(|local| local.repositories.len()),
        active_repository: local.and_then(|local| local.active_repository),
        config_issue,
        database_issue,
        mode: "read-only foundation",
    }
}

pub fn config_reset_review(review: &dort_core::local::repair::Preview) -> String {
    use presentation::inline;
    format!(
        "Reset repository registrations, profile choices, and machine-local settings. Repository files, managed files, and operation records stay in place.\n\nLocal configuration: {}\nSave the original to: {}\n",
        inline(&review.source().display().to_string()),
        inline(&review.saved().display().to_string()),
    )
}

pub fn observe(
    host: &HostContext,
    local: &LocalConfig,
    explicit: Option<&Path>,
    requested: &[String],
    request: Request,
) -> Result<Snapshot> {
    let root = local.select_repository(explicit)?;
    planner::observe(host, &root, requested, request)
}

pub fn preview_generated(
    host: &HostContext,
    local: &LocalConfig,
    repository: Option<&Path>,
    id: &str,
) -> Result<dort_core::generated::Preview> {
    let root = local.select_repository(repository)?;
    dort_core::generated::Preview::prepare(host, &root, id)
}

pub fn review_generated_deployment(
    host: &HostContext,
    repository: Option<&Path>,
    id: &str,
    profiles: &[String],
) -> Result<dort_core::generated::Deployment> {
    let root = absolute_repository(repository)?;
    dort_core::generated::Deployment::prepare(host, root.as_deref(), id, profiles)
}
pub fn review_generated_update(
    host: &HostContext,
    repository: Option<&Path>,
    id: &str,
    profiles: &[String],
    action: dort_core::generated::UpdateAction,
) -> Result<dort_core::generated::Update> {
    let root = absolute_repository(repository)?;
    dort_core::generated::Update::prepare_action(host, root.as_deref(), id, profiles, action)
}
pub fn review_generated_conversion(
    host: &HostContext,
    repository: Option<&Path>,
    id: &str,
    profiles: &[String],
) -> Result<dort_core::generated::Convert> {
    let root = absolute_repository(repository)?;
    dort_core::generated::Convert::prepare(host, root.as_deref(), id, profiles)
}
fn absolute_repository(repository: Option<&Path>) -> Result<Option<PathBuf>> {
    repository
        .map(|path| {
            std::path::absolute(path).map_err(|source| dort_core::Error::Io {
                operation: "resolve repository path",
                path: path.to_owned(),
                source,
            })
        })
        .transpose()
}
pub struct ProfileChoices {
    pub known: BTreeSet<String>,
    pub defaults: Vec<String>,
    pub platform: Vec<String>,
    pub local: Vec<String>,
    pub mandatory: BTreeSet<String>,
}

#[derive(Serialize)]
pub struct CheckReport {
    pub manifest: PathBuf,
    pub schema: u32,
    pub active_profiles: BTreeSet<String>,
    pub selected_tools: usize,
    pub selected_files: usize,
    pub tool_dependency_order: Vec<String>,
    pub unsupported_capabilities: Vec<String>,
    pub filesystem_and_tools_inspected: bool,
    /// Set by manifest checks. Profile choices skip the scan.
    pub repository_files: Option<RepositoryFileCheck>,
    #[serde(skip)]
    pub choices: ProfileChoices,
}

/// Preserve CLI structural-check semantics, including its ordinary manifest read.
/// This is not file observation and deliberately does not inspect source contents.
pub const TOOL_CHECK_LIMIT: &str =
    "tool inventory and installation in structural checks (use Tools)";

pub fn check_manifest(
    host: &HostContext,
    local: &LocalConfig,
    path: PathBuf,
    requested: &[String],
) -> Result<CheckReport> {
    manifest_report(host, local, path, requested, true)
}

pub fn profile_picker(
    host: &HostContext,
    local: &LocalConfig,
    path: PathBuf,
    requested: &[String],
) -> Result<CheckReport> {
    manifest_report(host, local, path, requested, false)
}

fn manifest_report(
    host: &HostContext,
    local: &LocalConfig,
    path: PathBuf,
    requested: &[String],
    validate_selection: bool,
) -> Result<CheckReport> {
    let text = std::fs::read_to_string(&path).map_err(|source| dort_core::Error::Io {
        operation: "read manifest",
        path: path.clone(),
        source,
    })?;
    tracing::debug!("validating environment manifest");
    let manifest = Manifest::parse(&text)?;
    let root = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .map_err(|source| dort_core::Error::Io {
            operation: "resolve manifest directory",
            path: path.clone(),
            source,
        })?;
    let registered =
        (path.file_name().is_some_and(|name| name == "dort.toml")).then_some(root.as_path());
    let resolve = |profiles: &[String]| {
        local
            .profile_rows(&manifest.profiles, host.platform, registered, profiles)
            .map(|rows| dort_core::profiles::active(&rows))
    };
    let active = resolve(requested)?;
    let tool_dependency_order = if validate_selection {
        manifest.validate_selection(host, &active, registered)?
    } else {
        vec![]
    };
    let tools: Vec<_> = manifest
        .tools
        .iter()
        .filter(|t| selected(&t.profiles, &active))
        .collect();
    let files: Vec<_> = manifest
        .files
        .iter()
        .filter(|f| selected(&f.profiles, &active))
        .collect();
    let mut unsupported = vec![];
    if !tools.is_empty() {
        unsupported.push(TOOL_CHECK_LIMIT.into());
    }
    for file in &files {
        if file.mode == FileMode::Template {
            unsupported.push(format!(
                "{}: generated file. Preview and deploy it in Files / Generated",
                file.id
            ));
        } else if file.mode != FileMode::Link {
            unsupported.push(format!("{}: {:?} deployment", file.id, file.mode));
        }
        if !file.requires.is_empty() {
            unsupported.push(format!(
                "{}: review the environment to check file prerequisites",
                file.id
            ));
        }
    }
    for secret in &manifest.secrets {
        unsupported.push(format!("{}: open Files / Secrets to deploy", secret.id));
    }
    let choices = ProfileChoices {
        known: manifest.profiles.known(),
        defaults: manifest.profiles.default.clone(),
        platform: manifest
            .profiles
            .platform
            .get(&host.platform)
            .cloned()
            .unwrap_or_default(),
        local: local.active_profiles.clone(),
        mandatory: if requested.is_empty() {
            active.clone()
        } else {
            resolve(&[])?
        },
    };
    Ok(CheckReport {
        manifest: path,
        schema: manifest.schema,
        selected_tools: tools.len(),
        selected_files: files.len(),
        tool_dependency_order,
        active_profiles: active,
        unsupported_capabilities: unsupported,
        filesystem_and_tools_inspected: false,
        repository_files: validate_selection.then(|| {
            let git = crate::environment::resolve_git().and_then(Git::new).ok();
            repository_files::check_with_git(&root, &manifest, git.as_ref())
        }),
        choices,
    })
}

pub fn expand_home(path: &Path, home: &Path) -> PathBuf {
    path.strip_prefix("~")
        .map_or_else(|_| path.to_owned(), |relative| home.join(relative))
}

pub fn resolve_root(path: &Path, launch_directory: &Path, home: &Path) -> PathBuf {
    launch_directory.join(expand_home(path, home))
}

pub fn batch_plan(
    host: &HostContext,
    local: &LocalConfig,
    repository: Option<&Path>,
    requested: &[String],
    request: dort_core::batch::Request,
) -> Result<dort_core::batch::Plan> {
    let root = local.select_repository(repository)?;
    Ok(dort_core::batch::plan(dort_core::batch::observe(
        host, &root, requested, request,
    )?))
}

pub fn adopt_request(target: &Path, id: &str, source: &Path) -> Request {
    Request::Adopt {
        mapping: ManagedFile {
            id: id.into(),
            source: Some(source.into()),
            template: None,
            target: target.into(),
            mode: FileMode::Link,
            profiles: vec!["base".into()],
            requires: vec![],
            overrides: Default::default(),
            inputs: Default::default(),
            syntax: None,
            host_inputs: None,
            local_inputs: None,
            permissions: None,
        },
    }
}

pub struct Discovery {
    /// Explicit discovery root for HOME-relative presentation defaults, never environment lookup.
    pub home: PathBuf,
    pub repository: Option<PathBuf>,
    pub report: discovery::Discovery,
}

/// Missing selection is allowed; invalid selected scope must never become unscoped.
pub fn discover(
    host: &HostContext,
    local: &LocalConfig,
    explicit: Option<&Path>,
) -> Result<Discovery> {
    let repository = if explicit.is_some() || local.active_repository.is_some() {
        let root = local.select_repository(explicit)?;
        if dort_core::observation::inspect(&root, false)?.kind
            != dort_core::observation::Kind::Directory
        {
            return Err(dort_core::Error::Invalid(
                "selected discovery repository must be an existing no-follow directory".into(),
            ));
        }
        dort_core::observation::validate_output_path(&root)?;
        Some(root)
    } else {
        None
    };
    let report = discovery::discover(host, repository.as_deref())?;
    Ok(Discovery {
        home: host.home.clone(),
        repository,
        report,
    })
}

/// Own the actual preview and its executable binding, never a serialized report.
pub struct BootstrapPreview {
    pub report: bootstrap::Preview,
    git: PathBuf,
}
impl BootstrapPreview {
    pub fn prepare(host: &HostContext, root: &Path, git: &Path) -> Result<Self> {
        Ok(Self {
            report: bootstrap::preview(host, root, git)?,
            git: git.to_owned(),
        })
    }
    pub fn approve(self) -> Result<BootstrapApproval> {
        Ok(BootstrapApproval {
            approval: bootstrap::Approval::from_preview(self.report)?,
            git: self.git,
        })
    }
}
pub struct BootstrapApproval {
    approval: bootstrap::Approval,
    git: PathBuf,
}
impl BootstrapApproval {
    pub fn execute(
        self,
        host: &HostContext,
        observer: impl FnMut(&adoption::Event) -> Result<()>,
    ) -> Result<String> {
        let lock = WriterLock::acquire(host)?;
        bootstrap::execute(host, &lock, self.approval, &self.git, observer)
    }
}

pub enum FileApproval {
    Adopt(adoption::Approval),
    Lifecycle(lifecycle::Approval),
    Unmanage(dort_core::batch::Approval),
}
impl FileApproval {
    pub fn from_plain_text_plan(plan: Plan) -> Result<Self> {
        Ok(Self::Adopt(adoption::Approval::from_plain_text_plan(plan)?))
    }

    pub fn from_sensitive_name_plan(plan: Plan, ids: &[String]) -> Result<Self> {
        lifecycle::Approval::from_sensitive_name_plan(plan, ids).map(Self::Lifecycle)
    }

    pub fn from_plan(plan: Plan, removal_ack: Option<&str>) -> Result<Self> {
        use dort_core::batch;
        let (id, action) = match &plan.inputs.request {
            Request::Adopt { .. } => return Ok(Self::Adopt(adoption::Approval::from_plan(plan)?)),
            Request::Apply => return Ok(Self::Lifecycle(lifecycle::Approval::from_plan(plan)?)),
            Request::Unmanage {
                id,
                mode: UnmanageMode::Keep,
                ..
            } => (id.clone(), batch::Action::Keep),
            Request::Unmanage { id, .. } => (id.clone(), batch::Action::Remove),
        };
        let combined = batch::plan(batch::Snapshot {
            action,
            items: vec![plan.inputs.clone()],
            blockers: vec![],
        });
        let same = matches!(
            (serde_json::to_value(&combined.items), serde_json::to_value([&plan])),
            (Ok(a), Ok(b)) if a == b
        );
        if !same {
            return Err(dort_core::Error::Invalid(
                "approval requires an unmodified file plan".into(),
            ));
        }
        Ok(Self::Unmanage(match action {
            batch::Action::Remove if removal_ack == Some(id.as_str()) => {
                batch::Approval::from_removal_plan(
                    combined,
                    batch::RemovalAcknowledgements::confirm(vec![id]),
                )?
            }
            batch::Action::Remove => {
                return Err(dort_core::Error::Invalid(
                    "file deletion requires its exact file ID".into(),
                ));
            }
            _ => batch::Approval::from_plan(combined)?,
        }))
    }
    pub fn execute(
        self,
        host: &HostContext,
        observer: impl FnMut(&adoption::Event) -> Result<()>,
    ) -> Result<Option<String>> {
        Ok(self
            .execute_with_metadata(host, observer)?
            .map(|write| write.transaction_id))
    }

    pub fn execute_with_metadata(
        self,
        host: &HostContext,
        observer: impl FnMut(&adoption::Event) -> Result<()>,
    ) -> Result<Option<dort_core::journal::FileWrite>> {
        let lock = WriterLock::acquire(host)?;
        match self {
            Self::Adopt(approval) => {
                adoption::execute_with_metadata(host, &lock, approval, observer).map(Some)
            }
            Self::Lifecycle(approval) => {
                lifecycle::execute_with_metadata(host, &lock, approval, observer)
            }
            Self::Unmanage(approval) => {
                dort_core::batch::execute_with_metadata(host, &lock, approval, observer)
            }
        }
    }
}
