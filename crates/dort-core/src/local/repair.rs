use super::{LocalConfig, same_read};
use crate::{
    Error, Result,
    context::HostContext,
    journal, observation,
    state::{PrivateDir, WriterLock},
};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub struct Preview {
    source: observation::Entry,
    saved: PathBuf,
}

pub struct Approval(Preview);

impl Preview {
    pub fn prepare(host: &HostContext) -> Result<Self> {
        let (directory, source, _) = invalid_source(host)?;
        for number in 1..=1000 {
            let saved = directory
                .path
                .join(format!("local.toml.before-reset-{number}"));
            if observation::inspect(&saved, false)?.kind == observation::Kind::Missing {
                return Ok(Self { source, saved });
            }
        }
        Err(Error::Invalid(
            "Could not choose a new configuration backup path.".into(),
        ))
    }

    pub fn source(&self) -> &Path {
        &self.source.path
    }

    pub fn saved(&self) -> &Path {
        &self.saved
    }

    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

impl Approval {
    pub fn execute(self, host: &HostContext) -> Result<PathBuf> {
        let _lock = WriterLock::for_config_repair(host)?;
        let preview = self.0;
        let (directory, source, bytes) = invalid_source(host)?;
        if !same_source(&preview.source, &source) || preview.saved.parent() != Some(&directory.path)
        {
            return Err(changed());
        }
        let name = preview
            .saved
            .file_name()
            .and_then(|name| name.to_str())
            .expect("configuration backup name");
        directory.create_backup(name, &bytes)?;
        directory.replace_checked("local.toml", "schema = 1\n", || {
            let (_, current, _) = invalid_source(host)?;
            if !same_source(&preview.source, &current) {
                return Err(changed());
            }
            Ok(())
        })?;
        Ok(preview.saved)
    }
}

fn invalid_source(
    host: &HostContext,
) -> Result<(PrivateDir, observation::Entry, Zeroizing<Vec<u8>>)> {
    let path = host.local_config_path();
    let before = observation::inspect(&path, false)?;
    if before.kind == observation::Kind::Missing {
        return Err(Error::Invalid("No local configuration to reset.".into()));
    }
    let directory = PrivateDir::open(&host.config_dir, false)?.ok_or_else(changed)?;
    let bytes = Zeroizing::new(journal::read_bytes(&directory, "local.toml")?);
    let mut source = observation::inspect(&path, false)?;
    if !same_read(&before, &source) {
        return Err(changed());
    }
    source.sha256 = Some(journal::digest(&bytes));
    if let Ok(text) = std::str::from_utf8(&bytes) {
        // A newer Dort may have written a valid file this version cannot read.
        if let Ok(value) = toml::from_str::<toml::Table>(text)
            && value
                .get("schema")
                .and_then(toml::Value::as_integer)
                .is_some_and(|schema| schema != 1)
        {
            return Err(Error::Invalid("Unsupported local configuration format. Use the Dort version that wrote it, or restore a known-good local.toml.".into()));
        }
        if let Ok(config) = toml::from_str::<LocalConfig>(text)
            && config.validate().is_ok()
        {
            return Err(Error::Invalid(
                "Local configuration is readable; no reset is needed.".into(),
            ));
        }
    }
    Ok((directory, source, bytes))
}

fn same_source(reviewed: &observation::Entry, current: &observation::Entry) -> bool {
    same_read(reviewed, current) && reviewed.sha256 == current.sha256
}

fn changed() -> Error {
    Error::Invalid("Local configuration changed. Review the reset again.".into())
}
