use super::{
    app::App,
    shell::{Form, Overlay},
};
// Escape terminal and bidi controls in metadata.
pub fn safe(text: &str) -> String {
    crate::services::presentation::safe(text)
}
pub fn draw(frame: &mut ratatui::Frame, app: &App) {
    super::workbench::draw(frame, app);
    app.appearance.apply(frame.buffer_mut());
}
/// Metadata-only reading views. Controls and instructions belong to the shared strip/Help.
pub(super) fn overlay_text(app: &App, overlay: &Overlay, _height: u16, _width: u16) -> String {
    match overlay {
        Overlay::Ignored { .. }
        | Overlay::Profiles(_)
        | Overlay::Versions { .. }
        | Overlay::Repositories { .. }
        | Overlay::Generated(_)
        | Overlay::HostValues(_)
        | Overlay::Secrets(_) => {
            unreachable!("typed overlay renderer")
        }
        Overlay::Form(Form::Adopt) => format!(
            "New link\n\nTarget: {:?}\nID: {:?}\nSource: {:?}\nRepository: {:?}\nProfiles: {:?}\n\nSource is relative to the repository. Only owned regular files with one link can be adopted. The review shows the exact effects.",
            app.shell.adoption.target,
            app.shell.adoption.id,
            app.shell.adoption.source,
            app.data
                .as_ref()
                .and_then(|d| d.repository.as_ref())
                .or(app.repository.as_ref()),
            app.data.as_ref().map(|d| &d.profiles)
        ),
        Overlay::Form(form @ (Form::KeepId | Form::RemoveId)) => format!(
            "Mapping ID: {:?}\nAction: {}\n\nUses this exact ID, not the visible filter. Both actions remove the mapping and its repository file unless another mapping uses it. Unmanage leaves a regular local file; Delete file removes the local file or link.",
            app.shell.unmanage_id,
            if *form == Form::KeepId {
                "Unmanage"
            } else {
                "Delete file"
            }
        ),
        Overlay::Form(Form::Check) => format!(
            "Manifest: {:?}\nExtra profiles: {:?}\nRelative paths from: {:?}\n\nAn independent manifest needs no registration or Git. Base and local profiles still apply. This checks declarations, dependencies and support. It does not read files or check installed tools.",
            app.shell.manifest_draft, app.shell.check_profiles, app.launch_directory
        ),
        Overlay::Form(Form::Repair) => format!(
            "Repository: {:?}\n\nUp/Down select a line. Left/Right move the cursor. Ctrl-U clears the line. Del removes it. F4 inserts a line after it. Enter validates the draft and opens the diff.\n\nOnly dort.toml is saved after approval. If a legacy tool has more than one rule or an unsupported manager, choose a supported rule or manage that tool separately and fix its references. Edit larger repairs externally.",
            app.shell.repair.as_ref().map(|draft| draft.repository())
        ),
        Overlay::Form(Form::TemplateFile) => "Source files live in the repository. Create or edit .jinja files under templates/.".into(),
        Overlay::Form(Form::LocalInputs) => "Read or set declared inputs for this file. Settings stay on this machine. No secrets.".into(),
        Overlay::Form(Form::Generated) => "Use Tab or Up/Down to move between fields. Left/Right move the cursor. Ctrl-U clears it. Paste text into the focused field. The review shows the exact bytes and output before saving.".into(),
        Overlay::Form(Form::Configure) => {
            "Review the changes to dort.toml before saving. Home files and packages stay in place."
                .into()
        }
        Overlay::Form(Form::Incoming) => format!(
            "Repository: {:?}\nRemote: {:?}\nBranch: {:?}\n\nLeave fields blank for the upstream defaults. Review the resolved source before fetching.",
            app.git_view.root, app.shell.incoming_fields[0], app.shell.incoming_fields[1]
        ),
        Overlay::Form(Form::Clone) => format!(
            "Git source: {:?}\nNew folder: {:?}\n\nUse an HTTPS URL or a local path.\nThe clone is registered only if dort.toml passes. Home files and tools stay in place.",
            app.shell.clone_fields[0], app.shell.clone_fields[1]
        ),
        Overlay::Form(form) => {
            let draft = app.shell.draft(*form);
            let root = (!draft.is_empty()).then(|| {
                app.local_paths().resolve(draft)
            });
            format!(
                "Full path draft: {draft:?}\nResolved path: {root:?}\nLaunch directory: {:?}\n\n{}",
                app.launch_directory,
                if *form == Form::Choose {
                    "This root applies to this session. It is not saved."
                } else {
                    "An absent path creates a repository. An existing Git repository with dort.toml attaches. The parent must exist. Relative paths resolve from the launch directory. The next review saves the change."
                }
            )
        }
        Overlay::About | Overlay::DraftAbout(_) => format!(
            "Version: {}\nLicense: MIT\nHosts: macOS, Linux and WSL, ARM64 / x86_64; Linux on s390x\n\nWorks here:\nLocal repository create/attach, file discovery and links, recovery, manifest checks, Git inspection and pinned sync, and Homebrew/npm checks and installs.\n\nTool effects:\nChecks and installs can run package-manager code and change shared state. Homebrew installs its current formula; npm installs an exact package. No sandbox or rollback. Installs stop after 10 minutes.\n\nSafety:\nWrites need a fresh review. A failed write may leave partial effects. Git patches and selected-file previews show content on purpose. Secret backups are encrypted. Other backups are private. Recovery is manual.\n\nNot supported:\nStaging, commits, pushes and other package managers.",
            env!("CARGO_PKG_VERSION")
        ),
    }
}
