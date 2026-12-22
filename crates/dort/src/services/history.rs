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
    if run.awaiting_script_review() && !run.may_have_effects() {
        history::unchanged();
    } else if !run.complete() && !run.abandoned() {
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
    backups::{Backup, Index, Reference},
    history::{JournalRef, PastJournal},
    journal::Diagnosis,
    search::Query,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::UNIX_EPOCH,
};

#[derive(Clone, serde::Serialize)]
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
    pub next: Option<history::Cursor>,
}

impl Snapshot {
    pub fn read_page(host: &HostContext, after: Option<&history::Cursor>) -> Self {
        match history::page(host, after) {
            Ok(page) => {
                let mut snapshot = Self::project(Ok(page.log), Some(&page.archive));
                snapshot.next = page.next;
                snapshot
            }
            Err(error) if after.is_none() => Self::read_journals(host, Err(error)),
            Err(error) => Self::project(Err(error), None),
        }
    }
    pub fn read_search(host: &HostContext, query: &Query, after: Option<&history::Cursor>) -> Self {
        match history::search(host, query, after) {
            Ok(page) => {
                let mut snapshot = Self::project(Ok(page.log), Some(&page.archive));
                snapshot.next = page.next;
                snapshot
            }
            Err(error) if after.is_none() => {
                let mut snapshot = Self::read_journals(host, Err(error));
                snapshot
                    .entries
                    .retain(|entry| entry.matches(|value| query.matches(value)));
                snapshot
            }
            Err(error) => Self::project(Err(error), None),
        }
    }

    pub fn read_saved(host: &HostContext) -> Self {
        let log = history::read(host);
        if log.is_ok()
            && let Ok(archive) = history::archive(host)
        {
            return Self::project(log, Some(&archive));
        }
        Self::read_journals(host, log)
    }

    fn read_journals(host: &HostContext, log: Result<history::Log>) -> Self {
        let journals = dort_core::journal::diagnose(host).map(|rows| Self::project_journals(&rows));
        Self::project(log, journals.as_deref().ok())
    }

    pub fn read_backup(host: &HostContext, id: &str, index: Option<&Index<'_>>) -> Result<Self> {
        let matched = history::read_backup(host, id, index)?;
        Ok(Self::project(Ok(matched.log), Some(&matched.archive)))
    }

    fn project_journals(rows: &[Diagnosis]) -> Vec<PastJournal> {
        rows.iter()
            .filter_map(PastJournal::from_diagnosis)
            .collect()
    }

    pub fn read_id(host: &HostContext, id: &str) -> Result<Self> {
        let fallback = |error| {
            let mut snapshot = Self::read_journals(host, Err(error));
            snapshot.entries.retain(|entry| entry.id == id);
            Ok(snapshot)
        };
        let event = match history::read_event(host, id) {
            Ok(event) => event,
            Err(error) => return fallback(error),
        };
        let journals = match &event {
            Some(event) if event.operation.is_some() || event.journals.len() != 1 => {
                Some(Vec::new())
            }
            Some(event) => {
                let key = &event.journals[0];
                dort_core::journal::diagnose_transaction(
                    host,
                    &key.repository_id,
                    &key.transaction_id,
                )
                .ok()
                .and_then(|row| PastJournal::from_diagnosis(&row))
                .map(|row| vec![row])
            }
            None => match history::archived_id(host, id) {
                Ok(Some(archive)) if !archive.is_empty() => Some(archive),
                Ok(_) => dort_core::journal::diagnose_id(host, id)
                    .ok()
                    .map(|rows| Self::project_journals(&rows)),
                Err(error) => return fallback(error),
            },
        };
        Ok(Self::project(
            Ok(history::Log {
                events: event.into_iter().collect(),
                skipped: 0,
            }),
            journals.as_deref(),
        ))
    }

    #[cfg(test)]
    pub fn legacy(rows: &[Diagnosis]) -> Self {
        Self::project(
            Ok(history::Log {
                events: vec![],
                skipped: 0,
            }),
            Some(&Self::project_journals(rows)),
        )
    }

    fn project(log: Result<history::Log>, journals: Option<&[PastJournal]>) -> Self {
        let events_unavailable = log.is_err();
        let legacy_unavailable = journals.is_none();
        let (events, skipped) = log.map_or_else(|_| (vec![], 0), |log| (log.events, log.skipped));
        let mut entries = Vec::with_capacity(events.len());
        let by_key: BTreeMap<_, _> = journals
            .unwrap_or_default()
            .iter()
            .map(|row| {
                (
                    (
                        row.key.repository_id.as_str(),
                        row.key.transaction_id.as_str(),
                    ),
                    row,
                )
            })
            .collect();
        let mut claimed = BTreeSet::new();
        for event in events {
            for key in &event.journals {
                claimed.insert((key.repository_id.clone(), key.transaction_id.clone()));
            }
            let operation = event
                .operation
                .as_ref()
                .map(|operation| operation.label())
                .or_else(|| {
                    let [key] = event.journals.as_slice() else {
                        return None;
                    };
                    by_key
                        .get(&(key.repository_id.as_str(), key.transaction_id.as_str()))?
                        .summary
                        .as_ref()
                        .map(|summary| summary.operation.label())
                });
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
            if claimed.contains(&(
                row.key.repository_id.clone(),
                row.key.transaction_id.clone(),
            )) {
                continue;
            }
            let summary = row.summary.as_ref();
            let operation = row.operation_label();
            entries.push(Entry {
                id: row.key.transaction_id.clone(),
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
                outcome: row.outcome(),
                repository: summary.map(|s| s.repository.clone()),
                items: summary.into_iter().flat_map(Item::from_summary).collect(),
                backups: vec![],
                journals: vec![row.key.clone()],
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
            next: None,
        }
    }
}

pub fn item_label(item: &Item) -> std::borrow::Cow<'_, str> {
    match item {
        Item::Path(path) => path.to_string_lossy(),
        Item::Id(id) => id.into(),
    }
}

impl Entry {
    pub fn timestamp(&self) -> String {
        let Some(time) = self
            .started_unix_millis
            .and_then(|ms| time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).ok())
        else {
            return "Unknown".into();
        };
        format!(
            "{} {:02}:{:02}:{:02} UTC",
            time.date(),
            time.hour(),
            time.minute(),
            time.second()
        )
    }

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

    pub fn may_have_copies(&self) -> bool {
        !self.backups.is_empty()
            || ((self.legacy || self.outcome == Outcome::Interrupted) && !self.journals.is_empty())
    }

    pub fn indexed_copies(&self, index: Option<&Index<'_>>) -> Vec<Reference> {
        self.copy_references(index).0
    }

    fn copy_references(&self, index: Option<&Index<'_>>) -> (Vec<Reference>, bool) {
        let mut refs = self.backups.clone();
        let mut incomplete = false;
        if (self.legacy || self.outcome == Outcome::Interrupted) && !self.journals.is_empty() {
            if let Some(index) = index {
                for key in &self.journals {
                    match index.journal_references(key) {
                        Ok(rows) => {
                            for reference in rows {
                                if !refs.contains(&reference) {
                                    refs.push(reference);
                                }
                            }
                        }
                        Err(_) => incomplete = true,
                    }
                }
            } else {
                incomplete = true;
            }
        }
        (refs, incomplete)
    }

    pub fn read_copies(&self, host: &HostContext) -> SavedCopies {
        let opened = Index::open_existing(host);
        let index = opened.as_ref().ok().and_then(Option::as_ref);
        let (refs, mut incomplete) = self.copy_references(index);
        incomplete |= opened.is_err();
        let rows = refs
            .into_iter()
            .map(
                |reference| match index.map(|index| index.indexed_backup(&reference)) {
                    Some(Ok(Some(backup))) => SavedCopy::Indexed(Box::new(backup)),
                    Some(Err(_)) => {
                        incomplete = true;
                        SavedCopy::Recorded(reference)
                    }
                    _ => SavedCopy::Recorded(reference),
                },
            )
            .collect();
        SavedCopies { rows, incomplete }
    }
}

pub struct SavedCopies {
    pub rows: Vec<SavedCopy>,
    pub incomplete: bool,
}

pub enum SavedCopy {
    Indexed(Box<Backup>),
    Recorded(Reference),
}
