//! File operation records with checksummed checkpoints.
use crate::{
    Error, Result,
    context::HostContext,
    error::io_error,
    local::{LocalConfig, repository_state_path},
    model::ManagedFile,
    observation::{self, Entry, Parent},
    recovery_index,
    state::PrivateDir,
};
use rustix::fs::{self, AtFlags, FileType, Mode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn display_path(home: &Path, repository: Option<&Path>, path: &Path) -> String {
    if let Some(repository) = repository
        && let Ok(relative) = path.strip_prefix(repository)
        && !relative.as_os_str().is_empty()
    {
        return relative.display().to_string();
    }
    if path == home {
        return "~".into();
    }
    if let Ok(relative) = path.strip_prefix(home) {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

pub(crate) fn encode<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value)
        .map_err(|_| Error::Invalid("cannot encode transaction metadata".into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Running,
    Verifying,
    Completed,
    RollingBack,
    RolledBack,
}

impl Phase {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::RolledBack)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Directory,
    Source,
    Manifest,
    Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Progress {
    Pending,
    Intent,
    Done,
    UndoIntent,
    Undone,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Operation {
    pub id: usize,
    pub role: Role,
    pub before: Entry,
    pub staged: Entry,
    pub after: Option<Entry>,
    pub progress: Progress,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Header {
    pub repository_id: String,
    pub repository: std::path::PathBuf,
    pub transaction_id: String,
    pub approved_plan_sha256: String,
    pub mapping: ManagedFile,
    pub profiles: Vec<String>,
    pub manifest: Entry,
    pub destination: Entry,
    pub source: Entry,
    pub local_config: Entry,
    pub anchors: Vec<Parent>,
    pub manifest_backup_sha256: String,
    pub destination_backup_sha256: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub schema: u32,
    pub sequence: usize,
    pub previous_sha256: Option<String>,
    pub header: Header,
    pub phase: Phase,
    pub operations: Vec<Operation>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    payload: String,
}

/// Content-free diagnostics; malformed records never appear verbatim in errors/reports.
#[derive(Debug, Serialize)]
pub struct Diagnosis {
    pub repository_id: String,
    pub transaction_id: String,
    pub phase: Option<Phase>,
    /// Last fully validated checkpoint schema, not an untrusted dispatch hint.
    pub journal_schema: Option<u32>,
    pub valid_checkpoints: usize,
    pub problem: Option<String>,
    #[serde(skip)]
    pub summary: Option<crate::recovery::Summary>,
    #[serde(skip)]
    pub actions: crate::recovery::Actions,
}

/// Verified effects returned after the last checkpoint.
pub struct FileWrite {
    pub transaction_id: String,
    pub history: Vec<Diagnosis>,
    pub manifest: Entry,
    pub local_config: Entry,
    pub updated_manifest: Option<Entry>,
    pub destinations: Vec<Entry>,
    pub action: crate::batch::Action,
    pub mappings: Vec<ManagedFile>,
}

pub(crate) fn record_completed(
    history: &mut Vec<Diagnosis>,
    repository_id: String,
    transaction_id: &str,
    schema: u32,
    valid_checkpoints: usize,
) {
    let index = history.partition_point(|row| {
        (&row.repository_id, row.transaction_id.as_str()) < (&repository_id, transaction_id)
    });
    history.insert(
        index,
        Diagnosis {
            repository_id,
            transaction_id: transaction_id.into(),
            phase: Some(Phase::Completed),
            journal_schema: Some(schema),
            valid_checkpoints,
            problem: None,
            summary: None,
            actions: Default::default(),
        },
    );
}

impl Diagnosis {
    pub fn blocks_writes(&self) -> bool {
        self.problem.is_some() || self.phase.is_none_or(|p| !p.terminal())
    }
}

/// A previous operation blocks new writes; no new recovery authority is granted.
pub struct WriteBlocker {
    pub transaction: Diagnosis,
    /// Display metadata only; unavailable registration leaves the stable ID visible.
    pub repository_root: Option<std::path::PathBuf>,
}
impl WriteBlocker {
    pub fn reason(&self) -> &'static str {
        if self.transaction.problem.is_some() {
            "Dort can't verify an earlier operation's recovery record."
        } else {
            "An earlier operation did not finish."
        }
    }
    pub fn operation(&self) -> &'static str {
        match self.transaction.journal_schema {
            Some(1) => "File adoption",
            Some(2 | 4) => "File changes",
            Some(3) => "Repository setup",
            Some(5 | 6) => "Tool declaration change",
            Some(7) => "Pinned version change",
            _ => "Unknown operation",
        }
    }
}
impl std::fmt::Debug for WriteBlocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WriteBlocker")
            .field("repository_id", &self.transaction.repository_id)
            .field("transaction_id", &self.transaction.transaction_id)
            .field("repository_root", &self.repository_root)
            .field("operation", &self.operation())
            .field("reason", &self.reason())
            .finish()
    }
}
impl std::fmt::Display for WriteBlocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "{} New changes are paused to protect your files.",
            self.reason()
        )?;
        writeln!(f, "Operation: {}", self.operation())?;
        if let Some(root) = &self.repository_root {
            writeln!(f, "Repository: {root:?}")?;
        }
        writeln!(f, "Repository ID: {}", self.transaction.repository_id)?;
        writeln!(f, "Operation ID: {}", self.transaction.transaction_id)?;
        write!(
            f,
            "Open Recovery, or run `dort recovery list`, to inspect it."
        )
    }
}

pub(crate) struct Journal {
    pub directory: PrivateDir,
    pub record: Record,
    last_sha256: Option<String>,
    next: usize,
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn transactions(host: &HostContext, repository_id: &str) -> Result<std::path::PathBuf> {
    Ok(repository_state_path(host, repository_id)?.join("transactions"))
}

pub(crate) fn allocate_transaction(
    host: &HostContext,
    repository_id: &str,
    transaction_id: &str,
) -> Result<PrivateDir> {
    if !valid_id(transaction_id) {
        return Err(Error::Invalid("invalid transaction ID".into()));
    }
    let root = transactions(host, repository_id)?;
    let parent = PrivateDir::open(&root, true)?
        .ok_or_else(|| Error::Invalid("transaction folder is missing".into()))?;
    let path = root.join(transaction_id);
    fs::mkdirat(
        &parent.file,
        transaction_id,
        Mode::RUSR | Mode::WUSR | Mode::XUSR,
    )
    .map_err(|e| io_error("create transaction folder", &path, e))?;
    parent.sync()?;
    crate::history::journal_created(host, repository_id, transaction_id);
    PrivateDir::open(&path, false)?
        .ok_or_else(|| Error::Invalid(format!("transaction folder is missing: {}", path.display())))
}

pub(crate) fn read_bytes(directory: &PrivateDir, name: &str) -> Result<Vec<u8>> {
    let mut file = File::from(
        fs::openat(
            &directory.file,
            name,
            fs::OFlags::RDONLY | fs::OFlags::NOFOLLOW | fs::OFlags::NONBLOCK | fs::OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io_error("open transaction artifact", directory.path.join(name), e))?,
    );
    directory.check_file(&file, name)?;
    let before = observation::Fingerprint::from_stat(
        &fs::fstat(&file)
            .map_err(|e| io_error("inspect transaction artifact", &directory.path, e))?,
    );
    if before.size < 0 || before.size as u64 > LIMIT {
        return Err(Error::Invalid(
            "transaction artifact exceeds size limit".into(),
        ));
    }
    let mut bytes = vec![];
    (&mut file)
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error("read transaction artifact", &directory.path, e))?;
    let after = observation::Fingerprint::from_stat(
        &fs::fstat(&file)
            .map_err(|e| io_error("recheck transaction artifact", &directory.path, e))?,
    );
    let named = observation::Fingerprint::from_stat(
        &fs::statat(&directory.file, name, fs::AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("recheck named transaction artifact", &directory.path, e))?,
    );
    if before != after || after != named || bytes.len() as u64 > LIMIT {
        return Err(Error::Invalid(
            "transaction artifact changed during read".into(),
        ));
    }
    Ok(bytes)
}

impl Journal {
    pub(crate) fn begin(host: &HostContext, header: Header) -> Result<Self> {
        let directory = allocate_transaction(host, &header.repository_id, &header.transaction_id)?;
        let record = Record {
            schema: 1,
            sequence: 0,
            previous_sha256: None,
            header,
            phase: Phase::Preparing,
            operations: vec![],
        };
        let mut journal = Self {
            directory,
            record,
            last_sha256: None,
            next: 0,
        };
        journal.save()?;
        Ok(journal)
    }

    /// A torn final file is deliberately retained. Earlier durable intent is never replaced.
    pub(crate) fn save(&mut self) -> Result<()> {
        self.record.sequence = self.next;
        self.record.previous_sha256 = self.last_sha256.clone();
        let payload = encode(&self.record)?;
        let checksum = digest(payload.as_bytes());
        let envelope = encode(&Envelope {
            sha256: checksum.clone(),
            payload,
        })?;
        if envelope.len() as u64 > LIMIT {
            return Err(Error::Invalid("checkpoint exceeds size limit".into()));
        }
        self.directory
            .create(&format!("{:06}.json", self.next), envelope.as_bytes())?;
        self.last_sha256 = Some(checksum);
        self.next += 1;
        Ok(())
    }

    pub(crate) fn open(
        host: &HostContext,
        repository_id: &str,
        transaction_id: &str,
    ) -> Result<Self> {
        if !valid_id(transaction_id) {
            return Err(Error::Invalid("invalid transaction ID".into()));
        }
        let path = transactions(host, repository_id)?.join(transaction_id);
        let directory = PrivateDir::open(&path, false)?
            .ok_or_else(|| Error::Invalid("unknown transaction".into()))?;
        let (diagnosis, latest, hash) = scan(&directory, repository_id, transaction_id);
        let record = latest
            .filter(|_| diagnosis.problem.is_none())
            .ok_or_else(|| {
                Error::Invalid(
                    "malformed transaction; read-only diagnosis/manual repair required".into(),
                )
            })?;
        Ok(Self {
            directory,
            record,
            last_sha256: hash,
            next: diagnosis.valid_checkpoints,
        })
    }

    pub(crate) fn verify_backups(&self) -> Result<()> {
        for (name, expected) in [
            (
                "manifest.backup",
                &self.record.header.manifest_backup_sha256,
            ),
            (
                "destination.backup",
                &self.record.header.destination_backup_sha256,
            ),
        ] {
            if digest(&read_bytes(&self.directory, name)?) != *expected {
                return Err(Error::Invalid(
                    "backup integrity mismatch; recovery refused".into(),
                ));
            }
        }
        Ok(())
    }
}

fn transition(previous: &Record, next: &Record) -> Result<()> {
    if encode(&previous.header)? != encode(&next.header)? || previous.phase.terminal() {
        // Completed transactions may be explicitly rolled back, but never resumed forward.
        if !(previous.phase == Phase::Completed
            && next.phase == Phase::RollingBack
            && encode(&previous.header)? == encode(&next.header)?)
        {
            return Err(Error::Invalid(
                "invalid journal header/terminal transition".into(),
            ));
        }
    }
    let allowed = match previous.phase {
        Phase::Preparing => matches!(next.phase, Phase::Running | Phase::RolledBack),
        Phase::Running => matches!(
            next.phase,
            Phase::Running | Phase::Verifying | Phase::RollingBack
        ),
        Phase::Verifying => matches!(next.phase, Phase::Completed | Phase::RollingBack),
        Phase::Completed => next.phase == Phase::RollingBack,
        Phase::RollingBack => matches!(next.phase, Phase::RollingBack | Phase::RolledBack),
        Phase::RolledBack => false,
    };
    if !allowed {
        return Err(Error::Invalid("invalid journal phase transition".into()));
    }
    if previous.phase != Phase::Preparing {
        if previous.operations.len() != next.operations.len() {
            return Err(Error::Invalid("journal operation set changed".into()));
        }
        for (a, b) in previous.operations.iter().zip(&next.operations) {
            if a.id != b.id
                || a.role != b.role
                || a.before != b.before
                || a.staged != b.staged
                || (a.after.is_some() && a.after != b.after)
            {
                return Err(Error::Invalid("journal operation identity changed".into()));
            }
            let ok = a.progress == b.progress
                || matches!(
                    (a.progress, b.progress),
                    (Progress::Pending, Progress::Intent)
                        | (Progress::Intent, Progress::Done)
                        | (
                            Progress::Pending | Progress::Intent | Progress::Done,
                            Progress::UndoIntent
                        )
                        | (Progress::UndoIntent, Progress::Undone)
                );
            if !ok {
                return Err(Error::Invalid("invalid operation transition".into()));
            }
        }
    }
    Ok(())
}

fn validate_structure(record: &Record, directory: &Path) -> Result<()> {
    let h = &record.header;
    if !valid_id(&h.approved_plan_sha256)
        || !valid_id(&h.manifest_backup_sha256)
        || !valid_id(&h.destination_backup_sha256)
    {
        return Err(Error::Invalid("invalid transaction digest binding".into()));
    }
    if record.phase == Phase::Preparing && !record.operations.is_empty() {
        return Err(Error::Invalid(
            "preparing checkpoint cannot contain live operations".into(),
        ));
    }
    if record.operations.is_empty() {
        if !matches!(record.phase, Phase::Preparing | Phase::RolledBack) {
            return Err(Error::Invalid("missing adoption operation set".into()));
        }
        return Ok(());
    }
    let n = record.operations.len();
    if n < 3 {
        return Err(Error::Invalid("incomplete adoption operation set".into()));
    }
    if h.source.kind != observation::Kind::Missing
        || h.manifest.kind != observation::Kind::Regular
        || h.destination.kind != observation::Kind::Regular
        || h.manifest.sha256.as_ref() != Some(&h.manifest_backup_sha256)
        || h.destination.sha256.as_ref() != Some(&h.destination_backup_sha256)
    {
        return Err(Error::Invalid(
            "invalid adoption input/backup binding".into(),
        ));
    }
    let mut forward_boundary = false;
    let mut undone_suffix = false;
    let mut inverse_intents = 0;
    for (id, op) in record.operations.iter().enumerate() {
        let expected = if id == n - 3 {
            (Role::Source, &h.source)
        } else if id == n - 2 {
            (Role::Manifest, &h.manifest)
        } else if id == n - 1 {
            (Role::Destination, &h.destination)
        } else {
            (Role::Directory, &op.before)
        };
        if op.id != id
            || op.role != expected.0
            || &op.before != expected.1
            || op.staged.path != directory.join(format!("op-{id:04}"))
            || op
                .after
                .as_ref()
                .is_some_and(|after| after.path != op.before.path)
            || (op.progress == Progress::Done && op.after.is_none())
            || (matches!(op.progress, Progress::Pending | Progress::Intent) && op.after.is_some())
        {
            return Err(Error::Invalid(
                "invalid operation ID, binding or postcondition".into(),
            ));
        }
        let staged_kind = match op.role {
            Role::Directory => observation::Kind::Directory,
            Role::Source | Role::Manifest => observation::Kind::Regular,
            Role::Destination => observation::Kind::Symlink,
        };
        if op.staged.kind != staged_kind
            || (op.role == Role::Directory && op.before.kind != observation::Kind::Missing)
            || (op.role == Role::Source && op.staged.sha256 != h.destination.sha256)
            || (op.role == Role::Destination
                && op.staged.link_target.as_ref() != Some(&h.source.path))
        {
            return Err(Error::Invalid(
                "invalid prepared operation postcondition".into(),
            ));
        }
        match record.phase {
            Phase::Running => match op.progress {
                Progress::Done if !forward_boundary => {}
                Progress::Intent if !forward_boundary => forward_boundary = true,
                Progress::Pending => forward_boundary = true,
                _ => return Err(Error::Invalid("invalid forward operation ordering".into())),
            },
            Phase::Verifying | Phase::Completed if op.progress != Progress::Done => {
                return Err(Error::Invalid(
                    "completion without verified operations".into(),
                ));
            }
            Phase::RollingBack => {
                if op.progress == Progress::UndoIntent {
                    inverse_intents += 1;
                }
                if inverse_intents > 1 {
                    return Err(Error::Invalid("multiple inverse intents".into()));
                }
                if matches!(op.progress, Progress::UndoIntent | Progress::Undone) {
                    undone_suffix = true;
                } else if undone_suffix {
                    return Err(Error::Invalid("invalid inverse operation ordering".into()));
                }
            }
            Phase::RolledBack if op.progress != Progress::Undone => {
                return Err(Error::Invalid(
                    "rollback completion without inverse operations".into(),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn scan(
    directory: &PrivateDir,
    repository_id: &str,
    transaction_id: &str,
) -> (Diagnosis, Option<Record>, Option<String>) {
    let mut diagnosis = Diagnosis {
        repository_id: repository_id.into(),
        transaction_id: transaction_id.into(),
        journal_schema: None,
        phase: None,
        valid_checkpoints: 0,
        summary: None,
        actions: Default::default(),
        problem: None,
    };
    let mut latest: Option<Record> = None;
    let mut hash = None;
    let result: Result<()> = (|| {
        let names = observation::names(&directory.path, 4096)?;
        for name in &names {
            let name = name
                .to_str()
                .ok_or_else(|| Error::Invalid("unrepresentable transaction artifact".into()))?;
            let stage = name
                .strip_prefix("op-")
                .is_some_and(|id| id.len() == 4 && id.bytes().all(|b| b.is_ascii_digit()));
            if !name.ends_with(".json")
                && !stage
                && !matches!(name, "manifest.backup" | "destination.backup")
            {
                return Err(Error::Invalid("unknown transaction artifact".into()));
            }
        }
        let checkpoints: Vec<_> = names
            .iter()
            .filter_map(|n| n.to_str())
            .filter(|n| n.ends_with(".json"))
            .collect();
        if checkpoints.is_empty() {
            return Err(Error::Invalid("transaction has no durable intent".into()));
        }
        for (i, name) in checkpoints.into_iter().enumerate() {
            if name != format!("{i:06}.json") {
                return Err(Error::Invalid(
                    "checkpoint sequence gap or unknown record".into(),
                ));
            }
            let bytes = read_bytes(directory, name)?;
            let envelope: Envelope = serde_json::from_slice(&bytes)
                .map_err(|_| Error::Invalid("truncated or malformed checkpoint".into()))?;
            if digest(envelope.payload.as_bytes()) != envelope.sha256 {
                return Err(Error::Invalid("checkpoint checksum mismatch".into()));
            }
            let record: Record = serde_json::from_str(&envelope.payload)
                .map_err(|_| Error::Invalid("unsupported or malformed checkpoint".into()))?;
            if record.schema != 1
                || record.sequence != i
                || record.previous_sha256 != hash
                || record.header.repository_id != repository_id
                || record.header.transaction_id != transaction_id
            {
                return Err(Error::Invalid(
                    "unsupported schema or invalid checkpoint binding".into(),
                ));
            }
            validate_structure(&record, &directory.path)?;
            if let Some(previous) = &latest {
                transition(previous, &record)?;
            } else if record.phase != Phase::Preparing || !record.operations.is_empty() {
                return Err(Error::Invalid("first checkpoint must be preparing".into()));
            }
            diagnosis.valid_checkpoints += 1;
            diagnosis.phase = Some(record.phase);
            diagnosis.journal_schema = Some(record.schema);
            hash = Some(envelope.sha256);
            latest = Some(record);
        }
        if let Some(record) = &latest
            && !record.operations.is_empty()
        {
            for (name, expected) in [
                ("manifest.backup", &record.header.manifest_backup_sha256),
                (
                    "destination.backup",
                    &record.header.destination_backup_sha256,
                ),
            ] {
                if digest(&read_bytes(directory, name)?) != *expected {
                    return Err(Error::Invalid("backup integrity mismatch".into()));
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        diagnosis.problem = Some(error.to_string());
    }
    (diagnosis, latest, hash)
}

/// Does not create state, lock, repair, read live file contents or replay anything.
pub fn diagnose(host: &HostContext) -> Result<Vec<Diagnosis>> {
    diagnose_with_names(host, |path| observation::names(path, 4096))
}

struct GateEntry {
    name: std::ffi::OsString,
    modified: Option<(i64, i64)>,
    directory: bool,
}

struct GateRepository {
    id: String,
    path: std::path::PathBuf,
    entries: Vec<GateEntry>,
}

pub fn diagnose_gate(host: &HostContext) -> Result<Vec<Diagnosis>> {
    let root = host.state_dir.join("repositories");
    if PrivateDir::open(&host.state_dir, false)?.is_none() {
        return Ok(vec![]);
    }
    if observation::inspect(&root, false)?.kind == observation::Kind::Missing {
        return Ok(vec![]);
    }
    let mut repositories = Vec::new();
    let mut any_transaction_directory = false;
    for repository in observation::names(&root, 4096)? {
        let id = repository
            .to_str()
            .filter(|id| valid_id(id))
            .ok_or_else(|| Error::Invalid("invalid repository state directory".into()))?;
        let path = transactions(host, id)?;
        if observation::inspect(&path, false)?.kind == observation::Kind::Missing {
            continue;
        }
        let directory = PrivateDir::open(&path, false)?
            .ok_or_else(|| Error::Invalid("missing transactions directory".into()))?;
        let mut entries = Vec::new();
        for name in observation::directory_names(&directory.file, &path, 4096)? {
            let stat = fs::statat(&directory.file, &name, AtFlags::SYMLINK_NOFOLLOW).ok();
            let directory = stat
                .as_ref()
                .is_some_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::Directory);
            let modified = stat
                .as_ref()
                .map(|stat| observation::Fingerprint::from_stat(stat).modified);
            if directory && name.to_str().is_some_and(valid_id) {
                any_transaction_directory = true;
            }
            entries.push(GateEntry {
                name,
                modified,
                directory,
            });
        }
        repositories.push(GateRepository {
            id: id.to_owned(),
            path,
            entries,
        });
    }
    let mut store = if any_transaction_directory {
        recovery_index::Store::open(host, true).ok().flatten()
    } else {
        None
    };
    let now = now_millis();
    let mut reports = Vec::new();
    let mut upserts = Vec::new();
    let mut removals = Vec::new();
    for repository in repositories {
        let indexed = match store
            .as_ref()
            .map(|store| store.read_repository(&repository.id))
        {
            Some(Ok(rows)) => rows,
            Some(Err(_)) => {
                store = None;
                Vec::new()
            }
            None => Vec::new(),
        };
        let mut indexed: BTreeMap<String, recovery_index::Row> = indexed
            .into_iter()
            .map(|row| (row.transaction_id.clone(), row))
            .collect();
        for entry in &repository.entries {
            let txid = entry.name.to_str().filter(|id| valid_id(id));
            let cached = txid.and_then(|id| indexed.remove(id));
            if let Some(row) = cached {
                if entry.directory && entry.modified == Some(row.modified) {
                    reports.push(Diagnosis {
                        repository_id: repository.id.clone(),
                        transaction_id: row.transaction_id,
                        phase: Some(row.phase),
                        journal_schema: Some(row.schema),
                        valid_checkpoints: row.valid_checkpoints,
                        problem: None,
                        summary: None,
                        actions: Default::default(),
                    });
                    continue;
                }
                removals.push(recovery_index::Key {
                    repository_id: repository.id.clone(),
                    transaction_id: row.transaction_id,
                });
            }
            let diagnosis = diagnose_one(&repository.path, &repository.id, &entry.name);
            if diagnosis.problem.is_none()
                && let Some(phase) = diagnosis.phase
                && phase.terminal()
                && let Some(schema) = diagnosis.journal_schema
                && diagnosis.valid_checkpoints > 0
                && entry.directory
                && let Some(txid) = txid
                && let Some(modified) = entry.modified
            {
                upserts.push(recovery_index::Row {
                    repository_id: repository.id.clone(),
                    transaction_id: txid.to_owned(),
                    modified,
                    verified_at_ms: now,
                    schema,
                    phase,
                    valid_checkpoints: diagnosis.valid_checkpoints,
                });
            }
            reports.push(diagnosis);
        }
        for row in indexed.into_values() {
            removals.push(recovery_index::Key {
                repository_id: row.repository_id,
                transaction_id: row.transaction_id,
            });
        }
    }
    if let Some(store) = &mut store {
        let _ = store.write_changes(&upserts, &removals);
    }
    Ok(reports)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn diagnose_with_names(
    host: &HostContext,
    mut list: impl FnMut(&Path) -> Result<Vec<std::ffi::OsString>>,
) -> Result<Vec<Diagnosis>> {
    let root = host.state_dir.join("repositories");
    if PrivateDir::open(&host.state_dir, false)?.is_none() {
        return Ok(vec![]);
    }
    if observation::inspect(&root, false)?.kind == observation::Kind::Missing {
        return Ok(vec![]);
    }
    let mut reports = vec![];
    for repository in list(&root)? {
        let id = repository
            .to_str()
            .filter(|id| valid_id(id))
            .ok_or_else(|| Error::Invalid("invalid repository state directory".into()))?;
        let path = transactions(host, id)?;
        if observation::inspect(&path, false)?.kind == observation::Kind::Missing {
            continue;
        }
        PrivateDir::open(&path, false)?
            .ok_or_else(|| Error::Invalid("missing transactions directory".into()))?;
        let names = list(&path)?;
        let scan = |chunk: &[std::ffi::OsString]| {
            chunk
                .iter()
                .map(|name| diagnose_one(&path, id, name))
                .collect::<Vec<_>>()
        };
        if names.len() < 4 {
            reports.extend(scan(&names));
        } else {
            std::thread::scope(|scope| -> Result<()> {
                let mut readers = vec![];
                for chunk in names.chunks(names.len().div_ceil(4)) {
                    readers.push(
                        std::thread::Builder::new()
                            .spawn_scoped(scope, move || scan(chunk))
                            .map_err(|e| io_error("start history reader", &path, e))?,
                    );
                }
                for reader in readers {
                    reports.extend(
                        reader.join().map_err(|_| {
                            Error::Invalid("Could not read operation history.".into())
                        })?,
                    );
                }
                Ok(())
            })?;
        }
    }
    Ok(reports)
}

pub fn diagnose_id(host: &HostContext, id: &str) -> Result<Vec<Diagnosis>> {
    if !valid_id(id) {
        return Ok(Vec::new());
    }
    let root = host.state_dir.join("repositories");
    diagnose_with_names(host, |path| {
        if path == root {
            return observation::names(path, 4096);
        }
        if observation::inspect(&path.join(id), false)?.kind == observation::Kind::Missing {
            Ok(Vec::new())
        } else {
            Ok(vec![id.into()])
        }
    })
}

pub fn diagnose_transaction(
    host: &HostContext,
    repository_id: &str,
    transaction_id: &str,
) -> Result<Diagnosis> {
    let path = transactions(host, repository_id)?;
    Ok(diagnose_one(&path, repository_id, transaction_id.as_ref()))
}

fn diagnose_one(path: &Path, id: &str, name: &std::ffi::OsStr) -> Diagnosis {
    let invalid = |txid: &str, problem: &str| Diagnosis {
        repository_id: id.into(),
        transaction_id: txid.into(),
        journal_schema: None,
        phase: None,
        valid_checkpoints: 0,
        summary: None,
        actions: Default::default(),
        problem: Some(problem.into()),
    };
    let Some(txid) = name.to_str().filter(|id| valid_id(id)) else {
        return invalid("<invalid name>", "unknown transaction entry");
    };
    let Ok(Some(directory)) = PrivateDir::open(&path.join(txid), false) else {
        return invalid(txid, "unsafe transaction directory");
    };
    if crate::handoff_journal::is_handoff(&directory) {
        return crate::handoff_journal::diagnose(&directory, id, txid);
    }
    if crate::pin_journal::is_pin(&directory) {
        return crate::pin_journal::diagnose(&directory, id, txid);
    }
    #[derive(Deserialize)]
    struct HeaderSchema {
        schema: u32,
    }
    let schema = read_bytes(&directory, "000000.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<Envelope>(&b).ok())
        .and_then(|e| serde_json::from_str::<HeaderSchema>(&e.payload).ok());
    use crate::recovery::{Operation, Summary};
    let updated = directory.file.metadata().and_then(|m| m.modified()).ok();
    let (mut row, summary) = match schema.map(|header| header.schema) {
        Some(2) => {
            use crate::lifecycle_journal::Action as Legacy;
            let (row, r, _) = crate::lifecycle_journal::scan(&directory, id, txid);
            (
                row,
                r.map(|r| Summary {
                    updated,
                    operation: Operation::Files(match r.header.action {
                        Legacy::Apply => crate::batch::Action::Apply,
                        Legacy::Keep => crate::batch::Action::Keep,
                        Legacy::Remove => crate::batch::Action::Remove,
                    }),
                    repository: r.header.repository,
                    targets: r
                        .header
                        .watches
                        .into_iter()
                        .map(|watch| watch.destination.path)
                        .collect(),
                }),
            )
        }
        Some(3) => {
            let (row, r, _) = crate::bootstrap::scan(&directory, id, txid);
            (
                row,
                r.map(|r| Summary {
                    updated,
                    operation: Operation::Setup,
                    repository: r.repository().to_owned(),
                    targets: vec![r.repository().to_owned()],
                }),
            )
        }
        Some(4) => {
            let (row, r, _) = crate::batch_journal::scan(&directory, id, txid);
            (
                row,
                r.map(|r| Summary {
                    updated,
                    operation: Operation::Files(r.header.action),
                    repository: r.header.repository,
                    targets: r
                        .header
                        .watches
                        .into_iter()
                        .map(|watch| watch.destination.path)
                        .collect(),
                }),
            )
        }
        Some(5 | 6) => {
            let (row, r, _) = crate::tool_journal::scan(&directory, id, txid);
            (
                row,
                r.map(|r| Summary {
                    updated,
                    operation: Operation::Tool {
                        id: r.header.tool.id,
                        change: r.header.change,
                    },
                    repository: r.header.repository,
                    targets: vec![r.header.manifest.path],
                }),
            )
        }
        _ => {
            let (row, r, _) = scan(&directory, id, txid);
            (
                row,
                r.map(|r| Summary {
                    updated,
                    operation: Operation::Files(crate::batch::Action::Adopt),
                    repository: r.header.repository,
                    targets: vec![r.header.destination.path],
                }),
            )
        }
    };
    row.summary = summary;
    row
}

pub(crate) fn ensure_writable(host: &HostContext) -> Result<()> {
    writable_history(host).map(drop)
}

pub(crate) fn writable_history(host: &HostContext) -> Result<Vec<Diagnosis>> {
    crate::generated::ensure_writable(host)?;
    let mut history = diagnose_gate(host)?;
    if let Some(index) = history.iter().position(Diagnosis::blocks_writes) {
        let transaction = history.swap_remove(index);
        let repository_root = crate::local::LocalConfig::load(host)
            .ok()
            .and_then(|config| {
                config
                    .repositories
                    .get(&transaction.repository_id)
                    .map(|r| r.root.clone())
            });
        return Err(Error::RecoveryRequired(Box::new(WriteBlocker {
            transaction,
            repository_root,
        })));
    }
    Ok(history)
}

pub(crate) fn registered_root(host: &HostContext, id: &str, root: &Path) -> Result<()> {
    let local = LocalConfig::load(host)?;
    if local.repositories.get(id).is_none_or(|r| r.root != root) {
        return Err(Error::Invalid(
            "transaction repository is not registered at this root".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::display_path;
    use std::path::Path;

    #[test]
    fn display_path_uses_repository_relative_paths_then_home_paths() {
        let home = Path::new("/home/user");
        let repository = Path::new("/home/user/dot");
        assert_eq!(
            display_path(home, Some(repository), &repository.join("files/.tmux.conf")),
            "files/.tmux.conf"
        );
        assert_eq!(
            display_path(home, Some(repository), &repository.join("dort.toml")),
            "dort.toml"
        );
        assert_eq!(
            display_path(home, Some(repository), &home.join(".tmux.conf")),
            "~/.tmux.conf"
        );
        assert_eq!(display_path(home, Some(repository), repository), "~/dot");
        assert_eq!(display_path(home, None, home), "~");
        assert_eq!(
            display_path(home, None, &home.join("remote/path")),
            "~/remote/path"
        );
        assert_eq!(
            display_path(home, None, Path::new("/opt/other")),
            "/opt/other"
        );
    }
}
