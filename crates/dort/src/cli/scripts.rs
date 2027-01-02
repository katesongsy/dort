//! Shared terminal script review and management workflow.
use super::{Cli, confirmed, interactive, print_git_json};
use crate::services::{presentation, scripts as service};
use clap::{Args, Subcommand, ValueEnum};
use dort_core::{
    Error, Result,
    context::HostContext,
    git::Git,
    local::LocalConfig,
    manifest_edit,
    scripts::{self, Declaration, Interpreter, Policy, Preview, Status},
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Subcommand)]
pub(super) enum Command {
    List,
    Show {
        id: String,
    },
    Run {
        id: String,
    },
    History {
        #[arg(long)]
        id: Option<String>,
    },
    /// Rebuild the SQLite index from saved script attempt records.
    RebuildHistory,
    Reconcile {
        id: String,
        #[arg(long)]
        cleanup: bool,
    },
    Cleanup {
        id: String,
    },
    Add(Draft),
    Edit(Draft),
    Remove {
        id: String,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum Shell {
    Sh,
    Bash,
}
#[derive(Clone, Copy, ValueEnum)]
enum RunPolicy {
    Manual,
    OnChange,
}
#[derive(Args)]
pub(super) struct Draft {
    id: String,
    source: PathBuf,
    #[arg(long)]
    description: Option<String>,
    #[arg(long, value_enum, default_value = "sh")]
    interpreter: Shell,
    #[arg(long = "script-profile", default_value = "base")]
    profiles: Vec<String>,
    #[arg(long)]
    requires: Vec<String>,
    #[arg(long)]
    requires_file: Vec<String>,
    #[arg(long = "arg", allow_hyphen_values = true)]
    args: Vec<String>,
    #[arg(long, value_enum, default_value = "manual")]
    policy: RunPolicy,
    #[arg(long = "input")]
    inputs: Vec<PathBuf>,
    #[arg(long)]
    after: Vec<String>,
    #[arg(long, default_value_t = 300)]
    timeout_seconds: u64,
    #[arg(long)]
    interactive: bool,
}
impl Draft {
    fn declaration(&self) -> Declaration {
        Declaration {
            id: self.id.clone(),
            source: self.source.clone(),
            description: self.description.clone(),
            interpreter: match self.interpreter {
                Shell::Sh => Interpreter::Sh,
                Shell::Bash => Interpreter::Bash,
            },
            profiles: self.profiles.clone(),
            requires: self.requires.clone(),
            requires_files: self.requires_file.clone(),
            args: self.args.clone(),
            inputs: self.inputs.clone(),
            after: self.after.clone(),
            policy: match self.policy {
                RunPolicy::Manual => Policy::Manual,
                RunPolicy::OnChange => Policy::OnChange,
            },
            timeout_seconds: self.timeout_seconds,
            execution: self.interactive.into(),
        }
    }
}
fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
pub(super) fn execute(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    profiles: &[String],
    command: &Command,
) -> Result<ExitCode> {
    let launch = crate::environment::launch_directory()?;
    let explicit = cli
        .repo
        .as_ref()
        .map(|p| crate::services::resolve_root(p, &launch, &host.home));
    let root = local.select_repository(explicit.as_deref())?;
    if cli.confirm_remove.is_some() {
        return Err(invalid("Scripts do not use --confirm-remove."));
    }
    if cli.json
        && matches!(
            command,
            Command::Add(_) | Command::Edit(_) | Command::Remove { .. }
        )
    {
        return Err(invalid("Declaration changes use text output. Omit --json."));
    }
    match command {
        Command::List => list(host, &root, profiles, cli.json)?,
        Command::History { id } => history(host, &root, id.as_deref(), cli.json)?,
        Command::RebuildHistory => {
            if cli.dry_run {
                if cli.json {
                    print_git_json(&serde_json::json!({"would_rebuild": true}))?;
                } else {
                    println!("Would rebuild the script history index from saved records.");
                }
            } else {
                let count = scripts::rebuild_history(host)?;
                if cli.json {
                    print_git_json(&serde_json::json!({"indexed": count}))?;
                } else {
                    println!("Rebuilt script history index: {count} attempts.");
                }
            }
        }
        Command::Show { id } => {
            let git = Git::new(crate::environment::resolve_git()?)?;
            let preview = prepare(host, &root, profiles, id, &git)?;
            show(&preview, cli.json)?;
        }
        Command::Run { id } => {
            let git = Git::new(crate::environment::resolve_git()?)?;
            if cli.dry_run {
                show(&prepare(host, &root, profiles, id, &git)?, cli.json)?;
                return Ok(ExitCode::SUCCESS);
            }
            if !interactive(cli) || cli.yes {
                return Err(invalid(
                    "Script runs require a dedicated terminal review. Omit --yes and --json.",
                ));
            }
            return run(host, &root, profiles, id, &git).map(|ok| {
                if ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(4)
                }
            });
        }
        Command::Reconcile { id, .. } | Command::Cleanup { id } => {
            let (reconcile, clean) = match command {
                Command::Reconcile { cleanup, .. } => (true, *cleanup),
                _ => (false, true),
            };
            let preview = scripts::RecoveryPreview::prepare(host, &root, id, reconcile, clean)?;
            if cli.json {
                print_git_json(preview.review())?;
            } else {
                println!(
                    "{}",
                    presentation::safe(&service::recovery_text(preview.review()))
                );
            }
            if !cli.dry_run {
                if cli.yes
                    || !interactive(cli)
                    || !confirmed("Approve this script recovery? [y/N] ")?
                {
                    return Err(invalid(
                        "Script recovery requires a dedicated terminal review.",
                    ));
                }
                let result = preview.approve().execute(host)?;
                println!("{}", presentation::safe(&service::recovery_result(&result)));
                return Ok(ExitCode::from(if result.cleanup_error.is_some() {
                    4
                } else {
                    0
                }));
            }
        }
        Command::Add(draft) | Command::Edit(draft) => {
            let before = if matches!(command, Command::Edit(_)) {
                Some(find(host, &root, profiles, &draft.id)?)
            } else {
                None
            };
            edit(
                host,
                &root,
                before,
                Some(draft.declaration()),
                cli.dry_run,
                cli.yes && !cli.json,
            )?;
        }
        Command::Remove { id } => edit(
            host,
            &root,
            Some(find(host, &root, profiles, id)?),
            None,
            cli.dry_run,
            cli.yes && !cli.json,
        )?,
    }
    Ok(ExitCode::SUCCESS)
}
fn find(host: &HostContext, root: &Path, profiles: &[String], id: &str) -> Result<Declaration> {
    scripts::list(host, root, profiles)?
        .into_iter()
        .find(|s| s.declaration.id == id)
        .map(|s| s.declaration)
        .ok_or_else(|| invalid("Script not found."))
}
fn list(host: &HostContext, root: &Path, profiles: &[String], json: bool) -> Result<()> {
    let rows = scripts::list(host, root, profiles)?;
    if json {
        return print_git_json(&rows);
    }
    if rows.is_empty() {
        println!(
            "No scripts are set up for this repository. Open Scripts / Declared in Dort and choose Add declaration."
        );
    }
    for row in rows {
        println!(
            "{}  {}  {:?}",
            row.declaration.id,
            if !row.active {
                "Inactive"
            } else if row.declaration.policy == Policy::OnChange {
                "On-change"
            } else {
                "Manual"
            },
            row.declaration.source
        );
    }
    Ok(())
}
fn history(host: &HostContext, root: &Path, id: Option<&str>, json: bool) -> Result<()> {
    let rows = if let Some(id) = id {
        vec![
            scripts::history_attempt(host, root, id)?
                .ok_or_else(|| invalid(format!("No script attempt {id} was found in this repository. Run `dort scripts history` to see attempt IDs.")))?,
        ]
    } else {
        scripts::history(host, root)?
    };
    if json {
        return print_git_json(&rows);
    }
    if rows.is_empty() {
        println!(
            "No script runs recorded. Use `dort scripts list` to see the scripts you can review and run."
        );
    }
    for row in rows {
        println!(
            "{}  {:?}  {:?}  started {} (Unix time)",
            row.id, row.script, row.status, row.started
        );
        if row.reconciled_at.is_some() {
            println!("  Reconciled; no success recorded.");
        }
        if row.snapshot.is_some() && !row.snapshot_cleaned {
            println!("  Snapshot cleanup may be pending.");
        }
    }
    Ok(())
}
fn prepare(
    host: &HostContext,
    root: &Path,
    profiles: &[String],
    id: &str,
    git: &Git,
) -> Result<Preview> {
    Preview::prepare(
        host,
        root,
        profiles,
        id,
        git,
        &crate::environment::absolute_search_path(),
    )
}
fn show(preview: &Preview, json: bool) -> Result<()> {
    if json {
        return print_git_json(preview.review());
    }
    println!("{}", service::review_text(preview.review()));
    println!("Review only. No script has run.");
    Ok(())
}

fn edit(
    host: &HostContext,
    root: &Path,
    before: Option<Declaration>,
    after: Option<Declaration>,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    let preview = manifest_edit::Preview::prepare(
        host,
        root,
        &manifest_edit::Change::Script(Box::new(manifest_edit::ScriptChange { before, after })),
    )?;
    println!("{}", presentation::safe(&preview.human()));
    if !dry_run {
        if !yes {
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal()
                || !confirmed("Save this declaration change? [y/N] ")?
            {
                return Err(invalid("Declaration change not approved."));
            }
        }
        preview.approve().execute(host)?;
    }
    Ok(())
}
fn run(host: &HostContext, root: &Path, profiles: &[String], id: &str, _git: &Git) -> Result<bool> {
    let prepared = service::prepare(host, root, profiles, id)?;
    let review = match prepared {
        service::Preparation::Check(check) => {
            println!("{}", presentation::safe(&check.human()));
            if !confirmed("Check required tools? Package-manager configuration may run. [y/N] ")? {
                return Err(invalid("Tool check declined."));
            }
            check.approve().execute(host)?
        }
        service::Preparation::Run(review) => *review,
    };
    println!("{}", review.human());
    if !confirmed("Run this reviewed script? [y/N] ")? {
        return Err(invalid("Script run declined."));
    }
    let _signal = Cancellation::install()?;
    let result = review.approve().execute(host, cancelled)?;
    println!("{}", presentation::safe(&service::result_text(&result)));
    Ok(result.attempt.status == Status::Succeeded)
}
pub(super) fn cancelled() -> bool {
    CANCELLED.load(Ordering::Relaxed)
}
static CANCELLED: AtomicBool = AtomicBool::new(false);
extern "C" fn cancel(_: libc::c_int) {
    CANCELLED.store(true, Ordering::Relaxed);
}
pub(super) struct Cancellation(Vec<(libc::c_int, libc::sigaction)>);
impl Cancellation {
    pub(super) fn install() -> Result<Self> {
        CANCELLED.store(false, Ordering::Relaxed);
        let mut guard = Self(Vec::new());
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGQUIT] {
            let mut previous = std::mem::MaybeUninit::uninit();
            // Install a minimal async-signal-safe flag setter; restore on drop.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = cancel as *const () as libc::sighandler_t;
                libc::sigemptyset(&mut action.sa_mask);
                if libc::sigaction(signal, &action, previous.as_mut_ptr()) != 0 {
                    return Err(invalid("Could not install cancellation handler."));
                }
                guard.0.push((signal, previous.assume_init()));
            }
        }
        Ok(guard)
    }
}
impl Drop for Cancellation {
    fn drop(&mut self) {
        for (signal, prior) in &self.0 {
            unsafe {
                libc::sigaction(*signal, prior, std::ptr::null_mut());
            }
        }
    }
}
