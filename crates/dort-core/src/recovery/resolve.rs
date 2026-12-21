use crate::{
    Error, Result,
    context::HostContext,
    error::io_error,
    history::{Action, Item, Outcome, Recorder},
    journal::{self, Diagnosis},
    observation::{Fingerprint, all_directory_names},
    state::{PrivateDir, WriterLock},
};
use rustix::fs::{self, AtFlags, FileType, RenameFlags};
use serde::Serialize;
use std::{ffi::OsString, path::PathBuf};

pub(super) const WARNING: &str =
    "Partial changes may remain. Dort will not undo or finish this operation.";

#[derive(PartialEq)]
struct Observation {
    directory: Fingerprint,
    artifacts: Vec<(OsString, Fingerprint, FileType)>,
}

impl Observation {
    fn read(dir: &PrivateDir) -> Result<Self> {
        let stat = fs::fstat(&dir.file)
            .map_err(|error| io_error("inspect operation folder", &dir.path, error))?;
        let artifacts = all_directory_names(&dir.file, &dir.path)?
            .into_iter()
            .map(|name| {
                let stat =
                    fs::statat(&dir.file, &name, AtFlags::SYMLINK_NOFOLLOW).map_err(|error| {
                        io_error("inspect saved operation record", &dir.path, error)
                    })?;
                Ok((
                    name,
                    Fingerprint::from_stat(&stat),
                    FileType::from_raw_mode(stat.st_mode),
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            directory: Fingerprint::from_stat(&stat),
            artifacts,
        })
    }

    fn copy_names(&self) -> Vec<String> {
        self.artifacts
            .iter()
            .filter_map(|(name, stat, kind)| {
                let name = name.to_str()?;
                let known_name = matches!(name, "destination.backup" | "manifest.backup")
                    || name.strip_prefix("backup-").is_some_and(|digits| {
                        digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit())
                    });
                (known_name
                    && *kind == FileType::RegularFile
                    && stat.uid == self.directory.uid
                    && stat.links == 1
                    && stat.mode & 0o7077 == 0)
                    .then(|| name.to_owned())
            })
            .collect()
    }
}

#[derive(Serialize)]
pub struct ResolvePreview {
    schema: u32,
    preview_only: bool,
    repository_id: String,
    transaction_id: String,
    operation: Option<&'static str>,
    verified_steps: usize,
    damaged: bool,
    warning: &'static str,
    retained_copy_names: Vec<String>,
    archive: PathBuf,
    #[serde(skip)]
    observed: Observation,
}

impl ResolvePreview {
    pub fn operation_id(&self) -> &str {
        &self.transaction_id
    }

    pub fn changes(&self) -> Vec<String> {
        let record = if self.damaged {
            "Dort could not verify the complete operation record."
        } else {
            "The operation did not finish."
        };
        let mut lines = vec![
            self.warning.into(),
            "Home files, repository files and settings stay as they are.".into(),
            "The archived operation will no longer be available for Undo.".into(),
            record.into(),
            format!(
                "Last verified action: {}",
                self.operation.unwrap_or("Unknown")
            ),
            format!("Verified steps: {}", self.verified_steps),
            format!("Operation ID: {}", self.transaction_id),
            format!("Repository ID: {}", self.repository_id),
            format!("Archive: {:?}", self.archive),
        ];
        if self.retained_copy_names.is_empty() {
            lines.push("No saved copies identified in the operation folder.".into());
        } else {
            lines.push("Saved copy names (contents and original paths not verified here):".into());
            lines.extend(self.retained_copy_names.iter().cloned());
        }
        lines
    }

    pub fn approve(self, operation_id: &str) -> Result<ResolveApproval> {
        if operation_id != self.transaction_id {
            return Err(Error::Invalid(
                "Type the exact operation ID to keep current files.".into(),
            ));
        }
        Ok(ResolveApproval(self))
    }
}

pub fn can_resolve(row: &Diagnosis) -> bool {
    journal::valid_id(&row.repository_id)
        && journal::valid_id(&row.transaction_id)
        && row.blocks_writes()
        && (row.problem.is_some()
            || matches!(
                row.journal_schema,
                Some(1 | 2 | 4..=crate::pin_journal::SCHEMA)
            ))
}

fn open_operation(
    host: &HostContext,
    repository: &str,
    id: &str,
) -> Result<(PrivateDir, PrivateDir)> {
    if !journal::valid_id(id) {
        return Err(Error::Invalid("Invalid operation ID.".into()));
    }
    let root = journal::transactions(host, repository)?;
    let parent = PrivateDir::open(&root, false)?
        .ok_or_else(|| Error::Invalid("The operations folder is missing.".into()))?;
    let directory = parent.child(id.as_ref())?;
    Ok((parent, directory))
}

pub(super) fn check(host: &HostContext, row: &Diagnosis) -> super::Eligibility {
    use super::Eligibility;
    if !can_resolve(row) {
        return Eligibility::NotChecked;
    }
    match open_operation(host, &row.repository_id, &row.transaction_id) {
        Ok(_) => Eligibility::Available {
            effects: vec![WARNING.into()],
        },
        Err(error) => Eligibility::Unavailable(error.to_string()),
    }
}

pub fn resolve_preview(host: &HostContext, repository: &str, id: &str) -> Result<ResolvePreview> {
    let (_, directory) = open_operation(host, repository, id)?;
    let observed = Observation::read(&directory)?;
    let row = journal::diagnose_transaction(host, repository, id)?;
    if observed != Observation::read(&directory)? {
        return Err(stale());
    }
    if !can_resolve(&row) {
        return Err(Error::Invalid(
            "This operation does not need this recovery action.".into(),
        ));
    }
    Ok(ResolvePreview {
        schema: 1,
        preview_only: true,
        repository_id: repository.into(),
        transaction_id: id.into(),
        operation: row.summary.map(|summary| summary.operation.label()),
        verified_steps: row.valid_checkpoints,
        damaged: row.problem.is_some(),
        warning: WARNING,
        retained_copy_names: observed.copy_names(),
        archive: journal::discarded(host, repository)?.join(id),
        observed,
    })
}

pub struct ResolveApproval(ResolvePreview);

impl ResolveApproval {
    pub fn execute(self, host: &HostContext, lock: &WriterLock) -> Result<PathBuf> {
        lock.check_context(host)?;
        let ResolvePreview {
            repository_id,
            transaction_id,
            observed,
            archive,
            ..
        } = self.0;
        let repository = repository_id.as_str();
        let id = transaction_id.as_str();
        let (parent, directory) = open_operation(host, repository, id).map_err(|_| stale())?;
        if observed != Observation::read(&directory)?
            || archive != journal::discarded(host, repository)?.join(id)
        {
            return Err(stale());
        }
        let discarded = PrivateDir::open(&journal::discarded(host, repository)?, true)?
            .ok_or_else(|| Error::Invalid("The archive folder is missing.".into()))?;
        let backup_work = crate::backups::work::Work::journal(repository, id);
        backup_work.reserve(host)?;
        crate::recovery_index::track(host, repository, id)?;
        let recorder = Recorder::start(
            host,
            Action::ResolveOperation,
            None,
            vec![
                Item::Id(transaction_id.clone()),
                Item::Id(repository_id.clone()),
            ],
        );
        let result = (|| {
            let named =
                fs::statat(&parent.file, id, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| stale())?;
            if Fingerprint::from_stat(&named) != observed.directory
                || observed != Observation::read(&directory)?
            {
                return Err(stale());
            }
            fs::renameat_with(
                &parent.file,
                id,
                &discarded.file,
                id,
                RenameFlags::NOREPLACE,
            )
            .map_err(|error| io_error("archive operation folder", &archive, error))?;
            discarded.sync()?;
            parent.sync()?;
            let _ = backup_work.finish(host);
            Ok(archive)
        })();
        recorder.finish(if result.is_ok() {
            Outcome::Succeeded
        } else {
            Outcome::Failed
        });
        result
    }
}

fn stale() -> Error {
    Error::Invalid("The saved operation changed. Open a fresh recovery review.".into())
}
