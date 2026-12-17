//! Private action history. Recovery journals remain the authority for recovery.
use crate::{Result, backups::Reference, context::HostContext, journal, state::PrivateDir};
use rustix::fs::{self, Mode};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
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
    GeneratedChange,
    SettingsChange,
    Sync,
    EnvironmentRun,
    BackupCopy,
    Undo,
    Recovery,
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
            Self::GeneratedChange => "Generated file change",
            Self::SettingsChange => "Settings change",
            Self::Sync => "Sync",
            Self::EnvironmentRun => "Environment run",
            Self::BackupCopy => "Backup copy",
            Self::Undo => "Undo",
            Self::Recovery => "Recovery",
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
            Self::Interrupted => "Unfinished",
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
    pub outcome: Outcome,
    pub repository: Option<PathBuf>,
    pub items: Vec<Item>,
    pub backups: Vec<Reference>,
    pub journals: Vec<JournalRef>,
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
    dir: PrivateDir,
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
    ) -> Result<Option<Self>> {
        let root = host.state_dir.join("history-v1");
        let Some(parent) = PrivateDir::open(&root, true)? else {
            return Ok(None);
        };
        let id = crate::adoption::transaction_id();
        fs::mkdirat(
            &parent.file,
            id.as_str(),
            Mode::RUSR | Mode::WUSR | Mode::XUSR,
        )
        .map_err(|e| crate::error::io_error("create history record", &root, e))?;
        parent.sync()?;
        let dir = parent.child(id.as_ref())?;
        let event = Event {
            schema: 1,
            id,
            started_unix_millis: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
            action,
            outcome: Outcome::Interrupted,
            repository: repository.filter(|p| valid_path(p)).map(Path::to_owned),
            items: items.into_iter().filter(Item::valid).take(512).collect(),
            backups: Vec::new(),
            journals: Vec::new(),
        };
        let active = Self {
            dir,
            host: host.clone(),
            event,
            outcome: None,
            unchanged: false,
            effects: false,
        };
        active.save();
        Ok(Some(active))
    }

    fn save(&self) {
        if let Ok(text) = serde_json::to_string(&self.event) {
            let _ = self.dir.replace("event.json", &text);
        }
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
                *active = Active::new(host, action, repository, items).ok().flatten();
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
                        let _ = fs::unlinkat(&active.dir.file, "event.json", fs::AtFlags::empty());
                        let _ = std::fs::remove_dir(&active.dir.path);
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

pub fn read(host: &HostContext) -> Result<Log> {
    let mut log = Log {
        events: Vec::new(),
        skipped: 0,
    };
    let Some(root) = PrivateDir::open(&host.state_dir.join("history-v1"), false)? else {
        return Ok(log);
    };
    let names = fs::Dir::read_from(&root.file)
        .map_err(|e| crate::error::io_error("list history", &root.path, e))?;
    for name in names {
        let entry = match name {
            Ok(name) => name,
            Err(_) => {
                log.skipped += 1;
                continue;
            }
        };
        let Ok(id) = entry.file_name().to_str() else {
            log.skipped += 1;
            continue;
        };
        if matches!(id, "." | "..") {
            continue;
        }
        let event = (|| {
            if !journal::valid_id(id) {
                return None;
            }
            let dir = root.child(id.as_ref()).ok()?;
            let text = dir.read_bounded("event.json", 4 * 1024 * 1024).ok()??;
            let mut event: Event = serde_json::from_str(&text).ok()?;
            if event.schema != 1 || event.id != id {
                return None;
            }
            if event.repository.as_deref().is_some_and(|p| !valid_path(p)) {
                return None;
            }
            event.items.retain(Item::valid);
            event.journals.retain(|j| {
                journal::valid_id(&j.repository_id) && journal::valid_id(&j.transaction_id)
            });
            event.backups.retain(Reference::valid);
            Some(event)
        })();
        match event {
            Some(event) => log.events.push(event),
            None => log.skipped += 1,
        }
    }
    log.events.sort_unstable_by(|a, b| {
        (b.started_unix_millis, &b.id).cmp(&(a.started_unix_millis, &a.id))
    });
    Ok(log)
}
