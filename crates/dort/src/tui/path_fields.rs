use super::{
    app::App,
    line_edit::LineEdit,
    path_picker::{Base, Completion, Input, Kind, Patch, Picker},
    tools::SettingsPath,
};
use ratatui::crossterm::event::KeyCode;

#[derive(Clone, Copy)]
pub(super) enum Field {
    Choose,
    Init,
    Check,
    Clone(usize),
    Incoming,
    Adopt(usize),
    Batch(usize),
    Configure(Base, Kind),
    Generated(Base),
    Template,
    Git,
    ToolsSettings(SettingsPath),
    CloseRecord(usize),
    Secret,
}

impl Field {
    fn policy(self) -> (Base, Kind) {
        use Base::*;
        use Kind::*;
        match self {
            Self::Choose | Self::Init | Self::Clone(_) | Self::Git => (Local, Folder),
            Self::Incoming => (Git, Folder),
            Self::Check => (Local, File),
            Self::ToolsSettings(SettingsPath::Location) => (Absolute, Folder),
            Self::ToolsSettings(_) | Self::CloseRecord(0) => (Absolute, File),
            Self::CloseRecord(_) => (Absolute, Folder),
            Self::Adopt(0) | Self::Batch(0) | Self::Secret => (Home, File),
            Self::Adopt(_) | Self::Batch(_) => (Repository, File),
            Self::Configure(base, kind) => (base, kind),
            Self::Generated(base) => (base, File),
            Self::Template => (Templates, File),
        }
    }

    fn line_mut(self, app: &mut App) -> Option<&mut LineEdit> {
        Some(match self {
            Self::Choose => &mut app.shell.choose_draft,
            Self::Init => &mut app.shell.init_draft,
            Self::Check => &mut app.shell.manifest_draft,
            Self::Clone(index) => &mut app.shell.clone_fields[index],
            Self::Incoming => &mut app.shell.incoming_fields[0],
            Self::Adopt(index) => app.shell.adoption.field(index),
            Self::Batch(index) => {
                let editor = app.batch_editor.as_mut()?;
                editor.drafts[editor.item].field(index)
            }
            Self::Configure(..) => app.shell.configuration.as_mut()?.focused_line_mut()?,
            Self::Git => &mut app.git_view.draft,
            Self::ToolsSettings(path) => app.tools_view.settings.path_line_mut(path)?,
            Self::CloseRecord(index) => &mut app.tools_view.installation.fields[index],
            Self::Secret => app.secret_path_mut()?,
            Self::Generated(_) | Self::Template => return None,
        })
    }

    fn snapshot(self, app: &mut App) -> Option<(&str, usize)> {
        match self {
            Self::Generated(_) => app.shell.generated.as_ref()?.path_input(),
            Self::Template => app.shell.template_file.as_ref()?.draft()?.path_input(),
            _ => {
                let line = self.line_mut(app)?;
                Some((line.as_str(), line.cursor()))
            }
        }
    }

    pub fn apply(self, app: &mut App, patch: Patch) {
        let Some((before, _)) = self.snapshot(app) else {
            return;
        };
        if before.get(patch.range.clone()).is_none()
            || before.len() - patch.range.len() + patch.text.len() > 4096
        {
            return;
        }
        match self {
            Self::Generated(_) => {
                if let Some(draft) = &mut app.shell.generated {
                    draft.apply_path(patch);
                }
            }
            Self::Template => {
                if let Some(draft) = app
                    .shell
                    .template_file
                    .as_mut()
                    .and_then(|screen| screen.draft_mut())
                {
                    draft.apply_path(patch);
                }
            }
            Self::ToolsSettings(path) => app.tools_view.settings.update_path(path, |line| {
                line.replace(patch.range, &patch.text);
            }),
            _ => {
                if let Some(line) = self.line_mut(app) {
                    line.replace(patch.range, &patch.text);
                }
            }
        }
        if matches!(self, Self::Configure(..))
            && let Some(draft) = &mut app.shell.configuration
        {
            draft.feedback = None;
        }
        app.shell.form_feedback = None;
    }

    fn input(self, app: &mut App) -> Option<Input> {
        let (base, kind) = self.policy();
        let kind = if matches!(self, Self::CloseRecord(2)) && app.tools_view.installation.close_npm
        {
            Kind::File
        } else {
            kind
        };
        let (value, cursor) = self.snapshot(app)?;
        Some(Input {
            value: value.to_owned(),
            cursor,
            base,
            kind,
            list: matches!(self, Self::CloseRecord(1)),
            remote: matches!(self, Self::Clone(0) | Self::Incoming),
        })
    }
}

impl App {
    pub(super) fn focused_path(&self) -> Option<Field> {
        let shell = &self.shell;
        let tools = &self.tools_view;
        if self.entering_secret_input() {
            return self.secret_path().map(|_| Field::Secret);
        }
        if !self.form_has_focus() {
            return None;
        }
        Some(match self.form_page()? {
            "choose" => Field::Choose,
            "init" => Field::Init,
            "check" => Field::Check,
            "clone" => Field::Clone(shell.path_focused),
            "incoming Git settings" if shell.path_focused == 0 => Field::Incoming,
            "adopt" if matches!(shell.adoption.focused, 0 | 2) => {
                Field::Adopt(shell.adoption.focused)
            }
            "batch item" => {
                let editor = self.batch_editor.as_ref()?;
                let index = editor.focused % super::shell::AdoptionDraft::FIELDS;
                if !matches!(index, 0 | 2) {
                    return None;
                }
                Field::Batch(index)
            }
            "configuration" => {
                let (base, kind) = shell.configuration.as_ref()?.path_policy()?;
                Field::Configure(base, kind)
            }
            "generated file" => Field::Generated(shell.generated.as_ref()?.path_base()?),
            "template file"
                if shell
                    .template_file
                    .as_ref()?
                    .draft()?
                    .path_input()
                    .is_some() =>
            {
                Field::Template
            }
            "git scope" => Field::Git,
            "tool settings" => Field::ToolsSettings(tools.settings.focused_path()?),
            "installation" => Field::CloseRecord(tools.installation.focus),
            _ => return None,
        })
    }

    pub(super) fn handle_path_key(&mut self, code: KeyCode) -> bool {
        if !matches!(code, KeyCode::Tab | KeyCode::F(7)) {
            return false;
        }
        let Some(field) = self.focused_path() else {
            return false;
        };
        let Some(input) = field.input(self) else {
            return false;
        };
        let local = self.local_paths();
        let repository = self
            .data
            .as_ref()
            .and_then(|data| data.repository.as_deref())
            .or(self.repository.as_deref());
        let git = self.git_view.root.as_deref();
        if code == KeyCode::F(7) {
            if let Some(picker) = input.browse(local, repository, git) {
                self.open_path_picker(field, picker);
            }
            return true;
        }
        match input.complete(local, repository, git) {
            Some(Completion::Patch(patch)) => field.apply(self, patch),
            Some(Completion::Picker(picker)) => self.open_path_picker(field, picker),
            None => return false,
        }
        true
    }

    fn open_path_picker(&mut self, field: Field, picker: Picker) {
        self.choice = Some(super::choice::Choice::paths(field, picker));
        self.hits.clear();
    }
}
