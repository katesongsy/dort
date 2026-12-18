use super::{Availability, Backup, Capacity, Catalog, Kind, Reference};
use crate::{
    Error, Result,
    context::HostContext,
    history::JournalRef,
    journal,
    observation::{Fingerprint, Parent},
    state_db,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const NAME: &str = "backup-catalog.sqlite3";
const APPLICATION_ID: i32 = 0x444f_424b;
const VERSION: i32 = 1;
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
        if !ready(&store.db, &store.path)? {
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
            if !ready(&tx, path)? {
                state_db::sql(path, tx.execute_batch(SCHEMA))?;
                state_db::sql(path, tx.pragma_update(None, "user_version", VERSION))?;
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

    pub(super) fn replace(&mut self, scan: &Catalog) -> Result<()> {
        let path = &self.path;
        let tx = state_db::sql(
            path,
            self.db
                .transaction_with_behavior(TransactionBehavior::Immediate),
        )?;
        state_db::sql(path, tx.execute("DELETE FROM backups", []))?;
        for backup in &scan.rows {
            upsert(&tx, path, backup)?;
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

fn ready(db: &Connection, path: &Path) -> Result<bool> {
    let application_id: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "application_id", |row| row.get(0)),
    )?;
    let version: i32 = state_db::sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )?;
    match (application_id, version) {
        (APPLICATION_ID, 0) => Ok(false),
        (APPLICATION_ID, VERSION) => Ok(true),
        _ => Err(invalid(path)),
    }
}

fn invalid(path: &Path) -> Error {
    Error::Invalid(format!("Invalid backup catalog: {}", path.display()))
}
