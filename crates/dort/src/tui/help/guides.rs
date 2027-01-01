use super::Topic;
use crate::tui::components::help::{Guide, Section};

macro_rules! guide {
    ($title:literal, $intro:expr; $($label:literal => $text:expr),* $(,)?) => {
        &Guide { title: $title, intro: $intro, sections: &[$(Section { label: $label, text: $text }),*] }
    };
}

const DEFAULTS: &str = "Press Space on a row to toggle it. Default for all hosts enables the profile everywhere. Default on macOS and Default on Linux enable it on that platform. Leave all three off for an optional profile.";
const MAPPING_SOURCE: &str = "Enter a path inside the repository, such as files/editor.conf. Leave off the leading slash. Avoid .git, manifest files and .. path segments.";
const MAPPING_TARGET: &str = "Enter the path where the link should appear in your home folder, such as ~/.config/editor.conf. Use ~/ or the full path under your home folder.";
const MAPPING_PROFILES: &str = "Press Space or click to open Profiles. Toggle profile names with Space or a click, then press Enter. Blank uses base.";
const MAPPING_TOOLS: &str = "Press Space or click to open Required tools. Leave it blank if the file needs no tools. Review the environment before applying the link.";
const MAPPING_OVERRIDES: &str = "macOS source and Linux source can each name a different path inside the repository. Leave either blank to use Repository source on that platform.";
const ADOPT_EFFECTS: &str = "Dort copies the file into the repository, adds a mapping to the manifest and replaces the original with a link to the copy. Review those paths and the backup before confirming. A link makes the repository file available at the old path.";
const CHECK_EFFECTS: &str = "Package managers can run their configuration and plugins and change caches. The check does not install packages.";
const TOOL_DEPENDENCIES: &str = "Press F4 for Dependencies. Press Space or click to open Required tools. Node is optional in the manifest; choose Node locally in Tools / Settings.";
const TOOL_PACKAGE: &str = "Press Space or click to open Package manager. Choose Homebrew or npm. Package is the formula name, such as ripgrep, or npm package name, such as @scope/name. Leave Version blank for the package manager's default. Both accept latest. Only npm accepts an exact version such as 1.2.3.";
const SEARCH_FOLDERS: &str = "Enter absolute folder paths separated by colons, such as /opt/homebrew/bin:/usr/bin. Dort searches them for commands.";
const REVIEW_TAIL: &str = "Scroll to the end to see the approval action. If the review is blocked or Preview only, read the reason and go back to change the inputs.";
const GIT_PATCH: &str = "Details for the selected entry appear below its patch. Press Enter to open or focus the patch. Press Enter again to focus the details.";

impl Topic {
    pub(super) fn guide(self) -> &'static Guide {
        match self {
            Self::Overview => {
                guide!("Overview", "Start with a repository, the folder Dort uses to store and share your settings. Choose repository (p) to open one, or use Create/attach to set one up.";
                    "Bring a file into Dort" => "Open Files, then Discover. Select a regular file to adopt. Dort shows where it will copy the file and what link will replace the original before you approve.",
                    "Read environment readiness" => "Overview reports the active profiles, file changes and blockers, last approved tool checks, declared script policies and interrupted work. Not checked, stale and unavailable are not ready. Last indexed script runs do not establish current on-change status. Review environment (w) or choose Environment (3). Use Apply active files (a) for the narrower file review.",
                    "Read the counts" => "Linked files point to the expected source. Needs apply counts links that need work. Blocked mappings have a conflict. Open Files to see why. Press F5 to refresh cached repository observations; package checks and script reviews stay explicit.",
                    "Find other work" => "Press F8 or click Sections on compact terminals to choose a destination. Use Tools to check or install packages listed by the repository. Use Git to see repository changes. Use History to see what changed and open saved copies.",
                    "Move links out of this repository" => "Open F2 More and choose Unmanage repository. Review every installed link, skipped entry and released pin. Dort copies the bytes currently in use on this machine to regular Home files. The repository files, manifest and registration stay in place.",
                    "Use a repository you already have" => "Open Profiles to choose groups of files and tools. Open Manifest to validate the repository's dort.toml file. Open Environment to see tool and file changes for this machine.",
                )
            }
            Self::Discover => {
                guide!("Discover files", "Find files in your home folder. Pick a regular file and choose Adopt selected to prepare a draft. You can browse without a repository. Adoption needs one.";
                    "Read the list" => "File means regular file. Dir is a folder and Link points to another path. A folder groups entries; open or close it with Enter. Check Details for why a selected file can or cannot be adopted. Left folds a group, Right or l opens one, = expands all groups and - collapses all groups.",
                    "Work on several files" => "Press Space to mark a file or the eligible files in a folder. Marks survive filtering and folding. Press a to adopt the selected file, or all marked files when marks exist. Open F2 More to clear marks. Check the hidden mark count before reviewing.",
                    "Hide a path" => "Use Ignore selected in More to hide the file, or a folder and its descendants, from discovery on this machine. Use Ignored paths to undo it.",
                )
            }
            Self::DiscoverDetails => {
                guide!("Discovered file details", "Read the selected path, file type and eligibility. A regular file can be adopted if it passes Dort's safety checks. Read the reason if adoption is blocked.";
                    "Next action" => "Adopt selected opens an editable draft. Ignore selected hides the path from discovery on this machine after review. Esc returns to the list.",
                )
            }
            Self::Content => {
                guide!("Selected file contents", "Read the selected file here. Following link shows the path Dort opened for a supported link. Use the arrows or page keys to read more, or Esc to return to the file list.";
                    "What stays private" => "The preview is temporary and can be unavailable for unsafe, unreadable or unsupported files. Its contents do not appear in Help or reports.",
                    "Adopt after reading" => "Use Adopt selected when ready. The draft lets you change the destination, mapping ID, repository source and profiles before review.",
                )
            }
            Self::ManagedContent => {
                guide!("Managed file contents", "Read the file at the selected mapping's destination. Following link names the file Dort opened. Use the arrows or page keys to read, or Esc to return to the list.";
                    "Check what Dort manages" => "Read Details for the repository source, destination and link status. The temporary preview does not put file contents in Help or reports.",
                )
            }
            Self::Managed => {
                guide!("Managed files", "The tree shows where files go on this machine. Select a file and press Enter to see the mapping ID, repository source and link status.";
                    "Read status" => "Linked means the destination points to the expected source. Needs apply means it is not in place yet. Blocked means Dort found a conflict. Read the reason in Details before applying.",
                    "Tree controls" => "Left folds the selected group, Right or l opens one, = expands all groups and - collapses all groups.",
                    "Template files" => "Press 5 to open Templates. Press 4 for Generated.",
                    "Choose which files to apply" => "Press a to apply. With marks present, a reviews only the marked mappings, including hidden ones. Without marks, a reviews the selected mapping. Apply on Overview covers every active file.",
                    "Pin marked files" => "Mark installed live links and press p to pin them. Review the exact commit and all marked files before you approve.",
                    "Change what Dort manages" => "Add file mapping or Edit file mapping saves a declaration for later apply. Press u to unmanage the selection or marked files. Press d to delete the selection or marked files. Unmanage leaves a regular local file at the destination. Delete removes the local file or link. Both remove the repository file when no other mapping uses it. If the destination changed, the review names what it found and offers Keep local copy (k), Use source copy (s) or Back up and delete (b).",
                    "Pin a link" => "Select an installed live link and choose Pin version (p). In Git, choose Check incoming (i) to review updates.",
                    "Repair a pin" => "A pin keeps your file at one Git version. If the saved copy no longer matches, Dort stops before using it. Choose Repair pin (p) to see what changed. If the saved copy is missing, Dort can rebuild it from Git.",
                    "Switch to live" => "Select a pinned link and choose Switch to live (s). Review the checkout source before approving. Future edits to that source appear at the Home path.",
                    "Take over links from an older repository" => "Open Apply or Apply marked. When links from another repository block the review, choose Review force take over and apply (l). This opens a preview without writing files. Review each previous and proposed link, the comparison, released pins and any remaining file changes. Press y once to take over the links, then apply the remaining files. Esc cancels before approval.",
                    "Unmanage an entire old repository" => "Select the old repository in Overview, open F2 More and choose Unmanage repository. Review every installed link and skipped entry before approving.",
                )
            }
            Self::ManagedDetails => {
                guide!("Managed file details", "Compare Source in the repository with Destination in your home folder. Linked means the destination points to the expected source. If Blocked, read Reason and check the two file types.";
                    "Choose a change" => "Edit file mapping changes the declaration. Review environment checks required tools before you apply. Unmanage leaves a regular local file at the destination. Delete file removes it. Both remove the repository file when no other mapping uses it.",
                    "Return to the list" => "Press Esc to choose a different mapping or mark a group. With marks present, a applies only the marked mappings. Without marks, a applies the selected mapping. Filtering alone never hides marks from a.",
                )
            }
            Self::TemplateFiles => {
                guide!("Template files", "Browse repository template paths and mapping counts. Wide terminals read the selected source beside the list. Press Enter to read it full screen.";
                    "Create or edit" => "Press n for a new file. In a source view, press Enter to edit an editable .jinja file under templates/. Create any missing folders in the repository first.",
                    "Host values" => "Press i for the six host values this computer supplies. Esc returns to Templates.",
                    "Read beside the list" => "Tab moves focus to the source beside the list. The arrows and page keys scroll it. Esc returns to the list. Narrow terminals show the source after Enter instead.",
                    "Open in editor" => "In the template field of a draft, press F5 to use VISUAL or EDITOR. The editor gets a temporary copy. Save and exit to return to the draft; the repository file stays unchanged until you review and save.",
                    "Source pane" => "A source view offers Edit template file on Enter and Delete template file on d for editable files. Read only files are view only.",
                    "Review and save" => "Tab moves between fields. Enter in the template adds a line. Press Ctrl-S in the editor or Enter outside it to review. Esc goes back, asking before discarding changes. Scroll to the end and press y to save. Home files and mappings stay unchanged.",
                )
            }
            Self::GeneratedFiles => {
                guide!("Generated files", "Press n for New generated file. Select a template to see its destination and source.";
                    "Preview" => "Press Enter or v for rendered output and current destination status.",
                    "Host values" => "Press i for the six host values this computer supplies. Esc returns to Generated.",
                    "Edit" => "Press e to edit the template in dort.toml or its inputs. Open Files / Templates to edit a template file.",
                    "Local inputs" => "Press l on a file with declared local inputs. Review a value change or clear it. Settings stay on this machine.",
                    "Delete" => "Press d on a saved generated file. The review names the Home file and the template file; both stay in place. Only the mapping leaves dort.toml.",
                    "Inspect" => "Press F3 for details. The details pane offers Preview, Edit, Delete and Inputs. Esc returns to the selected row.",
                )
            }
            Self::GeneratedDraft => {
                guide!("Generated file draft", "Set the Home destination and template. Tab moves between fields. In Template, Enter adds a line. Paste several lines at once.";
                    "Template content" => "Press Space or click to open Template content. Choose In dort.toml, Existing template file, or New template file. Arrows or a click select, Enter applies, and Esc keeps the draft unchanged.",
                    "Continue" => "Press Enter to continue from fields, or Ctrl-S while editing template content. Enter adds a line in the editor. Click Continue or Review to do the same. Esc goes back and protects unsaved changes.",
                    "Value sources" => "Three kinds of value. {{ name }} is shorthand for inputs.name, set in inputs in dort.toml, shared through Git. {{ host.os }} is a host value read from this computer. {{ local.name }} is a private value on this machine, declared here and set in Local inputs, never stored in Git. Press h in Generated to read every host value.",
                    "Host values" => "host.os is linux or macos. host.arch is x86_64, aarch64 or s390x. host.user is the OS account. host.hostname is the OS hostname. host.home is the home folder. host.config_home is the config base without Dort. They need no setup.",
                    "Enter inputs" => "Use F6 to set an empty string or unset a value. Never enter secrets.",
                    "Open in editor" => "Press F5 to use VISUAL or EDITOR. Save and exit the editor to return to the draft. It edits dort.toml text only, so it is unavailable for a template file.",
                    "Declare local inputs" => "Use local.name. On the inputs step, use Space or click to declare a name. Choose Save declaration only if a value is still needed.",
                    "Set local values" => "In Generated, select the saved file and open Local inputs (l). Enter sets a value. Blank means empty. F6 clears the value. Review before saving. No secrets.",
                    "Review before saving" => "Check the resolved values and rendered text. Save generated file only updates dort.toml. Your Home files stay in place.",
                )
            }
            Self::Scripts => {
                guide!("Scripts", "Manage reviewed repository scripts and private execution history.";
                    "Create source" => "In Sources (2), choose New source (n), enter a path under scripts/, edit the source, then Ctrl-S reviews changes. Track the saved file with Git before running.",
                    "Declare and edit" => "In Declared (1), choose Add (a) or Edit (e). Tab moves through fields, and F4 switches Basic and Advanced fields. Space opens a picker for source, shell, policy, profiles, required tools and files, input files and predecessors. Create a source directly from the source picker. F3 adds an argument, F5 removes it and F6 moves to the next argument. Enter applies choices or reviews the declaration. Remove (d) leaves source and effects in place.",
                    "Run and cancel" => "Enter shows details. Review run (r) prepares the selected script when no known blocker exists. A blocked row offers the relevant next step; unchecked packages still require their own review. Read the full source and approve with y. Ctrl-C or Cancel script requests cancellation; already-made effects stay.",
                    "Output" => "The current result offers Review output export (e). Review the private plaintext destination and approve to save a bounded copy. Output may contain credentials; no copy is retained automatically.",
                    "On-change" => "Environment plans show current change status. Apply and Resume select pending scripts after tool and file prerequisites. Every pending script requires review.",
                    "Recovery" => "Choose History (3). Press / to filter by exact script ID, status:failed or since:2026-01-01, then Enter; Delete clears. F6 loads older matching attempts. Enter opens attempt details. Reconcile (u) acknowledges effects without claiming success; cleanup (x) removes the reviewed private snapshot after effects are reconciled.",
                )
            }
            Self::Secrets => {
                guide!("Secrets", "Keep an encrypted copy in your repository.";
                    "Add a secret" => "Choose Add secret (n). Enter a unique name and a local file path under Home, then review and save.",
                    "Set up this computer" => "Choose Keys (i), then choose Set up key (n) and confirm. Then choose Add this key (a) so this computer can unlock new saves.",
                    "Import or create" => "Select a secret and press Enter. Import existing file keeps the local file unchanged. Create new secret opens your terminal editor. Enter content before closing it.",
                    "Edit or deploy a saved secret" => "Edit encrypted copy (e) opens VISUAL or EDITOR. Turn off swap, backups and history. Review deploy (Enter) lets you check before writing a private local copy.",
                    "Delete a secret" => "Choose Review deletion (d). Confirm to remove the entry and encrypted copy. Dort keeps an encrypted backup and leaves the local file alone.",
                    "Keys" => "Choose Keys (i) to see the public keys and find your private key file. Keep a private backup.",
                )
            }
            Self::SecretAdd => {
                guide!("Add a secret", "Register a name and local file path. Enter no secret contents.";
                    "Fill in the fields" => "Use a unique ID such as app-token and a path such as ~/.config/app/token. Tab moves between fields.",
                    "Review the declaration" => "Press Enter to review, then approve to save or press Esc to return without saving.",
                )
            }
            Self::SecretKeys => {
                guide!("Keys", "Your private key unlocks files and stays on this computer. The repository lists public keys that can unlock new saves.";
                    "Add a computer" => "Choose Add this key (a) for this computer or Add public key (p) for another. Share and paste only public keys starting with age1.",
                    "Keep old versions readable" => "Adding a key leaves existing encrypted files and backups unchanged. Keep the private keys used for those versions.",
                )
            }
            Self::SecretReview => {
                guide!("Review secret changes", "Check the action and paths. File contents stay hidden.";
                    "Know what will change" => "Add secret saves only the name and path. Import saves an encrypted copy and keeps the local file unchanged. Deploy writes a private local copy.",
                    "Confirm or cancel" => "Close Help, then confirm to write or press Esc to cancel. Edit and deploy save encrypted backups before replacing a file.",
                )
            }
            Self::LocalInputs => {
                guide!("Local inputs", "Read values for the selected generated file. Values stay on this machine. No secrets.";
                    "Set a value" => "Select a name and press Enter. Ctrl-U clears the draft. Leave it blank to set an empty string.",
                    "Clear a value" => "Use F6 on a set or empty value to make it unset.",
                    "Review and save" => "Press Esc to leave the value field, then Enter to review. You can also click Review value. Scroll to the end and press y to save. Esc from review keeps the draft.",
                )
            }
            Self::Generated => {
                guide!("Generated file preview", "Read the resolved values, their sources, the template output, and the destination status. No files are written.";
                    "Read the output" => "Use arrows or page keys to scroll. Home goes to the top; End goes to the last line. Esc returns to Generated.",
                    "Check the status" => "Dort shows template updates and local changes separately. The preview leaves the deployed file alone.",
                    "Deploy for the first time" => "For a new file, press Enter for Review deployment. Press y when Deploy generated file appears. Esc cancels the review.",
                    "Update a deployed file" => "When Update available appears, press Enter for Review update. Read the contents and permission changes. Press y when Update generated file appears at the end.",
                    "Keep or replace local changes" => "Press Enter for Review replacement to compare local changes. Dort keeps the local file at the private path shown if you approve. For a local deletion, press Enter for Review recreation. Scroll to the end before pressing y. Esc leaves the destination alone.",
                )
            }
            Self::Recovery => {
                guide!("History and recovery", "Press h to open History. Use 1 for History, 2 for Backups, or 3 for Interruptions.";
                    "Search saved records" => "In History or Backups, press /, type at least three characters, then press Enter. Press F6 to load older matches." ,
                    "Review an operation" => "Press Enter to focus the details. Review the effects before approving Undo, Resume, or Abandon.",
                    "Find an older copy" => "Select an event to see its saved copies on the right. On a narrow screen, press Enter. Open Backups (2) to search all saved copies by file or path.",
                    "Copy a saved version" => "Choose Copy to new path (y). Enter a new path, then review and approve the copy. Existing files stay in place.",
                    "Review generated or environment work" => "Choose the recovery action beside the interrupted change. Archive generated update (a) and archive conversion (n) require reviewing the record and confirming its exact operation ID. For an environment run, select its repository and choose Environment run (e).",
                )
            }
            Self::RecoveryDetails => {
                guide!("Operation details", "Check the action, target and effects. Dort rechecks files before changing them.";
                    "Saved copies" => "Focus the event details and press Up or Down to select a copy. Press Page Up or Page Down to read the event. Dort checks the file when you review Copy to new path (y).",
                )
            }
            Self::Checks => {
                guide!("Manifest", "Choose Check repository (c) to validate dort.toml for the current repository, or Standalone check (v) to use a separate manifest. A manifest lists the files, tools and profiles Dort should use.";
                    "What a check covers" => "Dort checks the declarations and counts the files and tools selected by the active profiles. Use Tools to check installed packages, Files for live file state, or Diagnostics for path and host problems.",
                )
            }
            Self::CheckResults => {
                guide!("Manifest check results", "Valid means Dort accepted the declarations. Selected files and Selected tools count what your active profiles include. Press F5 to recheck after changing the manifest or profiles.";
                    "Read the results" => "Check Scope to see which manifest was checked. Effective profiles lists the groups in use.",
                    "Next steps" => "Open Files for live link status. Choose Review environment to see proposed changes on this machine.",
                )
            }
            Self::Diagnostics => {
                guide!("Diagnostics", "Check the detected host, Git, paths and repository state when a command is blocked or uses the wrong folder. Press F5 to refresh diagnostics.";
                    "What to fix" => "Check the session repository and manifest path first. Read any history or write warning before trying another change. If recovery is required, open History → 3 Interruptions and inspect the record.",
                )
            }
            Self::Git => {
                guide!("Git status", "See which paths changed in the Git repository. Pick a row to compare Staged changes prepared for a commit with Unstaged changes still in the working files. Untracked means Git has not added the path.";
                    "Read one entry" => GIT_PATCH,
                    "Choose the repository" => "Press w to choose a Git root or use More to return to the current file repository. Press F5 after changing files outside Dort.",
                    "Check incoming" => "Choose Check incoming (i) for a repository with pins. Review the remote and branch before fetching. Approve activation separately after reviewing the exact commit.",
                    "Restore a version" => "Choose Versions (v), select a previous pinned commit, and press Enter to review. Read the effects, then press y to restore or Esc to cancel.",
                    "Clean up old versions" => "Choose Clean up old versions (x) to review stored copies to remove permanently. The active and most recent restorable versions stay. Read the effects, then press y to remove or Esc to cancel.",
                )
            }
            Self::GitRoot => {
                guide!("Choose a Git root", "Enter the repository folder in Exact Git root, such as /home/you/dotfiles. Relative paths start at the folder you launched Dort from. Choose Read Git to inspect it.";
                    "Check the scope" => "F3 shows the full path you typed. The choice lasts for this session. It changes the Git page only, not the repository Dort uses for files.",
                )
            }
            Self::GitPatch => {
                guide!("Git patch", "Read the changes for the selected path. In the change lines, + means added and - means removed.";
                    "Navigate" => "Use the arrows or page keys to scroll. Press Enter to focus the details below the patch, or Esc to return to the entries.",
                )
            }
            Self::GitMetadata => {
                guide!("Git entry details", "Read the selected path and any rename or status information reported by Git. This view describes the entry; it does not stage or change anything.";
                    "See the patch" => "Press Esc to return to the entries, then Enter to open the patch if available.",
                )
            }
            Self::Declared => {
                guide!("Declared tools", "Review tools your repository lists in dort.toml. Select a tool and press Enter for details, or choose Check installed to review which package managers Dort will query.";
                    "Read status" => "Not checked or Check needed means you need a current check. Inactive profile means the tool is outside your active groups. Installed means the package manager reports the package. Read Tool details to see the package and version. Press / to filter by tool, package, manager or status, and Delete to clear.",
                    "Install or edit" => "Use Install missing after a current check to review eligible tools. To change what is declared without installing anything, open Tool details or use More to add a declaration. Installed and History are separate Tools pages.",
                )
            }
            Self::DeclaredDetails => {
                guide!("Tool details", "Review the selected tool's package, version and profiles. Status comes from the package manager.";
                    "Act on the result" => "Missing means no package was reported. Version differs means Dort found a different version. If it couldn't check, use Tools / Settings to inspect the provider paths, then check again.",
                    "Change the declaration" => "Edit declaration and Remove declaration change the manifest after review. Neither changes existing installed packages.",
                )
            }
            Self::ToolAdd => {
                guide!("Add tool declaration", "Record a tool in the manifest, the repository's dort.toml. Enter a unique Tool ID such as search, then choose the Package manager.";
                    "Profiles" => MAPPING_PROFILES,
                    "Package manager, Package and Version" => TOOL_PACKAGE,
                    "Required tools" => TOOL_DEPENDENCIES,
                    "Save the declaration" => "Choose Review declaration to see the manifest change. This does not install a package. Use Check installed later to see what you have.",
                )
            }
            Self::ToolEdit => {
                guide!("Edit tool declaration", "Change the selected tool's declaration. The Tool ID stays fixed. Start with the existing fields and choose Review declaration to review what will be saved.";
                    "Profiles" => MAPPING_PROFILES,
                    "Package manager, Package and Version" => TOOL_PACKAGE,
                    "Required tools" => TOOL_DEPENDENCIES,
                    "What changes" => "Saving edits the manifest. It does not remove or change an installed package. Check again to get status for the new declaration.",
                )
            }
            Self::ToolRemove => {
                guide!("Remove tool declaration", "Choose Review removal to see the exact manifest change. Dort drops the selected declaration only after approval. Packages already installed stay in place.";
                    "Before removing" => "Check whether files or other tools still require this tool. If they do, update those declarations first.",
                )
            }
            Self::ProviderSettings => {
                guide!("Tool provider settings", "Select Homebrew or npm and press Enter to edit its local settings.";
                    "Scope" => "Settings apply to all tools from that provider in this repository on this host. You can configure a provider before declaring tools.",
                    "Command search path" => "Dort derives it from PATH and existing settings. Review it before running provider commands.",
                    "Refresh" => "F5 finds provider paths without running a package manager.",
                )
            }
            Self::BrewSettings => {
                guide!("Homebrew settings", "Choose the Homebrew program for this repository. Enter its absolute path, such as /opt/homebrew/bin/brew.";
                    "Save on this host" => "Saving affects all Homebrew tools in this repository on this machine. Validate paths in dry run checks the inputs without saving.",
                )
            }
            Self::NpmSettings => {
                guide!("npm tool settings", "Select the Node installation and npm install location for this repository. Node can be installed separately.";
                    "Node runtime" => "Press F4 or Space on Node runtime to open the picker. A detected runtime sets both paths. Choose Enter custom runtime to edit the Node and npm CLI paths together.",
                    "Install location" => "Press F6 or Space on Install location to open the picker. Choose a different folder to keep it when you switch runtimes. Choose Use runtime default to follow the runtime again. Check a read-only location or choose a writable folder to install.",
                    "Save on this host" => "Saving affects all npm tools in this repository on this machine. Changing the install location leaves existing packages in place. Validate paths in dry run checks the inputs without saving.",
                )
            }
            Self::ToolCheck => {
                guide!("Review installed checks", "Read the tool list and the package manager programs and paths. Choose Run checks when the review shows the scope you want to check.";
                    "What runs" => CHECK_EFFECTS,
                    "After the check" => "Read the package results. Open Tools / Settings and check again if a required program or path is unavailable.",
                )
            }
            Self::StandaloneToolCheck => {
                guide!("Review standalone tool check", "Check the manifest path and the package manager commands. Choose Run checks to inspect the tools listed for this standalone check.";
                    "What runs" => CHECK_EFFECTS,
                    "Use the results" => "The results describe this manifest only. They cannot be used for Install missing.",
                )
            }
            Self::InstallReview => {
                guide!("Review missing installs", "Read the exact list of eligible tools and the package manager commands Dort will run. Check the package names and versions before choosing whether to install.";
                    "Before you approve" => "Installers can change global packages and run package code. Dort installs in the listed order and stops on the first failure. Earlier installs stay in place.",
                    "After the install" => "Review the outcome for each tool and check installed again before another install.",
                )
            }
            Self::InstallBlocked => {
                guide!("Installation needs attention", "No tools are ready to install from this review. Read the reason and next step for each blocked tool.";
                    "Start a new review" => "Go back, fix the listed issues and use Check installed again before requesting another install review.",
                )
            }
            Self::InstalledReview => {
                guide!("Check installed packages", "Check the listed Homebrew and npm commands and paths first. Approve the check to see packages the available managers report on this machine.";
                    "What runs" => CHECK_EFFECTS,
                    "What you get" => "Installed packages is a temporary result. If a manager is unavailable, read the reason in the review. A missing result is not proof that no packages are installed.",
                )
            }
            Self::Installed => {
                guide!("Installed packages", "Browse packages reported by Homebrew or npm on this machine. Select a package and press Enter for Package details. Use Filter packages (/) to narrow the list.";
                    "Declared" => "The manifest lists this package. Open Package details to see the matching tool names.",
                    "Use the findings" => "A package report does not prove that the tool works. Check installed again to refresh. Add declaration fills known fields for review without installing anything.",
                )
            }
            Self::InstalledDetails => {
                guide!("Package details", "Read the selected package name, manager and reported versions. This is the result of the last check, not a test that its command runs.";
                    "Declare it in your repository" => "Add declaration opens a draft with the known package fields filled in. Check Tool ID before reviewing. Nothing is installed by saving the declaration.",
                )
            }
            Self::InstallHistory => {
                guide!("Installation history", "Select an installation attempt and press Enter for Install record. Records describe what Dort tried to install, not all packages on the machine.";
                    "Unresolved attempts" => "Open the record to see what Dort observed. Use Close record when offered to review a fresh check without rerunning the install.",
                )
            }
            Self::InstallRecord => {
                guide!("Install record", "Read the package and recorded outcome. A stopped or unresolved record does not prove the package was left unchanged.";
                    "Close a record" => "Close record prepares a fresh check of current package state. It does not run the installer or remove packages. If the original inputs are damaged, Dort asks for the package manager paths.",
                )
            }
            Self::CloseBrewRecord => {
                guide!("Close a Homebrew record", "Give Dort the paths for a fresh check. Package manager program is the absolute path to brew. Change package manager (F4) if this was an npm install.";
                    "Command search directories" => SEARCH_FOLDERS,
                    "Homebrew prefix" => "Enter the full Homebrew installation folder, such as /opt/homebrew. Choose Review close to inspect the check. Closing the record never retries the install.",
                )
            }
            Self::CloseNpmRecord => {
                guide!("Close an npm record", "Give Dort the paths for a fresh check. Node program is the absolute path to node. Change package manager (F4) if this was a Homebrew install.";
                    "Command search directories" => SEARCH_FOLDERS,
                    "npm CLI script and install location" => "Enter the full path to npm-cli.js and the full folder path for npm's global packages. Choose Review close to inspect the check. Closing the record never retries the install.",
                )
            }
            Self::CloseRecordReview => {
                guide!("Review closing a record", "Check the program, arguments and paths. Approval runs a fresh check and records what it finds. The original installer is not retried.";
                    "What runs" => CHECK_EFFECTS,
                )
            }
            Self::More => {
                guide!("More actions", "Use the arrows to select an action and Enter to open it. A unique displayed shortcut also opens that action. Press F3 for details about the selected action, including why it may be unavailable.";
                    "Check which items it affects" => "An item action uses the selected row. A marked action uses all the marks, including hidden rows. A view action belongs to this page. Review a change before approving it.",
                )
            }
            Self::ProfileChoice => {
                guide!("Choose saved profile setting", "Choose how this profile behaves on this machine. Use defaults follows the repository and platform defaults. On enables the group here. Off disables it here.";
                    "Before saving" => "Enter opens a review of the local setting. It does not edit dort.toml. Esc returns with the current setting unchanged.",
                )
            }
            Self::GeneratedContent => {
                guide!("Template content", "Choose where this generated file gets its template text. Enter applies the choice and Esc keeps the draft unchanged.";
                    "In dort.toml" => "A short template stored with the mapping in dort.toml.",
                    "Existing template file" => "Use a file in templates/. The template file picker reads its text into this draft.",
                    "New template file" => "Name a file under templates/. One review creates the file and its mapping.",
                )
            }
            Self::ChooseTemplateFile => {
                guide!("Choose a template file", "Use the arrows to move and Enter to read the file into this generated file draft. Only repository template files that Dort can read appear here.";
                    "What changes" => "The draft holds the repository path. Review shows the rendered output. Saving writes dort.toml only and leaves the template file and Home file alone.",
                    "No files" => "Create one in Files / Templates, then choose again. Cancel with Esc keeps the draft unchanged.",
                )
            }
            Self::PathPicker => {
                guide!("Browse paths", "Use Up or Down to select an entry. Enter opens a folder or puts a file or completion into the field.";
                    "Browse folders" => "Left opens the parent folder. Space uses the current folder. For file fields, add the file name after the folder path.",
                    "Cancel" => "Esc keeps your draft unchanged. Choosing a path does not submit the form.",
                )
            }
            Self::DraftReferences => {
                guide!("Choose profiles or tools", "Use the arrows to move. For a list with multiple selections, press Space or click a row to toggle it.";
                    "Apply to the draft" => "Enter applies the selection to the draft. Esc keeps the draft unchanged. Review the form separately before saving.",
                    "Blank profiles" => "No selected profiles means base.",
                )
            }
            Self::DeclarationProvider => {
                guide!("Choose a package manager", "Choose Homebrew for a formula or npm for a global package. Press Enter to return to the declaration and fill in Package and Version.";
                    "What changes" => "The selection changes the draft only. For npm, select Node locally in Tools / Settings.",
                )
            }
            Self::CloseRecordProvider => {
                guide!("Choose a manager for the record", "Choose the package manager used for the original install. Enter returns to the form for its program and paths.";
                    "What changes" => "The manager choice fills the draft only. Review close shows the check before it runs. It never reruns the installer.",
                )
            }
            Self::Adopt => {
                guide!("Adopt a file", "Bring one regular file in your home folder under Dort. Check the suggested paths if you came from Discover, or fill them in before choosing Review read-only preview.";
                    "TARGET" => MAPPING_TARGET,
                    "ID" => "Enter a unique mapping name such as editor-config. Start with a letter or number. Use letters, numbers, dots, underscores or hyphens.",
                    "SOURCE" => MAPPING_SOURCE,
                    "Profiles" => MAPPING_PROFILES,
                    "Before confirming" => ADOPT_EFFECTS,
                    "Draft controls" => "Use Tab between fields. Repo chooses a repository, New opens setup and Reset clears this draft. F3 shows field values in Details.",
                )
            }
            Self::AddMapping => {
                guide!("Add file mapping", "Declare a link to a repository file. Enter a unique Mapping ID such as editor-config, then set Repository source and Home destination.";
                    "Repository source" => MAPPING_SOURCE,
                    "Home destination" => MAPPING_TARGET,
                    "Profiles" => MAPPING_PROFILES,
                    "Required tools" => MAPPING_TOOLS,
                    "Platform sources" => MAPPING_OVERRIDES,
                    "What happens next" => "Choose Review changes to see the manifest edit. Saving does not create the link. Review Apply later to put it in place.",
                )
            }
            Self::EditMapping => {
                guide!("Edit file mapping", "Change where an existing mapping reads from, where it links, or when it applies. The Mapping ID stays fixed. The fields start with the saved declaration.";
                    "Repository source" => MAPPING_SOURCE,
                    "Home destination" => MAPPING_TARGET,
                    "Profiles" => MAPPING_PROFILES,
                    "Required tools" => MAPPING_TOOLS,
                    "Platform sources" => MAPPING_OVERRIDES,
                    "What happens next" => "If a link is already in place and you need to change its source or destination, use Unmanage first, then add the mapping again. Review changes opens the proposed declaration edit.",
                )
            }
            Self::Startup => {
                guide!("Set startup repository", "Enter a Registered repository path, such as /home/you/dotfiles. Use the exact folder path shown in Choose repository. Choose Review changes to check what Dort will save.";
                    "When it takes effect" => "Dort remembers this preference on this machine for future launches. It does not move the repository or edit its manifest.",
                )
            }
            Self::Forget => {
                guide!("Forget repository", "Enter the exact Registered repository path to remove from this machine's list. Choose Review changes to see which pinned links will switch to the live checkout.";
                    "What stays" => "Dort keeps the repository, its files and the links. If you forget the startup repository, Dort clears the saved startup choice too.",
                    "If a link cannot switch" => "Dort keeps the repository registered. Any links it already switched stay live.",
                )
            }
            Self::Reconnect => {
                guide!("Reconnect moved repository", "Update Dort's saved path after moving a repository. Previous registered path is the old exact folder. New repository path is the full path to the repository at its new location.";
                    "Before saving" => "Choose Review changes to verify the new location and see the local registration change. Reconnect does not move files or repair links pointing at the old location. Check Files afterward.",
                )
            }
            Self::Repair => {
                guide!("Repair manifest", "Edit the numbered Line fields to fix dort.toml. Tab moves between lines and F4 inserts a line. Choose Review manifest diff to check the changes before saving.";
                    "Before saving" => "Check the diff, including any sections that were not meant to change. Saving changes the manifest only. Attaching the repository is a separate review.",
                )
            }
            Self::CheckForm => {
                guide!("Check a standalone manifest", "Enter Manifest path for a separate dort.toml file, such as /home/you/dotfiles/dort.toml. Choose Check manifest to validate its declarations.";
                    "Profiles for this check" => "Base is always active. Use Profiles (Ctrl-P) to add named groups for this check. Reset (Ctrl-D) clears the draft. A standalone check does not switch your repository.",
                )
            }
            Self::ChoosePath => {
                guide!("Enter a repository path", "In Path, enter the root folder that contains dort.toml, not the file itself. Use an absolute path or a path relative to where you started Dort.";
                    "Select or create" => "Select repository opens that folder for this session. If you need to create or attach one first, choose New (Ctrl-N) for the setup draft.",
                )
            }
            Self::Clone => {
                guide!("Clone repository", "In Git source, enter an HTTPS Git URL, an SSH source or an absolute local Git path. SSH uses system OpenSSH, your SSH agent and ~/.ssh/known_hosts. In New folder, enter the destination for the clone. Choose an unused folder name.";
                    "Review clone and registration" => "New folder can be absolute or relative to where you launched Dort. Check both paths. Approval clones and registers a valid Dort repository. If its manifest is invalid, repair may be offered before registration.",
                )
            }
            Self::Init => {
                guide!("Create or attach a repository", "Enter the repository folder in Path. To create one, give an unused path with an existing parent folder. To attach one, choose a Git repository with a valid dort.toml.";
                    "Review before creating" => "Git must be available. Relative paths start where you launched Dort. Choose Review read-only preview to see what setup will create or register. Use Repo (Ctrl-R) to choose a different repository instead.",
                )
            }
            Self::CreateProfile => {
                guide!("Create profile", "Enter a new name such as work in Profile name. The name identifies a group of files and tools. Base is reserved and stays on.";
                    "Defaults" => DEFAULTS,
                    "After saving" => "Choose Review changes to check the new group. Assign files and tools to it separately in their declarations.",
                )
            }
            Self::EditProfileDefaults => {
                guide!("Edit profile defaults", "Change when the selected profile turns on by default. The rows start with the saved values. Choose Review changes to see the manifest edit.";
                    "Defaults" => DEFAULTS,
                    "This machine only" => "Use Local choice on Profiles if you only want to change the setting on this machine.",
                )
            }
            Self::RenameProfile => {
                guide!("Rename profile", "Enter a new, unused name in New name for your selected profile. For example, enter office instead of work.";
                    "Before saving" => "Review changes shows the new name and changes to files, tools and defaults that use it. Check Local choice under the new name afterward.",
                )
            }
            Self::DeleteProfile => {
                guide!("Delete profile", "Remove a profile from the manifest only after files and tools stop using it. Base cannot be deleted.";
                    "Before saving" => "Check the name in the review. Dort keeps the files and tools; the profile is removed from the defaults as well as the profile list.",
                )
            }
            Self::Profiles => {
                guide!("Profiles", "A profile is a named group of files and tools. Base is always on. Select a profile to see whether it is active and which defaults or local choice apply.";
                    "Choose where it applies" => "Local choice saves an override on this machine. Edit profile defaults updates the repository for all hosts or a platform.",
                    "Manage profile names" => "Use New profile to create a group. Rename profile updates declarations that use the old name. Delete profile is available only for unused groups.",
                )
            }
            Self::Repositories => {
                guide!("Choose repository", "Select a registered folder and press Enter to use it for this session. To open a different folder, choose Enter exact repository path.";
                    "Set up or use the saved choice" => "Use registered active repository opens the saved local choice if valid. Create/attach opens a draft for a separate setup review. Choosing a repository here does not change the startup preference.",
                )
            }
            Self::StandaloneProfiles => {
                guide!("Standalone profiles", "Choose extra groups for this standalone manifest check. These choices are for the check only. Your repository and its profiles stay as they were.";
                    "Choose additions" => "Base and other mandatory profiles stay on. Use Space to add or remove optional profiles, then Enter to validate the selection. Esc keeps the old choices.",
                )
            }
            Self::Ignored => {
                guide!("Ignored paths", "Select a path and press Enter to read it. Details name the path and its effect; Esc returns to the list. Dort saves ignored paths on this machine. A folder entry hides its descendants too.";
                    "Unignore" => "Press u to review removing the path. The file or folder stays where it is. Return to Discover to find it again if it is eligible to be shown.",
                )
            }
            Self::About => {
                guide!("About Dort", "Find the version and supported hosts here. Start in Overview to choose a repository, or use Files and Discover to see what Dort can manage.";
                    "Limits" => "Use Files for links, generated files and secrets. Use Tools for Homebrew and npm. Git inspection is read-only.",
                )
            }
            Self::Batch => {
                guide!("Adopt marked files", "Check the suggested target, ID and source for each marked file. Select Edit item to change one draft, or Review all to check the whole batch.";
                    "Read the list" => "TARGET is the path in your home folder, ID identifies the mapping and SOURCE is the path inside the repository. Open Details for the full values, including profiles.",
                    "Before confirming" => ADOPT_EFFECTS,
                )
            }
            Self::BatchItem => {
                guide!("Edit a batch item", "Change one file's draft and choose Done editing to return to the batch. This does not adopt the file. Use Review all on the batch screen when ready.";
                    "Target" => MAPPING_TARGET,
                    "Mapping ID" => "Use a unique name such as editor-config. Do not reuse another item's ID.",
                    "Repository source" => MAPPING_SOURCE,
                    "Profiles" => "Enter existing profile names separated by commas. Blank uses base.",
                )
            }
            Self::Preview => {
                guide!("Review proposed changes", "Read what Dort plans to change and verify the paths. Check the listed backups and any changes to the manifest before you approve.";
                    "See every effect" => "If you see a summary, choose Full effects (F3) to see each change. Press End to reach the last effect. Close Help to finish reading the review.",
                    "Finish reading" => REVIEW_TAIL,
                    "Keep your draft" => "Go back with Esc to revise the inputs. Approving the review is a separate step.",
                    "Repository handoff" => "Unmanage repository lists copied Home files and released pins. Review force take over and apply lists previous and proposed links, contents comparison, exact released pins and remaining Apply changes before y approves.",
                )
            }
            Self::Environment => {
                guide!("Review environment", "Read the tool and home file plan for the active profiles. Check the status and next action for each item before starting the run.";
                    "Resolve blocks first" => "If a file needs a tool that has not been checked, run Environment check and review again. If an unfinished run blocks the plan, choose Review resume (s) or Review abandon (x) directly on the plan. Read unavailable or blocked items before deciding what to change.",
                    "Before approving" => "Earlier tool installs or file changes may remain if a later step fails. Review the run record before resuming. Scroll to the end to find Run environment when ready.",
                )
            }
            Self::EnvironmentCheck => {
                guide!("Review environment check", "Check the package managers and paths listed for this environment. Choose Run checks to update this session’s results.";
                    "What runs" => CHECK_EFFECTS,
                    "Next step" => "Return to Review environment to inspect the file and tool decisions with the new results.",
                )
            }
            Self::Task => {
                guide!("Work in progress", "Read the streamed action log and wait for its result. Dort lists each step as it runs and shows a progress bar when the total is known. There is no estimated time.";
                    "If you need to exit" => "An approved write runs to completion. An exit request waits for the active worker. Read the result before trying the operation again.",
                )
            }
            Self::Error => {
                guide!("When an action fails", "Read the problem, then choose Done to return and correct it.";
                    "Check for partial effects" => "A failed write may have already changed files or packages. Open History → 3 Interruptions to inspect the operation before trying another change.",
                )
            }
            Self::Result => {
                guide!("Read the result", "Check the outcome and recorded effects. Choose Done to close it.";
                    "Follow up" => "If work stopped with partial effects, open History → 3 Interruptions before repeating the change.",
                )
            }
        }
    }
}
