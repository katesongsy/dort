//! Private action history. Recovery journals remain the authority for recovery.
mod store;

use crate::{
    Error, Result,
    backups::{Index, Reference},
    context::HostContext,
    journal,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    RepositorySetup,
    FileChange,
    ToolDeclaration,
    ToolInstall,
    ToolRecovery,
    SecretChange,
    SetupKey,
    AddRecipient,
    AddSecret,
    EditSecret,
    ImportSecret,
    DeploySecret,
    DeleteSecret,
    TemplateChange,
    CreateTemplate,
    EditTemplate,
    DeleteTemplate,
    ScriptSource,
    ScriptDeclaration,
    ScriptRun,
    ScriptRecovery,
    GeneratedChange,
    SettingsChange,
    Sync,
    EnvironmentRun,
    BackupCopy,
    BackupRestore,
    Undo,
    Recovery,
    ResolveOperation,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::RepositorySetup => "Repository setup",
            Self::FileChange => "File change",
            Self::ToolDeclaration => "Tool declaration",
            Self::ToolInstall => "Tool install",
            Self::ToolRecovery => "Tool recovery",
            Self::SecretChange => "Secret change",
            Self::SetupKey => "Set up secret key",
            Self::AddRecipient => "Add recipient",
            Self::AddSecret => "Add secret",
            Self::EditSecret => "Edit secret",
            Self::ImportSecret => "Import secret",
            Self::DeploySecret => "Deploy secret",
            Self::DeleteSecret => "Delete secret",
            Self::TemplateChange => "Template change",
            Self::CreateTemplate => "Create template",
            Self::EditTemplate => "Edit template",
            Self::DeleteTemplate => "Delete template",
            Self::ScriptSource => "Script source",
            Self::ScriptDeclaration => "Script declaration",
            Self::ScriptRun => "Script run",
            Self::ScriptRecovery => "Script recovery",
            Self::GeneratedChange => "Generated file change",
            Self::SettingsChange => "Settings change",
            Self::Sync => "Sync",
            Self::EnvironmentRun => "Environment run",
            Self::BackupCopy => "Backup copy",
            Self::BackupRestore => "Backup restore",
            Self::Undo => "Undo",
            Self::Recovery => "Recovery",
            Self::ResolveOperation => "Keep current files",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
    Partial,
    Interrupted,
    RolledBack,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Succeeded => "Succeeded",
            Self::Failed => "Failed",
            Self::Partial => "Partial",
            Self::Interrupted => "Interrupted",
            Self::RolledBack => "Rolled back",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Item {
    Path(PathBuf),
    Id(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JournalRef {
    pub repository_id: String,
    pub transaction_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    schema: u32,
    pub id: String,
    pub started_unix_millis: u64,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<crate::recovery::Operation>,
    pub outcome: Outcome,
    pub repository: Option<PathBuf>,
    pub items: Vec<Item>,
    pub backups: Vec<Reference>,
    pub journals: Vec<JournalRef>,
}

impl Event {
    fn decode(id: &str, text: &str) -> Option<Self> {
        let mut event: Self = serde_json::from_str(text).ok()?;
        if event.schema != 1
            || event.id != id
            || !journal::valid_id(id)
            || event.repository.as_deref().is_some_and(|p| !valid_path(p))
        {
            return None;
        }
        event.items.retain(Item::valid);
        event.journals.retain(|j| {
            journal::valid_id(&j.repository_id) && journal::valid_id(&j.transaction_id)
        });
        event.backups.retain(Reference::valid);
        Some(event)
    }
}

fn valid_path(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control))
}

impl Item {
    pub fn from_summary(summary: &crate::recovery::Summary) -> impl Iterator<Item = Self> + '_ {
        let tool = match &summary.operation {
            crate::recovery::Operation::Tool { id, .. } => Some(Item::Id(id.clone())),
            _ => None,
        };
        tool.into_iter()
            .chain(summary.targets.iter().cloned().map(Item::Path))
    }

    fn valid(&self) -> bool {
        match self {
            Self::Path(path) => valid_path(path),
            Self::Id(id) => {
                !id.is_empty()
                    && id.len() <= 256
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-/@+".contains(&b))
            }
        }
    }
}

struct Active {
    store: store::Store,
    host: HostContext,
    event: Event,
    outcome: Option<Outcome>,
    unchanged: bool,
    effects: bool,
}

thread_local! { static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) }; }

impl Active {
    fn new(
        host: &HostContext,
        action: Action,
        repository: Option<&Path>,
        items: Vec<Item>,
    ) -> Result<Self> {
        let store = store::Store::open(host, true)?
            .ok_or_else(|| Error::Invalid("History database is missing".into()))?;
        let event = Event {
            schema: 1,
            id: crate::adoption::transaction_id(),
            started_unix_millis: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
            action,
            operation: None,
            outcome: Outcome::Interrupted,
            repository: repository.filter(|p| valid_path(p)).map(Path::to_owned),
            items: items.into_iter().filter(Item::valid).take(512).collect(),
            backups: Vec::new(),
            journals: Vec::new(),
        };
        store.insert(&event)?;
        Ok(Self {
            store,
            host: host.clone(),
            event,
            outcome: None,
            unchanged: false,
            effects: false,
        })
    }

    fn save(&self) {
        let _ = self.store.update(&self.event);
    }
}

/// Start after approval, before calling the write. A missing end records unknown effects.
/// History is advisory: storage failure does not change mutation or recovery results.
pub struct Recorder(bool);

impl Recorder {
    pub fn start(
        host: &HostContext,
        action: Action,
        repository: Option<&Path>,
        items: Vec<Item>,
    ) -> Self {
        Self(ACTIVE.with_borrow_mut(|active| {
            if active.is_none() {
                *active = Active::new(host, action, repository, items).ok();
                active.is_some()
            } else {
                false
            }
        }))
    }

    pub fn finish(mut self, outcome: Outcome) {
        if self.0 {
            ACTIVE.with_borrow_mut(|active| {
                if let Some(mut active) = active.take() {
                    if active.effects && outcome == Outcome::Failed {
                        active.outcome.get_or_insert(Outcome::Partial);
                    }
                    if active.unchanged
                        && !active.effects
                        && active.event.journals.is_empty()
                        && active.event.backups.is_empty()
                    {
                        let _ = active.store.remove(&active.event.id);
                        return;
                    }
                    for key in &active.event.journals {
                        if let Ok(row) = journal::diagnose_transaction(
                            &active.host,
                            &key.repository_id,
                            &key.transaction_id,
                        ) {
                            if outcome == Outcome::Failed
                                && row.phase.is_some_and(|p| {
                                    p != journal::Phase::RolledBack
                                        && p != journal::Phase::Preparing
                                })
                            {
                                active.outcome.get_or_insert(Outcome::Partial);
                            }
                            if let Some(summary) = row.summary {
                                if active.event.journals.len() == 1 {
                                    active.event.operation = Some(summary.operation.clone());
                                }
                                if active.event.repository.is_none()
                                    && valid_path(&summary.repository)
                                {
                                    active.event.repository = Some(summary.repository.clone());
                                }
                                for item in Item::from_summary(&summary) {
                                    if item.valid()
                                        && active.event.items.len() < 512
                                        && !active.event.items.contains(&item)
                                    {
                                        active.event.items.push(item);
                                    }
                                }
                            }
                        }
                        for reference in crate::backups::transaction_copies(&active.host, key) {
                            if !active.event.backups.contains(&reference) {
                                active.event.backups.push(reference);
                            }
                        }
                    }
                    active.event.outcome = active.outcome.unwrap_or(outcome);
                    active.save();
                }
            });
            self.0 = false;
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.0 {
            ACTIVE.with_borrow_mut(|active| {
                active.take();
            });
        }
    }
}

pub fn outcome(outcome: Outcome) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active {
            active.outcome = Some(outcome);
        }
    });
}

pub fn effect() {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active {
            active.effects = true;
        }
    });
}

pub fn unchanged() {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active {
            active.unchanged = true;
        }
    });
}

pub(crate) fn action(action: Action) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active {
            active.event.action = action;
        }
    });
}

pub(crate) fn repository(path: &Path) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active
            && active.event.repository.is_none()
            && valid_path(path)
        {
            active.event.repository = Some(path.to_owned());
            active.save();
        }
    });
}

pub fn affected(item: Item) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active
            && item.valid()
            && active.event.items.len() < 512
            && !active.event.items.contains(&item)
        {
            active.event.items.push(item);
            active.save();
        }
    });
}

pub(crate) fn journal_created(host: &HostContext, repository_id: &str, transaction_id: &str) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active
            && active.host.state_dir == host.state_dir
        {
            active.event.journals.push(JournalRef {
                repository_id: repository_id.into(),
                transaction_id: transaction_id.into(),
            });
            active.save();
        }
    });
}

pub(crate) fn backup(reference: Reference) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(active) = active
            && !active.event.backups.contains(&reference)
        {
            active.event.backups.push(reference);
            active.save();
        }
    });
}

pub(crate) fn has_active() -> bool {
    ACTIVE.with_borrow(Option::is_some)
}

pub struct Log {
    pub events: Vec<Event>,
    pub skipped: usize,
}

#[derive(Deserialize, Serialize)]
pub struct PastJournal {
    pub key: JournalRef,
    pub phase: Option<journal::Phase>,
    pub schema: Option<u32>,
    pub summary: Option<crate::recovery::Summary>,
}

impl PastJournal {
    pub fn operation_label(&self) -> &'static str {
        self.summary.as_ref().map_or_else(
            || match self.schema {
                Some(1 | 2 | 4) => "File change",
                Some(3) => "Repository setup",
                Some(5 | 6) => "Tool declaration",
                Some(crate::pin_journal::SCHEMA | crate::handoff_journal::SCHEMA) => "Sync",
                _ => "Earlier operation",
            },
            |summary| summary.operation.label(),
        )
    }

    pub fn outcome(&self) -> Outcome {
        match self.phase {
            Some(journal::Phase::Completed) => Outcome::Succeeded,
            Some(journal::Phase::RolledBack) => Outcome::RolledBack,
            _ => Outcome::Interrupted,
        }
    }

    fn started(&self) -> u64 {
        self.summary
            .as_ref()
            .and_then(|summary| summary.updated)
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|time| u64::try_from(time.as_millis()).ok())
            .unwrap_or(0)
    }

    pub fn from_diagnosis(row: &journal::Diagnosis) -> Option<Self> {
        if row.problem.is_some() {
            return None;
        }
        Some(Self {
            key: JournalRef {
                repository_id: row.repository_id.clone(),
                transaction_id: row.transaction_id.clone(),
            },
            phase: row.phase,
            schema: row.journal_schema,
            summary: row.summary.clone(),
        })
    }
}

pub fn archived_id(host: &HostContext, id: &str) -> Result<Option<Vec<PastJournal>>> {
    match store::Store::open(host, false)? {
        Some(store) => store.archive(Some(id)),
        None => Ok(None),
    }
}

pub fn archive(host: &HostContext) -> Result<Vec<PastJournal>> {
    let store_exists = if let Some(store) = store::Store::open(host, false)? {
        if let Some(rows) = store.archive(None)? {
            return Ok(rows);
        }
        true
    } else {
        false
    };
    let journals = journal::indexed_diagnoses(host)?;
    let entries = journals
        .iter()
        .filter_map(PastJournal::from_diagnosis)
        .collect::<Vec<_>>();
    if (store_exists || !journals.is_empty())
        && let Some(mut store) = store::Store::open(host, true)?
    {
        store.save_archive(&entries)?;
    }
    Ok(entries)
}

#[derive(Clone, Debug)]
pub struct Cursor {
    started: [u8; 8],
    id: String,
    repository: String,
}

pub struct Page {
    pub log: Log,
    pub archive: Vec<PastJournal>,
    pub next: Option<Cursor>,
}

pub fn page(host: &HostContext, after: Option<&Cursor>) -> Result<Page> {
    read_page(host, None, after)
}

pub fn search(
    host: &HostContext,
    query: &crate::search::Query,
    after: Option<&Cursor>,
) -> Result<Page> {
    read_page(host, Some(query), after)
}

fn read_page(
    host: &HostContext,
    query: Option<&crate::search::Query>,
    after: Option<&Cursor>,
) -> Result<Page> {
    if match store::Store::open(host, false)? {
        Some(store) => !store.archive_ready()?,
        None => true,
    } {
        archive(host)?;
    }
    match store::Store::open(host, false)? {
        Some(store) => store.page(query, after),
        None => Ok(Page {
            log: Log {
                events: Vec::new(),
                skipped: 0,
            },
            archive: Vec::new(),
            next: None,
        }),
    }
}

pub fn check_database(host: &HostContext) -> Result<()> {
    store::check_database(host)
}

/// Read events newest first. The first read of legacy history imports it into private state.
pub fn read(host: &HostContext) -> Result<Log> {
    match store::Store::open(host, false)? {
        Some(store) => store.read(),
        None => Ok(Log {
            events: Vec::new(),
            skipped: 0,
        }),
    }
}

/// Look up one event by its full ID.
pub fn read_event(host: &HostContext, id: &str) -> Result<Option<Event>> {
    match store::Store::open(host, false)? {
        Some(store) => store.read_event(id),
        None => Ok(None),
    }
}

pub struct BackupHistory {
    pub log: Log,
    pub archive: Vec<PastJournal>,
}

pub fn read_backup(
    host: &HostContext,
    id: &str,
    index: Option<&Index<'_>>,
) -> Result<BackupHistory> {
    let store = store::Store::open(host, false)?;
    let mut events = BTreeMap::new();
    let mut archive = Vec::new();
    let archive_ready = if let Some(store) = &store {
        for event in store.events_by_backup(id)? {
            events.insert(event.id.clone(), event);
        }
        store.archive_ready()?
    } else {
        false
    };
    let past = |key: &JournalRef| {
        if let Some(store) = &store
            && archive_ready
        {
            return store.archived_journal(key);
        }
        journal::diagnose_transaction(host, &key.repository_id, &key.transaction_id)
            .map(|row| PastJournal::from_diagnosis(&row))
    };
    if let Some(index) = index
        && let Ok(references) = index.references_by_id(id)
    {
        let mut keys = Vec::new();
        for reference in references {
            if let Some(key) = backup_journal(host, &reference)
                && !keys.contains(&key)
                && index
                    .journal_references(&key)
                    .is_ok_and(|rows| rows.contains(&reference))
            {
                keys.push(key);
            }
        }
        for key in keys {
            let claimed = match &store {
                Some(store) => store.events_by_journal(&key)?,
                None => Vec::new(),
            };
            if claimed.is_empty()
                && let Some(row) = past(&key)?
            {
                archive.push(row);
            }
            for event in claimed {
                if event.outcome == Outcome::Interrupted {
                    events.insert(event.id.clone(), event);
                }
            }
        }
    }
    let mut events: Vec<_> = events.into_values().collect();
    for event in &events {
        if event.operation.is_none()
            && let [key] = event.journals.as_slice()
            && !archive.iter().any(|row| row.key == *key)
            && let Some(row) = past(key)?
        {
            archive.push(row);
        }
    }
    events.sort_unstable_by(|a, b| {
        (b.started_unix_millis, &b.id).cmp(&(a.started_unix_millis, &a.id))
    });
    Ok(BackupHistory {
        log: Log { events, skipped: 0 },
        archive,
    })
}

fn backup_journal(host: &HostContext, reference: &Reference) -> Option<JournalRef> {
    let directory = reference.path.parent()?;
    let transaction_id = directory.file_name()?.to_str()?;
    let repository_id = directory.parent()?.parent()?.file_name()?.to_str()?;
    if !journal::valid_id(transaction_id)
        || directory
            != journal::transactions(host, repository_id)
                .ok()?
                .join(transaction_id)
    {
        return None;
    }
    Some(JournalRef {
        repository_id: repository_id.into(),
        transaction_id: transaction_id.into(),
    })
}
