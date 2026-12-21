use super::{Event, Item, JournalRef, Log, PastJournal};
use crate::search::{self, Query};
use crate::{Error, Result, context::HostContext, error::io_error, state::PrivateDir, state_db};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rustix::fs::Dir;
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const COMPONENT: &str = "history";
const VERSION: i32 = 5;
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
const BACKUP_LOOKUP_SCHEMA: &str = "
    CREATE TABLE event_backups (
        event_id TEXT NOT NULL,
        backup_id TEXT NOT NULL,
        PRIMARY KEY(event_id, backup_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX event_backups_by_backup ON event_backups(backup_id, event_id);
    CREATE TABLE event_journals (
        event_id TEXT NOT NULL,
        repository_id TEXT NOT NULL,
        transaction_id TEXT NOT NULL,
        PRIMARY KEY(event_id, repository_id, transaction_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX event_journals_by_journal ON event_journals(repository_id, transaction_id, event_id);
    CREATE TRIGGER event_links_delete AFTER DELETE ON events BEGIN
        DELETE FROM event_backups WHERE event_id = OLD.id;
        DELETE FROM event_journals WHERE event_id = OLD.id;
    END;
";
const SEARCH_SCHEMA: &str = "
    CREATE TABLE history_documents (
        rowid INTEGER PRIMARY KEY,
        repository TEXT NOT NULL,
        id TEXT NOT NULL,
        UNIQUE(repository, id)
    ) STRICT;
    CREATE VIRTUAL TABLE history_search USING fts5(text,
        tokenize = 'trigram case_sensitive 1');
    INSERT INTO history_search(history_search, rank) VALUES ('secure-delete', 1);
    CREATE TRIGGER history_search_delete AFTER DELETE ON events BEGIN
        DELETE FROM history_search WHERE rowid = (
            SELECT rowid FROM history_documents WHERE repository = '' AND id = OLD.id
        );
        DELETE FROM history_documents WHERE repository = '' AND id = OLD.id;
    END;
";
const INSERT: &str = "INSERT INTO events (id, started, event) VALUES (?1, ?2, ?3)";

pub(super) struct Store {
    db: state_db::Database,
    path: PathBuf,
}

pub(super) fn check_database(host: &HostContext) -> Result<()> {
    let Some((db, path)) = state_db::checked_read_only(host)? else {
        return Ok(());
    };
    let current = version(&db, &path)?;
    if current == 0 {
        return Ok(());
    }
    let store = Store { db, path };
    store.read()?;
    if current >= 2 {
        store.archive(None)?;
    }
    if current == VERSION {
        store.page(None, None)?;
    }
    Ok(())
}

impl Store {
    pub(super) fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let shared = state_db::shared(host, write)?;
        let current = shared
            .as_ref()
            .map(|(db, path)| version(db, path))
            .transpose()?
            .unwrap_or(0);
        if !write && current == 0 {
            let Some(dir) = state_db::directory(host, false)? else {
                return Ok(None);
            };
            if !has_legacy_entries(&dir)? {
                return Ok(None);
            }
        }
        let (db, path) = match shared {
            Some(open) if current == VERSION => open,
            Some((mut db, path)) if write => {
                initialize(&mut db, host, &path)?;
                (db, path)
            }
            _ => {
                let (mut db, path) = require_shared(host, true)?;
                initialize(&mut db, host, &path)?;
                drop(db);
                require_shared(host, write)?
            }
        };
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
        let tx = self.sql(Transaction::new_unchecked(
            &self.db,
            TransactionBehavior::Immediate,
        ))?;
        self.sql(tx.execute(
            "DELETE FROM events WHERE id IN (
                SELECT id FROM events INDEXED BY events_started_id
                WHERE started < ?1 ORDER BY started, id LIMIT ?2
            )",
            params![&cutoff[..], PRUNE_BATCH_SIZE],
        ))?;
        self.sql(tx.commit())
    }

    pub(super) fn insert(&self, event: &Event) -> Result<()> {
        let tx = self.sql(Transaction::new_unchecked(
            &self.db,
            TransactionBehavior::Immediate,
        ))?;
        self.sql(tx.execute(
            INSERT,
            params![
                event.id,
                event.started_unix_millis.to_be_bytes(),
                encode(event)?
            ],
        ))?;
        index_event(&tx, &self.path, event)?;
        index_event_search(&tx, &self.path, event)?;
        self.sql(tx.commit())
    }

    pub(super) fn update(&self, event: &Event) -> Result<()> {
        let tx = self.sql(Transaction::new_unchecked(
            &self.db,
            TransactionBehavior::Immediate,
        ))?;
        let updated = self.sql(tx.execute(
            "UPDATE events SET event = ?2 WHERE id = ?1",
            params![event.id, encode(event)?],
        ))?;
        if updated != 0 {
            self.sql(tx.execute("DELETE FROM event_backups WHERE event_id = ?1", [&event.id]))?;
            self.sql(tx.execute(
                "DELETE FROM event_journals WHERE event_id = ?1",
                [&event.id],
            ))?;
            index_event(&tx, &self.path, event)?;
            index_event_search(&tx, &self.path, event)?;
        }
        self.sql(tx.commit())
    }

    pub(super) fn remove(&self, id: &str) -> Result<()> {
        let tx = self.sql(Transaction::new_unchecked(
            &self.db,
            TransactionBehavior::Immediate,
        ))?;
        self.sql(tx.execute("DELETE FROM events WHERE id = ?1", [id]))?;
        self.sql(tx.commit())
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

    pub(super) fn page(
        &self,
        query: Option<&Query>,
        after: Option<&super::Cursor>,
    ) -> Result<super::Page> {
        let mut select = self.sql(self.db.prepare(&page_sql(query.is_some(), after.is_some())))?;
        let mut args: Vec<&dyn rusqlite::ToSql> = Vec::new();
        let phrase = query.map(Query::phrase);
        let started = after.map(|cursor| &cursor.started[..]);
        if let Some(phrase) = &phrase {
            args.push(phrase);
        }
        if let Some(after) = after {
            args.extend([
                &started as &dyn rusqlite::ToSql,
                &after.id,
                &after.repository,
            ]);
        }
        let mut rows = self.sql(select.query(rusqlite::params_from_iter(args)))?;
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
        Ok(Log {
            skipped: self.skipped()?,
            events: self.read_events(
                "SELECT id, started, event FROM events ORDER BY started DESC, id DESC",
                [],
            )?,
        })
    }

    pub(super) fn events_by_backup(&self, id: &str) -> Result<Vec<Event>> {
        self.read_events(
            "SELECT e.id, e.started, e.event FROM event_backups b
             JOIN events e ON e.id = b.event_id WHERE b.backup_id = ?1",
            [id],
        )
    }

    pub(super) fn events_by_journal(&self, key: &JournalRef) -> Result<Vec<Event>> {
        self.read_events(
            "SELECT e.id, e.started, e.event FROM event_journals j
             JOIN events e ON e.id = j.event_id WHERE j.repository_id = ?1 AND j.transaction_id = ?2",
            params![key.repository_id, key.transaction_id],
        )
    }

    fn read_events(&self, query: &str, args: impl rusqlite::Params) -> Result<Vec<Event>> {
        let mut statement = self.sql(self.db.prepare(query))?;
        let mut rows = self.sql(statement.query(args))?;
        let mut events = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            events.push(self.decode(row)?);
        }
        Ok(events)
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

    pub(super) fn archived_journal(&self, key: &JournalRef) -> Result<Option<PastJournal>> {
        let text: Option<String> = self.sql(
            self.db
                .query_row(
                    "SELECT entry FROM past_journals WHERE repository_id = ?1 AND transaction_id = ?2",
                    params![key.repository_id, key.transaction_id],
                    |row| row.get(0),
                )
                .optional(),
        )?;
        text.as_deref().map(decode_past).transpose()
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
                    index_archive_search(&tx, path, entry)?;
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
        self.sql(decode_event(row))?.ok_or_else(|| {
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

fn require_shared(host: &HostContext, write: bool) -> Result<(state_db::Database, PathBuf)> {
    state_db::shared(host, write)?
        .ok_or_else(|| Error::Invalid("Dort's state database is missing.".into()))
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
    let version = state_db::component_version(db, path, COMPONENT)?;
    match version {
        0..=VERSION => Ok(version),
        _ => Err(Error::Invalid(format!(
            "Unsupported history database version {version}: {}",
            path.display()
        ))),
    }
}

fn initialize(db: &mut Connection, host: &HostContext, path: &Path) -> Result<()> {
    let tx = state_db::sql(
        path,
        db.transaction_with_behavior(TransactionBehavior::Immediate),
    )?;
    let current = version(&tx, path)?;
    if current == 0 {
        state_db::sql(path, tx.execute_batch(SCHEMA))?;
        let skipped = match state_db::directory(host, false)? {
            Some(dir) => import_legacy(&tx, &dir, path)?,
            None => 0,
        };
        state_db::sql(
            path,
            tx.execute("INSERT INTO history_meta VALUES (1, ?1)", [skipped]),
        )?;
    }
    if current < 2 {
        state_db::sql(path, tx.execute_batch(ARCHIVE_SCHEMA))?;
    }
    if current < 3 {
        state_db::sql(path, tx.execute_batch(PAGE_SCHEMA))?;
    }
    if current < 4 {
        state_db::sql(path, tx.execute_batch(BACKUP_LOOKUP_SCHEMA))?;
        let mut statement =
            state_db::sql(path, tx.prepare("SELECT id, started, event FROM events"))?;
        let mut rows = state_db::sql(path, statement.query([]))?;
        while let Some(row) = state_db::sql(path, rows.next())? {
            if let Some(event) = state_db::sql(path, decode_event(row))? {
                index_event(&tx, path, &event)?;
            }
        }
    }
    if current < 3 {
        let mut statement = state_db::sql(path, tx.prepare("SELECT entry FROM past_journals"))?;
        let entries = state_db::sql(path, statement.query_map([], |row| row.get::<_, String>(0)))?;
        let archived = entries
            .map(|row| decode_past(&state_db::sql(path, row)?))
            .collect::<Result<Vec<_>>>()?;
        index_archive(&tx, path, &archived)?;
    }
    if current < 5 {
        state_db::sql(path, tx.execute_batch(SEARCH_SCHEMA))?;
        backfill_search(&tx, path)?;
        state_db::set_component_version(&tx, path, COMPONENT, VERSION)?;
    }
    state_db::sql(path, tx.commit())
}

fn page_sql(searching: bool, continuing: bool) -> String {
    const JOIN_ENTRIES: &str = "LEFT JOIN events e ON page.repository = '' AND e.id = page.id
         LEFT JOIN past_journals p ON p.repository_id = page.repository AND p.transaction_id = page.id";
    const ORDER: &str = "ORDER BY page.started DESC, page.id DESC, page.repository DESC";
    let cursor = if continuing {
        "(t.started, t.id, t.repository) < (?, ?, ?)"
    } else {
        ""
    };
    if searching {
        let older = if continuing {
            format!("AND {cursor}")
        } else {
            String::new()
        };
        format!(
            "WITH matches AS MATERIALIZED (
            SELECT t.* FROM history_search
            CROSS JOIN history_documents d ON d.rowid = history_search.rowid
            CROSS JOIN timeline t ON t.repository = d.repository AND t.id = d.id
            WHERE history_search MATCH ? {older}
            ORDER BY t.started DESC, t.id DESC, t.repository DESC LIMIT 101
         ) SELECT page.id, page.started, e.event, page.repository, p.entry FROM matches page
         {JOIN_ENTRIES} {ORDER}"
        )
    } else {
        let older = if continuing {
            "WHERE (page.started, page.id, page.repository) < (?, ?, ?)"
        } else {
            ""
        };
        format!(
            "SELECT page.id, page.started, e.event, page.repository, p.entry FROM timeline page
            {JOIN_ENTRIES} {older} {ORDER} LIMIT 101"
        )
    }
}

fn index_event_search(db: &Connection, path: &Path, event: &Event) -> Result<()> {
    let labels = [
        event.id.as_str(),
        event.action.label(),
        event.outcome.label(),
        event.operation.as_ref().map_or("", |op| op.label()),
    ];
    let fields = labels
        .into_iter()
        .chain(event.repository.as_deref().and_then(Path::to_str))
        .chain(
            event
                .items
                .iter()
                .filter(|item| item.valid())
                .filter_map(item_text),
        )
        .chain(
            event
                .journals
                .iter()
                .flat_map(|key| [key.repository_id.as_str(), key.transaction_id.as_str()]),
        );
    index_document(db, path, "", &event.id, search::document(fields))
}

fn index_archive_search(db: &Connection, path: &Path, entry: &PastJournal) -> Result<()> {
    let key = &entry.key;
    let items: Vec<_> = entry.summary.iter().flat_map(Item::from_summary).collect();
    let labels = [
        key.transaction_id.as_str(),
        &key.repository_id,
        entry.operation_label(),
        entry.outcome().label(),
    ];
    let fields = labels
        .into_iter()
        .chain(entry.summary.as_ref().and_then(|s| s.repository.to_str()))
        .chain(items.iter().filter_map(item_text));
    index_document(
        db,
        path,
        &key.repository_id,
        &key.transaction_id,
        search::document(fields),
    )
}

fn item_text(item: &Item) -> Option<&str> {
    match item {
        Item::Path(path) => path.to_str(),
        Item::Id(id) => Some(id),
    }
}

fn index_document(
    db: &Connection,
    path: &Path,
    repository: &str,
    id: &str,
    text: String,
) -> Result<()> {
    let rowid: i64 = state_db::sql(
        path,
        db.query_row(
            "INSERT INTO history_documents (repository, id) VALUES (?1, ?2)
         ON CONFLICT(repository, id) DO UPDATE SET id = excluded.id RETURNING rowid",
            params![repository, id],
            |row| row.get(0),
        ),
    )?;
    state_db::sql(
        path,
        db.execute(
            "INSERT OR REPLACE INTO history_search(rowid, text) VALUES (?1, ?2)",
            params![rowid, text],
        ),
    )?;
    Ok(())
}

fn backfill_search(db: &Connection, path: &Path) -> Result<()> {
    let mut events = state_db::sql(path, db.prepare("SELECT id, started, event FROM events"))?;
    let mut rows = state_db::sql(path, events.query([]))?;
    while let Some(row) = state_db::sql(path, rows.next())? {
        if let Some(event) = state_db::sql(path, decode_event(row))? {
            index_event_search(db, path, &event)?;
        }
    }
    let mut archive = state_db::sql(path, db.prepare("SELECT entry FROM past_journals"))?;
    let mut rows = state_db::sql(path, archive.query([]))?;
    while let Some(row) = state_db::sql(path, rows.next())? {
        let text: String = state_db::sql(path, row.get(0))?;
        index_archive_search(db, path, &decode_past(&text)?)?;
    }
    Ok(())
}

fn decode_event(row: &Row<'_>) -> rusqlite::Result<Option<Event>> {
    let (Ok(id), Ok(text)) = (row.get_ref(0)?.as_str(), row.get_ref(2)?.as_str()) else {
        return Ok(None);
    };
    let started: [u8; 8] = row.get(1)?;
    Ok(Event::decode(id, text).filter(|event| event.started_unix_millis.to_be_bytes() == started))
}

fn index_event(db: &Connection, path: &Path, event: &Event) -> Result<()> {
    if !event.backups.is_empty() {
        let mut insert = state_db::sql(
            path,
            db.prepare("INSERT OR IGNORE INTO event_backups VALUES (?1, ?2)"),
        )?;
        for backup in &event.backups {
            state_db::sql(path, insert.execute(params![event.id, backup.id]))?;
        }
    }
    if !event.journals.is_empty() {
        let mut insert = state_db::sql(
            path,
            db.prepare("INSERT OR IGNORE INTO event_journals VALUES (?1, ?2, ?3)"),
        )?;
        for key in &event.journals {
            state_db::sql(
                path,
                insert.execute(params![event.id, key.repository_id, key.transaction_id]),
            )?;
        }
    }
    Ok(())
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
    let mut insert = state_db::sql(
        path,
        db.prepare(
            "INSERT INTO timeline SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
                SELECT 1 FROM event_journals WHERE repository_id = ?3 AND transaction_id = ?2
            )",
        ),
    )?;
    for row in entries {
        state_db::sql(
            path,
            insert.execute(params![
                &row.started().to_be_bytes()[..],
                row.key.transaction_id,
                row.key.repository_id,
            ]),
        )?;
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
    #[test]
    fn history_search_plan_uses_match_and_key_lookups() {
        use super::*;
        let db = Connection::open_in_memory().unwrap();
        for schema in [SCHEMA, ARCHIVE_SCHEMA, PAGE_SCHEMA, SEARCH_SCHEMA] {
            db.execute_batch(schema).unwrap();
        }
        let first = search::explain(&db, &page_sql(true, false), ["\"abc\""]);
        let older = search::explain(
            &db,
            &page_sql(true, true),
            params!["\"abc\"", &[0u8; 8][..], "id", ""],
        );
        for plan in [first, older] {
            assert!(plan.contains("history_search VIRTUAL TABLE INDEX") && plan.contains(":M"));
            assert!(
                plan.contains("SEARCH t USING COVERING INDEX timeline_id"),
                "{plan}"
            );
            assert!(!plan.contains("SCAN t"), "{plan}");
        }
    }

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
        let reference = crate::backups::Reference {
            kind: crate::backups::Kind::OriginalFile,
            path: host.state_dir.join("old-copy"),
            id: "e".repeat(64),
        };
        let key = JournalRef {
            repository_id: "a".repeat(64),
            transaction_id: "b".repeat(64),
        };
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
                backups: vec![reference.clone()],
                journals: vec![key.clone()],
            };
            tx.execute(
                INSERT,
                params![id, started.to_be_bytes(), encode(&event).unwrap()],
            )
            .unwrap();
            index_event(&tx, &store.path, &event).unwrap();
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
            for matches in [
                store.events_by_backup(&reference.id).unwrap(),
                store.events_by_journal(&key).unwrap(),
            ] {
                let mut retained: Vec<_> = matches.into_iter().map(|event| event.id).collect();
                retained.sort_unstable();
                assert_eq!(retained, expected);
            }
            for table in ["event_backups", "event_journals"] {
                let count: i64 = store
                    .db
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(usize::try_from(count).unwrap(), expected.len(), "{table}");
            }
        }
    }
}
