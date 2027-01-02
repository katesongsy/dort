//! Script history in the shared state database, with recoverable durable records.
use super::{Attempt, Status, encode, invalid};
use crate::{
    Result,
    context::HostContext,
    error::io_error,
    journal,
    local::LocalConfig,
    state::{PrivateDir, WriterLock},
    state_db,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const COMPONENT: &str = "script_attempts";
const VERSION: i32 = 2;
const FILTER_INDEXES: &str = "
    CREATE INDEX script_attempts_status ON script_attempts(repository_id, status, started_ns DESC, id DESC);
    CREATE INDEX script_attempts_script_status ON script_attempts(repository_id, script, status, started_ns DESC, id DESC);
";
const DIRECTORY: &str = "scripts-attempts";
const MAX_RECORD: u64 = 64 * 1024;
const PAGE_LIMIT: usize = 100;
const SCHEMA: &str = "
    CREATE TABLE script_attempts (
        id TEXT PRIMARY KEY,
        repository_id TEXT NOT NULL,
        script TEXT NOT NULL,
        started_ns INTEGER NOT NULL,
        status TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        change_fingerprint TEXT,
        record TEXT NOT NULL,
        record_sha256 TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX script_attempts_history ON script_attempts(repository_id, started_ns DESC, id DESC);
    CREATE INDEX script_attempts_latest ON script_attempts(repository_id, script, started_ns DESC, id DESC);
    CREATE INDEX script_attempts_success ON script_attempts(repository_id, script, started_ns DESC, id DESC)
        WHERE status = 'succeeded';
    CREATE TABLE script_attempt_pending (
        id TEXT PRIMARY KEY,
        previous_sha256 TEXT,
        record TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
";
const COLUMNS: &str = "id, repository_id, script, started_ns, status, fingerprint, change_fingerprint, record, record_sha256";
const UPSERT: &str = "INSERT INTO script_attempts VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
    ON CONFLICT(id) DO UPDATE SET repository_id=excluded.repository_id, script=excluded.script,
    started_ns=excluded.started_ns, status=excluded.status, fingerprint=excluded.fingerprint,
    change_fingerprint=excluded.change_fingerprint, record=excluded.record, record_sha256=excluded.record_sha256";

fn status(value: Status) -> &'static str {
    match value {
        Status::Succeeded => "succeeded",
        Status::Failed => "failed",
        Status::SpawnFailed => "spawn_failed",
        Status::TimedOut => "timed_out",
        Status::Cancelled => "cancelled",
        Status::Interrupted => "interrupted",
    }
}
fn started(a: &Attempt) -> Result<i64> {
    i64::try_from(
        a.started_ns
            .unwrap_or_else(|| a.started.saturating_mul(1_000_000_000)),
    )
    .map_err(|_| invalid("Invalid script attempt time."))
}
fn decode(id: &str, record: &str) -> Result<Attempt> {
    if record.len() as u64 > MAX_RECORD || !journal::valid_id(id) {
        return Err(invalid("Invalid script history record."));
    }
    let a: Attempt =
        serde_json::from_str(record).map_err(|_| invalid("Invalid script history record."))?;
    if a.schema != 1
        || a.id != id
        || !journal::valid_id(&a.repository_id)
        || !journal::valid_id(&a.fingerprint)
        || a.change_fingerprint
            .as_deref()
            .is_some_and(|h| !journal::valid_id(h))
    {
        return Err(invalid("Invalid script history record."));
    }
    started(&a)?;
    Ok(a)
}
fn sha(record: &str) -> String {
    journal::digest(record.as_bytes())
}
fn state(host: &HostContext) -> Result<Option<PrivateDir>> {
    PrivateDir::open(&host.state_dir.join(DIRECTORY), false)
}
fn repository_id(host: &HostContext, root: &Path) -> Result<String> {
    LocalConfig::load(host)?
        .repository_id(root)
        .map(str::to_owned)
        .ok_or_else(|| invalid("Choose a registered repository."))
}
fn put(db: &Connection, path: &Path, record: &str, a: &Attempt) -> Result<()> {
    state_db::sql(
        path,
        db.execute(
            UPSERT,
            params![
                a.id,
                a.repository_id,
                a.script,
                started(a)?,
                status(a.status),
                a.fingerprint,
                a.change_fingerprint,
                record,
                sha(record),
            ],
        ),
    )?;
    Ok(())
}

/// Only initial migration and an explicit rebuild enumerate the legacy record directory.
fn import(db: &Connection, path: &Path, state: Option<&PrivateDir>) -> Result<usize> {
    let Some(state) = state else {
        return Ok(0);
    };
    let dir = rustix::fs::Dir::read_from(&state.file)
        .map_err(|e| io_error("list saved script records", &state.path, e))?;
    let mut count = 0;
    for entry in dir {
        let entry = entry.map_err(|e| io_error("read saved script record", &state.path, e))?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        let record = state
            .read_bounded(name, MAX_RECORD)?
            .ok_or_else(|| invalid("A saved script record disappeared during import."))?;
        let a = decode(id, &record)?;
        put(db, path, &record, &a)?;
        count += 1;
    }
    Ok(count)
}

struct Indexed {
    attempt: Attempt,
    record: String,
    digest: String,
}
type Stored = (
    String,
    String,
    String,
    i64,
    String,
    String,
    Option<String>,
    String,
    String,
);
fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
    ))
}
fn indexed(value: Stored) -> Result<Indexed> {
    let (id, repo, script, time, status_text, fingerprint, change, record, digest) = value;
    let a = decode(&id, &record)?;
    if a.repository_id != repo
        || a.script != script
        || started(&a)? != time
        || status(a.status) != status_text
        || a.fingerprint != fingerprint
        || a.change_fingerprint != change
        || sha(&record) != digest
    {
        return Err(invalid(
            "Script history index is inconsistent. Run dort scripts rebuild-history.",
        ));
    }
    Ok(Indexed {
        attempt: a,
        record,
        digest,
    })
}

pub(super) struct Store {
    db: Connection,
    path: PathBuf,
}
impl Store {
    pub(super) fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let open = state_db::shared(host, write)?;
        let version = open
            .as_ref()
            .map(|(db, p)| state_db::component_version(db, p, COMPONENT))
            .transpose()?
            .unwrap_or(0);
        if !(0..=VERSION).contains(&version) {
            return Err(invalid("Unsupported script history index version."));
        }
        let (db, path) = if version == VERSION {
            open.expect("version requires database")
        } else {
            let legacy = if version == 0 { state(host)? } else { None };
            if version == 0 && !write && legacy.is_none() {
                return Ok(None);
            }
            drop(open);
            let (mut db, path) = state_db::shared(host, true)?
                .ok_or_else(|| invalid("Script history database unavailable."))?;
            let tx = state_db::sql(
                &path,
                db.transaction_with_behavior(TransactionBehavior::Immediate),
            )?;
            let version = state_db::component_version(&tx, &path, COMPONENT)?;
            if version == 0 {
                state_db::sql(&path, tx.execute_batch(SCHEMA))?;
                import(&tx, &path, legacy.as_ref())?;
            } else if !(1..=VERSION).contains(&version) {
                return Err(invalid("Unsupported script history index version."));
            }
            if version < VERSION {
                state_db::sql(&path, tx.execute_batch(FILTER_INDEXES))?;
                state_db::set_component_version(&tx, &path, COMPONENT, VERSION)?;
            }
            state_db::sql(&path, tx.commit())?;
            (db, path)
        };
        let mut store = Self { db, path };
        if store.has_pending()? {
            if !write {
                drop(store);
                let (db, path) = state_db::shared(host, true)?
                    .ok_or_else(|| invalid("Script history database unavailable."))?;
                store = Self { db, path };
            }
            store.finish_pending(host)?;
        }
        Ok(Some(store))
    }
    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }
    fn has_pending(&self) -> Result<bool> {
        self.sql(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM script_attempt_pending)",
            [],
            |r| r.get(0),
        ))
    }
    fn one(&self, where_clause: &str, args: impl rusqlite::Params) -> Result<Option<Indexed>> {
        self.sql(
            self.db
                .query_row(
                    &format!("SELECT {COLUMNS} FROM script_attempts {where_clause}"),
                    args,
                    row,
                )
                .optional(),
        )?
        .map(indexed)
        .transpose()
    }
    fn list(
        &self,
        repo: &str,
        before: Option<&str>,
        limit: Option<usize>,
        filter: &HistoryFilter,
    ) -> Result<Vec<Attempt>> {
        let cursor = if let Some(id) = before {
            let r = self
                .one("WHERE repository_id=?1 AND id=?2", params![repo, id])?
                .ok_or_else(|| invalid("History cursor not found. Refresh history."))?;
            Some((started(&r.attempt)?, r.attempt.id))
        } else {
            None
        };
        // Build only fixed SQL clauses; values are bound parameters. Optional
        // equality predicates retain the matching repository/script/status index.
        use rusqlite::types::Value;
        let mut query = format!("SELECT {COLUMNS} FROM script_attempts WHERE repository_id=?");
        let mut args = vec![Value::Text(repo.to_owned())];
        if let Some(script) = &filter.script {
            query.push_str(" AND script=?");
            args.push(Value::Text(script.clone()));
        }
        if let Some(status_value) = filter.status {
            query.push_str(" AND status=?");
            args.push(Value::Text(status(status_value).to_owned()));
        }
        if let Some(since) = filter.since {
            let ns = since
                .checked_mul(1_000_000_000)
                .and_then(|n| i64::try_from(n).ok())
                .ok_or_else(|| invalid("Invalid script history start time."))?;
            query.push_str(" AND started_ns>=?");
            args.push(Value::Integer(ns));
        }
        if let Some((time, id)) = cursor {
            query.push_str(" AND (started_ns,id)<(?,?)");
            args.push(Value::Integer(time));
            args.push(Value::Text(id));
        }
        query.push_str(" ORDER BY started_ns DESC,id DESC LIMIT ?");
        args.push(Value::Integer(limit.map_or(-1, |n| n as i64)));
        let mut select = self.sql(self.db.prepare(&query))?;
        let mut rows = self.sql(select.query(rusqlite::params_from_iter(args)))?;
        let mut out = Vec::new();
        while let Some(r) = self.sql(rows.next())? {
            out.push(indexed(self.sql(row(r))?)?.attempt);
        }
        Ok(out)
    }
    pub(super) fn latest(
        &self,
        host: &HostContext,
        repo: &str,
        id: &str,
        success: bool,
        verify: bool,
    ) -> Result<Option<Attempt>> {
        let condition = if success {
            "WHERE repository_id=?1 AND script=?2 AND status='succeeded' ORDER BY started_ns DESC,id DESC LIMIT 1"
        } else {
            "WHERE repository_id=?1 AND script=?2 ORDER BY started_ns DESC,id DESC LIMIT 1"
        };
        let result = self.one(condition, params![repo, id])?;
        if verify && let Some(r) = &result {
            verify_saved(host, r)?;
        }
        Ok(result.map(|r| r.attempt))
    }

    /// The committed pending row contains the exact next record. Repair may
    /// finish publication after a crash, but cannot execute or invent success.
    fn finish_pending(&mut self, host: &HostContext) -> Result<()> {
        let path = &self.path;
        loop {
            let tx = state_db::sql(
                path,
                self.db
                    .transaction_with_behavior(TransactionBehavior::Immediate),
            )?;
            let pending: Option<(String,Option<String>,String)> = state_db::sql(path,tx.query_row(
                "SELECT id,previous_sha256,record FROM script_attempt_pending ORDER BY id LIMIT 1",[],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional())?;
            let Some((id, previous, record)) = pending else {
                state_db::sql(path, tx.commit())?;
                return Ok(());
            };
            let a = decode(&id, &record)?;
            let state = state(host)?.ok_or_else(|| invalid("Saved script records are missing."))?;
            let name = format!("{id}.json");
            let current = state.read_bounded(&name, MAX_RECORD)?;
            let current_hash = current.as_deref().map(sha);
            if current_hash.as_deref() != Some(sha(&record).as_str()) {
                if current_hash != previous {
                    return Err(invalid(
                        "Saved script record changed during publication. Restore the record before retrying.",
                    ));
                }
                if previous.is_none() {
                    state.create_backup(&name, record.as_bytes())?;
                } else {
                    state.replace_checked(&name, &record, || {
                        if state.read_bounded(&name, MAX_RECORD)?.as_deref().map(sha) != previous {
                            return Err(invalid("Saved script record changed during publication."));
                        }
                        Ok(())
                    })?;
                }
            }
            put(&tx, path, &record, &a)?;
            state_db::sql(
                path,
                tx.execute("DELETE FROM script_attempt_pending WHERE id=?1", [id]),
            )?;
            state_db::sql(path, tx.commit())?;
        }
    }
    pub(super) fn persist(host: &HostContext, a: &Attempt, create: bool) -> Result<()> {
        let mut store = Self::open(host, true)?
            .ok_or_else(|| invalid("Script history database unavailable."))?;
        let existing = store.one("WHERE id=?1", [&a.id])?;
        if existing.is_some() == create {
            return Err(invalid("Script record identity changed."));
        }
        if let Some(r) = &existing {
            verify_saved(host, r)?;
            let old = &r.attempt;
            if old.repository_id != a.repository_id
                || old.script != a.script
                || started(old)? != started(a)?
                || old.fingerprint != a.fingerprint
                || old.change_fingerprint != a.change_fingerprint
            {
                return Err(invalid("Script attempt evidence is immutable."));
            }
        }
        let previous = existing.map(|r| r.digest);
        let record = encode(a)?;
        decode(&a.id, &record)?;
        // Stage the intended metadata durably before the filesystem transition.
        store.sql(store.db.execute(
            "INSERT INTO script_attempt_pending VALUES (?1,?2,?3)",
            params![a.id, previous, record],
        ))?;
        store.finish_pending(host)
    }
}
fn verify_saved(host: &HostContext, r: &Indexed) -> Result<()> {
    let state = state(host)?.ok_or_else(|| {
        invalid("Saved script records are missing. Run dort scripts rebuild-history.")
    })?;
    let record = state.read_bounded(&format!("{}.json", r.attempt.id), MAX_RECORD)?;
    if record.as_deref() != Some(r.record.as_str()) {
        return Err(invalid(
            "Saved script record differs from the index. Run dort scripts rebuild-history after checking the saved record.",
        ));
    }
    Ok(())
}

/// Indexed history criteria. The cursor is always the last visible attempt ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub script: Option<String>,
    pub status: Option<Status>,
    /// Include attempts started at or after these UTC epoch seconds.
    pub since: Option<u64>,
}

pub struct HistoryPage {
    pub rows: Vec<Attempt>,
    pub next: Option<String>,
}
pub fn history(host: &HostContext, root: &Path) -> Result<Vec<Attempt>> {
    let repo = repository_id(host, root)?;
    let Some(store) = Store::open(host, false)? else {
        return Ok(vec![]);
    };
    store.list(&repo, None, None, &HistoryFilter::default())
}
pub fn history_page(host: &HostContext, root: &Path, before: Option<&str>) -> Result<HistoryPage> {
    history_page_filtered(host, root, before, &HistoryFilter::default())
}
pub fn history_page_filtered(
    host: &HostContext,
    root: &Path,
    before: Option<&str>,
    filter: &HistoryFilter,
) -> Result<HistoryPage> {
    let repo = repository_id(host, root)?;
    let Some(store) = Store::open(host, false)? else {
        return Ok(HistoryPage {
            rows: vec![],
            next: None,
        });
    };
    let mut rows = store.list(&repo, before, Some(PAGE_LIMIT + 1), filter)?;
    let next = if rows.len() > PAGE_LIMIT {
        rows.truncate(PAGE_LIMIT);
        rows.last().map(|a| a.id.clone())
    } else {
        None
    };
    Ok(HistoryPage { rows, next })
}
pub fn history_attempt(host: &HostContext, root: &Path, id: &str) -> Result<Option<Attempt>> {
    if !journal::valid_id(id) {
        return Err(invalid("Invalid script attempt ID."));
    }
    let repo = repository_id(host, root)?;
    let Some(store) = Store::open(host, false)? else {
        return Ok(None);
    };
    let result = store.one("WHERE repository_id=?1 AND id=?2", params![repo, id])?;
    if let Some(r) = &result {
        verify_saved(host, r)?;
    }
    Ok(result.map(|r| r.attempt))
}
pub fn latest_attempts(
    host: &HostContext,
    root: &Path,
    ids: impl IntoIterator<Item = String>,
) -> Result<BTreeMap<String, Attempt>> {
    let repo = repository_id(host, root)?;
    let Some(store) = Store::open(host, false)? else {
        return Ok(BTreeMap::new());
    };
    let mut result = BTreeMap::new();
    for id in ids {
        if let Some(a) = store.latest(host, &repo, &id, false, false)? {
            result.insert(id, a);
        }
    }
    Ok(result)
}
/// Last indexed attempt for each requested script, for non-authoritative
/// dashboards only. None means legacy records require indexing or a publication is
/// pending. Never imports, repairs, or scans
/// historical records when presenting Overview.
pub fn cached_latest_attempts(
    host: &HostContext,
    root: &Path,
    ids: impl IntoIterator<Item = String>,
) -> Result<Option<BTreeMap<String, Attempt>>> {
    let repo = repository_id(host, root)?;
    let Some((db, path)) = state_db::existing_read_only(host)? else {
        return Ok(state(host)?.is_none().then(BTreeMap::new));
    };
    let version = state_db::component_version(&db, &path, COMPONENT)?;
    if version == 0 {
        return Ok(state(host)?.is_none().then(BTreeMap::new));
    }
    // v2 adds only filter indexes; v1 has the same attempt columns.
    // Overview can read either layout without performing a migration.
    if !(1..=VERSION).contains(&version) {
        return Err(invalid("Unsupported script history index version."));
    }
    let store = Store { db, path };
    if store.has_pending()? {
        return Ok(None);
    }
    let mut result = BTreeMap::new();
    for id in ids {
        if let Some(a) = store.latest(host, &repo, &id, false, false)? {
            result.insert(id, a);
        }
    }
    Ok(Some(result))
}

pub fn rebuild_history(host: &HostContext) -> Result<usize> {
    let _lock = WriterLock::acquire(host)?;
    let version = state_db::shared(host, false)?
        .map(|(db, path)| state_db::component_version(&db, &path, COMPONENT))
        .transpose()?
        .unwrap_or(0);
    let mut store =
        Store::open(host, true)?.ok_or_else(|| invalid("Script history database unavailable."))?;
    if version == 0 {
        // Opening the new component already imported every retained record.
        let count: i64 = store.sql(store.db.query_row(
            "SELECT count(*) FROM script_attempts",
            [],
            |r| r.get(0),
        ))?;
        return usize::try_from(count).map_err(|_| invalid("Invalid script history count."));
    }
    let state = state(host)?;
    let tx = state_db::sql(
        &store.path,
        store
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate),
    )?;
    let count: i64 = state_db::sql(
        &store.path,
        tx.query_row("SELECT count(*) FROM script_attempts", [], |r| r.get(0)),
    )?;
    if state.is_none() && count > 0 {
        return Err(invalid(
            "Saved script records are missing. Keep the existing index and restore the records first.",
        ));
    }
    state_db::sql(
        &store.path,
        tx.execute_batch(
            "CREATE TEMP TABLE prior_script_attempts AS SELECT id FROM script_attempts;
         DELETE FROM script_attempts;",
        ),
    )?;
    let imported = import(&tx, &store.path, state.as_ref())?;
    let missing: bool = state_db::sql(
        &store.path,
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM prior_script_attempts p WHERE NOT EXISTS
         (SELECT 1 FROM script_attempts a WHERE a.id=p.id))",
            [],
            |r| r.get(0),
        ),
    )?;
    if missing {
        return Err(invalid(
            "Some saved script records are missing. Restore them before rebuilding the index.",
        ));
    }
    state_db::sql(
        &store.path,
        tx.execute("DROP TABLE temp.prior_script_attempts", []),
    )?;
    state_db::sql(&store.path, tx.commit())?;
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Architecture, Platform};

    fn fixture() -> (tempfile::TempDir, HostContext, PrivateDir) {
        let t = tempfile::tempdir().unwrap();
        let host = HostContext::new(
            t.path().canonicalize().unwrap(),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        let dir = PrivateDir::open(&host.state_dir.join(DIRECTORY), true)
            .unwrap()
            .unwrap();
        (t, host, dir)
    }

    fn attempt(host: &HostContext, n: u64, status: Status) -> Attempt {
        Attempt {
            execution: super::super::ExecutionMode::Captured,
            schema: 1,
            id: format!("{n:064x}"),
            repository: host.home.join("repo"),
            repository_id: "a".repeat(64),
            script: "setup".into(),
            fingerprint: "b".repeat(64),
            change_fingerprint: Some(format!("{n:064x}")),
            environment_run: None,
            started_ns: Some(n),
            snapshot: None,
            snapshot_cleaned: false,
            reconciled_at: None,
            revision: vec![],
            dirty_source: false,
            interpreter: "/bin/sh".into(),
            started: n,
            ended: Some(n),
            status,
            exit_code: Some(if status == Status::Succeeded { 0 } else { 1 }),
            signal: None,
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    #[test]
    fn legacy_import_once_keyset_history_and_indexed_success_queries() {
        let (_temp, host, dir) = fixture();
        for n in 1..=105 {
            let a = attempt(
                &host,
                n,
                if n == 105 {
                    Status::Failed
                } else {
                    Status::Succeeded
                },
            );
            dir.create_backup(&format!("{}.json", a.id), encode(&a).unwrap().as_bytes())
                .unwrap();
        }
        let store = Store::open(&host, false).unwrap().unwrap();
        let repo = "a".repeat(64);
        // The first open imported the saved records. An unrelated malformed new
        // record would fail a filesystem scan, but normal queries stay indexed.
        let poison = format!("{}.json", "f".repeat(64));
        dir.create_backup(&poison, b"invalid JSON").unwrap();
        let first = store
            .list(&repo, None, Some(PAGE_LIMIT), &HistoryFilter::default())
            .unwrap();
        assert_eq!(first.len(), 100);
        assert_eq!(first[0].started_ns, Some(105));
        let rest = store
            .list(
                &repo,
                Some(&first.last().unwrap().id),
                Some(PAGE_LIMIT),
                &HistoryFilter::default(),
            )
            .unwrap();
        assert_eq!(rest.len(), 5);
        assert_eq!(rest.last().unwrap().started_ns, Some(1));
        assert_eq!(
            store
                .latest(&host, &repo, "setup", false, true)
                .unwrap()
                .unwrap()
                .status,
            Status::Failed
        );
        assert_eq!(
            store
                .latest(&host, &repo, "setup", true, true)
                .unwrap()
                .unwrap()
                .started_ns,
            Some(104)
        );
        let filter = HistoryFilter {
            script: Some("setup".into()),
            status: Some(Status::Succeeded),
            since: Some(0),
        };
        let first_filtered = store.list(&repo, None, Some(PAGE_LIMIT), &filter).unwrap();
        let rest_filtered = store
            .list(
                &repo,
                Some(&first_filtered.last().unwrap().id),
                Some(PAGE_LIMIT),
                &filter,
            )
            .unwrap();
        assert_eq!(first_filtered.len(), 100);
        assert_eq!(first_filtered[0].started_ns, Some(104));
        assert_eq!(rest_filtered.len(), 4);
        let plan = crate::search::explain(
            &store.db,
            "SELECT record FROM script_attempts WHERE repository_id=?1 AND script=?2 AND status=?3 ORDER BY started_ns DESC,id DESC LIMIT 100",
            params![repo, "setup", "succeeded"],
        );
        assert!(plan.contains("script_attempts_script_status"), "{plan}");
        let plan = crate::search::explain(
            &store.db,
            "SELECT record FROM script_attempts WHERE repository_id=?1 AND script=?2 AND status='succeeded'  ORDER BY started_ns DESC,id DESC LIMIT 1",
            params![repo, "setup"],
        );
        assert!(
            plan.contains("script_attempts_success")
                || plan.contains("script_attempts_script_status"),
            "{plan}"
        );
        let plan = crate::search::explain(
            &store.db,
            "SELECT record FROM script_attempts WHERE repository_id=?1 ORDER BY started_ns DESC,id DESC LIMIT 100",
            [&repo],
        );
        assert!(plan.contains("script_attempts_history"), "{plan}");
        drop(store);
        assert!(rebuild_history(&host).is_err());
        // A failed rebuild leaves the old index intact.
        let db = Store::open(&host, false).unwrap().unwrap();
        assert_eq!(
            db.list(&repo, None, None, &HistoryFilter::default())
                .unwrap()
                .len(),
            105
        );
        drop(db);
        std::fs::remove_file(dir.path.join(poison)).unwrap();
        assert_eq!(rebuild_history(&host).unwrap(), 105);
        // Deleting just the index database causes a one-time rebuild on next open.
        std::fs::remove_file(host.state_dir.join(state_db::NAME)).unwrap();
        let db = Store::open(&host, false).unwrap().unwrap();
        assert_eq!(
            db.list(&repo, None, None, &HistoryFilter::default())
                .unwrap()
                .len(),
            105
        );
    }

    #[test]
    fn dashboard_cache_never_imports_or_repairs_history() {
        let (_temp, host, dir) = fixture();
        let root = host.home.join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("dort.toml"), "schema=1\n").unwrap();
        let lock = WriterLock::acquire(&host).unwrap();
        let repo = crate::local::RepositoryRegistry::register(&host, &lock, &root).unwrap();
        drop(lock);
        let mut a = attempt(&host, 1, Status::Succeeded);
        a.repository_id = repo.clone();
        dir.create_backup(&format!("{}.json", a.id), encode(&a).unwrap().as_bytes())
            .unwrap();
        let ids = || ["setup".into()];
        let index = host.state_dir.join(state_db::NAME);
        let index_before = std::fs::read(&index).ok();
        assert!(
            cached_latest_attempts(&host, &root, ids())
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(&index).ok(), index_before);
        let store = Store::open(&host, false).unwrap().unwrap();
        // Poison a legacy directory entry after migration. The dashboard must
        // only use the index, never enumerate or even open saved attempts.
        dir.create_backup(&format!("{}.json", "f".repeat(64)), b"invalid")
            .unwrap();
        assert_eq!(
            cached_latest_attempts(&host, &root, ids())
                .unwrap()
                .unwrap()["setup"]
                .status,
            Status::Succeeded
        );
        a.status = Status::Failed;
        store
            .db
            .execute(
                "INSERT INTO script_attempt_pending VALUES (?1,NULL,?2)",
                params![a.id, encode(&a).unwrap()],
            )
            .unwrap();
        assert!(
            cached_latest_attempts(&host, &root, ids())
                .unwrap()
                .is_none()
        );
        assert!(store.has_pending().unwrap());
    }

    #[test]
    fn version_one_history_upgrades_indexes_without_reimporting_records() {
        let (_temp, host, dir) = fixture();
        let a = attempt(&host, 7, Status::Failed);
        dir.create_backup(&format!("{}.json", a.id), encode(&a).unwrap().as_bytes())
            .unwrap();
        let db = Store::open(&host, false).unwrap().unwrap();
        db.db
            .execute_batch(
                "DROP INDEX script_attempts_status; DROP INDEX script_attempts_script_status;",
            )
            .unwrap();
        state_db::set_component_version(&db.db, &db.path, COMPONENT, 1).unwrap();
        drop(db);
        dir.create_backup(&format!("{}.json", "f".repeat(64)), b"invalid JSON")
            .unwrap();
        let db = Store::open(&host, false).unwrap().unwrap();
        let filter = HistoryFilter {
            status: Some(Status::Failed),
            ..HistoryFilter::default()
        };
        let rows = db
            .list(&a.repository_id, None, Some(PAGE_LIMIT), &filter)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, a.id);
        assert_eq!(
            state_db::component_version(&db.db, &db.path, COMPONENT).unwrap(),
            VERSION
        );
    }

    #[test]
    fn committed_pending_intent_recovers_before_and_after_record_publish() {
        let (_temp, host, dir) = fixture();
        let mut a = attempt(&host, 1, Status::Interrupted);
        a.ended = None;
        let db = Store::open(&host, true).unwrap().unwrap();
        let record = encode(&a).unwrap();
        // Crash immediately after recording the intended new record in SQLite.
        db.db
            .execute(
                "INSERT INTO script_attempt_pending VALUES (?1,NULL,?2)",
                params![a.id, record],
            )
            .unwrap();
        drop(db);
        let db = Store::open(&host, false).unwrap().unwrap();
        assert_eq!(
            db.latest(&host, &a.repository_id, &a.script, false, true)
                .unwrap()
                .unwrap()
                .status,
            Status::Interrupted
        );
        assert!(!db.has_pending().unwrap());
        let old = sha(&record);
        a.status = Status::Succeeded;
        a.ended = Some(2);
        let completed = encode(&a).unwrap();
        drop(db);
        let db = Store::open(&host, true).unwrap().unwrap();
        db.db
            .execute(
                "INSERT INTO script_attempt_pending VALUES (?1,?2,?3)",
                params![a.id, old, completed],
            )
            .unwrap();
        // Crash after durable JSON publication but before the index commit.
        dir.replace(&format!("{}.json", a.id), &completed).unwrap();
        drop(db);
        let db = Store::open(&host, false).unwrap().unwrap();
        assert_eq!(
            db.latest(&host, &a.repository_id, &a.script, true, true)
                .unwrap()
                .unwrap()
                .status,
            Status::Succeeded
        );
        assert!(!db.has_pending().unwrap());
        // Missing durable proof must not be interpreted as verified success.
        std::fs::remove_file(dir.path.join(format!("{}.json", a.id))).unwrap();
        assert!(
            db.latest(&host, &a.repository_id, &a.script, true, true)
                .is_err()
        );
        drop(db);
        // An unrelated extra record cannot hide a missing indexed record.
        let extra = attempt(&host, 2, Status::Succeeded);
        dir.create_backup(
            &format!("{}.json", extra.id),
            encode(&extra).unwrap().as_bytes(),
        )
        .unwrap();
        assert!(rebuild_history(&host).is_err());
        let db = Store::open(&host, false).unwrap().unwrap();
        assert_eq!(
            db.list(&a.repository_id, None, None, &HistoryFilter::default())
                .unwrap()[0]
                .id,
            a.id
        );
    }
}
