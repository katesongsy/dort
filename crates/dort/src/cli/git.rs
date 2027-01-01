use super::{Cli, GitCommand, approve, print_git_json};
use crate::services::history::{self, record};
use dort_core::Error;
use dort_core::context::HostContext;
use dort_core::git;
use dort_core::history::Action;
use dort_core::local::LocalConfig;
use std::process::ExitCode;

pub(super) fn run(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &GitCommand,
) -> dort_core::Result<ExitCode> {
    let root = local
        .select_repository(cli.repo.as_deref())
        .map_err(|error| match error {
            Error::Io { path, .. } => Error::Invalid(format!(
                "Git folder {path:?} could not be opened. Check the path and permissions."
            )),
            other => other,
        })?;
    match command {
        GitCommand::Incoming { remote, branch } => {
            let preview =
                crate::services::sync::fetch(host, &root, remote.as_deref(), branch.as_deref())?;
            let report = preview.review();
            if cli.dry_run {
                if cli.json {
                    print_git_json(&report)?;
                } else {
                    println!("{}", report.human());
                }
                return Ok(ExitCode::SUCCESS);
            }
            if !cli.json {
                println!("{}", report.human());
            }
            approve(cli)?;
            let incoming = record(host, Action::Sync, Some(&root), vec![], || {
                preview.approve().execute()
            })?;
            if cli.json {
                print_git_json(&incoming)?;
            } else {
                println!("{}", incoming.human());
            }
            if let dort_core::sync::Incoming::Available { review } = &incoming
                && !cli.json
            {
                println!(
                    "To review activation: dort git activate {}",
                    review.review().candidate
                );
            }
            if matches!(incoming, dort_core::sync::Incoming::NeedsAttention { .. }) {
                return Ok(ExitCode::from(4));
            }
        }
        GitCommand::Activate { commit } => {
            let candidate = dort_core::pins::CommitOid::parse(commit)?;
            let incoming = dort_core::sync::incoming(
                host,
                &root,
                &crate::environment::resolve_git()?,
                candidate,
            )?;
            match incoming {
                dort_core::sync::Incoming::Available { review } => {
                    return sync_change(cli, host, &root, *review);
                }
                other => {
                    if cli.json {
                        print_git_json(&other)?;
                    } else {
                        println!("{}", other.human());
                    }
                    if matches!(other, dort_core::sync::Incoming::NeedsAttention { .. }) {
                        return Ok(ExitCode::from(4));
                    }
                }
            }
        }
        GitCommand::Versions { before } => {
            let before = before
                .as_deref()
                .map(dort_core::pins::CommitOid::parse)
                .transpose()?;
            let versions = dort_core::sync::versions(host, &root, before.as_ref())?;
            if cli.json {
                print_git_json(&versions)?;
            } else {
                println!("{}", versions.human());
            }
        }
        GitCommand::RestoreVersion { full_commit_id } => {
            let commit = dort_core::pins::CommitOid::parse(full_commit_id)?;
            let preview = dort_core::sync::Preview::restore_version(host, &root, commit)?;
            return sync_change(cli, host, &root, preview);
        }
        GitCommand::CleanupVersions => {
            let preview = dort_core::sync::CleanupPreview::prepare(host, &root)?;
            if !cli.json {
                println!("{}", preview.review().human());
            }
            if cli.dry_run || preview.review().remove.is_empty() {
                if cli.json {
                    print_git_json(preview.review())?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            approve(cli)?;
            let approval = preview.approve().expect("review has copies to remove");
            let outcome = record(host, Action::Sync, Some(&root), vec![], || {
                let outcome = approval.execute()?;
                history::cleanup(&outcome);
                Ok(outcome)
            })?;
            if cli.json {
                print_git_json(&outcome)?;
            } else {
                println!("{}", outcome.human());
            }
            if outcome.failure.is_some() {
                return Ok(ExitCode::from(1));
            }
        }
        GitCommand::Status => {
            let report = git::Git::new(crate::environment::resolve_git()?)?.status(&root)?;
            if cli.json {
                print_git_json(&report)?;
            } else {
                for header in &report.branch {
                    println!("Branch: {header:?}");
                }
                for entry in &report.entries {
                    println!(
                        "{} {} {:?} (original: {:?})",
                        entry.kind,
                        entry.xy.as_deref().unwrap_or("?"),
                        entry.path,
                        entry.original_path
                    );
                }
                println!("Read-only Git status; {} entries.", report.entries.len());
            }
        }
        GitCommand::Diff { staged, patch } => {
            let report =
                git::Git::new(crate::environment::resolve_git()?)?.diff(&root, *staged, *patch)?;
            if cli.json {
                print_git_json(&report)?;
            } else {
                for entry in &report.entries {
                    println!(
                        "{} {} -> {} {:?}",
                        entry.change, entry.old_mode, entry.new_mode, entry.path
                    );
                }
                println!(
                    "Read-only Git diff; {} entries. Untracked contents excluded.",
                    report.entries.len()
                );
                if let Some(patch) = &report.patch {
                    println!("Explicit patch CONTENT (unsafe bytes escaped):\n{patch}");
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn sync_change(
    cli: &Cli,
    host: &HostContext,
    root: &std::path::Path,
    preview: dort_core::sync::Preview,
) -> dort_core::Result<ExitCode> {
    if !cli.json {
        println!("{}", preview.review().human());
    }
    if cli.dry_run {
        if cli.json {
            print_git_json(preview.review())?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    approve(cli)?;
    let applied = record(host, Action::Sync, Some(root), vec![], || {
        preview.approve().execute()
    })?;
    if cli.json {
        print_git_json(&applied)?;
    } else {
        use dort_core::sync::Action;
        let message = match applied.review.action {
            Action::Repair => format!("Repaired pin at {}.", applied.review.candidate),
            Action::SwitchToLive => "Switched to live.".into(),
            Action::RestoreVersion => {
                format!("Restored pinned version {}.", applied.review.candidate)
            }
            _ => format!("Pinned version {}.", applied.review.candidate),
        };
        if let Some(id) = applied.transaction_id {
            println!("{message} Operation: {id}");
        } else {
            println!("{message}");
        }
    }
    Ok(ExitCode::SUCCESS)
}
