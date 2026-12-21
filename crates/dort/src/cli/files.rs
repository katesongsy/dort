use super::git::sync_change;
use super::{
    Cli, DriftArgs, FilesCommand, PlanCommand, RemovalMode, TemplateCommand, approve, interactive,
    mutation_report, print_ascii_json, print_git_json, print_json,
};
use crate::services::history::{self, record};
use crate::services::{
    adopt_request, drift_diff, generated_convert, generated_update, presentation,
};
use dort_core::Error;
use dort_core::context::HostContext;
use dort_core::generated::{ConvertOutcome, UpdateAction, UpdateOutcome};
use dort_core::history::{Action, Item};
use dort_core::local::LocalConfig;
use dort_core::planner::{self, DriftPolicy, Request, UnmanageMode};
use std::path::PathBuf;
use std::process::ExitCode;

pub(super) fn run(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &FilesCommand,
) -> dort_core::Result<ExitCode> {
    match command {
        FilesCommand::Pin { id } | FilesCommand::RepairPin { id } | FilesCommand::Unpin { id } => {
            use crate::services::sync::FileAction;
            let root = local.select_repository(cli.repo.as_deref())?;
            let action = match command {
                FilesCommand::Pin { .. } => FileAction::Pin,
                FilesCommand::RepairPin { .. } => FileAction::Repair,
                _ => FileAction::SwitchToLive,
            };
            return sync_change(cli, host, &root, action.review(host, &root, id)?);
        }
        FilesCommand::Pins => {
            let root = local.select_repository(cli.repo.as_deref())?;
            let pins = dort_core::sync::status(host, &root)?;
            if cli.json {
                print_git_json(&pins)?;
            } else if pins.is_empty() {
                println!("No pinned files.");
            } else {
                for pin in &pins {
                    println!("{}: Pinned {} at {:?}", pin.id, pin.active, pin.target);
                    if let Some(problem) = &pin.problem {
                        println!("  Needs attention: {problem}");
                    }
                }
            }
            if pins.iter().any(|pin| pin.problem.is_some()) {
                return Ok(ExitCode::from(4));
            }
        }
        FilesCommand::Templates { command } => {
            return templates(cli, host, local, command);
        }
        FilesCommand::LocalInputs { id } => {
            let root = local_input_repository(cli, local)?;
            let rows = dort_core::generated::local_inputs::inspect(host, &root, id)?;
            if cli.json {
                let inputs: Vec<_> = rows
                    .iter()
                    .map(|row| serde_json::json!({"name": row.name, "value": row.value}))
                    .collect();
                print_ascii_json(
                    &serde_json::json!({"schema": 1, "read_only": true, "repository": root, "id": id, "inputs": inputs}),
                    "could not encode local inputs",
                )?;
            } else {
                println!(
                    "Local inputs for {} on this machine",
                    presentation::inline(id)
                );
                if rows.is_empty() {
                    println!("No local inputs declared.");
                }
                for row in &rows {
                    println!(
                        "local.{}: {}",
                        presentation::inline(&row.name),
                        presentation::local_input_value(row.value.as_deref())
                    );
                }
            }
        }
        FilesCommand::SetLocalInput { id, name, value } => {
            return change_local_input(cli, host, local, id, name, Some(value));
        }
        FilesCommand::ClearLocalInput { id, name } => {
            return change_local_input(cli, host, local, id, name, None);
        }
        FilesCommand::PreviewGenerated { id } => {
            let preview = crate::services::preview_generated(host, local, cli.repo.as_deref(), id)?;
            if cli.json {
                print_ascii_json(&preview, "could not encode generated preview")?;
            } else {
                print!("{}", crate::services::presentation::generated(&preview));
            }
        }
        FilesCommand::DeployGenerated { id, profiles } => {
            if cli.confirm_remove.is_some() {
                return Err(Error::Invalid(
                    "Generated deployment does not use --confirm-remove.".into(),
                ));
            }
            let deployment = crate::services::review_generated_deployment(
                host,
                cli.repo.as_deref(),
                id,
                profiles,
            )?;
            if !cli.json {
                print!(
                    "{}",
                    crate::services::presentation::generated_deployment(deployment.review())
                );
            }
            if cli.dry_run {
                if cli.json {
                    print_ascii_json(
                        &deployment.review(),
                        "could not encode generated deployment review",
                    )?;
                }
            } else {
                approve(cli)?;
                let result = record(host, Action::GeneratedChange, None, history::id(id), || {
                    let result = deployment.approve().execute()?;
                    history::deployed(&result);
                    Ok(result)
                })?;
                if cli.json {
                    print_ascii_json(&result, "could not encode generated deployment result")?;
                } else {
                    println!(
                        "{}",
                        crate::services::presentation::generated_published(&result)
                    );
                }
            }
        }
        FilesCommand::ConvertGenerated { id, profiles } => {
            return convert_generated(cli, host, id, profiles);
        }
        FilesCommand::DeleteGenerated { id } => {
            return delete_generated(cli, host, id);
        }
        FilesCommand::UpdateGenerated { id, profiles }
        | FilesCommand::ReplaceGenerated { id, profiles }
        | FilesCommand::RecreateGenerated { id, profiles } => {
            let action = match command {
                FilesCommand::UpdateGenerated { .. } => UpdateAction::Update,
                FilesCommand::ReplaceGenerated { .. } => UpdateAction::Replace,
                _ => UpdateAction::Recreate,
            };
            return change_generated(cli, host, id, profiles, action);
        }
        FilesCommand::Add {
            target,
            id,
            source,
            profiles,
            confirm_plain_text,
        } => {
            return file_operation(
                cli,
                host,
                local,
                profiles,
                adopt_request(target, id, source),
                true,
                if *confirm_plain_text {
                    FileConfirmation::PlainText
                } else {
                    FileConfirmation::None
                },
            );
        }
        FilesCommand::Apply {
            profiles,
            confirm_sensitive_names,
        } => {
            return file_operation(
                cli,
                host,
                local,
                profiles,
                Request::Apply,
                true,
                FileConfirmation::SensitiveNames(confirm_sensitive_names),
            );
        }
        FilesCommand::Remove {
            id,
            mode,
            drift,
            profiles,
        } => {
            return file_operation(
                cli,
                host,
                local,
                profiles,
                unmanage_request(id, *mode, drift)?,
                true,
                FileConfirmation::None,
            );
        }
        FilesCommand::Discover => {
            let report = crate::services::discover(host, local, cli.repo.as_deref())?.report;
            if cli.json {
                print_json(&report)?;
            } else {
                for candidate in &report.candidates {
                    println!(
                        "{}: {:?}, adoption candidate: {}{}",
                        candidate.entry.path.display(),
                        candidate.entry.kind,
                        candidate.supported_for_adoption,
                        candidate
                            .link_state
                            .as_ref()
                            .map_or(String::new(), |state| format!(", link: {state:?}"))
                    );
                }
                for warning in &report.warnings {
                    println!("Warning: {warning}");
                }
                println!("{}", report.sensitivity_notice);
            }
        }
        FilesCommand::List { profiles } => {
            let snapshot = crate::services::observe(
                host,
                local,
                cli.repo.as_deref(),
                profiles,
                Request::Apply,
            )?;
            if cli.json {
                print_json(&snapshot)?;
            } else {
                for link in &snapshot.inactive_links {
                    println!(
                        "{}: No longer selected. Keep {:?} in place.",
                        link.id, link.target
                    );
                }
                for file in &snapshot.files {
                    println!(
                        "{}: {} -> {}",
                        file.mapping.id,
                        file.target_path.display(),
                        file.source_path.as_ref().map_or_else(
                            || "Inline template in dort.toml".into(),
                            |path| path.display().to_string()
                        )
                    );
                    if let Some(commit) = &file.pinned {
                        println!("  Pinned {commit}");
                    } else if file.mapping.mode == dort_core::model::FileMode::Link {
                        println!("  Live link");
                    }
                    println!(
                        "  Source: {:?}; destination: {:?}",
                        file.source.as_ref().map(|f| &f.kind),
                        file.destination.as_ref().map(|f| &f.kind)
                    );
                    for blocker in &file.blockers {
                        println!("  BLOCKED: {blocker}");
                    }
                }
                println!(
                    "Read-only inventory; use files plan apply for safety/conflict decisions."
                );
            }
        }
        FilesCommand::Plan { profiles, command } => {
            let request = match command {
                PlanCommand::Apply => Request::Apply,
                PlanCommand::Adopt { target, id, source } => adopt_request(target, id, source),
                PlanCommand::Unmanage { diff: true, .. } if cli.json => {
                    return Err(Error::Invalid(
                        "--diff prints file contents as text; it cannot be combined with --json"
                            .into(),
                    ));
                }
                PlanCommand::Unmanage {
                    diff: true,
                    mode: RemovalMode::Remove,
                    ..
                } => {
                    return Err(Error::Invalid(
                        "--diff compares the copies behind --mode keep".into(),
                    ));
                }
                PlanCommand::Unmanage {
                    id, mode, drift, ..
                } => unmanage_request(id, *mode, drift)?,
            };
            let diff = matches!(command, PlanCommand::Unmanage { diff: true, .. });
            let plan = planner::plan(crate::services::observe(
                host,
                local,
                cli.repo.as_deref(),
                profiles,
                request,
            )?);
            if cli.json {
                print_json(&plan)?;
            } else {
                print!("{}{}", plan.human(), drift_hint(&plan, diff));
            }
            if diff {
                match drift_diff::Files::from_plans([&plan]) {
                    Some(files) => print!("\n{}", files.render(host)),
                    None => println!("\nNo changed local file to compare."),
                }
            }
            if plan.has_blockers() {
                return Ok(ExitCode::from(4));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn unmanage_request(id: &str, mode: RemovalMode, args: &DriftArgs) -> dort_core::Result<Request> {
    let (mode, drift) = match (mode, args.keep_local, args.use_source, args.accept_drift) {
        (RemovalMode::Keep, false, false, false) => (UnmanageMode::Keep, DriftPolicy::Refuse),
        (RemovalMode::Keep, true, false, false) => (UnmanageMode::Keep, DriftPolicy::KeepLocal),
        (RemovalMode::Keep, false, true, false) => (UnmanageMode::Keep, DriftPolicy::Replace),
        (RemovalMode::Remove, false, false, accept) => (
            UnmanageMode::Remove,
            if accept {
                DriftPolicy::Replace
            } else {
                DriftPolicy::Refuse
            },
        ),
        (RemovalMode::Keep, ..) => {
            return Err(Error::Invalid(
                "--accept-drift applies to --mode remove; with --mode keep choose --keep-local or --use-source".into(),
            ));
        }
        (RemovalMode::Remove, ..) => {
            return Err(Error::Invalid(
                "--keep-local and --use-source apply to --mode keep; with --mode remove use --accept-drift".into(),
            ));
        }
    };
    Ok(Request::Unmanage {
        id: id.into(),
        mode,
        drift,
    })
}

pub(super) fn drift_hint(plan: &planner::Plan, compared: bool) -> String {
    let Some(choices) = plan
        .files
        .iter()
        .map(|f| f.drift_choices())
        .find(|c| !c.is_empty())
    else {
        return String::new();
    };
    let keep = matches!(
        plan.inputs.request,
        Request::Unmanage {
            mode: UnmanageMode::Keep,
            ..
        }
    );
    let flags: Vec<_> = choices
        .iter()
        .map(|choice| match (choice, keep) {
            (DriftPolicy::KeepLocal, _) => "--keep-local",
            (_, true) => "--use-source",
            _ => "--accept-drift",
        })
        .collect();
    let mut hint = format!("To continue, review again with {}.\n", flags.join(" or "));
    if let (false, Request::Unmanage { id, .. }) = (compared, &plan.inputs.request)
        && choices.contains(&DriftPolicy::KeepLocal)
        && choices.contains(&DriftPolicy::Replace)
    {
        hint.push_str(&format!(
            "To compare the copies first, run: dort files plan unmanage {} --mode keep --diff\n",
            presentation::inline(id)
        ));
    }
    hint
}

fn templates(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    command: &TemplateCommand,
) -> dort_core::Result<ExitCode> {
    use crate::services::template_files as report;
    use dort_core::template_files::{self, Change, Outcome, Preview};
    use serde_json::json;

    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Template files do not use --confirm-remove.".into(),
        ));
    }
    let root = local.select_repository(cli.repo.as_deref())?;
    let encode =
        |value: serde_json::Value| print_ascii_json(&value, "could not encode template output");
    let (change, from) = match command {
        TemplateCommand::List => {
            let rows = template_files::list(host, &root)?;
            if cli.json {
                let templates: Vec<_> = rows
                    .iter()
                    .map(|row| {
                        json!({
                            "path": row.path, "mappings": row.mappings, "editable": row.editable,
                        })
                    })
                    .collect();
                encode(json!({"templates": templates}))?;
            } else {
                print!("{}", report::list(&rows));
            }
            return Ok(ExitCode::SUCCESS);
        }
        TemplateCommand::Show { path } => {
            let source = template_files::show(host, &root, path)?;
            if cli.json {
                encode(
                    json!({"path": source.row().path, "mappings": source.row().mappings,
                    "editable": source.row().editable, "permissions": source.permissions(), "text": source.text()}),
                )?;
            } else {
                print!("{}", report::show(&source));
            }
            return Ok(ExitCode::SUCCESS);
        }
        TemplateCommand::Create { path, from } => (Change::Create(path.clone()), Some(from)),
        TemplateCommand::Edit { path, from } => (
            Change::Edit(template_files::show(host, &root, path)?),
            Some(from),
        ),
        TemplateCommand::Delete { path } => (
            Change::Delete(template_files::show(host, &root, path)?),
            None,
        ),
    };
    let text = match from {
        Some(from) => report::read_proposed(from)?,
        None => String::new(),
    };
    let preview = Preview::prepare(host, &root, change, text)?;
    if cli.dry_run {
        let review = preview.review();
        if cli.json {
            encode(json!({
                "read_only": true,
                "action": review.action.label().to_lowercase(),
                "path": review.path,
                "folder": review.folder.as_ref().map(|folder| json!({
                    "path": folder.path, "permissions": folder.permissions
                })),
                "before": review.before,
                "after": review.after,
                "permissions": review.permissions,
                "mappings": review.mappings,
                "retained": review.retained.map(|paths| json!({"reviewed": paths.reviewed, "displaced": paths.displaced})),
                "removed": review.removed,
            }))?;
        } else {
            print!("{}", report::review(review));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !cli.yes && interactive(cli) {
        print!("{}", report::review(preview.review()));
    }
    approve(cli)?;
    let items = vec![Item::Path(preview.review().path.to_owned())];
    let outcome = record(host, Action::TemplateChange, Some(&root), items, || {
        let outcome = preview.approve().execute(host)?;
        history::template(&outcome);
        Ok(outcome)
    })?;
    if cli.json {
        encode(match &outcome {
            Outcome::Created { folder_created } => {
                json!({"outcome": "created", "folder_created": folder_created})
            }
            Outcome::Edited(paths) => json!({"outcome": "edited",
                "retained": {"reviewed": paths.reviewed, "displaced": paths.displaced}}),
            Outcome::Deleted(removed) => json!({"outcome": "deleted", "removed": removed.path}),
            Outcome::NeedsAttention {
                retained,
                removed,
                folder_created,
                competing_change,
                durability_unknown,
            } => json!({
                "outcome": "needs_attention", "competing_change": competing_change,
                "durability_unknown": durability_unknown, "folder_created": folder_created,
                "retained": retained.as_ref().map(|paths| json!({"reviewed": paths.reviewed, "displaced": paths.displaced})),
                "removed": removed.as_ref().map(|removed| &removed.path),
            }),
        })?;
    } else {
        print!("{}", report::outcome(&outcome));
    }
    Ok(if matches!(outcome, Outcome::NeedsAttention { .. }) {
        ExitCode::from(4)
    } else {
        ExitCode::SUCCESS
    })
}

fn local_input_repository(cli: &Cli, local: &LocalConfig) -> dort_core::Result<PathBuf> {
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Local inputs do not use --confirm-remove.".into(),
        ));
    }
    local.select_repository(cli.repo.as_deref())
}

fn change_local_input(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    id: &str,
    name: &str,
    value: Option<&str>,
) -> dort_core::Result<ExitCode> {
    let root = local_input_repository(cli, local)?;
    let preview =
        dort_core::generated::local_inputs::Preview::prepare(host, &root, id, name, value)?;
    let action = if value.is_some() { "set" } else { "clear" };
    if cli.dry_run && cli.json {
        let review = preview.review();
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "action": action, "repository": review.repository, "id": review.id, "name": review.name, "previous": review.previous, "proposed": review.proposed}),
            "could not encode local input review",
        )?;
    } else if cli.dry_run || (!cli.yes && interactive(cli)) {
        print_update_review(&presentation::local_input_review(preview.review()))?;
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    approve(cli)?;
    let changed = record(
        host,
        Action::SettingsChange,
        Some(&root),
        history::id(id),
        || {
            let changed = preview.approve().execute()?;
            if !changed {
                dort_core::history::unchanged();
            }
            Ok(changed)
        },
    )?;
    if cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "action": action, "id": id, "name": name, "changed": changed}),
            "could not encode local input result",
        )?;
    } else {
        println!(
            "{} Preview the generated file to see its output.",
            match (changed, value.is_some()) {
                (false, _) => "Local input unchanged.",
                (true, true) => "Local input saved.",
                (true, false) => "Local input cleared.",
            }
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn change_generated(
    cli: &Cli,
    host: &HostContext,
    id: &str,
    profiles: &[String],
    action: UpdateAction,
) -> dort_core::Result<ExitCode> {
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Generated file changes do not use --confirm-remove.".into(),
        ));
    }
    let update =
        crate::services::review_generated_update(host, cli.repo.as_deref(), id, profiles, action)?;
    let change = update.review();
    let review = generated_update::review(&change)?;
    if cli.dry_run && cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "action": change.action, "detected": change.detected, "id": change.id, "repository": change.repository, "active_profiles": change.active_profiles, "destination": change.destination, "deployed_permissions": change.deployed_permissions, "recorded_permissions": change.recorded_permissions, "proposed_permissions": change.proposed_permissions, "resolved_inputs": change.resolved_inputs, "review": review}),
            "could not encode generated file review",
        )?;
    } else if !cli.json {
        print_update_review(&review)?;
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    approve(cli)?;
    let repository = change.repository.to_owned();
    let outcome = record(
        host,
        Action::GeneratedChange,
        Some(&repository),
        history::id(id),
        || {
            let outcome = update.approve().execute()?;
            history::updated(&outcome, false);
            Ok(outcome)
        },
    )?;
    generated_update_result(cli, outcome, false)
}

fn convert_generated(
    cli: &Cli,
    host: &HostContext,
    id: &str,
    profiles: &[String],
) -> dort_core::Result<ExitCode> {
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Generated file conversion does not use --confirm-remove.".into(),
        ));
    }
    let conversion =
        crate::services::review_generated_conversion(host, cli.repo.as_deref(), id, profiles)?;
    let change = conversion.review();
    let review = generated_convert::review(&change)?;
    if cli.dry_run && cli.json {
        print_ascii_json(
            &serde_json::json!({"schema": 1, "read_only": true, "id": change.id, "repository": change.repository, "active_profiles": change.active_profiles, "source": change.source, "template": change.template, "destination": change.destination, "permissions": change.permissions, "template_permissions": change.template_permissions, "review": review}),
            "could not encode conversion review",
        )?;
    } else if !cli.json {
        print_update_review(&review)?;
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    approve(cli)?;
    let repository = change.repository.to_owned();
    let outcome = record(
        host,
        Action::GeneratedChange,
        Some(&repository),
        history::id(id),
        || {
            let outcome = conversion.approve().execute()?;
            history::converted(&outcome);
            Ok(outcome)
        },
    )?;
    conversion_result(cli, outcome)
}

/// Remove one generated mapping from dort.toml. Every other file and record stays.
fn delete_generated(cli: &Cli, host: &HostContext, id: &str) -> dort_core::Result<ExitCode> {
    use crate::services::generated_delete;
    if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "Generated file deletion does not use --confirm-remove.".into(),
        ));
    }
    let generated_delete::Review {
        repository: root,
        preview,
    } = generated_delete::review(host, cli.repo.as_deref(), id)?;
    let facts = preview.removal().cloned().ok_or_else(|| {
        Error::Invalid(
            "Dort could not prepare this deletion. No changes were made. Report it as a Dort bug."
                .into(),
        )
    })?;
    if cli.dry_run && cli.json {
        print_ascii_json(
            &serde_json::json!({
                "schema": 1,
                "read_only": true,
                "id": facts.id,
                "repository": root,
                "destination": facts.destination,
                "template": facts.template,
                "review": preview.human(),
            }),
            "could not encode generated deletion review",
        )?;
    } else if !cli.json {
        print_update_review(&preview.human())?;
    }
    if cli.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    approve(cli)?;
    let backup = record(
        host,
        Action::GeneratedChange,
        Some(&root),
        history::id(id),
        || preview.approve().execute(host),
    )?
    .ok_or_else(|| {
        Error::Invalid("The manifest already holds this deletion. Review it again.".into())
    })?;
    if cli.json {
        print_ascii_json(
            &serde_json::json!({
                "schema": 1,
                "id": facts.id,
                "repository": root,
                "manifest": root.join("dort.toml"),
                "backup": backup,
                "destination": facts.destination,
                "template": facts.template,
            }),
            "could not encode generated deletion result",
        )?;
    } else {
        println!("{}", generated_delete::outcome(&facts, &backup));
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn conversion_result(cli: &Cli, outcome: ConvertOutcome) -> dort_core::Result<ExitCode> {
    if cli.json {
        print_ascii_json(&outcome, "could not encode conversion result")?;
    } else {
        println!("{}", generated_convert::outcome(&outcome));
    }
    Ok(match outcome {
        ConvertOutcome::NeedsRecovery { .. } => ExitCode::from(4),
        ConvertOutcome::Converted(_) => ExitCode::SUCCESS,
    })
}
pub(super) fn print_update_review(review: &str) -> dort_core::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    out.write_all(review.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|source| Error::Io {
            operation: "display the full generated update review",
            path: "stdout".into(),
            source,
        })
}
pub(super) fn generated_update_result(
    cli: &Cli,
    outcome: UpdateOutcome,
    recovering: bool,
) -> dort_core::Result<ExitCode> {
    if cli.json {
        print_ascii_json(&outcome, "could not encode generated update result")?;
    } else {
        println!("{}", generated_update::outcome(&outcome));
    }
    Ok(match outcome {
        UpdateOutcome::NeedsRecovery { .. } => ExitCode::from(4),
        UpdateOutcome::NotExchanged { .. } if !recovering => ExitCode::from(4),
        _ => ExitCode::SUCCESS,
    })
}
pub(super) enum FileConfirmation<'a> {
    None,
    PlainText,
    SensitiveNames(&'a [String]),
}

pub(super) fn file_operation(
    cli: &Cli,
    host: &HostContext,
    local: &LocalConfig,
    profiles: &[String],
    request: Request,
    write: bool,
    confirmation: FileConfirmation<'_>,
) -> dort_core::Result<ExitCode> {
    let removal = match &request {
        Request::Unmanage {
            id,
            mode: UnmanageMode::Remove,
            ..
        } => Some(id.clone()),
        _ => None,
    };
    let plan = planner::plan(crate::services::observe(
        host,
        local,
        cli.repo.as_deref(),
        profiles,
        request,
    )?);
    if !write || cli.dry_run || plan.has_blockers() {
        if cli.json {
            print_git_json(&plan)?;
        } else {
            print!("{}{}", plan.human(), drift_hint(&plan, false));
        }
        return Ok(ExitCode::from(if plan.has_blockers() { 4 } else { 0 }));
    }
    if !cli.json {
        print!("{}", plan.human());
    }
    // A supplied legacy guard must match. Approval binds the preview's ID internally.
    if let Some(id) = &removal {
        if cli.confirm_remove.as_ref().is_some_and(|value| value != id) {
            return Err(Error::Invalid(
                "--confirm-remove does not match the selected mapping ID".into(),
            ));
        }
    } else if cli.confirm_remove.is_some() {
        return Err(Error::Invalid(
            "--confirm-remove is only valid for remove mode".into(),
        ));
    }
    let approval = if plan.requires_plain_text_confirmation() {
        if !cli.yes && interactive(cli) {
            if !super::confirmed("Adopt into the repository as plain text? [y/N] ")? {
                return Err(Error::Invalid("Adoption not approved".into()));
            }
        } else {
            if !matches!(confirmation, FileConfirmation::PlainText) {
                return Err(Error::Invalid(
                    "File may contain a secret. Preview with --dry-run, then use --confirm-plain-text to adopt it as plain text".into(),
                ));
            }
            approve(cli)?;
        }
        crate::services::FileApproval::from_plain_text_plan(plan)?
    } else if let FileConfirmation::SensitiveNames(ids) = confirmation {
        let review_needed = plan.sensitive_name_ids().next().is_some();
        let approval = crate::services::FileApproval::from_sensitive_name_plan(plan, ids)
            .map_err(|error| match error {
                Error::Invalid(message) if review_needed => Error::Invalid(format!(
                    "{message}. Preview with --dry-run, then pass --confirm-sensitive-name ID for each listed mapping."
                )),
                error => error,
            })?;
        approve(cli)?;
        approval
    } else {
        approve(cli)?;
        crate::services::FileApproval::from_plan(plan, removal.as_deref())?
    };
    let root = local.select_repository(cli.repo.as_deref())?;
    let tid = record(host, Action::FileChange, Some(&root), vec![], || {
        let id = approval.execute(host, |_| Ok(()))?;
        if id.is_none() {
            dort_core::history::unchanged();
        }
        Ok(id)
    })?;
    mutation_report("files", tid)?;
    Ok(ExitCode::SUCCESS)
}
