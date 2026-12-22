//! Shared terminal script review and management workflow.
use super::{Cli, answer, confirmed, interactive, print_git_json};
use crate::services::{declared_tools, presentation};
use clap::{Args, Subcommand, ValueEnum};
use dort_core::{
    Error, Result,
    context::HostContext,
    git::Git,
    local::LocalConfig,
    manifest_edit,
    scripts::{self, Declaration, Interpreter, Policy, Preview, Status},
    state::WriterLock,
};
use std::{
    collections::BTreeMap,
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
        println!("No scripts declared.");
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
    let mut rows = scripts::history(host, root)?;
    if let Some(id) = id {
        rows.retain(|r| r.id == id);
        if rows.is_empty() {
            return Err(invalid("Attempt not found."));
        }
    }
    if json {
        return print_git_json(&rows);
    }
    for row in rows {
        println!(
            "{}  {:?}  {:?}  started {} (Unix time)",
            row.id, row.script, row.status, row.started
        );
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
    human_review(preview);
    println!("Review only. No script has run.");
    Ok(())
}
fn human_review(preview: &Preview) {
    let review = preview.review();
    let requires = &review.declaration.requires;
    println!(
        "{}",
        presentation::safe(&format!(
            "Repository: {:?}\nScript: {:?}\nRevision: {:?}\nDirty source: {}\nInterpreter: {:?}\nArguments: {:?}\nTimeout: {}s\nSource SHA-256: {}\nPATH: {:?}\nRequired tools: {:?}\nRequired files: {:?}",
            review.repository,
            review.declaration.id,
            review.revision,
            review.dirty_source,
            review.interpreter,
            review.declaration.args,
            review.declaration.timeout_seconds,
            review.source_sha256,
            review.search_dirs,
            requires,
            review.declaration.requires_files
        ))
    );
    for entry in &review.required_files {
        println!(
            "{}",
            presentation::safe(&format!(
                "Verified file: {:?}; SHA-256: {:?}",
                entry.path, entry.sha256
            ))
        );
    }
    println!(
        "Working directory: private script snapshot.\n{}\n\n--- Source ---",
        scripts::WARNING
    );
    // Preserve line boundaries; escape all non-ASCII and control characters.
    for line in review.source_text.split('\n') {
        println!(
            "{}",
            line.chars()
                .flat_map(|c| if c == '\t' {
                    vec!['\\', 't']
                } else if c.is_ascii_graphic() || c == ' ' {
                    vec![c]
                } else {
                    c.escape_default().collect()
                })
                .collect::<String>()
        );
    }
    println!("--- End source ---");
    for input in &review.inputs {
        println!(
            "--- Input {:?} SHA-256 {} (dirty: {}) ---",
            input.path, input.sha256, input.dirty
        );
        println!("{}", presentation::safe(&input.text));
        println!("--- End input ---");
    }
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
fn run(host: &HostContext, root: &Path, profiles: &[String], id: &str, git: &Git) -> Result<bool> {
    if rustix::process::geteuid().as_raw() == 0 {
        return Err(invalid("Run Dort as a normal user, not root."));
    }
    let preview = prepare(host, root, profiles, id, git)?;
    let requires = preview.review().declaration.requires.clone();
    let mut tool_check = None;
    // Review provider commands separately. Nothing runs during dry run.
    if !requires.is_empty() {
        let input = declared_tools::Input {
            manifest: root.join("dort.toml"),
            profiles: profiles.to_vec(),
            detection: crate::environment::inspection_inputs(),
        };
        let check = input.prepare_for_tools(host, false)?;
        print!("{}", presentation::check_review(&check.review()));
        if !confirmed("Check required tools? Package-manager configuration may run. [y/N] ")? {
            return Err(invalid("Tool check declined."));
        }
        let reviewed = serde_json::to_vec(&check.review())
            .map_err(|_| invalid("Could not encode tool review."))?;
        tool_check = Some((input, reviewed));
    }
    let observe_tools =
        |input: &declared_tools::Input, reviewed: &[u8]| -> Result<scripts::ToolFacts> {
            let check = input.prepare_for_tools(host, false)?;
            let current = serde_json::to_vec(&check.review())
                .map_err(|_| invalid("Could not encode tool review."))?;
            if current != reviewed {
                return Err(invalid("Package-manager review changed. Review it again."));
            }
            let checked = check.approve().check(host)?;
            let facts = scripts::verified_tool_facts(&checked.reconciliation.plan.rows);
            if let Some(id) = requires.iter().find(|id| !facts.contains_key(*id)) {
                return Err(invalid(format!(
                    "Required tool {id} is not verified as installed."
                )));
            }
            Ok(facts)
        };
    let facts = match &tool_check {
        Some((input, reviewed)) => observe_tools(input, reviewed)?,
        None => BTreeMap::new(),
    };
    let after = scripts::predecessor_evidence(host, root, &preview.review().declaration)?;
    human_review(&preview);
    if preview.review().declaration.policy == Policy::OnChange {
        println!(
            "Explicit rerun of an on-change script. Change fingerprint: {}",
            preview.change_fingerprint(&facts, &after)?
        );
    }
    if !confirmed("Run this reviewed script? [y/N] ")? {
        return Err(invalid("Script run declined."));
    }
    let lock = WriterLock::acquire(host)?;
    if let Some((input, reviewed)) = &tool_check
        && observe_tools(input, reviewed)? != facts
    {
        return Err(invalid("Required tools changed. Review again."));
    }
    if scripts::predecessor_evidence(host, root, &preview.review().declaration)? != after {
        return Err(invalid("Required script evidence changed. Review again."));
    }
    let _signal = Cancellation::install()?;
    let result = preview.approve().execute_with_evidence(
        host,
        git,
        &lock,
        scripts::ExecutionEvidence {
            tools: &facts,
            after: &after,
            environment_run: None,
        },
        cancelled,
    )?;
    println!(
        "Attempt {}: {:?} (exit code: {:?}, signal: {:?})",
        result.attempt.id, result.attempt.status, result.attempt.exit_code, result.attempt.signal
    );
    if !result.stdout.is_empty() {
        println!("stdout:\n{}", result.stdout);
    }
    if !result.stderr.is_empty() {
        println!("stderr:\n{}", result.stderr);
    }
    if result.attempt.stdout_truncated || result.attempt.stderr_truncated {
        println!("Output truncated to 64 KiB per stream.");
    }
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
/// Foreground menu reached from the TUI. Both interfaces use the same review.
pub(crate) fn menu(host: &HostContext, root: &Path, dry_run: bool) -> Result<()> {
    let profiles = Vec::new();
    let git = Git::new(crate::environment::resolve_git()?)?;
    loop {
        list(host, root, &profiles, false)?;
        println!("Scripts: [s]how [r]un [a]dd [e]dit [d] remove declaration [h]istory [q]uit");
        let choice = answer("Action: ")?;
        if choice.is_empty() || choice == "q" {
            return Ok(());
        }
        let action = (|| -> Result<()> {
            if choice == "h" {
                return history(host, root, None, false);
            }
            let id = answer("Script ID: ")?;
            match choice.as_str() {
                "s" => show(&prepare(host, root, &profiles, &id, &git)?, false),
                "r" if !dry_run => run(host, root, &profiles, &id, &git).map(|_| ()),
                "r" => show(&prepare(host, root, &profiles, &id, &git)?, false),
                "a" | "e" => {
                    let before = if choice == "e" {
                        Some(find(host, root, &profiles, &id)?)
                    } else {
                        None
                    };
                    let source = answer("Source under scripts/: ")?;
                    let interpreter = match answer("Interpreter [sh/bash, default sh]: ")?.as_str()
                    {
                        "" | "sh" => Interpreter::Sh,
                        "bash" => Interpreter::Bash,
                        _ => return Err(invalid("Choose sh or bash.")),
                    };
                    let description = answer("Description (optional): ")?;
                    let split =
                        |s: String| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
                    let mut selected = split(answer("Profiles (space-separated, default base): ")?);
                    if selected.is_empty() {
                        selected.push("base".into());
                    }
                    let requires = split(answer("Required tool IDs (space-separated): ")?);
                    let requires_files = split(answer("Required file IDs (space-separated): ")?);
                    let args = answer("Literal arguments as JSON array (blank for []): ")?;
                    let args = if args.is_empty() {
                        vec![]
                    } else {
                        serde_json::from_str(&args)
                            .map_err(|_| invalid("Enter a JSON array of strings."))?
                    };
                    let policy =
                        match answer("Policy [manual/on-change, default manual]: ")?.as_str() {
                            "" | "manual" => Policy::Manual,
                            "on-change" => Policy::OnChange,
                            _ => return Err(invalid("Choose manual or on-change.")),
                        };
                    let input_text = answer("Input paths as JSON array (blank for []): ")?;
                    let inputs = if input_text.is_empty() {
                        vec![]
                    } else {
                        serde_json::from_str(&input_text)
                            .map_err(|_| invalid("Enter a JSON array of paths."))?
                    };
                    let after = split(answer("After script IDs (space-separated): ")?);
                    let timeout = answer("Timeout seconds (default 300): ")?;
                    let timeout_seconds = if timeout.is_empty() {
                        300
                    } else {
                        timeout
                            .parse()
                            .map_err(|_| invalid("Enter seconds as a number."))?
                    };
                    edit(
                        host,
                        root,
                        before,
                        Some(Declaration {
                            id,
                            source: source.into(),
                            description: (!description.is_empty()).then_some(description),
                            interpreter,
                            profiles: selected,
                            requires,
                            requires_files,
                            args,
                            inputs,
                            after,
                            policy,
                            timeout_seconds,
                        }),
                        dry_run,
                        false,
                    )
                }
                "d" => edit(
                    host,
                    root,
                    Some(find(host, root, &profiles, &id)?),
                    None,
                    dry_run,
                    false,
                ),
                _ => Err(invalid("Choose an action from the menu.")),
            }
        })();
        if let Err(error) = action {
            println!("{}", presentation::inline(&error.to_string()));
        }
        let _ = answer("Press Enter to continue.")?;
    }
}
