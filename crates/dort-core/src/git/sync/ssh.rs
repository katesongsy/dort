use super::{Entry, Kind, failure, observation};
use crate::{Result, context::HostContext};
use rustix::fs::{self, AtFlags, FileType};
use std::{io::Write, path::Path, process::Command};

const SSH: &str = "/usr/bin/ssh";
const HOST_KEYS: &str = "dort-known-hosts";
const AGENT_REQUIRED: &str =
    "SSH fetch needs your SSH agent. Start it and load your key with ssh-add.";
const HOST_KEYS_REQUIRED: &str = "SSH fetch needs a trusted ~/.ssh/known_hosts file. Verify the server's host key and add it there. Use a regular file that only you or root can write.";

pub(super) fn is_source(source: &str) -> bool {
    source.starts_with("ssh://") || (source.contains('@') && source.contains(':'))
}

pub(super) fn validate_source(source: &str) -> Result<()> {
    if source.len() <= 4096 && valid_source(source) {
        Ok(())
    } else {
        Err(failure(
            "Use user@host:repo or ssh://user@host[:port]/repo without passwords, options, queries or fragments",
        ))
    }
}

fn valid_source(source: &str) -> bool {
    let (authority, repo, has_port) = match source.strip_prefix("ssh://") {
        Some(url) => match url.split_once('/') {
            Some((authority, repo)) => (authority, repo, true),
            None => return false,
        },
        None => match source.split_once(':') {
            Some((authority, repo)) => (authority, repo.strip_prefix('/').unwrap_or(repo), false),
            None => return false,
        },
    };
    let Some((user, host)) = authority.split_once('@') else {
        return false;
    };
    let host = match host.split_once(':') {
        Some((host, port))
            if has_port
                && port.len() <= 5
                && port.bytes().all(|c| c.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|p| p != 0) =>
        {
            host
        }
        Some(_) => return false,
        None => host,
    };
    user.len() <= 64
        && user
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
        && user.bytes().all(name_byte)
        && host.len() <= 253
        && host.split('.').all(|label| {
            label.len() <= 63
                && label
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && label
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        && repo.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.starts_with('-')
                && part.bytes().all(name_byte)
        })
}

fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"._-".contains(&c)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Trust {
    agent: Entry,
    ssh: Entry,
    host_keys: Entry,
    host_keys_bytes: Vec<u8>,
}

impl Trust {
    pub(super) fn seed_key(&self) -> Result<String> {
        let keys = crate::journal::encode(&(
            &self.agent,
            &self.ssh,
            &self.host_keys,
            crate::journal::digest(&self.host_keys_bytes),
        ))?;
        Ok(crate::journal::digest(keys.as_bytes()))
    }

    pub(super) fn capture(host: &HostContext) -> Result<Self> {
        let agent = std::env::var_os("SSH_AUTH_SOCK")
            .and_then(|socket| observe_socket(Path::new(&socket)).ok())
            .ok_or_else(|| failure(AGENT_REQUIRED))?;
        let ssh = trusted_file(Path::new(SSH), true)
            .map_err(|_| failure("SSH fetch needs system OpenSSH at /usr/bin/ssh."))?;
        let path = host.home.join(".ssh/known_hosts");
        let (host_keys, host_keys_bytes) = (|| {
            let entry = trusted_file(&path, false)?;
            let parent = observation::checked_parent(&path)?;
            if !observation::same_parent_identity_and_access(&parent.parents, &entry.parents) {
                return Err(failure(HOST_KEYS_REQUIRED));
            }
            let bytes =
                observation::read_checked(&parent, &path, entry.fingerprint.as_ref().unwrap())?;
            if bytes.is_empty() {
                return Err(failure(HOST_KEYS_REQUIRED));
            }
            Ok((entry, bytes))
        })()
        .map_err(|_: crate::Error| failure(HOST_KEYS_REQUIRED))?;
        Ok(Self {
            agent,
            ssh,
            host_keys,
            host_keys_bytes,
        })
    }

    pub(super) fn configure(
        &self,
        host: &HostContext,
        stage: &Path,
        command: &mut Command,
    ) -> Result<tempfile::NamedTempFile> {
        if Self::capture(host)? != *self {
            return Err(failure(
                "SSH agent or host trust changed. Review the fetch again.",
            ));
        }
        let stage_error = |_| failure("Could not stage trusted SSH host keys for Git fetch.");
        let mut keys = tempfile::Builder::new()
            .prefix(HOST_KEYS)
            .rand_bytes(0)
            .tempfile_in(stage)
            .map_err(stage_error)?;
        keys.write_all(&self.host_keys_bytes).map_err(stage_error)?;
        command
            .env("SSH_AUTH_SOCK", &self.agent.path)
            .env("GIT_SSH_VARIANT", "ssh")
            .env(
                "GIT_SSH_COMMAND",
                format!(
                    concat!(
                        "{} -F /dev/null -T -x",
                        " -o BatchMode=yes -o NumberOfPasswordPrompts=0",
                        " -o PreferredAuthentications=publickey -o PasswordAuthentication=no",
                        " -o KbdInteractiveAuthentication=no -o IdentityAgent=SSH_AUTH_SOCK",
                        " -o IdentityFile=none -o CertificateFile=none -o PKCS11Provider=none",
                        " -o StrictHostKeyChecking=yes -o UpdateHostKeys=no -o VerifyHostKeyDNS=no",
                        " -o GlobalKnownHostsFile=none -o UserKnownHostsFile=./{}",
                        " -o ClearAllForwardings=yes -o ForwardAgent=no -o ControlPath=none",
                        " -o ProxyCommand=none -o PermitLocalCommand=no -o ConnectTimeout=15",
                    ),
                    SSH, HOST_KEYS
                ),
            );
        Ok(keys)
    }
}

fn trusted_file(path: &Path, executable: bool) -> Result<Entry> {
    let parent = observation::checked_parent(path)?;
    let entry = observation::inspect(path, false)?.stable_parents();
    let user = rustix::process::geteuid().as_raw();
    if observation::same_parent_identity_and_access(&parent.parents, &entry.parents)
        && entry.kind == Kind::Regular
        && entry.fingerprint.as_ref().is_some_and(|fp| {
            fp.mode & 0o022 == 0
                && if executable {
                    fp.uid == 0 && fp.mode & 0o111 != 0
                } else {
                    fp.links == 1 && (fp.uid == user || fp.uid == 0)
                }
        })
    {
        #[cfg(target_os = "macos")]
        {
            use rustix::fs::{Mode, OFlags};
            let file = fs::openat(
                &parent.directory,
                &parent.name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| failure("Untrusted SSH file"))?;
            observation::acl::require_private_stage(&file.into(), path)?;
        }
        Ok(entry)
    } else {
        Err(failure("Untrusted SSH file"))
    }
}

fn observe_socket(path: &Path) -> Result<Entry> {
    observation::validate_output_path(path)?;
    let path = std::fs::canonicalize(path).map_err(|_| failure(AGENT_REQUIRED))?;
    let parent = observation::parent_handle(&path)?;
    let user = rustix::process::geteuid().as_raw();
    let stat = fs::statat(&parent.directory, &parent.name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|_| failure(AGENT_REQUIRED))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Socket
        || stat.st_uid != user
        || parent
            .parents
            .last()
            .is_none_or(|p| p.fingerprint.uid != user || p.fingerprint.mode & 0o022 != 0)
    {
        return Err(failure(AGENT_REQUIRED));
    }
    #[cfg(target_os = "macos")]
    observation::acl::require_private_stage(&parent.directory, path.parent().unwrap())?;
    let entry = observation::inspect(&path, false)?.stable_parents();
    if !observation::same_parent_identity_and_access(&parent.parents, &entry.parents)
        || entry.fingerprint.as_ref() != Some(&observation::Fingerprint::from_stat(&stat))
    {
        return Err(failure(AGENT_REQUIRED));
    }
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_explicit_git_ssh_authorities() {
        for source in [
            "git@example.com:owner/repo.git",
            "git@server:/srv/git/repo.git",
            "ssh://build-bot@example.com/owner/repo.git",
            "ssh://_git@127.0.0.1:2222/srv/git/repo.git",
        ] {
            assert!(is_source(source));
            assert!(validate_source(source).is_ok(), "{source}");
        }
    }

    #[test]
    fn refuses_ambiguous_authorities_credentials_and_shell_syntax() {
        for source in [
            "git@example.com:",
            "ssh://example.com/repo.git",
            "ssh://git:password@example.com/repo.git",
            "ssh://git@host:0/repo.git",
            "ssh://git@host:65536/repo.git",
            "ssh://git@host:+22/repo.git",
            "ssh://git@[::1]/repo.git",
            "ssh://git@%68ost/repo.git",
            "ssh://git@host//repo.git",
            "ssh://git@host/repo.git?token=secret",
            "ssh://git@host/repo.git#fragment",
            "ssh://git@host/../repo.git",
            "ssh://git@host/~/repo.git",
            "ssh://git@host/répo.git",
            "git@-oProxyCommand:repo.git",
            "git@host..example:repo.git",
            "-oProxyCommand@host:repo.git",
            "git@host:-repo.git",
            "git@host:repo.git;echo shell",
            "git@host:repo.git\ncommand",
            "git@host:repo$(command).git",
            "ext::ssh git@host repo.git",
        ] {
            assert!(validate_source(source).is_err(), "{source}");
        }
        let source = format!("git@host:{}", "a".repeat(4096));
        assert!(validate_source(&source).is_err());
    }
}
