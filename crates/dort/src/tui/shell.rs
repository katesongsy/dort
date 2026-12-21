//! Session shell and saved path drafts.
use super::{app::Tab, components::reader::ScrollKeys, external_tools::Tool, line_edit::LineEdit};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Choose,
    Init,
    Clone,
    Incoming,
    Configure,
    Generated,
    TemplateFile,
    LocalInputs,
    Repair,
    Adopt,
    Check,
    KeepId,
    RemoveId,
    BackupCopy,
}

pub struct ProfilePicker {
    pub problem: Option<String>,
    pub report: Box<crate::services::CheckReport>,
    pub requested: Vec<String>,
    pub selected: usize,
}

pub struct AdoptionDraft {
    pub target: LineEdit,
    pub id: LineEdit,
    pub source: LineEdit,
    pub profiles: LineEdit,
    pub focused: usize,
}
impl AdoptionDraft {
    pub const FIELDS: usize = 4;
    pub const PROFILES_FIELD: usize = 3;

    pub fn mapping(&self) -> dort_core::model::ManagedFile {
        let dort_core::planner::Request::Adopt { mut mapping } = crate::services::adopt_request(
            std::path::Path::new(self.target.as_str()),
            &self.id,
            std::path::Path::new(self.source.as_str()),
        ) else {
            unreachable!()
        };
        let profiles = super::configuration::list(&self.profiles);
        if !profiles.is_empty() {
            mapping.profiles = profiles;
        }
        mapping
    }

    pub fn field_ref(&self, index: usize) -> &LineEdit {
        [&self.target, &self.id, &self.source, &self.profiles][index]
    }

    pub fn field(&mut self, index: usize) -> &mut LineEdit {
        match index {
            0 => &mut self.target,
            1 => &mut self.id,
            2 => &mut self.source,
            _ => &mut self.profiles,
        }
    }

    pub fn new() -> Self {
        Self {
            target: LineEdit::default(),
            id: LineEdit::default(),
            source: LineEdit::default(),
            profiles: LineEdit::default(),
            focused: 0,
        }
    }
    pub fn suggest(&mut self, path: &std::path::Path, home: &std::path::Path) {
        // Discovery supplies validated paths beneath its explicit HOME. Never infer
        // HOME from a basename/common ancestor or consult the process environment.
        let relative = path
            .strip_prefix(home)
            .expect("discovery path beneath HOME");
        self.target = path.to_str().expect("validated candidate path").into();
        let name = relative
            .to_str()
            .expect("validated relative candidate path");
        let id: String = name
            .trim_start_matches('.')
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .take(128)
            .collect();
        self.id = if id.is_empty() {
            "file".into()
        } else {
            id.into()
        };
        self.source = std::path::Path::new("files")
            .join(relative)
            .to_str()
            .expect("validated source suggestion")
            .into();
        self.focused = 0;
    }
}
pub enum Overlay {
    Ignored {
        paths: Vec<std::path::PathBuf>,
        selected: usize,
    },
    Repositories {
        selected: usize,
    },
    Form(Form),
    Profiles(Box<ProfilePicker>),
    Versions {
        report: dort_core::sync::Versions,
        selected: usize,
    },
    About,
    Secrets(Box<super::secrets::Page>),
    DraftAbout(Form),
    Generated(Box<super::generated::Report>),
    HostValues(Box<super::host_values::Page>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Destination(Tab),
    GitRoot,
    GitDefault,
    OpenExternal(Tool),
    GitIncoming,
    GitVersions,
    GitCleanup,
    Pin,
    RepairPin,
    SwitchToLive,
    GitRefresh,
    ToolDeclaration,
    ToolsConfigure,
    ToolsCheck,
    ToolsStandaloneCheck,
    ToolsInstalled,
    ToolsInstallMissing,
    ToolAttempts,
    Choose,
    Init,
    Clone,
    Discover,
    IgnoreSelected,
    ManageIgnored,
    Adopt,
    AdoptSelected,
    BatchAdopt,
    PreviewGenerated,
    HostValues,
    LocalInputs,
    NewGenerated,
    EditGenerated,
    DeleteGenerated,
    ConvertGenerated,
    ApplyMarked,
    TakeOverLinks,
    KeepLocalCopy,
    UseSourceCopy,
    ViewDiff,
    BackUpAndDelete,
    UnmanageRepository,
    PinMarked,
    KeepMarked,
    RemoveMarked,
    ToggleMark,
    ClearMarks,
    ExpandAll,
    CollapseAll,
    ProfilesPage,
    SaveProfileChoice,
    Configure(super::configuration::Kind),
    EnvironmentPlan,
    EnvironmentCheck,
    EnvironmentResume,
    EnvironmentAbandon,
    EnvironmentRecord,
    RepairClone,
    AttachRepaired,
    CheckCurrent,
    CheckStandalone,
    StandaloneProfiles,
    Refresh,
    Apply,
    Keep,
    Remove,
    KeepId,
    RemoveId,
    ClearFilter,
    Inspect,
    Rollback,
    Resume,
    Abandon,
    ResolveOperation,
    DismissWarning,
    PreviewOnly,
    Diagnostics,
    ResetLocalConfiguration,
    About,
    Secrets,
    Help,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Destination(Tab::Overview) => "Overview",
            Self::Destination(Tab::Files) => "Files: managed mappings",
            Self::Destination(Tab::Recovery) => "Recovery: all repositories",
            Self::Destination(Tab::Checks) => "Manifest: validate dort.toml",
            Self::Destination(Tab::Git) => "Git: Status",
            Self::Destination(Tab::Tools) => "Tools: declared, installed and history",
            Self::ToolDeclaration => "Tools: add a tool declaration (no install)",
            Self::ToolsConfigure => "Tools: settings for the selected tool",
            Self::ToolsStandaloneCheck => "Tools: check tools in a standalone manifest file",
            Self::ToolsCheck => "Tools: check declared tools (review detected package managers)",
            Self::ToolsInstalled => "Tools: installed packages and Add declaration",
            Self::ToolsInstallMissing => "Tools: install missing tools (review the exact set)",
            Self::ToolAttempts => "Tools: install records and close an unresolved record",
            Self::GitRoot => "Git: choose a root for this session",
            Self::GitDefault => "Git: use current file repository root",
            Self::OpenExternal(tool) => tool.label(),
            Self::GitIncoming => "Check incoming",
            Self::GitVersions => "Versions",
            Self::GitCleanup => crate::services::sync::CLEANUP_LABEL,
            Self::Pin => "Pin version",
            Self::RepairPin => "Repair pin",
            Self::SwitchToLive => "Switch to live",
            Self::GitRefresh => "Git: Refresh",
            Self::Choose => "Choose repository (session only)",
            Self::Clone => "Clone repository",
            Self::Init => "Create/attach local repository",
            Self::Discover => "Discover files (no repository needed)",
            Self::IgnoreSelected => "Ignore selected file or folder (saved locally)",
            Self::ManageIgnored => "Manage ignored paths (local)",
            Self::Adopt => "Adopt a file (editable target / ID / source)",
            Self::AdoptSelected => "Adopt selected eligible file (editable draft)",
            Self::BatchAdopt => "Adopt marked files (combined editable batch)",
            Self::PreviewGenerated => "Preview generated file",
            Self::HostValues => "Host values",
            Self::Secrets => "Secrets",
            Self::ConvertGenerated => "Convert to generated file",
            Self::LocalInputs => "Local inputs",
            Self::NewGenerated => "New generated file",
            Self::EditGenerated => "Edit generated file",
            Self::DeleteGenerated => "Delete generated file",
            Self::ApplyMarked => "Apply marked mappings (selected batch)",
            Self::TakeOverLinks => "Review force take over and apply",
            Self::KeepLocalCopy => "Keep local copy",
            Self::UseSourceCopy => "Use source copy",
            Self::ViewDiff => "View diff",
            Self::BackUpAndDelete => "Back up and delete",
            Self::UnmanageRepository => "Unmanage repository",
            Self::PinMarked => "Pin marked files",
            Self::KeepMarked => "Unmanage marked mappings (combined batch)",
            Self::RemoveMarked => "Delete marked files (each exact ID then yes)",
            Self::ToggleMark => "Mark or unmark a file or folder",
            Self::ClearMarks => "Clear marks (current Files inventory)",
            Self::ExpandAll => "Expand all tree groups",
            Self::CollapseAll => "Collapse all tree groups",
            Self::EnvironmentPlan => "Review environment",
            Self::EnvironmentCheck => "Environment check",
            Self::EnvironmentResume => "Review environment resume",
            Self::EnvironmentAbandon => "Abandon run",
            Self::EnvironmentRecord => "Environment run",
            Self::RepairClone => "Repair manifest",
            Self::AttachRepaired => "Review attach",
            Self::ProfilesPage => "Profiles",
            Self::SaveProfileChoice => "Local choice",
            Self::Configure(kind) => kind.label(),
            Self::CheckCurrent => "Check current repository manifest",
            Self::CheckStandalone => "Check standalone manifest (no repository needed)",
            Self::StandaloneProfiles => "Profiles for standalone manifest",
            Self::Refresh => "Refresh data and history",
            Self::Apply => "Preview apply (requires repository)",
            Self::Keep => "Unmanage file (select in Files)",
            Self::Remove => "Delete file (select in Files)",
            Self::KeepId => "Unmanage file: enter exact mapping ID",
            Self::RemoveId => "Delete file: enter exact mapping ID",
            Self::ClearFilter => "Clear current display filter (not execution scope)",
            Self::Inspect => "Inspect selected file, operation or Git entry",
            Self::Rollback => "Undo selected operation",
            Self::Resume => "Preview setup resume (select in Recovery)",
            Self::Abandon => "Preview setup abandon (select in Recovery)",
            Self::ResolveOperation => "Keep current files (select in Recovery)",
            Self::DismissWarning => "Dismiss write warning after reviewing Recovery",
            Self::PreviewOnly => "Toggle preview-only mode",
            Self::ResetLocalConfiguration => "Repair local configuration",
            Self::Diagnostics => "Diagnostics: host, paths and blocked writes",
            Self::About => "About Dort: version, features and limits",
            Self::Help => "Help: keys and context",
        }
    }
}
pub struct Shell {
    pub overlay: Option<Overlay>,
    pub scroll: u16,
    pub page_rows: std::cell::Cell<u16>,
    pub init_draft: LineEdit,
    pub clone_fields: [LineEdit; 2],
    pub incoming_fields: [LineEdit; 2],
    pub generated: Option<super::generated::Draft>,
    pub template_file: Option<super::templates::Screen>,
    pub local_inputs: Option<super::local_inputs::Panel>,
    pub open_template_editor: bool,
    pub repair: Option<super::configuration::RepairEditor>,
    pub configuration: Option<super::configuration::Draft>,
    pub path_focused: usize,
    pub form_details: bool,
    pub form_feedback: Option<(Form, String)>,
    pub picker_details: bool,
    pub ignored_viewport: super::navigation::ListViewport,
    pub choose_draft: LineEdit,
    pub adoption: AdoptionDraft,
    pub return_to_adopt: bool,
    pub manifest_draft: LineEdit,
    pub manifest_focused: usize,
    pub check_profiles: Vec<String>,
    pub unmanage_id: LineEdit,
    pub backup_path: LineEdit,
    pub unmanage_focused: usize,
}
pub enum Intent {
    Unignore(std::path::PathBuf),
    RestoreVersion(dort_core::pins::CommitOid),
    LoadOlderVersions(dort_core::pins::CommitOid),
    OpenGeneratedContent,
    Action(Action),
    Submit(Form),
    ClearLocalInput,
    LeaveDraft,
    Known(usize),
    Active,
    ApplyProfiles {
        manifest: std::path::PathBuf,
        requested: Vec<String>,
    },
}
impl Shell {
    pub fn new() -> Self {
        Self {
            overlay: None,
            scroll: 0,
            page_rows: std::cell::Cell::new(1),
            init_draft: LineEdit::default(),
            clone_fields: Default::default(),
            incoming_fields: Default::default(),
            generated: None,
            template_file: None,
            local_inputs: None,
            open_template_editor: false,
            repair: None,
            configuration: None,
            path_focused: 0,
            form_details: false,
            form_feedback: None,
            picker_details: false,
            ignored_viewport: Default::default(),
            choose_draft: LineEdit::default(),
            adoption: AdoptionDraft::new(),
            return_to_adopt: false,
            manifest_draft: LineEdit::default(),
            manifest_focused: 0,
            check_profiles: vec![],
            unmanage_id: LineEdit::default(),
            backup_path: LineEdit::default(),
            unmanage_focused: 0,
        }
    }
    /// Page the currently visible inline metadata viewport.
    pub fn page(&mut self, down: bool) {
        let rows = self.page_rows.get().max(1);
        self.scroll = if down {
            self.scroll.saturating_add(rows)
        } else {
            self.scroll.saturating_sub(rows)
        };
    }
    pub fn text_entry(&self) -> bool {
        if self.form_details && matches!(self.overlay, Some(Overlay::Form(_))) {
            return false;
        }
        matches!(
            self.overlay,
            Some(Overlay::Form(Form::Clone | Form::Incoming | Form::Choose | Form::Init))
                if self.path_focused < 2
        ) || matches!(
            self.overlay,
            Some(Overlay::Form(Form::Repair | Form::Generated))
        ) || (matches!(self.overlay, Some(Overlay::Form(Form::TemplateFile)))
            && self
                .template_file
                .as_ref()
                .and_then(|screen| screen.draft())
                .is_some())
            || (matches!(self.overlay, Some(Overlay::Form(Form::LocalInputs)))
                && self.local_inputs.as_ref().is_some_and(|p| p.editing()))
            || (matches!(self.overlay, Some(Overlay::Form(Form::Configure)))
                && self
                    .configuration
                    .as_ref()
                    .is_some_and(|draft| !draft.is_default_row(draft.focus)))
            || (matches!(self.overlay, Some(Overlay::Form(Form::Adopt)))
                && self.adoption.focused < AdoptionDraft::FIELDS)
            || (matches!(self.overlay, Some(Overlay::Form(Form::Check)))
                && self.manifest_focused == 0)
            || matches!(self.overlay, Some(Overlay::Form(Form::BackupCopy)))
            || (matches!(
                self.overlay,
                Some(Overlay::Form(Form::KeepId | Form::RemoveId))
            ) && self.unmanage_focused == 0)
    }
    pub fn back(&mut self) {
        self.scroll = 0;
        self.local_inputs = None;
        self.overlay = if self.return_to_adopt {
            self.return_to_adopt = false;
            Some(Overlay::Form(Form::Adopt))
        } else {
            None
        };
    }
    pub fn finish_template_edit(&mut self, result: dort_core::Result<String>) {
        match self.overlay {
            Some(Overlay::Form(Form::TemplateFile)) => {
                let Some(draft) = self.template_file.as_mut().and_then(|s| s.draft_mut()) else {
                    return;
                };
                self.form_feedback = match result {
                    Ok(text) => {
                        draft.replace(text);
                        None
                    }
                    Err(error) => Some((Form::TemplateFile, error.to_string())),
                };
            }
            _ => {
                let Some(draft) = self.generated.as_mut() else {
                    return;
                };
                draft.focus_template();
                self.form_feedback = match result {
                    Ok(text) => {
                        draft.template.replace(text);
                        None
                    }
                    Err(error) => Some((Form::Generated, error.to_string())),
                };
            }
        }
    }
    pub fn field_cursor(&self, form: Form) -> Option<usize> {
        Some(match form {
            Form::Choose => self.choose_draft.cursor(),
            Form::Init => self.init_draft.cursor(),
            Form::Check => self.manifest_draft.cursor(),
            Form::Clone => self.clone_fields[self.path_focused].cursor(),
            Form::Incoming => self.incoming_fields[self.path_focused].cursor(),
            Form::KeepId | Form::RemoveId => self.unmanage_id.cursor(),
            Form::BackupCopy => self.backup_path.cursor(),
            Form::Adopt => self.adoption.field_ref(self.adoption.focused).cursor(),
            Form::Configure => self.configuration.as_ref()?.cursor()?,
            Form::Repair => self.repair.as_ref()?.cursor(),
            _ => return None,
        })
    }
    pub fn draft(&self, form: Form) -> &str {
        match form {
            Form::Choose => &self.choose_draft,
            Form::Init => &self.init_draft,
            Form::Clone => &self.clone_fields[1],
            Form::Configure
            | Form::Incoming
            | Form::Repair
            | Form::Generated
            | Form::LocalInputs
            | Form::TemplateFile => "",
            Form::Adopt => &self.adoption.target,
            Form::Check => &self.manifest_draft,
            Form::KeepId | Form::RemoveId => &self.unmanage_id,
            Form::BackupCopy => &self.backup_path,
        }
    }
    pub fn form_action(&mut self, command: super::forms::Command) -> Option<Intent> {
        let Some(Overlay::Form(form)) = self.overlay else {
            return None;
        };
        use super::forms::Command;
        match command {
            Command::Submit => Some(Intent::Submit(form)),
            Command::ClearLocalInput if form == Form::LocalInputs => Some(Intent::ClearLocalInput),
            Command::ClearLocalInput => None,
            Command::InsertLine => {
                if form == Form::Repair {
                    self.repair.as_mut()?.insert();
                }
                None
            }
            Command::OpenTemplateEditor => {
                self.open_template_editor = match form {
                    Form::Generated => self
                        .generated
                        .as_ref()
                        .is_some_and(|draft| !draft.entering_inputs() && !draft.content_is_file()),
                    Form::TemplateFile => self
                        .template_file
                        .as_ref()
                        .and_then(|screen| screen.draft())
                        .is_some_and(|draft| draft.editing_content()),
                    _ => false,
                };
                None
            }
            Command::ToggleGeneratedInput if form == Form::Generated => {
                self.generated.as_mut()?.toggle_value();
                self.form_feedback = None;
                None
            }
            Command::ToggleGeneratedDeclaration if form == Form::Generated => {
                self.generated.as_mut()?.toggle_declaration();
                self.form_feedback = None;
                None
            }
            Command::ToggleGeneratedInput | Command::ToggleGeneratedDeclaration => None,
            Command::OpenGeneratedContent if form == Form::Generated => {
                Some(Intent::OpenGeneratedContent)
            }
            Command::OpenGeneratedContent => None,
            Command::Toggle => {
                self.configuration.as_mut()?.toggle_default();
                None
            }
            Command::Choose => Some(Intent::Action(Action::Choose)),
            Command::Create => Some(Intent::Action(Action::Init)),
            Command::Profiles if form == Form::Check => {
                Some(Intent::Action(Action::StandaloneProfiles))
            }
            Command::Profiles => None,
            Command::Details => {
                self.form_details = !self.form_details;
                self.scroll = 0;
                None
            }
            Command::Discard => {
                match form {
                    Form::Adopt => self.adoption = AdoptionDraft::new(),
                    Form::Check => {
                        self.manifest_draft.clear();
                        self.check_profiles.clear();
                    }
                    _ => (),
                };
                None
            }
        }
    }
    /// Ignored picker keeps Unignore on its own key while details stay open.
    fn unignore_key(&self, code: KeyCode) -> Option<Intent> {
        let Some(Overlay::Ignored { paths, selected }) = &self.overlay else {
            return None;
        };
        (code == KeyCode::Char('u'))
            .then(|| paths.get(*selected))
            .flatten()
            .map(|path| Intent::Unignore(path.clone()))
    }
    pub fn key(&mut self, key: KeyEvent, known_count: usize, focused: bool) -> Option<Intent> {
        if !self.form_details
            && matches!(self.overlay, Some(Overlay::Form(_)))
            && matches!(
                key.code,
                KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
            )
        {
            self.form_feedback = None;
        }
        if matches!(
            self.overlay,
            Some(
                Overlay::Profiles(_)
                    | Overlay::Repositories { .. }
                    | Overlay::Ignored { .. }
                    | Overlay::Versions { .. }
            )
        ) {
            if key.code == KeyCode::F(3) {
                self.picker_details = !self.picker_details;
                self.scroll = 0;
                return None;
            }
            if self.picker_details {
                if key.code == KeyCode::Esc {
                    self.picker_details = false;
                } else if let Some(intent) = self.unignore_key(key.code) {
                    return Some(intent);
                } else {
                    ScrollKeys::DETAILS.apply(&mut self.scroll, key.code);
                }
                return None;
            }
        }
        if let Some(Overlay::Form(form)) = self.overlay {
            if key.code == KeyCode::F(3) {
                return if matches!(
                    form,
                    Form::Generated | Form::LocalInputs | Form::TemplateFile
                ) {
                    None
                } else {
                    self.form_action(super::forms::Command::Details)
                };
            }
            if self.form_details {
                if key.code == KeyCode::Esc {
                    self.form_details = false;
                } else {
                    ScrollKeys::DETAILS.apply(&mut self.scroll, key.code);
                }
                return None;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                let command = match key.code {
                    KeyCode::Char('r') => Some(super::forms::Command::Choose),
                    KeyCode::Char('n') => Some(super::forms::Command::Create),
                    KeyCode::Char('p') => Some(super::forms::Command::Profiles),
                    KeyCode::Char('d') => Some(super::forms::Command::Discard),
                    _ => None,
                };
                if let Some(command) = command {
                    return self.form_action(command);
                }
            }
        }
        if !matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            self.scroll = 0;
        }
        match self.overlay.as_mut()? {
            Overlay::Secrets(_) => (),
            Overlay::Ignored { paths, selected } => match key.code {
                KeyCode::Esc => self.overlay = None,
                KeyCode::Down | KeyCode::Char('j') => {
                    *selected = (*selected + 1).min(paths.len().saturating_sub(1))
                }
                KeyCode::Up | KeyCode::Char('k') => *selected = selected.saturating_sub(1),
                KeyCode::PageDown => {
                    *selected = (*selected + self.ignored_viewport.page())
                        .min(paths.len().saturating_sub(1))
                }
                KeyCode::PageUp => {
                    *selected = selected.saturating_sub(self.ignored_viewport.page())
                }
                KeyCode::Home => *selected = 0,
                KeyCode::End => *selected = paths.len().saturating_sub(1),
                KeyCode::Enter => {
                    if paths.get(*selected).is_some() {
                        self.picker_details = true;
                    }
                }
                KeyCode::Char('u') => {
                    if let Some(path) = paths.get(*selected) {
                        return Some(Intent::Unignore(path.clone()));
                    }
                }
                _ => (),
            },
            Overlay::Generated(_) | Overlay::DraftAbout(_) | Overlay::HostValues(_) => {
                unreachable!()
            }
            Overlay::About => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?')) {
                    self.overlay = None;
                }
            }
            Overlay::Versions { report, selected } => {
                let last = report.previous.len().saturating_sub(1);
                match key.code {
                    KeyCode::Esc => self.overlay = None,
                    KeyCode::Down | KeyCode::Char('j') => *selected = (*selected + 1).min(last),
                    KeyCode::Up | KeyCode::Char('k') => *selected = selected.saturating_sub(1),
                    KeyCode::PageDown => {
                        *selected = (*selected + usize::from(self.page_rows.get())).min(last)
                    }
                    KeyCode::PageUp => {
                        *selected = selected.saturating_sub(usize::from(self.page_rows.get()))
                    }
                    KeyCode::Home => *selected = 0,
                    KeyCode::End => *selected = last,
                    KeyCode::Enter if report.active.is_some() => {
                        if let Some(version) = report.previous.get(*selected) {
                            return Some(Intent::RestoreVersion(version.commit.clone()));
                        }
                    }
                    KeyCode::F(4) => return report.next.clone().map(Intent::LoadOlderVersions),
                    _ => (),
                }
            }
            Overlay::Profiles(picker) => {
                let count = picker.report.choices.known.len();
                match key.code {
                    KeyCode::Esc => self.overlay = Some(Overlay::Form(Form::Check)),
                    KeyCode::Down => {
                        picker.selected = (picker.selected + 1).min(count.saturating_sub(1))
                    }
                    KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
                    KeyCode::PageDown => {
                        picker.selected = (picker.selected + usize::from(self.page_rows.get()))
                            .min(count.saturating_sub(1))
                    }
                    KeyCode::PageUp => {
                        picker.selected = picker
                            .selected
                            .saturating_sub(usize::from(self.page_rows.get()))
                    }
                    KeyCode::Enter => {
                        return Some(Intent::ApplyProfiles {
                            manifest: picker.report.manifest.clone(),
                            requested: picker.requested.clone(),
                        });
                    }
                    KeyCode::Char(' ') => {
                        if let Some(name) = picker.report.choices.known.iter().nth(picker.selected)
                            && !picker.report.choices.mandatory.contains(name)
                        {
                            picker.problem = None;
                            if picker.requested.contains(name) {
                                picker.requested.retain(|p| p != name);
                            } else {
                                picker.requested.push(name.clone());
                            }
                        }
                    }
                    _ => (),
                }
            }
            Overlay::Form(Form::BackupCopy) => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Enter => return Some(Intent::Submit(Form::BackupCopy)),
                _ => self.backup_path.key(key),
            },
            Overlay::Form(Form::KeepId | Form::RemoveId) => {
                let Some(Overlay::Form(form)) = self.overlay else {
                    unreachable!()
                };
                match key.code {
                    KeyCode::Esc => self.overlay = None,
                    KeyCode::Tab | KeyCode::BackTab => {
                        self.unmanage_focused = 0;
                        self.scroll = 0;
                    }
                    KeyCode::Enter => return Some(Intent::Submit(form)),
                    _ if self.unmanage_focused == 0 => self.unmanage_id.key(key),
                    _ => (),
                }
            }
            Overlay::Form(Form::Check) => match key.code {
                KeyCode::Esc => self.overlay = None,
                KeyCode::Tab | KeyCode::BackTab => {
                    self.manifest_focused = 0;
                    self.scroll = 0;
                }
                KeyCode::Enter => return Some(Intent::Submit(Form::Check)),
                _ => self.manifest_draft.key(key),
            },
            Overlay::Form(Form::Adopt) => {
                let draft = &mut self.adoption;
                match key.code {
                    KeyCode::Esc => self.overlay = None,
                    KeyCode::Tab | KeyCode::BackTab => {
                        let backwards = key.code == KeyCode::BackTab
                            || key.modifiers.contains(KeyModifiers::SHIFT);
                        draft.focused = (draft.focused
                            + if backwards {
                                AdoptionDraft::FIELDS - 1
                            } else {
                                1
                            })
                            % AdoptionDraft::FIELDS;
                        self.scroll = 0;
                    }
                    KeyCode::Enter => return Some(Intent::Submit(Form::Adopt)),
                    _ if draft.focused != AdoptionDraft::PROFILES_FIELD => {
                        draft.field(draft.focused).key(key);
                    }
                    _ => (),
                }
            }
            Overlay::Form(Form::Repair) => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Enter => return Some(Intent::Submit(Form::Repair)),
                _ => self.repair.as_mut()?.key(key),
            },
            Overlay::Form(Form::TemplateFile) => {
                if key.code == KeyCode::Esc {
                    return Some(Intent::LeaveDraft);
                }
            }
            Overlay::Form(Form::Generated) => {
                let draft = self.generated.as_mut()?;
                match key.code {
                    KeyCode::Esc if !draft.back() => return Some(Intent::LeaveDraft),
                    KeyCode::Esc => self.form_feedback = None,
                    KeyCode::Enter
                        if draft.enter_continues(focused) && key.modifiers.is_empty() =>
                    {
                        return Some(Intent::Submit(Form::Generated));
                    }
                    KeyCode::Char(' ')
                        if focused && draft.on_content_row() && key.modifiers.is_empty() =>
                    {
                        self.form_feedback = None;
                        return Some(Intent::OpenGeneratedContent);
                    }
                    KeyCode::F(6) if focused && draft.entering_inputs() => {
                        return self.form_action(super::forms::Command::ToggleGeneratedInput);
                    }
                    KeyCode::F(5) if !draft.entering_inputs() => {
                        return self.form_action(super::forms::Command::OpenTemplateEditor);
                    }
                    _ if focused => {
                        if let Err(error) = draft.key(key) {
                            self.form_feedback = Some((Form::Generated, error.to_string()));
                        }
                    }
                    _ => (),
                }
            }
            Overlay::Form(Form::LocalInputs) => {
                let panel = self.local_inputs.as_mut()?;
                match key.code {
                    KeyCode::Esc => return Some(Intent::LeaveDraft),
                    KeyCode::Enter
                        if (!panel.editing() || !focused) && key.modifiers.is_empty() =>
                    {
                        return Some(Intent::Submit(Form::LocalInputs));
                    }
                    KeyCode::F(6) if !panel.editing() => return Some(Intent::ClearLocalInput),
                    _ => {
                        self.form_feedback = panel
                            .key(key)
                            .err()
                            .map(|e| (Form::LocalInputs, e.to_string()));
                    }
                }
            }
            Overlay::Form(Form::Configure) => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Enter => return Some(Intent::Submit(Form::Configure)),
                _ => self.configuration.as_mut()?.key(key),
            },
            Overlay::Form(Form::Incoming) => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Tab | KeyCode::BackTab => self.path_focused ^= 1,
                KeyCode::Enter => return Some(Intent::Submit(Form::Incoming)),
                _ => self.incoming_fields[self.path_focused].key(key),
            },
            Overlay::Form(Form::Clone) => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Tab | KeyCode::BackTab => self.path_focused ^= 1,
                KeyCode::Enter => return Some(Intent::Submit(Form::Clone)),
                _ => self.clone_fields[self.path_focused].key(key),
            },
            Overlay::Form(form) => {
                let form = *form;
                let draft = match form {
                    Form::Choose => &mut self.choose_draft,
                    Form::Init => &mut self.init_draft,
                    Form::Configure
                    | Form::Generated
                    | Form::LocalInputs
                    | Form::TemplateFile
                    | Form::Repair
                    | Form::Clone
                    | Form::Incoming
                    | Form::Adopt
                    | Form::Check
                    | Form::KeepId
                    | Form::RemoveId
                    | Form::BackupCopy => {
                        unreachable!()
                    }
                };
                match key.code {
                    KeyCode::Esc => self.back(),
                    KeyCode::Tab | KeyCode::BackTab => self.path_focused = 0,
                    KeyCode::Enter => return Some(Intent::Submit(form)),
                    _ if self.path_focused == 0 => draft.key(key),
                    _ => (),
                }
            }
            Overlay::Repositories { selected } => match key.code {
                KeyCode::Esc => self.back(),
                KeyCode::Down => *selected = selected.saturating_add(1).min(known_count + 1),
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::PageDown => {
                    *selected = (*selected + usize::from(self.page_rows.get())).min(known_count + 1)
                }
                KeyCode::PageUp => {
                    *selected = selected.saturating_sub(usize::from(self.page_rows.get()))
                }
                KeyCode::Enter if *selected == 0 => {
                    self.scroll = 0;
                    self.path_focused = 0;
                    self.overlay = Some(Overlay::Form(Form::Choose))
                }
                KeyCode::Enter if *selected == 1 => return Some(Intent::Active),
                KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Some(Intent::Action(Action::Init));
                }
                KeyCode::Enter => return Some(Intent::Known(*selected - 2)),
                _ => (),
            },
        }
        None
    }
}
