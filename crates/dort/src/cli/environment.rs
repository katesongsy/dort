use super::tools::declared_tools;
use super::{Cli, EnvironmentCommand, approve, confirmed, interactive, print_git_json};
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
    let (profiles, apply, resume, skip_scripts) = match command {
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
                    println!(
                        "Use `dort environment apply` to check tools and review a fresh plan."
                    );
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        EnvironmentCommand::Plan { profiles } => (profiles, None, false, false),
        EnvironmentCommand::Apply { args, skip_scripts } => {
            (&args.profiles, Some(args), false, *skip_scripts)
        }
        EnvironmentCommand::Resume { args, skip_scripts } => {
            (&args.profiles, Some(args), true, *skip_scripts)
        }
    };
    let root = local.select_repository(cli.repo.as_deref())?;
    if apply.is_some_and(|args| args.manifest.is_some()) {
        return Err(dort_core::Error::Invalid(
            "Environment commands use the registered repository. Omit --manifest.".into(),
        ));
    }
    let context = crate::environment::script_context();
    let mut resume = resume;
    loop {
        let mut preview = dort_core::environment::Preview::prepare_with_scripts(
            host,
            &root,
            profiles,
            resume,
            None,
            Some(&context),
        )?;
        if let Some(args) = apply
            && !cli.dry_run
            && preview.has_tools()
        {
            let review = super::tools::prepare_check(cli, host, args, true)?;
            let checked = super::tools::run_check(cli, host, review)?;
            preview = dort_core::environment::Preview::prepare_with_scripts(
                host,
                &root,
                profiles,
                resume,
                checked.environment.as_deref(),
                Some(&context),
            )?;
        }
        if !cli.json {
            print!("{}", crate::services::presentation::safe(&preview.human()));
            if preview.can_review_abandon() {
                if preview.blocked_by_unfinished_run() {
                    println!(
                        "Review the remaining steps with `dort --dry-run environment resume`."
                    );
                }
                print_abandon_hint();
            }
        }
        let blocked = preview.blocked();
        if apply.is_none() || cli.dry_run || blocked {
            if cli.json {
                print_git_json(&preview.review())?;
            }
            return Ok(ExitCode::from(if blocked || preview.scripts_blocked() {
                4
            } else {
                0
            }));
        }
        let script_review =
            preview.has_script_review() && !skip_scripts && !cli.yes && interactive(cli);
        let approval = if script_review {
            if !confirmed("Run this reviewed on-change script? [y/N] ")? {
                return Ok(ExitCode::from(4));
            }
            preview.approve_script()?
        } else {
            if preview.has_on_change_scripts() && (cli.yes || skip_scripts) && !cli.json {
                println!(
                    "Pending scripts need their own approval. Use `dort environment resume` in a terminal without `--yes` or `--skip-scripts` to review them."
                );
            }
            approve(cli)?;
            preview.approve()?
        };
        let _cancellation = if script_review {
            Some(super::scripts::Cancellation::install()?)
        } else {
            None
        };
        let run = record(host, Action::EnvironmentRun, Some(&root), vec![], || {
            let run = approval.execute_with_cancellation(
                host,
                |_| Ok(()),
                |_| Ok(()),
                |_, _| {},
                super::scripts::cancelled,
            )?;
            history::environment(&run);
            Ok(run)
        })?;
        if cli.json {
            print_git_json(&run)?;
        } else {
            println!("{}", crate::services::presentation::safe(&run.human()));
        }
        // Keep the workflow in the same interactive invocation, but prepare
        // the next review afresh after every prerequisite/script effect.
        if run.awaiting_script_review() && !skip_scripts && !cli.yes && interactive(cli) {
            resume = true;
            continue;
        }
        if !cli.json && run.unfinished() {
            if run.awaiting_script_review() {
                println!("Use `dort environment resume` in a terminal to review the next script.");
            } else {
                println!("Use `dort environment resume` to check and review the remaining steps.");
            }
            print_abandon_hint();
        }
        return Ok(ExitCode::from(if run.complete() { 0 } else { 4 }));
    }
}

fn print_abandon_hint() {
    println!(
        "To start over, review `dort --dry-run environment abandon`, then confirm with `dort environment abandon`. Dort does not undo changes already made."
    );
}
