use crate::{Error, Result, context::HostContext, error::io_error, state::PrivateDir};
use rusqlite::{Connection, OpenFlags, config::DbConfig};
use rustix::{
    fs::{self, AtFlags, FileType, Mode},
    io::Errno,
};
use std::{path::Path, time::Duration};

pub(crate) const IMPORT_ENTRY_LIMIT: usize = 65_536;
pub(crate) const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;
pub(crate) const KEEP_DAYS: i64 = 90;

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
