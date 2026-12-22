use super::actions::{Output, Pending};
use crate::services::{declared_tools, presentation};
use dort_core::{Result, context::HostContext, environment};
use std::path::PathBuf;

pub enum Destination {
    Environment {
        root: PathBuf,
        profiles: Vec<String>,
        resume: bool,
    },
}

pub struct Preview {
    pub tools: declared_tools::CheckPreview,
    pub destination: Destination,
}

pub struct Approval {
    tools: declared_tools::CheckApproval,
    destination: Destination,
}

impl Preview {
    pub fn scope(&self) -> (&std::path::Path, &std::collections::BTreeSet<String>) {
        let review = self.tools.review();
        (&review.scope.manifest, &review.scope.active_profiles)
    }

    pub fn finish_or_review(self) -> Result<Output> {
        Ok(Output::Preview(Pending::FullCheck(Box::new(self))))
    }

    pub fn cancel(&self, state: &super::declared_tools::State) -> Option<super::actions::Task> {
        match &self.destination {
            Destination::Environment { resume, .. } => Some(super::actions::Task::Environment {
                resume: *resume,
                check: state.environment_check(),
            }),
        }
    }

    pub fn human(&self) -> String {
        format!(
            "Check environment\n\n{}\n\nOnly checks run. Applying files or installing packages needs separate approval.",
            presentation::check_scope(&self.tools.review())
        )
    }

    pub fn approve(self) -> Approval {
        Approval {
            tools: self.tools.approve(),
            destination: self.destination,
        }
    }
}

impl Approval {
    pub fn execute_with_progress(
        self,
        host: &HostContext,
        mut work_observer: impl FnMut(&str, Option<(usize, usize)>),
    ) -> Result<Output> {
        let checked = self
            .tools
            .check_with_progress(host, |label, position, total| {
                work_observer(label, Some((position, total)));
            })?;
        match self.destination {
            Destination::Environment {
                root,
                profiles,
                resume,
            } => {
                let preview = environment::Preview::prepare_with_scripts(
                    host,
                    &root,
                    &profiles,
                    resume,
                    checked.environment.as_deref(),
                    Some(&crate::environment::script_context()),
                )?;
                Ok(Output::EnvironmentChecked {
                    preview: Box::new(preview),
                    checked,
                })
            }
        }
    }
}
