use dort_core::{
    Result,
    context::HostContext,
    history::{self, Action, Item, Outcome, Recorder},
};
use std::path::Path;

pub fn record<T>(
    host: &HostContext,
    action: Action,
    repository: Option<&Path>,
    items: Vec<Item>,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let recorder = Recorder::start(host, action, repository, items);
    let result = run();
    recorder.finish(if result.is_ok() {
        Outcome::Succeeded
    } else {
        Outcome::Failed
    });
    result
}

pub fn id(id: &str) -> Vec<Item> {
    vec![Item::Id(id.into())]
}

pub fn installed(result: &super::declared_tools::Installed) {
    if result.succeeded() {
        return;
    }
    let partial = result
        .results
        .iter()
        .filter_map(|r| r.report.as_ref())
        .any(|report| {
            report.possible_partial_effects
                || (super::installation::succeeded(report) && !report.no_op)
        });
    history::outcome(if partial {
        Outcome::Partial
    } else {
        Outcome::Failed
    });
}

pub fn environment(run: &dort_core::environment::Run) {
    if !run.complete() && !run.abandoned() {
        history::outcome(if run.may_have_effects() {
            Outcome::Partial
        } else {
            Outcome::Failed
        });
    }
}

pub fn updated(outcome: &dort_core::generated::UpdateOutcome, recovering: bool) {
    use dort_core::generated::UpdateOutcome;
    match outcome {
        UpdateOutcome::NotExchanged { .. } if !recovering => history::outcome(Outcome::Failed),
        UpdateOutcome::NeedsRecovery { .. } => history::outcome(Outcome::Partial),
        _ => {}
    }
}

pub fn converted(outcome: &dort_core::generated::ConvertOutcome) {
    if matches!(
        outcome,
        dort_core::generated::ConvertOutcome::NeedsRecovery { .. }
    ) {
        history::outcome(Outcome::Partial);
    }
}

pub fn template(outcome: &dort_core::template_files::Outcome) {
    if matches!(
        outcome,
        dort_core::template_files::Outcome::NeedsAttention { .. }
    ) {
        history::outcome(Outcome::Partial);
    }
}

pub fn secret(result: &dort_core::secrets::SecretResult) {
    if matches!(result.action, dort_core::secrets::SecretAction::Unchanged) {
        history::unchanged();
    } else if !result.directory_synced {
        history::outcome(Outcome::Partial);
    }
}

pub fn cleanup(outcome: &dort_core::sync::CleanupOutcome) {
    if let Some(failure) = &outcome.failure {
        history::outcome(
            if outcome.removed.is_empty() && failure.removed_entries.is_empty() {
                Outcome::Failed
            } else {
                Outcome::Partial
            },
        );
    }
}

pub fn deployed(result: &dort_core::generated::Published) {
    if result.record_warning.is_some() || !result.directory_synced {
        history::outcome(Outcome::Partial);
    }
}

use dort_core::{
    backups::{Backup, Catalog, Reference},
    history::JournalRef,
    journal::{Diagnosis, Phase},
    recovery::Operation,
};
use std::{collections::BTreeSet, path::PathBuf, time::UNIX_EPOCH};

#[derive(serde::Serialize)]
pub struct Entry {
    pub id: String,
    pub started_unix_millis: Option<u64>,
    pub action: Option<Action>,
    pub operation: &'static str,
    pub outcome: Outcome,
    pub repository: Option<PathBuf>,
    pub items: Vec<Item>,
    #[serde(skip_serializing)]
    pub backups: Vec<Reference>,
    pub journals: Vec<JournalRef>,
    pub legacy: bool,
}

pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub skipped: usize,
    pub events_unavailable: bool,
    pub legacy_unavailable: bool,
}

impl Snapshot {
    pub fn read(host: &HostContext, journals: Option<&[Diagnosis]>) -> Self {
        Self::project(history::read(host), journals)
    }

    #[cfg(test)]
    pub fn legacy(rows: &[Diagnosis]) -> Self {
        Self::project(
            Ok(history::Log {
                events: vec![],
                skipped: 0,
            }),
            Some(rows),
        )
    }

    fn project(log: Result<history::Log>, journals: Option<&[Diagnosis]>) -> Self {
        let events_unavailable = log.is_err();
        let legacy_unavailable = journals.is_none();
        let (events, skipped) = log.map_or_else(|_| (vec![], 0), |log| (log.events, log.skipped));
        let mut entries = Vec::with_capacity(events.len());
        let mut claimed = BTreeSet::new();
        for event in events {
            for key in &event.journals {
                claimed.insert((key.repository_id.clone(), key.transaction_id.clone()));
            }
            let operation = if let [key] = event.journals.as_slice() {
                journals
                    .unwrap_or_default()
                    .iter()
                    .find(|row| {
                        row.repository_id == key.repository_id
                            && row.transaction_id == key.transaction_id
                    })
                    .and_then(|row| row.summary.as_ref())
                    .map(|summary| summary.operation.label())
            } else {
                None
            };
            entries.push(Entry {
                id: event.id,
                started_unix_millis: Some(event.started_unix_millis),
                action: Some(event.action),
                operation: operation.unwrap_or_else(|| event.action.label()),
                outcome: event.outcome,
                repository: event.repository,
                items: event.items,
                backups: event.backups,
                journals: event.journals,
                legacy: false,
            });
        }
        for row in journals.unwrap_or_default() {
            if row.problem.is_some()
                || claimed.contains(&(row.repository_id.clone(), row.transaction_id.clone()))
            {
                continue;
            }
            let summary = row.summary.as_ref();
            let operation =
                summary.map_or_else(|| legacy_label(row.journal_schema), |s| s.operation.label());
            entries.push(Entry {
                id: row.transaction_id.clone(),
                started_unix_millis: summary.and_then(|s| {
                    s.updated?
                        .duration_since(UNIX_EPOCH)
                        .ok()?
                        .as_millis()
                        .try_into()
                        .ok()
                }),
                action: None,
                operation,
                outcome: match row.phase {
                    Some(Phase::Completed) => Outcome::Succeeded,
                    Some(Phase::RolledBack) => Outcome::RolledBack,
                    _ => Outcome::Interrupted,
                },
                repository: summary.map(|s| s.repository.clone()),
                items: summary
                    .into_iter()
                    .flat_map(|s| {
                        s.targets
                            .iter()
                            .cloned()
                            .map(Item::Path)
                            .chain(match &s.operation {
                                Operation::Tool { id, .. } => Some(Item::Id(id.clone())),
                                _ => None,
                            })
                    })
                    .collect(),
                backups: vec![],
                journals: vec![JournalRef {
                    repository_id: row.repository_id.clone(),
                    transaction_id: row.transaction_id.clone(),
                }],
                legacy: true,
            });
        }
        entries.sort_unstable_by(|a, b| {
            (b.started_unix_millis, &b.id).cmp(&(a.started_unix_millis, &a.id))
        });
        Self {
            entries,
            skipped,
            events_unavailable,
            legacy_unavailable,
        }
    }
}

fn legacy_label(schema: Option<u32>) -> &'static str {
    match schema {
        Some(1 | 2 | 4) => "File change",
        Some(3) => "Repository setup",
        Some(5 | 6) => "Tool declaration",
        Some(7 | 8) => "Sync",
        _ => "Earlier operation",
    }
}

pub fn item_label(item: &Item) -> std::borrow::Cow<'_, str> {
    match item {
        Item::Path(path) => path.to_string_lossy(),
        Item::Id(id) => id.into(),
    }
}

impl Entry {
    pub fn matches(&self, matches: impl Fn(&str) -> bool) -> bool {
        matches(&self.id)
            || matches(self.operation)
            || self.action.is_some_and(|action| matches(action.label()))
            || matches(self.outcome.label())
            || self
                .repository
                .as_ref()
                .is_some_and(|p| matches(&p.to_string_lossy()))
            || self.items.iter().any(|item| matches(&item_label(item)))
            || self
                .journals
                .iter()
                .any(|j| matches(&j.transaction_id) || matches(&j.repository_id))
    }

    pub fn related(&self, backup: &Backup) -> bool {
        self.backups.contains(&backup.reference())
            || ((self.legacy || self.outcome == Outcome::Interrupted)
                && backup
                    .journal()
                    .is_some_and(|key| self.journals.contains(key)))
    }

    pub fn saved_copies(&self, catalog: Option<&Catalog>) -> Vec<Reference> {
        let mut refs = self.backups.clone();
        if (self.legacy || self.outcome == Outcome::Interrupted)
            && let Some(catalog) = catalog
        {
            for backup in &catalog.rows {
                if self.related(backup) {
                    let reference = backup.reference();
                    if !refs.contains(&reference) {
                        refs.push(reference);
                    }
                }
            }
        }
        refs
    }
}
