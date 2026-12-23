mod support;

use dort_core::bootstrap::ClonePreview;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    sync::Mutex,
};

const SOURCE: &str = "git@example.com:owner/dotfiles.git";

static AGENT_ENV: Mutex<()> = Mutex::new(());

struct AgentEnv {
    previous: Option<std::ffi::OsString>,
}

impl AgentEnv {
    fn capture() -> Self {
        Self {
            previous: std::env::var_os("SSH_AUTH_SOCK"),
        }
    }

    fn set(&self, socket: Option<&Path>) {
        match socket {
            Some(socket) => unsafe { std::env::set_var("SSH_AUTH_SOCK", socket) },
            None => unsafe { std::env::remove_var("SSH_AUTH_SOCK") },
        }
    }
}

impl Drop for AgentEnv {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => unsafe { std::env::set_var("SSH_AUTH_SOCK", value) },
            None => unsafe { std::env::remove_var("SSH_AUTH_SOCK") },
        }
    }
}

struct Fixture {
    home: support::TestHome,
    _listener: UnixListener,
    socket: PathBuf,
    known_hosts: PathBuf,
    destination: PathBuf,
    git: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let home = support::TestHome::new();
        let ssh_dir = home.host.home.join(".ssh");
        fs::create_dir(&ssh_dir).unwrap();
        let known_hosts = ssh_dir.join("known_hosts");
        fs::write(
            &known_hosts,
            "example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITest\n",
        )
        .unwrap();
        let socket = home.host.home.join("agent.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let destination = home.host.home.join("cloned");
        let git = [
            "/usr/bin/git",
            "/usr/local/bin/git",
            "/opt/homebrew/bin/git",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .unwrap_or_else(|| std::env::current_exe().unwrap());
        Self {
            home,
            _listener: listener,
            socket,
            known_hosts,
            destination,
            git,
        }
    }

    fn prepare(&self, source: &str) -> dort_core::Result<ClonePreview> {
        ClonePreview::prepare(&self.home.host, source, &self.destination, &self.git)
    }
}

#[test]
fn prepare_accepts_ssh_source_with_trusted_agent_and_known_hosts() {
    let _lock = AGENT_ENV.lock().unwrap();
    let env = AgentEnv::capture();
    let f = Fixture::new();
    env.set(Some(&f.socket));
    let preview = f.prepare(SOURCE).unwrap();
    assert_eq!(preview.destination(), f.destination);
}

#[test]
fn approval_fails_when_known_hosts_changes_after_preview() {
    let _lock = AGENT_ENV.lock().unwrap();
    let env = AgentEnv::capture();
    let f = Fixture::new();
    env.set(Some(&f.socket));
    let preview = f.prepare(SOURCE).unwrap();
    let mut keys = fs::read(&f.known_hosts).unwrap();
    keys.extend_from_slice(b"other.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOther\n");
    fs::write(&f.known_hosts, keys).unwrap();
    let error = preview
        .approve()
        .execute(&f.home.host)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Clone inputs changed. Review again."),
        "{error}"
    );
    assert!(!f.destination.exists());
}

#[test]
fn missing_agent_or_host_keys_reports_ssh_requirements() {
    let _lock = AGENT_ENV.lock().unwrap();
    let env = AgentEnv::capture();
    let f = Fixture::new();
    env.set(None);
    let error = f.prepare(SOURCE).err().unwrap().to_string();
    assert!(error.contains("SSH needs your SSH agent"), "{error}");

    env.set(Some(&f.socket));
    fs::remove_file(&f.known_hosts).unwrap();
    let error = f.prepare(SOURCE).err().unwrap().to_string();
    assert!(
        error.contains("SSH needs a trusted ~/.ssh/known_hosts file"),
        "{error}"
    );

    fs::write(
        &f.known_hosts,
        "example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITest\n",
    )
    .unwrap();
    fs::set_permissions(&f.known_hosts, fs::Permissions::from_mode(0o666)).unwrap();
    let error = f.prepare(SOURCE).err().unwrap().to_string();
    assert!(
        error.contains("SSH needs a trusted ~/.ssh/known_hosts file"),
        "{error}"
    );
}
