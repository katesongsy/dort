//! Review-only script phase following the existing tool/file transaction.
use super::*;
use crate::{
    git::Git,
    scripts::{self, AutoCandidate, ChangeStatus},
};

/// Frontends supply trusted Git and an explicit PATH; core never discovers them.
#[derive(Clone, Serialize)]
pub struct ScriptContext {
    pub git: Option<PathBuf>,
    pub search_dirs: Vec<PathBuf>,
}
impl ScriptContext {
    pub fn new(git: Option<PathBuf>, search_dirs: Vec<PathBuf>) -> Self {
        Self { git, search_dirs }
    }
}
#[derive(Serialize)]
pub struct ScriptRow<'a> {
    id: &'a str,
    status: ChangeStatus,
    reason: Option<&'a str>,
    fingerprint: Option<&'a str>,
}
impl ScriptRow<'_> {
    pub(super) fn human(&self) -> String {
        format!(
            "Script {}: {}{}",
            self.id,
            self.status.label(),
            self.reason.map_or(String::new(), |r| format!(" ({r})"))
        )
    }
}
pub(super) struct ScriptPlan {
    candidates: Vec<AutoCandidate>,
    context: Option<ScriptContext>,
}
impl ScriptPlan {
    pub(super) fn prepare(
        host: &HostContext,
        plan: &Plan,
        context: Option<&ScriptContext>,
    ) -> Result<Self> {
        if plan.input.manifest.scripts.is_empty() {
            return Ok(Self {
                candidates: vec![],
                context: None,
            });
        }
        let git = context
            .and_then(|ctx| ctx.git.clone())
            .map(Git::new)
            .transpose()?;
        let dirs = context.map_or(&[][..], |ctx| ctx.search_dirs.as_slice());
        let ready = plan.rows.iter().all(|r| r.proof.is_some());
        let candidates = scripts::auto_candidates(
            host,
            &plan.input.files.repository,
            &plan.input.files.temporary_profiles,
            git.as_ref(),
            dirs,
            &plan.tool_facts,
            ready,
        )?;
        Ok(Self {
            candidates,
            context: context.cloned(),
        })
    }
    pub(super) fn blocked(&self) -> bool {
        self.candidates.iter().any(|row| {
            matches!(
                row.status,
                ChangeStatus::Blocked | ChangeStatus::Interrupted
            )
        })
    }
    pub(super) fn active_ids(&self) -> Vec<String> {
        self.candidates
            .iter()
            .filter(|row| !matches!(row.status, ChangeStatus::Manual | ChangeStatus::Inactive))
            .map(|r| r.id.clone())
            .collect()
    }
    pub(super) fn next(&self) -> Option<&AutoCandidate> {
        // Never skip an earlier failure/blocked prerequisite to launch a later script.
        self.candidates
            .iter()
            .find(|r| {
                !matches!(
                    r.status,
                    ChangeStatus::Manual | ChangeStatus::Inactive | ChangeStatus::UpToDate
                )
            })
            .filter(|r| r.status.eligible())
    }
    pub(super) fn rows(&self) -> Vec<ScriptRow<'_>> {
        self.candidates
            .iter()
            .map(|r| ScriptRow {
                id: &r.id,
                status: r.status,
                reason: r.reason.as_deref(),
                fingerprint: r.fingerprint.as_deref(),
            })
            .collect()
    }
    pub(super) fn binding(&self) -> Result<String> {
        digest(&(
            &self.context,
            self.rows(),
            self.candidates
                .iter()
                .map(|r| &r.reconciliation)
                .collect::<Vec<_>>(),
            self.next()
                .and_then(|n| n.preview.as_ref())
                .map(|p| p.approval_fingerprint()),
        ))
    }
    pub(super) fn review(&self) -> Option<&scripts::Review> {
        self.next()?.preview.as_ref().map(scripts::Preview::review)
    }
    pub(super) fn status(&self, id: &str) -> Option<&AutoCandidate> {
        self.candidates.iter().find(|row| row.id == id)
    }
    pub(super) fn take_next(&mut self) -> Option<AutoCandidate> {
        let id = self.next()?.id.clone();
        let index = self.candidates.iter().position(|r| r.id == id)?;
        Some(self.candidates.remove(index))
    }
    pub(super) fn context(&self) -> Option<&ScriptContext> {
        self.context.as_ref()
    }
    pub(super) fn human(&self) -> String {
        use std::fmt::Write;
        let mut text = String::new();
        if self.candidates.is_empty() {
            return text;
        }
        let _ = writeln!(text, "\nScripts (after files and tools):");
        for row in &self.candidates {
            let _ = writeln!(text, "  {}: {}", row.id, row.status.label());
            if let Some(reason) = &row.reason {
                let _ = writeln!(text, "    {reason}");
            }
        }
        if let Some(review) = self.review() {
            let _ = writeln!(
                text,
                "\nDedicated script review: {}\nSource: {:?}\nRevision: {:?}\nDirty source: {}\nSource SHA-256: {}\nInterpreter: {:?}\nArguments: {:?}\nTimeout: {}s\nPATH: {:?}\nRequired tools: {:?}\nRequired files: {:?}\nAfter: {:?}\nWorking directory: private snapshot\n{}",
                review.declaration.id,
                review.declaration.source,
                review.revision,
                review.dirty_source,
                review.source_sha256,
                review.interpreter,
                review.declaration.args,
                review.declaration.timeout_seconds,
                review.search_dirs,
                review.declaration.requires,
                review.declaration.requires_files,
                review.declaration.after,
                scripts::WARNING
            );
            for (id, commit) in &review.pinned_required_files {
                let _ = writeln!(text, "Required pinned file {id}: {commit}");
            }
            for file in &review.required_files {
                let _ = writeln!(
                    text,
                    "Verified file: {:?}; SHA-256: {:?}",
                    file.path, file.sha256
                );
            }
            let _ = writeln!(text, "\n--- Source ---");
            escaped_lines(&mut text, &review.source_text);
            let _ = writeln!(text, "--- End source ---");
            for input in &review.inputs {
                let _ = writeln!(
                    text,
                    "\n--- Input {:?} SHA-256 {} ---",
                    input.path, input.sha256
                );
                escaped_lines(&mut text, &input.text);
                let _ = writeln!(text, "--- End input ---");
            }
            let _ = writeln!(
                text,
                "\nOnly this reviewed script may run. Later scripts require fresh review."
            );
        } else if self.candidates.iter().any(|r| {
            !matches!(
                r.status,
                ChangeStatus::Manual | ChangeStatus::Inactive | ChangeStatus::UpToDate
            )
        }) {
            let _ = writeln!(
                text,
                "\nPending scripts will need a separate review after prerequisite steps."
            );
        }
        text
    }
}
fn escaped_lines(text: &mut String, source: &str) {
    for c in source.chars() {
        if c == '\n' || c == ' ' || c.is_ascii_graphic() {
            text.push(c);
        } else {
            text.extend(c.escape_default());
        }
    }
    text.push('\n');
}
