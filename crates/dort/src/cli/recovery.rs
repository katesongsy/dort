use super::files::{conversion_result, generated_update_result, print_update_review};
use super::{
    Cli, RecoveryCommand, answer, approve, interactive, mutation_report, print_ascii_json,
    print_git_json, print_json,
};
use crate::services::history::{self, record};
use crate::services::{
    generated_convert, generated_recovery, generated_update, presentation, recovery::Status,
};
use dort_core::context::HostContext;
use dort_core::generated::{
    ArchiveKind, pending_conversion, pending_update, preview_archive, recover_reviewed_conversion,
    recover_reviewed_update,
};
use dort_core::history::{Action, Item};
use dort_core::recovery;
use dort_core::state::WriterLock;
use dort_core::{Error, bootstrap};
use std::process::ExitCode;

pub(super) fn run(
    cli: &Cli,
    host: &HostContext,
    command: &RecoveryCommand,
) -> dort_core::Result<ExitCode> {
    match command {
        RecoveryCommand::Rollback {
            repository_id,
            transaction_id,
        } => rollback(cli, host, repository_id, transaction_id),
        RecoveryCommand::Resume {
            repository_id,
            transaction_id,
        } => recovery_bootstrap(
            cli,
            host,
            repository_id,
            transaction_id,
            bootstrap::RecoveryAction::Resume,
        ),
        RecoveryCommand::Abandon {
            repository_id,
            transaction_id,
        } => recovery_bootstrap(
            cli,
            host,
            repository_id,
            transaction_id,
            bootstrap::RecoveryAction::Abandon,
        ),
        RecoveryCommand::Resolve {
            repository_id,
            transaction_id,
            confirm_operation,
        } => resolve(
            cli,
            host,
            repository_id,
            transaction_id,
            confirm_operation.as_deref(),
        ),
        RecoveryCommand::RecoverUpdate => recover_generated_update(cli, host),
        RecoveryCommand::RecoverConversion => recover_generated_conversion(cli, host),
        RecoveryCommand::ArchiveGenerated {
            kind,
            confirm_operation,
        } => archive_generated(cli, host, (*kind).into(), confirm_operation.as_deref()),
        RecoveryCommand::List { all, verify } => list(cli, host, *all, *verify),
    }
}

pub(super) fn rollback(
    cli: &Cli,
    host: &HostContext,
    repository_id: &str,
    transaction_id: &str,
) -> dort_core::Result<ExitCode> {
    let report = recovery::preview(host, repository_id, transaction_id)?;
    if cli.dry_run {
        print_git_json(&report)?;
    } else {
        if !cli.json {
            print_git_json(&report)?;
        }
        approve(cli)?;
        let approval = recovery::Approval::from_preview(report)?;
        let lock = WriterLock::acquire(host)?;
        record(
            host,
            Action::Undo,
            None,
            history::id(transaction_id),
            || recovery::execute(host, &lock, approval),
        )?;
        mutation_report("rollback", Some(transaction_id.to_owned()))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn recovery_bootstrap(
    cli: &Cli,
    host: &HostContext,
    repository_id: &str,
    transaction_id: &str,
    action: bootstrap::RecoveryAction,
) -> dort_core::Result<ExitCode> {
    let report = bootstrap::recovery_preview(host, repository_id, transaction_id, action)?;
    if cli.dry_run {
        print_git_json(&report)?;
    } else {
        if !cli.json {
            print_git_json(&report)?;
        }
        approve(cli)?;
        let approval = bootstrap::RecoveryApproval::from_preview(report)?;
        let lock = WriterLock::acquire(host)?;
        record(
            host,
            Action::Recovery,
            None,
            history::id(transaction_id),
            || bootstrap::recover(host, &lock, approval, |_| Ok(())),
        )?;
        mutation_report("bootstrap_recovery", Some(transaction_id.to_owned()))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn resolve(
    cli: &Cli,
    host: &HostContext,
    repository_id: &str,
    transaction_id: &str,
    confirm_operation: Option<&str>,
) -> dort_core::Result<ExitCode> {
    let preview = recovery::resolve_preview(host, repository_id, transaction_id)?;
    if cli.json {
        if cli.dry_run {
            print_git_json(&preview)?;
        }
    } else {
        println!("Keep current files\n\n{}", preview.changes().join("\n"));
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    let entered;
    let confirmed = if cli.yes {
        confirm_operation.ok_or_else(|| {
            Error::Invalid(
                "Use --dry-run to review, then pass the exact ID with --confirm-operation.".into(),
            )
        })?
    } else if interactive(cli) {
        entered = answer("Type the exact operation ID to keep current files: ")?;
        &entered
    } else {
        return Err(Error::Invalid(
            "Use --dry-run to review before approving with --yes and --confirm-operation.".into(),
        ));
    };
    let approval = preview.approve(confirmed)?;
    let lock = WriterLock::acquire(host)?;
    approval.execute(host, &lock)?;
    mutation_report("resolve_operation", Some(transaction_id.to_owned()))?;
    Ok(ExitCode::SUCCESS)
}

pub(super) fn list(
    cli: &Cli,
    host: &HostContext,
    all: bool,
    verify: bool,
) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() {
        return Err(Error::Invalid(
            "recovery list inspects all local repositories; omit --repo".into(),
        ));
    }
    let status = Status::read(host, all, verify);
    let write_blocked = status.blocks_writes();
    let transactions = status.transactions?;
    let (generated, generated_error) = pending_status(status.update);
    let (converting, conversion_error) = pending_status(status.conversion);
    if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "write_blocked": write_blocked, "transactions": transactions, "generated_update": generated, "generated_update_error": generated_error, "pending_conversion": converting, "pending_conversion_error": conversion_error}),
            "could not encode recovery list",
        )?;
    } else {
        for transaction in &transactions {
            use dort_core::journal::Phase;
            let operation = operation_type(transaction.journal_schema);
            println!("{operation}");
            if let Some(reason) = transaction.verification_problem() {
                println!("  {reason}");
            } else {
                let outcome = match transaction.phase {
                    Some(Phase::Completed) => "Completed.",
                    Some(Phase::RolledBack) => "Undone or abandoned.",
                    _ => "The operation did not finish.",
                };
                println!("  {outcome}");
            }
            if transaction.verification_deferred() {
                println!("  Open History / Interruptions to check again.");
            } else if recovery::can_resolve(transaction) {
                println!(
                    "  Review keeping current files: dort recovery resolve {} {} --dry-run",
                    transaction.repository_id, transaction.transaction_id
                );
            } else if transaction.problem.is_some() {
                println!(
                    "  Leave the saved files in place. Run `dort recovery list --json` for details."
                );
            } else if transaction.blocks_writes() {
                println!("  Open History / Interruptions to review the available actions.");
            }
            println!("  Repository ID: {}", transaction.repository_id);
            println!("  Operation ID: {}", transaction.transaction_id);
        }
        if let Some(location) = generated {
            println!(
                "Run `dort recovery recover-update --dry-run` to review the interrupted action.\n{}",
                generated_update::recovery_review(&location)
            );
            archive_hint(ArchiveKind::Update);
        }
        if let Some(error) = generated_error {
            println!(
                "Generated update status unavailable: {}",
                presentation::inline(&error)
            );
            archive_hint(ArchiveKind::Update);
        }
        if let Some(location) = converting {
            println!(
                "Run `dort recovery recover-conversion --dry-run` to review the interrupted conversion.\n{}",
                generated_convert::recovery_review(&location)
            );
            archive_hint(ArchiveKind::Conversion);
        }
        if let Some(error) = conversion_error {
            println!(
                "Conversion status unavailable: {}",
                presentation::inline(&error)
            );
            archive_hint(ArchiveKind::Conversion);
        }
        if write_blocked {
            println!(
                "New changes are paused to protect your files. Review and approve a recovery action before making more changes."
            );
        } else {
            println!("No operations are blocking new changes.");
        }
    }
    if write_blocked {
        return Ok(ExitCode::from(4));
    }
    Ok(ExitCode::SUCCESS)
}

fn archive_hint(kind: ArchiveKind) {
    println!(
        "If recovery cannot finish, run `dort recovery archive-generated {} --dry-run` to review keeping current files.",
        kind.name()
    );
}

fn archive_generated(
    cli: &Cli,
    host: &HostContext,
    kind: ArchiveKind,
    acknowledgment: Option<&str>,
) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() || cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Generated recovery is host-wide. Omit --repo and --confirm-remove.".into(),
        ));
    }
    let Some(review) = preview_archive(host, kind)? else {
        if acknowledgment.is_some() {
            return Err(Error::Invalid(
                "That generated operation is no longer pending.".into(),
            ));
        }
        if cli.json {
            print_json(&serde_json::json!({"outcome": "no_pending_operation", "read_only": true}))?;
        } else {
            println!("No generated {} needs recovery.", kind.name());
        }
        return Ok(ExitCode::SUCCESS);
    };
    if cli.dry_run || !cli.json {
        let text = generated_recovery::archive_review(&review);
        if cli.json {
            print_ascii_json(
                &serde_json::json!({"schema": 1, "read_only": true, "operation_id": review.operation_id, "archive": review.archive, "review": text}),
                "could not encode generated archive review",
            )?;
        } else {
            print_update_review(&text)?;
            println!(
                "Use --confirm-operation {} to approve this record.",
                review.operation_id
            );
        }
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    let approval = review.approve(acknowledgment.ok_or_else(|| {
        Error::Invalid(
            "Review with --dry-run, then pass its exact operation ID with --confirm-operation."
                .into(),
        )
    })?)?;
    approve(cli)?;
    let archived = record(host, Action::Recovery, None, vec![], || {
        approval.execute(host)
    })?;
    if cli.json {
        print_json(
            &serde_json::json!({"outcome": "archived", "operation_id": archived.operation_id, "archive": archived.archive}),
        )?;
    } else {
        println!(
            "Current files kept. Record archived at {}.",
            presentation::inline(&archived.archive.display().to_string())
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn pending_status<T>(pending: dort_core::Result<Option<T>>) -> (Option<T>, Option<String>) {
    match pending {
        Ok(location) => (location, None),
        Err(error) => (None, Some(error.to_string())),
    }
}

fn operation_type(schema: Option<u32>) -> &'static str {
    match schema {
        Some(1) => "File adoption",
        Some(2 | 4) => "File changes",
        Some(3) => "Repository setup",
        Some(5 | 6) => "Tool declaration change",
        Some(7 | 9) => "Pinned version change",
        Some(8) => "Repository handoff",
        _ => "Unknown operation",
    }
}
fn recover_generated_conversion(cli: &Cli, host: &HostContext) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() || cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Conversion recovery is host-wide. Omit --repo and --confirm-remove.".into(),
        ));
    }
    if let Some(location) = pending_conversion(host)? {
        let review = generated_convert::recovery_review(&location);
        if cli.dry_run && cli.json {
            print_ascii_json(
                &serde_json::json!({"schema": 1, "read_only": true, "pending_conversion": location, "review": review}),
                "could not encode conversion recovery review",
            )?;
        } else if !cli.json {
            print_update_review(&review)?;
        }
        if cli.dry_run {
            return Ok(ExitCode::SUCCESS);
        }
        approve(cli)?;
        if let Some(outcome) = record(
            host,
            Action::Recovery,
            None,
            vec![Item::Path(location.destination.clone())],
            || {
                let outcome = recover_reviewed_conversion(host, &location)?;
                if let Some(outcome) = &outcome {
                    history::converted(outcome);
                } else {
                    dort_core::history::unchanged();
                }
                Ok(outcome)
            },
        )? {
            return conversion_result(cli, outcome);
        }
    }
    if cli.json {
        print_json(
            &serde_json::json!({"outcome": "no_pending_conversion", "read_only": cli.dry_run}),
        )?;
    } else {
        println!("No conversion needs recovery.");
    }
    Ok(ExitCode::SUCCESS)
}

fn recover_generated_update(cli: &Cli, host: &HostContext) -> dort_core::Result<ExitCode> {
    if cli.repo.is_some() || cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Generated update recovery is host-wide. Omit --repo and --confirm-remove.".into(),
        ));
    }
    if let Some(location) = pending_update(host)? {
        let review = generated_update::recovery_review(&location);
        if cli.dry_run && cli.json {
            print_ascii_json(
                &serde_json::json!({"schema": 1, "read_only": true, "pending_update": location, "review": review}),
                "could not encode generated update recovery review",
            )?;
        } else if !cli.json {
            print_update_review(&review)?;
        }
        if cli.dry_run {
            return Ok(ExitCode::SUCCESS);
        }
        approve(cli)?;
        if let Some(outcome) = record(
            host,
            Action::Recovery,
            None,
            vec![Item::Path(location.destination.clone())],
            || {
                let outcome = recover_reviewed_update(host, &location)?;
                if let Some(outcome) = &outcome {
                    history::updated(outcome, true);
                } else {
                    dort_core::history::unchanged();
                }
                Ok(outcome)
            },
        )? {
            return generated_update_result(cli, outcome, true);
        }
    }
    if cli.json {
        print_json(&serde_json::json!({"outcome": "no_pending_update", "read_only": cli.dry_run}))?;
    } else {
        println!("No generated update needs recovery.");
    }
    Ok(ExitCode::SUCCESS)
}
