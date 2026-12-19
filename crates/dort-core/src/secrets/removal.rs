use super::storage::{Slot, Snapshot};
use super::{
    CIPHERTEXT_LIMIT, ciphertext_path, configured_entry, invalid, manifest, save_backup, stale,
    write_lock,
};
use crate::{Result, context::HostContext, manifest_edit, observation};
use std::path::{Path, PathBuf};

pub struct Preview {
    host: HostContext,
    repository: PathBuf,
    id: String,
    target: PathBuf,
    encrypted: PathBuf,
    snapshot: Snapshot,
    manifest: manifest_edit::Preview,
}

impl Preview {
    pub fn prepare(host: &HostContext, repository: &Path, id: &str) -> Result<Self> {
        let (parsed, before) = manifest(host, repository)?;
        let entry = configured_entry(&parsed, id)?;
        let target = parsed.secret_target(host, Some(repository), entry)?;
        let encrypted = ciphertext_path(repository, id);
        let slot = Slot::observe(observation::checked_parent(&encrypted)?)?;
        if let Some(file) = &slot.snapshot.file {
            super::storage::check_size(file.size, CIPHERTEXT_LIMIT)?;
        }
        let edit = manifest_edit::Preview::prepare(
            host,
            repository,
            &manifest_edit::Change::RemoveSecret { id: id.into() },
        )?;
        if manifest(host, repository)?.1 != before {
            return Err(stale());
        }
        Ok(Self {
            host: host.clone(),
            repository: repository.into(),
            id: id.into(),
            target,
            encrypted,
            snapshot: slot.snapshot,
            manifest: edit,
        })
    }

    pub fn repository(&self) -> &Path {
        &self.repository
    }

    pub fn human(&self) -> String {
        let encrypted = if self.snapshot.file.is_some() {
            format!(
                "Remove the encrypted copy at {:?}. Keep a private encrypted backup.",
                self.encrypted
            )
        } else {
            "No encrypted copy to remove.".into()
        };
        format!(
            "Delete secret {:?}\n\nRemove the entry from dort.toml.\n{encrypted}\nLeave the local file at {:?} unchanged.",
            self.id, self.target,
        )
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

pub struct Approval(Preview);

impl Approval {
    pub fn execute(self) -> Result<Option<PathBuf>> {
        self.execute_with_progress(|_| {})
    }

    pub fn execute_with_progress(
        self,
        mut progress: impl FnMut(&'static str),
    ) -> Result<Option<PathBuf>> {
        let preview = self.0;
        crate::history::repository(&preview.repository);
        crate::history::affected(crate::history::Item::Id(preview.id.clone()));
        progress("Checking operation history");
        let lock = write_lock(&preview.host)?;
        let observe = || Slot::observe(observation::checked_parent(&preview.encrypted)?);
        let slot = observe()?;
        if slot.snapshot != preview.snapshot {
            return Err(stale());
        }
        let backup = if slot.snapshot.file.is_some() {
            progress("Saving encrypted backup");
            slot.read(CIPHERTEXT_LIMIT, false)?
                .map(|bytes| {
                    age::Decryptor::new_buffered(bytes.as_slice()).map_err(|_| {
                        invalid("The repository copy is not an age file. No changes were made.")
                    })?;
                    save_backup(
                        &preview.host,
                        &preview.repository,
                        &preview.id,
                        &preview.target,
                        super::SecretVariant::Repository,
                        &bytes,
                    )
                })
                .transpose()?
        } else {
            None
        };
        if observe()?.snapshot != preview.snapshot {
            return Err(stale());
        }
        progress("Removing encrypted secret");
        preview.manifest.approve().execute_locked(&preview.host)?;
        if let Some(saved) = &backup {
            slot.remove(&preview.encrypted).map_err(|error| invalid(format!(
                "Dort removed the secret entry, but could not finish removing the encrypted file at {:?}. Backup: {:?}. {error}",
                preview.encrypted, saved.path,
            )))?;
        }
        let backup = backup.map(|saved| saved.finish(&preview.host, true));
        progress("Checking saved backups");
        super::retention::after_write(&preview.host, &lock);
        Ok(backup)
    }
}
