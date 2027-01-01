use super::{
    actions::{Output, Task},
    app::App,
    components as ui,
    input::Target,
    line_edit::LineEdit,
    shell::Overlay,
};
use crate::services::secrets as service;
use dort_core::{
    Result,
    context::HostContext,
    model::SecretEntry,
    secrets::{self, SecretStage},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};
use std::path::{Path, PathBuf};

pub enum Request {
    Open,
    Add(PathBuf, SecretEntry),
    Import(PathBuf, String),
    Deploy(PathBuf, String),
    Delete(PathBuf, String),
}

pub enum Setup {
    Key,
    AddThisKey,
    Add(String),
}

impl Setup {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Key => "Set up key",
            Self::AddThisKey => "Add this key",
            Self::Add(_) => "Add public key",
        }
    }

    pub fn report(&self, repository: &Path) -> String {
        let path = safe_path(&secrets::public_keys_path(repository));
        match self {
            Self::Key => "Your private key unlocks files and stays on this computer.\nBack it up in a private place. Share only the public key.".into(),
            Self::AddThisKey => format!("Let this computer unlock new saves by adding its public key to:\n{path}"),
            Self::Add(key) => format!("Add public key:\n{key}\n\nPublic keys file:\n{path}\n\nThis key can unlock new saves. Existing encrypted files stay unchanged."),
        }
    }

    pub fn execute(self, host: &HostContext, repository: &Path) -> Result<Output> {
        let show_key = matches!(self, Self::Key);
        match self {
            Self::Key => secrets::init(host)?,
            Self::AddThisKey => secrets::add_recipient(host, repository, None)?,
            Self::Add(ref recipient) => secrets::add_recipient(host, repository, Some(recipient))?,
        };
        let mut page = Page::load(host, repository)?;
        if show_key {
            page.mode = Mode::Keys(0);
        }
        Ok(Output::Secrets(Box::new(page)))
    }
}

pub struct Page {
    root: PathBuf,
    entries: Vec<(SecretEntry, SecretStage)>,
    local: Option<String>,
    recipients: Vec<String>,
    private_key_path: PathBuf,
    public_keys_path: PathBuf,
    selected: usize,
    mode: Mode,
}

enum Mode {
    Entries,
    Keys(u16),
    PublicKey(PublicKeyDraft),
    Add { fields: [LineEdit; 2], focus: usize },
}

#[derive(Default)]
struct PublicKeyDraft {
    candidate: LineEdit,
    feedback: Option<&'static str>,
}

impl PublicKeyDraft {
    const MAX_LEN: usize = 63;

    fn parse(text: &str) -> Option<String> {
        let text = text.trim();
        if text.len() > Self::MAX_LEN {
            return None;
        }
        secrets::parse_public_recipient(text).ok()
    }

    fn shown(&self) -> String {
        let len = self.candidate.len();
        if len == 0 {
            return String::new();
        }
        Self::parse(&self.candidate).unwrap_or_else(|| {
            let unit = if len == 1 { "character" } else { "characters" };
            format!("{} ({len} {unit})", "*".repeat(len.min(8)))
        })
    }

    fn paste(&mut self, text: &str) {
        if let Some(public) = Self::parse(text) {
            self.candidate = public.into();
            self.feedback = None;
        } else {
            self.candidate.clear();
            self.feedback = Some(if text.trim_start().starts_with("AGE-SECRET-KEY-") {
                "That is a private key. Copy the public key that starts with age1."
            } else {
                "Paste the complete public key that starts with age1."
            });
        }
    }

    fn edit(&mut self, key: KeyEvent) {
        if matches!(key.code, KeyCode::Char(c) if !c.is_ascii_alphanumeric()) {
            return;
        }
        if self.candidate.key_limited(key, Self::MAX_LEN) {
            self.feedback = None;
        }
    }

    fn shown_cursor(&self) -> usize {
        if Self::parse(&self.candidate).is_some() {
            self.candidate.cursor()
        } else {
            self.candidate.cursor().min(8)
        }
    }
}

impl Page {
    pub fn load(host: &HostContext, root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            entries: secrets::stages(host, root)?,
            local: secrets::local_recipient(host)?,
            recipients: secrets::recipients(host, root)?,
            private_key_path: secrets::private_key_path(host),
            public_keys_path: secrets::public_keys_path(root),
            selected: 0,
            mode: Mode::Entries,
        })
    }

    pub fn select_id(&mut self, id: &str) {
        if let Some(index) = self.entries.iter().position(|(entry, _)| entry.id == id) {
            self.selected = index;
        }
    }

    pub(super) fn restore_selection(&mut self, previous: &Self) {
        if self.root == previous.root
            && !matches!(previous.mode, Mode::Add { .. })
            && let Some((entry, _)) = previous.entries.get(previous.selected)
        {
            self.select_id(&entry.id);
        }
    }

    pub(super) fn mark_selected_saved(&mut self) {
        if let Some((_, stage)) = self.entries.get_mut(self.selected) {
            *stage = SecretStage::Saved;
        }
    }

    pub(super) fn is_destination(&self) -> bool {
        matches!(self.mode, Mode::Entries)
    }

    fn selected_action(&self) -> Option<(&SecretEntry, &SecretStage, &'static str)> {
        if !self.is_destination() || !self.ready() {
            return None;
        }
        let (entry, stage) = self.entries.get(self.selected)?;
        let label = match stage {
            SecretStage::Saved => "Review deploy",
            SecretStage::Import => "Import existing file",
            SecretStage::New => "Create new secret",
            SecretStage::Unavailable(_) => return None,
        };
        Some((entry, stage, label))
    }

    fn ready(&self) -> bool {
        self.local
            .as_ref()
            .is_some_and(|local| self.recipients.contains(local))
    }

    pub(in crate::tui) fn wheel_scroll(&mut self, code: KeyCode) {
        match &mut self.mode {
            Mode::Keys(scroll) => {
                ui::reader::ScrollKeys::DETAILS
                    .with_end()
                    .apply(scroll, code);
            }
            Mode::Entries => {
                let last = self.entries.len().saturating_sub(1);
                self.selected = match code {
                    KeyCode::PageUp | KeyCode::Up => self.selected.saturating_sub(1),
                    KeyCode::PageDown | KeyCode::Down => (self.selected + 1).min(last),
                    _ => self.selected,
                };
            }
            _ => (),
        }
    }

    pub(super) fn help_topic(&self) -> super::help::Topic {
        match self.mode {
            Mode::Entries => super::help::Topic::Secrets,
            Mode::Keys(_) | Mode::PublicKey(_) => super::help::Topic::SecretKeys,
            Mode::Add { .. } => super::help::Topic::SecretAdd,
        }
    }

    fn entering_input(&self) -> bool {
        matches!(self.mode, Mode::PublicKey(_) | Mode::Add { .. })
    }

    fn select(&mut self, row: usize) {
        if self.is_destination() && row < self.entries.len() {
            self.selected = row;
        }
    }

    pub fn draw(&self, frame: &mut Frame, body: Rect, app: &App) {
        match &self.mode {
            Mode::Entries => {
                let guidance = match self.entries.get(self.selected).map(|(_, stage)| stage) {
                    None => "Choose Add secret to get started.".into(),
                    Some(SecretStage::Saved) => "An encrypted copy exists.".into(),
                    Some(SecretStage::Import) => "Local file found. No encrypted copy yet.".into(),
                    Some(SecretStage::New) => "No local file or encrypted copy yet.".into(),
                    Some(SecretStage::Unavailable(reason)) => {
                        format!("Secret unavailable. {}", super::views::safe(reason))
                    }
                };
                let guidance = if self.entries.is_empty() || app.dry_run {
                    guidance
                } else if self.local.is_none() {
                    format!(
                        "{guidance}\nThis computer has no private key. Open Keys and choose Set up key."
                    )
                } else if !self.ready() {
                    format!(
                        "{guidance}\nThis repository does not list this computer's public key. Choose Add this key to unlock new saves."
                    )
                } else {
                    guidance
                };
                let rows: Vec<_> = self
                    .entries
                    .iter()
                    .map(|(entry, _)| (&entry.id, safe_path(&entry.target)))
                    .collect();
                list(
                    frame,
                    body,
                    app,
                    &rows
                        .iter()
                        .map(|(id, name)| (id.as_str(), name.as_str()))
                        .collect::<Vec<_>>(),
                    "LOCAL FILE",
                    self.selected,
                    &guidance,
                );
                if let Some((_, stage, label)) = self.selected_action() {
                    button(app, label, KeyCode::Enter);
                    if *stage == SecretStage::Saved {
                        button(app, "Edit encrypted copy", KeyCode::Char('e'));
                    }
                }
                button(app, "Add secret", KeyCode::Char('n'));
                if !app.dry_run && self.local.is_some() && !self.ready() {
                    button(app, "Add this key", KeyCode::Char('a'));
                }
                if !self.entries.is_empty() {
                    button(app, "Review deletion", KeyCode::Char('d'));
                }
                button(app, "Keys", KeyCode::Char('i'));
            }
            Mode::Keys(scroll) => {
                let allowed = if self.recipients.is_empty() {
                    "No public keys added yet.".into()
                } else {
                    self.recipients.join("\n")
                };
                let next = if self.local.is_some() && !self.ready() {
                    "\n\nChoose Add this key so this computer can unlock new saves."
                } else {
                    ""
                };
                let text = format!(
                    "This computer's public key\n{}\n\nPrivate key path\n{}\n\nRepository public keys file\n{}\n\nPublic keys allowed to unlock new saves\n{allowed}{next}\n\nShare only public keys that start with age1. Back up your private key in a private place.",
                    self.local.as_deref().unwrap_or("Set up a key first."),
                    safe_path(&self.private_key_path),
                    safe_path(&self.public_keys_path),
                );
                ui::report(frame, body, "Keys", ui::review_text(&text), *scroll, false);
                let page_rows = ui::reader::titled_pane_rows(body);
                app.hits.set_page_rows(page_rows);
                app.shell.page_rows.set(page_rows);
                if !app.dry_run {
                    if self.local.is_none() {
                        button(app, "Set up key", KeyCode::Char('n'));
                    }
                    if self.local.is_some() && !self.ready() {
                        button(app, "Add this key", KeyCode::Char('a'));
                    }
                    button(app, "Add public key", KeyCode::Char('p'));
                }
            }
            Mode::Add { fields, focus } => {
                ui::prose(
                    frame,
                    Rect::new(body.x, body.y, body.width, 1),
                    "Add secret",
                    ui::heading(),
                );
                let area = Rect::new(
                    body.x,
                    body.y + 2,
                    body.width,
                    body.height.saturating_sub(2),
                );
                ui::field_page(
                    frame,
                    area,
                    &[
                        ("Secret name", &fields[0]),
                        ("Local file path (e.g. ~/.config/app/token)", &fields[1]),
                    ],
                    *focus,
                    &app.hits,
                    |index| Target::FormControl(index, false),
                    ui::FormActions {
                        cursor: Some(fields[*focus].cursor()),
                        choices: &[],
                        toggles: &[],
                        buttons: &[ui::ActionButton {
                            label: "Review changes",
                            key: "Enter",
                            target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                        }],
                        feedback: None,
                    },
                );
            }
            Mode::PublicKey(draft) => {
                ui::prose(
                    frame,
                    Rect::new(body.x, body.y, body.width, 1),
                    "Add public key",
                    ui::heading(),
                );
                let area = Rect::new(
                    body.x,
                    body.y + 2,
                    body.width,
                    body.height.saturating_sub(2),
                );
                let shown = draft.shown();
                ui::field_page(
                    frame,
                    area,
                    &[("Public key (starts with age1)", &shown)],
                    0,
                    &app.hits,
                    |index| Target::FormControl(index, false),
                    ui::FormActions {
                        cursor: Some(draft.shown_cursor()),
                        choices: &[],
                        toggles: &[],
                        buttons: &[ui::ActionButton {
                            label: "Review",
                            key: "Enter",
                            target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                        }],
                        feedback: Some(match draft.feedback {
                            Some(text) => ui::Feedback {
                                text,
                                tone: ui::design::Tone::Error,
                            },
                            None => ui::Feedback {
                                text: "Type or paste the full public key.",
                                tone: ui::design::Tone::Neutral,
                            },
                        }),
                    },
                );
            }
        }
    }
}

fn list(
    frame: &mut Frame,
    body: Rect,
    app: &App,
    rows: &[(&str, &str)],
    column: &'static str,
    selected: usize,
    note: &str,
) {
    ui::choice::draw(
        frame,
        body,
        &app.hits,
        ui::choice::View {
            rows,
            column,
            described: false,
            selected,
            details: false,
            scroll: 0,
            note: Some(note),
            feedback: None,
        },
    );
}

fn safe_path(path: &Path) -> String {
    super::views::safe(&path.display().to_string())
}

fn button(app: &App, label: &'static str, code: KeyCode) {
    let key = match code {
        KeyCode::Char('n') => "n",
        KeyCode::Char('i') => "i",
        KeyCode::Char('a') => "a",
        KeyCode::Char('p') => "p",
        KeyCode::Char('e') => "e",
        KeyCode::Char('d') => "d",
        KeyCode::Enter => "Enter",
        _ => unreachable!(),
    };
    app.presented(
        label,
        key,
        Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
    );
}

impl App {
    fn secrets_page(&mut self) -> Option<&mut Page> {
        match self.shell.overlay.as_mut()? {
            Overlay::Secrets(page) => Some(page),
            _ => None,
        }
    }

    pub fn select_secret_row(&mut self, row: usize) {
        if let Some(page) = self.secrets_page() {
            page.select(row);
        }
    }

    pub fn entering_secret_input(&self) -> bool {
        self.preview.is_none()
            && self.error.is_none()
            && !self.is_busy()
            && !self.result.visible
            && self.help.is_none()
            && self.more.is_none()
            && self.choice.is_none()
            && matches!(&self.shell.overlay, Some(Overlay::Secrets(page)) if page.entering_input())
    }

    pub(super) fn secret_path(&self) -> Option<&LineEdit> {
        let Some(Overlay::Secrets(page)) = &self.shell.overlay else {
            return None;
        };
        match &page.mode {
            Mode::Add { fields, focus: 1 } => Some(&fields[1]),
            _ => None,
        }
    }

    pub(super) fn secret_path_mut(&mut self) -> Option<&mut LineEdit> {
        match &mut self.secrets_page()?.mode {
            Mode::Add { fields, focus: 1 } => Some(&mut fields[1]),
            _ => None,
        }
    }

    pub fn focus_secret_input(&mut self, index: usize) {
        if let Some(page) = self.secrets_page()
            && let Mode::Add { focus, .. } = &mut page.mode
        {
            *focus = index.min(1);
        }
    }

    pub fn paste_secret_input(&mut self, text: &str) {
        if !self.entering_secret_input() {
            return;
        }
        match self.secrets_page().map(|page| &mut page.mode) {
            Some(Mode::PublicKey(draft)) => draft.paste(text),
            Some(Mode::Add { fields, focus }) if !text.chars().any(char::is_control) => {
                let field = &mut fields[*focus];
                if field.len() + text.len() <= 4096 {
                    field.insert(text);
                }
            }
            _ => (),
        }
    }

    pub fn secrets_key(&mut self, key: KeyEvent) -> Option<Task> {
        let dry_run = self.dry_run;
        let page_rows = self.hits.page_rows();
        let page = self.secrets_page()?;
        if let Mode::Add { fields, focus } = &mut page.mode {
            match key.code {
                KeyCode::Esc => page.mode = Mode::Entries,
                KeyCode::Tab | KeyCode::BackTab => *focus ^= 1,
                KeyCode::Enter if key.modifiers.is_empty() => {
                    return Some(Task::Secrets(Request::Add(
                        page.root.clone(),
                        SecretEntry {
                            id: fields[0].trim().into(),
                            target: PathBuf::from(fields[1].as_str()),
                        },
                    )));
                }
                _ => fields[*focus].key(key),
            }
            return None;
        }
        if let Mode::PublicKey(draft) = &mut page.mode {
            match key.code {
                KeyCode::Esc => page.mode = Mode::Keys(0),
                KeyCode::Enter if !dry_run && key.modifiers.is_empty() => {
                    if let Some(recipient) = PublicKeyDraft::parse(&draft.candidate) {
                        let root = page.root.clone();
                        page.mode = Mode::Keys(0);
                        return Some(Task::ReviewSecretSetup(root, Setup::Add(recipient)));
                    }
                    draft.feedback = Some(if draft.candidate.is_empty() {
                        "Type or paste a public key that starts with age1."
                    } else {
                        "Enter the complete public key that starts with age1."
                    });
                }
                _ => draft.edit(key),
            }
            return None;
        }
        if let Mode::Keys(scroll) = &mut page.mode
            && ui::reader::ScrollKeys::new(1, page_rows)
                .with_end()
                .apply(scroll, key.code)
        {
            return None;
        }
        match key.code {
            KeyCode::Esc if matches!(page.mode, Mode::Keys(_)) => page.mode = Mode::Entries,
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Tab
            | KeyCode::BackTab
                if page.is_destination() =>
            {
                let last = page.entries.len().saturating_sub(1);
                let page_rows = usize::from(page_rows);
                page.selected = match key.code {
                    KeyCode::Up | KeyCode::BackTab => page.selected.saturating_sub(1),
                    KeyCode::PageUp => page.selected.saturating_sub(page_rows),
                    KeyCode::Home => 0,
                    KeyCode::End => last,
                    KeyCode::PageDown => (page.selected + page_rows).min(last),
                    _ => (page.selected + 1).min(last),
                };
            }
            KeyCode::Char('n') if matches!(page.mode, Mode::Entries) => {
                page.mode = Mode::Add {
                    fields: Default::default(),
                    focus: 0,
                };
            }
            KeyCode::Char('d') if page.is_destination() && key.modifiers.is_empty() => {
                let (entry, _) = page.entries.get(page.selected)?;
                return Some(Task::Secrets(Request::Delete(
                    page.root.clone(),
                    entry.id.clone(),
                )));
            }
            KeyCode::Char('i') if page.is_destination() => page.mode = Mode::Keys(0),
            KeyCode::Char('n')
                if !dry_run && matches!(page.mode, Mode::Keys(_)) && page.local.is_none() =>
            {
                return Some(Task::ReviewSecretSetup(page.root.clone(), Setup::Key));
            }
            KeyCode::Char('a') if !dry_run && page.local.is_some() && !page.ready() => {
                return Some(Task::ReviewSecretSetup(
                    page.root.clone(),
                    Setup::AddThisKey,
                ));
            }
            KeyCode::Char('p') if !dry_run && matches!(page.mode, Mode::Keys(_)) => {
                page.mode = Mode::PublicKey(PublicKeyDraft::default());
            }
            KeyCode::Char('e') | KeyCode::Enter if key.modifiers.is_empty() => {
                let (entry, stage, _) = page.selected_action()?;
                let (root, id) = (page.root.clone(), entry.id.clone());
                match (key.code, stage) {
                    (KeyCode::Enter, SecretStage::Import) => {
                        return Some(Task::Secrets(Request::Import(root, id)));
                    }
                    (KeyCode::Enter, SecretStage::Saved) => {
                        return Some(Task::Secrets(Request::Deploy(root, id)));
                    }
                    (KeyCode::Enter, SecretStage::New)
                    | (KeyCode::Char('e'), SecretStage::Saved) => {
                        self.open_secret_editor = Some((root, id));
                    }
                    _ => (),
                }
            }
            _ => (),
        }
        None
    }

    pub fn finish_secret_edit(&mut self, result: Result<dort_core::secrets::PreparedSecretEdit>) {
        let result = result.and_then(|edit| {
            if edit.review().action == secrets::SecretAction::Unchanged {
                return edit.approve().execute().map(Output::SecretSaved);
            }
            Ok(Output::Preview(super::actions::Pending::Secret(
                service::Prepared::Edit(Box::new(edit)),
            )))
        });
        self.complete_task(result);
    }
}
