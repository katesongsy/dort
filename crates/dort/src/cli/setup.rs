use super::{Cli, approve, print_git_json};
use crate::services::history::record;
use dort_core::context::HostContext;
use dort_core::history::Action;
use dort_core::{Error, bootstrap, local::registry_edit};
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
    let preview = crate::services::BootstrapPreview::prepare(host, &root, &git).map_err(|error| {
        if matches!(error, Error::Parse(_) | Error::Validation(_))
            && dort_core::manifest_edit::RepairDraft::open(host, &root, &git).is_ok()
        {
            Error::Invalid(format!(
                "{error}\nOpen `dort tui`, choose Create or attach, and enter {root:?} to review a repair."
            ))
        } else {
            error
        }
    })?;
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

pub(super) fn forget(cli: &Cli, host: &HostContext, path: &Path) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "repo forget uses its explicit path; omit --repo".into(),
        ));
    }
    let path =
        crate::services::resolve_root(path, &crate::environment::launch_directory()?, &host.home);
    let preview =
        registry_edit::Preview::prepare(host, registry_edit::Change::Forget(path.clone()))?;
    if !cli.json {
        println!("{}", preview.human());
    }
    let mut report = serde_json::json!({
        "schema": 1,
        "operation": "forget",
        "completed": false,
        "review": preview.forget_review().expect("forget review"),
    });
    if !cli.dry_run {
        approve(cli)?;
        let approval = preview.approve();
        record(host, Action::SettingsChange, Some(&path), vec![], || {
            approval.execute(host)
        })?;
        report["completed"] = true.into();
        if !cli.json {
            println!("Forgot registration. The checkout remains at {path:?}.");
        }
    }
    if cli.json {
        print_git_json(&report)?;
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
