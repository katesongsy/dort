use super::{
    actions::{Output, Task},
    app::App,
    components as ui,
    input::Target,
    shell::Overlay,
};
use crate::services::secrets as service;
use dort_core::{Result, context::HostContext, model::SecretEntry, secrets};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};
use std::path::{Path, PathBuf};

pub enum Request {
    Open,
    Deploy(PathBuf, String),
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
            Self::Add(_) => "Add recipient",
        }
    }

    pub fn report(&self, repository: &Path) -> String {
        let root = super::views::safe(&repository.display().to_string());
        match self {
            Self::Key => "Set up a private host age key.\nDort shows only the public recipient.\nBack up the private key securely.".into(),
            Self::AddThisKey => format!("Add this host's public key to:\n{root}/secrets/recipients.txt\n\nThe list applies the next time a secret is saved."),
            Self::Add(recipient) => format!("Add public recipient:\n{recipient}\n\nFile: {root}/secrets/recipients.txt\nThe list applies the next time a secret is saved."),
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
    entries: Vec<SecretEntry>,
    local: Option<String>,
    recipients: Vec<String>,
    selected: usize,
    mode: Mode,
}

enum Mode {
    Entries,
    Keys(usize),
    Recipient(String),
}

impl Page {
    pub fn load(host: &HostContext, root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            entries: secrets::list(host, root)?,
            local: secrets::local_recipient(host)?,
            recipients: secrets::recipients(host, root)?,
            selected: 0,
            mode: Mode::Entries,
        })
    }

    fn ready(&self) -> bool {
        self.local
            .as_ref()
            .is_some_and(|local| self.recipients.contains(local))
    }

    pub(super) fn help_topic(&self) -> super::help::Topic {
        match self.mode {
            Mode::Entries => super::help::Topic::Secrets,
            Mode::Keys(_) | Mode::Recipient(_) => super::help::Topic::SecretRecipients,
        }
    }

    pub fn entering_recipient(&self) -> bool {
        matches!(self.mode, Mode::Recipient(_))
    }

    fn select(&mut self, row: usize) {
        match &mut self.mode {
            Mode::Entries if row < self.entries.len() => self.selected = row,
            Mode::Keys(selected) if row <= self.recipients.len() => *selected = row,
            _ => (),
        }
    }

    pub fn draw(&self, frame: &mut Frame, body: Rect, app: &App) {
        match &self.mode {
            Mode::Entries => {
                let guidance = if self.local.is_none() {
                    "Set up a host key."
                } else if !self.ready() {
                    "Add this key to the repository."
                } else if self.entries.is_empty() {
                    "Add a [[secrets]] entry to dort.toml."
                } else {
                    "Select a secret. Edit in a trusted terminal editor; disable swap, backups and history."
                };
                let rows: Vec<_> = self
                    .entries
                    .iter()
                    .map(|entry| {
                        (
                            &entry.id,
                            super::views::safe(&entry.target.display().to_string()),
                        )
                    })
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
                    guidance,
                );
                if !app.dry_run && self.local.is_none() {
                    button(app, "Set up key", 'k');
                }
                if !app.dry_run && self.local.is_some() && !self.ready() {
                    button(app, "Add this key", 'a');
                }
                if self.ready() && !self.entries.is_empty() {
                    button(app, "Edit", 'e');
                    button(app, "Deploy", 'd');
                }
                button(app, "Recipients", 's');
            }
            Mode::Keys(selected) => {
                let mut rows = vec![(
                    "This host",
                    self.local.as_deref().unwrap_or("Set up a key first"),
                )];
                rows.extend(
                    self.recipients
                        .iter()
                        .map(|key| ("Repository", key.as_str())),
                );
                list(
                    frame,
                    body,
                    app,
                    &rows,
                    "PUBLIC AGE RECIPIENT",
                    *selected,
                    "Share public recipients. Keep the private key safe.",
                );
                if !app.dry_run {
                    if self.local.is_none() {
                        button(app, "Set up key", 'k');
                    }
                    if self.local.is_some() && !self.ready() {
                        button(app, "Add this key", 'a');
                    }
                    button(app, "Add recipient", 'p');
                }
            }
            Mode::Recipient(draft) => {
                let shown = if draft.is_empty() {
                    "Enter or paste a public age recipient.".into()
                } else if secrets::parse_public_recipient(draft).is_ok() {
                    super::views::safe(draft)
                } else {
                    "Checking public recipient…".into()
                };
                ui::report(
                    frame,
                    body,
                    "Public age recipient",
                    ui::review_text(&format!(
                        "{shown}\n\nStarts with age1. Press Enter to review."
                    )),
                    0,
                    false,
                );
                app.presented(
                    "Review",
                    "Enter",
                    Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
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
    note: &'static str,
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

fn button(app: &App, label: &'static str, code: char) {
    let key = match code {
        'k' => "k",
        'a' => "a",
        's' => "s",
        'p' => "p",
        'e' => "e",
        'd' => "d",
        _ => unreachable!(),
    };
    app.presented(
        label,
        key,
        Target::Key(KeyEvent::new(KeyCode::Char(code), KeyModifiers::NONE)),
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

    pub fn entering_age_recipient(&self) -> bool {
        self.preview.is_none()
            && self.error.is_none()
            && !self.busy
            && !self.show_result
            && self.help.is_none()
            && matches!(&self.shell.overlay, Some(Overlay::Secrets(page)) if page.entering_recipient())
    }

    pub fn paste_age_recipient(&mut self, text: &str) {
        if self.entering_age_recipient()
            && let Some(page) = self.secrets_page()
            && let Mode::Recipient(draft) = &mut page.mode
        {
            let text = text.trim();
            if let Ok(public) = secrets::parse_public_recipient(text) {
                *draft = public;
            }
        }
    }

    pub fn secrets_key(&mut self, key: KeyEvent) -> Option<Task> {
        let dry_run = self.dry_run;
        let page = self.secrets_page()?;
        if let Mode::Recipient(draft) = &mut page.mode {
            match key.code {
                KeyCode::Esc => page.mode = Mode::Keys(0),
                KeyCode::Backspace => {
                    draft.pop();
                }
                KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => draft.clear(),
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                        && (c.is_ascii_lowercase() || c.is_ascii_digit()) =>
                {
                    if draft.len() < 63 {
                        draft.push(c);
                    }
                }
                KeyCode::Enter if !dry_run => match secrets::parse_public_recipient(draft) {
                    Ok(recipient) => {
                        let root = page.root.clone();
                        page.mode = Mode::Keys(0);
                        return Some(Task::ReviewSecretSetup(root, Setup::Add(recipient)));
                    }
                    Err(error) => self.status = error.to_string().into(),
                },
                _ => (),
            }
            return None;
        }
        match key.code {
            KeyCode::Esc => match page.mode {
                Mode::Entries => self.shell.back(),
                Mode::Keys(_) => page.mode = Mode::Entries,
                Mode::Recipient(_) => unreachable!(),
            },
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Tab
            | KeyCode::BackTab => {
                let (selected, len) = match &mut page.mode {
                    Mode::Entries => (&mut page.selected, page.entries.len()),
                    Mode::Keys(selected) => (selected, page.recipients.len() + 1),
                    Mode::Recipient(_) => unreachable!(),
                };
                *selected = match key.code {
                    KeyCode::Up | KeyCode::PageUp | KeyCode::BackTab => selected.saturating_sub(1),
                    KeyCode::Home => 0,
                    KeyCode::End => len.saturating_sub(1),
                    _ => (*selected + 1).min(len.saturating_sub(1)),
                };
            }
            KeyCode::Char('s') => page.mode = Mode::Keys(0),
            KeyCode::Char('k') if !dry_run && page.local.is_none() => {
                return Some(Task::ReviewSecretSetup(page.root.clone(), Setup::Key));
            }
            KeyCode::Char('a') if !dry_run && page.local.is_some() && !page.ready() => {
                return Some(Task::ReviewSecretSetup(
                    page.root.clone(),
                    Setup::AddThisKey,
                ));
            }
            KeyCode::Char('p') if !dry_run && matches!(page.mode, Mode::Keys(_)) => {
                page.mode = Mode::Recipient(String::new())
            }
            KeyCode::Char('d' | 'e') | KeyCode::Enter
                if matches!(page.mode, Mode::Entries) && page.ready() =>
            {
                let entry = page.entries.get(page.selected)?;
                let (root, id) = (page.root.clone(), entry.id.clone());
                if key.code == KeyCode::Char('e') {
                    self.open_secret_editor = Some((root, id));
                } else {
                    return Some(Task::Secrets(Request::Deploy(root, id)));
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
