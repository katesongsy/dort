#[cfg(test)]
use super::retention::SlotKind;
use super::{
    Availability, Backup, Catalog, Kind, Reference,
    retention::{SecretOrigin, SecretVariant, SlotRecord, Timestamp, VersionKey, valid_timestamp},
};
use crate::search::{self, Query};
use crate::{
    Error, Result,
    context::HostContext,
    history::JournalRef,
    journal,
    observation::{self, Fingerprint, Parent},
    state_db,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const COMPONENT: &str = "backups";
const VERSION: i32 = 5;
const WORK_SCHEMA: &str = "
    CREATE TABLE backup_work (
        id TEXT PRIMARY KEY, item TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX backup_work_order ON backup_work(attempts, id);
";
const SCHEMA: &str = "
    CREATE TABLE backups (
        path TEXT PRIMARY KEY,
        id TEXT NOT NULL,
        kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 4),
        context TEXT NOT NULL,
        modified_seconds INTEGER NOT NULL,
        modified_nanos INTEGER NOT NULL,
        fingerprint TEXT NOT NULL,
        parents TEXT NOT NULL,
        expected TEXT,
        repository_id TEXT,
        transaction_id TEXT,
        availability INTEGER NOT NULL DEFAULT 0 CHECK(availability BETWEEN 0 AND 2),
        CHECK((repository_id IS NULL) = (transaction_id IS NULL))
    ) STRICT;
    CREATE INDEX backups_id ON backups(id);
    CREATE INDEX backups_order ON backups(modified_seconds DESC, modified_nanos DESC, path)
        WHERE availability = 0;
    CREATE INDEX backups_journal ON backups(repository_id, transaction_id);
    CREATE INDEX backups_detached ON backups(availability) WHERE availability != 0;
    CREATE TABLE catalog_meta (
        singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
        skipped INTEGER NOT NULL CHECK(skipped >= 0),
        capacity INTEGER NOT NULL CHECK(capacity BETWEEN 0 AND 2)
    ) STRICT;
";
const RETENTION_SCHEMA: &str = "
    CREATE TABLE retention_slots (
        slot TEXT PRIMARY KEY,
        kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),
        repository_id TEXT NOT NULL,
        template_path TEXT,
        secret_id TEXT,
        secret_target TEXT,
        secret_variant INTEGER,
        saved_seconds INTEGER NOT NULL,
        saved_nanos INTEGER NOT NULL,
        CHECK(
            (kind = 0 AND template_path IS NULL AND secret_id IS NULL
                AND secret_target IS NULL AND secret_variant IS NULL)
            OR (kind = 1 AND template_path IS NOT NULL AND secret_id IS NULL
                AND secret_target IS NULL AND secret_variant IS NULL)
            OR (kind = 2 AND template_path IS NULL AND secret_id IS NOT NULL
                AND secret_target IS NOT NULL AND secret_variant IS NOT NULL
                AND secret_variant BETWEEN 0 AND 1)
        )
    ) STRICT;
    CREATE INDEX retention_slots_order ON retention_slots(
        kind, repository_id, template_path, secret_id, secret_target, secret_variant,
        saved_seconds DESC, saved_nanos DESC, slot
    );
";
const PAGE_SCHEMA: &str = "
    DROP INDEX backups_order;
    CREATE INDEX backups_order ON backups(modified_seconds DESC, modified_nanos DESC, path DESC) WHERE availability = 0;
    CREATE INDEX retention_by_age ON retention_slots(saved_seconds, saved_nanos, slot);
    CREATE TABLE backup_counts (detached INTEGER NOT NULL CHECK(detached >= 0)) STRICT;
    INSERT INTO backup_counts SELECT count(*) FROM backups WHERE availability != 0;
    CREATE TRIGGER count_backup_insert AFTER INSERT ON backups WHEN NEW.availability != 0 BEGIN
        UPDATE backup_counts SET detached = detached + 1;
    END;
    CREATE TRIGGER count_backup_update AFTER UPDATE ON backups WHEN OLD.availability != NEW.availability BEGIN
        UPDATE backup_counts SET detached = detached + (NEW.availability != 0) - (OLD.availability != 0);
    END;
    CREATE TRIGGER count_backup_delete AFTER DELETE ON backups WHEN OLD.availability != 0 BEGIN
        UPDATE backup_counts SET detached = detached - 1;
    END;
";
const SEARCH_SCHEMA: &str = "
    CREATE TABLE backup_documents (
        rowid INTEGER PRIMARY KEY,
        source TEXT NOT NULL UNIQUE
    ) STRICT;
    CREATE VIRTUAL TABLE backup_search USING fts5(text,
        tokenize = 'trigram case_sensitive 1');
    INSERT INTO backup_search(backup_search, rank) VALUES ('secure-delete', 1);
    CREATE TRIGGER backup_search_delete AFTER DELETE ON backups BEGIN
        DELETE FROM backup_search WHERE rowid = (
            SELECT rowid FROM backup_documents WHERE source = OLD.path
        );
        DELETE FROM backup_documents WHERE source = OLD.path;
    END;
";
const COLUMNS: &str = "path, id, kind, context, modified_seconds, modified_nanos, fingerprint, parents, expected, repository_id, transaction_id, availability";

pub(super) struct Store {
    db: state_db::Database,
    path: PathBuf,
}

impl Store {
    pub(super) fn open(host: &HostContext, write: bool) -> Result<Option<Self>> {
        let Some((db, path)) = state_db::shared(host, write)? else {
            return Ok(None);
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
                SchemaState::Migrate(version) => migrate_schema(&tx, path, version)?,
            }
            state_db::sql(path, tx.commit())?;
        }
        Ok(Some(store))
    }

    pub(super) fn write(host: &HostContext) -> Result<Self> {
        Self::open(host, true)?.ok_or_else(|| Error::Invalid("Backup catalog is missing.".into()))
    }

    pub(super) fn summary(&self) -> Result<Option<usize>> {
        self.sql(
            self.db
                .query_row(
                    "SELECT skipped FROM catalog_meta WHERE singleton = 1",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .optional(),
        )?
        .map(|skipped| usize::try_from(skipped).map_err(|_| invalid(&self.path)))
        .transpose()
    }

    pub(super) fn replace(
        &mut self,
        scan: &Catalog,
        slots: &[SlotRecord],
        repair: bool,
    ) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(path, tx.execute("DELETE FROM backups", []))?;
        state_db::sql(path, tx.execute("DELETE FROM retention_slots", []))?;
        if repair {
            state_db::sql(path, tx.execute("DELETE FROM backup_work", []))?;
        }
        for backup in &scan.rows {
            upsert(&tx, path, backup)?;
        }
        for record in slots {
            upsert_slot(&tx, path, record)?;
        }
        state_db::sql(
            path,
            tx.execute(
                "INSERT OR REPLACE INTO catalog_meta VALUES (1, ?1, 0)",
                [i64::try_from(scan.skipped).map_err(|_| invalid(path))?],
            ),
        )?;
        state_db::sql(path, tx.commit())
    }

    pub(super) fn reserve(&self, id: &str, item: &str) -> Result<()> {
        self.sql(self.db.execute(
            "INSERT OR REPLACE INTO backup_work (id, item) VALUES (?1, ?2)",
            params![id, item],
        ))?;
        Ok(())
    }

    pub(super) fn has_work(&self) -> Result<bool> {
        self.sql(
            self.db
                .query_row("SELECT EXISTS(SELECT 1 FROM backup_work)", [], |row| {
                    row.get(0)
                }),
        )
    }

    pub(super) fn work(&self, limit: u32) -> Result<Vec<(String, String)>> {
        let mut query = self.sql(
            self.db
                .prepare("SELECT id, item FROM backup_work ORDER BY attempts, id LIMIT ?1"),
        )?;
        let rows = self.sql(query.query_map([limit], |row| Ok((row.get(0)?, row.get(1)?))))?;
        self.sql(rows.collect())
    }

    pub(super) fn defer_work(&self, id: &str) -> Result<()> {
        self.sql(self.db.execute(
            "UPDATE backup_work SET attempts = attempts + 1 WHERE id = ?1",
            [id],
        ))?;
        Ok(())
    }

    pub(super) fn retire_journal(
        &mut self,
        key: &str,
        repository: &str,
        operation: &str,
    ) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(
            path,
            tx.execute(
                "DELETE FROM backups WHERE repository_id = ?1 AND transaction_id = ?2",
                params![repository, operation],
            ),
        )?;
        state_db::sql(
            path,
            tx.execute("DELETE FROM backup_work WHERE id = ?1", [key]),
        )?;
        state_db::sql(path, tx.commit())
    }
    pub(super) fn finish_work(
        &mut self,
        id: &str,
        rows: &[Backup],
        slot: Option<&SlotRecord>,
        replaced: Option<&Path>,
    ) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        if let Some(replaced) = replaced {
            for name in [
                "before.toml",
                "reviewed-before",
                "previous-entry",
                "removed",
                super::retention::CIPHERTEXT,
            ] {
                remove(&tx, path, &replaced.join(name))?;
            }
            state_db::sql(
                path,
                tx.execute(
                    "DELETE FROM retention_slots WHERE slot = ?1",
                    [replaced.to_str()],
                ),
            )?;
        }
        for row in rows {
            upsert(&tx, path, row)?;
        }
        if let Some(slot) = slot {
            upsert_slot(&tx, path, slot)?;
        }
        state_db::sql(
            path,
            tx.execute("DELETE FROM backup_work WHERE id = ?1", [id]),
        )?;
        state_db::sql(path, tx.commit())
    }

    #[cfg(test)]
    pub(super) fn slots(
        &self,
        kind: SlotKind,
        repository: Option<&str>,
    ) -> Result<Vec<SlotRecord>> {
        let mut statement = self.sql(self.db.prepare(
            "SELECT slot, kind, repository_id, template_path, secret_id, secret_target,
                    secret_variant, saved_seconds, saved_nanos
             FROM retention_slots WHERE kind = ?1 AND (?2 IS NULL OR repository_id = ?2)
             ORDER BY repository_id, template_path, secret_id, secret_target, secret_variant,
                      saved_seconds DESC, saved_nanos DESC, slot",
        ))?;
        let mut rows = self.sql(statement.query(params![kind as i64, repository]))?;
        let mut result = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            result.push(self.decode_slot(row)?);
        }
        Ok(result)
    }

    #[cfg(test)]
    pub(super) fn retention_empty(&self) -> Result<bool> {
        self.sql(self.db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM retention_slots)",
            [],
            |row| row.get(0),
        ))
    }

    pub(super) fn due_slots(
        &self,
        cutoff: super::retention::Timestamp,
        after: Option<&(i64, i64, PathBuf)>,
    ) -> Result<Vec<SlotRecord>> {
        let range = after.map_or(
            "",
            |_| "AND (saved_seconds, saved_nanos, slot) > (?3, ?4, ?5)",
        );
        let limit = super::retention::SWEEP_BATCH;
        let mut statement = self.sql(self.db.prepare(&format!(
            "SELECT slot, kind, repository_id, template_path, secret_id, secret_target,
                    secret_variant, saved_seconds, saved_nanos
             FROM retention_slots WHERE (saved_seconds, saved_nanos) < (?1, ?2) {range}
             ORDER BY saved_seconds, saved_nanos, slot LIMIT {limit}",
        )))?;
        let mut rows = if let Some((seconds, nanos, slot)) = after {
            self.sql(statement.query(params![cutoff.0, cutoff.1, seconds, nanos, slot.to_str()]))?
        } else {
            self.sql(statement.query(params![cutoff.0, cutoff.1]))?
        };
        let mut records = Vec::new();
        while let Some(row) = self.sql(rows.next())? {
            records.push(self.decode_slot(row)?);
        }
        Ok(records)
    }

    pub(super) fn newest_slots(
        &self,
        key: &VersionKey,
        now: super::retention::Timestamp,
    ) -> Result<Vec<PathBuf>> {
        let fields = slot_fields(key);
        let mut query = self.sql(self.db.prepare(
            "SELECT slot FROM retention_slots
             WHERE kind = ?1 AND repository_id = ?2 AND template_path IS ?3
                  AND secret_id IS ?4 AND secret_target IS ?5 AND secret_variant IS ?6
                  AND (saved_seconds, saved_nanos) <= (?7, ?8)
             ORDER BY saved_seconds DESC, saved_nanos DESC, slot LIMIT ?9",
        ))?;
        let rows = self.sql(query.query_map(
            params![
                fields.kind,
                fields.repository,
                fields.template.and_then(Path::to_str),
                fields.secret_id,
                fields.secret_target.and_then(Path::to_str),
                fields.secret_variant,
                now.0,
                now.1,
                16,
            ],
            |row| row.get::<_, String>(0).map(PathBuf::from),
        ))?;
        self.sql(rows.collect())
    }

    pub(super) fn publish_copy(&self, row: &Backup) -> Result<()> {
        upsert(&self.db, &self.path, row)
    }

    pub(super) fn mark(&self, backup: &Backup, availability: Availability) -> Result<()> {
        let parents = serde_json::to_string(&backup.parents).map_err(|_| invalid(&self.path))?;
        self.sql(self.db.execute(
            "UPDATE backups SET availability = ?1 WHERE path = ?2 AND id = ?3 AND kind = ?4 AND parents = ?5",
            params![availability as i64, backup.source().to_str(), backup.reference.id, backup.kind() as i64, parents],
        ))?;
        Ok(())
    }

    pub(super) fn catalog(&self, host: &HostContext) -> Result<Catalog> {
        self.catalog_rows(host, None, None, None)
    }

    pub(super) fn page(
        &self,
        host: &HostContext,
        query: Option<&Query>,
        after: Option<&super::Cursor>,
    ) -> Result<Catalog> {
        self.catalog_rows(host, query, after, Some(100))
    }

    fn catalog_rows(
        &self,
        host: &HostContext,
        query: Option<&Query>,
        after: Option<&super::Cursor>,
        limit: Option<usize>,
    ) -> Result<Catalog> {
        let skipped = self.summary()?.ok_or_else(|| invalid(&self.path))?;
        let detached: i64 = self.sql(self.db.query_row(
            "SELECT detached FROM backup_counts",
            [],
            |row| row.get(0),
        ))?;
        let mut out = Catalog::empty();
        out.skipped =
            skipped.saturating_add(usize::try_from(detached).map_err(|_| invalid(&self.path))?);
        let mut select = self.sql(
            self.db
                .prepare(&catalog_sql(query.is_some(), after.is_some())),
        )?;
        let requested = limit.map_or(-1_i64, |n| n as i64 + 1);
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&requested];
        let phrase = query.map(Query::phrase);
        let source = after.and_then(|cursor| cursor.path.to_str());
        if let Some(after) = after {
            args.extend([
                &after.modified.0 as &dyn rusqlite::ToSql,
                &after.modified.1,
                &source,
            ]);
        }
        if let Some(phrase) = &phrase {
            args.push(phrase);
        }
        let mut rows = self.sql(select.query(rusqlite::params_from_iter(args)))?;
        while let Some(row) = self.sql(rows.next())? {
            let backup = self.decode(host, row)?.0;
            if limit == Some(out.rows.len()) {
                out.next = out.rows.last().map(|row| super::Cursor {
                    modified: row.fingerprint.modified,
                    path: row.source().to_owned(),
                });
                break;
            }
            out.rows.push(backup);
        }
        Ok(out)
    }

    pub(super) fn lookup(
        &self,
        host: &HostContext,
        reference: &Reference,
    ) -> Result<Option<(Backup, Availability)>> {
        let mut select = self.sql(self.db.prepare(&format!(
            "SELECT {COLUMNS} FROM backups WHERE path = ?1 AND id = ?2 AND kind = ?3",
        )))?;
        let mut rows = self.sql(select.query(params![
            reference.path.to_str(),
            &reference.id,
            reference.kind as i64
        ]))?;
        self.sql(rows.next())?
            .map(|row| self.decode(host, row))
            .transpose()
    }

    pub(super) fn references(&self, key: &JournalRef) -> Result<Vec<Reference>> {
        self.references_where(
            "SELECT path, id, kind FROM backups WHERE repository_id = ?1 AND transaction_id = ?2 ORDER BY path",
            params![key.repository_id, key.transaction_id],
        )
    }

    pub(super) fn references_by_id(&self, id: &str) -> Result<Vec<Reference>> {
        self.references_where(
            "SELECT path, id, kind FROM backups WHERE id = ?1 ORDER BY path",
            [id],
        )
    }

    fn references_where(&self, query: &str, args: impl rusqlite::Params) -> Result<Vec<Reference>> {
        let mut select = self.sql(self.db.prepare(query))?;
        let mut rows = self.sql(select.query(args))?;
        let mut references = vec![];
        while let Some(row) = self.sql(rows.next())? {
            references.push(self.reference(row)?);
        }
        Ok(references)
    }

    fn reference(&self, row: &Row<'_>) -> Result<Reference> {
        let kind = kind(self.sql(row.get(2))?, &self.path)?;
        let reference = Reference {
            path: self.sql(row.get::<_, String>(0))?.into(),
            id: self.sql(row.get(1))?,
            kind,
        };
        reference
            .valid()
            .then_some(reference)
            .ok_or_else(|| invalid(&self.path))
    }

    fn decode(&self, host: &HostContext, row: &Row<'_>) -> Result<(Backup, Availability)> {
        let reference = self.reference(row)?;
        let context: String = self.sql(row.get(3))?;
        let modified = (self.sql(row.get(4))?, self.sql(row.get(5))?);
        let fingerprint: Fingerprint =
            serde_json::from_str(self.sql(self.sql(row.get_ref(6))?.as_str().map_err(Into::into))?)
                .map_err(|_| invalid(&self.path))?;
        let parents: Vec<Parent> =
            serde_json::from_str(self.sql(self.sql(row.get_ref(7))?.as_str().map_err(Into::into))?)
                .map_err(|_| invalid(&self.path))?;
        let expected: Option<String> = self.sql(row.get(8))?;
        let repository: Option<String> = self.sql(row.get(9))?;
        let transaction: Option<String> = self.sql(row.get(10))?;
        let key = match (repository, transaction) {
            (None, None) => None,
            (Some(repository_id), Some(transaction_id)) if journal::valid_id(&transaction_id) => {
                let directory = journal::transactions(host, &repository_id)?.join(&transaction_id);
                if reference.path.parent() != Some(&directory)
                    || expected.is_none()
                    || !matches!(reference.kind, Kind::OriginalFile | Kind::Manifest)
                {
                    return Err(invalid(&self.path));
                }
                Some(JournalRef {
                    repository_id,
                    transaction_id,
                })
            }
            _ => return Err(invalid(&self.path)),
        };
        if fingerprint.modified != modified
            || Reference::new(reference.kind, &reference.path, &fingerprint) != reference
            || expected
                .as_deref()
                .is_some_and(|hash| !journal::valid_id(hash))
            || (key.is_none() && !super::direct_location(host, &reference, &context))
        {
            return Err(invalid(&self.path));
        }
        let availability = match self.sql(row.get::<_, i64>(11))? {
            0 => Availability::Available,
            1 => Availability::Missing,
            2 => Availability::Unreadable,
            _ => return Err(invalid(&self.path)),
        };
        Ok((
            Backup {
                reference,
                host_state: host.state_dir.clone(),
                context,
                fingerprint,
                parents,
                expected,
                journal: key,
                original: None,
            },
            availability,
        ))
    }

    fn decode_slot(&self, row: &Row<'_>) -> Result<SlotRecord> {
        let invalid_row = || invalid(&self.path);
        let slot: String = self.sql(row.get(0))?;
        let kind: i64 = self.sql(row.get(1))?;
        let repository: String = self.sql(row.get(2))?;
        let template: Option<String> = self.sql(row.get(3))?;
        let secret_id: Option<String> = self.sql(row.get(4))?;
        let secret_target: Option<String> = self.sql(row.get(5))?;
        let secret_variant: Option<i64> = self.sql(row.get(6))?;
        let saved: Timestamp = (self.sql(row.get(7))?, self.sql(row.get(8))?);
        let slot_path = Path::new(&slot);
        let slot_name = slot_path.file_name();
        if !slot_path.is_absolute()
            || slot.len() > 4096
            || !journal::valid_id(&repository)
            || !valid_timestamp(saved)
        {
            return Err(invalid_row());
        }
        let valid_slot_id = || {
            slot_name
                .and_then(|name| name.to_str())
                .is_some_and(journal::valid_id)
        };
        let key = match kind {
            0 => {
                if !valid_slot_id() {
                    return Err(invalid_row());
                }
                VersionKey::Manifest(repository)
            }
            1 => {
                let path = template.ok_or_else(invalid_row)?;
                if !valid_slot_id() || !super::valid_template_origin(Path::new(&path)) {
                    return Err(invalid_row());
                }
                VersionKey::Template {
                    repository,
                    path: path.into(),
                }
            }
            2 => {
                let id = secret_id.ok_or_else(invalid_row)?;
                let target = secret_target.ok_or_else(invalid_row)?;
                let variant = match secret_variant {
                    Some(0) => SecretVariant::Repository,
                    Some(1) => SecretVariant::Home,
                    _ => return Err(invalid_row()),
                };
                if !crate::manifest::valid_secret_id(&id)
                    || observation::validate_output_path(Path::new(&target)).is_err()
                    || slot_name.and_then(super::secret_slot_id) != Some(id.as_str())
                {
                    return Err(invalid_row());
                }
                VersionKey::Secret(SecretOrigin {
                    repository,
                    id,
                    target: target.into(),
                    variant,
                })
            }
            _ => return Err(invalid_row()),
        };
        Ok(SlotRecord {
            key,
            saved,
            slot: slot.into(),
        })
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T> {
        state_db::sql(&self.path, result)
    }
}

fn catalog_sql(searching: bool, continuing: bool) -> String {
    let cursor = if continuing {
        "AND (modified_seconds, modified_nanos, path) < (?2, ?3, ?4)"
    } else {
        ""
    };
    const ORDER: &str = "ORDER BY modified_seconds DESC, modified_nanos DESC, path DESC";
    if searching {
        let phrase = if continuing { "?5" } else { "?2" };
        format!("WITH matches AS MATERIALIZED (
             SELECT path AS source FROM backup_search
             CROSS JOIN backup_documents d ON d.rowid = backup_search.rowid
             CROSS JOIN backups ON backups.path = d.source
             WHERE availability = 0 AND backup_search MATCH {phrase} {cursor} {ORDER} LIMIT ?1
         ) SELECT {COLUMNS} FROM matches CROSS JOIN backups ON backups.path = matches.source {ORDER}")
    } else {
        format!("SELECT {COLUMNS} FROM backups WHERE availability = 0 {cursor} {ORDER} LIMIT ?1")
    }
}

fn kind(value: i64, path: &Path) -> Result<Kind> {
    match value {
        0 => Ok(Kind::OriginalFile),
        1 => Ok(Kind::Manifest),
        2 => Ok(Kind::Template),
        3 => Ok(Kind::Generated),
        4 => Ok(Kind::EncryptedSecret),
        _ => Err(invalid(path)),
    }
}

fn index_document(
    db: &Connection,
    path: &Path,
    source: &str,
    kind: Kind,
    context: &str,
) -> Result<()> {
    let rowid: i64 = state_db::sql(
        path,
        db.query_row(
            "INSERT INTO backup_documents (source) VALUES (?1)
         ON CONFLICT(source) DO UPDATE SET source = excluded.source RETURNING rowid",
            [source],
            |row| row.get(0),
        ),
    )?;
    let text = search::document([kind.label(), context, source]);
    state_db::sql(
        path,
        db.execute(
            "INSERT OR REPLACE INTO backup_search(rowid, text) VALUES (?1, ?2)",
            params![rowid, text],
        ),
    )?;
    Ok(())
}

fn backfill_search(db: &Connection, path: &Path) -> Result<()> {
    let mut select = state_db::sql(path, db.prepare("SELECT path, kind, context FROM backups"))?;
    let mut rows = state_db::sql(path, select.query([]))?;
    while let Some(row) = state_db::sql(path, rows.next())? {
        let source: String = state_db::sql(path, row.get(0))?;
        let kind = kind(state_db::sql(path, row.get(1))?, path)?;
        let context: String = state_db::sql(path, row.get(2))?;
        index_document(db, path, &source, kind, &context)?;
    }
    Ok(())
}

fn remove(db: &Connection, db_path: &Path, source: &Path) -> Result<()> {
    state_db::sql(
        db_path,
        db.execute("DELETE FROM backups WHERE path = ?1", [source.to_str()]),
    )?;
    Ok(())
}

fn upsert(db: &Connection, path: &Path, row: &Backup) -> Result<()> {
    let (repository, transaction) = row.journal.as_ref().map_or((None, None), |key| {
        (Some(&key.repository_id), Some(&key.transaction_id))
    });
    let fingerprint = serde_json::to_string(&row.fingerprint).map_err(|_| invalid(path))?;
    let parents = serde_json::to_string(&row.parents).map_err(|_| invalid(path))?;
    state_db::sql(path, db.execute(
        "INSERT INTO backups (path, id, kind, context, modified_seconds, modified_nanos,
         fingerprint, parents, expected, repository_id, transaction_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(path) DO UPDATE SET id = excluded.id, kind = excluded.kind,
         context = excluded.context, modified_seconds = excluded.modified_seconds,
         modified_nanos = excluded.modified_nanos, fingerprint = excluded.fingerprint,
         parents = excluded.parents, expected = excluded.expected, repository_id = excluded.repository_id,
         transaction_id = excluded.transaction_id, availability = 0",
        params![row.source().to_str(), &row.reference.id, row.kind() as i64, &row.context,
            row.fingerprint.modified.0, row.fingerprint.modified.1, fingerprint, parents,
            &row.expected, repository, transaction],
    ))?;
    index_document(
        db,
        path,
        &row.reference.path.to_string_lossy(),
        row.kind(),
        &row.context,
    )
}

struct SlotFields<'a> {
    kind: i64,
    repository: &'a str,
    template: Option<&'a Path>,
    secret_id: Option<&'a str>,
    secret_target: Option<&'a Path>,
    secret_variant: Option<i64>,
}

fn slot_fields(key: &VersionKey) -> SlotFields<'_> {
    match key {
        VersionKey::Manifest(repository) => SlotFields {
            kind: 0,
            repository,
            template: None,
            secret_id: None,
            secret_target: None,
            secret_variant: None,
        },
        VersionKey::Template { repository, path } => SlotFields {
            kind: 1,
            repository,
            template: Some(path),
            secret_id: None,
            secret_target: None,
            secret_variant: None,
        },
        VersionKey::Secret(origin) => SlotFields {
            kind: 2,
            repository: &origin.repository,
            template: None,
            secret_id: Some(&origin.id),
            secret_target: Some(&origin.target),
            secret_variant: Some(match origin.variant {
                SecretVariant::Repository => 0,
                SecretVariant::Home => 1,
            }),
        },
    }
}

fn upsert_slot(db: &Connection, path: &Path, record: &SlotRecord) -> Result<()> {
    let fields = slot_fields(&record.key);
    let slot = record.slot.to_str().ok_or_else(|| invalid(path))?;
    let template = fields
        .template
        .map(|value| value.to_str().ok_or_else(|| invalid(path)))
        .transpose()?;
    let secret_target = fields
        .secret_target
        .map(|value| value.to_str().ok_or_else(|| invalid(path)))
        .transpose()?;
    state_db::sql(
        path,
        db.execute(
            "INSERT OR REPLACE INTO retention_slots (slot, kind, repository_id, template_path,
         secret_id, secret_target, secret_variant, saved_seconds, saved_nanos)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                slot,
                fields.kind,
                fields.repository,
                template,
                fields.secret_id,
                secret_target,
                fields.secret_variant,
                record.saved.0,
                record.saved.1,
            ],
        ),
    )?;
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SchemaState {
    Init,
    Migrate(i32),
    Ready,
}

fn schema_state(db: &Connection, path: &Path) -> Result<SchemaState> {
    let version = state_db::component_version(db, path, COMPONENT)?;
    match version {
        0 => Ok(SchemaState::Init),
        1..=4 => Ok(SchemaState::Migrate(version)),
        version if version == VERSION => Ok(SchemaState::Ready),
        _ => Err(invalid(path)),
    }
}
fn create_schema(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute_batch(SCHEMA))?;
    state_db::sql(path, db.execute_batch(RETENTION_SCHEMA))?;
    state_db::sql(path, db.execute_batch(PAGE_SCHEMA))?;
    state_db::sql(path, db.execute_batch(WORK_SCHEMA))?;
    state_db::sql(path, db.execute_batch(SEARCH_SCHEMA))?;
    state_db::set_component_version(db, path, COMPONENT, VERSION)
}
fn migrate_schema(db: &Connection, path: &Path, version: i32) -> Result<()> {
    if version == 1 {
        state_db::sql(path, db.execute_batch(RETENTION_SCHEMA))?;
        invalidate_summary(db, path)?;
    }
    if version < 3 {
        state_db::sql(path, db.execute_batch(PAGE_SCHEMA))?;
    }
    if version < 4 {
        state_db::sql(path, db.execute_batch(WORK_SCHEMA))?;
    }
    state_db::sql(path, db.execute_batch(SEARCH_SCHEMA))?;
    backfill_search(db, path)?;
    state_db::set_component_version(db, path, COMPONENT, VERSION)
}
fn invalidate_summary(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute("DELETE FROM catalog_meta", []))?;
    Ok(())
}
fn invalid(path: &Path) -> Error {
    Error::Invalid(format!("Invalid backup catalog: {}", path.display()))
}

#[cfg(test)]
#[test]
fn backup_search_plan_uses_match_and_key_lookups() {
    let db = Connection::open_in_memory().unwrap();
    for schema in [SCHEMA, RETENTION_SCHEMA, PAGE_SCHEMA, SEARCH_SCHEMA] {
        db.execute_batch(schema).unwrap();
    }
    let first = search::explain(&db, &catalog_sql(true, false), params![101, "\"abc\""]);
    let older = search::explain(
        &db,
        &catalog_sql(true, true),
        params![101, 0, 0, "/copy", "\"abc\""],
    );
    for plan in [first, older] {
        assert!(plan.contains("backup_search VIRTUAL TABLE INDEX") && plan.contains(":M"));
        assert!(
            plan.contains("SEARCH backups USING INDEX sqlite_autoindex_backups_1"),
            "{plan}"
        );
        assert!(!plan.contains("SCAN backups"), "{plan}");
    }
}
