use clap::{Parser, Subcommand, ValueEnum};
use dort_core::{Error, context::HostContext, local::LocalConfig, planner::Request};
use serde::Serialize;
use std::{path::PathBuf, process::ExitCode};

mod environment;
mod files;
mod git;
mod history;
mod manifest;
mod profiles;
mod recovery;
pub(crate) mod scripts;
mod secrets;
mod setup;
mod tools;

#[derive(Parser)]
#[command(
    version,
    about = "Git-native development environment manager for local files, tools and Git"
)]
struct Cli {
    /// Emit structured output; diagnostics remain on stderr.
    #[arg(long, global = true)]
    json: bool,
    /// Override the locally registered active repository.
    #[arg(long, global = true)]
    repo: Option<PathBuf>,
    /// Preview writes or package-manager queries without changes.
    #[arg(long, global = true)]
    dry_run: bool,
    /// Approve writes or package-manager queries without prompting.
    #[arg(long, global = true)]
    yes: bool,
    /// Optional extra ID guard for file deletion; must match the selected mapping.
    #[arg(long, global = true)]
    confirm_remove: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the interactive workbench.
    Tui,
    /// Create a local repository at a new path, or attach an existing one.
    Init { path: PathBuf },
    /// Clone into a new folder and register only after the manifest passes.
    Clone { source: String, path: PathBuf },
    /// Manage local repository registrations.
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    /// Preview, check, apply, or resume a repository environment.
    Environment {
        #[command(subcommand)]
        command: EnvironmentCommand,
    },
    /// List and save profiles for a repository.
    Profiles {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    /// Show active file links and blockers.
    Status {
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Preview linking active files.
    Plan {
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Show operation history across repositories.
    History {
        /// Show one event by its ID.
        id: Option<String>,
        /// Search actions, outcomes, repositories, paths or tool IDs.
        #[arg(long)]
        search: Option<String>,
        /// Show events linked to a saved copy ID.
        #[arg(long)]
        backup: Option<String>,
        /// Show all saved events.
        #[arg(long)]
        all: bool,
    },
    /// Compare or restore a saved version, or rebuild the saved copies list.
    Backups {
        #[command(subcommand)]
        command: BackupsCommand,
    },
    /// Preview or approve rollback of a file, pin or declaration operation.
    Rollback {
        repository_id: String,
        transaction_id: String,
    },
    /// Check local configuration and the state database.
    Doctor,
    /// Repair machine-local settings.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Discover and manage regular-file links.
    Files {
        #[command(subcommand)]
        command: FilesCommand,
    },
    /// Save and deploy files encrypted with age.
    Secrets {
        #[command(subcommand)]
        command: SecretsCommand,
    },
    /// Inspect operation records or recover an unfinished change.
    Recovery {
        #[command(subcommand)]
        command: RecoveryCommand,
    },
    /// Inspect Git or review incoming versions for pinned files.
    Git {
        #[command(subcommand)]
        command: GitCommand,
    },
    /// Manage declarations, check installed tools and install missing packages.
    Tools {
        #[command(subcommand)]
        command: ToolsCommand,
    },
    /// Review and manually run repository scripts.
    Scripts {
        #[arg(long = "profile")]
        profiles: Vec<String>,
        #[command(subcommand)]
        command: scripts::Command,
    },
    /// Check a manifest.
    Manifest {
        #[command(subcommand)]
        command: ManifestCommand,
    },
}

#[derive(Subcommand)]
enum RepoCommand {
    /// Switch pinned links to the checkout, then remove its local registration.
    Forget { path: PathBuf },
}

#[derive(Subcommand)]
enum SecretsCommand {
    /// Set up this host's age key and show its public recipient.
    Init,
    /// List the repository's public age recipients.
    Recipients {
        #[command(subcommand)]
        command: Option<RecipientsCommand>,
    },
    /// List secret IDs and local paths from dort.toml.
    List,
    /// Review and register a secret ID and local file path.
    Add { id: String, target: PathBuf },
    /// Review saving an encrypted copy of an existing local file.
    Import { id: String },
    /// Open a private editor and review saving the encrypted file.
    Edit { id: String },
    /// Review and deploy a private local copy.
    Deploy { id: String },
}

#[derive(Subcommand)]
enum RecipientsCommand {
    /// Add a public recipient, or add this host's public key when omitted.
    Add { recipient: Option<String> },
}

#[derive(Subcommand)]
enum EnvironmentCommand {
    /// Read-only files and tools plan. Does not run package managers.
    Plan {
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Review package-manager checks and print their results.
    Check(DeclaredToolsArgs),
    /// Check tools, then review and run the environment plan.
    Apply {
        #[command(flatten)]
        args: DeclaredToolsArgs,
        #[arg(long)]
        skip_scripts: bool,
    },
    /// Review and abandon the unfinished run without undoing effects.
    Abandon,
    /// Review the last run and continue only after checking completed work.
    Resume {
        #[command(flatten)]
        args: DeclaredToolsArgs,
        #[arg(long)]
        skip_scripts: bool,
    },
}

#[derive(Subcommand)]
enum ProfileCommand {
    /// List resolved profile choices and reasons.
    List {
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Save a local profile choice after review.
    Set { name: String, choice: ProfileChoice },
}

#[derive(Clone, Copy, ValueEnum)]
enum ProfileChoice {
    Defaults,
    On,
    Off,
}

#[derive(Subcommand)]
enum GitCommand {
    /// Review and fetch one branch into Dort's private inbox.
    Incoming {
        /// Configured remote, absolute local Git path, HTTPS URL or SSH remote.
        #[arg(long)]
        remote: Option<String>,
        /// Branch on the remote. Defaults to the upstream or current branch.
        #[arg(long)]
        branch: Option<String>,
    },
    /// Review and activate an exact fetched commit.
    Activate { commit: String },
    /// List previously used pinned commits and restore availability.
    Versions {
        /// List versions older than this full commit ID.
        #[arg(long)]
        before: Option<String>,
    },
    /// Review and restore a previously used pinned commit.
    RestoreVersion { full_commit_id: String },
    /// Review and permanently remove unused retained versions and fetched copies.
    CleanupVersions,
    /// Working-tree and index status, including untracked names.
    Status,
    /// Tracked diff. Untracked files are excluded.
    Diff {
        /// Compare the index to HEAD (also works before the first commit).
        #[arg(long)]
        staged: bool,
        /// Show patch content, with unsafe bytes escaped.
        #[arg(long)]
        patch: bool,
    },
}

#[derive(Subcommand)]
enum BackupsCommand {
    /// Compare a saved copy with the current original.
    Diff { id: String },
    /// Preview or approve restoring a saved copy.
    Restore { id: String },
    /// Rebuild the saved copies list without changing any saved files.
    Repair,
}

#[derive(Subcommand)]
enum RecoveryCommand {
    /// Preview or approve rollback of a file, pin or declaration operation.
    Rollback {
        repository_id: String,
        transaction_id: String,
    },
    /// Resume an intact repository setup. Never automatic.
    Resume {
        repository_id: String,
        transaction_id: String,
    },
    /// Abandon a repository setup. Keeps any published repository and registration.
    Abandon {
        repository_id: String,
        transaction_id: String,
    },
    /// Archive an unfinished or damaged operation record and keep current files.
    Resolve {
        repository_id: String,
        transaction_id: String,
        /// Exact operation ID, required with --yes.
        #[arg(long, value_name = "OPERATION_ID")]
        confirm_operation: Option<String>,
    },
    /// Resolve an interrupted generated file change without writing the destination.
    RecoverUpdate,
    /// Finish an interrupted conversion of a link mapping into a generated file.
    RecoverConversion,
    /// Keep current files and archive a pending generated operation.
    ArchiveGenerated {
        #[arg(value_enum)]
        kind: GeneratedOperation,
        /// Exact operation ID shown by --dry-run. Required to archive.
        #[arg(long)]
        confirm_operation: Option<String>,
    },
    /// List operation records and write blockers.
    List {
        /// Show all saved operation records.
        #[arg(long)]
        all: bool,
        /// Verify all saved operation records against the files on disk.
        #[arg(long)]
        verify: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum GeneratedOperation {
    Update,
    Conversion,
}

impl From<GeneratedOperation> for dort_core::generated::ArchiveKind {
    fn from(kind: GeneratedOperation) -> Self {
        match kind {
            GeneratedOperation::Update => Self::Update,
            GeneratedOperation::Conversion => Self::Conversion,
        }
    }
}

#[derive(Subcommand)]
enum ManifestCommand {
    /// Validate a manifest and profiles. Does not check installed tools.
    Check {
        /// Explicit manifest; otherwise use --repo or the active local repository.
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Add an optional profile for this check only.
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
}

#[derive(Subcommand)]
enum FilesCommand {
    /// Review moving an installed live link to the pinned version.
    Pin { id: String },
    /// Review switching a pinned link back to its live checkout source.
    Unpin { id: String },
    /// Review restoring a pinned link or rebuilding its saved copy from Git.
    RepairPin { id: String },
    /// Show pinned files, their active commit and any problems.
    Pins,
    /// Adopt one owned regular file into a new source and mapping.
    #[command(alias = "adopt")]
    Add {
        target: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        source: PathBuf,
        #[arg(long = "profile")]
        profiles: Vec<String>,
        /// Confirm adoption of a file that may contain a secret in plain text.
        #[arg(long)]
        confirm_plain_text: bool,
    },
    /// Link all changed active files as one recoverable operation.
    Apply {
        #[arg(long = "profile")]
        profiles: Vec<String>,
        /// Confirm one sensitive-looking destination by mapping ID. Repeat for each ID.
        #[arg(long = "confirm-sensitive-name", value_name = "ID")]
        confirm_sensitive_names: Vec<String>,
    },
    /// Remove a mapping and its source when no other mapping uses it.
    /// Keep leaves a regular local file; remove deletes the local file or link.
    #[command(alias = "unmanage")]
    Remove {
        id: String,
        #[arg(long, value_enum)]
        mode: RemovalMode,
        #[command(flatten)]
        drift: DriftArgs,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// List hidden files and .config entries. Does not read contents.
    Discover,
    /// Show active mappings without running tools.
    List {
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// List, show, create or edit repository template files.
    Templates {
        #[command(subcommand)]
        command: TemplateCommand,
    },
    /// Show rendered output and deployment status without writing files.
    PreviewGenerated { id: String },
    /// Show the declared local inputs and values for one generated file. No writes.
    LocalInputs { id: String },
    /// Set a non-secret value on this machine. Pass an empty string to set it empty.
    SetLocalInput {
        id: String,
        name: String,
        value: String,
    },
    /// Clear a local input value without changing its declaration or deploying the file.
    ClearLocalInput { id: String, name: String },
    /// Review and create one generated file at a missing Home destination.
    DeployGenerated {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Review turning one link mapping into a generated file at the same destination.
    ConvertGenerated {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Review new contents and permissions for an unchanged deployed generated file.
    UpdateGenerated {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Replace a locally changed tracked generated file and retain the local file.
    ReplaceGenerated {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Recreate a tracked generated file that was deleted locally.
    RecreateGenerated {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Review removing one generated mapping. The Home file, template file and record stay.
    DeleteGenerated { id: String },
    /// Preview only. No writes, approvals, backups or history records.
    Plan {
        #[arg(long = "profile", global = true)]
        profiles: Vec<String>,
        #[command(subcommand)]
        command: PlanCommand,
    },
}

#[derive(Subcommand)]
enum TemplateCommand {
    /// List template paths, mapping counts and edit access without reading source text.
    List,
    /// Show one template's source text without rendering it.
    Show { path: PathBuf },
    /// Review and create a .jinja file under templates/.
    Create {
        path: PathBuf,
        /// Read the proposed text from this local file.
        #[arg(long)]
        from: PathBuf,
    },
    /// Review and replace an existing .jinja file under templates/.
    Edit {
        path: PathBuf,
        /// Read the proposed text from this local file.
        #[arg(long)]
        from: PathBuf,
    },
    /// Review and delete a .jinja file that no mapping references.
    Delete { path: PathBuf },
}

#[derive(Subcommand)]
enum PlanCommand {
    /// Preview active link mappings.
    Apply,
    /// Preview adopting one regular file as a source, mapping and link.
    Adopt {
        /// Absolute or ~/ path; quote ~ when it must be expanded by Dort.
        target: PathBuf,
        #[arg(long)]
        id: String,
        /// New repository-relative source path; must not already exist.
        #[arg(long)]
        source: PathBuf,
    },
    /// Preview removing a mapping and its source when no other mapping uses it.
    Unmanage {
        id: String,
        /// Keep leaves a regular local file; remove deletes the local file or link.
        #[arg(long, value_enum)]
        mode: RemovalMode,
        #[command(flatten)]
        drift: DriftArgs,
        /// With --mode keep: also show how a changed local file differs from the repository copy.
        /// Prints file contents; text output only.
        #[arg(long)]
        diff: bool,
    },
}

/// How to resolve a Home path that is not the link Dort installed.
#[derive(clap::Args)]
struct DriftArgs {
    /// With --mode keep: leave the changed local file exactly as it is.
    #[arg(long, conflicts_with_all = ["use_source", "accept_drift"])]
    keep_local: bool,
    /// With --mode keep: back up what is there, then restore the repository copy.
    #[arg(long, conflicts_with = "accept_drift")]
    use_source: bool,
    /// With --mode remove: back up what is there, then delete it. Links are not followed.
    #[arg(long)]
    accept_drift: bool,
}

#[derive(clap::Args)]
struct DeclaredToolsArgs {
    /// Manifest to check; defaults to the selected repository's dort.toml.
    #[arg(long)]
    manifest: Option<PathBuf>,
    #[arg(long = "profile")]
    profiles: Vec<String>,
    /// Package-manager program for a declared tool in a nonstandard layout: TOOL=PATH.
    #[arg(long = "program", value_name = "TOOL=PATH")]
    programs: Vec<String>,
    /// Node executable for the repository's npm packages.
    #[arg(long = "npm-node", value_name = "PATH")]
    npm_node: Option<std::path::PathBuf>,
    /// npm CLI script: absolute PATH or legacy TOOL=PATH.
    #[arg(long = "npm-cli", value_name = "TOOL=PATH")]
    npm_clis: Vec<String>,
    /// Global package destination for a declared npm tool: TOOL=PATH.
    #[arg(long = "npm-prefix", value_name = "TOOL=PATH")]
    npm_prefixes: Vec<String>,
}

#[derive(clap::Args)]
struct InstalledToolsArgs {
    /// Optional manifest for repository-wide Node/npm settings.
    #[arg(long)]
    manifest: Option<PathBuf>,
    #[arg(long = "program", value_name = "TOOL=PATH")]
    programs: Vec<String>,
    #[arg(long = "npm-node", value_name = "PATH")]
    npm_node: Option<std::path::PathBuf>,
    #[arg(long = "npm-cli", value_name = "PATH")]
    npm_clis: Vec<String>,
    #[arg(long = "npm-prefix", value_name = "TOOL=PATH")]
    npm_prefixes: Vec<String>,
}
#[derive(Subcommand)]
enum ToolsCommand {
    /// List installed packages from detected package managers. Keeps only this result.
    Inspect(InstalledToolsArgs),
    /// Check declared tools using detected package managers.
    Check(DeclaredToolsArgs),
    /// Check declarations and install all eligible missing tools, one at a time.
    InstallMissing(DeclaredToolsArgs),
    /// Add a tool declaration to a registered repository. Does not install packages.
    Declare {
        /// Tool JSON fields: id, profiles, requires, install (provider/package/version).
        #[arg(long)]
        declaration: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Edit one existing tool declaration, keeping its ID and installed packages.
    Edit {
        #[arg(long)]
        declaration: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// Remove a tool declaration; leave installed packages untouched.
    Remove {
        id: String,
        #[arg(long = "profile")]
        profiles: Vec<String>,
    },
    /// List recent installation records or show one record with --id.
    Attempts {
        #[arg(long, conflicts_with_all = ["before", "all"])]
        id: Option<String>,
        /// List records older than this record ID.
        #[arg(long, conflicts_with = "all")]
        before: Option<String>,
        /// List all installation records.
        #[arg(long)]
        all: bool,
    },
    /// Check current package-manager settings and close an unchanged record. Does not retry or roll back.
    CloseAttempt {
        id: String,
        /// Package manager for a damaged record. Known records keep their original settings.
        #[arg(long, value_enum)]
        provider: Option<InstallationProvider>,
        #[arg(long)]
        npm_cli: Option<PathBuf>,
        #[arg(long)]
        prefix: Option<PathBuf>,
        /// Only needed when the original package-manager settings are damaged or missing.
        #[arg(long)]
        executable: Option<PathBuf>,
        #[arg(long = "search-dir")]
        search_dirs: Vec<PathBuf>,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum InstallationProvider {
    Npm,
    Brew,
}

#[derive(Clone, Copy, ValueEnum)]
enum RemovalMode {
    Keep,
    Remove,
}

fn repair_backups(cli: &Cli, host: &HostContext) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() || cli.dry_run {
        return Err(Error::Invalid(
            "Run `dort backups repair` without --repo or --dry-run.".into(),
        ));
    }
    let catalog = dort_core::backups::rebuild(host)?;
    if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "saved_copies": catalog.rows.len(), "unavailable": catalog.skipped, "stale": catalog.stale}),
            "could not encode saved copies report",
        )?;
    } else {
        println!(
            "Rebuilt the saved copies list. {} saved copies, {} unavailable.",
            catalog.rows.len(),
            catalog.skipped
        );
        if catalog.stale {
            println!("Some updates to the saved copies list are still pending.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    match execute(&cli) {
        Ok(code) => code,
        Err(error) => {
            let (code, kind) = match &error {
                Error::Io { .. } => (1, "io"),
                Error::Locked(_) => (3, "locked"),
                Error::Parse(_)
                | Error::Validation(_)
                | Error::Invalid(_)
                | Error::RecoveryRequired(_)
                | Error::NoRepository => (2, "validation"),
            };
            let message = error.to_string();
            if cli.json {
                eprintln!("{}", serde_json::json!({"error": message, "kind": kind}));
            } else {
                eprintln!("error: {message}");
            }
            ExitCode::from(code)
        }
    }
}

fn execute(cli: &Cli) -> dort_core::Result<ExitCode> {
    let command = cli.command.as_ref().unwrap_or(&Command::Tui);
    if matches!(command, Command::Tui) {
        if cli.json || cli.yes || cli.confirm_remove.is_some() || !interactive(cli) {
            return Err(Error::Invalid("TUI requires terminal stdin/stdout/stderr, without --json/--yes/--confirm-remove; use --help or an explicit CLI command".into()));
        }
        crate::tui::run(
            HostContext::from_env()?,
            cli.repo.clone(),
            cli.dry_run,
            crate::environment::launch_directory()?,
            crate::environment::resolve_git().map_err(|error| error.to_string()),
            crate::environment::terminal_appearance(),
            crate::environment::reduced_motion(),
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    let host = HostContext::from_env()?;
    if let Command::Tools { command } = command {
        return tools::tools_command(cli, &host, command);
    }
    match command {
        Command::Doctor => return doctor(cli, &host),
        Command::Config {
            command: ConfigCommand::Reset,
        } => return reset_config(cli, &host),
        Command::History {
            id,
            search,
            backup,
            all,
        } => {
            return history::list(
                cli,
                &host,
                id.as_deref(),
                search.as_deref(),
                backup.as_deref(),
                *all,
            );
        }
        _ => (),
    }
    // Read only; missing configuration uses defaults without creating directories.
    let local = LocalConfig::load(&host)?;
    if cli.repo.is_some()
        && matches!(
            command,
            Command::Rollback { .. }
                | Command::Recovery {
                    command: RecoveryCommand::Rollback { .. }
                        | RecoveryCommand::Resume { .. }
                        | RecoveryCommand::Abandon { .. }
                        | RecoveryCommand::Resolve { .. }
                }
        )
    {
        return Err(Error::Invalid(
            "recovery uses explicit repository and operation IDs; omit --repo".into(),
        ));
    }
    match command {
        Command::Tui
        | Command::Tools { .. }
        | Command::Doctor
        | Command::Config { .. }
        | Command::History { .. } => unreachable!(),
        Command::Init { path } => setup::init(cli, &host, path),
        Command::Clone { source, path } => setup::clone(cli, &host, source, path),
        Command::Repo {
            command: RepoCommand::Forget { path },
        } => setup::forget(cli, &host, path),
        Command::Environment { command } => environment::run(cli, &host, &local, command),
        Command::Profiles { command } => profiles::run(cli, &host, &local, command),
        Command::Status { profiles } | Command::Plan { profiles } => files::file_operation(
            cli,
            &host,
            &local,
            profiles,
            Request::Apply,
            false,
            files::FileConfirmation::None,
        ),
        Command::Rollback {
            repository_id,
            transaction_id,
        } => recovery::rollback(cli, &host, repository_id, transaction_id),
        Command::Backups {
            command: BackupsCommand::Repair,
        } => repair_backups(cli, &host),
        Command::Backups { command } => history::backup_version(cli, &host, command),
        Command::Recovery { command } => recovery::run(cli, &host, command),
        Command::Git { command } => git::run(cli, &host, &local, command),
        Command::Secrets { command } => secrets::secrets_command(cli, &host, &local, command),
        Command::Scripts { profiles, command } => {
            scripts::execute(cli, &host, &local, profiles, command)
        }
        Command::Files { command } => files::run(cli, &host, &local, command),
        Command::Manifest {
            command: ManifestCommand::Check { manifest, profiles },
        } => manifest::check(cli, &host, &local, manifest.as_deref(), profiles),
    }
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Save an unreadable local.toml privately and start with default settings.
    Reset,
}

fn doctor(cli: &Cli, host: &HostContext) -> dort_core::Result<ExitCode> {
    use crate::services::presentation::inline;
    let report = crate::services::doctor(host);
    let unhealthy = report.config_issue.is_some() || report.database_issue.is_some();
    if cli.json {
        print_json(&report)?;
    } else {
        println!("Dort: {}", report.mode);
        println!("Platform: {:?} / {:?}", host.platform, host.architecture);
        println!("Config: {}", inline(&host.config_dir.display().to_string()));
        println!("State: {}", inline(&host.state_dir.display().to_string()));
        if let Some(count) = report.registered_repositories {
            println!("Registered repositories: {count}");
        }
        for (label, issue) in [
            ("Local configuration", report.config_issue),
            ("State database", report.database_issue),
        ] {
            if let Some(issue) = issue {
                println!(
                    "{label}: unavailable ({})",
                    inline(&issue.path.display().to_string())
                );
                println!("  {}", issue.recommendation);
            } else {
                println!("{label}: OK");
            }
        }
    }
    Ok(if unhealthy {
        ExitCode::from(4)
    } else {
        ExitCode::SUCCESS
    })
}

fn reset_config(cli: &Cli, host: &HostContext) -> dort_core::Result<ExitCode> {
    use crate::services::{config_reset_review, presentation::inline};
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "Local configuration covers this machine. Omit --repo.".into(),
        ));
    }
    let preview = dort_core::local::repair::Preview::prepare(host)?;
    if !cli.json {
        print!("{}", config_reset_review(&preview));
    }
    if cli.dry_run {
        if cli.json {
            print_json(
                &serde_json::json!({"read_only": true, "source": preview.source(), "save_to": preview.saved()}),
            )?;
        }
    } else {
        approve(cli)?;
        let saved = preview.approve().execute(host)?;
        if cli.json {
            print_json(&serde_json::json!({"completed": true, "saved": saved}))?;
        } else {
            println!(
                "Local configuration reset. Original saved at {}",
                inline(&saved.display().to_string())
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn mutation_report(operation: &str, transaction: Option<String>) -> dort_core::Result<()> {
    print_git_json(
        &serde_json::json!({"schema":1,"operation":operation,"completed":true,"transaction_id":transaction}),
    )
}

fn interactive(cli: &Cli) -> bool {
    use std::io::IsTerminal;
    !cli.json
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal()
}
fn answer(prompt: &str) -> dort_core::Result<String> {
    use std::io::{BufRead, Read, Write};
    eprint!("{prompt}");
    std::io::stderr()
        .flush()
        .map_err(|_| Error::Invalid("could not present confirmation".into()))?;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(257)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| Error::Invalid("could not read confirmation".into()))?;
    if bytes.len() > 256 {
        return Err(Error::Invalid("confirmation too long".into()));
    }
    String::from_utf8(bytes)
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| Error::Invalid("invalid confirmation".into()))
}
fn confirmed(prompt: &str) -> dort_core::Result<bool> {
    Ok(matches!(
        answer(prompt)?.to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}
fn approve(cli: &Cli) -> dort_core::Result<()> {
    if cli.yes {
        return Ok(());
    }
    if !interactive(cli) {
        return Err(Error::Invalid(
            "write requires --yes in JSON/nonterminal mode; use --dry-run to preview".into(),
        ));
    }
    if !confirmed("Proceed with the reviewed changes? [y/N] ")? {
        return Err(Error::Invalid("write not approved".into()));
    }
    Ok(())
}
fn print_git_json(value: &impl Serialize) -> dort_core::Result<()> {
    print_ascii_json(value, "could not encode Git output")
}

fn print_ascii_json(value: &impl Serialize, encode_error: &str) -> dort_core::Result<()> {
    use std::fmt::Write;
    let json =
        serde_json::to_string_pretty(value).map_err(|_| Error::Invalid(encode_error.into()))?;
    let mut escaped = String::new();
    for character in json.chars() {
        if character >= '\u{7f}' {
            for unit in character.encode_utf16(&mut [0; 2]) {
                let _ = write!(escaped, "\\u{unit:04x}");
            }
        } else {
            escaped.push(character);
        }
    }
    println!("{escaped}");
    Ok(())
}

fn print_json(value: &impl Serialize) -> dort_core::Result<()> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|_| Error::Invalid("could not encode output".into()))?;
    println!("{json}");
    Ok(())
}
