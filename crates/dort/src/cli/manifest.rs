use super::{Cli, print_json};
use crate::services::presentation::inline;
use dort_core::Error;
use dort_core::context::HostContext;
use dort_core::local::LocalConfig;
use dort_core::repository_files::RepositoryFileCheck;
use std::path::Path;
use std::process::ExitCode;

pub(super) fn check(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    manifest: Option<&Path>,
    profiles: &[String],
) -> dort_core::Result<ExitCode> {
    if manifest.is_some() && cli.repo.is_some() {
        return Err(Error::Invalid(
            "choose either --manifest or --repo, not both".into(),
        ));
    }
    let path = if let Some(path) = manifest {
        path.to_owned()
    } else {
        local
            .select_repository(cli.repo.as_deref())?
            .join("dort.toml")
    };
    let report = crate::services::check_manifest(host, local, path, profiles)?;
    if cli.json {
        print_json(&report)?;
    } else {
        println!("Valid manifest: {}", report.manifest.display());
        println!(
            "Profiles: {}",
            report
                .active_profiles
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!(
            "Selected: {} tools, {} files",
            report.selected_tools, report.selected_files
        );
        for capability in &report.unsupported_capabilities {
            println!("Not covered here: {capability}");
        }
        if let Some(files) = &report.repository_files {
            print_repository_files(files);
        }
        println!("Read-only structural check; live files and installed tools were not inspected.");
    }
    Ok(ExitCode::SUCCESS)
}

fn print_repository_files(files: &RepositoryFileCheck) {
    let path = |path: &Path| inline(&path.to_string_lossy());
    if files.unreferenced.is_empty() {
        println!("Unreferenced files: none");
    } else {
        println!(
            "Unreferenced files: {} not named in dort.toml (left in place)",
            files.unreferenced.len()
        );
        for file in &files.unreferenced {
            println!("  {}", path(file));
        }
    }
    let folders: Vec<_> = files
        .folders
        .iter()
        .map(|folder| format!("{}/", path(folder)))
        .collect();
    println!(
        "Checked folders: {}",
        if folders.is_empty() {
            "none found".into()
        } else {
            folders.join(", ")
        }
    );
    for warning in &files.incomplete {
        println!("Incomplete scan: {}", inline(warning));
    }
}
