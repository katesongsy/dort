//! File reviews built from typed plans.
use dort_core::{
    handoff::{self, Comparison, Preview as HandoffPreview, Row as HandoffRow},
    observation::Kind,
    planner::{DriftPolicy, Effect, FilePlan, Outcome, Plan, Request, UnmanageMode},
};
use std::fmt::Write;

pub(super) fn file_action(request: &Request) -> &'static str {
    match request {
        Request::Apply => "Apply file links",
        Request::Adopt { .. } => "Adopt file",
        Request::Unmanage {
            mode: UnmanageMode::Keep,
            ..
        } => "Unmanage",
        Request::Unmanage {
            mode: UnmanageMode::Remove,
            ..
        } => "Delete file",
    }
}

pub(super) fn files_report(plan: &Plan) -> String {
    let mut changed = Vec::new();
    let mut blocked = Vec::new();
    let mut separate = Vec::new();
    let mut ready = 0;
    for file in &plan.files {
        match file.outcome {
            Outcome::Change => changed.push(file),
            Outcome::Blocked => blocked.push(file),
            Outcome::NoOp if file.note.is_some() => separate.push(file),
            Outcome::NoOp => ready += 1,
        }
    }
    let profiles = plan
        .inputs
        .active_profiles
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "Files to change: {}\nAlready up to date: {ready}\nBlocked files: {}\nRepository: {:?}\nProfiles: {profiles}\n",
        changed.len(),
        blocked.len(),
        plan.inputs.repository,
    );
    if !blocked.is_empty() {
        text.push_str("\nNeeds attention:\n");
        for file in blocked {
            let _ = writeln!(text, "{}:", file.id);
            for reason in &file.blockers {
                let _ = writeln!(text, "  Blocker: {reason}");
            }
            if let Some(input) = plan
                .inputs
                .files
                .iter()
                .find(|input| input.mapping.id == file.id)
            {
                if let Some(source) = &input.source_path {
                    let _ = writeln!(text, "  Source: {source:?}");
                }
                let _ = writeln!(text, "  Destination: {:?}", input.target_path);
            }
            if let Some(note) = file.note {
                let _ = writeln!(text, "  {note}");
            }
        }
    }
    if !changed.is_empty() {
        text.push_str("\nWhat will change:\n");
        for file in changed {
            let _ = writeln!(text, "{}:", file.id);
            if file.destructive
                && matches!(plan.inputs.request, Request::Apply | Request::Adopt { .. })
            {
                text.push_str(
                    "  Warning: Replace the local file with a link after backing it up.\n",
                );
            }
            if file.requires_plain_text_confirmation {
                text.push_str("  Warning: This file may contain a secret. Adoption saves a plain-text copy.\n");
            }
            if file.requires_sensitive_name_confirmation {
                text.push_str("  The destination name looks sensitive. Confirm this mapping only if it is safe to link.\n");
            }
            unmanage_notes(&mut text, plan, file);
            for effect in &file.effects {
                describe_effect(&mut text, effect);
            }
            if file.requires_removal_acknowledgement {
                text.push_str("  Deleting requires a separate confirmation.\n");
            }
        }
    }
    if !separate.is_empty() {
        text.push_str("\nReviewed separately:\n");
        for file in separate {
            if let Some(note) = file.note {
                let _ = writeln!(text, "{}: {note}", file.id);
            }
        }
    }
    if !plan.inputs.inactive_links.is_empty() {
        text.push_str("\nOutside the selected profiles:\n");
        for link in &plan.inputs.inactive_links {
            let _ = writeln!(
                text,
                "{}: Keep {:?} in place ({}).",
                link.id,
                link.target,
                link.profiles.join(", ")
            );
        }
    }
    match plan.inputs.request {
        Request::Adopt { .. } => {
            text.push_str("\nReview file contents privately before adopting.\n")
        }
        Request::Unmanage { .. } | Request::Apply => {}
    }
    text
}

pub(super) fn shared_drift_choices(files: &[&FilePlan]) -> Vec<DriftPolicy> {
    let mut blocked = files.iter().copied().filter(|f| !f.blockers.is_empty());
    let Some(first) = blocked.next() else {
        return vec![];
    };
    first
        .drift_choices()
        .iter()
        .copied()
        .filter(|choice| blocked.clone().all(|f| f.drift_choices().contains(choice)))
        .collect()
}

pub(super) fn unmanage_batch_report(plan: &dort_core::batch::Plan) -> String {
    let (action, key) = if plan.inputs.action == dort_core::batch::Action::Keep {
        ("Unmanage", 'u')
    } else {
        ("Delete", 'd')
    };
    let mut text = format!(
        "{action} marked files\nSelected files: {}\nOne approval / one transaction\n\n",
        plan.items.len()
    );
    let files: Vec<_> = plan.items.iter().flat_map(|item| &item.files).collect();
    if plan.blockers.is_empty()
        && files.iter().any(|f| !f.drift_choices().is_empty())
        && shared_drift_choices(&files).is_empty()
    {
        let _ = writeln!(
            text,
            "Review each file separately. Press Esc, then x to clear the marks.\nSelect a file and press {key} to review {action} for that file.\n"
        );
    }
    for blocker in &plan.blockers {
        let _ = writeln!(text, "Blocker: {blocker}");
    }
    for item in &plan.items {
        text.push_str(&files_report(item));
        text.push('\n');
    }
    text
}

fn unmanage_notes(text: &mut String, plan: &Plan, file: &FilePlan) {
    let Request::Unmanage { mode, drift, .. } = plan.inputs.request else {
        return;
    };
    let Some(input) = plan.inputs.files.iter().find(|i| i.mapping.id == file.id) else {
        return;
    };
    if let Some(found) = &file.drift {
        let _ = writeln!(
            text,
            "  Expected: a link to {:?}\n  Found: {}",
            found.expected_link,
            found.found_label()
        );
        if drift == DriftPolicy::KeepLocal {
            let _ = writeln!(text, "  Keep local copy unchanged: {:?}", input.target_path);
        }
    }
    if input
        .destination
        .as_ref()
        .is_some_and(|d| d.kind == Kind::Missing)
    {
        text.push_str(if mode == UnmanageMode::Keep {
            "  The local file is missing. Dort restores it from the repository copy.\n"
        } else {
            "  The local file is already missing. It stays absent.\n"
        });
    }
    let missing = input
        .source
        .as_ref()
        .is_some_and(|s| s.kind == Kind::Missing);
    for source in &input.sources {
        if missing && input.source_path.as_ref() == Some(&source.path) {
            continue;
        }
        if let Some(reason) = source.kept_because() {
            let _ = writeln!(
                text,
                "  Keep the repository file {:?}: {reason}",
                source.path
            );
        }
    }
    if missing {
        text.push_str("  The repository file is already missing.\n");
    }
}

fn describe_effect(text: &mut String, effect: &Effect) {
    let _ = match effect {
        Effect::Backup { path } => writeln!(text, "  Back up: {path:?}"),
        Effect::EnsureParents { path, permissions } => writeln!(
            text,
            "  Create missing parent folders for: {path:?}\n    Permissions: {permissions}"
        ),
        Effect::CopySource {
            from,
            to,
            permissions,
        } => writeln!(
            text,
            "  Copy into repository: {from:?} to {to:?} (permissions: {permissions})"
        ),
        Effect::AddMapping { manifest, mapping } => writeln!(
            text,
            "  Add file entry: {} in {manifest:?}\n    Profiles: {}\n    Required tools: {}",
            mapping.id,
            mapping.profiles.join(", "),
            if mapping.requires.is_empty() {
                "None".into()
            } else {
                mapping.requires.join(", ")
            }
        ),
        Effect::RemoveMapping { manifest, id } => {
            writeln!(text, "  Remove file entry: {id} from {manifest:?}")
        }
        Effect::Link { target, source } => {
            writeln!(text, "  Link: {target:?}\n    Points to: {source:?}")
        }
        Effect::Materialize {
            source,
            target,
            permissions,
        } => writeln!(
            text,
            "  Restore local copy: {source:?} to {target:?} (permissions: {permissions})"
        ),
        Effect::RemoveDestination { target } => {
            writeln!(text, "  Delete local destination: {target:?}")
        }
        Effect::RemoveSource { path } => writeln!(text, "  Remove repository file: {path:?}"),
    };
}

fn path_or_unavailable(path: Option<&std::path::Path>) -> String {
    path.map_or_else(|| "Unavailable".into(), |path| path.display().to_string())
}

fn comparison_label(comparison: Option<&Comparison>) -> &'static str {
    match comparison {
        Some(Comparison::Same) => "Same contents",
        Some(Comparison::Different) => "Different contents",
        Some(Comparison::Unavailable) => "Unavailable (previous file could not be read)",
        None => "Not compared",
    }
}

fn handoff_row(text: &mut String, action: handoff::Action, row: &HandoffRow) {
    let _ = writeln!(text, "{}:", row.id);
    let _ = writeln!(
        text,
        "  Home link: {}",
        path_or_unavailable(row.target.as_deref())
    );
    match action {
        handoff::Action::Unmanage => {
            let _ = writeln!(
                text,
                "  Installed link: {}",
                path_or_unavailable(row.previous.as_deref())
            );
            let _ = writeln!(
                text,
                "  Previous repository: {}",
                path_or_unavailable(row.owner.as_deref())
            );
            if row.blocker.is_none() {
                if let Some(commit) = &row.release {
                    let _ = writeln!(
                        text,
                        "  Action: Copy retained pinned version to a regular file"
                    );
                    let _ = writeln!(text, "  Release pin: {}", commit.as_str());
                } else {
                    let _ = writeln!(text, "  Action: Copy installed file to a regular file");
                }
            }
        }
        handoff::Action::TakeOver => {
            let _ = writeln!(
                text,
                "  Previous link: {}",
                path_or_unavailable(row.previous.as_deref())
            );
            let _ = writeln!(
                text,
                "  Proposed link: {}",
                path_or_unavailable(row.proposed.as_deref())
            );
            let _ = writeln!(
                text,
                "  Previous repository: {}",
                path_or_unavailable(row.owner.as_deref())
            );
            if row.blocker.is_none() {
                let _ = writeln!(text, "  Action: Link to new repository");
            }
            let _ = writeln!(
                text,
                "  Comparison: {}",
                comparison_label(row.comparison.as_ref())
            );
            match &row.release {
                Some(commit) => {
                    let _ = writeln!(text, "  Release pin: {}", commit.as_str());
                }
                None => {
                    let _ = writeln!(text, "  Release pin: None");
                }
            }
        }
    }
    if let Some(blocker) = &row.blocker {
        let _ = writeln!(text, "  Blocker: {blocker}");
    }
    text.push('\n');
}

pub(super) fn handoff_report(preview: &HandoffPreview) -> String {
    let rows = preview.rows();
    let verified = rows.iter().filter(|row| row.blocker.is_none()).count();
    let skipped = rows.len().saturating_sub(verified);
    let releases = rows
        .iter()
        .filter_map(|row| {
            row.release
                .as_ref()
                .map(|commit| format!("{} at {}", row.id, commit.as_str()))
        })
        .collect::<Vec<_>>();
    let mut text = format!(
        "{}\nVerified links: {verified}\nSkipped entries: {skipped}\nReleased pins: {}\n",
        preview.action().label(),
        if releases.is_empty() {
            "None".to_owned()
        } else {
            releases.join(", ")
        }
    );
    if !preview.blockers().is_empty() {
        text.push_str("\nNeeds attention:\n");
        for blocker in preview.blockers() {
            let _ = writeln!(text, "Blocker: {blocker}");
        }
    }
    if !rows.is_empty() {
        text.push_str("\nLinks:\n");
        for row in rows {
            handoff_row(&mut text, preview.action(), row);
        }
    }
    text.push_str("The repository files, manifest, registration and history stay in place.\n");
    text
}

pub(super) fn apply_takeover_report(
    handoff: &HandoffPreview,
    apply: Option<&dort_core::batch::Plan>,
) -> String {
    let mut text = String::from("Review force take over and apply\nNothing has changed yet.\n");
    text.push_str(&handoff_report(handoff));
    match apply {
        Some(plan) => {
            text.push_str("\nThen apply these remaining files:\n");
            for item in &plan.items {
                for file in &item.files {
                    if !matches!(file.outcome, Outcome::Change) {
                        continue;
                    }
                    let _ = writeln!(text, "{}:", file.id);
                    if file.destructive {
                        text.push_str(
                            "  Warning: Replace the local file with a link after backing it up.\n",
                        );
                    }
                    for effect in &file.effects {
                        describe_effect(&mut text, effect);
                    }
                }
            }
        }
        None => text.push_str("\nNo remaining file changes after takeover.\n"),
    }
    text.push_str("\nOne approval takes over these links once, then applies the remaining files as a separate operation. Recovery can undo each operation.\n");
    text
}

pub fn effects_report(report: &str) -> String {
    let mut lines = report.lines();
    let mut ordered = String::new();
    if let Some(heading) = lines.next() {
        ordered.push_str(heading);
        ordered.push('\n');
    }
    let (warnings, effects): (Vec<_>, Vec<_>) =
        lines.partition(|line| line.starts_with("Warning: "));
    let mut shown = std::collections::HashSet::new();
    for line in warnings
        .into_iter()
        .filter(|line| shown.insert(*line))
        .chain(effects)
    {
        ordered.push_str(line);
        ordered.push('\n');
    }
    ordered
}
