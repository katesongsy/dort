//! Ordered environment reviews, execution, and local run records.
use crate::{
    Error, Manifest, Result, adoption,
    context::HostContext,
    journal,
    local::LocalConfig,
    model::Provider,
    observation::{self, Entry, Kind},
    planner, profiles,
    state::{PrivateDir, WriterLock},
    tools::{
        VersionMatch, VersionPolicy, inspection, install, planning, validate_tool_search_dirs,
    },
};
mod run;
mod script_phase;
pub use run::{AbandonApproval, AbandonPreview, Approval, Run, RunDisplayRow, StepEvent};
pub use script_phase::ScriptContext;
use script_phase::ScriptPlan;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const MAX_STEPS: usize = 128;

fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid(reason.into())
}
fn digest(data: &impl Serialize) -> Result<String> {
    Ok(journal::digest(adoption::canonical(data)?.as_bytes()))
}

#[derive(Clone)]
struct Catalog {
    scope: install::npm::Catalog,
    programs: Vec<Entry>,
    report: inspection::Report,
}

/// Package observations scoped to a single environment, held in memory.
#[derive(Clone)]
pub struct Check {
    input: String,
    repository_scope: String,
    generation: String,
    dirs: Vec<PathBuf>,
    catalogs: Vec<Catalog>,
}

struct Inputs {
    manifest: Manifest,
    files: planner::Snapshot,
    stamp: String,
    repository_id: String,
}
impl Inputs {
    fn read(host: &HostContext, root: &Path, temporary: &[String]) -> Result<Self> {
        let (config, local) = LocalConfig::load_bound(host)?;
        let repository_id = config
            .repositories
            .iter()
            .find(|(_, record)| record.root == root)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        let files = planner::observe_environment(host, root, temporary)?;
        let (manifest, entry) = observation::read_manifest(&root.join("dort.toml"))?;
        if !same(&entry, &files.manifest)
            || !adoption::same(&local, &LocalConfig::load_bound(host)?.1, true)
        {
            return Err(invalid(
                "Manifest or profile choices changed. Review again.",
            ));
        }
        let stamp = digest(&(
            host,
            &repository_id,
            entry.stable_parents(),
            local.stable_parents(),
            &files.profiles,
            temporary,
        ))?;
        Ok(Self {
            manifest,
            files,
            stamp,
            repository_id,
        })
    }
}
fn same(a: &Entry, b: &Entry) -> bool {
    a.path == b.path
        && adoption::same(a, b, true)
        && a.parents.len() == b.parents.len()
        && a.parents.iter().zip(&b.parents).all(|(a, b)| {
            a.path == b.path && adoption::parent_identity(&a.fingerprint, &b.fingerprint)
        })
}
fn directory(host: &HostContext, id: &str, create: bool) -> Result<Option<PrivateDir>> {
    let path = crate::local::repository_state_path(host, id)?.join("environment");
    PrivateDir::open(&path, create)
}
fn read<T: for<'a> Deserialize<'a>>(dir: &PrivateDir, name: &str) -> Result<Option<T>> {
    if observation::inspect(&dir.path.join(name), false)?.kind == Kind::Missing {
        return Ok(None);
    }
    let bytes = journal::read_bytes(dir, name)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("Cannot read the saved environment record."))
}
fn save(dir: &PrivateDir, name: &str, value: &impl Serialize) -> Result<()> {
    let text = journal::encode(value)?;
    if text.len() > 4 * 1024 * 1024 {
        return Err(invalid(
            "Environment record is too large. Choose fewer profiles.",
        ));
    }
    dir.replace(name, &text)
}
fn programs(scope: &install::npm::Catalog) -> Result<Vec<Entry>> {
    std::iter::once(&scope.executable)
        .chain(scope.npm_binding.as_ref().map(|n| &n.npm_cli))
        .map(|p| observation::inspect(p, false).map(Entry::stable_parents))
        .collect()
}
impl Catalog {
    fn current(&self) -> bool {
        self.report.description.brew_current()
            && self
                .report
                .description
                .npm_identity
                .as_ref()
                .is_none_or(|expected| {
                    self.scope.npm_binding.as_ref().is_some_and(|binding| {
                        crate::tools::npm_runtime::Identity::observe(binding)
                            .is_ok_and(|now| expected.matches_saved(&now))
                    })
                })
            && programs(&self.scope).is_ok_and(|now| {
                now.len() == self.programs.len()
                    && now.iter().zip(&self.programs).all(|(a, b)| same(a, b))
            })
    }
}

/// Supplies only observed package metadata, not an executable approval.
pub fn observe_check(
    host: &HostContext,
    root: &Path,
    temporary: &[String],
    dirs: Vec<PathBuf>,
    reports: impl IntoIterator<Item = (BTreeSet<String>, inspection::Report)>,
    still_current: impl FnOnce() -> Result<()>,
) -> Result<Check> {
    let input = Inputs::read(host, root, temporary)?;
    validate_tool_search_dirs(&dirs)?;
    let mut catalogs = vec![];
    for (tools, report) in reports {
        let d = &report.description;
        if d.home != host.home || tools.is_empty() || catalogs.len() >= 16 {
            return Err(invalid("Invalid environment check scope."));
        }
        let scope = install::npm::Catalog {
            query: d.query,
            executable: d.physical_executable().to_owned(),
            search_dirs: d.trusted_search_path.clone(),
            npm_binding: d.npm_binding.clone(),
            tools,
        };
        scope.unbound_preview(&host.home)?;
        catalogs.push(Catalog {
            programs: programs(&scope)?,
            scope,
            report,
        });
    }
    still_current()?;
    Ok(Check {
        input: input.stamp,
        repository_scope: digest(&(host, root))?,
        generation: adoption::transaction_id(),
        dirs,
        catalogs,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Item {
    Tool(String),
    File(String),
    Script(String),
}
impl Item {
    fn id(&self) -> &str {
        match self {
            Self::Tool(id) | Self::File(id) | Self::Script(id) => id,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Detail {
    Tool {
        provider: Provider,
        package: String,
        destination: Option<PathBuf>,
        version: Option<String>,
        command: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_path_hint: Option<String>,
    },
    File {
        source: Option<PathBuf>,
        destination: PathBuf,
        effects: Vec<planner::Effect>,
    },
}
#[derive(Serialize)]
struct Row {
    item: Item,
    requires: Vec<String>,
    detail: Detail,
    status: &'static str,
    blockers: Vec<String>,
}
struct PreparedRow {
    row: Row,
    install: Option<install::Preview>,
    proof: Option<String>,
    file: Option<planner::FileSnapshot>,
}
struct Plan {
    rows: Vec<PreparedRow>,
    check: Option<Check>,
    input: Inputs,
    tool_facts: crate::scripts::ToolFacts,
}
impl Plan {
    fn from_check(host: &HostContext, input: Inputs, check: Option<&Check>) -> Result<Self> {
        let check = check.filter(|check| check.input == input.stamp);
        let active = &input.files.active_profiles;
        let mut reports = vec![];
        let mut catalogs = BTreeMap::new();
        let mut observed = planning::Observations::default();
        if let Some(check) = check {
            for catalog in check.catalogs.iter().filter(|c| c.current()) {
                catalogs.extend(
                    catalog
                        .scope
                        .tools
                        .iter()
                        .cloned()
                        .map(|id| (id, reports.len())),
                );
                reports.push(catalog);
            }
            observed.catalogs = catalogs
                .iter()
                .map(|(id, idx)| (id.clone(), &reports[*idx].report))
                .collect();
        }
        let mut rows: Vec<PreparedRow> = vec![];
        let tool_plan = planning::plan(&input.manifest, host.platform, active, &observed)?;
        let tool_facts = if input
            .manifest
            .scripts
            .iter()
            .any(|script| script.policy == crate::scripts::Policy::OnChange)
        {
            crate::scripts::verified_tool_facts(&tool_plan.rows)
        } else {
            Default::default()
        };
        for tool in &tool_plan.rows {
            let declaration = tool.declaration.as_ref().expect("declared tool");
            let scope = catalogs.get(&tool.id).map(|idx| &reports[*idx].scope);
            let destination = scope.and_then(|scope| match &scope.npm_binding {
                Some(npm) => Some(npm.prefix.clone()),
                None => install::brew::prefix_hint(&scope.executable),
            });
            let mut row = Row {
                item: Item::Tool(tool.id.clone()),
                requires: tool.dependencies.clone(),
                detail: Detail::Tool {
                    provider: declaration.provider,
                    package: declaration.package.clone(),
                    destination,
                    version: None,
                    command: None,
                    command_path_hint: None,
                },
                status: "Blocked",
                blockers: vec![],
            };
            for dependency in &tool.dependencies {
                let advice = dependency_block(&rows, &input.manifest, dependency);
                row.blockers.extend(advice);
            }
            let mut installation = None;
            let mut proof = None;
            if row.blockers.is_empty() {
                match &tool.package {
                    finding @ (planning::PackageFinding::NotObserved | planning::PackageFinding::Unavailable { .. }) => {
                        row.status = "Unknown";
                        if declaration.provider == Provider::Npm && scope.is_none() {
                            row.blockers.push("Dort could not check this npm package with the current Node and npm settings. Choose Node and an npm install location in Tools / Settings, then run Environment check. If Node is missing, review its installation in Tools first.".into());
                        } else if matches!(finding, planning::PackageFinding::NotObserved) {
                            row.blockers.push("This package has not been checked for this plan. Run Environment check, then review the plan again.".into());
                        } else {
                            row.blockers.push("The package manager could not check this package. Review the check result and Tools / Settings, then run Environment check again.".into());
                        }
                    }
                    planning::PackageFinding::Present { versions } => {
                        let matching: Vec<_> = versions.iter().filter(|v| v.policy_match == VersionMatch::Satisfied).map(|v| v.version.as_str()).collect();
                        if matching.is_empty() {
                            row.blockers.push("The installed version does not match the version set in Dort, or Dort could not verify it. Set the version in Tools or install the required version separately, then run Environment check.".into());
                        } else {
                            row.status = "Already correct";
                            if let Detail::Tool { version, .. } = &mut row.detail {
                                *version = Some(matching.join(", "));
                            }
                            proof = Some(digest(&(&tool.id, &matching))?);
                        }
                    }
                    planning::PackageFinding::Absent => match prepare_install(host, &input, check, &tool_plan.rows, tool, &reports, &catalogs) {
                        Ok(p) => {
                            row.status = "Install";
                            if let Detail::Tool { command, version, command_path_hint, .. } = &mut row.detail {
                                let review = p.review();
                                *command_path_hint = review.command_path_hint;
                                *command = Some(std::iter::once(review.installer.display().to_string()).chain(review.arguments).collect());
                                *version = Some(review.scope.version.clone());
                            }
                            installation = Some(p);
                        }
                        Err(error) => row.blockers.push(error.to_string()),
                    },
                    _ => row.blockers.push("Dort could not confirm which package the manager reported. Review the package name in Tools, then run Environment check.".into()),
                }
            }
            rows.push(PreparedRow {
                row,
                install: installation,
                proof,
                file: None,
            });
        }
        let files = planner::plan_environment(input.files.clone());
        for (file, proposed) in files.inputs.files.into_iter().zip(files.files) {
            let mut blockers = proposed.blockers;
            for dependency in &file.mapping.requires {
                blockers.extend(dependency_block(&rows, &input.manifest, dependency));
            }
            let status = if !blockers.is_empty() {
                "Blocked"
            } else if matches!(proposed.outcome, planner::Outcome::NoOp) {
                "Already correct"
            } else {
                "Link"
            };
            let proof = if status == "Already correct" {
                Some(digest(&(
                    file.source.clone().map(Entry::stable_parents),
                    file.destination.clone().map(Entry::stable_parents),
                ))?)
            } else {
                None
            };
            rows.push(PreparedRow {
                row: Row {
                    item: Item::File(file.mapping.id.clone()),
                    requires: file.mapping.requires.clone(),
                    detail: Detail::File {
                        source: file.source_path.clone(),
                        destination: file.target_path.clone(),
                        effects: proposed.effects,
                    },
                    status,
                    blockers,
                },
                install: None,
                proof,
                file: Some(file),
            });
        }
        if rows.len() > MAX_STEPS {
            return Err(invalid(
                "Too many environment steps. Choose fewer profiles.",
            ));
        }
        Ok(Self {
            rows,
            check: check.cloned(),
            input,
            tool_facts,
        })
    }
}

fn dependency_block(rows: &[PreparedRow], manifest: &Manifest, tool: &str) -> Option<String> {
    match rows.iter().find(|r| r.row.item == Item::Tool(tool.into())) {
        Some(row) if row.row.blockers.is_empty() => None,
        Some(_) => Some(format!(
            "Required tool {tool} is not ready. See that tool's row for the reason and next step."
        )),
        None => Some(format!(
            "Required tool {tool} is not selected. In Profiles, enable one of these profiles: {}.",
            manifest
                .tools
                .iter()
                .find(|t| t.id == tool)
                .map(|t| t.profiles.join(", "))
                .unwrap_or_default()
        )),
    }
}

fn prepare_install(
    host: &HostContext,
    input: &Inputs,
    check: Option<&Check>,
    rows: &[planning::Row],
    tool: &planning::Row,
    reports: &[&Catalog],
    bindings: &BTreeMap<String, usize>,
) -> Result<install::Preview> {
    let check = check.ok_or_else(|| invalid("Run Environment check first."))?;
    let mut ids = BTreeSet::new();
    let mut pending = vec![tool.id.clone()];
    let mut groups = BTreeMap::<usize, BTreeSet<String>>::new();
    while let Some(id) = pending.pop() {
        if !ids.insert(id.clone()) {
            continue;
        }
        let row = rows
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| invalid("A required tool is off."))?;
        pending.extend(row.dependencies.clone());
        groups
            .entry(
                *bindings
                    .get(&id)
                    .ok_or_else(|| invalid("Run Environment check for all required tools."))?,
            )
            .or_default()
            .insert(id);
    }
    let own = &reports[bindings[&tool.id]].scope;
    let request = install::Request {
        repository: input.files.repository.clone(),
        profiles: input.files.temporary_profiles.clone(),
        tool: tool.id.clone(),
        executable: own.executable.clone(),
        search_dirs: own.search_dirs.clone(),
        tool_search_dirs: check.dirs.clone(),
        bound_tools: ids,
    };
    let catalogs = groups
        .iter()
        .map(|(idx, ids)| {
            let mut scope = reports[*idx].scope.clone();
            scope.tools = ids.clone();
            scope
        })
        .collect::<Vec<_>>();
    let observations = groups
        .keys()
        .map(|idx| &reports[*idx].report)
        .collect::<Vec<_>>();
    if let Some(binding) = &own.npm_binding {
        install::npm::prepare_environment(
            host,
            request,
            install::npm::Scope {
                binding: binding.clone(),
                catalogs,
            },
            &observations,
        )
    } else {
        let prefix = install::brew::prefix_hint(&own.executable)
            .ok_or_else(|| invalid("Unknown Homebrew install destination."))?;
        let repository = own
            .executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| invalid("Unknown Homebrew install destination."))?
            .to_owned();
        let policy: VersionPolicy = tool
            .declaration
            .as_ref()
            .expect("declared tool")
            .policy
            .clone();
        install::brew::prepare_environment(
            host,
            request,
            install::brew::Scope {
                repository,
                cellar: prefix.join("Cellar"),
                prefix,
                policy,
                catalogs,
            },
            &observations,
        )
    }
}

pub struct Preview {
    plan: Plan,
    previous: Option<Run>,
    resume: bool,
    blockers: Vec<String>,
    scripts: ScriptPlan,
}

#[derive(Serialize)]
pub struct Review<'a> {
    repository: &'a Path,
    profiles: &'a [profiles::Row],
    rows: Vec<&'a Row>,
    inactive_links: &'a [planner::InactiveLink],
    last_run: Option<&'a Run>,
    resume: bool,
    blockers: &'a [String],
    checks: Vec<inspection::Description>,
    warning: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<script_phase::ScriptRow<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script_review: Option<&'a crate::scripts::Review>,
}

const WARNING: &str = "Package managers may change caches and install dependencies. Dort stops on failure and does not roll back packages.";

impl Preview {
    pub fn prepare(
        host: &HostContext,
        root: &Path,
        temporary: &[String],
        resume: bool,
        check: Option<&Check>,
    ) -> Result<Self> {
        Self::prepare_with_scripts(host, root, temporary, resume, check, None)
    }

    pub fn prepare_with_scripts(
        host: &HostContext,
        root: &Path,
        temporary: &[String],
        resume: bool,
        check: Option<&Check>,
        context: Option<&ScriptContext>,
    ) -> Result<Self> {
        let plan = Plan::from_check(host, Inputs::read(host, root, temporary)?, check)?;
        let scripts = ScriptPlan::prepare(host, &plan, context)?;
        if plan.rows.len() + scripts.active_ids().len() > MAX_STEPS {
            return Err(invalid(
                "Too many environment steps. Choose fewer profiles.",
            ));
        }
        let previous = directory(host, &plan.input.repository_id, false)?
            .map(|dir| read::<Run>(&dir, "run.json"))
            .transpose()?
            .flatten();
        let mut blockers = vec![];
        match (&previous, resume) {
            (None, true) => blockers.push(
                "There is no saved environment run to resume. Review a new environment plan."
                    .into(),
            ),
            (Some(run), true) => blockers.extend(run.review_resume(&plan, &scripts)),
            (Some(run), false) if run.unfinished() => {
                blockers.push("The previous environment run did not finish. Choose Review resume to continue or Review abandon to start over.".into());
            }
            _ => (),
        }
        if plan
            .rows
            .iter()
            .any(|row| matches!(row.row.item, Item::Tool(_)))
            && previous
                .as_ref()
                .is_some_and(|run| run.needs_check_after_abandonment(plan.check.as_ref()))
        {
            blockers.push("The last tool check cannot be reused after an abandoned run. Run Environment check again before reviewing tools in a new plan.".into());
        }
        Ok(Self {
            plan,
            previous,
            resume,
            blockers,
            scripts,
        })
    }

    pub fn scope(&self) -> (&Path, &BTreeSet<String>) {
        (
            &self.plan.input.files.repository,
            &self.plan.input.files.active_profiles,
        )
    }

    pub fn is_resume(&self) -> bool {
        self.resume
    }

    pub fn has_tools(&self) -> bool {
        self.plan
            .rows
            .iter()
            .any(|row| matches!(row.row.item, Item::Tool(_)))
    }

    pub fn blocked_by_unfinished_run(&self) -> bool {
        !self.resume && self.previous.as_ref().is_some_and(Run::unfinished)
    }

    pub fn can_review_abandon(&self) -> bool {
        self.previous.as_ref().is_some_and(Run::unfinished) && self.blocked()
    }

    pub fn blocked(&self) -> bool {
        !self.blockers.is_empty() || self.plan.rows.iter().any(|r| !r.row.blockers.is_empty())
    }

    pub fn review(&self) -> Review<'_> {
        Review {
            repository: &self.plan.input.files.repository,
            profiles: &self.plan.input.files.profiles,
            rows: self.plan.rows.iter().map(|r| &r.row).collect(),
            inactive_links: &self.plan.input.files.inactive_links,
            last_run: self.previous.as_ref(),
            resume: self.resume,
            blockers: &self.blockers,
            checks: self
                .plan
                .check
                .iter()
                .flat_map(|check| &check.catalogs)
                .map(|catalog| catalog.report.description.clone())
                .collect(),
            warning: WARNING,
            scripts: self.scripts.rows(),
            script_review: self.scripts.review(),
        }
    }

    pub fn human(&self) -> String {
        use std::fmt::Write;
        let mut text = format!(
            "{}\nRepository: {:?}\n",
            if self.resume {
                "Review environment resume"
            } else {
                "Environment plan"
            },
            self.plan.input.files.repository
        );
        for profile in &self.plan.input.files.profiles {
            let _ = writeln!(text, "Profile {}", profile.label());
        }
        for blocker in &self.blockers {
            let _ = writeln!(text, "\nBlocked: {blocker}");
        }
        if self.plan.rows.is_empty() && self.scripts.rows().is_empty() {
            text.push_str("\nNo tools, files, or scripts are selected for this plan. Review the active profiles or add items in Tools, Files, or Scripts.\n");
        }
        if self.has_script_review() {
            text.push_str(&self.scripts.human());
        }
        for (i, row) in self.plan.rows.iter().map(|p| &p.row).enumerate() {
            let _ = writeln!(text, "\n{}. {}: {}", i + 1, row.item.id(), row.status);
            if !row.requires.is_empty() {
                let _ = writeln!(text, "   Requires: {}", row.requires.join(", "));
            }
            match &row.detail {
                Detail::Tool {
                    provider,
                    package,
                    destination,
                    version,
                    command,
                    command_path_hint,
                } => {
                    let _ = writeln!(
                        text,
                        "   {provider:?} package: {package}\n   Destination: {}",
                        destination
                            .as_ref()
                            .map_or("Unknown".into(), |p| format!("{p:?}"))
                    );
                    if let Some(version) = version {
                        let _ = writeln!(text, "   Version: {version}");
                    }
                    if let Some(args) = command {
                        let _ = writeln!(text, "   Run: {args:?}");
                    }
                    if let Some(hint) = command_path_hint {
                        let _ = writeln!(text, "   {hint}");
                    }
                }
                Detail::File {
                    source,
                    destination,
                    effects,
                } => {
                    if let Some(source) = source {
                        let _ = writeln!(text, "   Source: {source:?}");
                    } else {
                        let _ = writeln!(text, "   Template: Inline in dort.toml");
                    }
                    let _ = writeln!(text, "   Target: {destination:?}");
                    for effect in effects {
                        let _ = writeln!(text, "   {effect:?}");
                    }
                }
            }
            for blocker in &row.blockers {
                let _ = writeln!(text, "   Blocked: {blocker}");
            }
        }
        for link in &self.plan.input.files.inactive_links {
            let _ = writeln!(
                text,
                "\n{}: No longer selected. Keep {:?} in place.",
                link.id, link.target
            );
        }
        if !self.has_script_review() {
            text.push_str(&self.scripts.human());
        }
        if let Some(run) = &self.previous {
            let _ = writeln!(text, "\n{}", run.human());
        }
        if !self.review().checks.is_empty() {
            let _ = writeln!(text, "\nFresh checks before continuing:");
            for check in self.review().checks {
                let _ = writeln!(text, "   {:?} {:?}", check.executable, check.arguments);
            }
            let _ = writeln!(text, "\n{WARNING}");
        }
        text
    }

    pub fn approve(self) -> Result<Approval> {
        if self.blocked() {
            return Err(invalid(
                "The environment plan has items that cannot continue. Follow the advice beside each blocked item, then review the plan again.",
            ));
        }
        Ok(Approval::new(self, false))
    }

    /// Status-only script report for Environment check.
    pub fn script_rows(&self) -> impl Serialize + '_ {
        self.scripts.rows()
    }
    pub fn script_summary(&self) -> String {
        self.scripts
            .rows()
            .iter()
            .map(|row| row.human())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// True only when the current plan contains an actual ready script review.
    pub fn has_script_review(&self) -> bool {
        self.scripts.review().is_some()
    }

    pub fn scripts_blocked(&self) -> bool {
        self.scripts.blocked()
    }

    pub fn has_on_change_scripts(&self) -> bool {
        !self.scripts.active_ids().is_empty()
    }

    /// Frontends call this only after a dedicated affirmative script review.
    pub fn approve_script(self) -> Result<Approval> {
        if self.blocked() || !self.has_script_review() {
            return Err(invalid(
                "No ready script to approve. Review the environment again.",
            ));
        }
        Ok(Approval::new(self, true))
    }

    fn binding(&self) -> Result<String> {
        digest(&(
            &self.plan.input.stamp,
            &self.previous,
            self.scripts.binding()?,
            self.plan.check.as_ref().map(|check| &check.generation),
            self.plan
                .rows
                .iter()
                .map(PreparedRow::step)
                .collect::<Result<Vec<_>>>()?,
        ))
    }
}
