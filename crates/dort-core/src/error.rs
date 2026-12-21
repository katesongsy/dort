use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{operation}: {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("manifest validation failed:\n{}", .0.join("\n"))]
    Validation(Vec<String>),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    RecoveryRequired(Box<crate::journal::WriteBlocker>),
    #[error("{}", lock_message(*.0))]
    Locked(Option<u32>),
    #[error("no active repository; use --repo or --manifest")]
    NoRepository,
}

fn lock_message(holder: Option<u32>) -> String {
    match holder {
        Some(pid) => format!(
            "Another Dort process is making changes (reported PID {pid}). Wait for it to finish, then try again."
        ),
        None => {
            "Another Dort process is making changes. Wait for it to finish, then try again.".into()
        }
    }
}

pub(crate) fn io_error(
    operation: &'static str,
    path: impl Into<PathBuf>,
    source: impl Into<std::io::Error>,
) -> Error {
    Error::Io {
        operation,
        path: path.into(),
        source: source.into(),
    }
}
