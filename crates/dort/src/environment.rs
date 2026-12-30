//! Environment discovery at the application boundary only.
use dort_core::Error;
use std::path::PathBuf;

pub fn reduced_motion() -> bool {
    std::env::var_os("DORT_REDUCED_MOTION").is_some_and(|value| value == "1")
}
pub fn terminal_appearance() -> crate::tui::appearance::Appearance {
    // Non-Unicode locale values remain nonempty and conservatively request ASCII.
    let value = |name| std::env::var_os(name).map(|s| s.into_string().unwrap_or("C".into()));
    let term = value("TERM");
    let all = value("LC_ALL");
    let ctype = value("LC_CTYPE");
    let lang = value("LANG");
    let no_color = value("NO_COLOR");
    let colorterm = value("COLORTERM");
    crate::tui::appearance::Appearance::classify(
        term.as_deref(),
        all.as_deref(),
        ctype.as_deref(),
        lang.as_deref(),
        no_color.as_deref(),
    )
    .with_color_depth(term.as_deref(), colorterm.as_deref())
}

pub fn resolve_git() -> dort_core::Result<PathBuf> {
    resolve_executable("git").ok_or_else(|| {
        Error::Invalid(
            "Git executable not found in absolute PATH entries; install Git separately".into(),
        )
    })
}

pub(crate) fn absolute_search_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn resolve_executable(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    absolute_search_path().into_iter().find_map(|directory| {
        let candidate = directory.join(name);
        let metadata = candidate.metadata().ok()?;
        if metadata.is_file() && metadata.permissions().mode() & 0o111 != 0 {
            candidate.canonicalize().ok()
        } else {
            None
        }
    })
}

/// Capture only; metadata detection runs on the existing owned worker.
pub fn inspection_inputs() -> crate::services::inspection_defaults::Inputs {
    crate::services::inspection_defaults::Inputs {
        search_dirs: std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default(),
        homebrew_prefix: cfg!(target_os = "linux")
            .then(|| PathBuf::from("/home/linuxbrew/.linuxbrew")),
        ..Default::default()
    }
}

pub fn launch_directory() -> dort_core::Result<PathBuf> {
    std::env::current_dir().map_err(|source| Error::Io {
        operation: "resolve current directory",
        path: PathBuf::from("."),
        source,
    })
}

/// Explicit script execution scope shared by CLI and TUI.
pub(crate) fn script_context() -> dort_core::environment::ScriptContext {
    dort_core::environment::ScriptContext::new(resolve_git().ok(), absolute_search_path())
}
