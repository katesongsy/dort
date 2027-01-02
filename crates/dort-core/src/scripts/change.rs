//! Stable change evidence and dependency-first script selection.
use super::*;
use crate::tools::{VersionMatch, planning};

pub type ToolFacts = BTreeMap<String, String>;

/// Observe only installed claims already verified by Dort's provider checks.
/// Include the provider identity, observed versions and transitive dependencies.
pub fn verified_tool_facts(rows: &[planning::Row]) -> ToolFacts {
    let mut facts = BTreeMap::new();
    for row in rows {
        let Some(scope) = &row.catalog_scope else {
            continue;
        };
        let Some(declaration) = &row.declaration else {
            continue;
        };
        if !row.blockers.is_empty() {
            continue;
        }
        let planning::PackageFinding::Present { versions } = &row.package else {
            continue;
        };
        let versions: BTreeSet<_> = versions
            .iter()
            .filter(|v| v.policy_match == VersionMatch::Satisfied)
            .map(|v| v.version.as_str())
            .collect();
        if versions.is_empty() {
            continue;
        }
        let Some(dependencies) = row
            .dependencies
            .iter()
            .map(|id| facts.get(id).map(|fact| (id, fact)))
            .collect::<Option<BTreeMap<_, _>>>()
        else {
            continue;
        };
        let Some(programs) = std::iter::once(&scope.executable)
            .chain(scope.npm_binding.as_ref().map(|n| &n.npm_cli))
            .map(|path| {
                observation::inspect(path, false)
                    .ok()
                    .filter(|e| e.kind == Kind::Regular)
                    .map(Entry::stable_parents)
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if let Ok(bytes) = serde_json::to_vec(&(
            &row.id,
            declaration,
            scope,
            versions,
            dependencies,
            programs,
        )) {
            facts.insert(row.id.clone(), crate::journal::digest(&bytes));
        }
    }
    facts
}

fn hash(value: &impl Serialize) -> Result<String> {
    Ok(crate::journal::digest(&serde_json::to_vec(value).map_err(
        |_| invalid("Could not encode script change evidence."),
    )?))
}
pub(super) fn fingerprint(
    preview: &Preview,
    tools: &ToolFacts,
    after: &BTreeMap<String, String>,
) -> Result<String> {
    let review = preview.review();
    let d = &review.declaration;
    let required_tools = d
        .requires
        .iter()
        .map(|id| {
            tools
                .get(id)
                .map(|fact| (id, fact))
                .ok_or_else(|| invalid(format!("Required tool {id} is not verified.")))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let required_scripts = d
        .after
        .iter()
        .map(|id| {
            after
                .get(id)
                .map(|fact| (id, fact))
                .ok_or_else(|| invalid(format!("Required script {id} is not up to date.")))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let inputs: BTreeMap<_, _> = review.inputs.iter().map(|f| (&f.path, &f.sha256)).collect();
    let bindings: Vec<_> = review
        .required_files
        .iter()
        .zip(&preview.required_targets)
        .map(|(file, target)| {
            let path = preview
                .pinned_sources
                .get(&target.path)
                .unwrap_or(&file.path);
            (path, file, target)
        })
        .collect();
    let mut files = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for &(path, file, _) in &bindings {
        if files
            .insert(path, &file.sha256)
            .is_some_and(|previous| previous != &file.sha256)
        {
            conflicts.insert(path);
        }
    }
    // A shared source can be pinned for one mapping and live for another.
    // Keep the existing source-key hash for equal content; for differing
    // content, bind the hashes to each distinct Home target instead.
    files.retain(|path, _| !conflicts.contains(path));
    let targets: BTreeMap<_, _> = bindings
        .iter()
        .map(|&(path, file, target)| {
            // A pin changes the retained path, not the declared link's identity.
            let link = preview
                .pinned_sources
                .get(&target.path)
                .or(target.link_target.as_ref());
            let content = if conflicts.contains(path) {
                &file.sha256
            } else {
                &target.sha256
            };
            (&target.path, (link, content))
        })
        .collect();
    // Stable across unrelated manifest edits, commits, timestamps and snapshot paths.
    let captured = hash(&(
        1u32,
        &d.id,
        &d.source,
        &review.source_sha256,
        d.interpreter,
        &review.interpreter,
        &preview.interpreter.sha256,
        &d.args,
        d.timeout_seconds,
        &review.search_dirs,
        inputs,
        files,
        targets,
        required_tools,
        required_scripts,
    ))?;
    match d.execution {
        ExecutionMode::Captured => Ok(captured),
        ExecutionMode::Terminal => hash(&(captured, d.execution)),
    }
}

/// Validate dependency declarations independent of host selection.
pub(crate) fn validate_graph(scripts: &[Declaration]) -> Result<Vec<&Declaration>> {
    if scripts.len() > 128 {
        return Err(invalid("Too many script declarations (maximum 128)."));
    }
    let mut by_id = BTreeMap::new();
    for script in scripts {
        if by_id.insert(script.id.as_str(), script).is_some() {
            return Err(invalid("Duplicate script ID."));
        }
    }
    for script in scripts {
        let mut unique = BTreeSet::new();
        for id in &script.after {
            if !unique.insert(id) {
                return Err(invalid(format!(
                    "{}: duplicate after dependency {id}.",
                    script.id
                )));
            }
            let dependency = by_id.get(id.as_str()).ok_or_else(|| {
                invalid(format!("{}: unknown script dependency {id}.", script.id))
            })?;
            if dependency.policy != Policy::OnChange || script.policy != Policy::OnChange {
                return Err(invalid(format!(
                    "{}: after dependencies must use on-change.",
                    script.id
                )));
            }
        }
    }
    let mut order = Vec::new();
    let mut done = BTreeSet::new();
    while order.len() < by_id.len() {
        let next = by_id.values().find(|s| {
            !done.contains(s.id.as_str()) && s.after.iter().all(|id| done.contains(id.as_str()))
        });
        let Some(script) = next else {
            return Err(invalid("Script after dependencies contain a cycle."));
        };
        done.insert(script.id.as_str());
        order.push(*script);
    }
    Ok(order)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    Manual,
    Inactive,
    Deferred,
    NotRun,
    Changed,
    UpToDate,
    Failed,
    Interrupted,
    Blocked,
}
impl ChangeStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Inactive => "Inactive",
            Self::Deferred => "Waiting for prerequisites",
            Self::NotRun => "Not run",
            Self::Changed => "Pending (changed)",
            Self::UpToDate => "Up to date",
            Self::Failed => "Failed; review to retry",
            Self::Interrupted => "Interrupted; reconcile before retry",
            Self::Blocked => "Blocked",
        }
    }
    pub fn eligible(self) -> bool {
        matches!(self, Self::NotRun | Self::Changed | Self::Failed)
    }
}
pub(crate) struct AutoCandidate {
    pub id: String,
    pub status: ChangeStatus,
    pub reason: Option<String>,
    pub preview: Option<Preview>,
    pub fingerprint: Option<String>,
    pub after: BTreeMap<String, String>,
    pub reconciliation: Option<(String, String)>,
}
impl AutoCandidate {
    fn new(id: &str, status: ChangeStatus, reason: Option<String>) -> Self {
        Self {
            id: id.to_owned(),
            status,
            reason,
            preview: None,
            fingerprint: None,
            after: BTreeMap::new(),
            reconciliation: None,
        }
    }
}

/// Observe current evidence without execution; dependencies become eligible only
/// after their current fingerprint has a durable success.
pub(crate) fn auto_candidates(
    host: &HostContext,
    root: &Path,
    temporary: &[String],
    git: Option<&Git>,
    search_dirs: &[PathBuf],
    tools: &ToolFacts,
    base_ready: bool,
) -> Result<Vec<AutoCandidate>> {
    let (local, manifest, _, active) = scope(host, root, temporary)?;
    let order = validate_graph(&manifest.scripts)?;
    if order.is_empty() {
        return Ok(vec![]);
    }
    let repository_id = local
        .repository_id(root)
        .ok_or_else(|| invalid("Choose a registered repository."))?;
    let store = super::store::Store::open(host, false)?;
    let mut satisfied: BTreeMap<String, String> = BTreeMap::new();
    let mut rows = Vec::new();
    let mut waiting_for: Option<String> = None;
    for script in order {
        let id = script.id.as_str();
        let latest =
            if script.policy == Policy::OnChange && profiles::selected(&script.profiles, &active) {
                store
                    .as_ref()
                    .map(|db| db.latest(host, repository_id, id, false, true))
                    .transpose()?
                    .flatten()
            } else {
                None
            };
        let row = if !profiles::selected(&script.profiles, &active) {
            AutoCandidate::new(id, ChangeStatus::Inactive, None)
        } else if script.policy == Policy::Manual {
            AutoCandidate::new(id, ChangeStatus::Manual, None)
        } else if let Some(latest) = &latest
            && latest.status == Status::Interrupted
            && latest.reconciled_at.is_none()
        {
            AutoCandidate::new(
                id,
                ChangeStatus::Interrupted,
                Some(format!(
                    "Attempt {} has unknown effects. Reconcile them and explicitly rerun from Scripts.",
                    latest.id
                )),
            )
        } else if !base_ready {
            AutoCandidate::new(
                id,
                ChangeStatus::Deferred,
                Some("Finish and review tools and files first.".into()),
            )
        } else if let Some(previous) = &waiting_for {
            AutoCandidate::new(
                id,
                ChangeStatus::Deferred,
                Some(format!("Review script {previous} first.")),
            )
        } else if let Some(dependency) = script
            .after
            .iter()
            .find(|dependency| !satisfied.contains_key(*dependency))
        {
            let inactive = manifest
                .scripts
                .iter()
                .find(|s| &s.id == dependency)
                .is_some_and(|s| !profiles::selected(&s.profiles, &active));
            AutoCandidate::new(
                id,
                if inactive {
                    ChangeStatus::Blocked
                } else {
                    ChangeStatus::Deferred
                },
                Some(format!("Required script {dependency} is not up to date.")),
            )
        } else if let Some(git) = git {
            let after: BTreeMap<_, _> = script
                .after
                .iter()
                .filter_map(|id| satisfied.get(id).map(|fact| (id.clone(), fact.clone())))
                .collect();
            match Preview::prepare(host, root, temporary, id, git, search_dirs).and_then(
                |preview| {
                    let fingerprint = preview.change_fingerprint(tools, &after)?;
                    Ok((preview, fingerprint))
                },
            ) {
                Ok((preview, fingerprint)) => {
                    let last_success = if latest
                        .as_ref()
                        .is_some_and(|a| a.status == Status::Succeeded)
                    {
                        store
                            .as_ref()
                            .map(|db| db.latest(host, repository_id, id, true, true))
                            .transpose()?
                            .flatten()
                    } else {
                        None
                    };
                    let status = if latest
                        .as_ref()
                        .is_some_and(|a| a.status != Status::Succeeded)
                    {
                        ChangeStatus::Failed
                    } else if last_success
                        .as_ref()
                        .and_then(|a| a.change_fingerprint.as_deref())
                        == Some(&fingerprint)
                    {
                        satisfied.insert(id.to_owned(), fingerprint.clone());
                        ChangeStatus::UpToDate
                    } else if last_success.is_some() {
                        ChangeStatus::Changed
                    } else {
                        ChangeStatus::NotRun
                    };
                    AutoCandidate {
                        id: id.to_owned(),
                        status,
                        reason: None,
                        preview: status.eligible().then_some(preview),
                        fingerprint: Some(fingerprint),
                        after,
                        reconciliation: latest
                            .as_ref()
                            .filter(|a| a.reconciled_at.is_some())
                            .and_then(|a| {
                                Some((a.environment_run.clone()?, a.change_fingerprint.clone()?))
                            }),
                    }
                }
                Err(error) => {
                    AutoCandidate::new(id, ChangeStatus::Blocked, Some(error.to_string()))
                }
            }
        } else {
            AutoCandidate::new(
                id,
                ChangeStatus::Blocked,
                Some("Git is required to review scripts.".into()),
            )
        };
        if !matches!(
            row.status,
            ChangeStatus::Manual | ChangeStatus::Inactive | ChangeStatus::UpToDate
        ) && waiting_for.is_none()
        {
            waiting_for = Some(id.to_owned());
        }
        rows.push(row);
    }
    Ok(rows)
}

/// A manually approved rerun can reconcile an interrupted attempt. A downstream
/// manual run must at least have a successful predecessor; environment selection
/// additionally verifies the predecessor's current evidence before skipping.
pub fn predecessor_evidence(
    host: &HostContext,
    root: &Path,
    declaration: &Declaration,
) -> Result<BTreeMap<String, String>> {
    if declaration.after.is_empty() {
        return Ok(BTreeMap::new());
    }
    let local = crate::local::LocalConfig::load(host)?;
    let repository_id = local
        .repository_id(root)
        .ok_or_else(|| invalid("Choose a registered repository."))?;
    let store = super::store::Store::open(host, false)?;
    declaration
        .after
        .iter()
        .map(|id| {
            let latest = store
                .as_ref()
                .map(|db| db.latest(host, repository_id, id, false, true))
                .transpose()?
                .flatten()
                .filter(|a| a.status == Status::Succeeded)
                .and_then(|a| a.change_fingerprint.clone())
                .ok_or_else(|| invalid(format!("Run required script {id} successfully first.")))?;
            Ok((id.clone(), latest))
        })
        .collect()
}
