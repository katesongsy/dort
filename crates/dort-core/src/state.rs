//! Private local state and the application write lock.
use crate::{
    Error, Result,
    context::{HostContext, validate_absolute},
    error::io_error,
};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use std::{
    fs::{File, TryLockError},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) struct PrivateDir {
    pub(crate) file: File,
    pub(crate) path: PathBuf,
}

impl PrivateDir {
    pub(crate) fn open(path: &Path, create: bool) -> Result<Option<Self>> {
        validate_absolute(path)?;
        let mut directory: File = fs::open(
            "/",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(|e| io_error("open filesystem root", "/", e))?;
        let mut walked = PathBuf::from("/");
        for component in path.components() {
            let Component::Normal(name) = component else {
                continue;
            };
            walked.push(name);
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let next = match fs::openat(&directory, name, flags, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) if create => {
                    match fs::mkdirat(&directory, name, Mode::RUSR | Mode::WUSR | Mode::XUSR) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(e) => return Err(io_error("create private directory", &walked, e)),
                    }
                    directory
                        .sync_all()
                        .map_err(|e| io_error("sync directory parent", &walked, e))?;
                    fs::openat(&directory, name, flags, Mode::empty())
                        .map_err(|e| io_error("open private directory", &walked, e))?
                }
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(e) => {
                    return Err(io_error(
                        "open state directory without following symlinks",
                        &walked,
                        e,
                    ));
                }
            };
            directory = File::from(next);
        }
        let metadata = directory
            .metadata()
            .map_err(|e| io_error("inspect private directory", path, e))?;
        if metadata.uid() != rustix::process::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
        {
            return Err(Error::Invalid(format!(
                "private directory must be owned by this user with mode 0700: {}",
                path.display()
            )));
        }
        Ok(Some(Self {
            file: directory,
            path: path.to_owned(),
        }))
    }

    pub(crate) fn child(&self, name: &std::ffi::OsStr) -> Result<Self> {
        if Path::new(name).file_name() != Some(name) {
            return Err(Error::Invalid("invalid private subfolder name".into()));
        }
        let path = self.path.join(name);
        let file = fs::openat(
            &self.file,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(|e| io_error("open private subfolder", &path, e))?;
        let metadata = file
            .metadata()
            .map_err(|e| io_error("inspect private subfolder", &path, e))?;
        if metadata.uid() != rustix::process::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
        {
            return Err(Error::Invalid("unsafe private subfolder".into()));
        }
        #[cfg(target_os = "macos")]
        crate::observation::acl::require_private_stage(&file, &path)?;
        Ok(Self { file, path })
    }

    pub(crate) fn check_file(&self, file: &File, name: &str) -> Result<()> {
        let metadata = file
            .metadata()
            .map_err(|e| io_error("inspect state file", self.path.join(name), e))?;
        if !metadata.is_file()
            || metadata.nlink() != 1
            || metadata.uid() != rustix::process::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
        {
            return Err(Error::Invalid(format!(
                "state file must be a private, owned regular file without hard links: {}",
                self.path.join(name).display()
            )));
        }
        Ok(())
    }

    pub(crate) fn read(&self, name: &str) -> Result<Option<String>> {
        self.read_bounded(name, u64::MAX - 1)
    }

    pub(crate) fn read_bounded(&self, name: &str, limit: u64) -> Result<Option<String>> {
        let fd = match fs::openat(
            &self.file,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(io_error("open state file", self.path.join(name), e)),
        };
        let file = File::from(fd);
        self.check_file(&file, name)?;
        let mut text = String::new();
        file.take(limit + 1)
            .read_to_string(&mut text)
            .map_err(|e| io_error("read state file", self.path.join(name), e))?;
        if text.len() as u64 > limit {
            return Err(Error::Invalid("state file exceeds its size limit".into()));
        }
        Ok(Some(text))
    }

    /// Publish a new immutable file; never overwrite an earlier checkpoint or backup.
    pub(crate) fn create(&self, name: &str, content: &[u8]) -> Result<()> {
        let mut file = File::from(
            fs::openat(
                &self.file,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|e| io_error("create immutable state file", self.path.join(name), e))?,
        );
        self.check_file(&file, name)?;
        file.write_all(content)
            .map_err(|e| io_error("write immutable state file", self.path.join(name), e))?;
        file.sync_all()
            .map_err(|e| io_error("sync immutable state file", self.path.join(name), e))?;
        self.sync()
    }

    pub(crate) fn sync(&self) -> Result<()> {
        self.file
            .sync_all()
            .map_err(|e| io_error("sync private directory", &self.path, e))
    }

    pub(crate) fn replace(&self, name: &str, content: &str) -> Result<()> {
        self.replace_checked(name, content, || Ok(()))
    }

    pub(crate) fn replace_checked(
        &self,
        name: &str,
        content: &str,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut created = None;
        for _ in 0..100 {
            let temporary = format!(
                ".{name}.{}.{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            match fs::openat(
                &self.file,
                temporary.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => {
                    created = Some((temporary, File::from(fd)));
                    break;
                }
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => {
                    return Err(io_error(
                        "create state replacement",
                        self.path.join(name),
                        e,
                    ));
                }
            }
        }
        let (temporary, mut file) = created
            .ok_or_else(|| Error::Invalid("could not allocate state replacement file".into()))?;
        let result = (|| {
            file.write_all(content.as_bytes())
                .map_err(|e| io_error("write state replacement", self.path.join(name), e))?;
            file.sync_all()
                .map_err(|e| io_error("sync state replacement", self.path.join(name), e))?;
            check()?;
            fs::renameat(&self.file, temporary.as_str(), &self.file, name)
                .map_err(|e| io_error("replace state file", self.path.join(name), e))?;
            self.file
                .sync_all()
                .map_err(|e| io_error("sync state directory", &self.path, e))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::unlinkat(&self.file, temporary.as_str(), fs::AtFlags::empty());
        }
        result
    }
}

const BACKUP_WRITE: &str = "backup-index-pending";

pub(crate) fn backup_index_pending(host: &HostContext) -> Result<bool> {
    PrivateDir::open(&host.state_dir, false)?.map_or(Ok(false), |dir| {
        Ok(dir.read_bounded(BACKUP_WRITE, 16)?.is_some())
    })
}

pub(crate) fn flag_backup_index(host: &HostContext) {
    if let Ok(Some(dir)) = PrivateDir::open(&host.state_dir, false) {
        let _ = dir.replace(BACKUP_WRITE, "repair");
    }
}

fn clear_backup_index_pending(dir: &PrivateDir) -> Result<()> {
    match fs::unlinkat(&dir.file, BACKUP_WRITE, AtFlags::empty()) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        Ok(()) => dir.sync(),
        Err(error) => Err(io_error(
            "finish updating the backup list",
            dir.path.join(BACKUP_WRITE),
            error,
        )),
    }
}

/// Advisory process lock. The lock inode is never removed.
pub struct WriterLock {
    file: File,
    config_dir: PathBuf,
    state_dir: PathBuf,
    pending_backup_index: Option<PrivateDir>,
    recovery_host: Option<HostContext>,
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        if let Some(host) = &self.recovery_host {
            let _ = crate::recovery_index::settle(host);
        }
        if let Some(dir) = &self.pending_backup_index
            && dir
                .read_bounded(BACKUP_WRITE, 16)
                .is_ok_and(|value| value.as_deref() == Some("writing"))
        {
            let _ = clear_backup_index_pending(dir);
        }
        // A child can inherit the descriptor until exec closes it.
        let _ = self.file.unlock();
    }
}

impl WriterLock {
    pub fn acquire(host: &HostContext) -> Result<Self> {
        let lock = Self::acquire_for_generated_recovery(host)?;
        crate::generated::ensure_writable(host)?;
        Ok(lock)
    }

    pub(crate) fn acquire_for_generated_recovery(host: &HostContext) -> Result<Self> {
        let directory = PrivateDir::open(&host.state_dir, true)?.expect("created state directory");
        let mut lock = Self::acquire_in(host, &directory)?;
        crate::state_db::ensure_shared(&directory)?;
        crate::recovery_index::settle(host)?;
        lock.recovery_host = Some(host.clone());
        if directory.read_bounded(BACKUP_WRITE, 16)?.is_none() {
            directory.create(BACKUP_WRITE, b"writing")?;
            lock.pending_backup_index = Some(directory);
        }
        Ok(lock)
    }

    pub(crate) fn for_backup_index(host: &HostContext) -> Result<Self> {
        let directory = PrivateDir::open(&host.state_dir, true)?.expect("created state directory");
        let lock = Self::acquire_in(host, &directory)?;
        crate::state_db::ensure_shared(&directory)?;
        Ok(lock)
    }

    pub(crate) fn for_state_migration(host: &HostContext, directory: &PrivateDir) -> Result<Self> {
        Self::acquire_in(host, directory)
    }

    pub(crate) fn backup_index_stale(&self, host: &HostContext) -> Result<bool> {
        self.check_context(host)?;
        let Some(dir) = PrivateDir::open(&host.state_dir, false)? else {
            return Ok(false);
        };
        Ok(match dir.read_bounded(BACKUP_WRITE, 16)?.as_deref() {
            None => false,
            Some("writing") => self.pending_backup_index.is_none(),
            Some(_) => true,
        })
    }

    pub(crate) fn backup_index_repaired(&self, host: &HostContext) -> Result<()> {
        self.check_context(host)?;
        let directory = PrivateDir::open(&host.state_dir, false)?.ok_or_else(|| {
            Error::Invalid("Dort state moved while updating the backup list.".into())
        })?;
        clear_backup_index_pending(&directory)
    }

    fn acquire_in(host: &HostContext, directory: &PrivateDir) -> Result<Self> {
        let file = fs::openat(
            &directory.file,
            "lock",
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::RUSR | Mode::WUSR,
        )
        .map(File::from)
        .map_err(|e| io_error("open application lock", host.state_dir.join("lock"), e))?;
        directory.check_file(&file, "lock")?;
        match file.try_lock() {
            Ok(()) => Ok(Self {
                file,
                config_dir: host.config_dir.clone(),
                state_dir: host.state_dir.clone(),
                pending_backup_index: None,
                recovery_host: None,
            }),
            Err(TryLockError::WouldBlock) => Err(Error::Locked),
            Err(TryLockError::Error(e)) => Err(io_error(
                "acquire application lock",
                host.state_dir.join("lock"),
                e,
            )),
        }
    }

    pub(crate) fn check_context(&self, host: &HostContext) -> Result<()> {
        if self.config_dir != host.config_dir || self.state_dir != host.state_dir {
            return Err(Error::Invalid(
                "writer lock belongs to a different host context".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Architecture, Platform};

    #[test]
    fn writer_releases_lock_even_if_another_descriptor_is_open() {
        let temp = tempfile::tempdir().unwrap();
        let host = HostContext::new(
            temp.path().canonicalize().unwrap(),
            None,
            None,
            Platform::Linux,
            Architecture::X86_64,
        )
        .unwrap();
        let first = WriterLock::acquire(&host).unwrap();
        let inherited = first.file.try_clone().unwrap();
        assert!(matches!(WriterLock::acquire(&host), Err(Error::Locked)));
        drop(first);
        let second = WriterLock::acquire(&host).unwrap();
        drop(inherited);
        drop(second);
    }
}
