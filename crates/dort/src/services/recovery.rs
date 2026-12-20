use dort_core::{
    Result,
    context::HostContext,
    generated::{ConversionLocation, UpdateLocation, pending_conversion, pending_update},
    journal::{self, Diagnosis},
};

use std::{collections::BTreeMap, path::PathBuf};

pub struct Status {
    pub operation_history: Option<super::history::Snapshot>,
    pub environments: BTreeMap<PathBuf, String>,
    pub transactions: Result<Vec<Diagnosis>>,
    pub update: Result<Option<UpdateLocation>>,
    pub conversion: Result<Option<ConversionLocation>>,
}

impl Status {
    pub fn read(host: &HostContext, all: bool, verify: bool) -> Self {
        Self {
            operation_history: None,
            environments: BTreeMap::new(),
            transactions: if verify {
                journal::diagnose(host)
            } else if all {
                journal::indexed_diagnoses(host)
            } else {
                journal::diagnose_gate(host)
            },
            update: pending_update(host),
            conversion: pending_conversion(host),
        }
    }

    pub fn read_for_tui(host: &HostContext) -> Self {
        Self::read_for_tui_with_progress(host, |_| {})
    }

    pub fn read_for_tui_with_progress(
        host: &HostContext,
        mut progress: impl FnMut(&'static str),
    ) -> Self {
        progress("Checking operation history");
        Self::read_environments(host, Self::recent(host), &mut progress)
    }

    fn recent(host: &HostContext) -> Self {
        Self {
            operation_history: None,
            environments: BTreeMap::new(),
            transactions: journal::diagnose_gate(host),
            update: pending_update(host),
            conversion: pending_conversion(host),
        }
    }

    pub fn read_for_recovery_with_progress(
        host: &HostContext,
        mut progress: impl FnMut(&'static str),
    ) -> Self {
        progress("Checking operation history");
        let mut status = Self::recent(host);
        if let Ok(rows) = &mut status.transactions {
            progress("Checking recovery actions");
            dort_core::recovery::check_actions(host, rows);
        }
        progress("Reading action history");
        status.operation_history = Some(super::history::Snapshot::read_page(host, None));
        Self::read_environments(host, status, &mut progress)
    }

    fn read_environments(
        host: &HostContext,
        mut status: Self,
        progress: &mut impl FnMut(&'static str),
    ) -> Self {
        if let Ok(local) = dort_core::local::LocalConfig::load(host)
            && !local.repositories.is_empty()
        {
            progress("Reading environment runs");
            for repo in local.repositories.values() {
                use dort_core::environment::Run;
                match Run::latest(host, &repo.root) {
                    Ok(Some(run)) if !run.abandoned() && !run.complete() => {
                        status.environments.insert(
                            repo.root.clone(),
                            "Run unfinished. Review the saved run.".into(),
                        );
                    }
                    Err(_) => {
                        status.environments.insert(
                            repo.root.clone(),
                            "Saved run unavailable. Refresh to retry.".into(),
                        );
                    }
                    _ => {}
                }
            }
        }
        status
    }
    pub fn blocks_writes(&self) -> bool {
        !matches!(self.update, Ok(None))
            || !matches!(self.conversion, Ok(None))
            || self
                .transactions
                .as_ref()
                .map_or(true, |rows| rows.iter().any(Diagnosis::blocks_writes))
    }
}
