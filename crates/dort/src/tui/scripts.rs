//! Native script management, source drafts, history and reviewed actions.
use super::{
    actions::{Output, Pending, Task},
    app::App,
    components as ui,
    input::{Target, Wheel},
    line_edit::LineEdit,
    navigation::ListViewport,
    shell::Overlay,
    template_buffer::TemplateBuffer,
    workspace::{Region, Scope, Workspace},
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
    widgets::Row as TableRow,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

fn invalid(s: impl Into<String>) -> Error {
    Error::Invalid(s.into())
}
pub enum Request {
    Open(Kind),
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
        Request::Open(kind) => {
            let root = LocalConfig::load(host)?.select_repository(repository)?;
            let mut page = Page::load(host, &root, requested)?;
            page.switch(kind);
            return Ok(Output::Scripts(Box::new(page)));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Declared,
    Sources,
    History,
}
impl Kind {
    pub fn location(self) -> &'static str {
        match self {
            Self::Declared => "Scripts / Declared",
            Self::Sources => "Scripts / Sources",
            Self::History => "Scripts / History",
        }
    }
}
pub struct Page {
    root: PathBuf,
    profiles: Vec<String>,
    rows: Vec<scripts::Listing>,
    attempts: Vec<scripts::Attempt>,
    sources: Vec<template_files::Row>,
    sources_error: Option<String>,
    kind: Kind,
    source_selected: usize,
    viewport: ListViewport,
    region: Region,
    details_scroll: u16,
    mode: Mode,
    selected: usize,
    history_selected: usize,
    feedback: Option<String>,
}
enum Mode {
    List,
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
        let (sources, sources_error) = match template_files::list_scripts(host, root) {
            Ok(rows) => (rows, None),
            Err(error) => (vec![], Some(error.to_string())),
        };
        Ok(Self {
            root: root.to_owned(),
            profiles: profiles.to_vec(),
            rows: scripts::list(host, root, profiles)?,
            attempts: scripts::history(host, root)?,
            sources,
            sources_error,
            kind: Kind::Declared,
            mode: Mode::List,
            selected: 0,
            history_selected: 0,
            source_selected: 0,
            viewport: ListViewport::default(),
            region: Region::Queue,
            details_scroll: 0,
            feedback: None,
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
            self.switch(old.kind);
            if let Some(id) = old.history().map(|a| &a.id) {
                self.history_selected = self.attempts.iter().position(|a| &a.id == id).unwrap_or(0);
            }
            let source = match &old.mode {
                Mode::SourceEditor(d) => match &d.change {
                    template_files::Change::Create(path) => Some(path),
                    template_files::Change::Edit(source)
                    | template_files::Change::Delete(source) => Some(&source.row().path),
                },
                _ => old.source_row().map(|row| &row.path),
            };
            if let Some(path) = source {
                self.source_selected = self
                    .sources
                    .iter()
                    .position(|r| &r.path == path)
                    .unwrap_or(0);
            }
        }
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn location(&self) -> &'static str {
        match self.mode {
            Mode::Declaration(_) => "Scripts / Declared / Edit declaration",
            Mode::SourceName(_) => "Scripts / Sources / New source",
            Mode::SourceEditor(_) => "Scripts / Sources / Edit source",
            Mode::SourceView(..) => "Scripts / Sources / View source",
            Mode::List => self.kind.location(),
        }
    }
    pub fn is_destination(&self) -> bool {
        matches!(self.mode, Mode::List)
    }
    pub fn region(&self) -> Region {
        self.region
    }
    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }
    pub fn switch(&mut self, kind: Kind) {
        self.kind = kind;
        self.back();
    }
    pub fn back(&mut self) {
        self.mode = Mode::List;
        self.region = Region::Queue;
        self.details_scroll = 0;
        self.feedback = None;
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
    fn source_row(&self) -> Option<&template_files::Row> {
        self.sources.get(self.source_selected)
    }
    fn selection(&self) -> usize {
        match self.kind {
            Kind::Declared => self.selected,
            Kind::Sources => self.source_selected,
            Kind::History => self.history_selected,
        }
    }
    pub fn row(&mut self, index: usize) {
        if !self.is_destination() {
            return;
        }
        match self.kind {
            Kind::Declared => self.selected = index.min(self.rows.len().saturating_sub(1)),
            Kind::Sources => self.source_selected = index.min(self.sources.len().saturating_sub(1)),
            Kind::History => {
                self.history_selected = index.min(self.attempts.len().saturating_sub(1))
            }
        }
        self.details_scroll = 0;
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
                    self.back();
                } else if key.code == KeyCode::Char('e') {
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
            Mode::List => {
                let hist = self.kind == Kind::History;
                let declared = self.kind == Kind::Declared;
                let sources = self.kind == Kind::Sources;
                if key.code == KeyCode::Esc {
                    self.region = Region::Queue;
                    self.details_scroll = 0;
                    return None;
                }
                if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
                    self.region = self.region.other();
                    return None;
                }
                if self.region == Region::Details
                    && ui::reader::ScrollKeys::new(1, page_rows)
                        .with_end()
                        .apply(&mut self.details_scroll, key.code)
                {
                    return None;
                }
                match key.code {
                    KeyCode::Up
                    | KeyCode::Char('k')
                    | KeyCode::Down
                    | KeyCode::Char('j')
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End => {
                        let current = self.selection();
                        let index = match key.code {
                            KeyCode::Up | KeyCode::Char('k') => current.saturating_sub(1),
                            KeyCode::Down | KeyCode::Char('j') => current.saturating_add(1),
                            KeyCode::PageUp => current.saturating_sub(self.viewport.page()),
                            KeyCode::PageDown => current.saturating_add(self.viewport.page()),
                            KeyCode::Home => 0,
                            _ => usize::MAX,
                        };
                        self.row(index);
                    }
                    KeyCode::F(5) => return self.task(Request::Reload(root, profiles)),
                    KeyCode::Enter if sources => {
                        return self.task(Request::Source(
                            root,
                            self.source_row()?.path.clone(),
                            false,
                        ));
                    }
                    KeyCode::Enter => {
                        self.region = Region::Details;
                    }
                    KeyCode::Char('R') if declared => {
                        return self.task(Request::Run(root, profiles, self.current()?.id.clone()));
                    }
                    KeyCode::Char('a') if declared => {
                        self.mode = Mode::Declaration(Box::new(Draft::new(None)));
                    }
                    KeyCode::Char('e') if declared => {
                        self.mode =
                            Mode::Declaration(Box::new(Draft::new(Some(self.current()?.clone()))));
                    }
                    KeyCode::Char('d') if declared => {
                        return self.task(Request::Declaration(
                            root,
                            profiles,
                            Box::new(manifest_edit::ScriptChange {
                                before: Some(self.current()?.clone()),
                                after: None,
                            }),
                        ));
                    }
                    KeyCode::Char('n') if sources => {
                        self.mode = Mode::SourceName("scripts/new.sh".into());
                    }
                    KeyCode::Char('e') if sources => {
                        return self.task(Request::Source(
                            root,
                            self.source_row()?.path.clone(),
                            true,
                        ));
                    }
                    KeyCode::Char('u') if hist => {
                        let a = self.history()?;
                        if a.status != Status::Succeeded && a.reconciled_at.is_none() {
                            return self.task(Request::Recover(
                                root,
                                profiles,
                                a.id.clone(),
                                true,
                                false,
                            ));
                        }
                    }
                    KeyCode::Char('x') if hist => {
                        let a = self.history()?;
                        if a.snapshot.is_some()
                            && !a.snapshot_cleaned
                            && (a.status == Status::Succeeded || a.reconciled_at.is_some())
                        {
                            return self.task(Request::Recover(
                                root,
                                profiles,
                                a.id.clone(),
                                false,
                                true,
                            ));
                        }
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
            Mode::List => self.draw_list(frame, area, app),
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
                ui::reader::Reader::new(&app.hits)
                    .with_wheel(Wheel::Overlay)
                    .report(
                        frame,
                        area,
                        "Script source",
                        ratatui::text::Text::from(presentation::safe(source.text())),
                        *scroll,
                        false,
                    );
                button(app, "Edit source", "e", KeyCode::Char('e'));
                button(app, "Back", "Esc", KeyCode::Esc);
            }
        }
    }
    fn draw_list(&self, frame: &mut Frame, area: Rect, app: &App) {
        use ui::collection::{Collection, Header, RowTargets};
        let (labels, rows, empty): (_, Vec<[String; 2]>, _) = match self.kind {
            Kind::Declared => (
                ["Script", "Policy"],
                self.rows
                    .iter()
                    .map(|r| {
                        [
                            r.declaration.id.clone(),
                            if !r.active {
                                "Inactive"
                            } else if r.declaration.policy == Policy::OnChange {
                                "On-change"
                            } else {
                                "Manual"
                            }
                            .into(),
                        ]
                    })
                    .collect(),
                "No declared scripts. Add a declaration to run a source.",
            ),
            Kind::Sources => (
                ["Source path", "References"],
                self.sources
                    .iter()
                    .map(|r| [r.path.display().to_string(), r.mappings.to_string()])
                    .collect(),
                "No script sources. Create a file under scripts/.",
            ),
            Kind::History => (
                ["Script / attempt", "Status"],
                self.attempts
                    .iter()
                    .map(|a| {
                        [
                            format!(
                                "{} / {}",
                                a.script,
                                a.id.chars().take(8).collect::<String>()
                            ),
                            status_label(a.status).into(),
                        ]
                    })
                    .collect(),
                "No script attempts recorded.",
            ),
        };
        match self.kind {
            Kind::Declared => {
                button(app, "Add declaration", "a", KeyCode::Char('a'));
                if self.current().is_some() {
                    button(app, "Details", "Enter", KeyCode::Enter);
                    button(app, "Review run", "R", KeyCode::Char('R'));
                    button(app, "Edit declaration", "e", KeyCode::Char('e'));
                    button(app, "Remove declaration", "d", KeyCode::Char('d'));
                }
            }
            Kind::Sources => {
                button(app, "New source", "n", KeyCode::Char('n'));
                if self.source_row().is_some() {
                    button(app, "View source", "Enter", KeyCode::Enter);
                    button(app, "Edit source", "e", KeyCode::Char('e'));
                }
            }
            Kind::History => {
                if let Some(a) = self.history() {
                    button(app, "Details", "Enter", KeyCode::Enter);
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
            }
        }
        button(app, "Refresh", "F5", KeyCode::F(5));
        if rows.is_empty() {
            ui::prose(
                frame,
                area,
                if self.kind == Kind::Sources {
                    self.sources_error.as_deref().unwrap_or(empty)
                } else {
                    empty
                },
                ui::muted(),
            );
            return;
        }
        let active = self.region;
        let workspace = Workspace::new(Scope::Scripts, area, active, true);
        workspace.bind(&app.hits);
        if workspace.is_split() {
            button(app, "Switch pane", "Tab", KeyCode::Tab);
        }
        if let Some(pane) = workspace.details {
            let (title, detail) = self.details();
            ui::reader::Reader::new(&app.hits)
                .with_wheel(Wheel::Overlay)
                .report(
                    frame,
                    pane,
                    title,
                    detail,
                    self.details_scroll,
                    active == Region::Details,
                );
        }
        if active == Region::Details {
            button(app, "Back", "Esc", KeyCode::Esc);
        }
        if let Some(queue) = workspace.queue {
            let collection = Collection::new(
                [Constraint::Min(14), Constraint::Length(14)],
                Header::Heading(labels),
            );
            let window =
                collection.window(queue, &self.viewport, rows.len(), Some(self.selection()));
            app.hits.set_page_rows(collection.capacity(queue) as u16);
            collection.draw(
                frame,
                queue,
                window.range.map(|i| {
                    let [name, detail] = &rows[i];
                    (i, TableRow::new([ui::inline(name), ui::inline(detail)]))
                }),
                window.selection,
                RowTargets {
                    hits: &app.hits,
                    wheel: Some(Wheel::Choices),
                    target: Target::ChoiceRow,
                },
            );
        }
    }
    fn details(&self) -> (&'static str, ratatui::text::Text<'static>) {
        use ratatui::text::{Line, Text};
        use ui::{
            design::Tone,
            reader::{field, section},
        };
        let lines = match self.kind {
            Kind::Declared => {
                let Some(d) = self.current() else {
                    return ("Script details", Text::default());
                };
                let mut lines = vec![section(&d.id)];
                if let Some(description) = &d.description {
                    lines.push(Line::raw(ui::inline(description)));
                }
                let last = self.attempts.iter().find(|a| a.script == d.id);
                lines.extend([
                    field("Source", &d.source.display().to_string(), Tone::Neutral),
                    field(
                        "Policy",
                        if d.policy == Policy::OnChange {
                            "On-change"
                        } else {
                            "Manual"
                        },
                        Tone::Neutral,
                    ),
                    field(
                        "Shell",
                        if d.interpreter == Interpreter::Sh {
                            "sh"
                        } else {
                            "bash"
                        },
                        Tone::Neutral,
                    ),
                    field("Profiles", &d.profiles.join(", "), Tone::Neutral),
                    field(
                        "Active",
                        if self.rows[self.selected].active {
                            "Yes"
                        } else {
                            "No"
                        },
                        Tone::Neutral,
                    ),
                    field(
                        "Last attempt",
                        last.map_or("Not run", |a| status_label(a.status)),
                        last.map_or(Tone::Neutral, |a| status_tone(a.status)),
                    ),
                    field("Required tools", &d.requires.join(", "), Tone::Neutral),
                    field(
                        "Required files",
                        &d.requires_files.join(", "),
                        Tone::Neutral,
                    ),
                    field("Arguments", &format!("{:?}", d.args), Tone::Neutral),
                    field("Inputs", &format!("{:?}", d.inputs), Tone::Neutral),
                    field("After", &d.after.join(", "), Tone::Neutral),
                    field(
                        "Timeout",
                        &format!("{} seconds", d.timeout_seconds),
                        Tone::Neutral,
                    ),
                ]);
                ("Script details", lines)
            }
            Kind::Sources => {
                let Some(row) = self.source_row() else {
                    return ("Source details", Text::default());
                };
                let declarations = self
                    .rows
                    .iter()
                    .filter(|r| {
                        r.declaration.source == row.path || r.declaration.inputs.contains(&row.path)
                    })
                    .map(|r| r.declaration.id.as_str())
                    .collect::<Vec<_>>();
                (
                    "Source details",
                    vec![
                        section(&row.path.display().to_string()),
                        field("References", &row.mappings.to_string(), Tone::Neutral),
                        field(
                            "Declared by",
                            &if declarations.is_empty() {
                                "None".to_owned()
                            } else {
                                declarations.join(", ")
                            },
                            Tone::Neutral,
                        ),
                        Line::raw("Enter opens the source."),
                    ],
                )
            }
            Kind::History => {
                let Some(a) = self.history() else {
                    return ("Script attempt", Text::default());
                };
                (
                    "Script attempt",
                    vec![
                        section(&a.script),
                        field("Status", status_label(a.status), status_tone(a.status)),
                        field("Attempt", &a.id, Tone::Neutral),
                        field("Started", &timestamp(a.started), Tone::Neutral),
                        field(
                            "Ended",
                            &a.ended.map_or("Unknown".into(), timestamp),
                            Tone::Neutral,
                        ),
                        field(
                            "Interpreter",
                            &a.interpreter.display().to_string(),
                            Tone::Neutral,
                        ),
                        field(
                            "Exit code",
                            &a.exit_code.map_or("None".into(), |n| n.to_string()),
                            Tone::Neutral,
                        ),
                        field(
                            "Signal",
                            &a.signal.map_or("None".into(), |n| n.to_string()),
                            Tone::Neutral,
                        ),
                        field("Revision", &a.revision.join(", "), Tone::Neutral),
                        field(
                            "Source modified",
                            if a.dirty_source { "Yes" } else { "No" },
                            Tone::Neutral,
                        ),
                        field(
                            "Output truncated",
                            if a.stdout_truncated || a.stderr_truncated {
                                "Yes"
                            } else {
                                "No"
                            },
                            Tone::Neutral,
                        ),
                        field(
                            "Reconciled",
                            if a.reconciled_at.is_some() {
                                "Yes"
                            } else {
                                "No"
                            },
                            Tone::Neutral,
                        ),
                        field(
                            "Snapshot",
                            if a.snapshot_cleaned {
                                "Cleaned"
                            } else if a.snapshot.is_some() {
                                "Retained"
                            } else {
                                "None recorded"
                            },
                            Tone::Neutral,
                        ),
                        field(
                            "Environment run",
                            a.environment_run.as_deref().unwrap_or("Manual"),
                            Tone::Neutral,
                        ),
                    ],
                )
            }
        };
        (lines.0, Text::from(lines.1))
    }
}
fn status_label(status: Status) -> &'static str {
    match status {
        Status::Succeeded => "Succeeded",
        Status::Failed => "Failed",
        Status::SpawnFailed => "Could not start",
        Status::TimedOut => "Timed out",
        Status::Cancelled => "Cancelled",
        Status::Interrupted => "Interrupted",
    }
}
fn status_tone(status: Status) -> ui::design::Tone {
    use ui::design::Tone;
    match status {
        Status::Succeeded => Tone::Success,
        Status::Failed | Status::SpawnFailed => Tone::Error,
        Status::TimedOut | Status::Cancelled | Status::Interrupted => Tone::Attention,
    }
}
fn timestamp(seconds: u64) -> String {
    let Ok(time) = time::OffsetDateTime::from_unix_timestamp(seconds as i64) else {
        return "Unknown".into();
    };
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        time.date(),
        time.hour(),
        time.minute(),
        time.second()
    )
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
            && self.draft_exit.is_none()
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
            && matches!(&self.shell.overlay, Some(Overlay::Scripts(page)) if page.editing())
            && self.defer_draft_exit(super::app::DraftExit::Back)
        {
            return None;
        }
        let rows = self.hits.page_rows();
        self.scripts_page()?.key(key, rows)
    }
}
