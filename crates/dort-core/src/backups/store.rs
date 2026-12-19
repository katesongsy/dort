use super::{
    Availability, Backup, Capacity, Catalog, Kind, Reference,
    retention::{
        SecretOrigin, SecretVariant, SlotKind, SlotRecord, Timestamp, VersionKey, valid_timestamp,
    },
};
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

const NAME: &str = "backup-catalog.sqlite3";
const APPLICATION_ID: i32 = 0x444f_424b;
const VERSION: i32 = 2;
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
const COLUMNS: &str = "path, id, kind, context, modified_seconds, modified_nanos, fingerprint, parents, expected, repository_id, transaction_id, availability";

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
                SchemaState::Migrate => migrate_schema(&tx, path)?,
            }
            state_db::sql(path, tx.commit())?;
        }
        Ok(Some(store))
    }

    pub(super) fn write(host: &HostContext) -> Result<Self> {
        Self::open(host, true)?.ok_or_else(|| Error::Invalid("Backup catalog is missing.".into()))
    }

    pub(super) fn summary(&self) -> Result<Option<(usize, Capacity)>> {
        self.sql(
            self.db
                .query_row(
                    "SELECT skipped, capacity FROM catalog_meta WHERE singleton = 1",
                    [],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional(),
        )?
        .map(|(skipped, capacity)| {
            let capacity = match capacity {
                0 => Capacity::Normal,
                1 => Capacity::NearLimit,
                2 => Capacity::AtLimit,
                _ => return Err(invalid(&self.path)),
            };
            Ok((
                usize::try_from(skipped).map_err(|_| invalid(&self.path))?,
                capacity,
            ))
        })
        .transpose()
    }

    pub(super) fn replace(&mut self, scan: &Catalog, slots: &[SlotRecord]) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(path, tx.execute("DELETE FROM backups", []))?;
        state_db::sql(path, tx.execute("DELETE FROM retention_slots", []))?;
        for backup in &scan.rows {
            upsert(&tx, path, backup)?;
        }
        for record in slots {
            upsert_slot(&tx, path, record)?;
        }
        state_db::sql(
            path,
            tx.execute(
                "INSERT OR REPLACE INTO catalog_meta VALUES (1, ?1, ?2)",
                params![
                    i64::try_from(scan.skipped).map_err(|_| invalid(path))?,
                    scan.capacity as i64
                ],
            ),
        )?;
        state_db::sql(path, tx.commit())
    }

    pub(super) fn publish_slot(&mut self, slot: &SlotRecord) -> Result<()> {
        upsert_slot(&self.db, &self.path, slot)
    }

    pub(super) fn slots(
        &self,
        kind: SlotKind,
        repository: Option<&str>,
    ) -> Result<Vec<SlotRecord>> {
        let mut select = self.sql(self.db.prepare(
            "SELECT slot, kind, repository_id, template_path, secret_id, secret_target,
                    secret_variant, saved_seconds, saved_nanos
             FROM retention_slots
             WHERE kind = ?1 AND (?2 IS NULL OR repository_id = ?2)
             ORDER BY kind, repository_id, template_path, secret_id, secret_target,
                      secret_variant, saved_seconds DESC, saved_nanos DESC, slot",
        ))?;
        let mut rows = self.sql(select.query(params![kind as i64, repository]))?;
        let mut slots = vec![];
        while let Some(row) = self.sql(rows.next())? {
            slots.push(self.decode_slot(row)?);
        }
        Ok(slots)
    }

    pub(super) fn retention_empty(&self) -> Result<bool> {
        let filled: i64 = self.sql(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM retention_slots)",
            [],
            |row| row.get(0),
        ))?;
        Ok(filled == 0)
    }

    pub(super) fn publish(&mut self, rows: &[Backup], superseded: Option<&Path>) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        for row in rows {
            upsert(&tx, path, row)?;
        }
        if let Some(source) = superseded {
            remove(&tx, path, source)?;
        }
        state_db::sql(path, tx.commit())
    }

    pub(super) fn retire(
        &mut self,
        slot: &Path,
        names: impl Iterator<Item = &'static str>,
    ) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        for name in names {
            remove(&tx, path, &slot.join(name))?;
        }
        state_db::sql(
            path,
            tx.execute(
                "DELETE FROM retention_slots WHERE slot = ?1",
                [slot.to_str()],
            ),
        )?;
        state_db::sql(path, tx.commit())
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
        let (skipped, capacity) = self.summary()?.ok_or_else(|| invalid(&self.path))?;
        let detached: i64 = self.sql(self.db.query_row(
            "SELECT count(*) FROM backups WHERE availability != 0",
            [],
            |row| row.get(0),
        ))?;
        let mut out = Catalog::empty();
        out.skipped =
            skipped.saturating_add(usize::try_from(detached).map_err(|_| invalid(&self.path))?);
        out.capacity = capacity;
        let mut select = self.sql(self.db.prepare(&format!(
            "SELECT {COLUMNS} FROM backups WHERE availability = 0
             ORDER BY modified_seconds DESC, modified_nanos DESC, path",
        )))?;
        let mut rows = self.sql(select.query([]))?;
        while let Some(row) = self.sql(rows.next())? {
            out.rows.push(self.decode(host, row)?.0);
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
        let kind = match self.sql(row.get::<_, i64>(2))? {
            0 => Kind::OriginalFile,
            1 => Kind::Manifest,
            2 => Kind::Template,
            3 => Kind::Generated,
            4 => Kind::EncryptedSecret,
            _ => return Err(invalid(&self.path)),
        };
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
        "INSERT OR REPLACE INTO backups (path, id, kind, context, modified_seconds, modified_nanos,
         fingerprint, parents, expected, repository_id, transaction_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![row.source().to_str(), &row.reference.id, row.kind() as i64, &row.context,
            row.fingerprint.modified.0, row.fingerprint.modified.1, fingerprint, parents,
            &row.expected, repository, transaction],
    ))?;
    Ok(())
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
    Migrate,
    Ready,
}

fn schema_state(db: &Connection, path: &Path) -> Result<SchemaState> {
    let application_id: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "application_id", |row| row.get(0)),
    )?;
    let version: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )?;
    if application_id != APPLICATION_ID {
        return Err(invalid(path));
    }
    match version {
        0 => Ok(SchemaState::Init),
        1 => Ok(SchemaState::Migrate),
        version if version == VERSION => Ok(SchemaState::Ready),
        _ => Err(invalid(path)),
    }
}

fn create_schema(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute_batch(SCHEMA))?;
    state_db::sql(path, db.execute_batch(RETENTION_SCHEMA))?;
    state_db::sql(path, db.pragma_update(None, "user_version", VERSION))
}

fn migrate_schema(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute_batch(RETENTION_SCHEMA))?;
    invalidate_summary(db, path)?;
    state_db::sql(path, db.pragma_update(None, "user_version", VERSION))
}

fn invalidate_summary(db: &Connection, path: &Path) -> Result<()> {
    state_db::sql(path, db.execute("DELETE FROM catalog_meta", []))?;
    Ok(())
}

fn invalid(path: &Path) -> Error {
    Error::Invalid(format!("Invalid backup catalog: {}", path.display()))
}
