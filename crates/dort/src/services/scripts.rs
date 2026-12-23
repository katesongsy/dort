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
    pub fn human(&self) -> String {
        format!(
            "Check required tools for script {:?}\n\n{}\nOnly these reviewed checks run. Script execution needs its own review.",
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
    pub fn human(&self) -> String {
        let mut text = review_text(self.preview.review());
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
    use std::fmt::Write;
    let mut text = format!(
        "Repository: {:?}\nScript: {:?}\nSource: {:?}\nRevision: {:?}\nDirty source: {}\nInterpreter: {:?}\nArguments: {:?}\nTimeout: {}s\nSource SHA-256: {}\nPATH: {:?}\nRequired tools: {:?}\nRequired files: {:?}\nAfter: {:?}\nWorking directory: private script snapshot.\n{}\n\n--- Source ---\n",
        review.repository,
        review.declaration.id,
        review.declaration.source,
        review.revision,
        review.dirty_source,
        review.interpreter,
        review.declaration.args,
        review.declaration.timeout_seconds,
        review.source_sha256,
        review.search_dirs,
        review.declaration.requires,
        review.declaration.requires_files,
        review.declaration.after,
        scripts::WARNING
    );
    fn escaped(text: &mut String, value: &str) {
        for c in value.chars() {
            if c == '\n' || c == ' ' || c.is_ascii_graphic() {
                text.push(c)
            } else {
                text.extend(c.escape_default())
            }
        }
        text.push('\n');
    }
    escaped(&mut text, &review.source_text);
    let _ = writeln!(text, "--- End source ---");
    for (id, commit) in &review.pinned_required_files {
        let _ = writeln!(text, "Required pinned file {id}: {commit}");
    }
    for entry in &review.required_files {
        let _ = writeln!(
            text,
            "Verified file: {:?}; SHA-256: {:?}",
            entry.path, entry.sha256
        );
    }
    for input in &review.inputs {
        let _ = writeln!(
            text,
            "--- Input {:?} SHA-256 {} (dirty: {}) ---",
            input.path, input.sha256, input.dirty
        );
        escaped(&mut text, &input.text);
        let _ = writeln!(text, "--- End input ---");
    }
    presentation::safe(&text)
}
pub fn result_text(result: &RunResult) -> String {
    format!(
        "Attempt {}: {:?} (exit: {:?}, signal: {:?})\nstdout:\n{}\nstderr:\n{}{}{}",
        result.attempt.id,
        result.attempt.status,
        result.attempt.exit_code,
        result.attempt.signal,
        result.stdout,
        result.stderr,
        if result.attempt.stdout_truncated || result.attempt.stderr_truncated {
            "\nOutput truncated."
        } else {
            ""
        },
        if result.attempt.snapshot_cleaned {
            ""
        } else {
            "\nPrivate snapshot may remain. Review recovery in Scripts History."
        }
    )
}
pub fn recovery_text(review: &scripts::RecoveryReview) -> String {
    format!(
        "Script {:?}, attempt {}: {:?}\nAcknowledge effects: {}\nClean snapshot: {}\nSnapshot: {:?}\nReviewed entries: {:#?}\n\n{}",
        review.script,
        review.attempt,
        review.status,
        review.reconcile,
        review.cleanup,
        review.snapshot,
        review.entries,
        review.warning
    )
}
pub fn recovery_result(result: &scripts::RecoveryResult) -> String {
    format!(
        "Attempt {}: {:?}. Reconciled: {}. Snapshot cleaned: {}.{}",
        result.attempt.id,
        result.attempt.status,
        result.attempt.reconciled_at.is_some(),
        result.attempt.snapshot_cleaned,
        result
            .cleanup_error
            .as_ref()
            .map_or(String::new(), |e| format!("\nCleanup needs attention: {e}"))
    )
}
