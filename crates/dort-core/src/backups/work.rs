use super::{
    Backup, Catalog, Kind, Store, invalid, journal_copies, retention, review, scan_repo_slot,
    scan_secret_slot, secret_slot_id,
};
use crate::{Result, context::HostContext, journal, local::LocalConfig, state::PrivateDir};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const REPLAY_BATCH: u32 = 64;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Work {
    Journal {
        repository: String,
        transaction: String,
    },
    Slot(PathBuf),
    Generated {
        repository: String,
        mapping: String,
        destination: PathBuf,
        source: PathBuf,
    },
}

impl Work {
    pub(crate) fn journal(repository: &str, transaction: &str) -> Self {
        Self::Journal {
            repository: repository.into(),
            transaction: transaction.into(),
        }
    }

    pub(crate) fn slot(path: &Path) -> Self {
        Self::Slot(path.into())
    }

    fn key(&self) -> String {
        match self {
            Self::Journal {
                repository,
                transaction,
            } => format!("journal:{repository}:{transaction}"),
            Self::Slot(path) => format!("slot:{}", path.display()),
            Self::Generated { source, .. } => format!("generated:{}", source.display()),
        }
    }

    pub(crate) fn reserve(&self, host: &HostContext) -> Result<()> {
        let item = serde_json::to_string(self).map_err(|_| bad_work())?;
        Store::write(host)?.reserve(&self.key(), &item)
    }

    pub(crate) fn finish(&self, host: &HostContext) -> Result<Vec<Backup>> {
        #[cfg(test)]
        tests::crash_before_indexing(self);
        self.apply(host, &mut Store::write(host)?, &self.key())
    }

    pub(super) fn publish_journal(
        host: &HostContext,
        repository: &str,
        transaction: &str,
        schema: u32,
    ) -> Result<()> {
        let work = Self::journal(repository, transaction);
        #[cfg(test)]
        tests::crash_before_indexing(&work);
        let mut catalog = Catalog::empty();
        journal_copies(&mut catalog, host, repository, transaction, Some(schema))?;
        if catalog.skipped != 0 {
            return Err(bad_work());
        }
        Store::write(host)?.finish_work(&work.key(), &catalog.rows, None, None)
    }

    pub(crate) fn finish_with_history(&self, host: &HostContext) {
        if let Ok(rows) = self.finish(host) {
            for row in rows {
                crate::history::backup(row.reference);
            }
        }
    }

    fn apply(&self, host: &HostContext, store: &mut Store, key: &str) -> Result<Vec<Backup>> {
        let mut catalog = Catalog::empty();
        let mut retained = None;
        let mut replaced = None;
        match self {
            Self::Journal {
                repository,
                transaction,
            } => {
                if !journal::valid_id(repository) || !journal::valid_id(transaction) {
                    return Err(bad_work());
                }
                let path = journal::transactions(host, repository)?.join(transaction);
                let directory = PrivateDir::open(&path, false)?;
                if directory.is_none() && journal::is_archived(host, repository, transaction)? {
                    store.retire_journal(key, repository, transaction)?;
                    return Ok(Vec::new());
                }
                if let Some(dir) = directory {
                    use rustix::{fs, io::Errno};
                    match fs::statat(&dir.file, "000000.json", fs::AtFlags::SYMLINK_NOFOLLOW) {
                        Err(Errno::NOENT) => (),
                        Err(error) => {
                            return Err(crate::error::io_error(
                                "inspect backup operation record",
                                path,
                                error,
                            ));
                        }
                        Ok(_) => {
                            let row = journal::diagnose_transaction(host, repository, transaction)?;
                            if row.problem.is_some() {
                                return Err(bad_work());
                            }
                            journal_copies(
                                &mut catalog,
                                host,
                                repository,
                                transaction,
                                row.journal_schema,
                            )?;
                            // Preparing journals may contain a file whose write never completed.
                            if row.phase == Some(journal::Phase::Preparing) {
                                catalog.rows.retain(|row| {
                                    row.source()
                                        .file_name()
                                        .and_then(|name| name.to_str())
                                        .and_then(|name| journal::read_bytes(&dir, name).ok())
                                        .is_some_and(|bytes| {
                                            row.expected.as_ref().is_some_and(|hash| {
                                                journal::digest(&bytes) == *hash
                                            })
                                        })
                                });
                            }
                        }
                    }
                }
            }
            Self::Slot(path) => {
                crate::context::validate_absolute(path)?;
                let relative = path.strip_prefix(&host.state_dir).map_err(|_| bad_work())?;
                let parts: Vec<_> = relative
                    .iter()
                    .map(|part| part.to_str().unwrap_or(""))
                    .collect();
                let parent = path.parent().ok_or_else(bad_work)?;
                let name = path.file_name().ok_or_else(bad_work)?;
                match parts.as_slice() {
                    [
                        "repositories",
                        repository,
                        group @ ("manifest-edits" | "template-edits"),
                        id,
                    ] if journal::valid_id(repository) && journal::valid_id(id) => {
                        replaced = Some(path.as_path());
                        if let Some(root) = PrivateDir::open(parent, false)? {
                            let local = LocalConfig::load(host)?;
                            let checkout = local
                                .repositories
                                .get(*repository)
                                .map(|repo| repo.root.as_path());
                            let kind = if *group == "manifest-edits" {
                                retention::Store::Manifests(repository)
                            } else {
                                retention::Store::Templates(repository)
                            };
                            retained =
                                scan_repo_slot(&mut catalog, host, &root, name, kind, checkout);
                        }
                    }
                    ["manifest-repairs", id] if journal::valid_id(id) => {
                        catalog.note(
                            host,
                            path.join("before.toml"),
                            Kind::Manifest,
                            "Manifest repaired".into(),
                            None,
                        );
                    }
                    ["backup-restores", id] if journal::valid_id(id) => {
                        catalog.rows.extend(review::receipt_backup(host, path)?);
                    }
                    ["secret-backups", name_str]
                        if secret_slot_id(name).is_some()
                            || name_str
                                .strip_suffix(".age")
                                .and_then(|name| secret_slot_id(name.as_ref()))
                                .is_some() =>
                    {
                        replaced = secret_slot_id(name).map(|_| path.as_path());
                        if let Some(root) = PrivateDir::open(parent, false)? {
                            retained = scan_secret_slot(
                                &mut catalog,
                                host,
                                &root,
                                name,
                                &LocalConfig::load(host)?,
                            );
                        }
                    }
                    _ => return Err(bad_work()),
                }
            }
            Self::Generated {
                repository,
                mapping,
                destination,
                source,
            } => {
                if crate::generated::has_retained_receipt(
                    host,
                    repository,
                    mapping,
                    destination,
                    source,
                )? {
                    catalog.note(
                        host,
                        source.clone(),
                        Kind::Generated,
                        destination.display().to_string(),
                        None,
                    );
                }
            }
        }
        if catalog.skipped != 0 {
            return Err(bad_work());
        }
        store.finish_work(key, &catalog.rows, retained.as_ref(), replaced)?;
        Ok(catalog.rows)
    }
}

pub(super) fn drain(host: &HostContext, store: &mut Store) -> Result<()> {
    for (key, item) in store.work(REPLAY_BATCH)? {
        if !serde_json::from_str::<Work>(&item)
            .is_ok_and(|work| work.key() == key && work.apply(host, store, &key).is_ok())
        {
            let _ = store.defer_work(&key);
        }
    }
    Ok(())
}

fn bad_work() -> crate::Error {
    invalid("Could not update the saved copies list.")
}

#[cfg(test)]
mod tests;
