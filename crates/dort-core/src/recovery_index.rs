use crate::{
    Error, Result,
    context::HostContext,
    journal::{self, Diagnosis},
    observation, state_db,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const NAME: &str = "recovery-index.sqlite3";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"DORV");
const VERSION: i32 = 3;
const SCHEMA: &str = "
    DROP TABLE IF EXISTS verified_transactions;
    CREATE TABLE operations (
        repository_id TEXT NOT NULL,
        transaction_id TEXT NOT NULL,
        state INTEGER NOT NULL CHECK(state IN (0, 1, 2)),
        kind INTEGER,
        diagnosis TEXT,
        summary TEXT,
        pin_completed INTEGER NOT NULL DEFAULT 0,
        updated INTEGER NOT NULL DEFAULT 0,
        pin_commit TEXT,
        PRIMARY KEY(repository_id, transaction_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX unfinished_operations ON operations(repository_id, transaction_id) WHERE state != 0;
    CREATE INDEX operations_by_kind ON operations(repository_id, kind, transaction_id);
    CREATE INDEX operations_by_id ON operations(transaction_id);
    CREATE INDEX completed_pins ON operations(repository_id) WHERE pin_completed = 1;
    CREATE INDEX recent_operations ON operations(updated DESC, repository_id, transaction_id) WHERE state = 0;
    CREATE INDEX pinned_versions ON operations(repository_id, kind, pin_commit, state, transaction_id);
    CREATE TABLE operation_count (total INTEGER NOT NULL CHECK(total >= 0)) STRICT;
    INSERT INTO operation_count VALUES (0);
    CREATE TRIGGER count_operation_insert AFTER INSERT ON operations BEGIN
        UPDATE operation_count SET total = total + 1;
    END;
    CREATE TRIGGER count_operation_delete AFTER DELETE ON operations BEGIN
        UPDATE operation_count SET total = total - 1;
    END;
";

const PIN_SCHEMA: &str = "
    CREATE TABLE pin_owners (repository_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
    INSERT INTO pin_owners SELECT DISTINCT repository_id FROM operations WHERE pin_completed = 1;
";

struct Pending {
    repository: String,
    id: String,
    diagnosis: Option<Diagnosis>,
}

struct Store {
    db: Connection,
    path: PathBuf,
}

impl Store {
    fn open(host: &HostContext, create: bool) -> Result<Option<Self>> {
        let Some(dir) = state_db::directory(host, create)? else {
            return Ok(None);
        };
        let path = dir.path.join(NAME);
        let repositories = host.state_dir.join("repositories");
        let db = match state_db::open(&dir, NAME, true)? {
            Some(db) => db,
            None => {
                if !create
                    && observation::inspect(&repositories, false)?.kind
                        == observation::Kind::Missing
                {
                    return Ok(None);
                }
                state_db::seed(&dir, NAME, APPLICATION_ID)?;
                state_db::open(&dir, NAME, true)?.ok_or_else(invalid)?
            }
        };
        let mut store = Self { db, path };
        let application_id: i32 = store.sql(store.db.pragma_query_value(
            None,
            "application_id",
            |row| row.get(0),
        ))?;
        if application_id != APPLICATION_ID {
            return Err(invalid());
        }
        if version(&store.db, &store.path)? != VERSION {
            let path = &store.path;
            let tx = state_db::sql(
                path,
                store
                    .db
                    .transaction_with_behavior(TransactionBehavior::Immediate),
            )?;
            let previous = version(&tx, path)?;
            if previous != VERSION {
                match previous {
                    0 | 1 => {
                        state_db::sql(path, tx.execute_batch(SCHEMA))?;
                        for row in journal::diagnose(host)? {
                            if !journal::valid_id(&row.transaction_id) {
                                return Err(journal::write_blocker(host, row));
                            }
                            save(&tx, path, host, &row)?;
                        }
                    }
                    2 => (),
                    _ => return Err(invalid()),
                }
                import_pin_owners(&tx, path, host)?;
                state_db::sql(path, tx.pragma_update(None, "user_version", VERSION))?;
            }
            state_db::sql(path, tx.commit())?;
        }
        Ok(Some(store))
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }

    fn unfinished(&self, host: &HostContext) -> Result<Vec<Pending>> {
        let mut query = self.sql(self.db.prepare(
            "SELECT repository_id, transaction_id, state FROM operations WHERE state != 0 ORDER BY repository_id, transaction_id",
        ))?;
        let mut rows = self.sql(query.query([]))?;
        let mut result = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            let repo: String = self.sql(row.get(0))?;
            let id: String = self.sql(row.get(1))?;
            let state: i32 = self.sql(row.get(2))?;
            if !journal::valid_id(&repo) || !journal::valid_id(&id) {
                return Err(invalid());
            }
            let creating = state == 2;
            let diagnosis = if creating
                && observation::inspect(&journal::transactions(host, &repo)?.join(&id), false)?.kind
                    == observation::Kind::Missing
            {
                None
            } else {
                Some(journal::diagnose_transaction(host, &repo, &id)?)
            };
            result.push(Pending {
                repository: repo,
                id,
                diagnosis,
            });
        }
        Ok(result)
    }
}

fn save(db: &Connection, path: &Path, host: &HostContext, row: &Diagnosis) -> Result<()> {
    let pin_completed = row.journal_schema == Some(crate::pin_journal::SCHEMA)
        && crate::pin_journal::completion_exists(host, &row.repository_id, &row.transaction_id)?;
    let updated = row
        .summary
        .as_ref()
        .and_then(|s| s.updated)
        .and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_millis()).ok())
        })
        .unwrap_or(0);
    let pin_commit =
        if row.journal_schema == Some(crate::pin_journal::SCHEMA) && !row.blocks_writes() {
            crate::pin_journal::historical_commit(host, &row.repository_id, &row.transaction_id)?
        } else {
            None
        };
    state_db::sql(
        path,
        db.execute(
            "INSERT INTO operations VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(repository_id, transaction_id) DO UPDATE SET state = excluded.state,
         kind = excluded.kind, diagnosis = excluded.diagnosis, summary = excluded.summary,
         pin_completed = excluded.pin_completed, updated = excluded.updated,
         pin_commit = excluded.pin_commit",
            params![
                row.repository_id,
                row.transaction_id,
                i64::from(row.blocks_writes()),
                row.journal_schema,
                journal::encode(row)?,
                journal::encode(&row.summary)?,
                pin_completed,
                updated,
                pin_commit.as_ref().map(crate::pins::CommitOid::as_str),
            ],
        ),
    )?;
    Ok(())
}

fn import_pin_owners(db: &Connection, path: &Path, host: &HostContext) -> Result<()> {
    state_db::sql(path, db.execute_batch(PIN_SCHEMA))?;
    let root = host.state_dir.join("repositories");
    if observation::inspect(&root, false)?.kind != observation::Kind::Missing {
        for id in observation::names(&root, usize::MAX)? {
            let id = id
                .to_str()
                .filter(|id| journal::valid_id(id))
                .ok_or_else(invalid)?;
            refresh_pin_owner(db, path, host, id)?;
        }
    }
    Ok(())
}

fn refresh_pin_owner(db: &Connection, path: &Path, host: &HostContext, id: &str) -> Result<()> {
    use crate::pins::PinClaim;
    let sql = match crate::pins::observed_claim(host, id) {
        Ok(PinClaim::Released) => "DELETE FROM pin_owners WHERE repository_id = ?1",
        Ok(PinClaim::Missing) => {
            "INSERT OR IGNORE INTO pin_owners SELECT ?1 WHERE EXISTS (
                SELECT 1 FROM operations WHERE repository_id = ?1 AND pin_completed = 1)"
        }
        Ok(PinClaim::Active) | Err(_) => "INSERT OR IGNORE INTO pin_owners VALUES (?1)",
    };
    state_db::sql(path, db.execute(sql, [id]))?;
    Ok(())
}

pub(crate) fn pin_candidates(host: &HostContext) -> Result<Vec<String>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(Vec::new());
    };
    let mut query = store.sql(store.db.prepare(
        "SELECT repository_id FROM pin_owners UNION
         SELECT repository_id FROM operations WHERE state != 0",
    ))?;
    let rows = store.sql(query.query_map([], |row| row.get(0)))?;
    store.sql(rows.collect())
}

pub(crate) fn reserve(host: &HostContext, repository: &str, id: &str) -> Result<()> {
    track_state(host, repository, id, 2)
}

pub(crate) fn track(host: &HostContext, repository: &str, id: &str) -> Result<()> {
    track_state(host, repository, id, 1)
}

fn track_state(host: &HostContext, repository: &str, id: &str, state: i32) -> Result<()> {
    if !journal::valid_id(repository) || !journal::valid_id(id) {
        return Err(invalid());
    }
    let store = Store::open(host, true)?.ok_or_else(invalid)?;
    store.sql(store.db.execute(
        "INSERT INTO operations (repository_id, transaction_id, state) VALUES (?1, ?2, ?3)
         ON CONFLICT(repository_id, transaction_id) DO UPDATE SET state = excluded.state",
        params![repository, id, state],
    ))?;
    Ok(())
}

pub(crate) fn settle(host: &HostContext) -> Result<()> {
    let Some(mut store) = Store::open(host, false)? else {
        return Ok(());
    };
    for Pending {
        repository,
        id,
        diagnosis,
    } in store.unfinished(host)?
    {
        match diagnosis {
            Some(row) if !row.blocks_writes() => {
                journal::sync_terminal(host, &row)?;
                let path = &store.path;
                let tx = state_db::sql(path, store.db.transaction())?;
                save(&tx, path, host, &row)?;
                if matches!(
                    row.journal_schema,
                    Some(crate::pin_journal::SCHEMA | crate::handoff_journal::SCHEMA)
                ) {
                    refresh_pin_owner(&tx, path, host, &repository)?;
                }
                state_db::sql(path, tx.commit())?;
            }
            None => {
                store.sql(store.db.execute(
                    "DELETE FROM operations WHERE repository_id = ?1 AND transaction_id = ?2 AND state = 2",
                    params![repository, id],
                ))?;
            }
            _ => (),
        }
    }
    Ok(())
}

pub(crate) fn counts(host: &HostContext) -> Result<(usize, usize)> {
    let Some(store) = Store::open(host, false)? else {
        return Ok((0, 0));
    };
    let total: i64 = store.sql(store.db.query_row(
        "SELECT total FROM operation_count",
        [],
        |row| row.get(0),
    ))?;
    let blockers = store
        .unfinished(host)?
        .into_iter()
        .filter(|row| row.diagnosis.as_ref().is_some_and(Diagnosis::blocks_writes))
        .count();
    Ok((usize::try_from(total).map_err(|_| invalid())?, blockers))
}

pub(crate) fn blockers(host: &HostContext) -> Result<Vec<Diagnosis>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(Vec::new());
    };
    Ok(store
        .unfinished(host)?
        .into_iter()
        .filter_map(|row| row.diagnosis.filter(Diagnosis::blocks_writes))
        .collect())
}

pub(crate) enum Selection<'a> {
    All,
    Recent,
    Id(&'a str),
}

pub(crate) fn diagnoses(host: &HostContext, selection: Selection<'_>) -> Result<Vec<Diagnosis>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(Vec::new());
    };
    let (selection_sql, args) = match selection {
        Selection::Id(id) => ("operations WHERE transaction_id = ?1", Some(id)),
        Selection::Recent => (
            "(SELECT * FROM operations WHERE state != 0 UNION ALL
              SELECT * FROM (SELECT * FROM operations WHERE state = 0
                ORDER BY updated DESC, repository_id, transaction_id LIMIT 25))
             ORDER BY repository_id, transaction_id",
            None,
        ),
        Selection::All => ("operations ORDER BY repository_id, transaction_id", None),
    };
    let mut statement = store.sql(store.db.prepare(&format!(
        "SELECT repository_id, transaction_id, state, diagnosis, summary FROM {selection_sql}",
    )))?;
    let mut rows = store.sql(statement.query(rusqlite::params_from_iter(args)))?;
    let mut diagnoses = Vec::new();
    while let Some(row) = store.sql(rows.next())? {
        let repo: String = store.sql(row.get(0))?;
        let id: String = store.sql(row.get(1))?;
        let state: i32 = store.sql(row.get(2))?;
        if !journal::valid_id(&repo) || !journal::valid_id(&id) {
            return Err(invalid());
        }
        if state == 0 {
            let diagnosis: String = store.sql(row.get(3))?;
            let summary: String = store.sql(row.get(4))?;
            let mut saved: Diagnosis = serde_json::from_str(&diagnosis).map_err(|_| invalid())?;
            if saved.repository_id != repo || saved.transaction_id != id || saved.blocks_writes() {
                return Err(invalid());
            }
            saved.summary = serde_json::from_str(&summary).map_err(|_| invalid())?;
            diagnoses.push(saved);
        } else if state != 2
            || observation::inspect(&journal::transactions(host, &repo)?.join(&id), false)?.kind
                != observation::Kind::Missing
        {
            diagnoses.push(journal::diagnose_transaction(host, &repo, &id)?);
        }
    }
    Ok(diagnoses)
}

pub(crate) fn operation_ids(
    host: &HostContext,
    repository: &str,
    kind: u32,
    commit: Option<&crate::pins::CommitOid>,
) -> Result<Vec<String>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(Vec::new());
    };
    let (sql, commit) = if let Some(commit) = commit {
        (
            "SELECT transaction_id FROM operations WHERE repository_id = ?1 AND kind = ?2 AND pin_commit = ?3 AND state = 0",
            Some(commit.as_str()),
        )
    } else {
        (
            "SELECT transaction_id FROM operations WHERE repository_id = ?1 AND kind = ?2 AND state = 0",
            None,
        )
    };
    let mut query = store.sql(store.db.prepare(sql))?;
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&repository, &kind];
    if let Some(commit) = &commit {
        args.push(commit);
    }
    let rows = store.sql(query.query_map(args.as_slice(), |row| row.get(0)))?;
    let mut ids: Vec<String> = store.sql(rows.collect())?;
    for Pending {
        repository: repo,
        id,
        diagnosis: row,
    } in store.unfinished(host)?
    {
        if repo == repository
            && row.is_some_and(|r| !r.blocks_writes() && r.journal_schema == Some(kind))
        {
            if let Some(commit) = commit
                && crate::pin_journal::historical_commit(host, &repo, &id)?
                    .as_ref()
                    .map(crate::pins::CommitOid::as_str)
                    != Some(commit)
            {
                continue;
            }
            ids.push(id);
        }
    }
    Ok(ids)
}

pub(crate) fn pin_record_expected(host: &HostContext, repository: &str) -> Result<bool> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(false);
    };
    if store
        .sql(
            store
                .db
                .query_row(
                    "SELECT 1 FROM pin_owners WHERE repository_id = ?1 UNION ALL
         SELECT 1 FROM operations WHERE repository_id = ?1 AND pin_completed = 1 LIMIT 1",
                    [repository],
                    |_| Ok(()),
                )
                .optional(),
        )?
        .is_some()
    {
        return Ok(true);
    }
    for Pending {
        repository: repo,
        id,
        diagnosis: row,
    } in store.unfinished(host)?
    {
        if repo == repository
            && row.is_some_and(|row| row.journal_schema == Some(crate::pin_journal::SCHEMA))
            && crate::pin_journal::completion_exists(host, &repo, &id)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn version(db: &Connection, path: &Path) -> Result<i32> {
    state_db::sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )
}

fn invalid() -> Error {
    Error::Invalid("Could not read the recovery index. Check Recovery before writing.".into())
}
