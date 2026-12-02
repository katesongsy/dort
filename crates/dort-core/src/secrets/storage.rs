use super::{invalid, stale};
use crate::{
    Result,
    adoption::transaction_id,
    observation::{self, Fingerprint, Parent, ParentHandle},
};
use rustix::{fs, io::Errno};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

pub(super) const LIMIT: u64 = 16 * 1024 * 1024;
pub(super) const CIPHERTEXT_LIMIT: u64 = LIMIT + 64 * 1024;
pub(super) const STAGE_PREFIX: &str = ".dort-secret-";
const MODE: fs::Mode = fs::Mode::RUSR.union(fs::Mode::WUSR);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    parents: Vec<Parent>,
    pub(super) file: Option<Fingerprint>,
}

pub(super) struct Slot {
    handle: ParentHandle,
    pub(super) snapshot: Snapshot,
}

impl Slot {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let handle = observation::checked_parent(path)?;
        Self::require_parent(path, &handle)?;
        Self::observe(handle)
    }

    pub(super) fn require_parent(path: &Path, handle: &ParentHandle) -> Result<()> {
        if handle.missing {
            return Err(invalid(format!(
                "Folder {} is missing. Create it, then try again.",
                path.parent().expect("file parent").display()
            )));
        }
        Ok(())
    }

    pub(super) fn observe(handle: ParentHandle) -> Result<Self> {
        let file = if handle.missing {
            None
        } else {
            Self::named_file(&handle)?
        };
        let mut parents = handle.parents.clone();
        observation::stabilize_parents(&mut parents);
        Ok(Self {
            handle,
            snapshot: Snapshot { parents, file },
        })
    }

    fn named_file(handle: &ParentHandle) -> Result<Option<Fingerprint>> {
        match fs::statat(
            &handle.directory,
            &handle.name,
            fs::AtFlags::SYMLINK_NOFOLLOW,
        ) {
            Ok(stat) if regular(&stat) => Ok(Some(Fingerprint::from_stat(&stat))),
            Ok(_) => Err(invalid(
                "Use an owned regular file without symlinks or hard links.",
            )),
            Err(Errno::NOENT) => Ok(None),
            Err(_) => Err(invalid(
                "Could not check the secret file. Check folder access and try again.",
            )),
        }
    }

    pub(super) fn read(&self, limit: u64, private: bool) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(expected) = &self.snapshot.file else {
            return Ok(None);
        };
        let error =
            || invalid("Could not read the secret file safely. Check the file and try again.");
        check_size(expected.size, limit)?;
        let mut file = File::from(
            fs::openat(
                &self.handle.directory,
                &self.handle.name,
                fs::OFlags::RDONLY
                    | fs::OFlags::NOFOLLOW
                    | fs::OFlags::NONBLOCK
                    | fs::OFlags::CLOEXEC,
                fs::Mode::empty(),
            )
            .map_err(|_| error())?,
        );
        if fingerprint(&file)? != *expected {
            return Err(stale());
        }
        if private {
            require_private(&file, expected)?;
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(expected.size as usize + 1));
        (&mut file)
            .take(expected.size as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| error())?;
        if bytes.len() as u64 > limit
            || fingerprint(&file)? != *expected
            || Self::named_file(&self.handle)?.as_ref() != Some(expected)
        {
            return Err(stale());
        }
        Ok(Some(bytes))
    }

    pub(super) fn private_mode(&self) -> Result<bool> {
        let Some(expected) = &self.snapshot.file else {
            return Ok(false);
        };
        let file = File::from(
            fs::openat(
                &self.handle.directory,
                &self.handle.name,
                fs::OFlags::RDONLY
                    | fs::OFlags::NOFOLLOW
                    | fs::OFlags::NONBLOCK
                    | fs::OFlags::CLOEXEC,
                fs::Mode::empty(),
            )
            .map_err(|_| invalid("Could not check secret file permissions."))?,
        );
        if fingerprint(&file)? != *expected {
            return Err(stale());
        }
        Ok(require_private(&file, expected).is_ok())
    }

    pub(super) fn publish(
        &self,
        path: &Path,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let directory = &self.handle.directory;
        let stage = format!("{STAGE_PREFIX}{}", transaction_id());
        let mut file = create(directory, &stage)?;
        let result = (|| {
            write_private(&mut file, bytes)?;
            file.sync_all()
                .map_err(|_| invalid("Could not sync the staged secret file."))?;
            let staged = fingerprint(&file)?;
            verify()?;
            if Slot::open(path)?.snapshot != self.snapshot
                || Self::named_file(&self.handle)? != self.snapshot.file
                || fs::statat(directory, &stage, fs::AtFlags::SYMLINK_NOFOLLOW)
                    .map(|s| Fingerprint::from_stat(&s))
                    .ok()
                    .as_ref()
                    != Some(&staged)
            {
                return Err(stale());
            }
            if self.snapshot.file.is_none() {
                fs::renameat_with(
                    directory,
                    &stage,
                    directory,
                    &self.handle.name,
                    fs::RenameFlags::NOREPLACE,
                )
            } else {
                fs::renameat(directory, &stage, directory, &self.handle.name)
            }
            .map_err(|_| {
                invalid("Could not publish the secret file. Review it again before retrying.")
            })?;
            Ok(directory.sync_all().is_ok())
        })();
        if result.is_err()
            && let Err(error) = fs::unlinkat(directory, &stage, fs::AtFlags::empty())
            && error != Errno::NOENT
        {
            return Err(invalid(format!(
                "Could not remove private staged file {}. Remove it before retrying.",
                path.with_file_name(stage).display()
            )));
        }
        result
    }
}

pub(super) fn check_size(size: i64, limit: u64) -> Result<()> {
    if size < 0 || size as u64 > limit {
        return Err(invalid("Secret file is too large. Use a smaller file."));
    }
    Ok(())
}

pub(super) fn fingerprint(file: &File) -> Result<Fingerprint> {
    fs::fstat(file)
        .map(|s| Fingerprint::from_stat(&s))
        .map_err(|_| invalid("Could not check the secret file."))
}

fn regular(stat: &fs::Stat) -> bool {
    fs::FileType::from_raw_mode(stat.st_mode) == fs::FileType::RegularFile
        && stat.st_nlink == 1
        && stat.st_uid == rustix::process::geteuid().as_raw()
}

pub(super) fn require_private(_file: &File, stat: &Fingerprint) -> Result<()> {
    if stat.mode & 0o7777 != 0o600 {
        return Err(invalid("Secret file permissions must be 0600."));
    }
    #[cfg(target_os = "macos")]
    observation::acl::require_private_stage(_file, Path::new("secret"))?;
    Ok(())
}

pub(super) fn create(directory: &File, name: &str) -> Result<File> {
    fs::openat(
        directory,
        name,
        fs::OFlags::WRONLY
            | fs::OFlags::CREATE
            | fs::OFlags::EXCL
            | fs::OFlags::NOFOLLOW
            | fs::OFlags::CLOEXEC,
        MODE,
    )
    .map(File::from)
    .map_err(|_| invalid("Could not create a private secret file. Check folder access."))
}

pub(super) fn write_private(file: &mut File, bytes: &[u8]) -> Result<()> {
    fs::fchmod(&*file, MODE).map_err(|_| invalid("Could not set secret file permissions."))?;
    require_private(file, &fingerprint(file)?)?;
    file.write_all(bytes)
        .map_err(|_| invalid("Could not write the secret file."))
}
