//! Read-only suggested paths and defaults. The application captures inputs.
use super::tools::Request;
use dort_core::{
    Error, Result,
    context::HostContext,
    local::{BREW_SETTINGS_ID, LocalConfig, NPM_SETTINGS_ID, ToolSettings, ToolSettingsScope},
    model::Provider,
    observation,
    state::WriterLock,
    tools::inspection::Query,
};
use std::{
    collections::BTreeSet,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Default)]
pub struct Inputs {
    pub search_dirs: Vec<PathBuf>,
    pub overrides: Vec<Request>,
    pub homebrew_prefix: Option<PathBuf>,
}
pub struct Choice {
    pub request: Option<Request>,
    pub reason: &'static str,
}
pub struct Defaults {
    pub choices: Vec<Choice>,
}
fn executable(path: PathBuf) -> Option<PathBuf> {
    let metadata = path.metadata().ok()?;
    (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .then(|| path.canonicalize().ok())?
        .filter(|p| p.to_str().is_some())
}
fn layout_cli(prefix: &Path) -> Option<PathBuf> {
    [
        prefix.join("lib/node_modules/npm/bin/npm-cli.js"),
        prefix.join("share/nodejs/npm/bin/npm-cli.js"),
    ]
    .into_iter()
    .find_map(|path| {
        let cli = path.canonicalize().ok()?;
        (cli.starts_with(prefix)
            && cli.metadata().is_ok_and(|m| m.is_file())
            && cli.to_str().is_some())
        .then_some(cli)
    })
}
fn npm_layout(entry: &Path, canonical: &Path) -> Option<(PathBuf, PathBuf)> {
    let physical_prefix = canonical.parent()?.parent()?;
    let physical_cli = layout_cli(physical_prefix);
    if let Some(cellar) = physical_prefix
        .parent()
        .and_then(Path::parent)
        .filter(|p| p.ends_with("Cellar"))
    {
        let prefix = cellar.parent().filter(|p| *p != Path::new("/"))?;
        let cli = physical_cli.or_else(|| {
            let adjacent_cli = physical_prefix.join("bin/npm").canonicalize().ok();
            if let Some(cli) = adjacent_cli.as_ref().filter(|cli| {
                cli.starts_with(physical_prefix)
                    && cli.ends_with("npm-cli.js")
                    && cli.is_file()
                    && cli.to_str().is_some()
            }) {
                return Some(cli.clone());
            }
            let cli = layout_cli(prefix)?;
            if cli.starts_with(cellar) {
                return None;
            }
            (adjacent_cli.as_ref() == Some(&cli)
                || (physical_prefix
                    .parent()
                    .is_some_and(|formula| formula.ends_with("node"))
                    && executable(prefix.join("bin/node")).as_deref() == Some(canonical)))
            .then_some(cli)
        })?;
        return Some((prefix.to_owned(), cli));
    }
    let entry_prefix = entry.parent()?.parent()?;
    [entry_prefix, physical_prefix]
        .into_iter()
        .find_map(|prefix| {
            if prefix == Path::new("/") || !prefix.is_absolute() {
                return None;
            }
            let cli = layout_cli(prefix)?;
            if physical_cli
                .as_ref()
                .is_some_and(|physical| physical != &cli)
            {
                return None;
            }
            let prefix = prefix.canonicalize().ok()?;
            Some((prefix, cli))
        })
}
#[derive(Clone)]
pub struct NpmCandidate {
    pub request: Request,
    pub label: String,
    pub detected: bool,
}
impl NpmCandidate {
    fn from_request(host: &HostContext, request: Request, detected: bool) -> Option<Self> {
        let binding = binding(&request)?;
        dort_core::tools::npm_runtime::Identity::observe(&binding).ok()?;
        let access = if dort_core::tools::install::npm::install_location(
            &host.home,
            &binding.prefix,
        )
        .is_ok()
        {
            "Writable"
        } else {
            "Check only"
        };
        let path = binding.node.to_string_lossy();
        let source = if path.contains("/.nvm/") {
            "nvm"
        } else if path.contains("/fnm/") || path.contains("/.fnm/") {
            "fnm"
        } else if path.contains("/.volta/") {
            "Volta (physical)"
        } else if path.contains("/Cellar/") {
            "Homebrew"
        } else {
            "Node"
        };
        let version = binding
            .node
            .ancestors()
            .skip(2)
            .take(5)
            .filter_map(|p| p.file_name()?.to_str())
            .find(|name| {
                let number = name.trim_start_matches('v');
                number.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && number.matches('.').count() >= 2
                    && number
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
            })
            .unwrap_or("");
        let label = format!(
            "{source} {version} · {} · {access}",
            binding.prefix.display()
        );
        Some(Self {
            request,
            label,
            detected,
        })
    }
}

fn binding(request: &Request) -> Option<dort_core::tools::inspection::NpmBinding> {
    Some(dort_core::tools::inspection::NpmBinding {
        runtime_tool: String::new(),
        node: request.executable.clone(),
        npm_cli: request.npm_cli.clone()?,
        prefix: request.prefix.clone()?,
    })
}

pub fn brew_setting(saved: &[ToolSettings]) -> Option<&ToolSettings> {
    saved
        .iter()
        .find(|s| s.scope.query == Query::BrewFormulae && s.scope.id == BREW_SETTINGS_ID)
}
fn legacy_brew_settings(saved: &[ToolSettings]) -> Vec<&ToolSettings> {
    let mut choices: Vec<&ToolSettings> = vec![];
    for row in saved
        .iter()
        .filter(|s| s.scope.query == Query::BrewFormulae && s.scope.id != BREW_SETTINGS_ID)
    {
        if !choices
            .iter()
            .any(|old| old.program == row.program && old.search_dirs == row.search_dirs)
        {
            choices.push(row);
        }
    }
    choices
}
pub fn provider_settings_id(query: Query) -> &'static str {
    match query {
        Query::BrewFormulae => BREW_SETTINGS_ID,
        Query::NpmGlobals => NPM_SETTINGS_ID,
    }
}
pub fn npm_setting(saved: &[ToolSettings]) -> Option<&ToolSettings> {
    saved
        .iter()
        .find(|s| s.scope.query == Query::NpmGlobals && s.scope.id == NPM_SETTINGS_ID)
}
pub fn legacy_npm_settings(saved: &[ToolSettings]) -> Vec<&ToolSettings> {
    let mut candidates: Vec<&ToolSettings> = Vec::new();
    for row in saved
        .iter()
        .filter(|s| s.scope.query == Query::NpmGlobals && s.scope.id != NPM_SETTINGS_ID)
    {
        if !candidates.iter().any(|old| {
            old.program == row.program && old.npm_cli == row.npm_cli && old.prefix == row.prefix
        }) {
            candidates.push(row);
        }
    }
    candidates
}
pub fn selection(request: &Request) -> Result<ToolSettings> {
    let binding = binding(request)
        .ok_or_else(|| Error::Invalid("Choose Node, npm CLI and an install location.".into()))?;
    Ok(ToolSettings {
        scope: ToolSettingsScope {
            query: Query::NpmGlobals,
            id: NPM_SETTINGS_ID.into(),
        },
        program: request.executable.clone(),
        search_dirs: request.search_dirs.clone(),
        npm_cli: request.npm_cli.clone(),
        prefix: request.prefix.clone(),
        npm_identity: Some(dort_core::tools::npm_runtime::Identity::observe(&binding)?),
    })
}

fn set_path(slot: &mut Option<PathBuf>, path: PathBuf) -> Result<()> {
    if !path.is_absolute() || slot.as_ref().is_some_and(|p| p != &path) {
        return Err(Error::Invalid(
            "npm tools share one install location and runtime; supply matching absolute paths."
                .into(),
        ));
    }
    *slot = Some(path);
    Ok(())
}
impl Inputs {
    fn search_path(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        for path in self.search_dirs.iter().take(128) {
            if path.is_absolute() && path.to_str().is_some() && !dirs.contains(path) {
                dirs.push(path.clone());
            }
        }
        dirs
    }
    pub fn validate_npm_overrides(&self) -> Result<()> {
        let mut rows = self
            .overrides
            .iter()
            .filter(|r| r.query == Query::NpmGlobals);
        if let Some(first) = rows.next()
            && rows.any(|r| {
                r.executable != first.executable
                    || r.npm_cli != first.npm_cli
                    || r.prefix != first.prefix
                    || r.search_dirs != first.search_dirs
            })
        {
            return Err(Error::Invalid(
                "Choose one Node runtime and install location for all npm tools.".into(),
            ));
        }
        Ok(())
    }
    fn npm_request(&self, entry: &Path, manifest: Option<PathBuf>) -> Option<Request> {
        let canonical = executable(entry.to_owned())?;
        let (prefix, cli) = npm_layout(entry, &canonical)?;
        let mut dirs = self.search_path();
        let node_dir = canonical.parent()?.to_owned();
        dirs.retain(|d| d != &node_dir);
        dirs.insert(0, node_dir);
        Some(Request {
            query: Query::NpmGlobals,
            executable: canonical,
            search_dirs: dirs,
            manifest,
            runtime_tool: None,
            npm_cli: Some(cli),
            prefix: Some(prefix),
        })
    }
    pub fn npm_candidates(
        &self,
        host: &HostContext,
        manifest: Option<PathBuf>,
    ) -> Vec<NpmCandidate> {
        self.discover_npm_candidates(host, manifest, self.homebrew_prefix.as_deref())
    }
    fn discover_npm_candidates(
        &self,
        host: &HostContext,
        manifest: Option<PathBuf>,
        homebrew_prefix: Option<&Path>,
    ) -> Vec<NpmCandidate> {
        let mut entries: Vec<_> = self
            .search_path()
            .into_iter()
            .map(|p| p.join("node"))
            .collect();
        let layouts = [
            (".nvm/versions/node", "bin/node"),
            (".local/share/fnm/node-versions", "installation/bin/node"),
            (".fnm/node-versions", "installation/bin/node"),
            (
                "Library/Application Support/fnm/node-versions",
                "installation/bin/node",
            ),
            (".volta/tools/image/node", "bin/node"),
        ];
        for (root, suffix) in layouts {
            let Ok(children) = std::fs::read_dir(host.home.join(root)) else {
                continue;
            };
            let mut versions: Vec<_> = children
                .take(48)
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path().join(suffix))
                .collect();
            versions.sort();
            entries.extend(versions);
        }
        let append = |result: &mut Vec<NpmCandidate>, entry: PathBuf| {
            let Some(request) = self.npm_request(&entry, manifest.clone()) else {
                return;
            };
            if result.iter().any(|c| {
                c.request.executable == request.executable && c.request.npm_cli == request.npm_cli
            }) {
                return;
            }
            if let Some(candidate) = NpmCandidate::from_request(host, request, true) {
                result.push(candidate);
            }
        };
        let mut result = vec![];
        for entry in entries {
            append(&mut result, entry);
            if result.len() == 64 {
                break;
            }
        }
        if let Some(prefix) = homebrew_prefix {
            append(&mut result, prefix.join("bin/node"));
        }
        result
    }
    fn empty_npm(&self, manifest: Option<PathBuf>) -> Request {
        Request {
            query: Query::NpmGlobals,
            executable: PathBuf::new(),
            search_dirs: self.search_path(),
            manifest,
            runtime_tool: None,
            npm_cli: None,
            prefix: None,
        }
    }
    /// Standalone inventory uses npm itself, not a repository's managed-runtime scope.
    pub fn npm_inventory(&self, host: &HostContext) -> dort_core::Result<super::tools::Preview> {
        let dirs = self.search_path();
        let npm = dirs
            .iter()
            .find_map(|dir| executable(dir.join("npm")))
            .ok_or_else(|| {
                dort_core::Error::Invalid(
                    "npm was not found in PATH; make its program available and inspect again."
                        .into(),
                )
            })?;
        super::tools::Preview::npm_inventory(host, npm, dirs)
    }
    /// Optional user-facing tool settings for nonstandard layouts; no internal IDs.
    #[cfg(test)]
    pub fn with_settings(
        self,
        host: &HostContext,
        manifest: &Path,
        programs: &[String],
        npm_clis: &[String],
        npm_prefixes: &[String],
    ) -> Result<Self> {
        self.with_settings_and_node(host, Some(manifest), programs, npm_clis, npm_prefixes, None)
    }

    pub fn with_settings_and_node(
        mut self,
        host: &HostContext,
        manifest: Option<&Path>,
        programs: &[String],
        npm_clis: &[String],
        npm_prefixes: &[String],
        npm_node: Option<&Path>,
    ) -> Result<Self> {
        let invalid = |s: &str| Error::Invalid(s.into());
        let parsed = manifest
            .map(observation::read_manifest)
            .transpose()?
            .map(|(m, _)| m);
        let npm_key = |id: &str| {
            parsed.as_ref().is_some_and(|m| {
                m.tools.iter().any(|t| {
                    t.install.provider == Provider::Npm
                        && (t.id == id || t.install.runtime_tool.as_deref() == Some(id))
                })
            })
        };
        let mut paths: [Option<PathBuf>; 3] = [npm_node.map(Path::to_owned), None, None];
        let mut npm_keys = BTreeSet::new();
        for (idx, values) in [(1, npm_clis), (2, npm_prefixes)] {
            for value in values {
                let path = if value.starts_with('/') {
                    PathBuf::from(value)
                } else {
                    let (id, value) = value.split_once('=').filter(|(id,_)| npm_key(id))
                        .ok_or_else(|| invalid("Use an absolute npm path or a declared npm tool's legacy TOOL=PATH setting."))?;
                    npm_keys.insert(id.to_owned());
                    PathBuf::from(value)
                };
                set_path(&mut paths[idx], path)?;
            }
        }
        let mut named_programs = BTreeSet::new();
        for value in programs {
            let (id, path) = value
                .split_once('=')
                .filter(|(id, path)| !id.is_empty() && !path.is_empty())
                .ok_or_else(|| invalid("Tool settings use TOOL=/absolute/path."))?;
            if !named_programs.insert(id.to_owned()) {
                return Err(invalid("A tool setting was supplied more than once."));
            }
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(invalid("Tool settings need absolute paths."));
            }
            if npm_keys.contains(id)
                || parsed.as_ref().is_some_and(|m| {
                    m.tools
                        .iter()
                        .any(|t| t.id == id && t.install.provider == Provider::Npm)
                })
            {
                set_path(&mut paths[0], path)?;
                continue;
            }
            if npm_key(id)
                && path
                    .file_name()
                    .is_some_and(|n| n == "node" || n == "nodejs")
            {
                return Err(invalid(
                    "Use --npm-node for Node; --program selects the provider program for a declared tool.",
                ));
            }
            let manifest =
                manifest.ok_or_else(|| invalid("Choose a repository for named tool settings."))?;
            let mut request = for_tool(host, manifest, id, self.clone())?;
            request.executable = path;
            request.clone().prepare(host)?;
            if self
                .overrides
                .iter()
                .any(|r| r.query == request.query && r.executable != request.executable)
            {
                return Err(invalid(
                    "Tools sharing one package-manager scope need matching settings.",
                ));
            }
            self.overrides.retain(|r| r.query != request.query);
            self.overrides.push(request);
        }
        if paths.iter().any(Option::is_some) {
            let manifest = manifest.map(Path::to_owned);
            let local = LocalConfig::load(host)?;
            let saved = manifest
                .as_ref()
                .and_then(|m| npm_setting(local.tool_settings(m)));
            let mut request = if let Some(node) = paths[0].take() {
                self.npm_request(&node, manifest.clone())
                    .unwrap_or_else(|| {
                        let mut r = self.empty_npm(manifest.clone());
                        r.executable = executable(node.clone()).unwrap_or(node);
                        r
                    })
            } else if let Some(request) =
                saved.and_then(|s| manifest.as_ref().map(|m| saved_request(m, s)))
            {
                request
            } else {
                let mut candidates = self.discover_npm_candidates(host, manifest.clone(), None);
                if candidates.len() > 1 {
                    return Err(invalid("Choose an unambiguous Node with --npm-node."));
                }
                candidates
                    .pop()
                    .map(|c| c.request)
                    .unwrap_or_else(|| self.empty_npm(manifest.clone()))
            };
            if let Some(cli) = paths[1].take() {
                request.npm_cli = Some(cli.canonicalize().unwrap_or(cli));
            }
            if let Some(prefix) = paths[2].take() {
                request.prefix = Some(prefix.canonicalize().unwrap_or(prefix));
            }
            request.clone().prepare(host)?;
            self.overrides.retain(|r| r.query != Query::NpmGlobals);
            self.overrides.push(request);
        }
        Ok(self)
    }

    fn brew_default(&self) -> Request {
        let dirs = self.search_path();
        self.overrides
            .iter()
            .find(|r| r.query == Query::BrewFormulae)
            .cloned()
            .unwrap_or_else(|| Request {
                query: Query::BrewFormulae,
                executable: dirs
                    .iter()
                    .find_map(|d| executable(d.join("brew")))
                    .unwrap_or_default(),
                search_dirs: dirs.clone(),
                manifest: None,
                runtime_tool: None,
                npm_cli: None,
                prefix: None,
            })
    }

    pub fn detect(self, host: &HostContext, manifest: Option<PathBuf>) -> Defaults {
        let brew = self.brew_default();
        let (npm, reason) =
            if let Some(request) = self.overrides.iter().find(|r| r.query == Query::NpmGlobals) {
                (
                    request.clone(),
                    "Selected Node/npm settings need adjustment.",
                )
            } else {
                let candidates = self.discover_npm_candidates(host, manifest.clone(), None);
                if candidates.len() == 1 {
                    (
                        candidates[0].request.clone(),
                        "Choose Node and npm install location in Tools / Settings.",
                    )
                } else {
                    (
                        self.empty_npm(manifest),
                        if candidates.is_empty() {
                            "Choose an existing Node and npm CLI in Tools / Settings."
                        } else {
                            "Choose one detected Node installation in Tools / Settings."
                        },
                    )
                }
            };
        Defaults {
            choices: vec![
                Choice {
                    request: Some(brew),
                    reason: "Choose Homebrew in Tools / Settings.",
                },
                Choice {
                    request: Some(npm),
                    reason,
                },
            ],
        }
    }
}
#[derive(Clone)]
pub struct SettingsEditor {
    pub manifest: PathBuf,
    scope: ToolSettingsScope,
    pub saved: bool,
    pub legacy_warning: bool,
    pub request: Request,
    pub candidates: Vec<NpmCandidate>,
    pub locations: Vec<(PathBuf, String)>,
}

fn settings_search_path(saved: &[PathBuf], current: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for path in saved.iter().chain(current).take(256) {
        if !path.is_absolute() {
            continue;
        }
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if path.is_dir()
            && path.to_str().is_some()
            && std::env::join_paths([&path]).is_ok()
            && !dirs.contains(&path)
        {
            dirs.push(path);
            if dirs.len() == 128 {
                break;
            }
        }
    }
    dirs
}

/// A manually selected program may live outside PATH. Include its directory
/// in the reviewed process scope without making it a separate form field.
pub fn settings_execution_path(program: &Path, captured: &[PathBuf]) -> Vec<PathBuf> {
    let parent = program
        .parent()
        .filter(|p| p.is_absolute())
        .map(Path::to_owned);
    settings_search_path(captured, parent.as_slice())
}

pub fn edit_provider(
    host: &HostContext,
    manifest: PathBuf,
    query: Query,
    inputs: Inputs,
) -> Result<SettingsEditor> {
    observation::read_manifest(&manifest)?;
    let scope = ToolSettingsScope {
        query,
        id: provider_settings_id(query).into(),
    };
    let local = LocalConfig::load(host)?;
    let rows = local.tool_settings(&manifest);
    let mut candidates = if scope.query == Query::NpmGlobals {
        inputs.npm_candidates(host, Some(manifest.clone()))
    } else {
        vec![]
    };
    if scope.query == Query::NpmGlobals {
        for saved in legacy_npm_settings(rows) {
            let request = saved_request(&manifest, saved);
            if let Some(c) = NpmCandidate::from_request(host, request, false)
                && !candidates.iter().any(|old| {
                    old.request.executable == c.request.executable
                        && old.request.npm_cli == c.request.npm_cli
                        && old.request.prefix == c.request.prefix
                })
            {
                candidates.push(c);
            }
        }
    }
    let saved = rows.iter().find(|s| s.scope == scope);
    let legacy = match query {
        Query::NpmGlobals => legacy_npm_settings(rows),
        Query::BrewFormulae => legacy_brew_settings(rows),
    };
    let mut request = if let Some(saved) = saved {
        saved_request(&manifest, saved)
    } else if scope.query == Query::NpmGlobals {
        if legacy.len() == 1 {
            saved_request(&manifest, legacy[0])
        } else if candidates.len() == 1 {
            candidates[0].request.clone()
        } else {
            inputs.empty_npm(Some(manifest.clone()))
        }
    } else if legacy.len() == 1 {
        saved_request(&manifest, legacy[0])
    } else {
        let mut request = inputs.brew_default();
        if legacy.len() > 1 {
            request.executable = PathBuf::new();
        }
        request
    };
    // Retain existing helper folders while adding the current PATH on explicit
    // settings review. Stale folders can be removed without manual editing.
    let launch_dirs = inputs.search_path();
    request.search_dirs = settings_search_path(&request.search_dirs, &launch_dirs);
    for candidate in &mut candidates {
        candidate.request.search_dirs =
            settings_search_path(&candidate.request.search_dirs, &launch_dirs);
    }
    let mut locations = vec![];
    if scope.query == Query::NpmGlobals {
        let mut choices = vec![];
        if let Some(path) = &request.prefix {
            choices.push(path.clone());
        }
        choices.extend(candidates.iter().filter_map(|c| c.request.prefix.clone()));
        let local = host.home.join(".local");
        if request.search_dirs.contains(&local.join("bin"))
            && dort_core::tools::install::npm::install_location(&host.home, &local).is_ok()
        {
            choices.push(local);
        }
        choices.push(host.home.join(".npm-global"));
        for path in choices {
            if locations.iter().any(|(p, _)| p == &path) {
                continue;
            }
            let writable =
                dort_core::tools::install::npm::install_location(&host.home, &path).is_ok();
            let on_path = request.search_dirs.contains(&path.join("bin"));
            let status = format!(
                "{} · {}",
                if writable { "Writable" } else { "Check only" },
                if on_path {
                    "Commands on PATH"
                } else {
                    "Check command PATH"
                }
            );
            locations.push((path, status));
        }
    }
    Ok(SettingsEditor {
        manifest,
        scope,
        saved: saved.is_some(),
        legacy_warning: saved.is_none() && !legacy.is_empty(),
        request,
        candidates,
        locations,
    })
}

pub enum SettingsSave {
    Saved(Request),
    InvalidInput(Error),
}

impl SettingsEditor {
    pub fn settings_id(&self) -> &str {
        &self.scope.id
    }
    pub fn matches(&self, other: &Self) -> bool {
        self.manifest == other.manifest && self.scope == other.scope
    }

    pub fn save(
        self,
        host: &HostContext,
        repository: Option<&Path>,
        preview_only: bool,
    ) -> Result<SettingsSave> {
        let lock = (!preview_only)
            .then(|| WriterLock::acquire(host))
            .transpose()?;
        let root = LocalConfig::load(host)?.select_repository(repository)?;
        if self.manifest != root.join("dort.toml")
            || self.scope.id != provider_settings_id(self.request.query)
            || self.scope.query != self.request.query
        {
            return Err(Error::Invalid(
                "Tool settings scope changed; reopen settings.".into(),
            ));
        }
        observation::read_manifest(&self.manifest)?;
        let dirs = settings_execution_path(&self.request.executable, &self.request.search_dirs);
        let mut paths = ToolSettings {
            scope: self.scope,
            program: self.request.executable,
            search_dirs: dirs,
            npm_cli: self.request.npm_cli,
            prefix: self.request.prefix,
            npm_identity: None,
        };
        let bound = match bind_saved(host, &self.manifest, &paths) {
            Ok(bound) => bound,
            Err(error) => return Ok(SettingsSave::InvalidInput(error)),
        };
        if paths.scope.query == Query::NpmGlobals {
            paths.program = bound.request.executable.clone();
            paths.npm_cli = bound.request.npm_cli.clone();
            paths.prefix = bound.request.prefix.clone();
            paths.search_dirs = bound.request.search_dirs.clone();
            paths.npm_identity = binding(&bound.request)
                .map(|b| dort_core::tools::npm_runtime::Identity::observe(&b))
                .transpose()?;
        }
        let saved = saved_request(&self.manifest, &paths);
        if let Some(lock) = lock {
            LocalConfig::save_tool_settings(host, &lock, self.manifest, paths)?;
        }
        Ok(SettingsSave::Saved(saved))
    }
}

pub(super) fn saved_request(manifest: &Path, saved: &ToolSettings) -> Request {
    let npm = saved.scope.query == Query::NpmGlobals;
    Request {
        query: saved.scope.query,
        executable: saved.program.clone(),
        search_dirs: saved.search_dirs.clone(),
        manifest: npm.then(|| manifest.to_owned()),
        runtime_tool: None,
        npm_cli: saved.npm_cli.clone(),
        prefix: saved.prefix.clone(),
    }
}

pub struct SavedPaths {
    pub request: Request,
    files: Vec<observation::Entry>,
}

pub fn bind_saved(host: &HostContext, manifest: &Path, saved: &ToolSettings) -> Result<SavedPaths> {
    let invalid = |message: &str| Error::Invalid(message.into());
    let mut request = saved_request(manifest, saved);
    request.executable = executable(request.executable)
        .ok_or_else(|| invalid("Enter the full path to an executable package manager."))?;
    let resolve = |path: &Path, directory: bool, message: &str| {
        path.canonicalize()
            .ok()
            .filter(|p| {
                p.to_str().is_some()
                    && p.metadata()
                        .is_ok_and(|m| if directory { m.is_dir() } else { m.is_file() })
            })
            .ok_or_else(|| invalid(message))
    };
    request.search_dirs = request
        .search_dirs
        .iter()
        .map(|p| resolve(p, true, "Use existing folders in the search path."))
        .collect::<Result<_>>()?;
    request.npm_cli = request
        .npm_cli
        .as_deref()
        .map(|p| resolve(p, false, "Enter the full path to the npm CLI file."))
        .transpose()?;
    if let Some(prefix) = &request.prefix {
        observation::validate_output_path(prefix)?;
        let entry = observation::inspect(prefix, false)?;
        match entry.kind {
            observation::Kind::Directory => {
                request.prefix = Some(resolve(prefix, true, "Use a folder for the npm prefix.")?)
            }
            observation::Kind::Missing
                if prefix != &host.home && prefix.starts_with(&host.home) => {}
            _ => {
                return Err(invalid(
                    "Use an existing folder or a new folder inside your home for the npm prefix.",
                ));
            }
        }
    }
    if request.query == Query::NpmGlobals {
        if saved.npm_identity.is_some()
            && (request.executable != saved.program
                || request.npm_cli != saved.npm_cli
                || request.prefix != saved.prefix)
        {
            return Err(invalid(
                "Saved Node or npm install location changed. Revalidate in Tools / Settings.",
            ));
        }
        if let Some(dir) = request.executable.parent() {
            let dir = dir.to_owned();
            request.search_dirs.retain(|p| p != &dir);
            request.search_dirs.insert(0, dir);
        }
        let observed = dort_core::tools::npm_runtime::Identity::observe(
            &binding(&request)
                .ok_or_else(|| invalid("Choose Node, npm CLI and install location."))?,
        )?;
        if saved
            .npm_identity
            .as_ref()
            .is_some_and(|old| !old.matches_saved(&observed))
        {
            return Err(invalid(
                "Saved Node or install location changed. Revalidate in Tools / Settings.",
            ));
        }
    }
    request.clone().prepare(host)?;
    let mut files = Vec::new();
    for path in std::iter::once(&request.executable).chain(&request.npm_cli) {
        let entry = observation::inspect(path, false)?;
        if entry.kind != observation::Kind::Regular {
            return Err(Error::Invalid(format!(
                "Choose an existing file instead of {}.",
                path.display()
            )));
        }
        files.push(entry);
    }
    Ok(SavedPaths { request, files })
}

impl SavedPaths {
    pub fn still_matches(&self, other: &Self) -> bool {
        self.request == other.request
            && self.files.iter().zip(&other.files).all(|(a, b)| {
                a.fingerprint == b.fingerprint
                    && a.parents.iter().zip(&b.parents).all(|(a, b)| {
                        a.path == b.path
                            && a.fingerprint.device == b.fingerprint.device
                            && a.fingerprint.inode == b.fingerprint.inode
                    })
            })
    }
}

/// Suggestions for one declared tool. Provider and runtime associations are derived.
pub fn for_tool(
    host: &HostContext,
    manifest: &std::path::Path,
    id: &str,
    mut inputs: Inputs,
) -> dort_core::Result<Request> {
    use dort_core::{Error, model::Provider};
    let invalid = |s: &str| Error::Invalid(s.into());
    let (current, _) = dort_core::observation::read_manifest(manifest)?;
    let declared = current
        .tools
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| invalid("Tool declaration changed; open its settings again."))?;
    let spec = &declared.install;
    let query = match spec.provider {
        Provider::Brew => Query::BrewFormulae,
        Provider::Npm => Query::NpmGlobals,
    };
    if query == Query::NpmGlobals {
        let local = LocalConfig::load(host)?;
        if let Some(saved) = npm_setting(local.tool_settings(manifest)) {
            return Ok(saved_request(manifest, saved));
        }
    }
    inputs.overrides.retain(|r| r.query == query);
    let mut defaults = inputs.detect(host, Some(manifest.to_owned()));
    let mut request = defaults
        .choices
        .iter_mut()
        .find(|c| c.request.as_ref().is_some_and(|r| r.query == query))
        .and_then(|c| c.request.take())
        .ok_or_else(|| invalid("Package manager settings are unavailable."))?;
    if query == Query::NpmGlobals {
        request.manifest = Some(manifest.to_owned());
        request.runtime_tool = None;
    }
    Ok(request)
}
