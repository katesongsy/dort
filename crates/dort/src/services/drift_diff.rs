use super::presentation::safe;
use dort_core::{
    backups::{VersionDestination, VersionReview},
    context::HostContext,
    observation::Kind,
    planner::{FileSnapshot, Plan, Request, UnmanageMode},
};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

const CONTEXT: usize = 3;

pub struct Files {
    repository: PathBuf,
    files: Vec<FileSnapshot>,
}

fn eligible<'a>(
    plans: impl IntoIterator<Item = &'a Plan>,
) -> Option<Vec<(&'a Path, &'a FileSnapshot)>> {
    let mut found = vec![];
    for plan in plans {
        if !matches!(
            plan.inputs.request,
            Request::Unmanage {
                mode: UnmanageMode::Keep,
                ..
            }
        ) {
            return None;
        }
        for file in &plan.files {
            if file
                .drift
                .as_ref()
                .is_some_and(|d| d.found == Kind::Regular)
                && let Some(snapshot) = plan.inputs.files.iter().find(|s| s.mapping.id == file.id)
            {
                found.push((plan.inputs.repository.as_path(), snapshot));
            }
        }
    }
    Some(found)
}

pub fn available<'a>(plans: impl IntoIterator<Item = &'a Plan>) -> bool {
    eligible(plans).is_some_and(|files| !files.is_empty())
}

impl Files {
    pub fn from_plans<'a>(plans: impl IntoIterator<Item = &'a Plan>) -> Option<Self> {
        let files = eligible(plans)?;
        Some(Self {
            repository: files.first()?.0.to_owned(),
            files: files.into_iter().map(|(_, file)| file.clone()).collect(),
        })
    }

    pub fn render(&self, host: &HostContext) -> String {
        let mut text = String::from(
            "Compare copies (read only). This shows file contents.\nSource shows the repository copy. Local shows the Home copy.\nControl characters such as tabs are shown escaped.\n",
        );
        for file in &self.files {
            let _ = write!(
                text,
                "\n{}\nLocal copy: {}\nSource copy: {}\n",
                safe(&file.mapping.id),
                safe(&file.target_path.display().to_string()),
                safe(
                    &file
                        .source_path
                        .as_ref()
                        .map_or_else(String::new, |p| p.display().to_string())
                ),
            );
            match dort_core::discovery::drift_copies(host, &self.repository, file) {
                Ok(copies) => compare(
                    &mut text,
                    copies.source(),
                    copies.local(),
                    "Source",
                    "Local",
                ),
                Err(reason) => {
                    let _ = writeln!(text, "No diff shown. {}.", safe(&reason));
                }
            }
        }
        text.push_str("\nEnd of comparison\n");
        text
    }
}

pub fn saved_version(review: &VersionReview) -> String {
    let mut text = String::from("Compare saved version\n");
    let path = |path: &Path| safe(&path.display().to_string());
    match review.destination() {
        VersionDestination::Ordinary { path: file } => {
            let _ = writeln!(text, "File: {}", path(file));
        }
        VersionDestination::LinkedSource {
            home_link,
            path: source,
            other_mapped_paths,
        } => {
            let _ = writeln!(
                text,
                "Home link: {}\nRepository file to replace: {}",
                path(home_link),
                path(source)
            );
            if !other_mapped_paths.is_empty() {
                text.push_str("Other Home paths mapped to this source (may not be live):\n");
                for other in other_mapped_paths {
                    let _ = writeln!(text, "  {}", path(other));
                }
            }
            text.push_str("The Home links and dort.toml stay unchanged. Other live links to this source see the new contents.\n");
        }
    }
    text.push('\n');
    compare(
        &mut text,
        review.saved(),
        review.current(),
        "Saved",
        "Current",
    );
    if review.can_restore() {
        text.push_str("\nRestore replaces this file with the saved version. Dort keeps the current contents as a saved copy.\n");
    } else if review.current() != review.saved() {
        text.push_str(
            "\nRestore requires the file and Dort state to be on the same supported filesystem.\n",
        );
    }
    text
}

fn compare(text: &mut String, source: &str, local: &str, source_label: &str, local_label: &str) {
    if source == local {
        let _ = writeln!(
            text,
            "The {} copy matches the {} copy.",
            local_label.to_lowercase(),
            source_label.to_lowercase()
        );
        return;
    }
    let (source_lines, source_newline) = text_lines(source);
    let (local_lines, local_newline) = text_lines(local);
    if source_lines != local_lines {
        let (source, local) = (&source_lines, &local_lines);
        let prefix = source.iter().zip(local).take_while(|(a, b)| a == b).count();
        let suffix = source[prefix..]
            .iter()
            .rev()
            .zip(local[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let _ = writeln!(text, "First different line: {}", prefix + 1);
        lines(
            text,
            "Same",
            &source[prefix.saturating_sub(CONTEXT)..prefix],
        );
        lines(text, source_label, &source[prefix..source.len() - suffix]);
        lines(text, local_label, &local[prefix..local.len() - suffix]);
        let after = source.len() - suffix;
        lines(
            text,
            "Same",
            &source[after..source.len().min(after + CONTEXT)],
        );
    }
    if source_newline != local_newline {
        let (with, without) = if source_newline {
            (source_label.to_lowercase(), local_label.to_lowercase())
        } else {
            (local_label.to_lowercase(), source_label.to_lowercase())
        };
        let _ = writeln!(
            text,
            "The {with} copy ends with a newline; the {without} copy does not."
        );
    }
}

fn text_lines(text: &str) -> (Vec<&str>, bool) {
    let body = text.strip_suffix('\n');
    let lines = match body.unwrap_or(text) {
        "" if body.is_none() => vec![],
        body => body.split('\n').collect(),
    };
    (lines, body.is_some())
}

fn lines(text: &mut String, label: &str, lines: &[&str]) {
    for line in lines {
        let _ = writeln!(text, "{label} | {}", safe(line));
    }
}

#[cfg(test)]
mod tests {
    use super::compare;

    fn diff(source: &str, local: &str) -> String {
        let mut text = String::new();
        compare(&mut text, source, local, "Source", "Local");
        text
    }

    #[test]
    fn comparison_shows_the_changed_block_with_context_and_line_endings() {
        let source = "1\n2\n3\n4\nold\n6\n7\n8\n9\n";
        let local = "1\n2\n3\n4\nnew\tline\r\n6\n7\n8\n9";
        assert_eq!(
            diff(source, local),
            "First different line: 5\nSame | 2\nSame | 3\nSame | 4\nSource | old\nLocal | new\\tline\\r\nSame | 6\nSame | 7\nSame | 8\nThe source copy ends with a newline; the local copy does not.\n"
        );
        assert_eq!(
            diff("a\n", "a\n"),
            "The local copy matches the source copy.\n"
        );
        assert_eq!(diff("", "a"), "First different line: 1\nLocal | a\n");
        assert_eq!(
            diff("a", "a\n"),
            "The local copy ends with a newline; the source copy does not.\n"
        );
    }
}
