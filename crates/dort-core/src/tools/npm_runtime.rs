//! Physical, process-free Node and npm observations shared by review and settings.
use super::inspection::{NpmBinding, absolute};
use crate::{
    Error, Result,
    observation::{self, Entry, Kind},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

// npm 11 rejects loading the same path as both user and global config.
// The package-manager commands always attach stdin to /dev/null.
pub(crate) const USER_CONFIG: &str = "--userconfig=/dev/null";
pub(crate) const GLOBAL_CONFIG: &str = "--globalconfig=/dev/fd/0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub node: Entry,
    pub cli: Entry,
    pub location: Entry,
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}

fn is_shim(path: &Path) -> bool {
    path.components()
        .any(|p| p.as_os_str() == "shims" || p.as_os_str() == "volta-shim")
        || path
            .components()
            .zip(path.components().skip(1))
            .any(|(a, b)| a.as_os_str() == ".volta" && b.as_os_str() == "bin")
}

impl Identity {
    pub fn observe(binding: &NpmBinding) -> Result<Self> {
        if [&binding.node, &binding.npm_cli, &binding.prefix]
            .iter()
            .any(|p| !absolute(p))
            || binding.node == binding.npm_cli
            || binding
                .npm_cli
                .file_name()
                .is_none_or(|name| name != "npm-cli.js")
            || binding.prefix == Path::new("/")
            || is_shim(&binding.node)
            || is_shim(&binding.npm_cli)
        {
            return Err(invalid(
                "Choose the physical Node executable, npm CLI and install location.",
            ));
        }
        let node = observation::inspect(&binding.node, false)?.stable_parents();
        let cli = observation::inspect(&binding.npm_cli, false)?.stable_parents();
        if node.kind != Kind::Regular
            || node
                .fingerprint
                .as_ref()
                .is_none_or(|f| f.mode & 0o111 == 0)
            || cli.kind != Kind::Regular
        {
            return Err(invalid(
                "Node or npm CLI is unavailable. Choose an existing installation.",
            ));
        }
        for program in [&node, &cli] {
            observation::trusted_parents(&program.parents)?;
            if program.fingerprint.as_ref().is_none_or(|f| {
                !observation::trusted_folder(f, false, false) || f.mode & 0o7000 != 0
            }) {
                return Err(invalid(
                    "Choose a trusted Node executable and npm CLI without special mode bits.",
                ));
            }
        }
        let mut location = observation::inspect(&binding.prefix, false)?.stable_parents();
        if !matches!(location.kind, Kind::Missing | Kind::Directory) {
            return Err(invalid("Choose a directory for the npm install location."));
        }
        if let Some(f) = &mut location.fingerprint {
            f.modified = (0, 0);
            f.changed = (0, 0);
            f.links = 0;
            f.size = 0;
        }
        Ok(Self {
            node,
            cli,
            location,
        })
    }

    /// A previously absent location can be created by an approved installation.
    /// Existing runtime files and established directory identities must match.
    pub fn matches_saved(&self, current: &Self) -> bool {
        self.node == current.node
            && self.cli == current.cli
            && (self.location == current.location
                || self.location.kind == Kind::Missing
                    && self.location.path == current.location.path
                    && self
                        .location
                        .parents
                        .iter()
                        .zip(&current.location.parents)
                        .all(|(a, b)| a == b)
                    && self.location.parents.len() <= current.location.parents.len())
    }
}

/// Shell guidance for the user's captured PATH, not the provider's child PATH.
pub fn command_path_hint(prefix: &Path, search_dirs: &[std::path::PathBuf]) -> Option<String> {
    let bin = prefix.join("bin");
    if search_dirs.iter().any(|dir| dir == &bin) {
        return None;
    }
    let quoted = bin.display().to_string().replace('\'', "'\"'\"'");
    Some(format!(
        "Commands will be installed in {}. Add it to your PATH: export PATH='{}':\"$PATH\"",
        bin.display(),
        quoted
    ))
}
