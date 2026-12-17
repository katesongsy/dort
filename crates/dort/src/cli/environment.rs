use super::tools::declared_tools;
use super::{Cli, EnvironmentCommand, approve, print_git_json};
use crate::services::history::{self, record};
use dort_core::context::HostContext;
use dort_core::history::Action;
use dort_core::local::LocalConfig;
use std::process::ExitCode;

pub(super) fn run(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &EnvironmentCommand,
) -> dort_core::Result<ExitCode> {
    let (profiles, apply, resume) = match command {
        EnvironmentCommand::Check(args) => {
            return declared_tools(cli, host, args, false, true);
        }
        EnvironmentCommand::Abandon => {
            let root = local.select_repository(cli.repo.as_deref())?;
            let preview = dort_core::environment::AbandonPreview::prepare(host, &root, None)?;
            if !cli.json {
                println!("{}", crate::services::presentation::safe(&preview.human()));
            }
            if cli.dry_run {
                if cli.json {
                    print_git_json(&preview)?;
                }
            } else {
                approve(cli)?;
                let run = record(host, Action::Recovery, Some(&root), vec![], || {
                    preview.approve().execute(host)
                })?;
                if cli.json {
                    print_git_json(&run)?;
                } else {
                    println!("{}", crate::services::presentation::safe(&run.human()));
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        EnvironmentCommand::Plan { profiles } => (profiles, None, false),
        EnvironmentCommand::Apply(args) => (&args.profiles, Some(args), false),
        EnvironmentCommand::Resume(args) => (&args.profiles, Some(args), true),
    };
    let root = local.select_repository(cli.repo.as_deref())?;
    if apply.is_some_and(|args| args.manifest.is_some()) {
        return Err(dort_core::Error::Invalid(
            "Environment commands use the registered repository. Omit --manifest.".into(),
        ));
    }
    let mut preview =
        dort_core::environment::Preview::prepare(host, &root, profiles, resume, None)?;
    if let Some(args) = apply
        && !cli.dry_run
        && preview.has_tools()
    {
        let review = super::tools::prepare_check(cli, host, args, true)?;
        let checked = super::tools::run_check(cli, host, review)?;
        preview = dort_core::environment::Preview::prepare(
            host,
            &root,
            profiles,
            resume,
            checked.environment.as_deref(),
        )?;
    }
    if !cli.json {
        print!("{}", crate::services::presentation::safe(&preview.human()));
    }
    let blocked = preview.blocked();
    if apply.is_none() || cli.dry_run || blocked {
        if cli.json {
            print_git_json(&preview.review())?;
        }
        return Ok(ExitCode::from(if blocked { 4 } else { 0 }));
    }
    approve(cli)?;
    let approval = preview.approve()?;
    let run = record(host, Action::EnvironmentRun, Some(&root), vec![], || {
        let run = approval.execute(host, |_| Ok(()), |_| Ok(()), |_, _| {})?;
        history::environment(&run);
        Ok(run)
    })?;
    if cli.json {
        print_git_json(&run)?;
    } else {
        println!("{}", crate::services::presentation::safe(&run.human()));
    }
    Ok(ExitCode::from(if run.complete() { 0 } else { 4 }))
}
