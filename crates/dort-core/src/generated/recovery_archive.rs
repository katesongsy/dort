use super::{ConversionLocation, UpdateLocation, convert, record, update};
use crate::{
    Error, Result,
    context::HostContext,
    error::io_error,
    history::{self, Item},
    observation::{Fingerprint, read_at_checked},
    state::{PrivateDir, WriterLock},
};
use rustix::{fs, io::Errno};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{ffi::OsStr, path::PathBuf};

const DISCARDED: &str = "discarded-generated";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveKind {
    Update,
    Conversion,
}

impl ArchiveKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Conversion => "conversion",
        }
    }

    fn pending(self) -> (&'static str, u64) {
        match self {
            Self::Update => (update::PENDING, update::INTENT_LIMIT),
            Self::Conversion => (convert::PENDING, convert::INTENT_LIMIT),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ArchiveEvidence {
    Update(UpdateLocation),
    Conversion(ConversionLocation),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ArchiveReview {
    pub kind: ArchiveKind,
    pub operation_id: String,
    pub pending: PathBuf,
    pub archive: PathBuf,
    pub evidence: Option<ArchiveEvidence>,
    #[serde(skip)]
    fingerprint: Fingerprint,
}

pub struct ArchiveApproval(ArchiveReview);

pub fn preview_archive(host: &HostContext, kind: ArchiveKind) -> Result<Option<ArchiveReview>> {
    let Some(state) = PrivateDir::open(&host.state_dir, false)? else {
        return Ok(None);
    };
    observe(host, &state, kind)
}

fn observe(
    host: &HostContext,
    state: &PrivateDir,
    kind: ArchiveKind,
) -> Result<Option<ArchiveReview>> {
    let (name, limit) = kind.pending();
    let pending = state.path.join(name);
    let stat = match fs::statat(&state.file, name, fs::AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Ok(None),
        Err(error) => {
            return Err(io_error(
                "inspect pending generated record",
                &pending,
                error,
            ));
        }
    };
    let fp = Fingerprint::from_stat(&stat);
    if !record::owned_regular(&stat, &fp) || fp.mode & 0o7077 != 0 {
        return Err(Error::Invalid(format!(
            "Cannot archive {} safely. Keep it for inspection. Dort needs a private regular file owned by you, without hard links.",
            pending.display(),
        )));
    }
    record::check_file_access(&state.file, OsStr::new(name), &pending, &fp)?;
    let bytes = read_at_checked(&state.file, OsStr::new(name), &pending, &fp, limit)?;
    let mut hash = Sha256::new();
    hash.update(pending.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(serde_json::to_vec(&fp).expect("serialize file fingerprint"));
    hash.update(&bytes);
    let digest = format!("{:x}", hash.finalize());
    let operation_id = format!("{}-{}", kind.name(), &digest[..24]);
    let archive = state
        .path
        .join(DISCARDED)
        .join(format!("{operation_id}.json"));
    let evidence = match kind {
        ArchiveKind::Update => update::archive_location(state, host, &bytes)
            .ok()
            .map(ArchiveEvidence::Update),
        ArchiveKind::Conversion => convert::archive_location(host, &bytes)
            .ok()
            .map(ArchiveEvidence::Conversion),
    };
    Ok(Some(ArchiveReview {
        kind,
        operation_id,
        pending,
        archive,
        evidence,
        fingerprint: fp,
    }))
}

impl ArchiveReview {
    pub fn approve(self, acknowledgment: &str) -> Result<ArchiveApproval> {
        if acknowledgment != self.operation_id {
            return Err(Error::Invalid(
                "Enter the exact operation ID from the archive review.".into(),
            ));
        }
        Ok(ArchiveApproval(self))
    }
}

impl ArchiveApproval {
    pub fn execute(self, host: &HostContext) -> Result<ArchiveReview> {
        let Self(reviewed) = self;
        let stale = || {
            Error::Invalid(
                "The pending generated operation changed. Open a new archive review.".into(),
            )
        };
        let _lock = WriterLock::acquire_for_generated_recovery(host)?;
        let state = PrivateDir::open(&host.state_dir, false)?.ok_or_else(stale)?;
        let current = observe(host, &state, reviewed.kind)?.ok_or_else(stale)?;
        if current != reviewed {
            return Err(stale());
        }
        match fs::mkdirat(&state.file, DISCARDED, fs::Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => (),
            Err(error) => {
                return Err(io_error(
                    "create generated archive folder",
                    state.path.join(DISCARDED),
                    error,
                ));
            }
        }
        let archive = state.child(OsStr::new(DISCARDED))?;
        state.sync()?;
        let name = current.kind.pending().0;
        let latest =
            fs::statat(&state.file, name, fs::AtFlags::SYMLINK_NOFOLLOW).map_err(|error| {
                io_error("recheck pending generated record", &current.pending, error)
            })?;
        if Fingerprint::from_stat(&latest) != current.fingerprint {
            return Err(stale());
        }
        fs::renameat_with(
            &state.file,
            name,
            &archive.file,
            current.archive.file_name().expect("archive file name"),
            fs::RenameFlags::NOREPLACE,
        )
        .map_err(|error| io_error("archive pending generated record", &current.archive, error))?;
        history::affected(Item::Id(current.operation_id.clone()));
        history::affected(Item::Path(current.archive.clone()));
        match &current.evidence {
            Some(ArchiveEvidence::Update(location)) => {
                history::affected(Item::Path(location.destination.clone()))
            }
            Some(ArchiveEvidence::Conversion(location)) => {
                history::affected(Item::Path(location.destination.clone()))
            }
            None => (),
        }
        archive.sync()?;
        state.sync()?;
        Ok(current)
    }
}
