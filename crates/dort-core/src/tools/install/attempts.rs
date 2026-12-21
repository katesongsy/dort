//! Private install record storage.
use super::{Outcome, Scope, Sources, invalid};
use crate::{
    Error, Result, adoption,
    context::HostContext,
    error::io_error,
    journal,
    observation::Fingerprint,
    state::{PrivateDir, WriterLock},
    state_db,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use rustix::fs::{self, AtFlags, Dir, Mode, OFlags};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const COMPONENT: &str = "tool_attempts";
const LEGACY_DIR: &str = "tools-attempts";
const VERSION: i32 = 2;
const PAGE_SIZE: usize = 100;
const PRUNE_BATCH_SIZE: i64 = 100;
const MAX_CLOSURES: usize = 32;
const MAX_FILE: usize = 64 * 1024;
const LEGACY_LIMIT: usize = 64;
const SCHEMA: &str = "
    CREATE TABLE attempts (
        id TEXT PRIMARY KEY,
        started_ms INTEGER NOT NULL,
        intent BLOB,
        outcome BLOB,
        damaged INTEGER NOT NULL CHECK(damaged = 0 OR damaged = 1),
        head TEXT NOT NULL
    ) STRICT;
    CREATE INDEX attempts_started ON attempts(started_ms);
    CREATE TABLE closures (
        attempt_id TEXT NOT NULL,
        ordinal INTEGER NOT NULL CHECK(ordinal < 32),
        record BLOB NOT NULL,
        PRIMARY KEY(attempt_id, ordinal)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE attempt_import (
        complete INTEGER PRIMARY KEY CHECK(complete = 1)
    ) STRICT;
";
const PAGE_SCHEMA: &str = "CREATE INDEX attempts_page ON attempts(started_ms DESC, id DESC)";
const INSERT_ATTEMPT: &str = "INSERT INTO attempts (id, started_ms, intent, outcome, damaged, head)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
const INSERT_CLOSURE: &str =
    "INSERT INTO closures (attempt_id, ordinal, record) VALUES (?1, ?2, ?3)";
const SELECT_ROWS: &str = "SELECT a.id, a.started_ms, a.intent, a.outcome, a.damaged, a.head,
            c.ordinal, c.record
     FROM attempts a LEFT JOIN closures c ON c.attempt_id = a.id";
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    MissingIntent,
    Malformed,
    Changed,
}
pub struct AttemptPage {
    pub rows: Vec<Attempt>,
    pub next: Option<String>,
}

pub struct Attempt {
    pub id: String,
    pub scope: Option<Scope>,
    pub outcome: Option<Outcome>,
    pub observed_versions: Vec<String>,
    pub problem: Option<Problem>,
    pub unresolved: bool,
    pub explicitly_closed: bool,
    pub(super) head: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    schema: u32,
    id: String,
    scope: Scope,
    sources: Sources,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Completed {
    schema: u32,
    id: String,
    intent_sha256: String,
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    observed_versions: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProbeScope {
    pub executable: PathBuf,
    pub home: PathBuf,
    pub search_dirs: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npm_binding: Option<super::inspection::NpmBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brew_prefix: Option<PathBuf>,
}
impl ProbeScope {
    pub(super) fn unbound_preview(&self) -> Result<super::inspection::Preview> {
        if let Some(prefix) = &self.brew_prefix {
            if self.npm_binding.is_some() || !super::inspection::absolute(prefix) {
                return Err(invalid("invalid Homebrew closure scope"));
            }
            super::inspection::Preview::unbound_brew(
                super::inspection::Query::BrewFormulae,
                self.executable.clone(),
                self.home.clone(),
                self.search_dirs.clone(),
            )
        } else if let Some(b) = &self.npm_binding {
            if b.node != self.executable {
                return Err(invalid("closure Node binding differs"));
            }
            super::inspection::Preview::npm_probe(
                b.clone(),
                self.home.clone(),
                self.search_dirs.clone(),
            )
        } else {
            return Err(invalid("closure requires npm or Homebrew scope"));
        }
        .map_err(|_| invalid("invalid explicit Tools closure scope"))
    }
    fn schema(&self) -> u32 {
        if self.brew_prefix.is_some() { 3 } else { 2 }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Closure {
    schema: u32,
    id: String,
    head: String,
    scope: ProbeScope,
    observed_records: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    payload: String,
}
pub(super) struct Handle {
    pub id: String,
    head: String,
}
#[derive(Clone)]
struct ClosureRow {
    ordinal: i64,
    record: Vec<u8>,
}
struct Stored {
    id: String,
    started_ms: i64,
    intent: Option<Vec<u8>>,
    outcome: Option<Vec<u8>>,
    damaged: bool,
    head: String,
    closures: Vec<ClosureRow>,
}
impl Stored {
    fn computed_head(&self) -> Result<String> {
        head_of(
            &self.id,
            self.started_ms,
            self.damaged,
            self.intent.as_deref(),
            self.outcome.as_deref(),
            &self.closures,
        )
    }

    fn head_without_latest(&self) -> Result<String> {
        let closures = &self.closures[..self.closures.len().saturating_sub(1)];
        head_of(
            &self.id,
            self.started_ms,
            self.damaged,
            self.intent.as_deref(),
            self.outcome.as_deref(),
            closures,
        )
    }

    fn attempt(&self) -> Result<Attempt> {
        let computed = self.computed_head()?;
        let mut a = Attempt {
            id: self.id.clone(),
            scope: None,
            outcome: None,
            observed_versions: Vec::new(),
            problem: None,
            unresolved: true,
            explicitly_closed: false,
            head: computed.clone(),
        };
        let mut intent = None;
        match &self.intent {
            None => a.problem = Some(Problem::MissingIntent),
            Some(bytes) => {
                match decode_envelope::<Intent>(bytes).and_then(|i| validate_intent(i, &self.id)) {
                    Ok(i) => {
                        a.scope = Some(i.scope.clone());
                        intent = Some(i);
                    }
                    Err(_) => a.problem = Some(Problem::Malformed),
                }
            }
        }
        if self.damaged {
            a.problem = Some(Problem::Malformed);
        }
        if let Some(bytes) = &self.outcome {
            let completed = decode_envelope::<Completed>(bytes).ok();
            let intent_digest = self
                .intent
                .as_deref()
                .map(journal::digest)
                .unwrap_or_default();
            if let (Some(i), Some(c)) = (&intent, completed)
                && c.schema == i.schema
                && c.id == self.id
                && (i.schema >= 3
                    || c.outcome.package != super::PackageState::ProviderCurrentPresent)
                && (i.schema < 3 || c.outcome.package != super::PackageState::ExactPresent)
                && (i.schema >= 3 || c.observed_versions.is_empty())
                && c.observed_versions.len() <= 256
                && c.observed_versions
                    .iter()
                    .all(|v| super::super::valid_observed_version(v) && !v.starts_with("HEAD"))
                && (c.outcome.package != super::PackageState::ProviderCurrentPresent
                    || !c.observed_versions.is_empty())
                && c.intent_sha256 == intent_digest
            {
                a.outcome = Some(c.outcome);
                a.observed_versions = c.observed_versions;
            } else {
                a.problem = Some(Problem::Malformed);
            }
        }
        if a.problem.is_none() && a.outcome.is_some() {
            a.unresolved = false;
        }
        if let Some(latest) = self.closures.last() {
            let without = self.head_without_latest()?;
            let valid = decode_envelope::<Closure>(&latest.record).is_ok_and(|c| {
                c.schema == c.scope.schema()
                    && c.id == self.id
                    && c.head == without
                    && c.scope.unbound_preview().is_ok()
                    && c.observed_records <= super::planning::MAX_VERSION_CLAIMS
            });
            if valid {
                a.explicitly_closed = true;
                a.unresolved = false;
            } else {
                a.problem = Some(Problem::Malformed);
                a.unresolved = true;
            }
        }
        if computed != self.head {
            a.problem = Some(Problem::Changed);
            a.unresolved = true;
            a.explicitly_closed = false;
        }
        Ok(a)
    }
}
fn head_of(
    id: &str,
    started_ms: i64,
    damaged: bool,
    intent: Option<&[u8]>,
    outcome: Option<&[u8]>,
    closures: &[ClosureRow],
) -> Result<String> {
    let intent = intent.map(journal::digest);
    let outcome = outcome.map(journal::digest);
    let closures: Vec<(i64, String)> = closures
        .iter()
        .map(|c| (c.ordinal, journal::digest(&c.record)))
        .collect();
    Ok(journal::digest(
        journal::encode(&(id, started_ms, damaged, intent, outcome, closures))?.as_bytes(),
    ))
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}
fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let payload = journal::encode(value)?;
    let bytes = journal::encode(&Envelope {
        sha256: journal::digest(payload.as_bytes()),
        payload,
    })?
    .into_bytes();
    if bytes.len() > MAX_FILE {
        return Err(invalid("Tools metadata exceeds durable record limit"));
    }
    Ok(bytes)
}
fn decode_envelope<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_FILE {
        return Err(invalid("Tools metadata exceeds bounded read limit"));
    }
    let envelope: Envelope = serde_json::from_slice(bytes)
        .map_err(|_| invalid("malformed Tools metadata; contents withheld"))?;
    if journal::digest(envelope.payload.as_bytes()) != envelope.sha256 {
        return Err(invalid("Tools metadata checksum mismatch"));
    }
    serde_json::from_str(&envelope.payload)
        .map_err(|_| invalid("malformed Tools record; contents withheld"))
}
pub(super) fn valid_scope(s: &Scope) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.len() <= 256
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let absolute = super::inspection::absolute;
    [s.npm.is_some(), s.brew.is_some()]
        .into_iter()
        .filter(|p| *p)
        .count()
        == 1
        && journal::valid_id(&s.repository_id)
        && token(&s.tool)
        && (s.binary.is_empty() || token(&s.binary))
        && if s.brew.is_some() {
            super::brew::formula(&s.package)
        } else if s.npm.is_some() {
            valid_npm_package(&s.package)
        } else {
            false
        }
        && (s.brew.is_some()
            || matches!(
                super::VersionPolicy::parse(crate::model::Provider::Npm, Some(&s.version)),
                Ok(super::VersionPolicy::Exact { .. })
            ))
        && s.version.len() <= 256
        && s.profiles.contains("base")
        && s.profiles.iter().all(|p| token(p))
        && s.bound_tools.contains(&s.tool)
        && s.bound_tools.len() <= 256
        && s.bound_tools.iter().all(|id| token(id))
        && [&s.repository, &s.executable, &s.home]
            .into_iter()
            .all(|p| absolute(p))
        && !s.search_dirs.is_empty()
        && s.search_dirs.len() <= 256
        && s.search_dirs.iter().all(|p| absolute(p))
        && !s.tool_search_dirs.is_empty()
        && s.tool_search_dirs.len() <= super::super::MAX_TOOL_SEARCH_DIRS
        && s.tool_search_dirs.iter().all(|p| absolute(p))
        && (s.npm.is_none() || (s.brew.is_none() && super::npm::valid(s)))
        && (s.brew.is_none() || super::brew::valid(s))
}
fn valid_npm_package(s: &str) -> bool {
    let name = |p: &str| {
        !p.is_empty()
            && p.len() <= 214
            && p.as_bytes()[0].is_ascii_alphanumeric()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    };
    if let Some(s) = s.strip_prefix('@') {
        s.split_once('/').is_some_and(|(a, b)| name(a) && name(b))
    } else {
        name(s)
    }
}
fn schema(scope: &Scope) -> u32 {
    if scope.brew.is_some() { 3 } else { 2 }
}
fn validate_intent(i: Intent, id: &str) -> Result<Intent> {
    if i.schema != schema(&i.scope)
        || i.scope.npm.is_some() != i.sources.npm.is_some()
        || i.scope.brew.is_some() != i.sources.brew.is_some()
        || match (&i.scope.brew, &i.sources.brew_probe) {
            (Some(b), Some(p)) => !p.valid(b),
            (None, None) => false,
            _ => true,
        }
        || i.id != id
        || !valid_scope(&i.scope)
        || i.sources.manifest.path != i.scope.repository.join("dort.toml")
        || i.sources.executable.path != i.scope.executable
        || !journal::valid_id(&i.sources.host_sha256)
        || i.sources
            .manifest
            .sha256
            .as_deref()
            .is_none_or(|h| !journal::valid_id(h))
    {
        return Err(invalid("invalid Tools attempt scope"));
    }
    Ok(i)
}
struct Store {
    db: state_db::Database,
    path: PathBuf,
}
impl Store {
    fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let open = state_db::shared(host, write)?;
        let current = open
            .as_ref()
            .map(|(db, path)| version(db, path))
            .transpose()?
            .unwrap_or(0);
        let (db, path) = if current == VERSION {
            open.expect("version requires open database")
        } else {
            let Some(dir) = state_db::directory(host, false)? else {
                return Ok(None);
            };
            if !write && current == 0 && !has_legacy_entries(&dir)? {
                return Ok(None);
            }
            drop(open);
            let missing = || invalid("Dort's state database is missing.");
            let (mut db, path) = state_db::shared(host, true)?.ok_or_else(missing)?;
            initialize(&mut db, &dir, &path)?;
            if write {
                (db, path)
            } else {
                drop(db);
                state_db::shared(host, false)?.ok_or_else(missing)?
            }
        };
        let mut store = Self { db, path };
        if write {
            store.prune()?;
        }
        Ok(Some(store))
    }
    fn prune(&mut self) -> Result<()> {
        let path = &self.path;
        let cutoff = now_ms().saturating_sub(state_db::KEEP_DAYS * state_db::DAY_MILLIS);
        let expired_batch = "SELECT id FROM attempts INDEXED BY attempts_started
                             WHERE started_ms < ?1 ORDER BY started_ms, rowid LIMIT ?2";
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(
            path,
            tx.execute(
                &format!("DELETE FROM closures WHERE attempt_id IN ({expired_batch})"),
                params![cutoff, PRUNE_BATCH_SIZE],
            ),
        )?;
        state_db::sql(
            path,
            tx.execute(
                &format!("DELETE FROM attempts WHERE id IN ({expired_batch})"),
                params![cutoff, PRUNE_BATCH_SIZE],
            ),
        )?;
        state_db::sql(path, tx.commit())
    }

    fn list(&self, before: Option<&str>, limit: i64) -> Result<Vec<Stored>> {
        let key = before
            .map(|id| {
                self.sql(
                    self.db
                        .query_row(
                            "SELECT started_ms FROM attempts WHERE id = ?1",
                            [id],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional(),
                )?
                .map(|started| (started, id))
                .ok_or_else(|| invalid("Installation record not found. Refresh the list."))
            })
            .transpose()?;
        let range = key.map_or("", |_| "WHERE (started_ms, id) < (?2, ?3)");
        let sql = format!(
            "WITH page AS MATERIALIZED (
                 SELECT * FROM attempts {range} ORDER BY started_ms DESC, id DESC LIMIT ?1
             )
             {} ORDER BY a.started_ms DESC, a.id DESC, c.ordinal",
            SELECT_ROWS.replace("FROM attempts a", "FROM page a"),
        );
        let mut statement = self.sql(self.db.prepare(&sql))?;
        let mut rows = if let Some((started, id)) = key {
            self.sql(statement.query(params![limit, started, id]))?
        } else {
            self.sql(statement.query([limit]))?
        };
        let mut out: Vec<Stored> = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            let mut stored = self.decode_row(row)?;
            if let Some(last) = out.last_mut()
                && last.id == stored.id
            {
                last.closures.append(&mut stored.closures);
            } else {
                out.push(stored);
            }
        }
        Ok(out)
    }

    fn load(&self, id: &str) -> Result<Option<Stored>> {
        let mut statement = self.sql(
            self.db
                .prepare(&format!("{SELECT_ROWS} WHERE a.id = ?1 ORDER BY c.ordinal")),
        )?;
        let mut rows = self.sql(statement.query([id]))?;
        let mut out: Option<Stored> = None;
        while let Some(row) = self.sql(rows.next())? {
            let mut stored = self.decode_row(row)?;
            match &mut out {
                Some(current) if current.id == stored.id => {
                    current.closures.append(&mut stored.closures);
                }
                Some(_) => return Err(db_invalid(&self.path)),
                None => out = Some(stored),
            }
        }
        Ok(out)
    }

    fn decode_row(&self, row: &Row<'_>) -> Result<Stored> {
        let invalid_row = || db_invalid(&self.path);
        let id: String = self.sql(row.get(0))?;
        let started_ms: i64 = self.sql(row.get(1))?;
        let intent: Option<Vec<u8>> = self.sql(row.get(2))?;
        let outcome: Option<Vec<u8>> = self.sql(row.get(3))?;
        let damaged: i64 = self.sql(row.get(4))?;
        let head: String = self.sql(row.get(5))?;
        let ordinal: Option<i64> = self.sql(row.get(6))?;
        let record: Option<Vec<u8>> = self.sql(row.get(7))?;
        let damaged = match damaged {
            0 => false,
            1 => true,
            _ => return Err(invalid_row()),
        };
        if !journal::valid_id(&id)
            || !journal::valid_id(&head)
            || intent.as_ref().is_some_and(|bytes| bytes.len() > MAX_FILE)
            || outcome.as_ref().is_some_and(|bytes| bytes.len() > MAX_FILE)
        {
            return Err(invalid_row());
        }
        let closure = match (ordinal, record) {
            (None, None) => None,
            (Some(ordinal), Some(record)) => {
                let ordinal = usize::try_from(ordinal).map_err(|_| invalid_row())?;
                if ordinal >= MAX_CLOSURES || record.len() > MAX_FILE {
                    return Err(invalid_row());
                }
                Some(ClosureRow {
                    ordinal: ordinal as i64,
                    record,
                })
            }
            _ => return Err(invalid_row()),
        };
        Ok(Stored {
            id,
            started_ms,
            intent,
            outcome,
            damaged,
            head,
            closures: closure.into_iter().collect(),
        })
    }

    fn insert_begin(&mut self, id: &str, started_ms: i64, intent: &[u8]) -> Result<Handle> {
        let head = head_of(id, started_ms, false, Some(intent), None, &[])?;
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(
            path,
            tx.execute(
                INSERT_ATTEMPT,
                params![id, started_ms, intent, Option::<&[u8]>::None, 0_i64, &head],
            ),
        )?;
        state_db::sql(path, tx.commit())?;
        Ok(Handle {
            id: id.into(),
            head,
        })
    }

    fn update_outcome(&mut self, stored: &Stored, outcome: &[u8]) -> Result<()> {
        let head = head_of(
            &stored.id,
            stored.started_ms,
            stored.damaged,
            stored.intent.as_deref(),
            Some(outcome),
            &stored.closures,
        )?;
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(
            path,
            tx.execute(
                "UPDATE attempts SET outcome = ?1, head = ?2 WHERE id = ?3",
                params![outcome, &head, &stored.id],
            ),
        )?;
        state_db::sql(path, tx.commit())
    }

    fn add_closure(
        &mut self,
        forced_id: &str,
        ordinal: i64,
        record: &[u8],
        head: &str,
    ) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(
            path,
            tx.execute(INSERT_CLOSURE, params![forced_id, ordinal, record]),
        )?;
        state_db::sql(
            path,
            tx.execute(
                "UPDATE attempts SET head = ?1 WHERE id = ?2",
                params![head, forced_id],
            ),
        )?;
        state_db::sql(path, tx.commit())
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }
}
fn db_invalid(path: &Path) -> Error {
    Error::Invalid(format!(
        "Invalid tool attempts database: {}",
        path.display()
    ))
}
fn version(db: &Connection, path: &Path) -> Result<i32> {
    let version = state_db::component_version(db, path, COMPONENT)?;
    match version {
        0..=VERSION => Ok(version),
        _ => Err(Error::Invalid(format!(
            "Unsupported tool attempts database version {version}: {}",
            path.display()
        ))),
    }
}
fn initialize(db: &mut Connection, dir: &PrivateDir, path: &Path) -> Result<()> {
    let tx = state_db::sql(
        path,
        db.transaction_with_behavior(TransactionBehavior::Immediate),
    )?;
    let current = version(&tx, path)?;
    if current == 0 {
        state_db::sql(path, tx.execute_batch(SCHEMA))?;
        import_legacy(&tx, dir, path)?;
        state_db::sql(
            path,
            tx.execute("INSERT INTO attempt_import VALUES (1)", []),
        )?;
    }
    if current < VERSION {
        state_db::sql(path, tx.execute(PAGE_SCHEMA, []))?;
        state_db::set_component_version(&tx, path, COMPONENT, VERSION)?;
    }
    state_db::sql(path, tx.commit())
}
fn legacy_root(dir: &PrivateDir) -> Result<Option<PrivateDir>> {
    PrivateDir::open(&dir.path.join(LEGACY_DIR), false)
}
fn legacy_entries(root: &PrivateDir) -> Result<Dir> {
    Dir::read_from(&root.file).map_err(|e| io_error("list Tools state", &root.path, e))
}
fn has_legacy_entries(dir: &PrivateDir) -> Result<bool> {
    let Some(root) = legacy_root(dir)? else {
        return Ok(false);
    };
    Ok(legacy_entries(&root)?.any(|entry| {
        !matches!(
            entry.as_ref().map(|e| e.file_name().to_bytes()),
            Ok(b"." | b"..")
        )
    }))
}
fn names(dir: &PrivateDir, limit: usize) -> Result<Vec<String>> {
    let mut names = vec![];
    for item in legacy_entries(dir)? {
        let item = item.map_err(|e| io_error("list Tools state entry", &dir.path, e))?;
        let raw = item.file_name().to_bytes();
        if raw == b"." || raw == b".." {
            continue;
        }
        if names.len() >= limit {
            return Err(invalid("Tools state entry limit exceeded"));
        }
        names.push(String::from_utf8(raw.to_vec()).map_err(|_| {
            invalid("Tools state names must be UTF-8; explicit manual repair required")
        })?);
    }
    names.sort();
    Ok(names)
}
fn read_bytes(dir: &PrivateDir, name: &str) -> Result<Vec<u8>> {
    let mut file = File::from(
        fs::openat(
            &dir.file,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io_error("open private Tools metadata", dir.path.join(name), e))?,
    );
    dir.check_file(&file, name)?;
    let stat = |file: &File| {
        fs::fstat(file)
            .map(|s| Fingerprint::from_stat(&s))
            .map_err(|e| io_error("inspect Tools metadata", &dir.path, e))
    };
    let before = stat(&file)?;
    if before.size < 0 || before.size as usize > MAX_FILE {
        return Err(invalid("Tools metadata exceeds bounded read limit"));
    }
    let mut bytes = vec![];
    (&mut file)
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error("read Tools metadata", &dir.path, e))?;
    let named = fs::statat(&dir.file, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| io_error("recheck Tools metadata", &dir.path, e))?;
    if bytes.len() > MAX_FILE || before != stat(&file)? || before != Fingerprint::from_stat(&named)
    {
        return Err(invalid("Tools metadata changed during bounded read"));
    }
    Ok(bytes)
}
fn closure_index(name: &str) -> Option<usize> {
    let digits = name.strip_prefix("close-")?.strip_suffix(".json")?;
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}
fn legacy_started_ms(dir: &PrivateDir) -> Result<i64> {
    let modified = match fs::statat(&dir.file, "intent.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => Fingerprint::from_stat(&stat).modified,
        Err(_) => fs::fstat(&dir.file)
            .map(|stat| Fingerprint::from_stat(&stat).modified)
            .map_err(|e| io_error("inspect Tools attempt directory", &dir.path, e))?,
    };
    Ok(modified
        .0
        .saturating_mul(1000)
        .saturating_add(modified.1 / 1_000_000))
}
fn legacy_directory_fingerprint(dir: &PrivateDir, exclude: Option<&str>) -> Result<String> {
    let stat = fs::fstat(&dir.file)
        .map_err(|e| io_error("inspect Tools attempt directory", &dir.path, e))?;
    let identity = (
        stat.st_dev,
        stat.st_ino,
        stat.st_uid,
        stat.st_gid,
        stat.st_mode,
    );
    let mut entries = vec![];
    for name in names(dir, LEGACY_LIMIT)?
        .into_iter()
        .filter(|n| Some(n.as_str()) != exclude)
    {
        let stat = fs::statat(&dir.file, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("inspect Tools attempt entry", &dir.path, e))?;
        let fp = Fingerprint::from_stat(&stat);
        let digest = read_bytes(dir, &name)
            .ok()
            .map(|bytes| journal::digest(&bytes));
        let named = fs::statat(&dir.file, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| io_error("recheck Tools attempt entry", &dir.path, e))?;
        if fp != Fingerprint::from_stat(&named) {
            return Err(invalid("Tools attempt changed during diagnosis"));
        }
        entries.push((name, fp, digest));
    }
    Ok(journal::digest(
        journal::encode(&(identity, entries))?.as_bytes(),
    ))
}
fn import_legacy(db: &Connection, dir: &PrivateDir, path: &Path) -> Result<()> {
    let Some(root) = legacy_root(dir)? else {
        return Ok(());
    };
    let mut insert_attempt = state_db::sql(path, db.prepare(INSERT_ATTEMPT))?;
    let mut insert_closure = state_db::sql(path, db.prepare(INSERT_CLOSURE))?;
    for entry in legacy_entries(&root)? {
        let entry = entry.map_err(|e| io_error("list Tools state entry", &root.path, e))?;
        let raw = entry.file_name();
        if matches!(raw.to_bytes(), b"." | b"..") {
            continue;
        }
        let id = String::from_utf8(raw.to_bytes().to_vec()).map_err(|_| {
            invalid("Tools state names must be UTF-8; explicit manual repair required")
        })?;
        if !journal::valid_id(&id) {
            return Err(invalid(
                "unexpected Tools state entry; explicit manual repair required",
            ));
        }
        let attempt_dir = root.child(std::ffi::OsStr::new(&id))?;
        let files = names(&attempt_dir, LEGACY_LIMIT)?;
        let damaged = files.iter().any(|n| {
            !["intent.json", "outcome.json"].contains(&n.as_str()) && closure_index(n).is_none()
        });
        let intent = files
            .iter()
            .any(|n| n == "intent.json")
            .then(|| read_bytes(&attempt_dir, "intent.json").unwrap_or_default());
        let outcome = files
            .iter()
            .any(|n| n == "outcome.json")
            .then(|| read_bytes(&attempt_dir, "outcome.json").unwrap_or_default());
        let mut closure_files: Vec<(usize, String)> = files
            .iter()
            .filter_map(|name| closure_index(name).map(|i| (i, name.clone())))
            .collect();
        closure_files.sort_by_key(|(i, _)| *i);
        if closure_files.len() > MAX_CLOSURES {
            return Err(invalid("Tools closure record limit reached"));
        }
        let mut closures: Vec<ClosureRow> = closure_files
            .iter()
            .enumerate()
            .map(|(index, (_, name))| ClosureRow {
                ordinal: index as i64,
                record: read_bytes(&attempt_dir, name).unwrap_or_default(),
            })
            .collect();
        let started_ms = legacy_started_ms(&attempt_dir)?;
        if let Some((_, last_name)) = closure_files.last() {
            let old_head = legacy_directory_fingerprint(&attempt_dir, Some(last_name.as_str()))?;
            let last = closures.len() - 1;
            if let Ok(mut closure) = decode_envelope::<Closure>(&closures[last].record)
                && closure.schema == closure.scope.schema()
                && closure.id == id
                && closure.head == old_head
                && closure.scope.unbound_preview().is_ok()
                && closure.observed_records <= super::planning::MAX_VERSION_CLAIMS
            {
                closure.head = head_of(
                    &id,
                    started_ms,
                    damaged,
                    intent.as_deref(),
                    outcome.as_deref(),
                    &closures[..last],
                )?;
                closures[last].record = encode(&closure)?;
            }
        }
        let head = head_of(
            &id,
            started_ms,
            damaged,
            intent.as_deref(),
            outcome.as_deref(),
            &closures,
        )?;
        state_db::sql(
            path,
            insert_attempt.execute(params![
                id,
                started_ms,
                intent,
                outcome,
                i64::from(damaged),
                head
            ]),
        )?;
        for closure in &closures {
            state_db::sql(
                path,
                insert_closure.execute(params![id, closure.ordinal, closure.record.as_slice()]),
            )?;
        }
    }
    Ok(())
}
/// Read-only; unavailable storage is an error, never a healthy empty inventory.
pub fn diagnose(host: &HostContext) -> Result<Vec<Attempt>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(vec![]);
    };
    store.list(None, -1)?.iter().map(Stored::attempt).collect()
}

pub fn page(host: &HostContext, before: Option<&str>) -> Result<AttemptPage> {
    if before.is_some_and(|id| !journal::valid_id(id)) {
        return Err(invalid("Invalid installation record ID."));
    }
    let Some(store) = Store::open(host, false)? else {
        return Ok(AttemptPage {
            rows: vec![],
            next: None,
        });
    };
    let mut saved = store.list(before, PAGE_SIZE as i64 + 1)?;
    let next = if saved.len() > PAGE_SIZE {
        saved.pop();
        saved.last().map(|attempt| attempt.id.clone())
    } else {
        None
    };
    let rows = saved.iter().map(Stored::attempt).collect::<Result<_>>()?;
    Ok(AttemptPage { rows, next })
}

pub(super) fn begin(
    host: &HostContext,
    lock: &WriterLock,
    scope: Scope,
    sources: Sources,
) -> Result<Handle> {
    lock.check_context(host)?;
    if !valid_scope(&scope) {
        return Err(invalid("invalid Tools installation scope"));
    }
    let id = adoption::transaction_id();
    let bytes = encode(&Intent {
        schema: schema(&scope),
        id: id.clone(),
        scope,
        sources,
    })?;
    let mut store =
        Store::open(host, true)?.ok_or_else(|| invalid("Tools attempt storage unavailable"))?;
    store.insert_begin(&id, now_ms(), &bytes)
}
fn verify_stored(stored: &Stored, handle: &Handle) -> Result<()> {
    let a = stored.attempt()?;
    if a.head != handle.head
        || a.problem.is_some()
        || !a.unresolved
        || a.outcome.is_some()
        || a.explicitly_closed
    {
        return Err(invalid("Tools attempt changed; installer/outcome refused"));
    }
    Ok(())
}
pub(super) fn verify_pending(host: &HostContext, handle: &Handle) -> Result<()> {
    let store = Store::open(host, false)?.ok_or_else(|| invalid("Tools attempt not found"))?;
    let stored = store
        .load(&handle.id)?
        .ok_or_else(|| invalid("Tools attempt not found"))?;
    verify_stored(&stored, handle)
}
pub(super) fn finish(
    host: &HostContext,
    lock: &WriterLock,
    handle: &Handle,
    outcome: Outcome,
    observed_versions: Vec<String>,
) -> Result<()> {
    lock.check_context(host)?;
    let mut store = Store::open(host, true)?.ok_or_else(|| invalid("Tools attempt not found"))?;
    let stored = store
        .load(&handle.id)?
        .ok_or_else(|| invalid("Tools attempt not found"))?;
    verify_stored(&stored, handle)?;
    let intent_bytes = stored
        .intent
        .as_deref()
        .ok_or_else(|| invalid("invalid Tools attempt scope"))?;
    let intent = validate_intent(decode_envelope::<Intent>(intent_bytes)?, &handle.id)?;
    let completed = Completed {
        schema: intent.schema,
        id: handle.id.clone(),
        intent_sha256: journal::digest(intent_bytes),
        outcome,
        observed_versions,
    };
    let bytes = encode(&completed)?;
    store.update_outcome(&stored, &bytes)
}
pub fn get(host: &HostContext, id: &str) -> Result<Attempt> {
    if !journal::valid_id(id) {
        return Err(invalid("invalid Tools attempt identifier"));
    }
    let Some(store) = Store::open(host, false)? else {
        return Err(invalid("Tools attempt not found"));
    };
    let stored = store
        .load(id)?
        .ok_or_else(|| invalid("Tools attempt not found"))?;
    stored.attempt()
}
pub(super) fn close(
    host: &HostContext,
    lock: &WriterLock,
    id: &str,
    expected_head: &str,
    scope: ProbeScope,
    records: usize,
) -> Result<Attempt> {
    lock.check_context(host)?;
    if !journal::valid_id(id) {
        return Err(invalid("invalid Tools attempt identifier"));
    }
    let mut store = Store::open(host, true)?.ok_or_else(|| invalid("Tools attempt not found"))?;
    let stored = store
        .load(id)?
        .ok_or_else(|| invalid("Tools attempt not found"))?;
    let a = stored.attempt()?;
    if a.head != expected_head || !a.unresolved {
        return Err(invalid(
            "Tools closure scope changed; request a fresh review",
        ));
    }
    let next = stored.closures.last().map_or(0, |c| c.ordinal + 1);
    if next >= MAX_CLOSURES as i64 {
        return Err(invalid("Tools closure record limit reached"));
    }
    let c = Closure {
        schema: scope.schema(),
        id: id.into(),
        head: expected_head.into(),
        scope,
        observed_records: records,
    };
    let record = encode(&c)?;
    let mut closures = stored.closures.clone();
    closures.push(ClosureRow {
        ordinal: next,
        record: record.clone(),
    });
    let head = head_of(
        &stored.id,
        stored.started_ms,
        stored.damaged,
        stored.intent.as_deref(),
        stored.outcome.as_deref(),
        &closures,
    )?;
    store.add_closure(id, next, &record, &head)?;
    let updated = store
        .load(id)?
        .ok_or_else(|| invalid("Tools attempt not found"))?;
    updated.attempt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        context::HostContext,
        platform::{Architecture, Platform},
    };
    use std::{ffi::OsStr, os::unix::fs::PermissionsExt};

    fn setup() -> (tempfile::TempDir, HostContext, String, PrivateDir) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        std::fs::create_dir(&home).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let legacy = PrivateDir::open(&host.state_dir.join(LEGACY_DIR), true)
            .unwrap()
            .unwrap();
        let id = "a".repeat(64);
        fs::mkdirat(&legacy.file, id.as_str(), Mode::from_raw_mode(0o700)).unwrap();
        legacy.sync().unwrap();
        let attempt = legacy.child(OsStr::new(&id)).unwrap();
        (temp, host, id, attempt)
    }

    fn probe(attempt: &PrivateDir) -> ProbeScope {
        let root = attempt.path.parent().unwrap().parent().unwrap();
        ProbeScope {
            executable: root.join("prefix/Homebrew/bin/brew"),
            home: root.to_owned(),
            search_dirs: vec![root.join("bin")],
            npm_binding: None,
            brew_prefix: Some(root.join("prefix")),
        }
    }

    #[test]
    fn legacy_closed_record_import_remaps_its_head_and_stays_closed() {
        let (_temp, host, id, attempt) = setup();
        let scope = probe(&attempt);
        let old_head = legacy_directory_fingerprint(&attempt, None).unwrap();
        attempt
            .create(
                "close-0000.json",
                &encode(&Closure {
                    schema: scope.schema(),
                    id: id.clone(),
                    head: old_head,
                    scope,
                    observed_records: 0,
                })
                .unwrap(),
            )
            .unwrap();
        let imported = diagnose(&host).unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].id, id);
        assert!(imported[0].explicitly_closed && !imported[0].unresolved);
        assert_eq!(imported[0].problem, Some(Problem::MissingIntent));
        assert!(attempt.path.join("close-0000.json").exists());
        let other = "b".repeat(64);
        let legacy = PrivateDir::open(&host.state_dir.join(LEGACY_DIR), false)
            .unwrap()
            .unwrap();
        fs::mkdirat(&legacy.file, other.as_str(), Mode::from_raw_mode(0o700)).unwrap();
        assert_eq!(diagnose(&host).unwrap().len(), 1);
        let db = rusqlite::Connection::open(host.state_dir.join(state_db::NAME)).unwrap();
        let complete: i64 = db
            .query_row("SELECT complete FROM attempt_import", [], |row| row.get(0))
            .unwrap();
        assert_eq!(complete, 1);
        assert_eq!(
            std::fs::metadata(host.state_dir.join(state_db::NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn writable_open_prunes_one_oldest_batch_with_its_closures() {
        let (_temp, host, live_id, legacy) = setup();
        let mut db = Store::open(&host, true).unwrap().unwrap().db;
        let now = now_ms();
        let days_ago = |days| now - days * state_db::DAY_MILLIS;
        let ids: Vec<_> = (0..204).rev().map(|i| format!("{i:064x}")).collect();
        let tx = db.transaction().unwrap();
        for (i, id) in ids.iter().enumerate() {
            let started = match i {
                0..201 => days_ago(91),
                201..203 => days_ago(92),
                _ => days_ago(89),
            };
            tx.execute(
                INSERT_ATTEMPT,
                params![id, started, None::<&[u8]>, None::<&[u8]>, 0, id],
            )
            .unwrap();
            for ordinal in 0..2 {
                tx.execute(INSERT_CLOSURE, params![id, ordinal, &b"closure"[..]])
                    .unwrap();
            }
        }
        tx.commit().unwrap();

        let retained = |sql| {
            db.prepare(sql)
                .unwrap()
                .query_map([&live_id], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let assert_retained = |expected: &[String]| {
            let attempts = retained("SELECT id FROM attempts WHERE id <> ?1 ORDER BY id DESC");
            assert_eq!(attempts.len(), expected.len());
            assert_eq!(attempts, expected);
            assert_eq!(
                retained(
                    "SELECT attempt_id FROM closures WHERE attempt_id <> ?1 ORDER BY attempt_id DESC, ordinal"
                ),
                expected
                    .iter()
                    .flat_map(|id| [id.clone(), id.clone()])
                    .collect::<Vec<_>>()
            );
        };
        db.execute_batch(
            "CREATE TRIGGER reject_prune BEFORE DELETE ON attempts BEGIN
                SELECT RAISE(ABORT, 'reject prune');
             END;",
        )
        .unwrap();
        assert!(Store::open(&host, true).is_err());
        assert_retained(&ids);
        db.execute_batch("DROP TRIGGER reject_prune").unwrap();

        let pending = get(&host, &live_id).unwrap();
        let lock = WriterLock::acquire(&host).unwrap();
        let closed = close(&host, &lock, &live_id, &pending.head, probe(&legacy), 0).unwrap();
        assert!(closed.explicitly_closed && !closed.unresolved);
        assert_retained(&[&ids[98..201], &ids[203..]].concat());

        for first in [198, 201] {
            Store::open(&host, true).unwrap().unwrap();
            assert_retained(&[&ids[first..201], &ids[203..]].concat());
            assert!(get(&host, &live_id).unwrap().explicitly_closed);
        }
    }

    #[test]
    fn legacy_malformed_latest_closure_is_preserved_as_malformed() {
        let (_temp, host, id, attempt) = setup();
        attempt
            .create("close-0000.json", b"PRIVATE_BAD_CLOSURE")
            .unwrap();
        let imported = diagnose(&host).unwrap();
        assert_eq!(imported.len(), 1);
        assert!(imported[0].unresolved);
        assert_eq!(imported[0].problem, Some(Problem::Malformed));
        let scope = probe(&attempt);
        let lock = crate::state::WriterLock::acquire(&host).unwrap();
        let closed = close(&host, &lock, &id, &imported[0].head, scope, 0).unwrap();
        assert!(closed.explicitly_closed && !closed.unresolved);
    }
}
