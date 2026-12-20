use super::{Event, Log, PastJournal};
use crate::{Error, Result, context::HostContext, error::io_error, state::PrivateDir, state_db};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use rustix::fs::Dir;
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const NAME: &str = "history.sqlite3";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"DORT");
const VERSION: i32 = 3;
const PRUNE_BATCH_SIZE: i64 = 100;
const SCHEMA: &str = "
    CREATE TABLE events (
        id TEXT PRIMARY KEY,
        started BLOB NOT NULL CHECK(length(started) = 8),
        event TEXT NOT NULL
    ) STRICT;
    CREATE INDEX events_started_id ON events(started DESC, id DESC);
    CREATE TABLE history_meta (
        singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
        skipped INTEGER NOT NULL CHECK(skipped >= 0)
    ) STRICT;
";
const ARCHIVE_SCHEMA: &str = "
    CREATE TABLE past_journals (
        repository_id TEXT NOT NULL,
        transaction_id TEXT NOT NULL,
        entry TEXT NOT NULL,
        PRIMARY KEY(repository_id, transaction_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX past_journals_transaction ON past_journals(transaction_id);
    CREATE TABLE journal_import (complete INTEGER PRIMARY KEY CHECK(complete = 1)) STRICT;
";
const PAGE_SCHEMA: &str = "
    CREATE TABLE timeline (
        started BLOB NOT NULL CHECK(length(started) = 8),
        id TEXT NOT NULL,
        repository TEXT NOT NULL,
        PRIMARY KEY(started, id, repository)
    ) STRICT, WITHOUT ROWID;
    CREATE UNIQUE INDEX timeline_id ON timeline(repository, id);
    INSERT INTO timeline SELECT started, id, '' FROM events;
    CREATE TRIGGER timeline_insert AFTER INSERT ON events BEGIN
        INSERT INTO timeline VALUES (NEW.started, NEW.id, '');
    END;
    CREATE TRIGGER timeline_update AFTER UPDATE OF event ON events BEGIN
        DELETE FROM timeline WHERE (repository, id) IN (
            SELECT j.value ->> 'repository_id', j.value ->> 'transaction_id'
            FROM json_each(NEW.event, '$.journals') j
        );
    END;
    CREATE TRIGGER timeline_delete AFTER DELETE ON events BEGIN
        DELETE FROM timeline WHERE repository = '' AND id = OLD.id;
    END;
";
const INSERT: &str = "INSERT INTO events (id, started, event) VALUES (?1, ?2, ?3)";

pub(super) struct Store {
    db: Connection,
    path: PathBuf,
}

impl Store {
    pub(super) fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let Some(dir) = state_db::directory(host, write)? else {
            return Ok(None);
        };
        let path = dir.path.join(NAME);
        if let Some(db) = state_db::open(&dir, NAME, write)? {
            if version(&db, &path)? == VERSION {
                let store = Self { db, path };
                if write {
                    store.prune()?;
                }
                return Ok(Some(store));
            }
        } else {
            if !write && !has_legacy_entries(&dir)? {
                return Ok(None);
            }
            state_db::seed(&dir, NAME, APPLICATION_ID)?;
        }
        let mut db = require_db(&dir, true)?;
        initialize(&mut db, &dir, &path)?;
        if !write {
            drop(db);
            db = require_db(&dir, false)?;
        }
        let store = Self { db, path };
        if write {
            store.prune()?;
        }
        Ok(Some(store))
    }

    fn prune(&self) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or(0);
        let cutoff = now.saturating_sub(state_db::KEEP_DAYS * state_db::DAY_MILLIS);
        let cutoff = u64::try_from(cutoff).unwrap_or(0).to_be_bytes();
        self.sql(self.db.execute(
            "DELETE FROM events WHERE id IN (
                SELECT id FROM events INDEXED BY events_started_id
                WHERE started < ?1 ORDER BY started, id LIMIT ?2
            )",
            params![&cutoff[..], PRUNE_BATCH_SIZE],
        ))?;
        Ok(())
    }

    pub(super) fn insert(&self, event: &Event) -> Result<()> {
        self.sql(self.db.execute(
            INSERT,
            params![
                event.id,
                event.started_unix_millis.to_be_bytes(),
                encode(event)?
            ],
        ))?;
        Ok(())
    }

    pub(super) fn update(&self, event: &Event) -> Result<()> {
        self.sql(self.db.execute(
            "UPDATE events SET event = ?2 WHERE id = ?1",
            params![event.id, encode(event)?],
        ))?;
        Ok(())
    }

    pub(super) fn remove(&self, id: &str) -> Result<()> {
        self.sql(self.db.execute("DELETE FROM events WHERE id = ?1", [id]))?;
        Ok(())
    }

    fn skipped(&self) -> Result<usize> {
        let value: i64 = self.sql(self.db.query_row(
            "SELECT skipped FROM history_meta WHERE singleton = 1",
            [],
            |row| row.get(0),
        ))?;
        usize::try_from(value)
            .map_err(|_| Error::Invalid("Invalid skipped count in history database".into()))
    }

    pub(super) fn archive_ready(&self) -> Result<bool> {
        archive_ready(&self.db, &self.path)
    }

    pub(super) fn page(&self, after: Option<&super::Cursor>) -> Result<super::Page> {
        let predicate = after.map_or(
            "",
            |_| "WHERE (t.started, t.id, t.repository) < (?1, ?2, ?3)",
        );
        let mut select = self.sql(self.db.prepare(&format!(
            "SELECT t.id, t.started, e.event, t.repository, p.entry FROM timeline t
             LEFT JOIN events e ON t.repository = '' AND e.id = t.id
             LEFT JOIN past_journals p ON p.repository_id = t.repository AND p.transaction_id = t.id
             {predicate} ORDER BY t.started DESC, t.id DESC, t.repository DESC LIMIT 101",
        )))?;
        let mut rows = if let Some(after) = after {
            self.sql(select.query(params![&after.started[..], after.id, after.repository]))?
        } else {
            self.sql(select.query([]))?
        };
        let mut page = super::Page {
            log: Log {
                events: Vec::new(),
                skipped: self.skipped()?,
            },
            archive: Vec::new(),
            next: None,
        };
        let mut prior = None;
        while let Some(row) = self.sql(rows.next())? {
            if page.log.events.len() + page.archive.len() == 100 {
                page.next = prior;
                break;
            }
            let repository: String = self.sql(row.get(3))?;
            if repository.is_empty() {
                page.log.events.push(self.decode(row)?);
            } else {
                let entry: String = self.sql(row.get(4))?;
                page.archive.push(decode_past(&entry)?);
            }
            prior = Some(super::Cursor {
                id: self.sql(row.get(0))?,
                started: self.sql(row.get(1))?,
                repository,
            });
        }
        Ok(page)
    }

    pub(super) fn read(&self) -> Result<Log> {
        let skipped = self.skipped()?;
        let mut statement = self.sql(
            self.db
                .prepare("SELECT id, started, event FROM events ORDER BY started DESC, id DESC"),
        )?;
        let mut rows = self.sql(statement.query([]))?;
        let mut events = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            events.push(self.decode(row)?);
        }
        Ok(Log { events, skipped })
    }

    pub(super) fn read_event(&self, id: &str) -> Result<Option<Event>> {
        let mut statement = self.sql(
            self.db
                .prepare("SELECT id, started, event FROM events WHERE id = ?1"),
        )?;
        let mut rows = self.sql(statement.query([id]))?;
        self.sql(rows.next())?
            .map(|row| self.decode(row))
            .transpose()
    }

    pub(super) fn archive(&self, id: Option<&str>) -> Result<Option<Vec<PastJournal>>> {
        if !archive_ready(&self.db, &self.path)? {
            return Ok(None);
        }
        let args = [id.unwrap_or_default()];
        let (query, args) = match id {
            Some(_) => (
                "SELECT entry FROM past_journals WHERE transaction_id = ?1",
                &args[..],
            ),
            None => ("SELECT entry FROM past_journals", &[][..]),
        };
        let mut statement = self.sql(self.db.prepare(query))?;
        let mut rows = self.sql(statement.query(rusqlite::params_from_iter(args)))?;
        let mut archive = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            let value = self.sql(row.get_ref(0))?;
            let text = self.sql(value.as_str().map_err(Into::into))?;
            archive.push(decode_past(text)?);
        }
        Ok(Some(archive))
    }

    pub(super) fn save_archive(&mut self, entries: &[PastJournal]) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        if !archive_ready(&tx, path)? {
            {
                let mut insert = state_db::sql(
                    path,
                    tx.prepare("INSERT INTO past_journals VALUES (?1, ?2, ?3)"),
                )?;
                for entry in entries {
                    let text = serde_json::to_string(entry).map_err(|_| {
                        Error::Invalid("Could not import earlier operation history.".into())
                    })?;
                    state_db::sql(
                        path,
                        insert.execute(params![
                            entry.key.repository_id,
                            entry.key.transaction_id,
                            text
                        ]),
                    )?;
                }
            }
            index_archive(&tx, path, entries)?;
            state_db::sql(
                path,
                tx.execute("INSERT INTO journal_import VALUES (1)", []),
            )?;
        }
        state_db::sql(path, tx.commit())
    }

    fn decode(&self, row: &Row<'_>) -> Result<Event> {
        let id: String = self.sql(row.get(0))?;
        let started: [u8; 8] = self.sql(row.get(1))?;
        let json: rusqlite::types::ValueRef<'_> = self.sql(row.get_ref(2))?;
        let text = self.sql(json.as_str().map_err(Into::into))?;
        Event::decode(&id, text)
            .filter(|event| event.started_unix_millis.to_be_bytes() == started)
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "Invalid event in history database: {}",
                    self.path.display()
                ))
            })
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }
}

fn require_db(dir: &PrivateDir, write: bool) -> Result<Connection> {
    state_db::open(dir, NAME, write)?.ok_or_else(|| {
        Error::Invalid(format!(
            "History database is missing: {}",
            dir.path.join(NAME).display()
        ))
    })
}

fn archive_ready(db: &Connection, path: &Path) -> Result<bool> {
    state_db::sql(
        path,
        db.query_row("SELECT EXISTS (SELECT 1 FROM journal_import)", [], |row| {
            row.get(0)
        }),
    )
}

fn version(db: &Connection, path: &Path) -> Result<i32> {
    let application_id: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "application_id", |row| row.get(0)),
    )?;
    if application_id != APPLICATION_ID {
        return Err(Error::Invalid(format!(
            "Not a Dort history database: {}",
            path.display()
        )));
    }
    let version: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )?;
    match version {
        0..=VERSION => Ok(version),
        _ => Err(Error::Invalid(format!(
            "Unsupported history database version {version}: {}",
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
        let skipped = import_legacy(&tx, dir, path)?;
        state_db::sql(
            path,
            tx.execute("INSERT INTO history_meta VALUES (1, ?1)", [skipped]),
        )?;
    }
    if current < 2 {
        state_db::sql(path, tx.execute_batch(ARCHIVE_SCHEMA))?;
    }
    if current < VERSION {
        state_db::sql(path, tx.execute_batch(PAGE_SCHEMA))?;
        let mut statement = state_db::sql(path, tx.prepare("SELECT entry FROM past_journals"))?;
        let entries = state_db::sql(path, statement.query_map([], |row| row.get::<_, String>(0)))?;
        let archived = entries
            .map(|row| decode_past(&state_db::sql(path, row)?))
            .collect::<Result<Vec<_>>>()?;
        index_archive(&tx, path, &archived)?;
        state_db::sql(path, tx.pragma_update(None, "user_version", VERSION))?;
    }
    state_db::sql(path, tx.commit())
}

fn decode_past(text: &str) -> Result<PastJournal> {
    let invalid = || Error::Invalid("Could not read earlier operation history.".into());
    let row: PastJournal = serde_json::from_str(text).map_err(|_| invalid())?;
    if !crate::journal::valid_id(&row.key.repository_id)
        || !crate::journal::valid_id(&row.key.transaction_id)
    {
        return Err(invalid());
    }
    Ok(row)
}

fn index_archive(db: &Connection, path: &Path, entries: &[PastJournal]) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut query = state_db::sql(
        path,
        db.prepare(
            "SELECT j.value ->> 'repository_id', j.value ->> 'transaction_id'
         FROM events, json_each(events.event, '$.journals') j",
        ),
    )?;
    let rows = state_db::sql(
        path,
        query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }),
    )?;
    let claimed = state_db::sql(
        path,
        rows.collect::<rusqlite::Result<std::collections::HashSet<_>>>(),
    )?;
    let mut insert = state_db::sql(path, db.prepare("INSERT INTO timeline VALUES (?1, ?2, ?3)"))?;
    for row in entries {
        let repo = &row.key.repository_id;
        let id = &row.key.transaction_id;
        if !claimed.contains(&(repo.clone(), id.clone())) {
            state_db::sql(
                path,
                insert.execute(params![&row.started().to_be_bytes()[..], id, repo]),
            )?;
        }
    }
    Ok(())
}

fn encode(event: &Event) -> Result<String> {
    serde_json::to_string(event)
        .map_err(|_| Error::Invalid("Could not encode history event".into()))
}

fn legacy_root(dir: &PrivateDir) -> Result<Option<PrivateDir>> {
    PrivateDir::open(&dir.path.join("history-v1"), false)
}

fn legacy_entries(root: &PrivateDir) -> Result<Dir> {
    Dir::read_from(&root.file).map_err(|e| io_error("list history", &root.path, e))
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

fn import_legacy(db: &Connection, dir: &PrivateDir, path: &Path) -> Result<i64> {
    let Some(root) = legacy_root(dir)? else {
        return Ok(0);
    };
    let mut skipped = 0;
    let mut insert = state_db::sql(path, db.prepare(INSERT))?;
    for entry in legacy_entries(&root)? {
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let event = (|| {
            let id = name
                .to_str()
                .ok()
                .filter(|id| crate::journal::valid_id(id))?;
            let dir = root.child(id.as_ref()).ok()?;
            let text = dir.read_bounded("event.json", 4 * 1024 * 1024).ok()??;
            Event::decode(id, &text)
        })();
        if let Some(event) = event {
            state_db::sql(
                path,
                insert.execute(params![
                    event.id,
                    event.started_unix_millis.to_be_bytes(),
                    encode(&event)?
                ]),
            )?;
        } else {
            skipped += 1;
        }
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::{Action, Outcome, Recorder},
        platform::{Architecture, Platform},
    };

    #[test]
    fn recorder_prunes_one_oldest_batch_per_write() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        let mut store = Store::open(&host, true).unwrap().unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let days_ago = |days| now - days * state_db::DAY_MILLIS as u64;
        let ids: Vec<_> = (0..204).map(|i| format!("{i:064x}")).collect();
        let tx = store.db.transaction().unwrap();
        for (i, id) in ids.iter().enumerate().rev() {
            let started = match i {
                0..201 => days_ago(91),
                201..203 => days_ago(92),
                _ => days_ago(89),
            };
            let event = Event {
                schema: 1,
                id: id.clone(),
                started_unix_millis: started,
                action: Action::FileChange,
                operation: None,
                outcome: Outcome::Succeeded,
                repository: None,
                items: vec![],
                backups: vec![],
                journals: vec![],
            };
            tx.execute(
                INSERT,
                params![id, started.to_be_bytes(), encode(&event).unwrap()],
            )
            .unwrap();
        }
        tx.commit().unwrap();

        for (first, end) in [(98, 201), (198, 201), (201, 201)] {
            let recorder = Recorder::start(&host, Action::FileChange, None, vec![]);
            Recorder::start(&host, Action::FileChange, None, vec![]).finish(Outcome::Succeeded);
            recorder.finish(Outcome::Succeeded);

            let expected = [&ids[first..end], &ids[203..]].concat();
            for table in ["events", "timeline"] {
                let retained = store
                    .db
                    .prepare(&format!(
                        "SELECT id FROM {table} WHERE started IN (?1, ?2, ?3) ORDER BY id"
                    ))
                    .unwrap()
                    .query_map(
                        [89, 91, 92].map(|days| days_ago(days).to_be_bytes()),
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                assert_eq!(retained.len(), expected.len(), "{table}");
                assert_eq!(retained, expected, "{table}");
            }
        }
    }
}
