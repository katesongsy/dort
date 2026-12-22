//! UI-independent planning, file lifecycle and guarded recovery for Dort.
//! Package installation supports Homebrew and npm. Generated files support read-only previews.
#[cfg(not(unix))]
compile_error!("Dort supports macOS, Linux and WSL.");

pub mod adoption;
pub mod backups;
pub mod batch;
mod batch_execution;
mod batch_journal;
pub mod bootstrap;
pub mod context;
pub mod discovery;
pub mod discovery_ignore;
pub mod error;
pub mod generated;
pub mod git;
pub mod handoff;
mod handoff_journal;
pub mod history;
pub mod journal;
pub mod lifecycle;
mod lifecycle_journal;
pub mod local;
pub mod manifest;
pub mod manifest_edit;
pub mod model;
pub mod observation;
mod pin_index;
mod pin_journal;
pub mod pins;
pub mod planner;
pub mod platform;
pub mod profiles;
pub mod recovery;
mod recovery_index;
pub mod repository_files;
pub mod scripts;
pub mod search;
pub mod secrets;
pub mod state;
mod state_db;
pub mod sync;
pub mod template;
pub mod template_files;
mod tool_journal;
pub mod tools;

pub use error::{Error, Result};
pub use manifest::Manifest;

pub mod environment;
