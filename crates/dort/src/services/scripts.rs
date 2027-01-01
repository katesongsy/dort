//! Shared CLI/TUI workflow. Provider checks and execution need distinct reviews.
use super::{declared_tools, presentation};
use dort_core::{
    Error, Result,
    context::HostContext,
    git::Git,
    scripts::{self, ExecutionEvidence, Policy, Preview, RunResult, ToolFacts},
    state::WriterLock,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid(reason.into())
}
pub enum Preparation {
    Check(Box<CheckReview>),
    Run(Box<RunReview>),
}
struct Scope {
    root: PathBuf,
    profiles: Vec<String>,
    id: String,
    git: PathBuf,
    dirs: Vec<PathBuf>,
}
impl Scope {
    fn preview(&self, host: &HostContext) -> Result<Preview> {
        Preview::prepare(
            host,
            &self.root,
            &self.profiles,
            &self.id,
            &Git::new(self.git.clone())?,
            &self.dirs,
        )
    }
}
pub struct CheckReview {
    scope: Scope,
    input: declared_tools::Input,
    preview: declared_tools::CheckPreview,
    binding: Vec<u8>,
}
pub struct CheckApproval {
    scope: Scope,
    input: declared_tools::Input,
    approved: declared_tools::CheckApproval,
    binding: Vec<u8>,
}
pub struct RunReview {
    scope: Scope,
    preview: Preview,
    tool_check: Option<(declared_tools::Input, Vec<u8>)>,
    facts: ToolFacts,
    after: BTreeMap<String, String>,
}
pub struct RunApproval {
    review: RunReview,
    cancel: Arc<AtomicBool>,
}
pub fn prepare(
    host: &HostContext,
    root: &Path,
    profiles: &[String],
    id: &str,
) -> Result<Preparation> {
    if rustix::process::geteuid().as_raw() == 0 {
        return Err(invalid("Run Dort as a normal user, not root."));
    }
    let scope = Scope {
        root: root.to_owned(),
        profiles: profiles.to_vec(),
        id: id.to_owned(),
        git: crate::environment::resolve_git()?,
        dirs: crate::environment::absolute_search_path(),
    };
    let preview = scope.preview(host)?;
    if preview.review().declaration.requires.is_empty() {
        return Ok(Preparation::Run(Box::new(RunReview::new(
            host,
            scope,
            preview,
            None,
            ToolFacts::new(),
        )?)));
    }
    let input = declared_tools::Input {
        manifest: root.join("dort.toml"),
        profiles: profiles.to_vec(),
        detection: crate::environment::inspection_inputs(),
    };
    let check = input.prepare_for_tools(host, false)?;
    let binding = serde_json::to_vec(&check.review())
        .map_err(|_| invalid("Could not encode tool review."))?;
    Ok(Preparation::Check(Box::new(CheckReview {
        scope,
        input,
        preview: check,
        binding,
    })))
}
impl CheckReview {
    pub fn review_scope(&self) -> (&Path, Vec<&str>) {
        (
            &self.scope.root,
            self.preview
                .review()
                .scope
                .active_profiles
                .iter()
                .map(String::as_str)
                .collect(),
        )
    }
    pub fn human(&self) -> String {
        format!(
            "Step 1 of 2: Check required tools for script {:?}\nOnly these reviewed checks run. Step 2 reviews the exact script before execution.\n\n{}",
            self.scope.id,
            presentation::check_review(&self.preview.review())
        )
    }
    pub fn approve(self) -> CheckApproval {
        CheckApproval {
            scope: self.scope,
            input: self.input,
            approved: self.preview.approve(),
            binding: self.binding,
        }
    }
}
impl CheckApproval {
    pub fn execute(self, host: &HostContext) -> Result<RunReview> {
        let checked = self.approved.check(host)?;
        let preview = self.scope.preview(host)?;
        let facts = scripts::verified_tool_facts(&checked.reconciliation.plan.rows);
        RunReview::new(
            host,
            self.scope,
            preview,
            Some((self.input, self.binding)),
            facts,
        )
    }
}
impl RunReview {
    fn new(
        host: &HostContext,
        scope: Scope,
        preview: Preview,
        tool_check: Option<(declared_tools::Input, Vec<u8>)>,
        facts: ToolFacts,
    ) -> Result<Self> {
        if let Some(id) = preview
            .review()
            .declaration
            .requires
            .iter()
            .find(|id| !facts.contains_key(*id))
        {
            return Err(invalid(format!(
                "Required tool {id} is not verified as installed."
            )));
        }
        let after =
            scripts::predecessor_evidence(host, &scope.root, &preview.review().declaration)?;
        Ok(Self {
            scope,
            preview,
            tool_check,
            facts,
            after,
        })
    }
    pub fn root(&self) -> &Path {
        &self.scope.root
    }
    pub fn checked_tools(&self) -> bool {
        self.tool_check.is_some()
    }
    pub fn review_scope(&self) -> (&Path, Vec<&str>) {
        (
            &self.scope.root,
            self.preview
                .review()
                .active_profiles
                .iter()
                .map(String::as_str)
                .collect(),
        )
    }
    pub fn human(&self) -> String {
        let mut text = review_text(self.preview.review());
        if self.checked_tools() {
            text.insert_str(
                0,
                "Step 2 of 2: Required tools checked. Review script execution separately.\n\n",
            );
        }
        if self.preview.review().declaration.policy == Policy::OnChange
            && let Ok(fingerprint) = self.preview.change_fingerprint(&self.facts, &self.after)
        {
            text.push_str(&format!(
                "\nExplicit on-change rerun. Change fingerprint: {fingerprint}\n"
            ));
        }
        text
    }
    pub fn approve(self) -> RunApproval {
        RunApproval {
            review: self,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}
impl RunApproval {
    pub fn execution_mode(&self) -> scripts::ExecutionMode {
        self.review.preview.review().declaration.execution
    }
    pub fn root(&self) -> &Path {
        self.review.root()
    }
    pub fn profiles(&self) -> &[String] {
        &self.review.scope.profiles
    }
    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
    pub fn execute(self, host: &HostContext, cancelled: impl Fn() -> bool) -> Result<RunResult> {
        let lock = WriterLock::acquire(host)?;
        let RunReview {
            scope,
            preview,
            tool_check,
            facts,
            after,
        } = self.review;
        if let Some((input, binding)) = tool_check {
            let check = input.prepare_for_tools(host, false)?;
            if serde_json::to_vec(&check.review())
                .map_err(|_| invalid("Could not encode tool review."))?
                != binding
            {
                return Err(invalid("Package-manager review changed. Review it again."));
            }
            let checked = check.approve().check(host)?;
            if scripts::verified_tool_facts(&checked.reconciliation.plan.rows) != facts {
                return Err(invalid("Required tools changed. Review again."));
            }
        }
        if scripts::predecessor_evidence(host, &scope.root, &preview.review().declaration)? != after
        {
            return Err(invalid("Required script evidence changed. Review again."));
        }
        preview.approve().execute_with_evidence(
            host,
            &Git::new(scope.git)?,
            &lock,
            ExecutionEvidence {
                tools: &facts,
                after: &after,
                environment_run: None,
            },
            || self.cancel.load(Ordering::Relaxed) || cancelled(),
        )
    }
}
pub fn review_text(review: &scripts::Review) -> String {
    presentation::safe(&review.human())
}
pub fn result_text(result: &RunResult) -> String {
    presentation::safe(&result.human())
}
pub fn recovery_text(review: &scripts::RecoveryReview) -> String {
    use std::fmt::Write;
    let mut text = format!(
        "Script {} — {}\nAttempt: {}\n\nWhat will happen:\n",
        review.script,
        review.status.label(),
        review.attempt
    );
    if review.reconcile {
        text.push_str("Record that you checked and addressed any changes from this attempt.\n");
    }
    if review.cleanup {
        text.push_str("Remove only the reviewed private snapshot.\n");
    }
    let _ = writeln!(text, "{}\n", review.warning);
    if let Some(snapshot) = &review.snapshot {
        let _ = writeln!(text, "Snapshot: {}", snapshot.display());
    }
    for entry in &review.entries {
        let _ = writeln!(text, "  {}", entry.display());
    }
    text
}
pub fn recovery_result(result: &scripts::RecoveryResult) -> String {
    format!(
        "Attempt {}: {}.\nChanges acknowledged: {}.\nSnapshot removed: {}.{}",
        result.attempt.id,
        result.attempt.status.label(),
        if result.attempt.reconciled_at.is_some() {
            "Yes"
        } else {
            "No"
        },
        if result.attempt.snapshot_cleaned {
            "Yes"
        } else {
            "No"
        },
        result
            .cleanup_error
            .as_ref()
            .map_or(String::new(), |e| format!("\nCleanup needs attention: {e}"))
    )
}
