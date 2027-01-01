//! Declaration-driven checks and installs shared by the CLI and TUI.
use super::{inspection_defaults, installation, reconciliation, tools};
use dort_core::{
    Error, Result,
    context::HostContext,
    model::Provider,
    observation::{self, Entry, Fingerprint},
    state::WriterLock,
    tools::{VersionMatch, inspection::Query, install, planning::PackageFinding},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MAX_INSTALLS: usize = 32;

pub(crate) fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Brew => "Homebrew",
        Provider::Npm => "npm",
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    fingerprint: Option<Fingerprint>,
    hash: Option<String>,
    configuration: Option<Fingerprint>,
}
impl Source {
    pub fn capture(host: &HostContext, entry: &Entry) -> Result<Self> {
        let config = observation::inspect(&host.local_config_path(), false)?;
        Ok(Self::from_entries(entry, &config))
    }

    pub fn from_entries(manifest: &Entry, config: &Entry) -> Self {
        Self {
            fingerprint: manifest.fingerprint.clone(),
            hash: manifest.sha256.clone(),
            configuration: config.fingerprint.clone(),
        }
    }

    pub fn same_manifest(&self, other: &Self) -> bool {
        self.fingerprint == other.fingerprint && self.hash == other.hash
    }
}
#[derive(Clone)]
pub struct Input {
    pub manifest: PathBuf,
    pub profiles: Vec<String>,
    pub detection: inspection_defaults::Inputs,
}
#[derive(Serialize)]
pub struct Issue {
    pub tool: String,
    pub reason: String,
    pub next_step: String,
}
struct CheckScope {
    id: String,
    tools: Vec<String>,
    preview: tools::Preview,
    saved: Option<(
        dort_core::local::ToolSettings,
        inspection_defaults::SavedPaths,
    )>,
    select_on_success: Option<dort_core::local::ToolSettings>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckMode {
    Declared,
    Environment,
    Standalone,
}
pub struct CheckPreview {
    mode: CheckMode,
    prepared: reconciliation::Prepared,
    source: Source,
    scopes: Vec<CheckScope>,
    bindings: BTreeMap<String, String>,
    issues: Vec<Issue>,
    notes: Vec<String>,
}
pub struct CheckApproval(CheckPreview);
#[derive(Serialize)]
pub struct ScopeReview<'a> {
    pub id: &'a str,
    pub tools: &'a [String],
    pub query: tools::Review<'a>,
}
#[derive(Serialize)]
pub struct CheckReview<'a> {
    pub scope: &'a reconciliation::Scope,
    pub bindings: &'a BTreeMap<String, String>,
    pub inspections: Vec<ScopeReview<'a>>,
    pub needs_setup: &'a [Issue],
    pub notes: &'a [String],
    pub warning: &'static str,
}
#[derive(Serialize)]
pub struct Checked {
    pub reconciliation: reconciliation::Report,
    pub snapshots: Vec<reconciliation::Snapshot>,
    pub needs_setup: Vec<Issue>,
    pub notes: Vec<String>,
    #[serde(skip)]
    pub source: Source,
    #[serde(skip)]
    pub environment: Option<Arc<dort_core::environment::Check>>,
    #[serde(skip)]
    mode: CheckMode,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Installed,
    Missing,
    VersionDiffers,
    CouldNotCheck,
    NeedsAttention,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Installed => "Installed",
            Self::Missing => "Missing",
            Self::VersionDiffers => "Version differs",
            Self::CouldNotCheck => "Couldn't check",
            Self::NeedsAttention => "Needs attention",
        }
    }
}
pub fn status(row: &dort_core::tools::planning::Row) -> Status {
    match &row.package {
        PackageFinding::Absent => Status::Missing,
        PackageFinding::Present { versions } => {
            if versions
                .iter()
                .any(|v| v.policy_match == VersionMatch::Satisfied)
            {
                Status::Installed
            } else if !versions.is_empty()
                && versions
                    .iter()
                    .all(|v| v.policy_match == VersionMatch::Mismatch)
            {
                Status::VersionDiffers
            } else {
                Status::CouldNotCheck
            }
        }
        PackageFinding::NotObserved
        | PackageFinding::Unavailable { .. }
        | PackageFinding::ScopeMismatch { .. } => Status::CouldNotCheck,
        _ => Status::NeedsAttention,
    }
}
fn query(provider: Provider) -> Query {
    match provider {
        Provider::Brew => Query::BrewFormulae,
        Provider::Npm => Query::NpmGlobals,
    }
}
fn scope_id(query: Query) -> &'static str {
    match query {
        Query::BrewFormulae => "check-brew",
        Query::NpmGlobals => "check-npm",
    }
}
fn invalid(message: &'static str) -> Error {
    Error::Invalid(message.into())
}
/// Resolve captured PATH entries without running programs. Existing unresolved paths
/// remain in scope so failed observations cannot become a healthy absence.
fn directories(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for path in paths
        .iter()
        .filter(|p| p.is_absolute() && p.to_str().is_some())
    {
        let physical = match path.canonicalize() {
            Ok(physical) => physical,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => path.clone(),
        };
        if !dirs.contains(&physical) {
            dirs.push(physical);
        }
    }
    if dirs.is_empty() {
        return Err(invalid(
            "No existing folders in PATH. Set PATH before opening Dort.",
        ));
    }
    if dirs.len() > dort_core::tools::MAX_TOOL_SEARCH_DIRS {
        return Err(invalid(
            "PATH has too many distinct folders. Use at most 32 and reopen Dort.",
        ));
    }
    Ok(dirs)
}
impl Input {
    /// Process-free preparation; approvals expose every automatically selected scope.
    pub fn prepare(&self, host: &HostContext) -> Result<CheckPreview> {
        self.prepare_check(host, CheckMode::Declared, true)
    }

    pub fn prepare_for_tools(&self, host: &HostContext, standalone: bool) -> Result<CheckPreview> {
        let mode = if standalone {
            CheckMode::Standalone
        } else {
            CheckMode::Declared
        };
        self.prepare_check(host, mode, true)
    }

    fn prepare_check(
        &self,
        host: &HostContext,
        mode: CheckMode,
        use_local_settings: bool,
    ) -> Result<CheckPreview> {
        self.detection.validate_npm_overrides()?;
        let (manifest, entry) = observation::read_manifest(&self.manifest)?;
        let mut notes = manifest.tools.iter().filter_map(|t| t.install.runtime_tool.as_ref().map(|id|
            format!("{}: legacy runtime tool {} is ignored. Add an explicit required tool to preserve ordering.", t.id, id)
        )).collect::<Vec<_>>();
        let source = Source::capture(host, &entry)?;
        let local = use_local_settings
            .then(|| dort_core::local::LocalConfig::load(host))
            .transpose()?;
        let saved_settings = local
            .as_ref()
            .map_or(&[][..], |local| local.tool_settings(&self.manifest));
        let setting_for = |query, id: &str| {
            saved_settings
                .iter()
                .find(|s| s.scope.query == query && s.scope.id == id)
        };
        let dirs = directories(&self.detection.search_dirs)?;
        let prepared = reconciliation::Request {
            manifest: self.manifest.clone(),
            tool_search_dirs: dirs.clone(),
            profiles: self.profiles.clone(),
        }
        .prepare(host)?;
        let mut inputs = self.detection.clone();
        inputs.search_dirs = dirs;
        inputs.overrides.clear();
        if let Some(saved) = inspection_defaults::npm_setting(saved_settings) {
            inputs
                .overrides
                .push(inspection_defaults::saved_request(&self.manifest, saved));
        } else if let Some(explicit) = self
            .detection
            .overrides
            .iter()
            .find(|r| r.query == Query::NpmGlobals)
        {
            inputs.overrides.push(explicit.clone());
        }
        let defaults = inputs.detect(host, Some(self.manifest.clone()));
        let mut scopes = Vec::new();
        let mut bindings = BTreeMap::new();
        let mut issues = Vec::new();
        for mut choice in defaults.choices {
            let Some(base) = choice.request.take() else {
                continue;
            };
            let selected: Vec<_> = prepared
                .tools
                .iter()
                .filter(|t| t.provider.is_some_and(|p| query(p) == base.query))
                .collect();
            if selected.is_empty() {
                continue;
            }
            let mut groups: BTreeMap<Option<String>, Vec<_>> = BTreeMap::new();
            for tool in selected {
                let id = if base.query == Query::NpmGlobals {
                    Some(dort_core::local::NPM_SETTINGS_ID.to_owned())
                } else if inspection_defaults::brew_setting(saved_settings).is_some() {
                    Some(dort_core::local::BREW_SETTINGS_ID.to_owned())
                } else {
                    // Legacy per-tool choices remain in effect until the user saves
                    // a repository-wide Homebrew setting.
                    setting_for(base.query, &tool.id).map(|_| tool.id.clone())
                };
                groups.entry(id).or_default().push(tool);
            }
            let multiple = groups.len() > 1;
            for (index, (key, tools)) in groups.into_iter().enumerate() {
                let override_request = self
                    .detection
                    .overrides
                    .iter()
                    .find(|r| r.query == base.query);
                let saved = key.as_deref().and_then(|id| setting_for(base.query, id));
                // Explicit command-scoped settings are reviewed but not persisted.
                let saved = if override_request.is_some() {
                    None
                } else {
                    saved
                };
                let legacy = if base.query == Query::NpmGlobals
                    && saved.is_none()
                    && override_request.is_none()
                {
                    inspection_defaults::legacy_npm_settings(saved_settings)
                } else {
                    vec![]
                };
                let ambiguous = legacy.len() > 1;
                let legacy_choice = (legacy.len() == 1).then(|| legacy[0]);
                let bound = saved
                    .or(legacy_choice)
                    .and_then(|s| inspection_defaults::bind_saved(host, &self.manifest, s).ok());
                let mut request = override_request.cloned().unwrap_or_else(|| base.clone());
                if request.query == Query::NpmGlobals {
                    request.runtime_tool = None;
                    request.manifest = Some(self.manifest.clone());
                }
                if let Some(bound) = &bound {
                    request = bound.request.clone();
                }
                let preview = if ambiguous
                    || (saved.is_some() || legacy_choice.is_some()) && bound.is_none()
                {
                    None
                } else {
                    request.clone().prepare(host).ok()
                };
                let select_on_success = if preview.is_some()
                    && request.query == Query::NpmGlobals
                    && saved.is_none()
                    && override_request.is_none()
                    && mode != CheckMode::Standalone
                    && local.as_ref().is_some_and(|l| {
                        l.repositories
                            .values()
                            .any(|r| r.root.join("dort.toml") == self.manifest)
                    }) {
                    inspection_defaults::selection(&request).ok()
                } else {
                    None
                };
                let id = if multiple {
                    format!("{}-{}", scope_id(base.query), index + 1)
                } else {
                    scope_id(base.query).to_owned()
                };
                if let Some(preview) = preview {
                    if let Some(binding) = &preview.review().provider.npm_binding {
                        let shell_node =
                            self.detection.search_dirs.iter().take(128).find_map(|dir| {
                                dir.join("node").canonicalize().ok().filter(|p| p.is_file())
                            });
                        if shell_node.as_ref() != Some(&binding.node) {
                            notes.push("The selected Node differs from Node on your PATH. Installed commands may use a different Node version.".into());
                        }
                    }
                    let mut ids = Vec::new();
                    for tool in tools {
                        bindings.insert(tool.id.clone(), id.clone());
                        ids.push(tool.id.clone());
                    }
                    scopes.push(CheckScope {
                        id,
                        tools: ids,
                        preview,
                        saved: saved.or(legacy_choice).cloned().zip(bound),
                        select_on_success,
                    });
                } else {
                    for tool in tools {
                        issues.push(Issue {
                            tool: tool.id.clone(),
                            reason: if ambiguous {
                                "The saved npm settings use different Node or npm paths.".into()
                            } else if saved.is_some() || override_request.is_some() {
                                "Saved package-manager paths are unavailable or invalid.".into()
                            } else {
                                choice.reason.into()
                            },
                            next_step: "Open Tools / Settings, then check installed again.".into(),
                        });
                    }
                }
            }
        }
        if scopes.len() > reconciliation::MAX_SNAPSHOTS {
            return Err(invalid(
                "There are too many package-manager setups to check at once. Select fewer profiles, then check again.",
            ));
        }
        let (_, after) = observation::read_manifest(&self.manifest)?;
        if source != Source::capture(host, &after)? {
            return Err(invalid(
                "The manifest or local settings changed while Dort prepared the check. Review the check again.",
            ));
        }
        Ok(CheckPreview {
            mode,
            prepared,
            source,
            scopes,
            bindings,
            issues,
            notes,
        })
    }
}
impl CheckPreview {
    pub fn is_environment_check(&self) -> bool {
        self.mode == CheckMode::Environment
    }
    pub fn for_environment(mut self) -> Self {
        self.mode = CheckMode::Environment;
        self
    }

    pub fn review(&self) -> CheckReview<'_> {
        CheckReview {
            scope: &self.prepared.scope,
            bindings: &self.bindings,
            inspections: self
                .scopes
                .iter()
                .map(|s| ScopeReview {
                    id: &s.id,
                    tools: &s.tools,
                    query: s.preview.review(),
                })
                .collect(),
            needs_setup: &self.issues,
            notes: &self.notes,
            warning: if self.scopes.iter().any(|s| s.select_on_success.is_some()) {
                "Checks run the displayed managers and may change caches. The first successful npm check saves the displayed Node and install location on this host."
            } else if self.is_environment_check() {
                "Checks run the displayed managers and may change their caches. Dort keeps results only for this session."
            } else {
                "Checks can run package-manager configuration and plugins, and change caches. No packages are installed."
            },
        }
    }
    pub fn approve(self) -> CheckApproval {
        CheckApproval(self)
    }
}
impl CheckApproval {
    pub fn review(&self) -> CheckReview<'_> {
        self.0.review()
    }
    pub fn check(self, host: &HostContext) -> Result<Checked> {
        self.check_with_progress(host, |_, _, _| {})
    }
    pub fn check_with_progress(
        self,
        host: &HostContext,
        mut progress: impl FnMut(&str, usize, usize),
    ) -> Result<Checked> {
        let mut p = self.0;
        let (_, entry) = observation::read_manifest(&p.prepared.scope.manifest)?;
        if p.source != Source::capture(host, &entry)? {
            return Err(invalid(
                "Declaration or profiles changed. Review the check again.",
            ));
        }
        for scope in &p.scopes {
            if let Some((saved, bound)) = &scope.saved
                && !inspection_defaults::bind_saved(host, &p.prepared.scope.manifest, saved)
                    .is_ok_and(|current| bound.still_matches(&current))
            {
                return Err(invalid(
                    "Saved package-manager paths changed. Review the check again.",
                ));
            }
        }
        let selected = p.scopes.iter().find_map(|s| {
            s.select_on_success
                .clone()
                .map(|settings| (s.id.clone(), settings))
        });
        let total = p.scopes.len();
        let snapshots: Vec<_> = p
            .scopes
            .into_iter()
            .enumerate()
            .map(|(index, s)| {
                let label = format!(
                    "Checking {}",
                    provider_label(s.preview.review().provider.query.provider())
                );
                progress(&label, index + 1, total);
                reconciliation::Snapshot {
                    id: s.id,
                    report: Arc::new(s.preview.approve().inspect()),
                }
            })
            .collect();
        if reconciliation::snapshot_records(&snapshots) > reconciliation::MAX_SNAPSHOT_RECORDS {
            return Err(invalid(
                "Check results are too large. Use a smaller profile.",
            ));
        }
        if let Some((id, settings)) = selected
            && snapshots.iter().any(|s| s.id == id && s.report.available())
        {
            let lock = WriterLock::acquire(host)?;
            let manifest = &p.prepared.scope.manifest;
            let (_, entry) = observation::read_manifest(manifest)?;
            if p.source != Source::capture(host, &entry)? {
                return Err(invalid("Settings changed during check. Review again."));
            }
            inspection_defaults::bind_saved(host, manifest, &settings)?;
            dort_core::local::LocalConfig::save_tool_settings(
                host,
                &lock,
                manifest.clone(),
                settings,
            )?;
            p.source = Source::capture(host, &entry)?;
        }
        let reconciliation = p.prepared.reconcile(&snapshots, p.bindings)?;
        let (_, entry) = observation::read_manifest(&reconciliation.scope.manifest)?;
        if p.source != Source::capture(host, &entry)? {
            return Err(invalid("Declaration or profiles changed. Check again."));
        }
        let environment = if p.mode == CheckMode::Environment {
            let scope = &reconciliation.scope;
            let root = scope
                .manifest
                .parent()
                .ok_or_else(|| invalid("Choose a registered repository."))?;
            let reports = snapshots.iter().map(|snapshot| {
                let observed = &snapshot.report.provider;
                (
                    reconciliation
                        .bindings
                        .iter()
                        .filter(|(_, id)| **id == snapshot.id)
                        .map(|(tool, _)| tool.clone())
                        .collect(),
                    dort_core::tools::inspection::Report {
                        description: observed.description.clone(),
                        observation: observed.observation.clone(),
                    },
                )
            });
            Some(Arc::new(dort_core::environment::observe_check(
                host,
                root,
                &scope.temporary_profiles,
                scope.tool_search_dirs.clone(),
                reports,
                || {
                    let (_, entry) = observation::read_manifest(&scope.manifest)?;
                    if p.source != Source::capture(host, &entry)? {
                        return Err(invalid("Declaration or profiles changed. Check again."));
                    }
                    Ok(())
                },
            )?))
        } else {
            None
        };
        Ok(Checked {
            environment,
            reconciliation,
            snapshots,
            needs_setup: p.issues,
            notes: p.notes,
            source: p.source,
            mode: p.mode,
        })
    }
}
impl Checked {
    pub fn standalone(&self) -> bool {
        self.mode == CheckMode::Standalone
    }

    pub fn available(&self) -> bool {
        self.needs_setup.is_empty() && self.snapshots.iter().all(|s| s.report.available())
    }
    pub fn missing(&self) -> usize {
        self.reconciliation
            .plan
            .rows
            .iter()
            .filter(|r| matches!(r.package, PackageFinding::Absent))
            .count()
    }
    pub fn installable(&self) -> usize {
        self.reconciliation
            .plan
            .rows
            .iter()
            .filter(|r| installation::eligible(r))
            .count()
    }
    pub fn prepare_missing(&self, host: &HostContext) -> Result<InstallPreview> {
        self.prepare_missing_with_progress(host, |_, _, _| {})
    }
    pub fn prepare_missing_with_progress(
        &self,
        host: &HostContext,
        mut progress: impl FnMut(&str, usize, usize),
    ) -> Result<InstallPreview> {
        if self.standalone() {
            return Err(invalid(
                "Standalone checks cannot be used to install tools.",
            ));
        }
        let (_, entry) = observation::read_manifest(&self.reconciliation.scope.manifest)?;
        if self.source != Source::capture(host, &entry)? {
            return Err(invalid(
                "The tools in the manifest changed since the last check. Choose Check installed before reviewing installs again.",
            ));
        }
        let total = self
            .reconciliation
            .plan
            .rows
            .iter()
            .filter(|row| {
                matches!(row.package, PackageFinding::Absent) && installation::eligible(row)
            })
            .count();
        let mut position = 0;
        let mut items = Vec::new();
        let mut deferred = Vec::new();
        for row in &self.reconciliation.plan.rows {
            if !matches!(row.package, PackageFinding::Absent) {
                continue;
            }
            if !installation::eligible(row) {
                deferred.extend(install_issues(row));
                continue;
            }
            position += 1;
            progress(
                &format!("Preparing install for {}", row.id),
                position,
                total,
            );
            match installation::Request::selected(&self.reconciliation, &row.id, &self.snapshots)
                .and_then(|r| r.prepare(host))
            {
                Ok(preview) => items.push(InstallItem {
                    tool: row.id.clone(),
                    preview,
                }),
                Err(error) => deferred.push(Issue {
                    tool: row.id.clone(),
                    reason: error.to_string(),
                    next_step: "Fix the path shown above, or choose another in Tools / Settings, then check installed again.".into(),
                }),
            }
        }
        if items.len() > MAX_INSTALLS {
            return Err(invalid(
                "At most 32 tools can share an install review; select a smaller profile.",
            ));
        }
        Ok(InstallPreview {
            items,
            deferred,
            source: self.source.clone(),
            manifest: self.reconciliation.scope.manifest.clone(),
        })
    }
}
/// Typed missing-package exclusions, shared by review and per-tool details.
pub fn install_issues(row: &dort_core::tools::planning::Row) -> Vec<Issue> {
    use dort_core::tools::{VersionPolicy, planning::Blocker};
    let mut issues = Vec::new();
    let mut add = |reason: String, next: &str| {
        issues.push(Issue {
            tool: row.id.clone(),
            reason,
            next_step: next.into(),
        })
    };
    if let Some(d) = &row.declaration {
        if d.provider == Provider::Npm && !matches!(d.policy, VersionPolicy::Exact { .. }) {
            let policy = match &d.policy {
                VersionPolicy::ProviderDefault {} => "default",
                VersionPolicy::Latest {} => "latest",
                VersionPolicy::Exact { .. } => unreachable!(),
            };
            add(
                format!(
                    "The version is set to {policy}. Dort needs an exact version to install this {} package.",
                    provider_label(d.provider)
                ),
                "Set an exact version in Tools / Declared, then choose Check installed.",
            );
        } else if d.provider == Provider::Brew
            && !matches!(
                d.policy,
                VersionPolicy::ProviderDefault {} | VersionPolicy::Latest {}
            )
        {
            add(
                "This tool specifies an exact version. Dort can only install the current Homebrew formula."
                    .into(),
                "Set the version to default or latest in Tools / Declared, or install the exact version separately. Then choose Check installed.",
            );
        } else if d.provider == Provider::Brew && !install::brew::formula(&d.package) {
            add(
                "The package is not a supported Homebrew core formula.".into(),
                "Edit the package to a supported Homebrew core formula, then check again.",
            );
        }
    }
    for blocker in &row.blockers {
        let (why, next) = match blocker {
            Blocker::ProviderNotObserved => (
                "The package manager has not been checked.".into(),
                "Open Tool settings, then check installed again.",
            ),
            Blocker::ProviderUnavailable => (
                "The package manager check failed.".into(),
                "Open tool details, fix Tool settings and check again.",
            ),
            Blocker::ProviderScopeMismatch => (
                "The last check used different package-manager settings than this tool requires."
                    .into(),
                "Review Tool settings, then check again.",
            ),
            Blocker::AmbiguousPackageIdentity => (
                "The package manager reported more than one match.".into(),
                "Review the package and Tool settings, then check again.",
            ),
            Blocker::InvalidProviderMetadata => (
                "The package manager returned invalid data.".into(),
                "Fix Tool settings and check again.",
            ),
            Blocker::VersionMismatch => (
                "The installed version does not match the version set for this tool.".into(),
                "Edit the tool in Tools / Declared or install the required version separately. Dort does not upgrade automatically.",
            ),
            Blocker::VersionUnverifiable => (
                "Dort could not verify the installed version.".into(),
                "Review the declaration and Tool settings, then check again.",
            ),
            Blocker::DependencyInactive { tool } => (
                format!("Required tool {tool} is not selected by the active profiles."),
                "Enable the required profile or edit the dependency, then check again.",
            ),
            Blocker::DependencyBlocked { tool } => (
                format!("Required tool {tool} needs attention."),
                "Open that tool for the reason and next step, then choose Check installed again.",
            ),
            Blocker::DependencyNeedsReview { tool } => (
                format!("Required tool {tool} needs its own installation review."),
                "Install the required tool first, then check installed again.",
            ),
        };
        add(why, next);
    }
    if issues.is_empty() {
        issues.push(Issue {
            tool: row.id.clone(),
            reason: "This package cannot be installed here.".into(),
            next_step: "Review the declaration and Tool settings, then check again.".into(),
        });
    }
    issues
}
struct InstallItem {
    tool: String,
    preview: install::Preview,
}
pub struct InstallPreview {
    items: Vec<InstallItem>,
    pub deferred: Vec<Issue>,
    source: Source,
    manifest: PathBuf,
}
pub struct InstallApproval {
    items: Vec<(String, install::Approval)>,
    source: Source,
    manifest: PathBuf,
    profiles: BTreeSet<String>,
}
#[derive(Serialize)]
pub struct InstallReview<'a> {
    pub installations: Vec<(&'a str, install::Review<'a>)>,
    pub deferred: &'a [Issue],
    pub warning: &'static str,
}
impl InstallPreview {
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn review(&self) -> InstallReview<'_> {
        InstallReview {
            installations: self
                .items
                .iter()
                .map(|i| (i.tool.as_str(), i.preview.review()))
                .collect(),
            deferred: &self.deferred,
            warning: if self.is_empty() {
                "No missing packages are ready to install. If issues are listed, address them and choose Check installed again."
            } else {
                "Installation can run package-manager and dependency code. Dort installs one tool at a time, stops on failure, and does not undo changes."
            },
        }
    }
    pub fn approve(self) -> Result<InstallApproval> {
        if self.items.is_empty() {
            return Err(invalid(
                "No missing packages are ready to install. Review any issues in Tools / Declared, then choose Check installed again.",
            ));
        }
        let scope = self.items[0].preview.review();
        let manifest = self.manifest;
        let profiles = scope.scope.profiles.clone();
        Ok(InstallApproval {
            items: self
                .items
                .into_iter()
                .map(|i| (i.tool, i.preview.approve()))
                .collect(),
            manifest,
            profiles,
            source: self.source,
        })
    }
}
#[derive(Serialize)]
pub struct InstallResult {
    pub tool: String,
    pub report: Option<install::Report>,
    pub error: Option<String>,
    #[serde(skip)]
    pub process_executed: bool,
}
#[derive(Serialize)]
pub struct Installed {
    pub results: Vec<InstallResult>,
    pub not_started: Vec<String>,
}
impl Installed {
    pub fn succeeded(&self) -> bool {
        self.not_started.is_empty()
            && self.results.iter().all(|r| {
                r.error.is_none() && r.report.as_ref().is_some_and(installation::succeeded)
            })
    }
    pub fn possible_partial_effects(&self) -> bool {
        self.results.iter().any(|r| {
            r.process_executed
                && (r.error.is_some()
                    || r.report
                        .as_ref()
                        .is_some_and(|report| !installation::succeeded(report)))
        })
    }
}
impl InstallApproval {
    pub fn scope(&self) -> (&Path, &BTreeSet<String>) {
        (&self.manifest, &self.profiles)
    }
    pub fn tools(&self) -> Vec<&str> {
        self.items.iter().map(|(id, _)| id.as_str()).collect()
    }
    pub fn execute(
        self,
        host: &HostContext,
        lock: &WriterLock,
        mut progress: impl FnMut(&str, install::Event),
    ) -> Installed {
        let source_check = observation::read_manifest(&self.manifest).and_then(|(_, entry)| {
            if self.source == Source::capture(host, &entry)? {
                Ok(())
            } else {
                Err(invalid(
                    "Declaration or profiles changed. Check and review the install again.",
                ))
            }
        });
        let mut pending = self.items.into_iter();
        if let Err(error) = source_check {
            let results = pending
                .next()
                .map(|(tool, _)| InstallResult {
                    tool,
                    report: None,
                    error: Some(error.to_string()),
                    process_executed: false,
                })
                .into_iter()
                .collect();
            return Installed {
                results,
                not_started: pending.map(|(tool, _)| tool).collect(),
            };
        }
        let mut results = Vec::new();
        for (tool, approval) in pending.by_ref() {
            let mut post_inspection = false;
            let result = install::execute(host, lock, approval, |event| {
                if event == install::Event::PostInspection {
                    post_inspection = true;
                }
                progress(&tool, event);
            });
            let process_executed = match &result {
                Ok(report) => report
                    .outcome
                    .is_some_and(|outcome| outcome.process != install::ProcessOutcome::Unavailable),
                Err(_) => post_inspection,
            };
            let success = result.as_ref().is_ok_and(installation::succeeded);
            results.push(match result {
                Ok(report) => InstallResult {
                    tool,
                    report: Some(report),
                    error: None,
                    process_executed,
                },
                Err(error) => InstallResult {
                    tool,
                    report: None,
                    error: Some(error.to_string()),
                    process_executed,
                },
            });
            if !success {
                break;
            }
        }
        Installed {
            results,
            not_started: pending.map(|(tool, _)| tool).collect(),
        }
    }
}

pub fn manifest(root: &Path) -> PathBuf {
    root.join("dort.toml")
}
