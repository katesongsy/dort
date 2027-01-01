use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct ParseError {
    pub line: Option<usize>,
}

impl ParseError {
    pub fn new(source: &toml::de::Error, text: &str) -> Self {
        Self {
            line: line_at(text, source.span()),
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&parse_message(self.line))
    }
}

pub fn line_at(text: &str, span: Option<std::ops::Range<usize>>) -> Option<usize> {
    span.map(|span| {
        text.as_bytes()
            .iter()
            .take(span.start)
            .filter(|byte| **byte == b'\n')
            .count()
            + 1
    })
}

pub fn parse_location(line: Option<usize>) -> String {
    match line {
        Some(line) => format!("Invalid TOML near line {line}."),
        None => "Invalid TOML.".into(),
    }
}

pub fn parse_message(line: Option<usize>) -> String {
    format!(
        "Dort could not read the configuration.\n{} Check the syntax and settings.",
        parse_location(line)
    )
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{operation}: {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Parse(ParseError),
    #[error("Dort found invalid settings:\n{}", .0.join("\n"))]
    Validation(Vec<String>),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    RecoveryRequired(Box<crate::journal::WriteBlocker>),
    #[error("{}", lock_message(*.0))]
    Locked(Option<u32>),
    #[error(
        "Dort has no active repository. Select one in Repositories or pass its path with --repo."
    )]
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
