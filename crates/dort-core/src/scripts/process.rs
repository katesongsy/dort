//! Run a private snapshot with bounded, nonblocking output.
mod terminal;
use super::{Review, Status};
use crate::context::HostContext;
use std::{
    io::{ErrorKind, Read},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub(crate) use terminal::Terminal;

const LIMIT: usize = 64 * 1024;
#[derive(Default)]
pub(super) struct Capture {
    bytes: Vec<u8>,
    pub truncated: bool,
}
impl Capture {
    fn drain(&mut self, pipe: &mut dyn Read) -> std::io::Result<bool> {
        let mut buffer = [0; 8192];
        match pipe.read(&mut buffer) {
            Ok(0) => Ok(true),
            Ok(n) => {
                let count = n.min(LIMIT.saturating_sub(self.bytes.len()));
                self.bytes.extend_from_slice(&buffer[..count]);
                self.truncated |= count < n;
                Ok(false)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    pub fn safe_text(&self) -> String {
        String::from_utf8_lossy(&self.bytes)
            .chars()
            .flat_map(|c| {
                if c == '\n' || c == '\t' || c.is_ascii_graphic() || c == ' ' {
                    c.to_string().chars().collect::<Vec<_>>()
                } else {
                    c.escape_default().collect()
                }
            })
            .collect()
    }
}
pub(super) struct Outcome {
    pub status: Status,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: Capture,
    pub stderr: Capture,
}
impl Default for Outcome {
    fn default() -> Self {
        Self {
            status: Status::SpawnFailed,
            exit_code: None,
            signal: None,
            stdout: Capture::default(),
            stderr: Capture::default(),
        }
    }
}
pub(super) fn run(
    host: &HostContext,
    review: &Review,
    root: &Path,
    file: &Path,
    terminal: Option<Terminal>,
    cancelled: impl Fn() -> bool,
) -> Outcome {
    let mut result = Outcome {
        status: Status::SpawnFailed,
        exit_code: None,
        signal: None,
        stdout: Capture::default(),
        stderr: Capture::default(),
    };
    let Ok(path) = std::env::join_paths(&review.search_dirs) else {
        return result;
    };
    let temp = root.join("tmp");
    if std::fs::create_dir(&temp).is_err() {
        return result;
    }
    let mut command = Command::new(&review.interpreter);
    command
        .env_clear()
        .env("HOME", &host.home)
        .env("PATH", path)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("TMPDIR", temp)
        .current_dir(root)
        .arg(file)
        .args(&review.declaration.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(user) = crate::generated::inputs::account_name() {
        command.env("USER", &user).env("LOGNAME", user);
    }
    if let Some(terminal) = terminal {
        return terminal.run(
            command,
            Duration::from_secs(review.declaration.timeout_seconds),
            cancelled,
        );
    }
    if cancelled() {
        result.status = Status::Cancelled;
        return result;
    }
    let Ok(mut child) = command.spawn() else {
        return result;
    };
    let pid = rustix::process::Pid::from_raw(child.id() as i32);
    let start = Instant::now();
    let timeout = Duration::from_secs(review.declaration.timeout_seconds);
    let status = (|| {
        let mut stdout = child.stdout.take().ok_or(Status::Interrupted)?;
        let mut stderr = child.stderr.take().ok_or(Status::Interrupted)?;
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        for pipe in [&stdout as &dyn std::os::fd::AsFd, &stderr] {
            let flags = fcntl_getfl(pipe).map_err(|_| Status::Interrupted)?;
            fcntl_setfl(pipe, flags | OFlags::NONBLOCK).map_err(|_| Status::Interrupted)?;
        }
        let (mut out_done, mut err_done) = (false, false);
        loop {
            if cancelled() {
                return Err(Status::Cancelled);
            }
            if start.elapsed() >= timeout {
                return Err(Status::TimedOut);
            }
            if !out_done {
                out_done = result
                    .stdout
                    .drain(&mut stdout)
                    .map_err(|_| Status::Interrupted)?;
            }
            if !err_done {
                err_done = result
                    .stderr
                    .drain(&mut stderr)
                    .map_err(|_| Status::Interrupted)?;
            }
            // Avoid reaping until both pipes close. A descendant retaining either
            // pipe is subject to the same deadline.
            if out_done
                && err_done
                && let Some(exit) = child.try_wait().map_err(|_| Status::Interrupted)?
            {
                result.exit_code = exit.code();
                result.signal = exit.signal();
                return Ok(if exit.success() {
                    Status::Succeeded
                } else {
                    Status::Failed
                });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    let interrupted = status.is_err();
    result.status = status.unwrap_or_else(|s| s);
    if let Some(pid) = pid {
        if interrupted {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::TERM);
            std::thread::sleep(Duration::from_millis(200));
        }
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    if child.wait().is_err() {
        result.status = Status::Interrupted;
    }
    result
}
