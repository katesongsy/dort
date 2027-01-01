//! Selected-file batch planning.
use crate::{
    Error, Manifest, Result,
    adoption::{canonical, canonical_value, same},
    context::HostContext,
    journal,
    local::LocalConfig,
    model::ManagedFile,
    observation,
    planner::{self, DriftPolicy, FileObserver, Request as Single, UnmanageMode},
    secrets::protection::ProtectedPaths,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

pub const MAX_FILES: usize = 32;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Adopt,
    Apply,
    Keep,
    Remove,
}
#[derive(Clone)]
pub enum Request {
    Adopt(Vec<ManagedFile>),
    Apply(Vec<String>),
    /// Unmanage: restore local copies.
    Keep(Vec<String>, DriftPolicy),
    /// Delete the local Home paths.
    Remove(Vec<String>, DriftPolicy),
}
impl Request {
    pub fn action(&self) -> Action {
        match self {
            Self::Adopt(_) => Action::Adopt,
            Self::Apply(_) => Action::Apply,
            Self::Keep(..) => Action::Keep,
            Self::Remove(..) => Action::Remove,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub action: Action,
    pub items: Vec<planner::Snapshot>,
    pub blockers: Vec<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: u32,
    pub inputs: Snapshot,
    pub items: Vec<planner::Plan>,
    pub blockers: Vec<String>,
}

pub fn observe(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    request: Request,
) -> Result<Snapshot> {
    let count = match &request {
        Request::Adopt(mappings) => mappings.len(),
        Request::Apply(ids) | Request::Keep(ids, _) | Request::Remove(ids, _) => ids.len(),
    };
    if !(1..=MAX_FILES).contains(&count) {
        return Err(Error::Invalid(
            "batch requires 1–32 explicitly selected files".into(),
        ));
    }
    let action = request.action();
    let (ids, unmanage) = match request {
        Request::Adopt(mappings) => return observe_adoptions(host, repository, profiles, mappings),
        Request::Apply(ids) => (ids, None),
        Request::Keep(ids, drift) => (ids, Some((UnmanageMode::Keep, drift))),
        Request::Remove(ids, drift) => (ids, Some((UnmanageMode::Remove, drift))),
    };
    let batch: BTreeSet<String> = ids.iter().cloned().collect();
    let mut items = Vec::with_capacity(count);
    for id in ids {
        let observed = match unmanage {
            None => planner::observe_file_apply(host, repository, profiles, &id)?,
            Some((mode, drift)) => {
                planner::observe_unmanage(host, repository, profiles, id, mode, drift, &batch)?
            }
        };
        items.push(observed);
    }
    items.sort_by(|a, b| a.files[0].mapping.id.cmp(&b.files[0].mapping.id));
    let mut blockers = vec![];
    if items.windows(2).any(|w| {
        canonical(&w[0].manifest).ok() != canonical(&w[1].manifest).ok()
            || canonical(&w[0].local_config).ok() != canonical(&w[1].local_config).ok()
    }) {
        blockers.push("configuration changed during batch observation".into());
    }
    Ok(Snapshot {
        action,
        items,
        blockers,
    })
}

fn observe_adoptions(
    host: &HostContext,
    repository: &Path,
    profiles: &[String],
    mut mappings: Vec<ManagedFile>,
) -> Result<Snapshot> {
    observation::validate_output_path(repository)?;
    let (mut manifest, manifest_entry) = observation::read_manifest(&repository.join("dort.toml"))?;
    let config_path = host.local_config_path();
    let config_before = observation::inspect(&config_path, false)?;
    let local = LocalConfig::load(host)?;
    let rows = local.profile_rows(
        &manifest.profiles,
        host.platform,
        Some(repository),
        profiles,
    )?;
    let active = crate::profiles::active(&rows);
    manifest.validate_selection(host, &active, Some(repository))?;
    let protected =
        ProtectedPaths::load_with_config(host, &local, Some((repository, Some(&manifest))))?;
    for mapping in &mut mappings {
        planner::guard_adoption_target(host, repository, mapping, &protected)?;
        mapping.target = host.portable_target(&mapping.target, repository)?;
    }
    mappings.sort_by(|a, b| a.id.cmp(&b.id));
    validate_adoptions(&mut manifest, &mappings, host, &active, repository)?;

    let observer = FileObserver::load(
        host,
        repository,
        &protected,
        local.repository_id(repository),
    )?;
    let files = mappings
        .into_iter()
        .map(|mapping| observer.observe(mapping, false, false))
        .collect::<Result<Vec<_>>>()?;
    let (_, manifest_after) = observation::read_manifest_bytes(&manifest_entry.path)?;
    let config_after = observation::inspect(&config_path, false)?;
    for (name, before, after) in [
        ("manifest", &manifest_entry, &manifest_after),
        ("local configuration", &config_before, &config_after),
    ] {
        if !same(before, after, true)
            || !observation::same_parent_identity_and_access(&before.parents, &after.parents)
        {
            return Err(Error::Invalid(format!(
                "{name} changed during batch observation"
            )));
        }
    }
    let user_id = rustix::process::geteuid().as_raw();
    let items = files
        .into_iter()
        .map(|file| planner::Snapshot {
            user_id,
            host: host.clone(),
            repository: repository.to_owned(),
            manifest: manifest_entry.clone(),
            local_config: config_after.clone(),
            active_profiles: active.clone(),
            temporary_profiles: profiles.to_vec(),
            profiles: rows.clone(),
            inactive_links: vec![],
            request: Single::Adopt {
                mapping: file.mapping.clone(),
            },
            files: vec![file],
        })
        .collect();
    Ok(Snapshot {
        action: Action::Adopt,
        items,
        blockers: vec![],
    })
}

pub(crate) fn validate_adoptions(
    manifest: &mut Manifest,
    mappings: &[ManagedFile],
    host: &HostContext,
    active: &std::collections::BTreeSet<String>,
    repo: &Path,
) -> Result<()> {
    let existing_files = manifest.files.len();
    for mapping in mappings {
        if !mapping.overrides.is_empty() {
            return Err(Error::Invalid("batch adoption cannot add overrides".into()));
        }
        let source = mapping
            .source
            .as_deref()
            .filter(|_| mapping.mode == crate::model::FileMode::Link)
            .ok_or_else(|| {
                Error::Invalid("Adoption requires a link and repository source.".into())
            })?;
        if let Some(index) = manifest.files.iter().position(|file| {
            file.source_paths()
                .any(|existing| overlap(existing, source))
        }) {
            let message = if index < existing_files {
                planner::ADOPTION_PATH_IN_USE
            } else {
                "The repository paths for two selected files overlap. Give each file a separate path before adopting them."
            };
            return Err(Error::Invalid(message.into()));
        }
        manifest.files.push(mapping.clone());
    }
    manifest.validate_selection(host, active, Some(repo))?;
    if mappings
        .iter()
        .any(|m| !crate::profiles::selected(&m.profiles, active))
    {
        return Err(Error::Invalid(
            "batch adoption mappings must all be active".into(),
        ));
    }
    Ok(())
}
fn drift(request: &Single) -> Option<DriftPolicy> {
    match request {
        Single::Unmanage { drift, .. } => Some(*drift),
        _ => None,
    }
}
fn overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
/// Pure deterministic combined planning, including cross-item identity/path conflicts.
pub fn plan(inputs: Snapshot) -> Plan {
    let mut blockers = inputs.blockers.clone();
    if inputs.items.is_empty() || inputs.items.len() > MAX_FILES {
        blockers.push("batch requires 1–32 files".into());
    }
    for (i, item) in inputs.items.iter().enumerate() {
        let valid_request = matches!(
            (inputs.action, &item.request),
            (Action::Adopt, Single::Adopt { .. })
                | (Action::Apply, Single::Apply)
                | (
                    Action::Keep,
                    Single::Unmanage {
                        mode: UnmanageMode::Keep,
                        ..
                    }
                )
                | (
                    Action::Remove,
                    Single::Unmanage {
                        mode: UnmanageMode::Remove,
                        ..
                    }
                )
        ) && drift(&item.request) == drift(&inputs.items[0].request);
        if item.files.len() != 1 || !valid_request {
            blockers.push("batch item scope mismatch".into());
            continue;
        }
        for other in inputs.items.iter().take(i) {
            if item.repository != other.repository
                || journal::encode(&item.host).ok() != journal::encode(&other.host).ok()
                || item.active_profiles != other.active_profiles
                || canonical(&item.manifest).ok() != canonical(&other.manifest).ok()
                || canonical(&item.local_config).ok() != canonical(&other.local_config).ok()
            {
                blockers
                    .push("batch inputs must share one host, repository and configuration".into());
            }
            for a in &item.files {
                for b in &other.files {
                    let shared_unmanage_source =
                        drift(&item.request).is_some() && a.source_path == b.source_path;
                    if a.mapping.id == b.mapping.id
                        || overlap(&a.target_path, &b.target_path)
                        || a.source_path.iter().any(|path| {
                            overlap(path, &b.target_path)
                                || b.source_path
                                    .iter()
                                    .any(|other| !shared_unmanage_source && overlap(path, other))
                        })
                        || b.source_path
                            .iter()
                            .any(|path| overlap(&a.target_path, path))
                    {
                        blockers.push("batch IDs, sources or destinations conflict".into());
                    }
                }
            }
        }
    }
    let items = inputs.items.iter().cloned().map(planner::plan).collect();
    Plan {
        schema: 4,
        inputs,
        items,
        blockers,
    }
}
impl Plan {
    pub fn has_blockers(&self) -> bool {
        !self.blockers.is_empty() || self.items.iter().any(planner::Plan::has_blockers)
    }
    pub fn requires_plain_text_confirmation(&self) -> bool {
        self.items
            .iter()
            .any(planner::Plan::requires_plain_text_confirmation)
    }

    pub fn sensitive_name_ids(&self) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .flat_map(planner::Plan::sensitive_name_ids)
    }

    pub fn human(&self) -> String {
        let action = match self.inputs.action {
            Action::Adopt => "Adopt selected files",
            Action::Apply => "Apply selected files",
            Action::Keep => "Unmanage selected files",
            Action::Remove => "Delete selected files",
        };
        let mut text = format!(
            "{action}\nSelected files: {}\nOne approval covers all selected files.\nIf Dort stops partway through, some files may already have changed.\nThe review includes selected files even when filters or folded folders hide them.\n",
            self.items.len()
        );
        for b in &self.blockers {
            text.push_str(&format!("BLOCKED: {b}\n"));
        }
        for item in &self.items {
            text.push_str(&item.human());
        }
        text
    }
    pub(crate) fn request(&self) -> Request {
        let mappings: Vec<_> = self
            .inputs
            .items
            .iter()
            .flat_map(|s| s.files.iter().map(|f| f.mapping.clone()))
            .collect();
        let ids = mappings.iter().map(|m| m.id.clone()).collect();
        let drift = self
            .inputs
            .items
            .first()
            .and_then(|item| drift(&item.request))
            .unwrap_or(DriftPolicy::Refuse);
        match self.inputs.action {
            Action::Adopt => Request::Adopt(mappings),
            Action::Apply => Request::Apply(ids),
            Action::Keep => Request::Keep(ids, drift),
            Action::Remove => Request::Remove(ids, drift),
        }
    }
}
/// One separately obtained exact-ID acknowledgement for every link to delete.
pub struct RemovalAcknowledgements(Vec<String>);
impl RemovalAcknowledgements {
    pub fn confirm(ids: Vec<String>) -> Self {
        Self(ids)
    }
}
fn stored(plan: &Plan) -> Plan {
    let mut stored = plan.clone();
    for input in stored
        .inputs
        .items
        .iter_mut()
        .chain(stored.items.iter_mut().map(|p| &mut p.inputs))
    {
        input.profiles.clear();
        input.temporary_profiles.clear();
        input.inactive_links.clear();
    }
    stored
}
pub(crate) fn binding(plan: &Plan) -> Result<String> {
    Ok(journal::digest(canonical(&stored(plan))?.as_bytes()))
}
/// The digest an Apply or Adopt plan had before Unmanage and Delete removed unused sources.
/// Recovery accepts it so journals from earlier releases can still finish or roll back.
pub(crate) fn legacy_binding(plan: &Plan) -> Result<String> {
    const WARNING: &str = "Sensitivity checks are heuristic. Review content privately before adoption; no file contents are printed. Unmanage always retains the repository source.";
    let mut value = canonical_value(&stored(plan))?;
    for item in value["items"].as_array_mut().into_iter().flatten() {
        if let Some(warning) = item["warnings"].get_mut(2) {
            *warning = WARNING.into();
        }
    }
    Ok(journal::digest(journal::encode(&value)?.as_bytes()))
}

pub(crate) fn journal_binding(plan: &Plan) -> Result<String> {
    let mut live = plan.inputs.clone();
    live.items
        .retain(|item| item.files.iter().all(planner::FileSnapshot::live_link));
    binding(&self::plan(live))
}

pub struct Approval {
    pub(crate) plan: Plan,
    pub(crate) digest: String,
}
impl Approval {
    pub fn from_plan(plan: Plan) -> Result<Self> {
        Self::approve(plan, None, false, &[])
    }
    pub fn from_sensitive_name_plan(plan: Plan, confirmed_ids: &[String]) -> Result<Self> {
        Self::approve(plan, None, false, confirmed_ids)
    }
    pub fn from_plain_text_plan(plan: Plan) -> Result<Self> {
        Self::approve(plan, None, true, &[])
    }
    pub fn from_removal_plan(
        plan: Plan,
        acknowledgements: RemovalAcknowledgements,
    ) -> Result<Self> {
        Self::approve(plan, Some(acknowledgements), false, &[])
    }
    fn approve(
        plan: Plan,
        ack: Option<RemovalAcknowledgements>,
        confirmed_plain_text: bool,
        confirmed_ids: &[String],
    ) -> Result<Self> {
        if plan.requires_plain_text_confirmation() != confirmed_plain_text {
            return Err(Error::Invalid(
                "Review and confirm plain-text adoption separately".into(),
            ));
        }
        let mut expected: Vec<_> = plan
            .inputs
            .items
            .iter()
            .flat_map(|s| s.files.iter().map(|f| f.mapping.id.clone()))
            .collect();
        expected.sort();
        let valid_ack = match (plan.inputs.action, ack) {
            (Action::Remove, Some(mut ack)) => {
                ack.0.sort();
                ack.0 == expected
            }
            (Action::Remove, None) | (_, Some(_)) => false,
            (_, None) => true,
        };
        if !valid_ack
            || plan.has_blockers()
            || canonical(&plan)? != canonical(&self::plan(plan.inputs.clone()))?
        {
            return Err(Error::Invalid("batch approval requires an unmodified unblocked combined plan and every removal ID separately acknowledged".into()));
        }
        planner::confirm_sensitive_names(plan.sensitive_name_ids(), confirmed_ids)?;
        let digest = binding(&plan)?;
        Ok(Self { plan, digest })
    }
    pub fn sha256(&self) -> &str {
        &self.digest
    }
}
pub use crate::batch_execution::{execute, execute_with_metadata, rollback};
