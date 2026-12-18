use super::{Completion, Data, FileCounts, ManagedRow, Output, Task};
use crate::services::declared_tools::Source;
use dort_core::{
    batch::Action,
    journal::{Diagnosis, FileWrite},
    model::{FileMode, ManagedFile},
    observation::Entry,
    pins::CommitOid,
    planner::Outcome,
    profiles, sync,
    tools::declaration,
};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

pub enum Update {
    Reload,
    Mappings,
    Pins(Box<sync::Applied>),
    Files(Option<Box<FileWrite>>),
    Tools(Box<declaration::Outcome>),
}

impl Completion {
    pub(super) fn files(operation: &'static str, write: Option<FileWrite>) -> Self {
        Self {
            operation,
            transaction_id: write.as_ref().map(|write| write.transaction_id.clone()),
            repository: None,
            update: Update::Files(write.map(Box::new)),
        }
    }
}

impl FileCounts {
    pub(super) fn from_outcomes<'a>(outcomes: impl Iterator<Item = &'a Outcome>) -> Self {
        let mut counts = Self::default();
        for outcome in outcomes {
            match outcome {
                Outcome::NoOp => counts.linked += 1,
                Outcome::Change => counts.changes += 1,
                Outcome::Blocked => counts.blocked += 1,
            }
        }
        counts.plan_blocked = counts.blocked > 0;
        counts
    }
}

pub struct PreviousMappings {
    root: PathBuf,
    mappings: Arc<[ManagedFile]>,
    active: BTreeSet<String>,
}

impl PreviousMappings {
    #[cfg(test)]
    pub fn refresh(
        self,
        host: &dort_core::context::HostContext,
        repository: Option<&Path>,
        requested: &[String],
    ) -> dort_core::Result<Output> {
        self.refresh_with_progress(host, repository, requested, |_| {})
    }

    pub fn refresh_with_progress(
        self,
        host: &dort_core::context::HostContext,
        repository: Option<&Path>,
        requested: &[String],
        mut progress: impl FnMut(&'static str),
    ) -> dort_core::Result<Output> {
        progress("Reading declarations");
        let mut data = super::declarations(host, repository, requested);
        if data.repository.as_ref() != Some(&self.root) || data.profile_rows.is_empty() {
            return super::load_scoped_with_progress(host, repository, requested, progress)
                .map(Output::Data);
        }
        let active = profiles::active(&data.profile_rows);
        let previous: HashMap<_, _> = self.mappings.iter().map(|m| (&m.id, m)).collect();
        let mut unchanged = BTreeSet::new();
        let mut changed = vec![];
        for mapping in data.file_declarations.iter() {
            if previous.get(&mapping.id) == Some(&mapping)
                && profiles::selected(&mapping.profiles, &self.active)
                    == profiles::selected(&mapping.profiles, &active)
            {
                unchanged.insert(mapping.id.clone());
            } else {
                changed.push(mapping.clone());
            }
        }
        if changed.is_empty() {
            return Ok(Output::Mappings(data, unchanged));
        }
        progress("Checking files");
        let status = super::changed_status(host, &self.root, requested, &changed, &unchanged);
        if status.error.is_some() {
            return super::load_scoped_with_progress(host, repository, requested, progress)
                .map(Output::Data);
        }
        data.install_files(status);
        Ok(Output::Mappings(data, unchanged))
    }
}

impl Data {
    pub fn refresh_mappings(&self) -> Task {
        let Some(root) = self
            .repository
            .as_ref()
            .filter(|_| self.files_error.is_none())
        else {
            return Task::Refresh;
        };
        Task::RefreshMappings(Box::new(PreviousMappings {
            root: root.clone(),
            mappings: self.file_declarations.clone(),
            active: profiles::active(&self.profile_rows),
        }))
    }

    pub fn reuse_unchanged(&mut self, previous: &mut Data, unchanged: &BTreeSet<String>) {
        for (file, row) in previous.files.iter().zip(&previous.managed) {
            if unchanged.contains(&row.id) {
                self.files.push(file.clone());
                self.managed.push(row.clone());
            }
        }
        self.history = std::mem::take(&mut previous.history);
        self.operation_history = previous.operation_history.take();
        self.history_error = previous.history_error.take();
        self.environments = std::mem::take(&mut previous.environments);
        self.generated_recovery = previous.generated_recovery.take();
        self.conversion_recovery = previous.conversion_recovery.take();
        self.recount();
    }

    fn matches_write(&self, manifest: &Entry, config: &Entry) -> bool {
        self.repository.as_deref() == manifest.path.parent()
            && self.tools_source.as_ref() == Some(&Source::from_entries(manifest, config))
            && self.files_error.is_none()
            && self
                .overview
                .as_ref()
                .is_some_and(|overview| overview.files.is_some())
    }

    pub(super) fn install_write_history(&mut self, history: Vec<Diagnosis>) {
        self.history = history;
        self.history_error = None;
        self.generated_recovery = None;
        self.conversion_recovery = None;
    }

    fn finish_files(&mut self, history: Vec<Diagnosis>) {
        self.install_write_history(history);
        self.recount();
    }

    fn recount(&mut self) {
        if let Some(overview) = &mut self.overview {
            overview.files = Some(FileCounts::from_outcomes(
                self.managed.iter().filter_map(|row| row.outcome.as_ref()),
            ));
        }
    }

    pub fn apply_pins(&mut self, applied: sync::Applied) -> bool {
        if !self.matches_write(&applied.manifest, &applied.local_config) {
            return false;
        }
        let live = applied.review.action == sync::Action::SwitchToLive;
        let active = profiles::active(&self.profile_rows);
        let mut updates = vec![];
        for link in applied.review.pinned_links {
            let Some(index) = self
                .managed
                .iter()
                .position(|row| row.id == link.id && row.target == link.target)
            else {
                return false;
            };
            let Some(mapping) = self.file_declarations.iter().find(|m| m.id == link.id) else {
                return false;
            };
            if live && !mapping.requires.is_empty() {
                return false;
            }
            let pinned = (!live).then(|| applied.review.candidate.clone());
            let (row, detail) = linked(mapping, link.after, link.target, pinned, &active);
            updates.push((index, row, detail));
        }
        for (index, row, detail) in updates {
            self.managed[index] = row;
            self.files[index].1 = detail;
        }
        self.finish_files(applied.history);
        true
    }

    pub fn apply_files(&mut self, write: FileWrite) -> bool {
        if !self.matches_write(&write.manifest, &write.local_config) {
            return false;
        }
        let root = self.repository.as_ref().expect("verified repository");
        let host = &self.overview.as_ref().expect("verified inventory").host;
        let active = profiles::active(&self.profile_rows);
        let mut declarations = self.file_declarations.clone();
        let updated_manifest = if write.action != Action::Apply {
            let Some(manifest) = write.updated_manifest else {
                return false;
            };
            let mut changed = declarations.to_vec();
            if write.action == Action::Adopt {
                changed.extend_from_slice(&write.mappings);
            } else {
                changed.retain(|file| !write.mappings.iter().any(|removed| removed.id == file.id));
            }
            declarations = Arc::from(changed);
            Some(manifest)
        } else {
            None
        };
        for mapping in write.mappings {
            let position = self.managed.iter().position(|row| row.id == mapping.id);
            if matches!(write.action, Action::Keep | Action::Remove) {
                if let Some(index) = position {
                    self.managed.remove(index);
                    self.files.remove(index);
                }
                continue;
            }
            if mapping.mode != FileMode::Link {
                continue;
            }
            let Some(source) = mapping.source_for(host.platform) else {
                return false;
            };
            let Ok(target) = host.target_path(&mapping.target, Some(root)) else {
                return false;
            };
            let (row, detail) = linked(&mapping, root.join(source), target, None, &active);
            if let Some(index) = position {
                self.managed[index] = row;
                self.files[index].1 = detail;
            } else {
                self.managed.push(row);
                self.files.push((mapping.id, detail));
            }
        }
        if let Some(manifest) = updated_manifest {
            self.record_manifest_write(&manifest, &write.local_config);
        }
        self.file_declarations = declarations;
        self.finish_files(write.history);
        true
    }
}

fn linked(
    mapping: &ManagedFile,
    source: PathBuf,
    target: PathBuf,
    pinned: Option<CommitOid>,
    active: &BTreeSet<String>,
) -> (ManagedRow, String) {
    let selected = profiles::selected(&mapping.profiles, active);
    let state = if !selected {
        "No longer selected"
    } else if pinned.is_some() {
        "Pinned"
    } else {
        "Linked"
    };
    let detail = if selected {
        format!(
            "{} [NoOp]\nSource: Some({source:?}) [Some(Regular)]\nTarget: {target:?} [Some(Symlink)]\n",
            mapping.id
        )
    } else {
        format!(
            "No longer selected. Profiles: {}",
            mapping.profiles.join(", ")
        )
    };
    (
        ManagedRow {
            outcome: selected.then_some(Outcome::NoOp),
            id: mapping.id.clone(),
            mode: FileMode::Link,
            source: (selected || pinned.is_none()).then_some(source),
            target,
            state,
            source_kind: if selected {
                "Regular file"
            } else {
                "Repository source"
            },
            target_kind: "Symbolic link",
            blockers: vec![],
            pinned,
        },
        detail,
    )
}
