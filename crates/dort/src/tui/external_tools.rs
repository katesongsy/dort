use dort_core::{Error, Result};
use ratatui::DefaultTerminal;
use std::{
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Lazygit,
    Yazi,
}

impl Tool {
    pub(super) fn command(self) -> &'static str {
        match self {
            Self::Lazygit => "lazygit",
            Self::Yazi => "yazi",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Lazygit => "Open Lazygit",
            Self::Yazi => "Open Yazi",
        }
    }

    pub(super) fn shortcut(self) -> &'static str {
        match self {
            Self::Lazygit => "l",
            Self::Yazi => "y",
        }
    }

    pub(super) fn dry_run_reason(self) -> &'static str {
        match self {
            Self::Lazygit => "Exit dry run to open Lazygit.",
            Self::Yazi => "Exit dry run to open Yazi.",
        }
    }

    pub(super) fn stopped(self, status: ExitStatus) -> String {
        match self {
            Self::Lazygit => {
                format!("Lazygit stopped ({status}). Press Esc, then F5 to refresh Git status.")
            }
            Self::Yazi => format!("Yazi stopped ({status}). Press Esc to return to Overview."),
        }
    }
}

#[derive(Default)]
pub(super) struct Programs {
    pub lazygit: Option<PathBuf>,
    pub yazi: Option<PathBuf>,
}

impl Programs {
    pub(super) fn get(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Lazygit => self.lazygit.as_deref(),
            Tool::Yazi => self.yazi.as_deref(),
        }
    }
}

pub(super) struct Launch {
    pub tool: Tool,
    pub program: PathBuf,
    pub root: PathBuf,
}

impl Launch {
    pub(super) fn run(
        &self,
        terminal: &mut DefaultTerminal,
        paste_enabled: bool,
    ) -> Result<Result<ExitStatus>> {
        use super::{suspend_for_foreground, terminal_error};

        let prepare = || {
            if self.tool == Tool::Lazygit {
                let git = self.root.join(".git");
                if !self.root.is_absolute() || !(git.is_dir() || git.is_file()) {
                    return Err(Error::Invalid(
                        "Choose a Git repository to open in Lazygit.".into(),
                    ));
                }
            }
            let path =
                std::env::join_paths(crate::environment::absolute_search_path()).map_err(|_| {
                    Error::Invalid(format!("{}: could not read PATH.", self.tool.label()))
                })?;
            let tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .map_err(terminal_error)?;
            let mut command = dort_core::platform::command(&self.program);
            command.current_dir(&self.root).env("PATH", path);
            if self.tool == Tool::Lazygit {
                for variable in [
                    "GIT_DIR",
                    "GIT_WORK_TREE",
                    "GIT_INDEX_FILE",
                    "GIT_COMMON_DIR",
                    "LAZYGIT_NEW_DIR_FILE",
                ] {
                    command.env_remove(variable);
                }
            }
            command
                .stdin(Stdio::from(tty.try_clone().map_err(terminal_error)?))
                .stdout(Stdio::from(tty.try_clone().map_err(terminal_error)?))
                .stderr(Stdio::from(tty.try_clone().map_err(terminal_error)?));
            Ok((tty, command))
        };
        match prepare() {
            Err(error) => Ok(Err(error)),
            Ok((tty, mut command)) => suspend_for_foreground(terminal, paste_enabled, &tty, || {
                command.status().map_err(|source| Error::Io {
                    operation: self.tool.label(),
                    path: self.root.clone(),
                    source,
                })
            }),
        }
    }
}
