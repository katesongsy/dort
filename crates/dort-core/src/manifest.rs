use crate::{
    Error, Result,
    context::HostContext,
    error::ParseError,
    model::{FileMode, InstallSpec, ManagedFile, Provider, SecretEntry, Tool},
    platform::Platform,
    profiles::{Profiles, selected},
    tools::VersionPolicy,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    #[serde(default)]
    pub profiles: Profiles,
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub files: Vec<ManagedFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<SecretEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<crate::scripts::Declaration>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        let manifest: Self =
            toml::from_str(text).map_err(|source| Error::Parse(ParseError::new(&source, text)))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Checks declarations and references only. Package managers stay idle; source files stay unread.
    pub fn validate(&self) -> Result<()> {
        let mut issues = vec![];
        if self.schema != 1 {
            issues.push(format!(
                "Configuration version {} is not supported by this Dort version. Use a compatible version of Dort.",
                self.schema
            ));
        }
        let known = self.profiles.known();
        check_names("available profiles", &self.profiles.available, &mut issues);
        for profile in &self.profiles.available {
            if !identifier(profile) {
                issues.push(format!("invalid profile identifier: {profile}"));
            }
        }
        check_profiles(
            "default profiles",
            &self.profiles.default,
            &known,
            false,
            &mut issues,
        );
        for (platform, profiles) in &self.profiles.platform {
            check_profiles(
                &format!("{platform:?} profiles"),
                profiles,
                &known,
                false,
                &mut issues,
            );
        }
        let tool_ids: BTreeSet<_> = self.tools.iter().map(|t| t.id.as_str()).collect();
        check_names(
            "tool IDs",
            &self.tools.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            &mut issues,
        );
        check_names(
            "file IDs",
            &self.files.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
            &mut issues,
        );
        for tool in &self.tools {
            if !identifier(&tool.id) {
                issues.push(format!("invalid tool ID: {}", tool.id));
            }
            check_profiles(&tool.id, &tool.profiles, &known, true, &mut issues);
            check_references(&tool.id, &tool.requires, &tool_ids, &mut issues);
            if let Err(message) = validate_install(&tool.install) {
                issues.push(format!("{}: {message}", tool.id));
            }
        }
        let mut targets = DestinationIndex::new();
        for file in &self.files {
            if !identifier(&file.id) {
                issues.push(format!("invalid file ID: {}", file.id));
            }
            check_profiles(&file.id, &file.profiles, &known, true, &mut issues);
            check_references(&file.id, &file.requires, &tool_ids, &mut issues);
            if file.content_for(Platform::Linux).is_none() {
                issues.push(format!("{}: use a source path, or an inline template in template mode without source overrides", file.id));
            }
            for source in file.source_paths() {
                if !valid_source(source) {
                    issues.push(format!(
                        "The source for {:?} is not an allowed path. Use a path inside the repository without '..' or reserved names.",
                        file.id
                    ));
                }
            }
            if !valid_target(&file.target) {
                issues.push(format!(
                    "The destination for {:?} is not an allowed path. Use a full path or start it with ~/ and leave out '..'.",
                    file.id
                ));
            }
            for other in targets.insert(&file.target, &file.id) {
                issues.push(format!("conflicting destinations: {other} and {}", file.id));
            }
            issues.extend(crate::generated::input_issues(file));
            if let Some(permissions) = &file.permissions {
                let valid = permissions.len() == 4
                    && permissions.starts_with('0')
                    && permissions.bytes().all(|b| (b'0'..=b'7').contains(&b));
                if !valid {
                    issues.push(format!(
                        "Permissions for {:?} are not in the right format. Use four digits from 0 to 7, starting with 0.",
                        file.id
                    ));
                }
                if file.mode == FileMode::Link {
                    issues.push(format!(
                        "{}: permissions are not supported for link mode",
                        file.id
                    ));
                }
                if file.mode == FileMode::Secret && permissions != "0600" {
                    issues.push(format!("{}: secret permissions must be 0600", file.id));
                }
            }
        }
        let mut secret_ids = BTreeSet::new();
        for secret in &self.secrets {
            if !valid_secret_id(&secret.id) {
                issues.push("Enter a secret ID of up to 100 characters. Start with a letter or number. Use letters, numbers, dots, dashes, or underscores. Avoid reserved file names and trailing dots.".into());
            } else if !secret_ids.insert(secret.id.to_ascii_lowercase()) {
                issues.push(format!("Duplicate secret ID: {}", secret.id));
            }
            if !secret.target.starts_with("~") || !valid_target(&secret.target) {
                issues.push(format!(
                    "The destination for secret {:?} is not an allowed path. Use a path that starts with ~/ and leave out '..'.",
                    secret.id
                ));
            }
            for other in targets.insert(&secret.target, &secret.id) {
                issues.push(format!(
                    "Conflicting destinations: {other} and {}",
                    secret.id
                ));
            }
        }
        let file_ids: BTreeSet<_> = self
            .files
            .iter()
            .filter(|f| f.mode != FileMode::Secret)
            .map(|f| f.id.as_str())
            .collect();
        check_names(
            "script IDs",
            &self
                .scripts
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>(),
            &mut issues,
        );
        for script in &self.scripts {
            issues.extend(script.issues());
            if self.files.iter().any(|f| {
                f.source_paths().any(|source| {
                    paths_overlap(source, &script.source)
                        || script
                            .inputs
                            .iter()
                            .any(|input| paths_overlap(source, input))
                })
            }) {
                issues.push(format!(
                    "{}: script source overlaps a managed file source.",
                    script.id
                ));
            }
            check_profiles(&script.id, &script.profiles, &known, true, &mut issues);
            check_references(&script.id, &script.requires, &tool_ids, &mut issues);
            check_references(&script.id, &script.requires_files, &file_ids, &mut issues);
        }
        if let Err(error) = crate::scripts::validate_graph(&self.scripts) {
            issues.push(error.to_string());
        }
        // Runtime dependencies may differ by platform; do not combine mutually exclusive edges.
        for platform in [Platform::Macos, Platform::Linux] {
            let all: BTreeSet<_> = tool_ids.iter().map(|s| (*s).to_owned()).collect();
            if let Err(e) = self.order(platform, &all) {
                issues.push(e.to_string());
            }
        }
        if issues.is_empty() {
            Ok(())
        } else {
            Err(Error::Validation(issues))
        }
    }

    pub fn active_profiles(
        &self,
        host: &HostContext,
        local: &[String],
    ) -> Result<BTreeSet<String>> {
        self.profiles.resolve(host.platform, local)
    }

    /// Checks effective-platform definitions, inactive dependencies and expanded target collisions.
    /// Provider and source inspection run in the discovery path.
    pub fn validate_for_host(
        &self,
        host: &HostContext,
        local: &[String],
        repository: Option<&Path>,
    ) -> Result<BTreeSet<String>> {
        let active = self.active_profiles(host, local)?;
        self.validate_selection(host, &active, repository)?;
        Ok(active)
    }

    pub fn validate_selection(
        &self,
        host: &HostContext,
        active: &BTreeSet<String>,
        repository: Option<&Path>,
    ) -> Result<Vec<String>> {
        let order = self.dependency_order(host.platform, active)?;
        let selected_tools = order.iter().map(String::as_str).collect();
        self.validate_file_targets(host, active, repository, Some(&selected_tools))?;
        Ok(order)
    }

    pub(crate) fn validate_file_targets(
        &self,
        host: &HostContext,
        active: &BTreeSet<String>,
        repository: Option<&Path>,
        selected_tools: Option<&BTreeSet<&str>>,
    ) -> Result<()> {
        self.validate_secret_targets(host, repository)?;
        let mut targets = DestinationIndex::new();
        for file in self.files.iter().filter(|f| selected(&f.profiles, active)) {
            for dependency in &file.requires {
                if selected_tools.is_some_and(|tools| !tools.contains(dependency.as_str())) {
                    return Err(Error::Invalid(format!(
                        "File {:?} needs tool {dependency:?}, but that tool is inactive. Check the active profiles for the file and tool.",
                        file.id
                    )));
                }
            }
            let path = host.target_path(&file.target, repository)?;
            if let Some(other) = targets.insert(&path, &file.id).next() {
                return Err(Error::Invalid(format!(
                    "conflicting expanded destinations: {other} and {}",
                    file.id
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn validate_secret_targets(
        &self,
        host: &HostContext,
        repository: Option<&Path>,
    ) -> Result<()> {
        for secret in &self.secrets {
            self.secret_target(host, repository, secret)?;
        }
        Ok(())
    }

    pub(crate) fn secret_target(
        &self,
        host: &HostContext,
        repository: Option<&Path>,
        secret: &SecretEntry,
    ) -> Result<PathBuf> {
        let path = host.target_path(&secret.target, repository)?;
        for file in &self.files {
            let ordinary = host.target_path(&file.target, repository);
            if ordinary.is_ok_and(|ordinary| paths_overlap(&path, &ordinary)) {
                return Err(Error::Invalid(format!(
                    "Conflicting destinations: {} and {}",
                    file.id, secret.id
                )));
            }
        }
        Ok(path)
    }

    pub fn profile_rows(
        &self,
        host: &HostContext,
        repository: Option<&Path>,
        temporary: &[String],
    ) -> Result<Vec<crate::profiles::Row>> {
        crate::local::LocalConfig::load(host)?.profile_rows(
            &self.profiles,
            host.platform,
            repository,
            temporary,
        )
    }

    pub fn validate_local_selection(
        &self,
        host: &HostContext,
        temporary: &[String],
        repository: Option<&Path>,
    ) -> Result<BTreeSet<String>> {
        let active = crate::profiles::active(&self.profile_rows(host, repository, temporary)?);
        self.validate_selection(host, &active, repository)?;
        Ok(active)
    }

    pub fn dependency_order(
        &self,
        platform: Platform,
        active: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        self.validate()?;
        if !active.contains("base") || !active.is_subset(&self.profiles.known()) {
            return Err(Error::Invalid(
                "dependency ordering requires resolved, known profiles including base".into(),
            ));
        }
        let ids: BTreeSet<_> = self
            .tools
            .iter()
            .filter(|t| selected(&t.profiles, active))
            .map(|t| t.id.clone())
            .collect();
        for tool in self.tools.iter().filter(|t| ids.contains(&t.id)) {
            for dependency in self.dependencies(tool, platform) {
                if !ids.contains(dependency) {
                    return Err(Error::Invalid(format!(
                        "{}: required tool {dependency} is inactive",
                        tool.id
                    )));
                }
            }
        }
        self.order(platform, &ids)
    }

    pub(crate) fn dependencies<'a>(
        &'a self,
        tool: &'a Tool,
        _platform: Platform,
    ) -> BTreeSet<&'a str> {
        tool.requires.iter().map(String::as_str).collect()
    }

    pub(crate) fn order(
        &self,
        platform: Platform,
        selected_ids: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        let mut remaining: BTreeMap<_, BTreeSet<_>> = self
            .tools
            .iter()
            .filter(|t| selected_ids.contains(&t.id))
            .map(|t| {
                (
                    t.id.clone(),
                    self.dependencies(t, platform)
                        .into_iter()
                        .filter(|d| selected_ids.contains(*d))
                        .map(str::to_owned)
                        .collect(),
                )
            })
            .collect();
        let mut ordered = vec![];
        while !remaining.is_empty() {
            let next = remaining
                .iter()
                .find(|(_, deps)| deps.is_empty())
                .map(|(id, _)| id.clone())
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "Some tools have circular requirements on {platform:?}. Remove a requirement that creates the loop."
                    ))
                })?;
            remaining.remove(&next);
            for deps in remaining.values_mut() {
                deps.remove(&next);
            }
            ordered.push(next);
        }
        Ok(ordered)
    }
}

fn check_names(label: &str, values: &[String], issues: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for value in values {
        if !seen.insert(value) {
            issues.push(format!("duplicate {label}: {value}"));
        }
    }
}

fn check_profiles(
    label: &str,
    values: &[String],
    known: &BTreeSet<String>,
    nonempty: bool,
    issues: &mut Vec<String>,
) {
    check_names(&format!("profiles in {label}"), values, issues);
    if nonempty && values.is_empty() {
        issues.push(format!("{label}: profiles cannot be empty; omit for base"));
    }
    for value in values {
        if !known.contains(value) {
            issues.push(format!(
                "{label}: unknown profile {value}. Use a declared profile or remove the name."
            ));
        }
    }
}

fn check_references(
    label: &str,
    values: &[String],
    known: &BTreeSet<&str>,
    issues: &mut Vec<String>,
) {
    check_names(&format!("dependencies in {label}"), values, issues);
    for value in values {
        if !known.contains(value.as_str()) {
            issues.push(format!(
                "{label}: unknown required tool {value}. Use a declared tool ID."
            ));
        }
    }
}

pub(crate) fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.as_bytes()[0].is_ascii_alphanumeric()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(crate) fn valid_secret_id(id: &str) -> bool {
    let stem = id
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    identifier(id)
        && id.len() <= 100
        && !id.ends_with('.')
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}
fn safe_components(path: &Path) -> bool {
    path.to_str().is_some_and(|s| {
        !s.is_empty()
            && !s.chars().any(char::is_control)
            && !s.split('/').any(|c| c == ".." || c == ".")
    })
}

pub(crate) fn valid_source(path: &Path) -> bool {
    safe_components(path)
        && !path.is_absolute()
        && !path.starts_with("~")
        && !path.components().any(|c| c.as_os_str() == ".git")
        && path != Path::new("dort.toml")
        && path != Path::new("recipients.toml")
        && !path
            .components()
            .next()
            .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case("secrets"))
}

pub(crate) fn valid_target(path: &Path) -> bool {
    safe_components(path)
        && (path.is_absolute() || path.starts_with("~"))
        && path
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .count()
            > usize::from(path.starts_with("~"))
}

pub(crate) fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

struct DestinationIndex<'a> {
    nodes: Vec<DestinationNode<'a>>,
    declarations: usize,
}

#[derive(Default)]
struct DestinationNode<'a> {
    children: BTreeMap<OsString, usize>,
    declarations: Vec<(usize, &'a str)>,
}

impl<'a> DestinationIndex<'a> {
    fn new() -> Self {
        Self {
            nodes: vec![DestinationNode::default()],
            declarations: 0,
        }
    }

    fn insert(&mut self, path: &Path, id: &'a str) -> impl Iterator<Item = &'a str> {
        let mut matches = Vec::new();
        let mut node = 0;
        for part in path.components() {
            matches.extend_from_slice(&self.nodes[node].declarations);
            let part = part.as_os_str();
            node = if let Some(&child) = self.nodes[node].children.get(part) {
                child
            } else {
                let child = self.nodes.len();
                self.nodes[node].children.insert(part.to_owned(), child);
                self.nodes.push(DestinationNode::default());
                child
            };
        }

        matches.extend_from_slice(&self.nodes[node].declarations);
        let mut descendants: Vec<_> = self.nodes[node].children.values().copied().collect();
        while let Some(child) = descendants.pop() {
            matches.extend_from_slice(&self.nodes[child].declarations);
            descendants.extend(self.nodes[child].children.values().copied());
        }
        self.nodes[node].declarations.push((self.declarations, id));
        self.declarations += 1;

        matches.sort_unstable_by_key(|(order, _)| *order);
        matches.into_iter().map(|(_, id)| id)
    }
}

fn validate_install(spec: &InstallSpec) -> std::result::Result<(), String> {
    let plain = |s: &str| identifier(s) && !s.contains("..");
    let valid_package = match spec.provider {
        Provider::Brew => spec.package.split('/').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+@".contains(&b))
                && !p.starts_with('-')
                && !p.contains("..")
        }),
        Provider::Npm => {
            if let Some(scoped) = spec.package.strip_prefix('@') {
                scoped
                    .split_once('/')
                    .is_some_and(|(scope, name)| plain(scope) && plain(name))
            } else {
                plain(&spec.package)
            }
        }
    };
    if !valid_package {
        return Err("invalid provider package identifier".into());
    }
    if spec.provider != Provider::Npm && spec.runtime_tool.is_some() {
        return Err("runtime_tool is only valid for npm".into());
    }
    VersionPolicy::parse(spec.provider, spec.version.as_deref())
        .map_err(|problem| problem.to_string())?;
    Ok(())
}
