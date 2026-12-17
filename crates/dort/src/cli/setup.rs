use super::{Cli, approve, print_git_json};
use crate::services::history::record;
use dort_core::context::HostContext;
use dort_core::history::Action;
use dort_core::{Error, bootstrap};
use std::path::Path;
use std::process::ExitCode;

pub(super) fn init(cli: &Cli, host: &HostContext, path: &Path) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "init uses its explicit path; omit --repo".into(),
        ));
    }
    let root = if path.is_absolute() {
        path.to_owned()
    } else {
        crate::services::resolve_root(path, &crate::environment::launch_directory()?, &host.home)
    };
    let git = crate::environment::resolve_git()?;
    let preview = crate::services::BootstrapPreview::prepare(host, &root, &git)?;
    let report = &preview.report;
    if cli.dry_run {
        print_git_json(&report)?;
    } else {
        if !cli.json {
            print_git_json(&report)?;
        }
        approve(cli)?;
        let approval = preview.approve()?;
        let tid = record(host, Action::RepositorySetup, Some(&root), vec![], || {
            approval.execute(host, |_| Ok(()))
        })?;
        print_git_json(
            &serde_json::json!({"schema":1,"operation":"init","completed":true,"repository":root,"transaction_id":tid}),
        )?;
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn clone(
    cli: &Cli,
    host: &HostContext,
    source: &str,
    path: &Path,
) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "clone uses its own destination; omit --repo".into(),
        ));
    }
    let path =
        crate::services::resolve_root(path, &crate::environment::launch_directory()?, &host.home);
    let preview =
        bootstrap::ClonePreview::prepare(host, source, &path, &crate::environment::resolve_git()?)?;
    if !cli.json {
        println!("{}", preview.human());
    }
    if cli.dry_run {
        if cli.json {
            print_git_json(&preview)?;
        }
    } else {
        approve(cli)?;
        let id = record(host, Action::RepositorySetup, Some(&path), vec![], || {
            preview.approve().execute(host)
        })?;
        print_git_json(
            &serde_json::json!({"operation":"clone", "repository":path, "repository_id":id}),
        )?;
    }
    Ok(ExitCode::SUCCESS)
}
