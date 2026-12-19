use crate::{Error, Result, context::HostContext, journal::Phase, state_db};
use rusqlite::{Connection, Row as SqlRow, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const NAME: &str = "recovery-index.sqlite3";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"DORV");
const VERSION: i32 = 1;
const SCHEMA: &str = "
    CREATE TABLE verified_transactions (
        repository_id TEXT NOT NULL,
        transaction_id TEXT NOT NULL,
        modified_seconds INTEGER NOT NULL,
        modified_nanos INTEGER NOT NULL,
        verified_at_ms INTEGER NOT NULL,
        schema INTEGER NOT NULL CHECK(schema > 0),
        phase TEXT NOT NULL CHECK(phase IN ('completed', 'rolled_back')),
        valid_checkpoints INTEGER NOT NULL CHECK(valid_checkpoints > 0),
        PRIMARY KEY(repository_id, transaction_id)
    ) STRICT, WITHOUT ROWID;
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub repository_id: String,
    pub transaction_id: String,
    pub modified: (i64, i64),
    pub verified_at_ms: i64,
    pub schema: u32,
    pub phase: Phase,
    pub valid_checkpoints: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    pub repository_id: String,
    pub transaction_id: String,
}

pub(crate) struct Store {
    db: Connection,
    path: PathBuf,
}

impl Store {
    pub(crate) fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let Some(dir) = state_db::directory(host, write)? else {
            return Ok(None);
        };
        let path = dir.path.join(NAME);
        let db = match state_db::open(&dir, NAME, write)? {
            Some(db) => db,
            None if write => {
                state_db::seed(&dir, NAME, APPLICATION_ID)?;
                state_db::open(&dir, NAME, true)?.ok_or_else(|| invalid(&path))?
            }
            None => return Ok(None),
        };
        let mut store = Self { db, path };
        if schema_state(&store.db, &store.path)? != SchemaState::Ready {
            if !write {
                return Ok(None);
            }
            let path = &store.path;
            let tx = state_db::sql(
                path,
                store
                    .db
                    .transaction_with_behavior(TransactionBehavior::Immediate),
            )?;
            match schema_state(&tx, path)? {
                SchemaState::Ready => {}
                SchemaState::Init => create_schema(&tx, path)?,
            }
            state_db::sql(path, tx.commit())?;
        }
        Ok(Some(store))
    }

    pub(crate) fn read_repository(&self, repository_id: &str) -> Result<Vec<Row>> {
        let mut statement = self.sql(self.db.prepare(
            "SELECT repository_id, transaction_id, modified_seconds, modified_nanos,
                    verified_at_ms, schema, phase, valid_checkpoints
             FROM verified_transactions
             WHERE repository_id = ?1
             ORDER BY transaction_id",
        ))?;
        let mut rows = self.sql(statement.query([repository_id]))?;
        let mut result = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            result.push(self.decode(row)?);
        }
        Ok(result)
    }

    pub(crate) fn write_changes(&mut self, upserts: &[Row], removals: &[Key]) -> Result<()> {
        if upserts.is_empty() && removals.is_empty() {
            return Ok(());
        }
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        for key in removals {
            state_db::sql(
                path,
                tx.execute(
                    "DELETE FROM verified_transactions
                     WHERE repository_id = ?1 AND transaction_id = ?2",
                    params![key.repository_id, key.transaction_id],
                ),
            )?;
        }
        for row in upserts {
            let phase = encode_phase(row.phase).ok_or_else(|| invalid(path))?;
            let schema = i64::from(row.schema);
            let valid_checkpoints =
                i64::try_from(row.valid_checkpoints).map_err(|_| invalid(path))?;
            state_db::sql(
                path,
                tx.execute(
                    "INSERT OR REPLACE INTO verified_transactions
                     (repository_id, transaction_id, modified_seconds, modified_nanos,
                      verified_at_ms, schema, phase, valid_checkpoints)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        row.repository_id,
                        row.transaction_id,
                        row.modified.0,
                        row.modified.1,
                        row.verified_at_ms,
                        schema,
                        phase,
                        valid_checkpoints,
                    ],
                ),
            )?;
        }
        state_db::sql(path, tx.commit())
    }

    fn decode(&self, row: &SqlRow<'_>) -> Result<Row> {
        let invalid_row = || invalid(&self.path);
        let repository_id: String = self.sql(row.get(0))?;
        let transaction_id: String = self.sql(row.get(1))?;
        if !crate::journal::valid_id(&repository_id) || !crate::journal::valid_id(&transaction_id) {
            return Err(invalid_row());
        }
        let modified_seconds: i64 = self.sql(row.get(2))?;
        let modified_nanos: i64 = self.sql(row.get(3))?;
        let verified_at_ms: i64 = self.sql(row.get(4))?;
        let schema: i64 = self.sql(row.get(5))?;
        let phase: String = self.sql(row.get(6))?;
        let valid_checkpoints: i64 = self.sql(row.get(7))?;
        let schema = u32::try_from(schema)
            .ok()
            .filter(|schema| *schema > 0)
            .ok_or_else(invalid_row)?;
        let phase = decode_phase(&phase).ok_or_else(invalid_row)?;
        let valid_checkpoints = usize::try_from(valid_checkpoints)
            .ok()
            .filter(|count| *count > 0)
            .ok_or_else(invalid_row)?;
        Ok(Row {
            repository_id,
            transaction_id,
            modified: (modified_seconds, modified_nanos),
            verified_at_ms,
            schema,
            phase,
            valid_checkpoints,
        })
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SchemaState {
    Init,
    Ready,
}

fn schema_state(db: &Connection, path: &Path) -> Result<SchemaState> {
    let application_id: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "application_id", |row| row.get(0)),
    )?;
    if application_id != APPLICATION_ID {
        return Err(invalid(path));
    }
    let version: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )?;
    match version {
        0 => Ok(SchemaState::Init),
        version if version == VERSION => Ok(SchemaState::Ready),
        _ => Err(invalid(path)),
    }
}

fn create_schema(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute_batch(SCHEMA))?;
    state_db::sql(path, db.pragma_update(None, "user_version", VERSION))
}

fn encode_phase(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Completed => Some("completed"),
        Phase::RolledBack => Some("rolled_back"),
        _ => None,
    }
}

fn decode_phase(phase: &str) -> Option<Phase> {
    match phase {
        "completed" => Some(Phase::Completed),
        "rolled_back" => Some(Phase::RolledBack),
        _ => None,
    }
}

fn invalid(path: &Path) -> Error {
    Error::Invalid(format!("Invalid recovery index: {}", path.display()))
}
