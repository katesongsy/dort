use super::{
    Cli, DeclaredToolsArgs, InstallationProvider, InstalledToolsArgs, ToolsCommand, approve,
    confirmed, interactive, mutation_report, print_git_json,
};
use crate::services::history::{self, record};
use dort_core::Error;
use dort_core::context::HostContext;
use dort_core::history::{Action, Item};
use dort_core::local::LocalConfig;
use dort_core::state::WriterLock;
use std::process::ExitCode;

use crate::services::declared_tools::{CheckPreview, Checked, Input, Status};

pub(super) fn prepare_check(
    cli: &Cli,
    host: &HostContext,
    args: &DeclaredToolsArgs,
    environment: bool,
) -> dort_core::Result<CheckPreview> {
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Tool checks and installation do not use --confirm-remove".into(),
        ));
    }
    if environment && args.manifest.is_some() {
        return Err(Error::Invalid(
            "Environment check uses the selected registered repository. Omit --manifest.".into(),
        ));
    }
    let launch = crate::environment::launch_directory()?;
    let manifest = match &args.manifest {
        Some(path) => crate::services::resolve_root(path, &launch, &host.home),
        None => {
            let local = LocalConfig::load(host)?;
            let explicit = cli
                .repo
                .as_ref()
                .map(|p| crate::services::resolve_root(p, &launch, &host.home));
            crate::services::declared_tools::manifest(
                &local.select_repository(explicit.as_deref())?,
            )
        }
    };
    if environment
        && !LocalConfig::load(host)?
            .repositories
            .values()
            .any(|r| r.root.join("dort.toml") == manifest)
    {
        return Err(Error::Invalid(
            "Environment check needs a registered repository.".into(),
        ));
    }
    let detection = crate::environment::inspection_inputs().with_settings_and_node(
        host,
        Some(&manifest),
        &args.programs,
        &args.npm_clis,
        &args.npm_prefixes,
        args.npm_node.as_deref(),
    )?;
    let preview = Input {
        manifest,
        profiles: args.profiles.clone(),
        detection,
    }
    .prepare(host)?;
    let preview = if environment {
        preview.for_environment()
    } else {
        preview
    };
    Ok(preview)
}

pub(super) fn run_check(
    cli: &Cli,
    host: &HostContext,
    preview: CheckPreview,
) -> dort_core::Result<Checked> {
    if !cli.yes && !interactive(cli) {
        return Err(Error::Invalid("The tool check needs approval. Review it in a terminal or pass --yes to approve. Use --dry-run to review without running package managers.".into()));
    }
    if !cli.json {
        print!(
            "{}",
            crate::services::presentation::check_review(&preview.review())
        );
    }
    if !cli.yes
        && !confirmed(
            "Check declared tools? Package-manager configuration and plugins may run. [y/N] ",
        )?
    {
        return Err(Error::Invalid("The tool check was not approved. Run the command again when you are ready to review it.".into()));
    }
    preview.approve().check(host)
}

pub(super) fn declared_tools(
    cli: &Cli,
    host: &HostContext,
    args: &DeclaredToolsArgs,
    install_missing: bool,
    environment: bool,
) -> dort_core::Result<ExitCode> {
    let preview = prepare_check(cli, host, args, environment)?;
    let script_plan = |checked: Option<&dort_core::environment::Check>| -> dort_core::Result<Option<dort_core::environment::Preview>> {
        if !environment { return Ok(None); }
        let local = LocalConfig::load(host)?;
        let launch = crate::environment::launch_directory()?;
        let explicit = cli.repo.as_ref().map(|p| crate::services::resolve_root(p, &launch, &host.home));
        let root = local.select_repository(explicit.as_deref())?;
        let (manifest, _) = dort_core::observation::read_manifest(&root.join("dort.toml"))?;
        if manifest.scripts.is_empty() { return Ok(None); }
        Ok(Some(dort_core::environment::Preview::prepare_with_scripts(host, &root, &args.profiles, false, checked, Some(&crate::environment::script_context()))?))
    };
    if cli.dry_run {
        let scripts = script_plan(None)?;
        if cli.json {
            let mut report = serde_json::json!({"check_review":preview.review(), "install_missing":install_missing, "preview_only":true});
            if let Some(plan) = &scripts {
                report["scripts"] = serde_json::to_value(plan.script_rows())
                    .map_err(|_| Error::Invalid("Could not encode script status.".into()))?;
            }
            print_git_json(&report)?;
        } else {
            print!(
                "{}",
                crate::services::presentation::check_review(&preview.review())
            );
            if let Some(plan) = &scripts {
                println!(
                    "{}",
                    crate::services::presentation::safe(&plan.script_summary())
                );
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let checked = run_check(cli, host, preview)?;
    let scripts = script_plan(checked.environment.as_deref())?;
    let statuses: Vec<_> = checked.reconciliation.plan.rows.iter().map(|r|
        serde_json::json!({"tool":r.id, "status":crate::services::declared_tools::status(r)})
    ).collect();
    if !cli.json {
        for row in &checked.reconciliation.plan.rows {
            println!(
                "{}: {}",
                crate::services::presentation::inline(&row.id),
                crate::services::declared_tools::status(row).label()
            );
        }
        if let Some(plan) = &scripts {
            println!(
                "{}",
                crate::services::presentation::safe(&plan.script_summary())
            );
        }
    }
    let complete = checked
        .reconciliation
        .plan
        .rows
        .iter()
        .all(|r| crate::services::declared_tools::status(r) == Status::Installed);
    let mut exit = if !checked.available() {
        1
    } else if complete || environment {
        0
    } else {
        4
    };
    if install_missing {
        let preview = checked.prepare_missing(host)?;
        if !cli.json {
            print!(
                "{}",
                crate::services::presentation::install_review(&preview.review())
            );
        }
        if preview.is_empty() {
            if cli.json {
                print_git_json(
                    &serde_json::json!({"check":checked, "statuses":statuses, "installation_review":preview.review(), "installation":null}),
                )?;
            }
        } else {
            if !cli.yes
                && !confirmed(
                    "Install the displayed missing tools? If an install fails, Dort does not undo changes already made. [y/N] ",
                )?
            {
                return Err(Error::Invalid("Installation was not approved. Approved checks may already have changed package-manager caches.".into()));
            }
            let deferred = preview.deferred.len();
            let approval = preview.approve()?;
            let lock = WriterLock::acquire(host)?;
            let manifest = approval.scope().0.to_owned();
            let items = approval
                .tools()
                .into_iter()
                .map(|id| Item::Id(id.into()))
                .collect();
            let installed = record(host, Action::ToolInstall, manifest.parent(), items, || {
                let result = approval.execute(host, &lock, |_, _| {});
                history::installed(&result);
                Ok(result)
            })?;
            exit = if !installed.succeeded() {
                1
            } else if deferred > 0
                || checked.reconciliation.plan.rows.iter().any(|r| {
                    !matches!(
                        crate::services::declared_tools::status(r),
                        Status::Installed | Status::Missing
                    )
                })
            {
                4
            } else {
                0
            };
            if cli.json {
                print_git_json(
                    &serde_json::json!({"before_installation":{"check":checked, "statuses":statuses}, "installation":installed}),
                )?;
            } else {
                print!(
                    "{}",
                    crate::services::presentation::installed_result(&installed)
                );
            }
        }
    } else if cli.json {
        let mut report = serde_json::json!({"check":checked, "statuses":statuses});
        if let Some(plan) = &scripts {
            report["scripts"] = serde_json::to_value(plan.script_rows())
                .map_err(|_| Error::Invalid("Could not encode script status.".into()))?;
        }
        print_git_json(&report)?;
    }
    Ok(ExitCode::from(exit))
}

fn installed_tools(
    cli: &Cli,
    host: &HostContext,
    args: &InstalledToolsArgs,
) -> dort_core::Result<ExitCode> {
    use crate::services::{installed_tools, presentation};
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Inspection does not use --confirm-remove.".into(),
        ));
    }
    let launch = crate::environment::launch_directory()?;
    let explicit = cli
        .repo
        .as_ref()
        .map(|p| crate::services::resolve_root(p, &launch, &host.home));
    let manifest = args
        .manifest
        .as_ref()
        .map(|p| crate::services::resolve_root(p, &launch, &host.home))
        .or_else(|| {
            LocalConfig::load(host)
                .ok()?
                .select_repository(explicit.as_deref())
                .ok()
                .map(|r| r.join("dort.toml"))
        });
    let mut input = crate::environment::inspection_inputs();
    if !args.programs.is_empty()
        || !args.npm_clis.is_empty()
        || !args.npm_prefixes.is_empty()
        || args.npm_node.is_some()
    {
        input = input.with_settings_and_node(
            host,
            manifest.as_deref(),
            &args.programs,
            &args.npm_clis,
            &args.npm_prefixes,
            args.npm_node.as_deref(),
        )?;
    }
    let preview = installed_tools::prepare_for_repository(host, input, manifest.as_deref())?;
    if cli.dry_run {
        if cli.json {
            print_git_json(
                &serde_json::json!({"inspection_review":preview.review(), "preview_only":true}),
            )?;
        } else {
            print!("{}", presentation::installed_review(&preview.review()));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !preview.is_empty() {
        if !cli.yes && !interactive(cli) {
            return Err(Error::Invalid("The installed package check needs approval. Review it in a terminal or pass --yes to approve. Use --dry-run to review without running package managers.".into()));
        }
        if !cli.json {
            print!("{}", presentation::installed_review(&preview.review()));
        }
        if !cli.yes
            && !confirmed(
                "Inspect installed tools? Package-manager configuration/plugins may run. [y/N] ",
            )?
        {
            return Err(Error::Invalid("Inspection was not approved.".into()));
        }
    }
    let current = preview.approve().inspect()?;
    if cli.json {
        print_git_json(&current)?;
    } else {
        print!("{}", presentation::installed(&current));
    }
    Ok(ExitCode::from(if current.available() { 0 } else { 1 }))
}

pub(super) fn tools_command(
    cli: &Cli,
    host: &HostContext,
    command: &ToolsCommand,
) -> dort_core::Result<ExitCode> {
    match command {
        ToolsCommand::Inspect(args) => return installed_tools(cli, host, args),
        ToolsCommand::Check(args) => return declared_tools(cli, host, args, false, false),
        ToolsCommand::InstallMissing(args) => return declared_tools(cli, host, args, true, false),
        _ => (),
    }
    if matches!(
        command,
        ToolsCommand::Declare { .. } | ToolsCommand::Edit { .. } | ToolsCommand::Remove { .. }
    ) {
        if cli.confirm_remove.is_some() {
            return Err(Error::Invalid(
                "declaration changes use ordinary approval; omit --confirm-remove".into(),
            ));
        }
        let local = LocalConfig::load(host)?;
        let repository = local.select_repository(cli.repo.as_deref())?;
        let preview = match command {
            ToolsCommand::Declare {
                declaration,
                profiles,
            }
            | ToolsCommand::Edit {
                declaration,
                profiles,
            } => {
                let mut request = crate::services::declaration::Request::parse(declaration)?;
                if matches!(command, ToolsCommand::Edit { .. }) {
                    request.change = Some(dort_core::tools::declaration::Change::Edit);
                }
                request.prepare(host, &repository, profiles)?
            }
            ToolsCommand::Remove { id, profiles } => {
                crate::services::declaration::prepare_remove(host, &repository, profiles, id)?
            }
            _ => unreachable!(),
        };
        if cli.dry_run {
            if cli.json {
                print_git_json(&preview)?;
            } else {
                print!(
                    "{}",
                    crate::services::presentation::safe(&crate::services::declaration::report(
                        &preview
                    ))
                );
            }
        } else {
            if !cli.json {
                print!(
                    "{}",
                    crate::services::presentation::safe(&crate::services::declaration::report(
                        &preview
                    ))
                );
            }
            approve(cli)?;
            let approval = dort_core::tools::declaration::Approval::from_preview(preview)?;
            let lock = WriterLock::acquire(host)?;
            let tx = record(
                host,
                Action::ToolDeclaration,
                Some(&repository),
                vec![],
                || {
                    let tx =
                        dort_core::tools::declaration::execute(host, &lock, approval, |_| Ok(()))?;
                    if tx.is_none() {
                        dort_core::history::unchanged();
                    }
                    Ok(tx)
                },
            )?;
            if cli.json {
                mutation_report(
                    match command {
                        ToolsCommand::Edit { .. } => "edit-tool",
                        ToolsCommand::Remove { .. } => "remove-tool",
                        _ => "declare-tool",
                    },
                    tx,
                )?;
            } else {
                println!(
                    "{}",
                    if tx.is_some() {
                        "Declaration saved."
                    } else {
                        "No changes were needed."
                    }
                );
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if cli.repo.is_some() || cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "This Tools command does not accept --repo or --confirm-remove. Run it without those options.".into(),
        ));
    }
    if let ToolsCommand::Attempts { id, before, all } = command {
        use dort_core::tools::install;
        if let Some(id) = id {
            let attempt = install::attempt(host, id)?;
            if cli.json {
                print_git_json(&attempt)?;
            } else {
                print!("{}", crate::services::presentation::attempt(&attempt));
            }
            return Ok(ExitCode::SUCCESS);
        }
        let (attempts, next) = if *all {
            (install::diagnose(host)?, None)
        } else {
            let page = install::attempt_page(host, before.as_deref())?;
            (page.rows, page.next)
        };
        if cli.json {
            print_git_json(&attempts)?;
        } else if attempts.is_empty() {
            println!("No installation records.");
        } else {
            for attempt in &attempts {
                print!("{}", crate::services::presentation::attempt(attempt));
            }
            if let Some(id) = next {
                println!("Older records: dort tools attempts --before {id}");
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let ToolsCommand::CloseAttempt {
        id,
        executable,
        search_dirs,
        provider,
        npm_cli,
        prefix,
    } = command
    {
        let npm_binding = if matches!(provider, Some(InstallationProvider::Npm)) {
            Some(dort_core::tools::inspection::NpmBinding {
                runtime_tool: String::new(),
                node: executable.clone().ok_or_else(|| {
                    Error::Invalid("npm fallback requires --executable Node".into())
                })?,
                npm_cli: npm_cli
                    .clone()
                    .ok_or_else(|| Error::Invalid("npm fallback requires --npm-cli".into()))?,
                prefix: prefix
                    .clone()
                    .ok_or_else(|| Error::Invalid("npm fallback requires --prefix".into()))?,
            })
        } else {
            if npm_cli.is_some()
                || (prefix.is_some() && !matches!(provider, Some(InstallationProvider::Brew)))
            {
                return Err(Error::Invalid(
                    "--npm-cli needs --provider npm; --prefix needs npm or brew".into(),
                ));
            }
            None
        };
        let preview = dort_core::tools::install::prepare_close(
            host,
            dort_core::tools::install::CloseRequest {
                id: id.clone(),
                executable: executable.clone(),
                search_dirs: search_dirs.clone(),
                npm_binding,
                brew_prefix: if matches!(provider, Some(InstallationProvider::Brew)) {
                    Some(prefix.clone().ok_or_else(|| {
                        Error::Invalid("Homebrew fallback requires --prefix".into())
                    })?)
                } else {
                    None
                },
            },
        )?;
        if cli.dry_run && cli.json {
            print_git_json(&preview.review())?;
        } else if !cli.json {
            print!(
                "{}",
                crate::services::presentation::close_review(&preview.review())
            );
        }
        if !cli.dry_run {
            approve(cli)?;
            let lock = WriterLock::acquire(host)?;
            let attempt = record(host, Action::ToolRecovery, None, history::id(id), || {
                dort_core::tools::install::close(host, &lock, preview.approve())
            })?;
            if cli.json {
                print_git_json(&attempt)?;
            } else {
                print!("{}", crate::services::presentation::attempt(&attempt));
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    unreachable!("all Tools commands are handled above")
}
