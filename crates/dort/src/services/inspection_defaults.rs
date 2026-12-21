//! Read-only suggested paths and defaults. The application captures inputs.
use super::tools::Request;
use dort_core::{
    Error, Result,
    context::HostContext,
    local::{LocalConfig, ToolSettings, ToolSettingsScope},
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
fn npm_layout(entry: &Path, canonical: &Path) -> Option<(PathBuf, PathBuf)> {
    [entry, canonical].into_iter().find_map(|node| {
        let prefix = node.parent()?.parent()?.to_path_buf();
        if !prefix.is_absolute() || prefix.to_str().is_none() {
            return None;
        }
        let cli = prefix.join("lib/node_modules/npm/bin/npm-cli.js");
        if !cli.metadata().is_ok_and(|m| m.is_file()) {
            return None;
        }
        let cli = cli.canonicalize().ok()?;
        (cli.starts_with(&prefix) && cli.to_str().is_some()).then_some((prefix, cli))
    })
}
impl Inputs {
    fn search_path(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        for path in &self.search_dirs {
            if path.is_absolute() && path.to_str().is_some() && !dirs.contains(path) {
                dirs.push(path.clone());
            }
        }
        dirs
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
    pub fn with_settings(
        mut self,
        host: &HostContext,
        manifest: &std::path::Path,
        programs: &[String],
        npm_clis: &[String],
        npm_prefixes: &[String],
    ) -> dort_core::Result<Self> {
        use dort_core::Error;
        let invalid = |s: &str| Error::Invalid(s.into());
        let mut settings = std::collections::BTreeMap::<String, [Option<PathBuf>; 3]>::new();
        for (field, values) in [programs, npm_clis, npm_prefixes].into_iter().enumerate() {
            for value in values {
                let (id, path) = value
                    .split_once('=')
                    .filter(|(id, path)| !id.is_empty() && !path.is_empty())
                    .ok_or_else(|| invalid("Tool settings use TOOL=/absolute/path."))?;
                let path = PathBuf::from(path);
                if !path.is_absolute() {
                    return Err(invalid("Tool settings need absolute paths."));
                }
                let entry = settings.entry(id.into()).or_default();
                if entry[field].replace(path).is_some() {
                    return Err(invalid("A tool setting was supplied more than once."));
                }
            }
        }
        for (id, fields) in settings {
            let mut request = for_tool(host, manifest, &id, self.clone())?;
            if let Some(program) = &fields[0] {
                request.executable = program.clone();
            }
            if request.query != Query::NpmGlobals && (fields[1].is_some() || fields[2].is_some()) {
                return Err(invalid(
                    "npm CLI and prefix settings require a declared npm tool.",
                ));
            }
            if let Some(cli) = &fields[1] {
                request.npm_cli = Some(cli.clone());
            }
            if let Some(prefix) = &fields[2] {
                request.prefix = Some(prefix.clone());
            }
            request.clone().prepare(host)?;
            if self.overrides.iter().any(|r| {
                r.query == request.query
                    && r.runtime_tool == request.runtime_tool
                    && (r.executable != request.executable
                        || r.search_dirs != request.search_dirs
                        || r.npm_cli != request.npm_cli
                        || r.prefix != request.prefix)
            }) {
                return Err(invalid(
                    "Tools sharing one package-manager scope need matching settings.",
                ));
            }
            self.overrides
                .retain(|r| r.query != request.query || r.runtime_tool != request.runtime_tool);
            self.overrides.push(request);
        }
        Ok(self)
    }
    pub fn detect(self, host: &HostContext, manifest: Option<PathBuf>) -> Defaults {
        // Ignore relative, empty and non-UTF-8 PATH entries. Preserve PATH precedence.
        let dirs = self.search_path();
        let find = |name: &str| {
            dirs.iter().find_map(|dir| {
                let entry = dir.join(name);
                executable(entry.clone()).map(|canonical| (entry, canonical))
            })
        };
        let mut choices = vec![];
        for (query, name, _label) in [
            (Query::BrewFormulae, "brew", "Homebrew formulae"),
            (Query::NpmGlobals, "node", "npm global packages"),
        ] {
            let mut reason = "Not found in PATH";
            let located = find(name);
            let request = Some(Request {
                query,
                executable: located
                    .as_ref()
                    .map(|(_, canonical)| canonical.clone())
                    .unwrap_or_default(),
                search_dirs: dirs.clone(),
                manifest: None,
                runtime_tool: None,
                npm_cli: None,
                prefix: None,
            });
            let request = if query == Query::NpmGlobals {
                request.map(|mut request| {
                    // Only a unique declared Node runtime and a complete, matching
                    // installation layout qualify. Never run npm config or its launcher.
                    reason = "Select a repository declaring one Node runtime, or configure its Node/npm settings";
                    request.manifest = manifest.clone();
                    if let Some(path) = &manifest
                        && let Ok((parsed, _)) = observation::read_manifest(path)
                    {
                        let npm: Vec<_> = parsed
                            .tools
                            .iter()
                            .filter(|t| t.install.provider == Provider::Npm)
                            .collect();
                        let ids: BTreeSet<_> = npm
                            .iter()
                            .filter_map(|t| t.install.runtime_tool.clone())
                            .collect();
                        if npm.iter().all(|t| t.install.runtime_tool.is_some())
                            && ids.len() == 1
                        {
                            let id = ids.into_iter().next().expect("unique runtime");
                            if parsed.tools.iter().any(|t| t.id == id) {
                                request.runtime_tool = Some(id);
                            }
                        }
                    }
                    if let Some((entry, canonical)) = &located
                        && let Some((prefix, cli)) = npm_layout(entry, canonical)
                    {
                        request.npm_cli = Some(cli);
                        request.prefix = Some(prefix);
                    }
                    if request.executable.as_os_str().is_empty() {
                        reason = "Choose Node in Tool settings";
                    } else if request.runtime_tool.is_some() {
                        reason = "Choose npm CLI and global prefix in Tool settings";
                    }
                    request
                })
            } else {
                request
            };
            let request = if let Some(saved) = self.overrides.iter().find(|r| r.query == query) {
                reason = "Saved settings need adjustment in Tool settings";
                Some(saved.clone())
            } else {
                request
            };
            let preview = request.clone().and_then(|r| r.prepare(host).ok());
            if request
                .as_ref()
                .is_some_and(|r| !r.executable.as_os_str().is_empty())
                && preview.is_none()
                && query != Query::NpmGlobals
            {
                reason = "Defaults need adjustment in Tool settings";
            }
            choices.push(Choice { request, reason });
        }
        Defaults { choices }
    }
}
#[derive(Clone)]
pub struct SettingsEditor {
    pub manifest: PathBuf,
    pub tool: String,
    scope: ToolSettingsScope,
    pub request: Request,
}

fn tool_scope(manifest: &Path, id: &str) -> Result<ToolSettingsScope> {
    let (parsed, _) = observation::read_manifest(manifest).map_err(|_| {
        Error::Invalid("Cannot read tool declarations; manifest contents withheld.".into())
    })?;
    let tool = parsed.tools.iter().find(|t| t.id == id).ok_or_else(|| {
        Error::Invalid("Tool declaration changed; open its settings again.".into())
    })?;
    let (query, id) = match tool.install.provider {
        dort_core::model::Provider::Brew => (Query::BrewFormulae, tool.id.clone()),
        dort_core::model::Provider::Npm => (
            Query::NpmGlobals,
            tool.install.runtime_tool.clone().ok_or_else(|| {
                Error::Invalid(
                    "Declare a Node runtime for this tool before saving settings.".into(),
                )
            })?,
        ),
    };
    Ok(ToolSettingsScope { query, id })
}

pub fn edit(
    host: &HostContext,
    manifest: PathBuf,
    tool: String,
    inputs: Inputs,
) -> Result<SettingsEditor> {
    let scope = tool_scope(&manifest, &tool)?;
    let local = LocalConfig::load(host)?;
    let request = if let Some(saved) = local
        .tool_settings(&manifest)
        .iter()
        .find(|s| s.scope == scope)
    {
        saved_request(&manifest, saved)
    } else {
        for_tool(host, &manifest, &tool, inputs)?
    };
    Ok(SettingsEditor {
        manifest,
        tool,
        scope,
        request,
    })
}

pub enum SettingsSave {
    Saved,
    InvalidInput(Error),
}

impl SettingsEditor {
    pub fn matches(&self, other: &Self) -> bool {
        self.manifest == other.manifest && self.tool == other.tool && self.scope == other.scope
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
            || self.scope != tool_scope(&self.manifest, &self.tool)?
        {
            return Err(Error::Invalid(
                "Tool settings scope changed; reopen settings.".into(),
            ));
        }
        let paths = ToolSettings {
            scope: self.scope,
            program: self.request.executable,
            search_dirs: self.request.search_dirs,
            npm_cli: self.request.npm_cli,
            prefix: self.request.prefix,
        };
        if let Err(error) = bind_saved(host, &self.manifest, &paths) {
            return Ok(SettingsSave::InvalidInput(error));
        }
        if let Some(lock) = lock {
            LocalConfig::save_tool_settings(host, &lock, self.manifest, paths)?;
        }
        Ok(SettingsSave::Saved)
    }
}

fn saved_request(manifest: &Path, saved: &ToolSettings) -> Request {
    let npm = saved.scope.query == Query::NpmGlobals;
    Request {
        query: saved.scope.query,
        executable: saved.program.clone(),
        search_dirs: saved.search_dirs.clone(),
        manifest: npm.then(|| manifest.to_owned()),
        runtime_tool: npm.then(|| saved.scope.id.clone()),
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
    request.clone().prepare(host)?;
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
    let (current, _) = dort_core::observation::read_manifest(manifest)
        .map_err(|_| invalid("Cannot read tool declarations; manifest contents withheld."))?;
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
    inputs
        .overrides
        .retain(|r| r.query != Query::NpmGlobals || r.runtime_tool == spec.runtime_tool);
    let mut defaults = inputs.detect(host, Some(manifest.to_owned()));
    let mut request = defaults
        .choices
        .iter_mut()
        .find(|c| c.request.as_ref().is_some_and(|r| r.query == query))
        .and_then(|c| c.request.take())
        .ok_or_else(|| invalid("Package manager settings are unavailable."))?;
    if query == Query::NpmGlobals {
        request.manifest = Some(manifest.to_owned());
        request.runtime_tool = spec.runtime_tool.clone();
    }
    Ok(request)
}
