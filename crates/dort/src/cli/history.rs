use super::{Cli, print_ascii_json};
use crate::services::{
    history::{Snapshot, item_label},
    presentation::inline,
};
use dort_core::{Error, Result, backups, context::HostContext};
use std::process::ExitCode;

fn require_host_scope(cli: &Cli) -> Result<()> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "History covers all local repositories. Omit --repo.".into(),
        ));
    }
    Ok(())
}

pub(super) fn rebuild_backups(cli: &Cli, host: &HostContext) -> Result<ExitCode> {
    require_host_scope(cli)?;
    if cli.dry_run {
        return Err(Error::Invalid(
            "Omit --dry-run to rebuild the backup list.".into(),
        ));
    }
    let catalog = backups::rebuild(host)?;
    let count = catalog.rows.len();
    if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "backups": count, "skipped": catalog.skipped}),
            "could not encode backup list summary",
        )?;
    } else {
        println!("Backup list rebuilt. Found {count} saved copies.");
        if catalog.skipped != 0 {
            eprintln!("Some saved copies could not be read.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn list(
    cli: &Cli,
    host: &HostContext,
    id: Option<&str>,
    search: Option<&str>,
    backup_id: Option<&str>,
) -> Result<ExitCode> {
    require_host_scope(cli)?;
    let history = match id {
        Some(id) => Snapshot::read_id(host, id)?,
        None => Snapshot::read_saved(host),
    };
    let mut index = None;
    let search = search.map(str::to_lowercase);
    #[derive(serde::Serialize)]
    struct Row<'a> {
        #[serde(flatten)]
        event: &'a crate::services::history::Entry,
        saved_copies: Vec<SavedCopy>,
    }
    #[derive(serde::Serialize)]
    struct SavedCopy {
        reference: backups::Reference,
        available: Option<bool>,
    }
    let mut entries = vec![];
    for entry in &history.entries {
        if id.is_some_and(|id| id != entry.id)
            || search
                .as_ref()
                .is_some_and(|query| !entry.matches(|value| value.to_lowercase().contains(query)))
        {
            continue;
        }
        let index = if !entry.backups.is_empty() || !entry.journals.is_empty() {
            index
                .get_or_insert_with(|| backups::Index::open(host).ok())
                .as_ref()
        } else {
            None
        };
        let copies = entry.indexed_copies(index);
        if backup_id.is_some_and(|id| !copies.iter().any(|copy| copy.id == id)) {
            continue;
        }
        let available = |reference: &backups::Reference| {
            index
                .and_then(|index| index.status(reference).ok())
                .map(|status| status == backups::Availability::Available)
        };
        if cli.json {
            let saved_copies = copies
                .into_iter()
                .map(|reference| SavedCopy {
                    available: available(&reference),
                    reference,
                })
                .collect();
            entries.push(Row {
                event: entry,
                saved_copies,
            });
        } else {
            println!(
                "{}  {}  {}  {}",
                entry.timestamp(),
                entry.id,
                entry.outcome.label(),
                entry.operation
            );
            if let Some(path) = &entry.repository {
                println!("  Repository: {}", inline(&path.display().to_string()));
            }
            for item in &entry.items {
                println!("  {}", inline(&item_label(item)));
            }
            if id.is_some() {
                for copy in &copies {
                    let status = match available(copy) {
                        Some(true) => "saved",
                        Some(false) => "unavailable",
                        None => "not checked",
                    };
                    println!(
                        "  Backup {} ({status}): {}",
                        copy.id,
                        inline(&copy.path.display().to_string())
                    );
                }
            } else if !copies.is_empty() {
                println!("  Saved copies: {}", copies.len());
            }
        }
    }
    if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "events": entries, "skipped": history.skipped, "events_unavailable":history.events_unavailable, "legacy_unavailable":history.legacy_unavailable}),
            "could not encode history",
        )?;
    } else if history.skipped != 0 || history.events_unavailable || history.legacy_unavailable {
        eprintln!("Some history entries could not be read.");
    }
    Ok(
        if history.events_unavailable && history.legacy_unavailable {
            ExitCode::from(4)
        } else {
            ExitCode::SUCCESS
        },
    )
}
