mod resolve;
use crate::{Error, Result, adoption, context::HostContext, journal, lifecycle, state::WriterLock};
pub use resolve::{ResolveApproval, ResolvePreview, can_resolve, resolve_preview};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Operation {
    Files(crate::batch::Action),
    Setup,
    Handoff(crate::handoff::Action),
    Tool {
        id: String,
        change: Option<crate::tools::declaration::Change>,
    },
    Pin {
        live: bool,
    },
}

impl Operation {
    pub fn label(&self) -> &'static str {
        use crate::{batch::Action, tools::declaration::Change};
        match self {
            Self::Files(Action::Adopt) => "Adopt files",
            Self::Files(Action::Apply) => "Apply files",
            Self::Files(Action::Keep) => "Stop managing (keep files)",
            Self::Files(Action::Remove) => "Stop managing (remove files)",
            Self::Handoff(action) => action.label(),
            Self::Setup => "Set up repository",
            Self::Tool {
                change: Some(Change::Edit),
                ..
            } => "Edit tool declaration",
            Self::Tool {
                change: Some(Change::Remove),
                ..
            } => "Remove tool declaration",
            Self::Tool { .. } => "Add tool declaration",
            Self::Pin { live: true } => "Switch to checkout source",
            Self::Pin { live: false } => "Change pinned version",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub updated: Option<std::time::SystemTime>,
    pub operation: Operation,
    pub repository: PathBuf,
    pub targets: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub enum Eligibility {
    #[default]
    NotChecked,
    Available {
        effects: Vec<String>,
    },
    Unavailable(String),
}

impl Eligibility {
    pub fn available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

#[derive(Debug, Default)]
pub struct Actions {
    pub undo: Eligibility,
    pub resume: Eligibility,
    pub abandon: Eligibility,
    pub resolve: Eligibility,
}

const HANDOFF_REQUIRED: &str = "An earlier repository handoff is blocking this action. Inspect the handoff in Interruptions first.";

fn handoff_allows(blocker: &journal::Diagnosis, row: &journal::Diagnosis) -> bool {
    row.journal_schema == Some(crate::handoff_journal::SCHEMA)
        && row.repository_id == blocker.repository_id
        && row.transaction_id == blocker.transaction_id
}

pub fn details(
    host: &HostContext,
    repository: &str,
    transaction: &str,
) -> Result<journal::Diagnosis> {
    let mut row = journal::diagnose_transaction(host, repository, transaction)?;
    let guard = journal::write_blocker_for(host, crate::handoff_journal::SCHEMA)?;
    check_actions_with_guard(host, std::slice::from_mut(&mut row), Ok(guard));
    Ok(row)
}

pub fn check_actions(host: &HostContext, rows: &mut [journal::Diagnosis]) {
    let guard = journal::write_blocker_for(host, crate::handoff_journal::SCHEMA);
    check_actions_with_guard(host, rows, guard);
}

fn check_actions_with_guard(
    host: &HostContext,
    rows: &mut [journal::Diagnosis],
    handoff_guard: Result<Option<journal::Diagnosis>>,
) {
    fn effects<T: ToString>(result: Result<Vec<T>>) -> Eligibility {
        match result {
            Ok(effects) => Eligibility::Available {
                effects: effects
                    .into_iter()
                    .map(|effect| effect.to_string())
                    .collect(),
            },
            Err(error) => Eligibility::Unavailable(error.to_string()),
        }
    }
    let mut pin_guard = None;
    for row in rows {
        row.actions.resolve = resolve::check(host, row);
        if row.problem.is_some() || row.phase == Some(journal::Phase::RolledBack) {
            continue;
        }
        match &handoff_guard {
            Ok(Some(blocker)) if !handoff_allows(blocker, row) => {
                row.actions.undo = Eligibility::Unavailable(HANDOFF_REQUIRED.into());
                continue;
            }
            Err(error) => {
                row.actions.undo = Eligibility::Unavailable(error.to_string());
                continue;
            }
            _ => (),
        }
        match row.summary.as_ref().map(|s| &s.operation) {
            Some(Operation::Setup) if row.blocks_writes() => {
                use crate::bootstrap::{RecoveryAction, recovery_preview};
                let review = |action| {
                    recovery_preview(host, &row.repository_id, &row.transaction_id, action)
                        .map(|p| p.effects)
                };
                row.actions.resume = effects(review(RecoveryAction::Resume));
                row.actions.abandon = effects(review(RecoveryAction::Abandon));
            }
            Some(Operation::Setup | Operation::Pin { .. }) if !row.blocks_writes() => {}
            Some(_) => {
                if row.journal_schema != Some(crate::pin_journal::SCHEMA)
                    && let Err(error) =
                        pin_guard.get_or_insert_with(|| crate::pin_journal::guard_pending(host))
                {
                    row.actions.undo = Eligibility::Unavailable(error.to_string());
                    continue;
                }
                row.actions.undo = effects(preview_row(host, row).map(|p| p.changes));
            }
            None => {}
        }
    }
}

pub(crate) fn changed(path: &std::path::Path, manifest: bool) -> Error {
    if manifest {
        Error::Invalid("dort.toml or its saved copy changed. Review the current mapping in Files. Use Backups for a separate copy.".into())
    } else {
        Error::Invalid(format!(
            "{path:?} or its saved copy changed. Check the file before continuing."
        ))
    }
}

pub(crate) struct UndoEffect {
    path: PathBuf,
    action: &'static str,
}

impl UndoEffect {
    pub(crate) fn manifest(path: &std::path::Path) -> Self {
        Self {
            path: path.to_owned(),
            action: "Restore dort.toml",
        }
    }

    pub(crate) fn pins(path: &std::path::Path) -> Self {
        Self {
            path: path.to_owned(),
            action: "Restore released pins",
        }
    }

    pub(crate) fn file(
        before: &crate::observation::Entry,
        staged: &crate::observation::Entry,
    ) -> Self {
        use crate::observation::Kind;
        let action = match (&before.kind, &staged.kind) {
            (Kind::Regular, _) => "Restore file",
            (Kind::Symlink, _) => "Restore link",
            (Kind::Missing, Kind::Directory) => "Remove empty folder",
            (Kind::Missing, Kind::Symlink) => "Remove link",
            (Kind::Missing, _) => "Remove file",
            _ => "Restore previous state",
        };
        Self {
            path: before.path.clone(),
            action,
        }
    }
}

#[derive(Serialize)]
pub struct Preview {
    pub schema: u32,
    pub preview_only: bool,
    pub repository_id: String,
    pub transaction_id: String,
    pub journal_schema: u32,
    pub effects: Vec<PathBuf>,
    pub journal_head_sha256: String,
    #[serde(skip)]
    title: String,
    #[serde(skip)]
    changes: Vec<String>,
    #[serde(skip)]
    binding: String,
}

impl Preview {
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn changes(&self) -> &[String] {
        &self.changes
    }
}

pub struct Approval(Preview);
impl Approval {
    pub fn from_preview(preview: Preview) -> Result<Self> {
        if journal::digest(journal::encode(&preview)?.as_bytes()) != preview.binding {
            return Err(Error::Invalid(
                "The Undo review changed. Open a new review in History or Interruptions.".into(),
            ));
        }
        Ok(Self(preview))
    }
}

pub fn preview(host: &HostContext, repository_id: &str, transaction_id: &str) -> Result<Preview> {
    let diagnosis = journal::diagnose_transaction(host, repository_id, transaction_id)?;
    if let Some(blocker) = journal::write_blocker_for(host, crate::handoff_journal::SCHEMA)?
        && !handoff_allows(&blocker, &diagnosis)
    {
        return Err(Error::Invalid(HANDOFF_REQUIRED.into()));
    }
    if diagnosis.problem.is_none() && diagnosis.journal_schema != Some(crate::pin_journal::SCHEMA) {
        crate::pin_journal::guard_pending(host)?;
    }
    preview_row(host, &diagnosis)
}

fn preview_row(host: &HostContext, diagnosis: &journal::Diagnosis) -> Result<Preview> {
    if let Some(reason) = diagnosis.verification_problem() {
        return Err(Error::Invalid(format!(
            "{reason} Dort cannot undo it safely. Open Interruptions to review the available actions."
        )));
    }
    let repository_id = diagnosis.repository_id.as_str();
    let transaction_id = diagnosis.transaction_id.as_str();
    let schema = diagnosis.journal_schema.unwrap_or(0);
    let (head, effects) = match schema {
        1 => adoption::rollback_preview(host, repository_id, transaction_id)?,
        2 => lifecycle::rollback_preview(host, repository_id, transaction_id)?,
        4 => crate::batch_execution::rollback_preview(host, repository_id, transaction_id)?,
        crate::handoff_journal::SCHEMA => {
            crate::handoff_journal::rollback_preview(host, repository_id, transaction_id)?
        }
        crate::pin_journal::SCHEMA => {
            crate::pin_journal::rollback_preview(host, repository_id, transaction_id)?
        }
        5 | 6 => crate::tools::declaration::rollback_preview(host, repository_id, transaction_id)?,
        3 => {
            return Err(Error::Invalid(
                "Undo is not available for repository setup. Open Interruptions to review the available actions."
                    .into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "Dort does not recognize this operation type and cannot undo it safely. Leave the saved files in place."
                    .into(),
            ));
        }
    };
    let title = match diagnosis.summary.as_ref().map(|s| &s.operation) {
        Some(Operation::Tool { id, change }) => {
            use crate::tools::declaration::Change;
            match change {
                None => format!("Remove the declaration for {id}"),
                Some(Change::Edit) => format!("Restore the previous declaration for {id}"),
                Some(Change::Remove) => format!("Restore the declaration for {id}"),
            }
        }
        Some(operation) => format!("Undo: {}", operation.label()),
        None => "Undo operation".into(),
    };
    let (effects, changes) = effects
        .into_iter()
        .map(|effect| {
            let description = format!("{}: {:?}", effect.action, effect.path);
            (effect.path, description)
        })
        .unzip();
    let mut report = Preview {
        title,
        changes,
        schema: 1,
        preview_only: true,
        repository_id: repository_id.into(),
        transaction_id: transaction_id.into(),
        journal_schema: schema,
        effects,
        journal_head_sha256: head,
        binding: String::new(),
    };
    report.binding = journal::digest(journal::encode(&report)?.as_bytes());
    Ok(report)
}

pub fn execute(host: &HostContext, lock: &WriterLock, approval: Approval) -> Result<()> {
    execute_with_observer(host, lock, approval, |_| Ok(()))
}

/// The same guarded dispatch with metadata-only progress. Observer errors retain intent.
pub fn execute_with_observer(
    host: &HostContext,
    lock: &WriterLock,
    approval: Approval,
    observer: impl FnMut(&adoption::Event) -> Result<()>,
) -> Result<()> {
    lock.check_context(host)?;
    let old = approval.0;
    let fresh = preview(host, &old.repository_id, &old.transaction_id)?;
    if fresh.binding != old.binding {
        return Err(Error::Invalid("The operation changed after the Undo review. Open a new review in History or Interruptions.".into()));
    }
    if crate::history::has_active() {
        let key = crate::history::JournalRef {
            repository_id: fresh.repository_id.clone(),
            transaction_id: fresh.transaction_id.clone(),
        };
        if let Ok(row) =
            journal::diagnose_transaction(host, &key.repository_id, &key.transaction_id)
            && let Some(summary) = row.summary
        {
            crate::history::repository(&summary.repository);
            for path in summary.targets {
                crate::history::affected(crate::history::Item::Path(path));
            }
        }
        for copy in crate::backups::transaction_copies(host, &key) {
            crate::history::backup(copy);
        }
    }
    match fresh.journal_schema {
        1 => adoption::rollback(
            host,
            lock,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        2 => lifecycle::rollback(
            host,
            lock,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        4 => crate::batch::rollback(
            host,
            lock,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        crate::handoff_journal::SCHEMA => crate::handoff_journal::rollback(
            host,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        crate::pin_journal::SCHEMA => crate::pin_journal::rollback(
            host,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        5 | 6 => crate::tools::declaration::rollback(
            host,
            lock,
            &fresh.repository_id,
            &fresh.transaction_id,
            observer,
        ),
        _ => unreachable!(),
    }
}
