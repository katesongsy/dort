//! Native script management, source drafts, history and reviewed actions.
use super::{
    actions::{Output, Pending, Task},
    app::App,
    components as ui,
    input::Target,
    line_edit::LineEdit,
    shell::Overlay,
    template_buffer::TemplateBuffer,
};
use crate::services::{presentation, scripts as service};
use dort_core::{
    Error, Result,
    context::HostContext,
    history::Action,
    local::LocalConfig,
    manifest_edit,
    scripts::{self, Declaration, Interpreter, Policy, Status},
    template_files,
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Rect},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

fn invalid(s: impl Into<String>) -> Error {
    Error::Invalid(s.into())
}
pub enum Request {
    Open,
    Reload(PathBuf, Vec<String>),
    Declaration(PathBuf, Vec<String>, Box<manifest_edit::ScriptChange>),
    Source(PathBuf, PathBuf, bool),
    WriteSource(PathBuf, Vec<String>, Box<template_files::Change>, String),
    Run(PathBuf, Vec<String>, String),
    Recover(PathBuf, Vec<String>, String, bool, bool),
}
pub enum Review {
    Declaration(PathBuf, Vec<String>, Box<manifest_edit::Preview>),
    Source(PathBuf, Vec<String>, Box<template_files::Preview>),
    Check(Box<service::CheckReview>),
    Run(Box<service::RunReview>),
    Recovery(PathBuf, Vec<String>, Box<scripts::RecoveryPreview>),
}
pub enum Approval {
    Declaration(PathBuf, Vec<String>, Box<manifest_edit::Approval>),
    Source(PathBuf, Vec<String>, Box<template_files::Approval>),
    Check(Box<service::CheckApproval>),
    Run(Box<service::RunApproval>),
    Recovery(PathBuf, Vec<String>, Box<scripts::RecoveryApproval>),
}
impl Review {
    pub fn human(&self) -> String {
        match self {
            Self::Declaration(_, _, p) => presentation::safe(&p.human()),
            Self::Source(_, _, p) => {
                let r = p.review();
                format!(
                    "{} script source {:?}\nFolder to create: {:?}\nPermissions: {:04o}\n\nPrevious source:\n{}\n\nProposed source:\n{}\n\nSave reviewed source only. Track it in Git before execution. Editing never runs it.",
                    r.action.label(),
                    r.path,
                    r.folder,
                    r.permissions,
                    presentation::safe(r.before.unwrap_or("(new file)")),
                    presentation::safe(r.after.unwrap_or(""))
                )
            }
            Self::Check(p) => p.human(),
            Self::Run(p) => p.human(),
            Self::Recovery(_, _, p) => presentation::safe(&service::recovery_text(p.review())),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Declaration(..) => "Save script declaration",
            Self::Source(..) => "Save script source",
            Self::Check(_) => "Check required tools",
            Self::Run(_) => "Run reviewed script",
            Self::Recovery(..) => "Approve script recovery",
        }
    }
    pub fn approve(self) -> Approval {
        match self {
            Self::Declaration(root, profiles, p) => {
                Approval::Declaration(root, profiles, Box::new(p.approve()))
            }
            Self::Source(root, profiles, p) => {
                Approval::Source(root, profiles, Box::new(p.approve()))
            }
            Self::Check(p) => Approval::Check(Box::new(p.approve())),
            Self::Run(p) => Approval::Run(Box::new(p.approve())),
            Self::Recovery(root, profiles, p) => {
                Approval::Recovery(root, profiles, Box::new(p.approve()))
            }
        }
    }
}
impl Approval {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Declaration(..) => "Save script declaration",
            Self::Source(..) => "Save script source",
            Self::Check(_) => "Check required tools",
            Self::Run(_) => "Run reviewed script",
            Self::Recovery(..) => "Recover script",
        }
    }
    pub fn check_only(&self) -> bool {
        matches!(self, Self::Check(_))
    }
    pub fn cancellation(&self) -> Option<Arc<AtomicBool>> {
        match self {
            Self::Run(p) => Some(p.cancellation()),
            _ => None,
        }
    }
    pub fn journal_action(&self) -> Option<(Action, PathBuf)> {
        match self {
            Self::Declaration(root, ..) => Some((Action::ScriptDeclaration, root.clone())),
            Self::Source(root, ..) => Some((Action::ScriptSource, root.clone())),
            Self::Check(_) => None,
            Self::Run(p) => Some((Action::ScriptRun, p.root().to_owned())),
            Self::Recovery(root, ..) => Some((Action::ScriptRecovery, root.clone())),
        }
    }
    pub fn execute(self, host: &HostContext) -> Result<Output> {
        match self {
            Self::Declaration(root, profiles, p) => {
                p.execute(host)?;
                finished(
                    host,
                    &root,
                    &profiles,
                    "Script declaration saved. No script was executed.".into(),
                    false,
                )
            }
            Self::Source(root, profiles, p) => {
                let outcome = p.execute(host)?;
                let failed = matches!(outcome, template_files::Outcome::NeedsAttention { .. });
                let message = if failed {
                    format!("Source change needs attention. Retained copies: {outcome:?}")
                } else {
                    "Script source saved. Track it in Git before executing. No script was run."
                        .into()
                };
                finished(host, &root, &profiles, message, failed)
            }
            Self::Check(p) => Ok(Output::Preview(Pending::Scripts(Box::new(Review::Run(
                Box::new(p.execute(host)?),
            ))))),
            Self::Run(p) => {
                let root = p.root().to_owned();
                let profiles = p.profiles().to_vec();
                let result = p.execute(host, || false)?;
                let failed = result.attempt.status != Status::Succeeded;
                finished(
                    host,
                    &root,
                    &profiles,
                    service::result_text(&result),
                    failed,
                )
            }
            Self::Recovery(root, profiles, p) => {
                let result = p.execute(host)?;
                let failed = result.cleanup_error.is_some();
                finished(
                    host,
                    &root,
                    &profiles,
                    service::recovery_result(&result),
                    failed,
                )
            }
        }
    }
}
fn finished(
    host: &HostContext,
    root: &Path,
    profiles: &[String],
    text: String,
    failed: bool,
) -> Result<Output> {
    Ok(Output::ScriptFinished(
        Box::new(Page::load(host, root, profiles)?),
        presentation::safe(&text),
        failed,
    ))
}
pub fn dispatch(
    host: &HostContext,
    repository: Option<&Path>,
    requested: &[String],
    request: Request,
) -> Result<Output> {
    let preview = match request {
        Request::Open => {
            let root = LocalConfig::load(host)?.select_repository(repository)?;
            return Ok(Output::Scripts(Box::new(Page::load(
                host, &root, requested,
            )?)));
        }
        Request::Reload(root, profiles) => {
            return Ok(Output::Scripts(Box::new(Page::load(
                host, &root, &profiles,
            )?)));
        }
        Request::Declaration(root, profiles, change) => {
            let p = manifest_edit::Preview::prepare(
                host,
                &root,
                &manifest_edit::Change::Script(change),
            )?;
            Review::Declaration(root, profiles, Box::new(p))
        }
        Request::Source(root, path, edit) => {
            return Ok(Output::ScriptSource(
                Box::new(template_files::show_script(host, &root, &path)?),
                edit,
            ));
        }
        Request::WriteSource(root, profiles, change, text) => {
            let p = template_files::Preview::prepare_script(host, &root, *change, text)?;
            Review::Source(root, profiles, Box::new(p))
        }
        Request::Run(root, profiles, id) => match service::prepare(host, &root, &profiles, &id)? {
            service::Preparation::Check(p) => Review::Check(p),
            service::Preparation::Run(p) => Review::Run(p),
        },
        Request::Recover(root, profiles, id, reconcile, cleanup) => {
            let p = scripts::RecoveryPreview::prepare(host, &root, &id, reconcile, cleanup)?;
            Review::Recovery(root, profiles, Box::new(p))
        }
    };
    Ok(Output::Preview(Pending::Scripts(Box::new(preview))))
}

pub struct Page {
    root: PathBuf,
    profiles: Vec<String>,
    rows: Vec<scripts::Listing>,
    attempts: Vec<scripts::Attempt>,
    mode: Mode,
    selected: usize,
    history_selected: usize,
    feedback: Option<String>,
    discard: bool,
}
enum Mode {
    Declared,
    History,
    Attempt(u16),
    Declaration(Box<Draft>),
    SourceName(LineEdit),
    SourceView(Box<template_files::Source>, u16),
    SourceEditor(Box<SourceDraft>),
}
struct SourceDraft {
    change: template_files::Change,
    buffer: TemplateBuffer,
}
const LABELS: [&str; 12] = [
    "Script ID",
    "Source path under scripts/",
    "Description",
    "Shell (sh/bash)",
    "Policy (manual/on-change)",
    "Profiles (space-separated)",
    "Required tools (space-separated)",
    "Required files (space-separated)",
    "Arguments (JSON strings)",
    "Input paths (JSON strings)",
    "After (space-separated)",
    "Timeout seconds",
];
struct Draft {
    before: Option<Declaration>,
    fields: [LineEdit; 12],
    focus: usize,
}
impl Draft {
    fn new(before: Option<Declaration>) -> Self {
        let values = if let Some(d) = &before {
            [
                d.id.clone(),
                d.source.to_string_lossy().into_owned(),
                d.description.clone().unwrap_or_default(),
                match d.interpreter {
                    Interpreter::Sh => "sh",
                    Interpreter::Bash => "bash",
                }
                .into(),
                match d.policy {
                    Policy::Manual => "manual",
                    Policy::OnChange => "on-change",
                }
                .into(),
                d.profiles.join(" "),
                d.requires.join(" "),
                d.requires_files.join(" "),
                serde_json::to_string(&d.args).unwrap_or("[]".into()),
                serde_json::to_string(&d.inputs).unwrap_or("[]".into()),
                d.after.join(" "),
                d.timeout_seconds.to_string(),
            ]
        } else {
            [
                "".into(),
                "scripts/".into(),
                "".into(),
                "sh".into(),
                "manual".into(),
                "base".into(),
                "".into(),
                "".into(),
                "[]".into(),
                "[]".into(),
                "".into(),
                "300".into(),
            ]
        };
        Self {
            before,
            fields: values.map(LineEdit::from),
            focus: 0,
        }
    }
    fn parse(&self) -> Result<Declaration> {
        let f = |i: usize| self.fields[i].as_str();
        let split = |i| f(i).split_whitespace().map(str::to_owned).collect();
        let id = f(0).trim().to_owned();
        if self.before.as_ref().is_some_and(|d| d.id != id) {
            return Err(invalid(
                "Keep the existing script ID. Remove and add to rename.",
            ));
        }
        let description = f(2).trim();
        Ok(Declaration {
            id,
            source: f(1).into(),
            description: (!description.is_empty()).then(|| description.to_owned()),
            interpreter: match f(3) {
                "sh" => Interpreter::Sh,
                "bash" => Interpreter::Bash,
                _ => return Err(invalid("Choose sh or bash.")),
            },
            policy: match f(4) {
                "manual" => Policy::Manual,
                "on-change" => Policy::OnChange,
                _ => return Err(invalid("Choose manual or on-change.")),
            },
            profiles: split(5),
            requires: split(6),
            requires_files: split(7),
            args: serde_json::from_str(f(8))
                .map_err(|_| invalid("Arguments need a JSON array of strings."))?,
            inputs: serde_json::from_str(f(9))
                .map_err(|_| invalid("Inputs need a JSON array of paths."))?,
            after: split(10),
            timeout_seconds: f(11)
                .parse()
                .map_err(|_| invalid("Enter timeout seconds."))?,
        })
    }
}
impl Page {
    pub fn load(host: &HostContext, root: &Path, profiles: &[String]) -> Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            profiles: profiles.to_vec(),
            rows: scripts::list(host, root, profiles)?,
            attempts: scripts::history(host, root)?,
            mode: Mode::Declared,
            selected: 0,
            history_selected: 0,
            feedback: None,
            discard: false,
        })
    }
    pub fn restore(&mut self, old: &Page) {
        if self.root == old.root {
            if let Some(id) = old.rows.get(old.selected).map(|r| &r.declaration.id) {
                self.selected = self
                    .rows
                    .iter()
                    .position(|r| &r.declaration.id == id)
                    .unwrap_or(0);
            }
            if matches!(old.mode, Mode::History | Mode::Attempt(_)) {
                self.mode = Mode::History;
                self.history_selected = old
                    .history_selected
                    .min(self.attempts.len().saturating_sub(1));
            }
        }
    }
    pub fn editing(&self) -> bool {
        matches!(
            self.mode,
            Mode::Declaration(_) | Mode::SourceName(_) | Mode::SourceEditor(_)
        )
    }
    pub fn source(&mut self, source: template_files::Source, edit: bool) {
        self.mode = if edit {
            let buffer = TemplateBuffer::script(source.text().to_owned());
            Mode::SourceEditor(Box::new(SourceDraft {
                change: template_files::Change::Edit(source),
                buffer,
            }))
        } else {
            Mode::SourceView(Box::new(source), 0)
        };
        self.feedback = None;
    }
    fn current(&self) -> Option<&Declaration> {
        self.rows.get(self.selected).map(|r| &r.declaration)
    }
    fn history(&self) -> Option<&scripts::Attempt> {
        self.attempts.get(self.history_selected)
    }
    pub fn row(&mut self, index: usize) {
        match self.mode {
            Mode::Declared => self.selected = index.min(self.rows.len().saturating_sub(1)),
            Mode::History => {
                self.history_selected = index.min(self.attempts.len().saturating_sub(1))
            }
            _ => (),
        }
    }
    pub fn focus(&mut self, index: usize) {
        if let Mode::Declaration(d) = &mut self.mode {
            d.focus = index.min(11);
        }
    }
    pub fn paste(&mut self, text: &str) {
        let result = match &mut self.mode {
            Mode::SourceEditor(d) => d.buffer.paste(text),
            Mode::SourceName(field) => paste_field(field, text),
            Mode::Declaration(d) => paste_field(&mut d.fields[d.focus], text),
            _ => Ok(()),
        };
        if let Err(e) = result {
            self.feedback = Some(e.to_string());
        }
    }
    fn task(&self, req: Request) -> Option<Task> {
        Some(Task::Scripts(Box::new(req)))
    }
    pub fn key(&mut self, key: KeyEvent, page_rows: u16) -> Option<Task> {
        let root = self.root.clone();
        let profiles = self.profiles.clone();
        if self.discard {
            match key.code {
                ui::approval::Approval::CODE => {
                    self.mode = Mode::Declared;
                    self.discard = false;
                    self.feedback = None;
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    self.discard = false;
                    self.feedback = None;
                }
                _ => (),
            }
            return None;
        }
        if self.editing() && key.code == KeyCode::Esc {
            self.discard = true;
            self.feedback = Some("Discard this draft? y / n".into());
            return None;
        }
        let mut error = None;
        match &mut self.mode {
            Mode::Declaration(d) => match key.code {
                KeyCode::Tab | KeyCode::Down => d.focus = (d.focus + 1) % 12,
                KeyCode::BackTab | KeyCode::Up => d.focus = (d.focus + 11) % 12,
                KeyCode::Enter => match d.parse() {
                    Ok(after) => {
                        return Some(Task::Scripts(Box::new(Request::Declaration(
                            root,
                            profiles,
                            Box::new(manifest_edit::ScriptChange {
                                before: d.before.clone(),
                                after: Some(after),
                            }),
                        ))));
                    }
                    Err(e) => error = Some(e.to_string()),
                },
                _ => {
                    d.fields[d.focus].key_limited(key, 4096);
                }
            },
            Mode::SourceName(path) => {
                if key.code == KeyCode::Enter {
                    self.mode = Mode::SourceEditor(Box::new(SourceDraft {
                        change: template_files::Change::Create(path.as_str().into()),
                        buffer: TemplateBuffer::script("#!/bin/sh\nset -eu\n".into()),
                    }));
                } else {
                    path.key_limited(key, 4096);
                }
            }
            Mode::SourceEditor(d) => {
                if key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    let change = match &d.change {
                        template_files::Change::Create(p) => {
                            template_files::Change::Create(p.clone())
                        }
                        template_files::Change::Edit(s) => template_files::Change::Edit(s.clone()),
                        _ => return None,
                    };
                    return Some(Task::Scripts(Box::new(Request::WriteSource(
                        root,
                        profiles,
                        Box::new(change),
                        d.buffer.text().to_owned(),
                    ))));
                }
                if key.code == KeyCode::Tab {
                    if let Err(e) = d.buffer.paste("\t") {
                        error = Some(e.to_string());
                    }
                } else if let Err(e) = d.buffer.key(key) {
                    error = Some(e.to_string());
                }
            }
            Mode::SourceView(source, scroll) => {
                if key.code == KeyCode::Esc {
                    self.mode = Mode::Declared;
                } else if key.code == KeyCode::Char('w') {
                    let buffer = TemplateBuffer::script(source.text().to_owned());
                    self.mode = Mode::SourceEditor(Box::new(SourceDraft {
                        change: template_files::Change::Edit((**source).clone()),
                        buffer,
                    }));
                } else {
                    ui::reader::ScrollKeys::new(1, page_rows)
                        .with_end()
                        .apply(scroll, key.code);
                }
            }
            Mode::Attempt(scroll) => {
                if key.code == KeyCode::Esc {
                    self.mode = Mode::History;
                } else {
                    ui::reader::ScrollKeys::new(1, page_rows)
                        .with_end()
                        .apply(scroll, key.code);
                }
            }
            Mode::Declared | Mode::History => {
                let hist = matches!(self.mode, Mode::History);
                match key.code {
                    KeyCode::Char('1') => self.mode = Mode::Declared,
                    KeyCode::Char('2') => self.mode = Mode::History,
                    KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End => {
                        let current = if hist {
                            self.history_selected
                        } else {
                            self.selected
                        };
                        let index = match key.code {
                            KeyCode::Up => current.saturating_sub(1),
                            KeyCode::Down => current + 1,
                            KeyCode::PageUp => current.saturating_sub(usize::from(page_rows)),
                            KeyCode::PageDown => current + usize::from(page_rows),
                            KeyCode::Home => 0,
                            _ => usize::MAX,
                        };
                        self.row(index);
                    }
                    KeyCode::F(5) => return self.task(Request::Reload(root, profiles)),
                    KeyCode::Enter if hist => {
                        self.history()?;
                        self.mode = Mode::Attempt(0);
                    }
                    KeyCode::Enter => {
                        return self.task(Request::Run(root, profiles, self.current()?.id.clone()));
                    }
                    KeyCode::Char('n') if !hist => {
                        self.mode = Mode::Declaration(Box::new(Draft::new(None)))
                    }
                    KeyCode::Char('e') if !hist => {
                        self.mode =
                            Mode::Declaration(Box::new(Draft::new(Some(self.current()?.clone()))))
                    }
                    KeyCode::Char('d') if !hist => {
                        return self.task(Request::Declaration(
                            root,
                            profiles,
                            Box::new(manifest_edit::ScriptChange {
                                before: Some(self.current()?.clone()),
                                after: None,
                            }),
                        ));
                    }
                    KeyCode::Char('c') if !hist => {
                        self.mode = Mode::SourceName("scripts/new.sh".into())
                    }
                    KeyCode::Char('v' | 'w') if !hist => {
                        return self.task(Request::Source(
                            root,
                            self.current()?.source.clone(),
                            key.code == KeyCode::Char('w'),
                        ));
                    }
                    KeyCode::Char('u') if hist => {
                        let a = self.history()?;
                        return self.task(Request::Recover(
                            root,
                            profiles,
                            a.id.clone(),
                            true,
                            false,
                        ));
                    }
                    KeyCode::Char('x') if hist => {
                        let a = self.history()?;
                        return self.task(Request::Recover(
                            root,
                            profiles,
                            a.id.clone(),
                            false,
                            true,
                        ));
                    }
                    _ => (),
                }
            }
        }
        self.feedback = error;
        None
    }
    pub fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        let feedback = self.feedback.as_ref().map(|s| ui::Feedback {
            text: s,
            tone: ui::design::Tone::Attention,
        });
        match &self.mode {
            Mode::Declared | Mode::History => {
                let hist = matches!(self.mode, Mode::History);
                let rows: Vec<(String, String)> = if hist {
                    self.attempts
                        .iter()
                        .map(|a| {
                            (
                                format!(
                                    "{} / {}",
                                    a.script,
                                    a.id.chars().take(12).collect::<String>()
                                ),
                                format!(
                                    "{:?}{}{}",
                                    a.status,
                                    if a.reconciled_at.is_some() {
                                        " · reconciled"
                                    } else {
                                        ""
                                    },
                                    if a.snapshot.is_some() && !a.snapshot_cleaned {
                                        " · cleanup pending"
                                    } else {
                                        ""
                                    }
                                ),
                            )
                        })
                        .collect()
                } else {
                    self.rows
                        .iter()
                        .map(|r| {
                            (
                                r.declaration.id.clone(),
                                format!(
                                    "{} · {}",
                                    if !r.active {
                                        "Inactive"
                                    } else if r.declaration.policy == Policy::OnChange {
                                        "On-change"
                                    } else {
                                        "Manual"
                                    },
                                    self.attempts
                                        .iter()
                                        .find(|a| a.script == r.declaration.id)
                                        .map_or("Not run".into(), |a| format!("{:?}", a.status))
                                ),
                            )
                        })
                        .collect()
                };
                let borrowed = rows
                    .iter()
                    .map(|(a, b)| (a.as_str(), b.as_str()))
                    .collect::<Vec<_>>();
                ui::choice::draw(
                    frame,
                    area,
                    &app.hits,
                    ui::choice::View {
                        rows: &borrowed,
                        column: if hist {
                            "ATTEMPT STATUS"
                        } else {
                            "POLICY / LAST ATTEMPT"
                        },
                        described: false,
                        selected: if hist {
                            self.history_selected
                        } else {
                            self.selected
                        },
                        details: false,
                        scroll: 0,
                        note: Some(if hist {
                            "Select an attempt to inspect its outcome or review recovery."
                        } else {
                            "Scripts run only after review. Environment shows current on-change readiness."
                        }),
                        feedback: None,
                    },
                );
                button(app, "Declared", "1", KeyCode::Char('1'));
                button(app, "History", "2", KeyCode::Char('2'));
                button(app, "Refresh", "F5", KeyCode::F(5));
                if hist {
                    if let Some(a) = self.history() {
                        button(app, "Attempt details", "Enter", KeyCode::Enter);
                        if a.status != Status::Succeeded && a.reconciled_at.is_none() {
                            button(app, "Reconcile effects", "u", KeyCode::Char('u'));
                        }
                        if a.snapshot.is_some()
                            && !a.snapshot_cleaned
                            && (a.status == Status::Succeeded || a.reconciled_at.is_some())
                        {
                            button(app, "Review cleanup", "x", KeyCode::Char('x'));
                        }
                    }
                } else {
                    button(app, "Add declaration", "n", KeyCode::Char('n'));
                    button(app, "Create source", "c", KeyCode::Char('c'));
                    if self.current().is_some() {
                        button(app, "Review run", "Enter", KeyCode::Enter);
                        button(app, "Edit declaration", "e", KeyCode::Char('e'));
                        button(app, "Remove declaration", "d", KeyCode::Char('d'));
                        button(app, "View source", "v", KeyCode::Char('v'));
                        button(app, "Edit source", "w", KeyCode::Char('w'));
                    }
                }
                button(app, "Back", "Esc", KeyCode::Esc);
            }
            Mode::Declaration(d) => {
                let fields = LABELS
                    .iter()
                    .zip(d.fields.iter())
                    .map(|(label, field)| (*label, field.as_str()))
                    .collect::<Vec<_>>();
                ui::field_page(
                    frame,
                    area,
                    &fields,
                    d.focus,
                    &app.hits,
                    |index| Target::FormControl(index, false),
                    ui::FormActions {
                        cursor: Some(d.fields[d.focus].cursor()),
                        choices: &[],
                        toggles: &[],
                        buttons: &[ui::ActionButton {
                            label: "Review declaration",
                            key: "Enter",
                            target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                        }],
                        feedback,
                    },
                );
            }
            Mode::SourceName(path) => {
                ui::field_page(
                    frame,
                    area,
                    &[("New source under scripts/", path.as_str())],
                    0,
                    &app.hits,
                    |index| Target::FormControl(index, false),
                    ui::FormActions {
                        cursor: Some(path.cursor()),
                        choices: &[],
                        toggles: &[],
                        buttons: &[ui::ActionButton {
                            label: "Edit source",
                            key: "Enter",
                            target: Target::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                        }],
                        feedback,
                    },
                );
            }
            Mode::SourceEditor(d) => {
                let [title, body, info] = Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(1),
                ])
                .areas(area);
                ui::prose(
                    frame,
                    title,
                    "Edit script source · Ctrl-S reviews changes",
                    ui::heading(),
                );
                d.buffer.draw(frame, body, true);
                ui::prose(
                    frame,
                    info,
                    self.feedback
                        .as_deref()
                        .unwrap_or("Esc discards after confirmation; saving never executes."),
                    ui::muted(),
                );
                app.presented(
                    "Review source",
                    "Ctrl-S",
                    Target::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
                );
            }
            Mode::SourceView(source, scroll) => {
                ui::report(
                    frame,
                    area,
                    "Script source",
                    ui::review_text(&presentation::safe(source.text())),
                    *scroll,
                    false,
                );
                button(app, "Edit source", "w", KeyCode::Char('w'));
                button(app, "Back", "Esc", KeyCode::Esc);
            }
            Mode::Attempt(scroll) => {
                if let Some(a) = self.history() {
                    ui::report(
                        frame,
                        area,
                        "Script attempt",
                        ui::review_text(&serde_json::to_string_pretty(a).unwrap_or_default()),
                        *scroll,
                        false,
                    );
                }
                button(app, "Back", "Esc", KeyCode::Esc);
            }
        }
    }
}
fn paste_field(field: &mut LineEdit, text: &str) -> Result<()> {
    if text.chars().any(char::is_control) || field.len() + text.len() > 4096 {
        return Err(invalid("Use a single line of up to 4096 bytes."));
    }
    field.insert(text);
    Ok(())
}
fn button(app: &App, label: &'static str, key: &'static str, code: KeyCode) {
    app.presented(
        label,
        key,
        Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
    );
}
impl App {
    pub(super) fn scripts_page(&mut self) -> Option<&mut Page> {
        match self.shell.overlay.as_mut()? {
            Overlay::Scripts(page) => Some(page),
            _ => None,
        }
    }
    pub(super) fn entering_script_input(&self) -> bool {
        self.preview.is_none()
            && self.error.is_none()
            && !self.is_busy()
            && !self.result.visible
            && self.help.is_none()
            && self.more.is_none()
            && self.choice.is_none()
            && matches!(&self.shell.overlay,Some(Overlay::Scripts(page)) if page.editing())
    }
    pub(super) fn scripts_key(&mut self, key: KeyEvent) -> Option<Task> {
        if key.code == KeyCode::Esc
            && matches!(&self.shell.overlay,Some(Overlay::Scripts(page)) if matches!(page.mode,Mode::Declared|Mode::History))
        {
            self.shell.overlay = None;
            return None;
        }
        let rows = self.hits.page_rows();
        self.scripts_page()?.key(key, rows)
    }
}
