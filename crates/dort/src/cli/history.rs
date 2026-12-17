use super::{Cli, print_ascii_json};
use crate::services::{
    history::{Snapshot, item_label},
    presentation::inline,
};
use dort_core::{Error, Result, backups, context::HostContext, journal};
use std::process::ExitCode;

pub(super) fn list(
    cli: &Cli,
    host: &HostContext,
    id: Option<&str>,
    search: Option<&str>,
    backup_id: Option<&str>,
) -> Result<ExitCode> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "History covers all local repositories. Omit --repo.".into(),
        ));
    }
    let journals = journal::diagnose(host);
    let history = Snapshot::read(host, journals.as_deref().ok());
    let catalog = backups::catalog(host).ok();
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
        let copies = entry.saved_copies(catalog.as_ref());
        if backup_id.is_some_and(|id| !copies.iter().any(|copy| copy.id == id)) {
            continue;
        }
        if cli.json {
            let saved_copies = copies
                .into_iter()
                .map(|reference| {
                    let available = catalog
                        .as_ref()
                        .map(|catalog| catalog.rows.iter().any(|row| row.reference() == reference));
                    SavedCopy {
                        reference,
                        available,
                    }
                })
                .collect();
            entries.push(Row {
                event: entry,
                saved_copies,
            });
        } else {
            println!(
                "{}  {}  {}",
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
                if let Some(time) = entry.started_unix_millis {
                    println!("  Time: {time} (Unix milliseconds)");
                }
                for copy in &copies {
                    let status = match catalog.as_ref() {
                        Some(catalog)
                            if catalog.rows.iter().any(|row| row.reference() == *copy) =>
                        {
                            "saved"
                        }
                        Some(_) => "unavailable",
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
