//! File reviews built from typed plans.
use dort_core::planner::{Effect, Outcome, Plan, Request, UnmanageMode};
use std::fmt::Write;

pub(super) fn file_action(request: &Request) -> &'static str {
    match request {
        Request::Apply => "Apply file links",
        Request::Adopt { .. } => "Adopt file",
        Request::Unmanage {
            mode: UnmanageMode::Keep,
            ..
        } => "Keep local file",
        Request::Unmanage {
            mode: UnmanageMode::Remove,
            ..
        } => "Remove managed link",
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
            for effect in &file.effects {
                describe_effect(&mut text, effect);
            }
            if file.requires_removal_acknowledgement {
                text.push_str("  Removing this link requires a separate confirmation.\n");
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
        Request::Unmanage { .. } => text.push_str("\nThe repository copy stays in place.\n"),
        Request::Apply => {}
    }
    text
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
            "  Replace link with a copy: {source:?} to {target:?} (permissions: {permissions})"
        ),
        Effect::RemoveDestination { target } => writeln!(text, "  Remove link: {target:?}"),
    };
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
