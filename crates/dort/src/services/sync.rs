use dort_core::{Result, context::HostContext, sync};
use std::path::Path;

pub const RESTORE_LABEL: &str = "Restore pinned version";
pub const CLEANUP_LABEL: &str = "Clean up old versions";

pub enum Preview {
    Fetch(Box<sync::FetchPreview>),
    Change(Box<sync::Preview>),
    Cleanup(Box<sync::CleanupPreview>),
}

pub enum Approval {
    Fetch(Box<sync::FetchApproval>),
    Change(Box<sync::Approval>),
    Cleanup(Box<sync::CleanupApproval>),
}

pub fn fetch(
    host: &HostContext,
    repo: &Path,
    remote: Option<&str>,
    branch: Option<&str>,
) -> Result<sync::FetchPreview> {
    sync::FetchPreview::prepare(
        host,
        repo,
        &crate::environment::resolve_git()?,
        remote,
        branch,
    )
}

#[derive(Clone, Copy)]
pub enum FileAction {
    Pin,
    Repair,
    SwitchToLive,
}

impl FileAction {
    pub fn review(self, host: &HostContext, repo: &Path, id: &str) -> Result<sync::Preview> {
        match self {
            Self::Pin => sync::Preview::pin(host, repo, &crate::environment::resolve_git()?, id),
            Self::Repair => {
                let git = crate::environment::resolve_git().ok();
                sync::Preview::repair_with_git(host, repo, git.as_deref(), id)
            }
            Self::SwitchToLive => sync::Preview::switch_to_live(host, repo, id),
        }
    }

    pub fn review_marked(
        self,
        host: &HostContext,
        repo: &Path,
        ids: Vec<String>,
    ) -> Result<sync::Preview> {
        match self {
            Self::Pin => {
                sync::Preview::pin_marked(host, repo, &crate::environment::resolve_git()?, ids)
            }
            Self::SwitchToLive => sync::Preview::switch_to_live_marked(host, repo, ids),
            Self::Repair => Err(dort_core::Error::Invalid(
                "Repair pin acts on one file.".into(),
            )),
        }
    }
}

impl Preview {
    pub fn human(&self) -> String {
        match self {
            Self::Fetch(preview) => preview.review().human(),
            Self::Cleanup(preview) => preview.review().human(),
            Self::Change(preview) if preview.review().action == sync::Action::Activate => {
                format!("New version available\n{}", preview.review().human())
            }
            Self::Change(preview) => preview.review().human(),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Fetch(_) => "Check incoming",
            Self::Cleanup(_) => CLEANUP_LABEL,
            Self::Change(preview) => match preview.review().action {
                sync::Action::Pin if preview.review().pinned_links.len() > 1 => "Pin marked files",
                sync::Action::Pin => "Pin version",
                sync::Action::Repair => "Repair pin",
                sync::Action::Activate => "Activate pinned version",
                sync::Action::SwitchToLive if preview.review().pinned_links.len() > 1 => {
                    "Switch marked files to live"
                }
                sync::Action::SwitchToLive => "Switch to live",
                sync::Action::RestoreVersion => RESTORE_LABEL,
            },
        }
    }

    pub fn blocked(&self) -> bool {
        matches!(self, Self::Cleanup(preview) if preview.review().remove.is_empty())
    }

    pub fn approve(self) -> Result<Approval> {
        match self {
            Self::Fetch(preview) => Ok(Approval::Fetch(Box::new(preview.approve()))),
            Self::Change(preview) => Ok(Approval::Change(Box::new(preview.approve()))),
            Self::Cleanup(preview) => preview
                .approve()
                .map(|approval| Approval::Cleanup(Box::new(approval)))
                .ok_or_else(|| dort_core::Error::Invalid("No unused copies to remove.".into())),
        }
    }
}
