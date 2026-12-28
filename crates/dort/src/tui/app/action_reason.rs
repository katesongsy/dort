use super::{App, Tab, Tool};
use crate::tui::inventory::Page as FilesPage;
use crate::tui::shell::Action;

impl App {
    pub fn action_reason(&self, action: Action) -> Option<&'static str> {
        match action {
            Action::OpenExternal(tool) if self.dry_run => Some(tool.dry_run_reason()),
            Action::OpenExternal(Tool::Lazygit)
                if self.external_tool_root(Tool::Lazygit).is_none() =>
            {
                Some("Choose a Git repository first.")
            }
            Action::GitIncoming | Action::GitVersions | Action::GitCleanup
                if self.git_view.root.as_ref().is_none_or(|root| {
                    self.data
                        .as_ref()
                        .is_none_or(|data| !data.known_roots.contains(root))
                }) =>
            {
                Some("Choose a registered Git repository.")
            }
            Action::Pin
            | Action::PinMarked
            | Action::RepairPin
            | Action::SwitchToLive
            | Action::SwitchToLiveMarked
                if !self.registered_repository() =>
            {
                Some("Choose a registered repository.")
            }
            Action::Pin | Action::RepairPin
                if self.tab != Tab::Files || self.files_page != FilesPage::Managed =>
            {
                Some("Select an installed live link in Files / Managed.")
            }
            Action::Pin | Action::RepairPin if !self.selected_pin_eligible() => {
                Some("Select an installed live link in Files / Managed.")
            }
            Action::SwitchToLive
                if !self
                    .selected_managed_row()
                    .is_some_and(|row| row.pinned.is_some() && row.state != "Blocked") =>
            {
                Some("Choose an intact pinned link in Files / Managed.")
            }
            Action::Scripts(_) if !self.registered_repository() => {
                Some("Choose a registered repository.")
            }
            Action::Secrets
                if self
                    .data
                    .as_ref()
                    .and_then(|data| data.repository.as_ref())
                    .is_none()
                    && self.repository.is_none() =>
            {
                Some("Choose a repository first.")
            }
            Action::ToolsSettings if !self.registered_repository() => {
                Some("Choose a registered repository.")
            }
            Action::ToolsInstallMissing if self.tools_view.declared.stale => {
                Some("Check installed again before preparing another install review.")
            }
            Action::ToolsInstallMissing
                if self
                    .tools_view
                    .declared
                    .checked
                    .as_ref()
                    .is_some_and(|c| c.missing() == 0) =>
            {
                Some(
                    "No missing packages were observed. See tool details for unknown results or version differences.",
                )
            }
            Action::ToolsInstallMissing if self.tools_view.declared.checked.is_none() => {
                Some("Check installed first to find missing tools.")
            }
            Action::ToolsCheck
                if self
                    .data
                    .as_ref()
                    .and_then(|d| d.tools.as_ref())
                    .is_some_and(|t| t.as_ref().is_ok_and(Vec::is_empty)) =>
            {
                Some("Add a tool declaration before checking installed tools.")
            }
            Action::ToolsCheck
                if self
                    .data
                    .as_ref()
                    .and_then(|d| d.repository.as_ref())
                    .or(self.repository.as_ref())
                    .is_none() =>
            {
                Some("Choose a repository to check its declared tools.")
            }
            Action::Configure(
                crate::tui::configuration::Kind::CreateProfile
                | crate::tui::configuration::Kind::EditProfileDefaults
                | crate::tui::configuration::Kind::RenameProfile
                | crate::tui::configuration::Kind::DeleteProfile
                | crate::tui::configuration::Kind::File
                | crate::tui::configuration::Kind::EditFile,
            )
            | Action::NewGenerated
            | Action::EditGenerated
            | Action::DeleteGenerated
            | Action::LocalInputs
            | Action::EnvironmentPlan
            | Action::EnvironmentCheck
            | Action::EnvironmentResume
            | Action::EnvironmentRecord
            | Action::EnvironmentAbandon
            | Action::ProfilesPage
                if !self.registered_repository() =>
            {
                Some("Choose a registered repository.")
            }
            Action::Configure(kind)
                if (kind.edits_profile()
                    || kind == crate::tui::configuration::Kind::CreateProfile
                    || kind == crate::tui::configuration::Kind::File)
                    && self
                        .data
                        .as_ref()
                        .is_none_or(|data| data.profile_declarations.is_none()) =>
            {
                Some("Choose a repository with a readable manifest.")
            }
            Action::Configure(kind) if kind.edits_profile() => self.profile_action_reason(),
            Action::SaveProfileChoice => self.profile_action_reason(),
            Action::NewGenerated
            | Action::EditGenerated
            | Action::DeleteGenerated
            | Action::PreviewGenerated
            | Action::LocalInputs
                if self.tab != Tab::Files || self.files_page != FilesPage::Generated =>
            {
                Some("Open Files / Generated.")
            }
            Action::HostValues
                if self.tab != Tab::Files
                    || !matches!(self.files_page, FilesPage::Generated | FilesPage::Templates) =>
            {
                Some("Open Files / Generated or Templates.")
            }
            Action::NewGenerated
                if self
                    .data
                    .as_ref()
                    .is_none_or(|data| data.profile_declarations.is_none()) =>
            {
                Some("Choose a repository with a readable manifest.")
            }
            Action::EditGenerated
                if !self.selected_mapping().is_some_and(|file| {
                    file.mode == dort_core::model::FileMode::Template
                        && (file.template.is_some() || file.source.is_some())
                }) =>
            {
                Some("Select a generated file with a template or a template file.")
            }
            Action::LocalInputs
                if !self.selected_mapping().is_some_and(|file| {
                    file.local_inputs
                        .as_ref()
                        .is_some_and(|names| !names.is_empty())
                }) =>
            {
                Some("Select a generated file with declared local inputs.")
            }
            Action::PreviewGenerated if !self.template_selected() => {
                Some("Select a generated file to preview.")
            }
            Action::DeleteGenerated if !self.template_selected() => {
                Some("Select a generated file to delete.")
            }
            Action::Configure(crate::tui::configuration::Kind::EditFile)
                if self.files_page != FilesPage::Managed || self.selected_mapping().is_none() =>
            {
                Some("Select a displayed file mapping first.")
            }
            Action::ConvertGenerated
                if self.tab != Tab::Files
                    || self.files_page != FilesPage::Managed
                    || !self
                        .selected_mapping()
                        .is_some_and(|file| file.mode == dort_core::model::FileMode::Link) =>
            {
                Some("Select a link mapping in Files / Managed.")
            }
            Action::CheckCurrent
                if !self.loading_repository()
                    && self
                        .data
                        .as_ref()
                        .and_then(|d| d.repository.as_ref())
                        .or(self.repository.as_ref())
                        .is_none() =>
            {
                Some(
                    "Choose a repository first; standalone manifest checks have an independent path and profiles.",
                )
            }
            Action::IgnoreSelected
                if self.tab != Tab::Files
                    || !self.discovering()
                    || crate::tui::tree::selected(self).is_none() =>
            {
                Some(
                    "Select a displayed discovery file or folder after the list finishes updating.",
                )
            }
            Action::ToggleMark | Action::ClearMarks | Action::ExpandAll | Action::CollapseAll
                if self.tab != Tab::Files
                    || !matches!(self.files_page, FilesPage::Managed | FilesPage::Discover) =>
            {
                Some("Marks and folder controls are available in Managed and Discover.")
            }
            Action::BatchAdopt
                if self.tab != Tab::Files
                    || !self.discovering()
                    || self.inventory.candidate_marks.is_empty() =>
            {
                Some("Mark regular files with Space before starting a batch.")
            }
            Action::BatchAdopt
                if self.inventory.candidate_marks.len() > dort_core::batch::MAX_FILES =>
            {
                Some("A batch can hold 32 files. Clear some marks.")
            }
            Action::ApplyMarked
            | Action::PinMarked
            | Action::KeepMarked
            | Action::RemoveMarked
            | Action::SwitchToLiveMarked
                if self.tab != Tab::Files
                    || self.files_page != FilesPage::Managed
                    || self.inventory.managed_marks.is_empty() =>
            {
                Some("Mark managed files with Space before starting a batch.")
            }
            Action::PinMarked | Action::SwitchToLiveMarked
                if self.inventory.managed_marks.len() > dort_core::batch::MAX_FILES =>
            {
                Some("A batch can hold 32 files. Clear some marks.")
            }
            Action::SwitchToLiveMarked if !self.marked_pin_eligible() => {
                Some("Choose intact pinned links in Files / Managed.")
            }
            Action::Keep | Action::Remove | Action::AdoptSelected
                if self.inventory.group.is_some() =>
            {
                Some(
                    "Not eligible for adoption. Select a regular file. Folders can only be marked.",
                )
            }
            Action::Apply if self.tab == Tab::Files && self.files_page == FilesPage::Managed => {
                if self.selected_managed_id().is_none() {
                    Some("Select a managed mapping to apply.")
                } else if self
                    .data
                    .as_ref()
                    .and_then(|d| d.repository.as_ref())
                    .is_none()
                {
                    Some("Choose a repository first.")
                } else {
                    None
                }
            }
            Action::Apply
                if self
                    .data
                    .as_ref()
                    .and_then(|d| d.repository.as_ref())
                    .is_none() =>
            {
                Some("Choose a repository first.")
            }
            Action::UnmanageRepository if !self.registered_repository() => {
                Some("Choose a registered repository.")
            }
            Action::TakeOverLinks if !self.apply_takeover_available() => {
                Some("Available only from a blocked Apply review.")
            }
            Action::KeepLocalCopy | Action::UseSourceCopy | Action::BackUpAndDelete
                if !self.drift_actions().contains(&action) =>
            {
                Some("Available only from an Unmanage or Delete review that offers this choice.")
            }
            Action::ViewDiff if !self.diff_available() => {
                Some("Available only from an Unmanage review of a changed local file.")
            }
            Action::Keep | Action::Remove
                if self.tab != Tab::Files
                    || self.files_page != FilesPage::Managed
                    || !self.visible_file_rows().contains(&self.selected) =>
            {
                Some("Select a managed file.")
            }
            Action::Inspect if self.tab == Tab::Files && self.file_rows_empty() => {
                Some("Select a file first, or clear the filter.")
            }
            Action::Inspect
                if self.tab == Tab::Recovery
                    && !self.visible_history_rows().contains(&self.selected) =>
            {
                Some("Select a row or clear the filter.")
            }
            Action::Inspect if self.tab == Tab::Git && !self.git_view.has_selection() => {
                Some("Select a Git entry, or clear the filter.")
            }
            Action::Inspect if !matches!(self.tab, Tab::Files | Tab::Recovery | Tab::Git) => {
                Some("Select a file or operation record to inspect.")
            }
            Action::ClearFilter if !matches!(self.tab, Tab::Files | Tab::Recovery | Tab::Git) => {
                Some("Filters are available in Files, Recovery and Git.")
            }
            Action::AdoptSelected if self.tab != Tab::Files || !self.discovering() => {
                Some("Select an eligible regular file first.")
            }
            Action::AdoptSelected
                if !crate::tui::discovery_tree::contains(self, self.candidate_selected) =>
            {
                Some("Pick a file from the current list.")
            }
            Action::AdoptSelected => {
                let Some(candidate) = self
                    .discovery
                    .as_ref()
                    .and_then(|d| d.report.candidates.get(self.candidate_selected))
                else {
                    return Some("Pick a file from the current list.");
                };
                match self.managed_destination(&candidate.entry.path) {
                    Some(row) if row.mode == dort_core::model::FileMode::Template => {
                        Some("Already declared. Open Files / Generated for this destination.")
                    }
                    Some(_) => {
                        Some("Already managed. Change the existing entry in Managed instead.")
                    }
                    None if !candidate.supported_for_adoption => Some(
                        "Not eligible for adoption. Only owned regular files with one link can be added.",
                    ),
                    None => None,
                }
            }

            Action::Rollback
                if self.tab != Tab::Recovery
                    || self
                        .history_selection()
                        .is_none_or(|r| !crate::tui::recovery::rollback(r)) =>
            {
                Some("Undo is unavailable. Open operation details to see why.")
            }
            Action::Resume
                if self.tab != Tab::Recovery
                    || self.history.page != crate::tui::recovery::Page::Interruptions
                    || self
                        .history_selection()
                        .is_none_or(|r| !crate::tui::recovery::resume(r)) =>
            {
                Some("Resume is unavailable. Select an intact repository setup.")
            }
            Action::Abandon
                if self.tab != Tab::Recovery
                    || self.history.page != crate::tui::recovery::Page::Interruptions
                    || self
                        .history_selection()
                        .is_none_or(|r| !crate::tui::recovery::abandon(r)) =>
            {
                Some("Abandon is unavailable. Select an unfinished repository setup.")
            }
            Action::ResolveOperation
                if self.tab != Tab::Recovery
                    || self.history.page != crate::tui::recovery::Page::Interruptions
                    || self
                        .history_selection()
                        .is_none_or(|r| !r.actions.resolve.available()) =>
            {
                Some("Keep current files is unavailable. Open operation details to see why.")
            }
            Action::DismissWarning
                if self.tab != Tab::Recovery
                    || self.history.page != crate::tui::recovery::Page::Interruptions
                    || !self.write_warning =>
            {
                Some("Open History → 3 Interruptions after a failed write to dismiss this warning.")
            }
            _ => None,
        }
    }
}
