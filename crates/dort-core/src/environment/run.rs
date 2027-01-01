use super::*;
use crate::lifecycle;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum StepState {
    Pending,
    InProgress {
        check: String,
    },
    Confirmed {
        proof: String,
        operation: Option<String>,
    },
    Uncertain {
        check: String,
    },
}
impl StepState {
    fn label(&self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Confirmed { .. } => "Confirmed",
            Self::Uncertain { .. } | Self::InProgress { .. } => "Uncertain",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Step {
    item: Item,
    approved: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    destination: Option<Entry>,
    progress: StepState,
}
#[derive(Clone, Serialize, Deserialize)]
struct ScriptStep {
    id: String,
    progress: StepState,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Run {
    id: String,
    input: String,
    steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<ScriptStep>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    awaiting_script_review: bool,
    #[serde(skip)]
    script_output: Option<String>,
    #[serde(skip)]
    script_execution: crate::scripts::ExecutionMode,
    problem: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) abandoned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stale_check: Option<String>,
}
pub struct RunDisplayRow<'a> {
    pub id: &'a str,
    pub status: &'static str,
}

impl Run {
    pub fn latest(host: &HostContext, root: &Path) -> Result<Option<Self>> {
        let local = LocalConfig::load(host)?;
        let id = local
            .repositories
            .iter()
            .find(|(_, record)| record.root == root)
            .map(|(id, _)| id)
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        Self::for_repository(host, id)
    }

    pub(crate) fn for_repository(host: &HostContext, id: &str) -> Result<Option<Self>> {
        directory(host, id, false)?
            .map(|dir| read(&dir, "run.json"))
            .transpose()
            .map(Option::flatten)
    }

    fn uncertain_tool_check(&self) -> Option<&str> {
        self.steps
            .iter()
            .find_map(|step| match (&step.item, &step.progress) {
                (
                    Item::Tool(_),
                    StepState::InProgress { check } | StepState::Uncertain { check },
                ) => Some(check.as_str()),
                _ => None,
            })
    }

    pub(super) fn needs_check_after_abandonment(&self, check: Option<&Check>) -> bool {
        let stale = self.stale_check.as_deref();
        let uncertain = self
            .abandoned
            .then(|| self.uncertain_tool_check())
            .flatten();
        (stale.is_some() || uncertain.is_some())
            && check.is_none_or(|check| {
                let generation = Some(check.generation.as_str());
                stale == generation || uncertain == generation
            })
    }

    pub(super) fn review_resume(&self, plan: &Plan, scripts: &ScriptPlan) -> Vec<String> {
        if self.abandoned {
            return vec!["This run was abandoned. Review a new environment plan.".into()];
        }
        if self.complete() {
            return vec!["The last run is complete. Review a new plan.".into()];
        }
        if self.input != plan.input.stamp || self.steps.len() != plan.rows.len() {
            return vec![
                "The manifest or active profiles changed since this run started. Review abandon before starting a new environment run."
                    .into(),
            ];
        }
        let mut blockers: Vec<_> = self
            .steps
            .iter()
            .zip(&plan.rows)
            .filter_map(|(step, row)| {
                verify(step, row, plan.check.as_ref())
                    .err()
                    .map(|error| error.to_string())
            })
            .collect();
        if self
            .scripts
            .iter()
            .map(|s| &s.id)
            .ne(scripts.active_ids().iter())
        {
            blockers.push("The list of active scripts changed since this run started. Review abandon before starting a new environment run.".into());
        }
        for step in &self.scripts {
            let Some(row) = scripts.status(&step.id) else {
                continue;
            };
            match &step.progress {
                StepState::Confirmed { proof, .. } if row.fingerprint.as_deref() != Some(proof) || row.status != crate::scripts::ChangeStatus::UpToDate =>
                    blockers.push(format!("Completed script {} changed. Abandon this run and review a new plan.", step.id)),
                StepState::InProgress { check } | StepState::Uncertain { check } if row.status != crate::scripts::ChangeStatus::UpToDate && row.reconciliation.as_ref() != Some(&(self.id.clone(), check.clone())) =>
                    blockers.push(format!("Dort could not confirm that script {} finished successfully. The script may have changed this machine. Open Scripts / History to review the attempt before resuming, or choose Review abandon.", step.id)),
                _ => {}
            }
        }
        blockers
    }

    pub fn abandoned(&self) -> bool {
        self.abandoned
    }

    pub fn complete(&self) -> bool {
        self.problem.is_none()
            && self
                .steps
                .iter()
                .all(|step| matches!(step.progress, StepState::Confirmed { .. }))
            && self
                .scripts
                .iter()
                .all(|step| matches!(step.progress, StepState::Confirmed { .. }))
    }

    pub fn unfinished(&self) -> bool {
        !self.abandoned() && !self.complete()
    }

    pub fn awaiting_script_review(&self) -> bool {
        self.awaiting_script_review
    }

    pub fn exportable_script_output(&self) -> Option<&str> {
        match self.script_execution {
            crate::scripts::ExecutionMode::Captured => self.script_output.as_deref(),
            crate::scripts::ExecutionMode::Terminal => None,
        }
    }
    pub fn script_output(&self) -> Option<&str> {
        self.script_output.as_deref()
    }
    pub fn may_have_effects(&self) -> bool {
        self.steps.iter().any(|step| {
            matches!(
                step.progress,
                StepState::InProgress { .. }
                    | StepState::Uncertain { .. }
                    | StepState::Confirmed {
                        operation: Some(_),
                        ..
                    }
            )
        }) || self.scripts.iter().any(|step| {
            matches!(
                step.progress,
                StepState::InProgress { .. }
                    | StepState::Uncertain { .. }
                    | StepState::Confirmed {
                        operation: Some(_),
                        ..
                    }
            )
        })
    }
    pub fn heading(&self) -> String {
        format!(
            "Environment run {}{}",
            self.id,
            if self.abandoned { " (abandoned)" } else { "" }
        )
    }

    pub fn display_rows(&self) -> impl Iterator<Item = RunDisplayRow<'_>> {
        self.steps
            .iter()
            .map(|step| RunDisplayRow {
                id: step.item.id(),
                status: step.progress.label(),
            })
            .chain(self.scripts.iter().map(|step| RunDisplayRow {
                id: &step.id,
                status: step.progress.label(),
            }))
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn human(&self) -> String {
        let mut text = self.heading();
        text.push('\n');
        if let Some(problem) = self.problem() {
            text.push_str(problem);
            text.push('\n');
        }
        for RunDisplayRow { id, status } in self.display_rows() {
            text.push_str(&format!("{id}: {status}\n"));
        }
        if let Some(output) = self.script_output() {
            text.push_str(output);
            text.push('\n');
        }
        text
    }
}

#[derive(Serialize)]
pub struct AbandonPreview {
    repository: PathBuf,
    archive: PathBuf,
    run: Run,
    new_stale_check: Option<String>,
    #[serde(skip)]
    original: String,
}

impl AbandonPreview {
    pub fn prepare(host: &HostContext, root: &Path, check: Option<&Check>) -> Result<Self> {
        let generation = match check {
            Some(check) if check.repository_scope == digest(&(host, root))? => {
                Some(check.generation.as_str())
            }
            _ => None,
        };
        Self::prepare_with_generation(host, root, generation)
    }

    fn prepare_with_generation(
        host: &HostContext,
        root: &Path,
        generation: Option<&str>,
    ) -> Result<Self> {
        let local = LocalConfig::load(host)?;
        let id = local
            .repositories
            .iter()
            .find(|(_, record)| record.root == root)
            .map(|(id, _)| id)
            .ok_or_else(|| invalid("Choose a registered repository."))?;
        let dir =
            directory(host, id, false)?.ok_or_else(|| invalid("No unfinished environment run."))?;
        if observation::inspect(&dir.path.join("run.json"), false)?.kind == Kind::Missing {
            return Err(invalid("No unfinished environment run."));
        }
        let original = String::from_utf8(journal::read_bytes(&dir, "run.json")?)
            .map_err(|_| invalid("Cannot read the saved environment record."))?;
        let run: Run = serde_json::from_str(&original)
            .map_err(|_| invalid("Cannot read the saved environment record."))?;
        if !run.unfinished() {
            return Err(invalid("No unfinished environment run."));
        }
        let new_stale_check = match run.uncertain_tool_check() {
            Some(before) => Some(generation.unwrap_or(before).to_owned()),
            None => run.stale_check.clone(),
        };
        Ok(Self {
            repository: root.to_owned(),
            archive: dir.path.join(format!(
                "abandoned-{}.json",
                journal::digest(original.as_bytes())
            )),
            run,
            new_stale_check,
            original,
        })
    }

    pub fn repository(&self) -> &Path {
        &self.repository
    }

    pub fn human(&self) -> String {
        format!(
            "Repository: {:?}\n\n{}\n\nKeep the old record at {:?} and mark this run abandoned.\nKeep any file and package changes already made. Abandoning the run does not change files or packages in the plan.\nBefore retrying an uncertain install, run Environment check, then review a new plan.",
            self.repository,
            self.run.human(),
            self.archive
        )
    }

    pub fn approve(self) -> AbandonApproval {
        AbandonApproval(self)
    }
}

pub struct AbandonApproval(AbandonPreview);

impl AbandonApproval {
    pub fn execute(self, host: &HostContext) -> Result<Run> {
        let _lock = WriterLock::acquire(host)?;
        let p = self.0;
        crate::history::repository(&p.repository);
        let fresh = AbandonPreview::prepare_with_generation(
            host,
            &p.repository,
            p.new_stale_check.as_deref(),
        )?;
        if digest(&p)? != digest(&fresh)? {
            return Err(invalid(
                "Environment run or check changed. Review abandonment again.",
            ));
        }
        let dir = PrivateDir::open(p.archive.parent().expect("archive has parent"), false)?
            .ok_or_else(|| invalid("Environment record directory is missing."))?;
        let name = p
            .archive
            .file_name()
            .and_then(|s| s.to_str())
            .expect("generated archive name");
        dir.replace(name, &p.original)?;
        let mut run = p.run;
        run.abandoned = true;
        run.awaiting_script_review = false;
        run.stale_check = p.new_stale_check;
        save(&dir, "run.json", &run)?;
        Ok(run)
    }
}

impl PreparedRow {
    pub(super) fn step(&self) -> Result<Step> {
        let approved = if let Some(p) = &self.install {
            install::preview_binding(p)?
        } else if self.file.is_some() {
            digest(&self.row)?
        } else {
            self.proof.clone().unwrap_or_default()
        };
        Ok(Step {
            item: self.row.item.clone(),
            approved,
            source: self
                .file
                .as_ref()
                .and_then(|f| f.source.clone())
                .map(Entry::stable_parents),
            destination: self
                .file
                .as_ref()
                .and_then(|f| f.destination.clone())
                .map(Entry::stable_parents),
            progress: StepState::Pending,
        })
    }
}

pub struct Approval(
    Preview,
    bool,
    Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
);

impl Approval {
    pub(super) fn new(preview: Preview, scripts_approved: bool) -> Self {
        Self(
            preview,
            scripts_approved,
            scripts_approved
                .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
        )
    }
}

fn same_destination(old: &Entry, fresh: &Entry) -> bool {
    if old.kind != Kind::Missing {
        return same(old, fresh);
    }
    old.path == fresh.path
        && fresh.kind == Kind::Missing
        && old.parents.len() <= fresh.parents.len()
        && old.parents.iter().zip(&fresh.parents).all(|(a, b)| {
            a.path == b.path && adoption::parent_identity(&a.fingerprint, &b.fingerprint)
        })
}

fn verify(step: &Step, row: &PreparedRow, check: Option<&Check>) -> Result<()> {
    let changed = || {
        invalid(format!(
            "{} changed. Abandon this run before reviewing a new plan.",
            step.item.id()
        ))
    };
    if step.item != row.row.item {
        return Err(changed());
    }
    if !row.row.blockers.is_empty()
        && !matches!(
            step.progress,
            StepState::InProgress { .. } | StepState::Uncertain { .. }
        )
    {
        return Err(changed());
    }
    if let Some(file) = &row.file
        && !step
            .source
            .as_ref()
            .zip(file.source.as_ref())
            .is_some_and(|(a, b)| same(a, b))
    {
        return Err(changed());
    }
    match &step.progress {
        StepState::Pending => {
            if let Some(file) = &row.file {
                if step.approved == row.step()?.approved
                    && step
                        .destination
                        .as_ref()
                        .zip(file.destination.as_ref())
                        .is_some_and(|(a, b)| same_destination(a, b))
                {
                    return Ok(());
                }
            } else if step.approved == row.step()?.approved {
                return Ok(());
            }
            Err(changed())
        }
        StepState::Confirmed { proof, .. } if row.proof.as_ref() == Some(proof) => Ok(()),
        StepState::Confirmed { .. } => Err(changed()),
        StepState::InProgress { check: before } | StepState::Uncertain { check: before } => {
            let fresh_check = check.is_some_and(|check| check.generation != *before);
            if row.proof.is_some() && (matches!(step.item, Item::File(_)) || fresh_check) {
                Ok(())
            } else {
                Err(invalid(format!(
                    "{} is uncertain. Check or repair it before resuming.",
                    step.item.id()
                )))
            }
        }
    }
}

fn refresh(
    host: &HostContext,
    input: &Inputs,
    check: &mut Check,
    step_observer: &mut impl FnMut(&StepEvent) -> Result<()>,
) -> Result<()> {
    for catalog in &mut check.catalogs {
        if !catalog.current() {
            return Err(invalid(
                "Package manager changed. Run Environment check and review again.",
            ));
        }
        let preview = catalog.scope.preview(&host.home)?;
        if !catalog
            .report
            .description
            .same_brew_launch(preview.description())
        {
            return Err(invalid(
                "Homebrew launcher changed. Run Environment check and review again.",
            ));
        }
        step_observer(&StepEvent::CheckingInstalledTools)?;
        let report = preview.approve().inspect();
        if !catalog.current() {
            return Err(invalid("Package manager changed during the check."));
        }
        catalog.report.observation = report.observation;
        if catalog.report.description.npm_identity.is_some()
            && let Some(binding) = &catalog.scope.npm_binding
        {
            catalog.report.description.npm_identity =
                Some(crate::tools::npm_runtime::Identity::observe(binding)?);
        }
    }
    let current = Inputs::read(
        host,
        &input.files.repository,
        &input.files.temporary_profiles,
    )?;
    if current.stamp != input.stamp {
        return Err(invalid(
            "Manifest or profile choices changed. Review a new plan.",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEvent {
    CheckingInstalledTools,
    Applying {
        item: Item,
        position: usize,
        total: usize,
    },
}

impl Approval {
    pub fn needs_terminal(&self) -> bool {
        self.1
            && self.0.scripts.review().is_some_and(|review| {
                review.declaration.execution == crate::scripts::ExecutionMode::Terminal
            })
    }
    pub fn cancellation_handle(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        self.2.clone()
    }

    pub fn execute(
        self,
        host: &HostContext,
        observer: impl FnMut(&adoption::Event) -> Result<()>,
        step_observer: impl FnMut(&StepEvent) -> Result<()>,
        install_observer: impl FnMut(&str, crate::tools::install::Event),
    ) -> Result<Run> {
        let cancellation = self.cancellation_handle();
        self.execute_with_cancellation(host, observer, step_observer, install_observer, || {
            cancellation
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        })
    }

    pub fn execute_with_cancellation(
        self,
        host: &HostContext,
        mut observer: impl FnMut(&adoption::Event) -> Result<()>,
        mut step_observer: impl FnMut(&StepEvent) -> Result<()>,
        mut install_observer: impl FnMut(&str, crate::tools::install::Event),
        cancelled: impl Fn() -> bool,
    ) -> Result<Run> {
        let lock = WriterLock::acquire(host)?;
        journal::ensure_writable(host)?;
        let scripts_approved = self.1;
        let p = self.0;
        let root = &p.plan.input.files.repository;
        crate::history::repository(root);
        let temporary = &p.plan.input.files.temporary_profiles;
        let fresh = Preview::prepare_with_scripts(
            host,
            root,
            temporary,
            p.resume,
            p.plan.check.as_ref(),
            p.scripts.context(),
        )?;
        if fresh.blocked() || fresh.binding()? != p.binding()? {
            return Err(invalid("Environment review changed. Review again."));
        }
        let dir = directory(host, &fresh.plan.input.repository_id, true)?
            .expect("created environment directory");
        let input = fresh.plan.input.stamp.clone();
        let mut run = if p.resume {
            fresh.previous.ok_or_else(|| invalid("No run to resume."))?
        } else {
            Run {
                id: adoption::transaction_id(),
                input: input.clone(),
                steps: fresh
                    .plan
                    .rows
                    .iter()
                    .map(PreparedRow::step)
                    .collect::<Result<_>>()?,
                scripts: fresh
                    .scripts
                    .active_ids()
                    .into_iter()
                    .map(|id| ScriptStep {
                        id,
                        progress: StepState::Pending,
                    })
                    .collect(),
                awaiting_script_review: false,
                script_output: None,
                script_execution: crate::scripts::ExecutionMode::Captured,
                problem: None,
                abandoned: false,
                stale_check: fresh.previous.and_then(|run| run.stale_check),
            }
        };
        crate::history::affected(crate::history::Item::Id(run.id.clone()));
        run.problem = None;
        run.awaiting_script_review = false;
        run.script_output = None;
        save(&dir, "run.json", &run)?;
        let mut check = fresh.plan.check;
        let mut verified: Option<Plan> = None;
        for idx in 0..run.steps.len() {
            let result = (|| {
                let current = match verified.take() {
                    Some(plan) if plan.rows[idx].proof.is_some() => plan,
                    _ => {
                        let current = Inputs::read(host, root, temporary)?;
                        if current.stamp != input {
                            return Err(invalid(
                                "Manifest or profile choices changed. Review a new plan.",
                            ));
                        }
                        if let Some(check) = &mut check {
                            refresh(host, &current, check, &mut step_observer)?;
                        }
                        let current = Plan::from_check(
                            host,
                            Inputs::read(host, root, temporary)?,
                            check.as_ref(),
                        )?;
                        if current.input.stamp != input || current.rows.len() != run.steps.len() {
                            return Err(invalid("Environment inputs changed. Review a new plan."));
                        }
                        for (step, row) in run.steps.iter().zip(&current.rows) {
                            verify(step, row, check.as_ref())?;
                        }
                        current
                    }
                };
                let step = &run.steps[idx];
                let row = &current.rows[idx];
                if let Some(proof) = &row.proof {
                    if !matches!(step.progress, StepState::Confirmed { .. }) {
                        if matches!(
                            step.progress,
                            StepState::InProgress { .. } | StepState::Uncertain { .. }
                        ) && p.plan.rows[idx].proof.as_ref() != Some(proof)
                        {
                            return Err(invalid(
                                "The checked version or file changed. Review again.",
                            ));
                        }
                        run.steps[idx].progress = StepState::Confirmed {
                            proof: proof.clone(),
                            operation: None,
                        };
                        save(&dir, "run.json", &run)?;
                    }
                    verified = Some(current);
                    return Ok(());
                }
                let check_id = check
                    .as_ref()
                    .map(|c| c.generation.clone())
                    .unwrap_or_default();
                run.steps[idx].progress = StepState::InProgress {
                    check: check_id.clone(),
                };
                save(&dir, "run.json", &run)?;
                crate::history::affected(crate::history::Item::Id(
                    run.steps[idx].item.id().to_owned(),
                ));
                step_observer(&StepEvent::Applying {
                    item: run.steps[idx].item.clone(),
                    position: idx + 1,
                    total: run.steps.len(),
                })?;
                let mut rows = current.rows;
                let row = rows.swap_remove(idx);
                let operation = match (row.row.item, row.install) {
                    (Item::Tool(tool_id), Some(install)) => {
                        let outcome = install::execute(host, &lock, install.approve(), |event| {
                            install_observer(&tool_id, event)
                        })?;
                        if !outcome.no_op
                            && !outcome.outcome.is_some_and(install::Outcome::succeeded)
                        {
                            return Err(invalid(
                                "Dort could not confirm the package was installed. Check the tool in Tools and correct any install problem before resuming.",
                            ));
                        }
                        outcome.attempt_id
                    }
                    (Item::File(id), None) => {
                        let mut snapshot = current.input.files;
                        snapshot.files.retain(|file| file.mapping.id == id);
                        lifecycle::execute_environment(
                            host,
                            &lock,
                            planner::plan_environment(snapshot),
                            &id,
                            &mut observer,
                        )?
                    }
                    _ => return Err(invalid("No approved step is available. Review again.")),
                };
                let after = Inputs::read(host, root, temporary)?;
                if after.stamp != input {
                    return Err(invalid("Environment inputs changed while the step ran."));
                }
                if matches!(run.steps[idx].item, Item::Tool(_))
                    && let Some(check) = &mut check
                {
                    refresh(host, &after, check, &mut step_observer)?;
                }
                let confirmed = Plan::from_check(host, after, check.as_ref())?;
                let proof = confirmed
                    .rows
                    .get(idx)
                    .and_then(|row| row.proof.clone())
                    .ok_or_else(|| {
                        invalid("Result is uncertain. Check or repair the step before resuming.")
                    })?;
                run.steps[idx].progress = StepState::Confirmed { proof, operation };
                save(&dir, "run.json", &run)
            })();
            if let Err(error) = result {
                if let StepState::InProgress { check } = &run.steps[idx].progress {
                    run.steps[idx].progress = StepState::Uncertain {
                        check: check.clone(),
                    };
                }
                let diagnostic = match error {
                    Error::Parse(error) => match error.line {
                        Some(line) => format!(
                            "Manifest became invalid near line {line}. Fix dort.toml and review again."
                        ),
                        None => "Manifest became invalid. Fix dort.toml and review again.".into(),
                    },
                    error => error.to_string(),
                };
                run.problem = Some(diagnostic);
                save(&dir, "run.json", &run)?;
                break;
            }
        }
        if run.problem.is_none()
            && !run.scripts.is_empty()
            && let Err(error) = execute_script_phase(
                host,
                &lock,
                &dir,
                &p,
                &mut run,
                &mut check,
                scripts_approved,
                &mut step_observer,
                cancelled,
            )
        {
            for step in &mut run.scripts {
                if let StepState::InProgress { check } = &step.progress {
                    step.progress = StepState::Uncertain {
                        check: check.clone(),
                    };
                }
            }
            run.problem = Some(error.to_string());
            run.awaiting_script_review = false;
            save(&dir, "run.json", &run)?;
        }
        Ok(run)
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_script_phase(
    host: &HostContext,
    lock: &WriterLock,
    dir: &PrivateDir,
    approved: &Preview,
    run: &mut Run,
    check: &mut Option<Check>,
    scripts_approved: bool,
    step_observer: &mut impl FnMut(&StepEvent) -> Result<()>,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    let root = &approved.plan.input.files.repository;
    let temporary = &approved.plan.input.files.temporary_profiles;
    let input = Inputs::read(host, root, temporary)?;
    if input.stamp != run.input {
        return Err(invalid("Environment inputs changed. Review a new plan."));
    }
    if let Some(check) = check {
        refresh(host, &input, check, step_observer)?;
    }
    let plan = Plan::from_check(host, Inputs::read(host, root, temporary)?, check.as_ref())?;
    if plan.input.stamp != run.input || run.steps.len() != plan.rows.len() {
        return Err(invalid("Environment dependencies changed."));
    }
    for (step, row) in run.steps.iter().zip(&plan.rows) {
        verify(step, row, check.as_ref())?;
    }
    let mut current = ScriptPlan::prepare(host, &plan, approved.scripts.context())?;
    // Only an explicit approval for exactly this candidate can spawn a process.
    let approved_next = scripts_approved.then(|| approved.scripts.next()).flatten();
    settle_scripts(run, &current)?;
    if let Some(candidate) = current.next()
        && let Some(approved_candidate) = approved_next
        && approved_candidate.id == candidate.id
        && approved_candidate.fingerprint == candidate.fingerprint
        && approved_candidate
            .preview
            .as_ref()
            .map(|p| p.approval_fingerprint())
            == candidate.preview.as_ref().map(|p| p.approval_fingerprint())
    {
        let candidate = current.take_next().expect("candidate exists");
        let index = run
            .scripts
            .iter()
            .position(|step| step.id == candidate.id)
            .ok_or_else(|| invalid("Script was not part of the reviewed run."))?;
        if !matches!(run.scripts[index].progress, StepState::Pending) {
            return Err(invalid(
                "The previous attempt may have changed this machine. Review it in Scripts / History before retrying.",
            ));
        }
        let fingerprint = candidate
            .fingerprint
            .ok_or_else(|| invalid("Script change evidence unavailable."))?;
        let preview = candidate
            .preview
            .ok_or_else(|| invalid("Script review unavailable."))?;
        let context = approved
            .scripts
            .context()
            .ok_or_else(|| invalid("Git script context unavailable."))?;
        let git = crate::git::Git::new(
            context
                .git
                .clone()
                .ok_or_else(|| invalid("Git unavailable."))?,
        )?;
        if preview.review().declaration.execution == crate::scripts::ExecutionMode::Terminal {
            crate::scripts::require_foreground_terminal(&preview.review().declaration.id)?;
        }
        run.scripts[index].progress = StepState::InProgress {
            check: fingerprint.clone(),
        };
        save(dir, "run.json", run)?;
        crate::history::affected(crate::history::Item::Id(candidate.id.clone()));
        step_observer(&StepEvent::Applying {
            item: Item::Script(candidate.id),
            position: run.steps.len() + index + 1,
            total: run.steps.len() + run.scripts.len(),
        })?;
        let result = preview.approve().execute_with_evidence(
            host,
            &git,
            lock,
            crate::scripts::ExecutionEvidence {
                tools: &plan.tool_facts,
                after: &candidate.after,
                environment_run: Some(&run.id),
            },
            cancelled,
        )?;
        // Output stays in memory for the current CLI/TUI result, never in the record.
        run.script_execution = result.attempt.execution;
        run.script_output = Some(result.human());
        if result.attempt.status != crate::scripts::Status::Succeeded {
            return Err(invalid(format!(
                "Script {}: {}. The script may already have changed this machine. Review the attempt in Scripts / History before retrying.",
                result.attempt.script,
                result.attempt.status.label()
            )));
        }
        run.scripts[index].progress = StepState::Confirmed {
            proof: fingerprint,
            operation: Some(result.attempt.id),
        };
        save(dir, "run.json", run)?;
        // A script may change its own inputs, or other prerequisites. Recheck
        // everything before reporting completion or offering another script.
        let after = Inputs::read(host, root, temporary)?;
        if after.stamp != run.input {
            return Err(invalid(
                "Script changed the environment declarations. Review a new plan.",
            ));
        }
        if let Some(check) = check {
            refresh(host, &after, check, step_observer)?;
        }
        let after = Plan::from_check(host, Inputs::read(host, root, temporary)?, check.as_ref())?;
        for (step, row) in run.steps.iter().zip(&after.rows) {
            verify(step, row, check.as_ref())?;
        }
        current = ScriptPlan::prepare(host, &after, approved.scripts.context())?;
        settle_scripts(run, &current)?;
    }
    if run
        .scripts
        .iter()
        .all(|step| matches!(step.progress, StepState::Confirmed { .. }))
    {
        run.problem = None;
    } else if current.next().is_some() {
        run.awaiting_script_review = true;
        run.problem =
            Some("Scripts pending. Resume the environment to review the next script.".into());
    } else {
        run.awaiting_script_review = false;
        run.problem = Some("One or more scripts are not ready to run. Review the script rows in the environment plan and fix the listed problems before resuming.".into());
    }
    save(dir, "run.json", run)
}
fn settle_scripts(run: &mut Run, plan: &ScriptPlan) -> Result<()> {
    if run
        .scripts
        .iter()
        .map(|s| &s.id)
        .ne(plan.active_ids().iter())
    {
        return Err(invalid("Active scripts changed. Review a new run."));
    }
    for step in &mut run.scripts {
        let row = plan
            .status(&step.id)
            .ok_or_else(|| invalid("Script missing from current plan."))?;
        if row.status == crate::scripts::ChangeStatus::UpToDate {
            let proof = row
                .fingerprint
                .clone()
                .ok_or_else(|| invalid("Script success evidence missing."))?;
            if let StepState::Confirmed { proof: old, .. } = &step.progress {
                if old != &proof {
                    return Err(invalid(format!(
                        "Completed script {} changed. Review a new run.",
                        step.id
                    )));
                }
            } else {
                step.progress = StepState::Confirmed {
                    proof,
                    operation: None,
                };
            }
        } else if matches!(&step.progress, StepState::InProgress { check } | StepState::Uncertain { check } if row.reconciliation.as_ref() == Some(&(run.id.clone(), check.clone())))
        {
            step.progress = StepState::Pending;
        } else if !matches!(step.progress, StepState::Pending) {
            return Err(invalid(format!(
                "Script {} changed, or Dort could not confirm its result. Review the attempt in Scripts / History before resuming.",
                step.id
            )));
        }
    }
    Ok(())
}
