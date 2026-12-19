use crate::{context::HostContext, journal, observation::Fingerprint, state::PrivateDir, state_db};
use rusqlite::{Connection, TransactionBehavior, params};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use serde::{Serialize, de::DeserializeOwned};

const NAME: &str = "pin-index.sqlite3";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"DOPI");
const VERSION: i32 = 1;
const SCHEMA: &str = "
    CREATE TABLE records (
        repository TEXT NOT NULL,
        kind INTEGER NOT NULL,
        transaction_id TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        payload TEXT NOT NULL,
        checksum TEXT NOT NULL,
        PRIMARY KEY(repository, kind, transaction_id)
    ) STRICT, WITHOUT ROWID;
";

#[derive(Clone, Copy)]
pub(crate) enum Record<'a> {
    Active(&'a str),
    Pin(&'a str, &'a str),
    Handoff(&'a str, &'a str),
}

impl<'a> Record<'a> {
    fn parts(self) -> (&'a str, i32, &'a str) {
        match self {
            Self::Active(repo) => (repo, 0, ""),
            Self::Pin(repo, tx) => (repo, 1, tx),
            Self::Handoff(repo, tx) => (repo, 2, tx),
        }
    }
}

struct Row {
    repository: String,
    kind: i32,
    transaction_id: String,
    fingerprint: String,
    payload: String,
    checksum: String,
}

pub(crate) struct Index<'a> {
    host: &'a HostContext,
    db: Option<Connection>,
    pending: Vec<Row>,
}

impl<'a> Index<'a> {
    pub(crate) fn open(host: &'a HostContext) -> Self {
        Self {
            host,
            db: open(host, false),
            pending: Vec::new(),
        }
    }

    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        record: Record<'_>,
        fingerprint: &[Option<Fingerprint>],
    ) -> Option<T> {
        let db = self.db.as_ref()?;
        let mut query = db
            .prepare(
                "SELECT payload, checksum FROM records
             WHERE repository = ?1 AND kind = ?2 AND transaction_id = ?3 AND fingerprint = ?4",
            )
            .ok()?;
        let (repository, kind, transaction_id) = record.parts();
        let fingerprint = self.fingerprint(fingerprint)?;
        let (payload, checksum): (String, String) = query
            .query_row(
                params![repository, kind, transaction_id, fingerprint],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()?;
        (journal::digest(payload.as_bytes()) == checksum)
            .then(|| serde_json::from_str(&payload).ok())
            .flatten()
    }

    pub(crate) fn remember<T: Serialize>(
        &mut self,
        record: Record<'_>,
        directory: &PrivateDir,
        names: &[&str],
        observed: &[Option<Fingerprint>],
        value: &T,
    ) {
        if !durable(directory, names, observed) {
            return;
        }
        let (Some(fingerprint), Ok(payload)) =
            (self.fingerprint(observed), serde_json::to_string(value))
        else {
            return;
        };
        let (repository, kind, transaction_id) = record.parts();
        self.pending.push(Row {
            repository: repository.into(),
            kind,
            transaction_id: transaction_id.into(),
            fingerprint,
            checksum: journal::digest(payload.as_bytes()),
            payload,
        });
    }

    pub(crate) fn flush(self) {
        if !self.pending.is_empty() {
            let _ = write(self.host, self.pending);
        }
    }

    fn fingerprint(&self, files: &[Option<Fingerprint>]) -> Option<String> {
        files.first()?.as_ref()?;
        serde_json::to_string(&(
            &self.host.home,
            &self.host.config_dir,
            &self.host.state_dir,
            files,
        ))
        .ok()
    }
}

fn open(host: &HostContext, write: bool) -> Option<Connection> {
    let dir = state_db::directory(host, false).ok()??;
    let mut db = match state_db::open(&dir, NAME, write).ok()? {
        Some(db) => db,
        None if write => {
            state_db::seed(&dir, NAME, APPLICATION_ID).ok()?;
            state_db::open(&dir, NAME, true).ok()??
        }
        None => return None,
    };
    let app: i32 = db
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .ok()?;
    if app != APPLICATION_ID {
        return None;
    }
    match version(&db).ok()? {
        VERSION => {}
        0 if write => {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .ok()?;
            match version(&tx).ok()? {
                VERSION => {}
                0 => {
                    tx.execute_batch(SCHEMA).ok()?;
                    tx.pragma_update(None, "user_version", VERSION).ok()?;
                }
                _ => return None,
            }
            tx.commit().ok()?;
        }
        _ => return None,
    }
    Some(db)
}

fn version(db: &Connection) -> rusqlite::Result<i32> {
    db.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn write(host: &HostContext, rows: Vec<Row>) -> Option<()> {
    let mut db = open(host, true)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .ok()?;
    {
        let mut insert = tx
            .prepare(
                "INSERT OR REPLACE INTO records
             (repository, kind, transaction_id, fingerprint, payload, checksum)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .ok()?;
        for row in rows {
            insert
                .execute(params![
                    row.repository,
                    row.kind,
                    row.transaction_id,
                    row.fingerprint,
                    row.payload,
                    row.checksum,
                ])
                .ok()?;
        }
    }
    tx.commit().ok()
}

pub(crate) fn fingerprints(
    directory: &PrivateDir,
    names: &[&str],
) -> Option<Vec<Option<Fingerprint>>> {
    names
        .iter()
        .map(
            |name| match fs::statat(&directory.file, *name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => Some(Some(Fingerprint::from_stat(&stat))),
                Err(rustix::io::Errno::NOENT) => Some(None),
                Err(_) => None,
            },
        )
        .collect()
}

fn durable(directory: &PrivateDir, names: &[&str], observed: &[Option<Fingerprint>]) -> bool {
    for (name, expected) in names.iter().zip(observed) {
        let Some(expected) = expected else { continue };
        let Ok(file) = fs::openat(
            &directory.file,
            *name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            return false;
        };
        if !fs::fstat(&file).is_ok_and(|stat| Fingerprint::from_stat(&stat) == *expected)
            || fs::fsync(&file).is_err()
        {
            return false;
        }
    }
    directory.sync().is_ok() && fingerprints(directory, names).as_deref() == Some(observed)
}
