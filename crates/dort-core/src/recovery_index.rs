use crate::{
    Error, Result,
    context::HostContext,
    journal::{self, Diagnosis},
    observation, state_db,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const COMPONENT: &str = "recovery";
const VERSION: i32 = 5;
const VERSION_PAGE_SIZE: usize = 100;
const RECENT_LIMIT: i64 = 25;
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

const PENDING_SCHEMA: &str = "
    ALTER TABLE operations ADD COLUMN needs_check INTEGER NOT NULL DEFAULT 0
        CHECK(needs_check IN (0, 1) AND (state = 1 OR needs_check = 0));
    UPDATE operations SET needs_check = 1 WHERE state != 0 AND state = 1
        AND json_extract(diagnosis, '$.problem') IS NULL;
    DROP INDEX unfinished_operations;
    CREATE INDEX pending_operations ON operations(repository_id, transaction_id) WHERE state = 1 AND needs_check = 0;
    CREATE INDEX pending_by_kind ON operations(kind, repository_id, transaction_id) WHERE state = 1 AND needs_check = 0;
    CREATE INDEX live_operations ON operations(repository_id, transaction_id) WHERE state = 2 OR needs_check = 1;
    ALTER TABLE operation_count ADD COLUMN pending INTEGER NOT NULL DEFAULT 0 CHECK(pending >= 0);
    UPDATE operation_count SET pending = (SELECT count(*) FROM operations WHERE state != 0);
    CREATE TRIGGER count_pending_insert AFTER INSERT ON operations WHEN new.state != 0 BEGIN
        UPDATE operation_count SET pending = pending + 1;
    END;
    CREATE TRIGGER count_pending_delete AFTER DELETE ON operations WHEN old.state != 0 BEGIN
        UPDATE operation_count SET pending = pending - 1;
    END;
    CREATE TRIGGER count_pending_update AFTER UPDATE OF state ON operations
        WHEN (old.state != 0) != (new.state != 0) BEGIN
        UPDATE operation_count SET pending = pending + (new.state != 0) - (old.state != 0);
    END;
";

const PIN_SCHEMA: &str = "
    CREATE TABLE pin_owners (repository_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
    INSERT INTO pin_owners SELECT DISTINCT repository_id FROM operations WHERE pin_completed = 1;
";

const PIN_VERSION_SCHEMA: &str = "
    CREATE INDEX pin_version_candidates ON operations(repository_id, pin_commit, updated DESC)
        WHERE state = 0 AND pin_commit IS NOT NULL AND json_extract(diagnosis, '$.phase') = 'completed';
    CREATE VIEW selectable_pins AS
        SELECT repository_id, pin_commit, updated FROM operations
        WHERE state = 0 AND pin_commit IS NOT NULL AND json_extract(diagnosis, '$.phase') = 'completed';
    CREATE TABLE pin_versions (
        repository_id TEXT NOT NULL,
        pin_commit TEXT NOT NULL,
        updated INTEGER NOT NULL,
        PRIMARY KEY(repository_id, pin_commit)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX pin_versions_page ON pin_versions(repository_id, updated DESC, pin_commit DESC);
    INSERT INTO pin_versions SELECT repository_id, pin_commit, max(updated)
        FROM selectable_pins GROUP BY repository_id, pin_commit;
    CREATE TRIGGER pin_version_added AFTER INSERT ON operations WHEN new.pin_commit IS NOT NULL BEGIN
        INSERT INTO pin_versions SELECT repository_id, pin_commit, updated FROM selectable_pins
            WHERE repository_id = new.repository_id AND pin_commit = new.pin_commit
            ORDER BY updated DESC LIMIT 1
            ON CONFLICT(repository_id, pin_commit) DO UPDATE SET updated = excluded.updated;
    END;
    CREATE TRIGGER pin_version_changed AFTER UPDATE ON operations
        WHEN old.pin_commit IS NOT NULL OR new.pin_commit IS NOT NULL BEGIN
        DELETE FROM pin_versions WHERE repository_id = old.repository_id
            AND pin_commit IN (old.pin_commit, new.pin_commit);
        INSERT INTO pin_versions SELECT repository_id, pin_commit, updated FROM selectable_pins
            WHERE repository_id = old.repository_id AND pin_commit = old.pin_commit
            ORDER BY updated DESC LIMIT 1;
        INSERT INTO pin_versions SELECT repository_id, pin_commit, updated FROM selectable_pins
            WHERE repository_id = new.repository_id AND pin_commit = new.pin_commit
                AND new.pin_commit IS NOT old.pin_commit
            ORDER BY updated DESC LIMIT 1;
    END;
    CREATE TRIGGER pin_version_removed AFTER DELETE ON operations WHEN old.pin_commit IS NOT NULL BEGIN
        DELETE FROM pin_versions WHERE repository_id = old.repository_id AND pin_commit = old.pin_commit;
        INSERT INTO pin_versions SELECT repository_id, pin_commit, updated FROM selectable_pins
            WHERE repository_id = old.repository_id AND pin_commit = old.pin_commit
            ORDER BY updated DESC LIMIT 1;
    END;
";

struct Live {
    repository: String,
    id: String,
    reserved: bool,
}

impl Live {
    fn diagnose(&self, host: &HostContext) -> Result<Option<Diagnosis>> {
        if observation::inspect(
            &journal::transactions(host, &self.repository)?.join(&self.id),
            false,
        )?
        .kind
            == observation::Kind::Missing
            && (self.reserved || journal::is_archived(host, &self.repository, &self.id)?)
        {
            return Ok(None);
        }
        journal::diagnose_transaction(host, &self.repository, &self.id).map(Some)
    }
}

const LIVE: &str = "(state = 2 OR needs_check = 1)";
const PENDING: &str = "state = 1 AND needs_check = 0";

struct Store {
    db: state_db::Database,
    path: PathBuf,
}

impl Store {
    fn open(host: &HostContext, create: bool) -> Result<Option<Self>> {
        let repositories = host.state_dir.join("repositories");
        let shared = match state_db::shared_access(host, true, create)? {
            Some(open) => Some(open),
            None if !create
                && observation::inspect(&repositories, false)?.kind
                    != observation::Kind::Missing =>
            {
                state_db::shared_access(host, true, true)?
            }
            None => None,
        };
        let Some((db, path)) = shared else {
            return Ok(None);
        };
        let mut store = Self { db, path };
        if version(&store.db, &store.path)? != VERSION {
            if !create
                && observation::inspect(&host.state_dir.join("repositories"), false)?.kind
                    == observation::Kind::Missing
            {
                return Ok(None);
            }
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
                    0 => {
                        state_db::sql(path, tx.execute_batch(SCHEMA))?;
                        state_db::sql(path, tx.execute_batch(PENDING_SCHEMA))?;
                        journal::visit_diagnoses(host, |row| {
                            if !journal::valid_id(&row.transaction_id) {
                                return Err(journal::write_blocker(host, row));
                            }
                            save(&tx, path, host, &row)
                        })?;
                        import_pin_owners(&tx, path, host)?;
                    }
                    1..=3 => {
                        state_db::sql(path, tx.execute_batch(PENDING_SCHEMA))?;
                        if previous < 3 {
                            import_pin_owners(&tx, path, host)?;
                        }
                    }
                    4 => (),
                    _ => return Err(invalid()),
                }
                state_db::sql(path, tx.execute_batch(PIN_VERSION_SCHEMA))?;
                state_db::set_component_version(&tx, path, COMPONENT, VERSION)?;
            }
            state_db::sql(path, tx.commit())?;
        }
        Ok(Some(store))
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }

    fn live(&self, repository: Option<&str>, limit: i64) -> Result<Vec<Live>> {
        let scope = if repository.is_some() {
            " AND repository_id = ?2"
        } else {
            ""
        };
        let mut query = self.sql(self.db.prepare(&format!(
            "SELECT repository_id, transaction_id, state = 2 FROM operations
             WHERE {LIVE}{scope} ORDER BY repository_id, transaction_id LIMIT ?1",
        )))?;
        let args: Vec<&dyn rusqlite::ToSql> = match repository.as_ref() {
            Some(repo) => vec![&limit, repo],
            None => vec![&limit],
        };
        let mut rows = self.sql(query.query(args.as_slice()))?;
        let mut result = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            let repository: String = self.sql(row.get(0))?;
            let id: String = self.sql(row.get(1))?;
            if !journal::valid_id(&repository) || !journal::valid_id(&id) {
                return Err(invalid());
            }
            result.push(Live {
                repository,
                id,
                reserved: self.sql(row.get(2))?,
            });
        }
        Ok(result)
    }

    fn cached_rows(&self, selection: &str, args: impl rusqlite::Params) -> Result<Vec<Diagnosis>> {
        let mut query = self.sql(self.db.prepare(&format!(
            "SELECT repository_id, transaction_id, state, diagnosis, summary FROM operations {selection}",
        )))?;
        let mut rows = self.sql(query.query(args))?;
        let mut result = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            let repo: String = self.sql(row.get(0))?;
            let id: String = self.sql(row.get(1))?;
            let state: u32 = self.sql(row.get(2))?;
            let diagnosis: String = self.sql(row.get(3))?;
            let summary: String = self.sql(row.get(4))?;
            let mut saved: Diagnosis = serde_json::from_str(&diagnosis).map_err(|_| invalid())?;
            if !journal::valid_id(&repo)
                || !journal::valid_id(&id)
                || saved.repository_id != repo
                || saved.transaction_id != id
                || saved.blocks_writes() != (state != 0)
            {
                return Err(invalid());
            }
            saved.summary = serde_json::from_str(&summary).map_err(|_| invalid())?;
            result.push(saved);
        }
        Ok(result)
    }

    fn blockers(
        &self,
        host: &HostContext,
        kind: Option<u32>,
        limit: i64,
    ) -> Result<Vec<Diagnosis>> {
        let order = "ORDER BY repository_id, transaction_id LIMIT ?1";
        let pending = format!("WHERE {PENDING}");
        let mut rows = match kind {
            Some(kind) => self.cached_rows(
                &format!("{pending} AND kind = ?2 {order}"),
                params![limit, kind],
            ),
            None => self.cached_rows(&format!("{pending} {order}"), [limit]),
        }?;
        if rows.len() == limit as usize {
            return Ok(rows);
        }
        for (number, live) in self.live(None, RECENT_LIMIT + 1)?.into_iter().enumerate() {
            if number == RECENT_LIMIT as usize {
                if kind.is_some() {
                    return Err(unchecked_operations());
                }
                rows.push(Diagnosis {
                    repository_id: live.repository,
                    transaction_id: live.id,
                    journal_schema: None,
                    phase: None,
                    valid_checkpoints: 0,
                    problem: Some(UNCHECKED_OPERATIONS.into()),
                    summary: None,
                    actions: Default::default(),
                });
                break;
            }
            if let Some(row) = live.diagnose(host)?
                && row.blocks_writes()
                && (kind.is_none() || kind == row.journal_schema)
            {
                rows.push(row);
                if rows.len() == limit as usize {
                    break;
                }
            }
        }
        Ok(rows)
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
            "INSERT INTO operations (repository_id, transaction_id, state, kind, diagnosis,
                                    summary, pin_completed, updated, pin_commit)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(repository_id, transaction_id) DO UPDATE SET state = excluded.state, needs_check = 0,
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
        for id in observation::all_names(&root)? {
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
    let mut query = store.sql(store.db.prepare(&format!(
        "SELECT repository_id FROM pin_owners UNION
         SELECT repository_id FROM operations WHERE {LIVE}",
    )))?;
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
        "INSERT INTO operations (repository_id, transaction_id, state, needs_check) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(repository_id, transaction_id) DO UPDATE
         SET state = excluded.state, needs_check = excluded.needs_check",
        params![repository, id, state, state == 1],
    ))?;
    Ok(())
}

pub(crate) fn settle(host: &HostContext) -> Result<()> {
    let Some(mut store) = Store::open(host, false)? else {
        return Ok(());
    };
    for live in store.live(None, RECENT_LIMIT)? {
        match live.diagnose(host)? {
            Some(row) => save_observed(&mut store, host, &row)?,
            None => {
                store.sql(store.db.execute(
                    "DELETE FROM operations WHERE repository_id = ?1 AND transaction_id = ?2 AND (state = 2 OR needs_check = 1)",
                    params![live.repository, live.id],
                ))?;
            }
        }
    }
    Ok(())
}

fn save_observed(store: &mut Store, host: &HostContext, row: &Diagnosis) -> Result<()> {
    if !row.blocks_writes() {
        journal::sync_terminal(host, row)?;
    }
    let path = &store.path;
    let tx = state_db::sql(path, store.db.transaction())?;
    save(&tx, path, host, row)?;
    if row.problem.is_some()
        || matches!(
            row.journal_schema,
            Some(crate::pin_journal::SCHEMA | crate::handoff_journal::SCHEMA)
        )
    {
        refresh_pin_owner(&tx, path, host, &row.repository_id)?;
    }
    state_db::sql(path, tx.commit())
}

pub(crate) fn counts(host: &HostContext) -> Result<(usize, usize)> {
    let Some(store) = Store::open(host, false)? else {
        return Ok((0, 0));
    };
    let (total, pending): (i64, i64) = store.sql(store.db.query_row(
        "SELECT total, pending FROM operation_count",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ))?;
    Ok((
        usize::try_from(total).map_err(|_| invalid())?,
        usize::try_from(pending).map_err(|_| invalid())?,
    ))
}

pub(crate) fn blocker(host: &HostContext, kind: Option<u32>) -> Result<Option<Diagnosis>> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(None);
    };
    let tx = store.sql(store.db.unchecked_transaction())?;
    let blocker = store.blockers(host, kind, 1)?.pop();
    store.sql(tx.commit())?;
    Ok(blocker)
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
    let tx = store.sql(store.db.unchecked_transaction())?;
    let mut rows = match selection {
        Selection::Recent => {
            let mut rows = store.blockers(host, None, RECENT_LIMIT)?;
            rows.extend(store.cached_rows(
                "WHERE state = 0 ORDER BY updated DESC, repository_id, transaction_id LIMIT ?1",
                [RECENT_LIMIT],
            )?);
            rows
        }
        Selection::All => {
            let mut rows = store.cached_rows(&format!("WHERE NOT {LIVE}"), [])?;
            for live in store.live(None, i64::MAX)? {
                rows.extend(live.diagnose(host)?);
            }
            rows
        }
        Selection::Id(id) => {
            let mut rows = store.cached_rows("WHERE transaction_id = ?1 AND state = 0", [id])?;
            let mut query = store.sql(store.db.prepare(
                "SELECT repository_id, state = 2 FROM operations WHERE transaction_id = ?1 AND state != 0",
            ))?;
            let mut pending = store.sql(query.query([id]))?;
            while let Some(row) = store.sql(pending.next())? {
                let live = Live {
                    repository: store.sql(row.get(0))?,
                    id: id.into(),
                    reserved: store.sql(row.get(1))?,
                };
                rows.extend(live.diagnose(host)?);
            }
            rows
        }
    };
    store.sql(tx.commit())?;
    rows.sort_unstable_by(|a, b| {
        (&a.repository_id, &a.transaction_id).cmp(&(&b.repository_id, &b.transaction_id))
    });
    Ok(rows)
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
    let tx = store.sql(store.db.unchecked_transaction())?;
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
    for live in bounded_repository_live(&store, repository)? {
        if live
            .diagnose(host)?
            .is_some_and(|row| !row.blocks_writes() && row.journal_schema == Some(kind))
        {
            if let Some(commit) = commit
                && crate::pin_journal::historical_commit(host, repository, &live.id)?
                    .as_ref()
                    .map(crate::pins::CommitOid::as_str)
                    != Some(commit)
            {
                continue;
            }
            ids.push(live.id);
        }
    }
    store.sql(tx.commit())?;
    Ok(ids)
}

pub(crate) fn pin_versions(
    host: &HostContext,
    repository: &str,
    active: Option<&crate::pins::CommitOid>,
    before: Option<&crate::pins::CommitOid>,
) -> Result<(Vec<crate::pins::CommitOid>, Option<crate::pins::CommitOid>)> {
    let Some(store) = Store::open(host, false)? else {
        return Ok((vec![], None));
    };
    let active = active.map_or("", crate::pins::CommitOid::as_str);
    let limit = VERSION_PAGE_SIZE as i64 + 1;
    let key = before
        .map(|commit| {
            store.sql(store.db.query_row(
                "SELECT updated FROM pin_versions WHERE repository_id = ?1 AND pin_commit = ?2",
                params![repository, commit.as_str()],
                |row| row.get::<_, i64>(0),
            ).optional())?
                .map(|updated| (updated, commit.as_str()))
                .ok_or_else(|| crate::pins::invalid("Pinned version not found. Reopen the list."))
        })
        .transpose()?;
    let range = key.map_or("", |_| "AND (updated, pin_commit) < (?4, ?5)");
    let mut statement = store.sql(store.db.prepare(&format!(
        "SELECT pin_commit FROM pin_versions WHERE repository_id = ?1 AND pin_commit != ?2 {range}
         ORDER BY updated DESC, pin_commit DESC LIMIT ?3",
    )))?;
    let mut rows = if let Some((updated, commit)) = key {
        store.sql(statement.query(params![repository, active, limit, updated, commit]))?
    } else {
        store.sql(statement.query(params![repository, active, limit]))?
    };
    let mut versions = Vec::new();
    while let Some(row) = store.sql(rows.next())? {
        let commit: String = store.sql(row.get(0))?;
        versions.push(crate::pins::CommitOid::parse(&commit)?);
    }
    let next = if versions.len() > VERSION_PAGE_SIZE {
        versions.pop();
        versions.last().cloned()
    } else {
        None
    };
    Ok((versions, next))
}

pub(crate) fn pin_record_expected(host: &HostContext, repository: &str) -> Result<bool> {
    let Some(store) = Store::open(host, false)? else {
        return Ok(false);
    };
    let _tx = store.sql(store.db.unchecked_transaction())?;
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
    for live in bounded_repository_live(&store, repository)? {
        if live
            .diagnose(host)?
            .is_some_and(|row| row.journal_schema == Some(crate::pin_journal::SCHEMA))
            && crate::pin_journal::completion_exists(host, repository, &live.id)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn bounded_repository_live(store: &Store, repository: &str) -> Result<Vec<Live>> {
    let live = store.live(Some(repository), RECENT_LIMIT + 1)?;
    if live.len() > RECENT_LIMIT as usize {
        return Err(unchecked_operations());
    }
    Ok(live)
}

pub(crate) const UNCHECKED_OPERATIONS: &str = "Dort has not checked all earlier operations.";
fn unchecked_operations() -> Error {
    Error::Invalid(format!(
        "{UNCHECKED_OPERATIONS} Open History / Interruptions before trying again."
    ))
}

fn version(db: &Connection, path: &Path) -> Result<i32> {
    state_db::component_version(db, path, COMPONENT)
}

fn invalid() -> Error {
    Error::Invalid(
        "Dort could not read its saved list of operations. Open History / Interruptions before trying again."
            .into(),
    )
}
