use super::{Outcome, Status};
use crate::{Error, Result};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) struct Terminal {
    file: File,
    foreground: libc::pid_t,
    settings: rustix::termios::Termios,
}
impl Terminal {
    pub(crate) fn prepare(id: &str) -> Result<Self> {
        Self::open().map_err(|_| Error::Invalid(format!(
            "Script {id} needs a foreground terminal. Open Dort in a terminal and choose Review run."
        )))
    }
    fn open() -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
        let foreground = unsafe { libc::tcgetpgrp(file.as_raw_fd()) };
        if foreground < 0 || foreground != unsafe { libc::getpgrp() } {
            return Err(io::Error::other(
                "Dort does not own the foreground terminal",
            ));
        }
        let settings = rustix::termios::tcgetattr(&file)?;
        Ok(Self {
            file,
            foreground,
            settings,
        })
    }
    pub(super) fn run(
        self,
        mut command: Command,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Outcome {
        let mut result = Outcome::default();
        let Ok(stdin) = self.file.try_clone() else {
            return result;
        };
        let Ok(stdout) = self.file.try_clone() else {
            return result;
        };
        let Ok(stderr) = self.file.try_clone() else {
            return result;
        };
        command
            .stdin(Stdio::from(stdin))
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let fd = self.file.as_raw_fd();
        let parent = self.foreground;
        unsafe {
            command.pre_exec(move || {
                if libc::tcgetpgrp(fd) != parent {
                    return Err(io::Error::from_raw_os_error(libc::EBUSY));
                }
                let mut signals = std::mem::zeroed();
                libc::sigemptyset(&mut signals);
                libc::sigaddset(&mut signals, libc::SIGTTOU);
                let mut previous = std::mem::zeroed();
                if libc::sigprocmask(libc::SIG_BLOCK, &signals, &mut previous) != 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = libc::SIG_DFL;
                libc::sigemptyset(&mut action.sa_mask);
                for signal in [
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                ] {
                    if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    libc::sigdelset(&mut previous, signal);
                }
                let handoff = libc::tcsetpgrp(fd, libc::getpgrp());
                let error = if handoff != 0 {
                    Some(io::Error::last_os_error())
                } else {
                    None
                };
                if libc::sigprocmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut()) != 0 {
                    return Err(io::Error::last_os_error());
                }
                match error {
                    Some(error) => Err(error),
                    None => Ok(()),
                }
            });
        }
        if cancelled() {
            result.status = Status::Cancelled;
            return result;
        }
        let Ok(mut child) = command.spawn() else {
            return result;
        };
        let pid = child.id() as libc::pid_t;
        let start = Instant::now();
        let mut exited = false;
        loop {
            if cancelled() {
                result.status = Status::Cancelled;
                break;
            }
            if start.elapsed() >= timeout {
                result.status = Status::TimedOut;
                break;
            }
            use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
            let waited = waitid(
                WaitId::Pid(Pid::from_raw(pid).expect("child pid")),
                WaitIdOptions::EXITED
                    | WaitIdOptions::STOPPED
                    | WaitIdOptions::NOHANG
                    | WaitIdOptions::NOWAIT,
            );
            match waited {
                Ok(Some(status)) => {
                    if status.stopped() || status.trapped() {
                        result.status = Status::Interrupted;
                    } else {
                        exited = true;
                        result.exit_code = status.exit_status();
                        result.signal = status.terminating_signal();
                        result.status = if result.signal == Some(libc::SIGINT) {
                            Status::Cancelled
                        } else if result.exit_code == Some(0) {
                            Status::Succeeded
                        } else {
                            Status::Failed
                        };
                    }
                    break;
                }
                Ok(None) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => {
                    result.status = Status::Interrupted;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
            libc::kill(-pid, libc::SIGCONT);
        }
        if !exited {
            std::thread::sleep(Duration::from_millis(200));
        }
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        if child.wait().is_err() {
            result.status = Status::Interrupted;
        }
        result
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Ok(_signals) = BlockTtou::new() {
            unsafe {
                libc::tcsetpgrp(self.file.as_raw_fd(), self.foreground);
            }
            let _ = rustix::termios::tcsetattr(
                &self.file,
                rustix::termios::OptionalActions::Now,
                &self.settings,
            );
        }
    }
}
struct BlockTtou(libc::sigset_t);
impl BlockTtou {
    fn new() -> io::Result<Self> {
        unsafe {
            let mut signals = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            libc::sigaddset(&mut signals, libc::SIGTTOU);
            let mut previous = std::mem::zeroed();
            let result = libc::pthread_sigmask(libc::SIG_BLOCK, &signals, &mut previous);
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result));
            }
            Ok(Self(previous))
        }
    }
}
impl Drop for BlockTtou {
    fn drop(&mut self) {
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.0, std::ptr::null_mut());
        }
    }
}
