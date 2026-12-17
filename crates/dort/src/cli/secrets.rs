use super::{
    Cli, RecipientsCommand, SecretsCommand, approve, confirmed, interactive, print_ascii_json,
};
use crate::services::history::{self, record};
use crate::services::presentation;
use dort_core::Error;
use dort_core::context::HostContext;
use dort_core::history::Action;
use dort_core::local::LocalConfig;
use std::path::PathBuf;
use std::process::ExitCode;

pub(super) fn secrets_command(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &SecretsCommand,
) -> dort_core::Result<ExitCode> {
    use crate::services::secrets as output;
    use dort_core::secrets::{self, PreparedSecretDeployment, PreparedSecretEdit, SecretAction};
    use serde_json::json;
    use std::process::Stdio;
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Secrets do not use --confirm-remove.".into(),
        ));
    }
    let root = || local.select_repository(cli.repo.as_deref());
    let prepared = match command {
        SecretsCommand::Init => {
            if cli.dry_run {
                if cli.json {
                    print_ascii_json(
                        &json!({"action":"set_up_key", "read_only":true}),
                        "could not encode secret setup",
                    )?;
                } else {
                    println!("Set up a private host age key. Use --yes to continue.");
                }
            } else {
                approve(cli)?;
                let recipient = record(host, Action::SecretChange, None, vec![], || {
                    secrets::init(host)
                })?;
                if cli.json {
                    print_ascii_json(
                        &json!({"recipient": recipient}),
                        "could not encode public recipient",
                    )?;
                } else {
                    println!("Public age recipient: {recipient}");
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        SecretsCommand::Recipients { command: None } => {
            let recipients = secrets::recipients(host, &root()?)?;
            if cli.json {
                print_ascii_json(&recipients, "could not encode recipients")?;
            } else if recipients.is_empty() {
                println!("No recipients. Run dort secrets recipients add to add this host's key.");
            } else {
                for recipient in &recipients {
                    println!("{recipient}");
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        SecretsCommand::Recipients {
            command: Some(RecipientsCommand::Add { recipient }),
        } => {
            let root = root()?;
            if cli.dry_run {
                if cli.json {
                    print_ascii_json(
                        &json!({"action":"add_recipient", "repository":root, "read_only":true}),
                        "could not encode secret setup",
                    )?;
                } else {
                    println!(
                        "Add a public age recipient to {}. Use --yes to continue.",
                        presentation::inline(&root.display().to_string())
                    );
                }
            } else {
                approve(cli)?;
                let recipient = record(host, Action::SecretChange, Some(&root), vec![], || {
                    secrets::add_recipient(host, &root, recipient.as_deref())
                })?;
                if cli.json {
                    print_ascii_json(
                        &json!({"recipient":recipient}),
                        "could not encode public recipient",
                    )?;
                } else {
                    println!("Recipient in secrets/recipients.txt: {recipient}");
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        SecretsCommand::List => {
            let entries = secrets::list(host, &root()?)?;
            if cli.json {
                print_ascii_json(&entries, "could not encode secrets list")?;
            } else if entries.is_empty() {
                println!("No secrets registered. Run dort secrets add ID TARGET.");
            } else {
                for entry in &entries {
                    println!(
                        "{}  {}",
                        presentation::inline(&entry.id),
                        presentation::inline(&entry.target.display().to_string())
                    );
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        SecretsCommand::Add { id, target } => return add_secret(cli, host, root()?, id, target),
        SecretsCommand::Import { id } => output::Prepared::Edit(Box::new(
            PreparedSecretEdit::prepare_import(host, &root()?, id)?,
        )),
        SecretsCommand::Edit { id } => {
            let root = root()?;
            let entry = secrets::editable_entry(host, &root, id)?;
            if cli.dry_run {
                if cli.json {
                    print_ascii_json(
                        &json!({"action":"edit", "entry":entry, "read_only":true}),
                        "could not encode secret edit",
                    )?;
                } else {
                    println!(
                        "Edit {} in a private editor. Omit --dry-run to open the editor.",
                        presentation::inline(&entry.id)
                    );
                }
                return Ok(ExitCode::SUCCESS);
            }
            if !cli.json {
                eprintln!("{}", output::EDITOR_NOTICE);
            }
            let mut command = output::editor()?;
            if let Ok(tty) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
            {
                output::attach_tty(&mut command, &tty)
                    .map_err(|_| Error::Invalid("Could not open the editor terminal.".into()))?;
            } else {
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
            }
            output::Prepared::Edit(Box::new(PreparedSecretEdit::prepare(
                host,
                &root,
                id,
                &mut command,
            )?))
        }
        SecretsCommand::Deploy { id } => output::Prepared::Deploy(Box::new(
            PreparedSecretDeployment::prepare(host, &root()?, id)?,
        )),
    };
    if !cli.json {
        print!("{}", output::review(&prepared));
    }
    if prepared.review().action == SecretAction::Unchanged || !confirm_secret_change(cli)? {
        if cli.json {
            print_ascii_json(prepared.review(), "could not encode secret review")?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let root = root()?;
    let id = match command {
        SecretsCommand::Import { id }
        | SecretsCommand::Edit { id }
        | SecretsCommand::Deploy { id } => history::id(id),
        _ => vec![],
    };
    let result = record(host, Action::SecretChange, Some(&root), id, || {
        let result = prepared.approve().execute()?;
        history::secret(&result);
        Ok(result)
    })?;
    if cli.json {
        print_ascii_json(&result, "could not encode secret result")?;
    } else {
        println!("{}", output::receipt(&result));
    }
    Ok(ExitCode::SUCCESS)
}

fn confirm_secret_change(cli: &Cli) -> dort_core::Result<bool> {
    if cli.dry_run {
        return Ok(false);
    }
    if cli.yes {
        return Ok(true);
    }
    if !interactive(cli) {
        if !cli.json {
            println!("Preview only. Run again with --yes to write.");
        }
        return Ok(false);
    }
    use std::io::Write;
    std::io::stdout()
        .flush()
        .map_err(|_| Error::Invalid("Could not present the secret review.".into()))?;
    let confirmed = confirmed("Write the reviewed changes? [y/N] ")?;
    if !confirmed {
        println!("Canceled. No changes saved.");
    }
    Ok(confirmed)
}

fn add_secret(
    cli: &Cli,
    host: &HostContext,
    root: PathBuf,
    id: &str,
    target: &std::path::Path,
) -> dort_core::Result<ExitCode> {
    use dort_core::{
        manifest_edit::{Change, Preview},
        model::SecretEntry,
    };
    use serde_json::json;

    let preview = Preview::prepare(
        host,
        &root,
        &Change::AddSecret(SecretEntry {
            id: id.into(),
            target: target.into(),
        }),
    )?;
    if !cli.json {
        println!("{}", presentation::safe(&preview.human()));
    }
    let entry = preview.added_secret().expect("secret declaration").clone();
    if !confirm_secret_change(cli)? {
        if cli.json {
            print_ascii_json(
                &json!({"action":"add", "entry":entry, "repository":root, "read_only":true}),
                "could not encode secret declaration review",
            )?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let backup = record(
        host,
        Action::SecretChange,
        Some(&root),
        history::id(id),
        || preview.approve().execute(host),
    )?
    .expect("a new secret changes the manifest");
    if cli.json {
        print_ascii_json(
            &json!({"action":"add", "entry":entry, "repository":root, "backup":backup}),
            "could not encode secret declaration result",
        )?;
    } else {
        println!(
            "Registered {}. To continue, open Files / Secrets or see dort secrets --help.",
            entry.id
        );
    }
    Ok(ExitCode::SUCCESS)
}
