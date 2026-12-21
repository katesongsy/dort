use super::{BackupsCommand, Cli, approve, print_ascii_json};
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

pub(super) fn backup_version(
    cli: &Cli,
    host: &HostContext,
    command: &BackupsCommand,
) -> Result<ExitCode> {
    require_host_scope(cli)?;
    let (id, restore) = match command {
        BackupsCommand::Diff { id } => (id, false),
        BackupsCommand::Restore { id } => (id, !cli.dry_run),
        BackupsCommand::Repair => unreachable!(),
    };
    let index = backups::Index::open(host)?;
    let references = index.references_by_id(id)?;
    let reference = match references.as_slice() {
        [reference] => reference,
        [] => {
            return Err(Error::Invalid(
                if index.is_stale()? {
                    "Saved copy not found. Run `dort backups repair` to refresh the saved copies list."
                } else {
                    "Saved copy not found. Use an ID from `dort history`."
                }.into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "More than one saved copy has this ID. Choose the copy in Backups.".into(),
            ));
        }
    };
    let backup = index
        .lookup(reference)?
        .ok_or_else(|| Error::Invalid("The saved copy is unavailable.".into()))?;
    let review = backups::review_version(host, backup)?;
    let report = crate::services::drift_diff::saved_version(&review);
    if restore {
        if !cli.json {
            print!("{report}");
        }
        approve(cli)?;
        let restored = backups::restore_version(host, review.approve()?)?;
        if cli.json {
            print_ascii_json(
                &serde_json::json!({"schema": 1, "target": restored.target, "saved_current": restored.saved_current}),
                "could not encode restored version",
            )?;
        } else {
            println!(
                "Restored {}. Previous contents saved at {}",
                inline(&restored.target.display().to_string()),
                inline(&restored.saved_current.display().to_string())
            );
        }
    } else if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "target": review.target(), "destination": review.destination(), "can_restore": review.can_restore(), "diff": report}),
            "could not encode backup diff",
        )?;
    } else {
        print!("{report}");
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn list(
    cli: &Cli,
    host: &HostContext,
    id: Option<&str>,
    search: Option<&str>,
    backup_id: Option<&str>,
    all: bool,
) -> Result<ExitCode> {
    require_host_scope(cli)?;
    let query = search
        .map(dort_core::search::Query::parse)
        .transpose()?
        .flatten();
    let mut index = backup_id.map(|_| backups::Index::open_existing(host).ok().flatten());
    let history = match (backup_id, id) {
        (Some(backup), _) => {
            Snapshot::read_backup(host, backup, index.as_ref().and_then(Option::as_ref))?
        }
        (None, Some(id)) => Snapshot::read_id(host, id)?,
        _ => match &query {
            Some(query) => {
                let mut snapshot = Snapshot::read_search(host, query, None);
                while all && let Some(after) = &snapshot.next {
                    let page = Snapshot::read_search(host, query, Some(after));
                    snapshot.entries.extend(page.entries);
                    snapshot.events_unavailable |= page.events_unavailable;
                    snapshot.legacy_unavailable |= page.legacy_unavailable;
                    snapshot.next = page.next;
                }
                snapshot
            }
            None if all => Snapshot::read_saved(host),
            None => Snapshot::read_page(host, None),
        },
    };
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
            || ((id.is_some() || backup_id.is_some())
                && query
                    .as_ref()
                    .is_some_and(|query| !entry.matches(|value| query.matches(value))))
        {
            continue;
        }
        let index = if !entry.backups.is_empty() || !entry.journals.is_empty() {
            index
                .get_or_insert_with(|| backups::Index::open_existing(host).ok().flatten())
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
            &serde_json::json!({"schema": 1, "read_only": true, "events": entries, "skipped": history.skipped, "events_unavailable":history.events_unavailable, "legacy_unavailable":history.legacy_unavailable,"older_available":history.next.is_some()}),
            "could not encode history",
        )?;
    } else {
        if history.next.is_some() {
            if query.is_some() {
                eprintln!("Older matches are available. Add `--all` to list them.");
            } else {
                eprintln!("Older events are available. Run `dort history --all` to list them.");
            }
        }
        if history.events_unavailable && !history.legacy_unavailable {
            eprintln!(
                "History database unavailable. Showing operations from saved records. Run `dort doctor` for recovery guidance."
            );
        } else if history.skipped != 0 || history.events_unavailable || history.legacy_unavailable {
            eprintln!(
                "Some history entries could not be read. Run `dort doctor` for recovery guidance."
            );
        }
    }
    Ok(
        if history.events_unavailable && history.legacy_unavailable {
            ExitCode::from(4)
        } else {
            ExitCode::SUCCESS
        },
    )
}
