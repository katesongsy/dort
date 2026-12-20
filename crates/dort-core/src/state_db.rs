use crate::{
    Error, Result,
    context::HostContext,
    error::io_error,
    state::{PrivateDir, WriterLock},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, config::DbConfig};
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags, RenameFlags},
    io::Errno,
};
use std::{
    fs::{File, TryLockError},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;
pub(crate) const KEEP_DAYS: i64 = 90;
pub(crate) const NAME: &str = "state.db";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"DORS");
const VERSION: i32 = 1;

pub(crate) struct Database {
    connection: Connection,
    _access: File,
}

impl Deref for Database {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.connection
    }
}

impl DerefMut for Database {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connection
    }
}

pub(crate) fn shared(host: &HostContext, write: bool) -> Result<Option<(Database, PathBuf)>> {
    shared_access(host, write, write)
}

pub(crate) fn shared_access(
    host: &HostContext,
    write: bool,
    create: bool,
) -> Result<Option<(Database, PathBuf)>> {
    let Some(dir) = directory(host, create)? else {
        return Ok(None);
    };
    if !private_file(&dir, NAME)? {
        if !create {
            return Ok(None);
        }
        let _lock = WriterLock::for_state_migration(host, &dir)?;
        ensure_shared(&dir)?;
    }
    let access = lock_access(&dir, false)?;
    let path = dir.path.join(NAME);
    let db = open(&dir, NAME, write)?.ok_or_else(|| invalid_state(&path))?;
    validate_shared(&db, &path)?;
    Ok(Some((
        Database {
            connection: db,
            _access: access,
        },
        path,
    )))
}

fn lock_access(dir: &PrivateDir, exclusive: bool) -> Result<File> {
    let name = "state-db-access";
    let file = fs::openat(
        &dir.file,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::RUSR | Mode::WUSR,
    )
    .map(File::from)
    .map_err(|error| io_error("open database lock", dir.path.join(name), error))?;
    dir.check_file(&file, name)?;
    let result = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    match result {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(Error::Locked),
        Err(TryLockError::Error(error)) => {
            Err(io_error("lock database", dir.path.join(name), error))
        }
    }
}

pub(crate) fn component_version(db: &Connection, path: &Path, component: &str) -> Result<i32> {
    Ok(sql(
        path,
        db.query_row(
            "SELECT version FROM state_components WHERE component = ?1",
            [component],
            |row| row.get(0),
        )
        .optional(),
    )?
    .unwrap_or(0))
}

pub(crate) fn set_component_version(
    db: &Connection,
    path: &Path,
    component: &str,
    version: i32,
) -> Result<()> {
    sql(
        path,
        db.execute(
            "INSERT INTO state_components VALUES (?1, ?2)
             ON CONFLICT(component) DO UPDATE SET version = excluded.version",
            rusqlite::params![component, version],
        ),
    )?;
    Ok(())
}

fn invalid_state(path: &Path) -> Error {
    Error::Invalid(format!(
        "Could not open Dort's state database: {}",
        path.display()
    ))
}

fn validate_shared(db: &Connection, path: &Path) -> Result<()> {
    let application: i32 = sql(
        path,
        db.pragma_query_value(None, "application_id", |row| row.get(0)),
    )?;
    let version: i32 = sql(
        path,
        db.pragma_query_value(None, "user_version", |row| row.get(0)),
    )?;
    if application != APPLICATION_ID || version != VERSION {
        return Err(invalid_state(path));
    }
    Ok(())
}

pub(crate) fn ensure_shared(dir: &PrivateDir) -> Result<()> {
    if private_file(dir, NAME)? {
        return Ok(());
    }
    let stage = tempfile::Builder::new()
        .prefix(".state-create-")
        .tempdir_in(&dir.path)
        .map_err(|error| io_error("create state setup folder", &dir.path, error))?;
    let staging =
        PrivateDir::open(stage.path(), false)?.ok_or_else(|| invalid_state(stage.path()))?;
    seed(&staging, NAME, APPLICATION_ID)?;
    let path = stage.path().join(NAME);
    let mut db = open(&staging, NAME, true)?.ok_or_else(|| invalid_state(&path))?;
    let tx = sql(
        &path,
        db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate),
    )?;
    sql(
        &path,
        tx.execute_batch(
            "CREATE TABLE state_components (
                component TEXT PRIMARY KEY,
                version INTEGER NOT NULL CHECK(version > 0)
            ) STRICT, WITHOUT ROWID;",
        ),
    )?;
    sql(&path, tx.pragma_update(None, "user_version", VERSION))?;
    sql(&path, tx.commit())?;
    verify_integrity(&db, &path)?;
    drop(db);
    staging.sync()?;
    fs::renameat_with(&staging.file, NAME, &dir.file, NAME, RenameFlags::NOREPLACE)
        .map_err(|error| io_error("publish state database", dir.path.join(NAME), error))?;
    dir.sync()
}

fn verify_integrity(db: &Connection, path: &Path) -> Result<()> {
    let result: String = sql(
        path,
        db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0)),
    )?;
    if result != "ok" {
        return Err(io_error(
            "verify database",
            path,
            std::io::Error::other(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some(result),
            )),
        ));
    }
    Ok(())
}

pub(crate) fn directory(host: &HostContext, create: bool) -> Result<Option<PrivateDir>> {
    let path = &host.state_dir;
    #[cfg(target_os = "macos")]
    {
        crate::context::validate_absolute(path)?;
        for (alias, target) in [("/tmp", "private/tmp"), ("/var", "private/var")] {
            if let Ok(suffix) = path.strip_prefix(alias)
                && std::fs::read_link(alias).is_ok_and(|link| link == Path::new(target))
            {
                return private_directory(&Path::new("/").join(target).join(suffix), create);
            }
        }
    }
    private_directory(path, create)
}

fn private_directory(path: &Path, create: bool) -> Result<Option<PrivateDir>> {
    let dir = PrivateDir::open(path, create)?;
    #[cfg(target_os = "macos")]
    if let Some(dir) = &dir {
        crate::observation::acl::require_private_stage(&dir.file, &dir.path)?;
    }
    Ok(dir)
}

fn private_file(dir: &PrivateDir, name: &str) -> Result<bool> {
    // Closing a separate descriptor to this inode could release SQLite's POSIX locks.
    let stat = match fs::statat(&dir.file, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Ok(false),
        Err(e) => return Err(io_error("inspect database file", dir.path.join(name), e)),
    };
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || stat.st_nlink != 1
        || stat.st_uid != rustix::process::geteuid().as_raw()
        || Mode::from_raw_mode(stat.st_mode).bits() & 0o077 != 0
    {
        return Err(Error::Invalid(format!(
            "Database file must be a private, owned regular file without hard links: {}",
            dir.path.join(name).display()
        )));
    }
    Ok(true)
}

pub(crate) fn open(dir: &PrivateDir, name: &str, write: bool) -> Result<Option<Connection>> {
    let path = dir.path.join(name);
    let journal = private_file(dir, &format!("{name}-journal"))?;
    let exists = private_file(dir, name)?;
    if private_file(dir, &format!("{name}-wal"))? || private_file(dir, &format!("{name}-shm"))? {
        return Err(Error::Invalid(format!(
            "Unsupported database journal mode: {}",
            path.display()
        )));
    }
    if !exists {
        if journal {
            return Err(Error::Invalid(format!(
                "Database file is missing: {}",
                path.display()
            )));
        }
        return Ok(None);
    }
    // A rollback journal left by an interrupted writer may require recovery on open.
    let connection = connect(&path, write || journal)?;
    let mode: String = sql(
        &path,
        connection.pragma_query_value(None, "journal_mode", |row| row.get(0)),
    )?;
    if mode != "delete" {
        return Err(Error::Invalid(format!(
            "Unsupported database journal mode: {}",
            path.display()
        )));
    }
    Ok(Some(connection))
}

fn connect(path: &Path, write: bool) -> Result<Connection> {
    let access = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let connection = sql(
        path,
        Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NOFOLLOW),
    )?;
    sql(path, connection.busy_timeout(Duration::from_secs(5)))?;
    sql(
        path,
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
    )?;
    sql(path, connection.pragma_update(None, "temp_store", "MEMORY"))?;
    Ok(connection)
}

pub(crate) fn seed(dir: &PrivateDir, name: &str, application_id: i32) -> Result<()> {
    let path = dir.path.join(name);
    let seed = tempfile::Builder::new()
        .prefix(".database-")
        .tempfile_in(&dir.path)
        .map_err(|e| io_error("create database seed", &path, e))?
        .into_temp_path();
    let connection = connect(&seed, true)?;
    sql(
        &path,
        connection.pragma_update(None, "application_id", application_id),
    )?;
    drop(connection);
    match seed.persist_noclobber(&path) {
        Ok(()) => dir.sync(),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(io_error("publish database seed", &path, e.error)),
    }
}

pub(crate) fn sql<T>(path: &Path, result: rusqlite::Result<T>) -> Result<T> {
    result.map_err(|e| io_error("read or update database", path, std::io::Error::other(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Architecture, Platform};

    fn host() -> (tempfile::TempDir, HostContext) {
        let temp = tempfile::tempdir().unwrap();
        let host = HostContext::new(
            temp.path().canonicalize().unwrap(),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        (temp, host)
    }

    #[test]
    fn starts_with_one_database_and_preserves_component_versions() {
        let (_temp, host) = host();
        assert!(shared(&host, false).unwrap().is_none());
        let (db, path) = shared(&host, true).unwrap().unwrap();
        assert_eq!(path.file_name().unwrap(), NAME);
        set_component_version(&db, &path, "fixture", 7).unwrap();
        assert_eq!(component_version(&db, &path, "fixture").unwrap(), 7);
        assert_eq!(component_version(&db, &path, "missing").unwrap(), 0);
    }

    #[test]
    fn never_reimports_unrelated_old_database_files() {
        let (_temp, host) = host();
        let dir = directory(&host, true).unwrap().unwrap();
        dir.create("history.sqlite3", b"old state").unwrap();
        let (db, path) = shared(&host, true).unwrap().unwrap();
        assert_eq!(component_version(&db, &path, "history").unwrap(), 0);
        assert_eq!(
            std::fs::read(dir.path.join("history.sqlite3")).unwrap(),
            b"old state"
        );
    }
}
