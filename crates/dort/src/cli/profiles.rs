use super::{Cli, ProfileChoice, ProfileCommand, approve, mutation_report, print_git_json};
use crate::services::history::{self, record};
use dort_core::context::HostContext;
use dort_core::history::Action;
use dort_core::local::LocalConfig;
use std::process::ExitCode;

pub(super) fn run(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &ProfileCommand,
) -> dort_core::Result<ExitCode> {
    let root = local.select_repository(cli.repo.as_deref())?;
    match command {
        ProfileCommand::List { profiles } => {
            let (manifest, _) = dort_core::observation::read_manifest(&root.join("dort.toml"))?;
            let rows =
                local.profile_rows(&manifest.profiles, host.platform, Some(&root), profiles)?;
            if cli.json {
                print_git_json(&rows)?;
            } else {
                for row in rows {
                    println!("{}", row.label());
                }
            }
        }
        ProfileCommand::Set { name, choice } => {
            use dort_core::profiles::Choice;
            let choice = match choice {
                ProfileChoice::Defaults => Choice::Defaults,
                ProfileChoice::On => Choice::On,
                ProfileChoice::Off => Choice::Off,
            };
            let preview = dort_core::local::ProfilePreview::prepare(host, &root, name, choice)?;
            if !cli.json {
                println!("{}", preview.human());
            }
            if cli.dry_run {
                if cli.json {
                    print_git_json(&preview)?;
                }
            } else {
                approve(cli)?;
                record(
                    host,
                    Action::SettingsChange,
                    Some(&root),
                    history::id(name),
                    || preview.approve().execute(host),
                )?;
                mutation_report("profiles", None)?;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
