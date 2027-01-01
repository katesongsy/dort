//! Native script management, source drafts, history and reviewed actions.
mod declaration;
use super::{
    actions::{Output, Pending, Task},
    app::App,
    components as ui,
    input::{Target, Wheel},
    inventory::Search,
    line_edit::LineEdit,
    navigation::ListViewport,
    shell::Overlay,
    template_buffer::TemplateBuffer,
    workspace::{Region, Scope, Workspace},
};
use crate::services::{presentation, scripts as service};
pub(super) use declaration::Picker;
use declaration::{Catalog, Draft, LABELS, PICKER_ROWS};
use dort_core::{
    Error, Result,
    context::HostContext,
    history::Action,
    local::LocalConfig,
    manifest_edit,
    scripts::{self, Declaration, HistoryFilter, Interpreter, ListingBlocker, Policy, Status},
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
    Reload(PathBuf, Vec<String>, Kind, String),
    OlderHistory(PathBuf, String, HistoryFilter),
    EditDeclaration(PathBuf, Option<Declaration>),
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
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Declaration(..) => "Review script declaration",
            Self::Source(..) => "Review script source",
            Self::Check(_) => "1 Check required tools",
            Self::Run(p) if p.checked_tools() => "2 Review script run",
            Self::Run(_) => "Review script run",
            Self::Recovery(..) => "Review script recovery",
        }
    }
    pub(super) fn scope(&self) -> (&Path, Vec<&str>) {
        match self {
            Self::Declaration(root, _, _)
            | Self::Source(root, _, _)
            | Self::Recovery(root, _, _) => (root, vec![]),
            Self::Check(p) => p.review_scope(),
            Self::Run(p) => p.review_scope(),
        }
    }
    pub fn human(&self) -> String {
        match self {
            Self::Declaration(_, _, p) => presentation::safe(&p.human()),
            Self::Source(root, _, p) => {
                let r = p.review();
                format!(
                    "{} script source {}\nRepository: {}\nPermissions: {:04o}\nFolder to create: {}\nSave reviewed source only. Track it in Git before execution. Editing never runs it.\n\nPrevious source:\n{}\n\nProposed source:\n{}",
                    r.action.label(),
                    r.path.display(),
                    root.display(),
                    r.permissions,
                    r.folder.as_ref().map_or_else(
                        || "None".into(),
                        |folder| format!("{} ({:04o})", folder.path.display(), folder.permissions)
                    ),
                    presentation::safe(r.before.unwrap_or("(new file)")),
                    presentation::safe(r.after.unwrap_or(""))
                )
            }
            Self::Check(p) => p.human(),
            Self::Run(p) => p.human(),
            Self::Recovery(root, _, p) => presentation::safe(&format!(
                "Repository: {}\n{}",
                root.display(),
                service::recovery_text(p.review())
            )),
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
    pub fn needs_terminal(&self) -> bool {
        matches!(self, Self::Run(p) if p.execution_mode() == scripts::ExecutionMode::Terminal)
    }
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
                    Kind::Declared,
                    None,
                )
            }
            Self::Source(root, profiles, p) => {
                let outcome = p.execute(host)?;
                let failed = matches!(outcome, template_files::Outcome::NeedsAttention { .. });
                let message = if let template_files::Outcome::NeedsAttention {
                    retained,
                    removed,
                    folder_created,
                    competing_change,
                    durability_unknown,
                } = outcome
                {
                    let mut text = "Source change needs attention. No script was run.".to_owned();
                    if let Some(retained) = retained {
                        text.push_str(&format!(
                            "\nReviewed copy: {}\nDisplaced copy: {}",
                            retained.reviewed.display(),
                            retained.displaced.display()
                        ));
                    }
                    if let Some(removed) = removed {
                        text.push_str(&format!("\nRemoved copy: {}", removed.path.display()));
                    }
                    if folder_created {
                        text.push_str("\nCreated scripts folder.");
                    }
                    if competing_change {
                        text.push_str("\nAnother change competed with the save.");
                    }
                    if durability_unknown {
                        text.push_str("\nDurability could not be verified.");
                    }
                    text.push_str("\nInspect the source and private copies before trying again.");
                    text
                } else {
                    "Script source saved. Track it in Git before executing. No script was run."
                        .into()
                };
                finished(host, &root, &profiles, message, failed, Kind::Sources, None)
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
                    Kind::Declared,
                    Some((result.attempt.status, result.attempt.execution)),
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
                    Kind::History,
                    None,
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
    kind: Kind,
    status: Option<(Status, scripts::ExecutionMode)>,
) -> Result<Output> {
    Ok(Output::ScriptFinished(
        Box::new(Page::load(host, root, profiles, kind, "")?),
        presentation::safe(&text),
        failed,
        status,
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
            let page = Page::load(host, &root, requested, kind, "")?;
            return Ok(Output::Scripts(Box::new(page)));
        }
        Request::Reload(root, profiles, kind, query) => {
            return Ok(Output::Scripts(Box::new(Page::load(
                host, &root, &profiles, kind, &query,
            )?)));
        }
        Request::OlderHistory(root, before, filter) => {
            return Ok(Output::ScriptHistoryPage(scripts::history_page_filtered(
                host,
                &root,
                Some(&before),
                &filter,
            )?));
        }
        Request::EditDeclaration(root, before) => {
            let (sources, error) = source_inventory(host, &root);
            return Ok(Output::ScriptDeclarationDraft(sources, error, before));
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
    next_history: Option<String>,
    latest: std::collections::BTreeMap<String, scripts::Attempt>,
    blockers: std::collections::BTreeMap<String, ListingBlocker>,
    search: Search,
    applied_history_query: String,
    history_filter: HistoryFilter,
    sources: Vec<template_files::Row>,
    sources_error: Option<String>,
    catalog: Option<Catalog>,
    kind: Kind,
    source_selected: usize,
    viewport: ListViewport,
    region: Region,
    details_scroll: u16,
    mode: Mode,
    return_declaration: Option<Box<Draft>>,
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
impl Page {
    pub fn load(
        host: &HostContext,
        root: &Path,
        profiles: &[String],
        kind: Kind,
        query: &str,
    ) -> Result<Self> {
        // History is strictly indexed. It never opens the manifest or traverses
        // scripts/; source inventory is explicit, or requested by a declaration form.
        let mut rows = Vec::new();
        let mut latest = std::collections::BTreeMap::new();
        let mut blockers = std::collections::BTreeMap::new();
        let mut attempts = Vec::new();
        let mut next_history = None;
        let mut sources = Vec::new();
        let mut sources_error = None;
        let mut catalog = None;
        let history_filter = if kind == Kind::History {
            parse_history_filter(query)?
        } else {
            HistoryFilter::default()
        };
        match kind {
            Kind::Declared => {
                let (manifest, _) = dort_core::observation::read_manifest(&root.join("dort.toml"))?;
                catalog = Some(Catalog::new(manifest));
                rows = scripts::list(host, root, profiles)?;
                latest = scripts::latest_attempts(
                    host,
                    root,
                    rows.iter().map(|r| r.declaration.id.clone()),
                )?;
                let git = crate::environment::resolve_git()
                    .and_then(dort_core::git::Git::new)
                    .ok();
                blockers = scripts::listing_blockers(host, root, profiles, git.as_ref(), &latest)?;
            }
            Kind::Sources => {
                (sources, sources_error) = source_inventory(host, root);
                rows = scripts::list(host, root, profiles)?;
            }
            Kind::History => {
                let history = scripts::history_page_filtered(host, root, None, &history_filter)?;
                attempts = history.rows;
                next_history = history.next;
            }
        }
        let mut page = Self {
            root: root.to_owned(),
            profiles: profiles.to_vec(),
            rows,
            attempts,
            next_history,
            latest,
            blockers,
            sources,
            sources_error,
            catalog,
            search: Search {
                query: query.into(),
                editing: false,
            },
            applied_history_query: query.to_owned(),
            history_filter,
            kind,
            mode: Mode::List,
            return_declaration: None,
            selected: 0,
            history_selected: 0,
            source_selected: 0,
            viewport: ListViewport::default(),
            region: Region::Queue,
            details_scroll: 0,
            feedback: None,
        };
        page.ensure_visible();
        Ok(page)
    }
    pub fn open_declaration(
        &mut self,
        sources: Vec<template_files::Row>,
        error: Option<String>,
        before: Option<Declaration>,
    ) {
        self.sources = sources;
        self.sources_error = error.clone();
        self.mode = Mode::Declaration(Box::new(Draft::new(before)));
        self.feedback = error;
    }
    pub fn restore(&mut self, old: &Page) {
        if self.root == old.root && self.kind == old.kind {
            if let Some(id) = old.rows.get(old.selected).map(|r| &r.declaration.id) {
                self.selected = self
                    .rows
                    .iter()
                    .position(|r| &r.declaration.id == id)
                    .unwrap_or(0);
            }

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
            self.ensure_visible();
        }
    }
    pub(super) fn append_history(&mut self, page: scripts::HistoryPage) {
        let first = self.attempts.len();
        self.attempts.extend(page.rows);
        self.next_history = page.next;
        if first < self.attempts.len() {
            self.row(first);
        }
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    /// Declared loads already have the exact active declarations and latest
    /// indexed attempts. Reuse those observations for Overview without I/O.
    pub(super) fn overview_summary(&self) -> Option<(&Path, super::actions::ScriptSummary)> {
        if self.kind != Kind::Declared || self.catalog.is_none() {
            return None;
        }
        let mut summary = super::actions::ScriptSummary {
            active_manual: 0,
            active_on_change: 0,
            inactive: 0,
            last_attempts: None,
        };
        let (mut success, mut unsuccessful, mut absent) = (0, 0, 0);
        for row in &self.rows {
            if !row.active {
                summary.inactive += 1;
                continue;
            }
            match row.declaration.policy {
                scripts::Policy::Manual => summary.active_manual += 1,
                scripts::Policy::OnChange => summary.active_on_change += 1,
            }
            match self.latest.get(&row.declaration.id) {
                Some(attempt) if attempt.status == Status::Succeeded => success += 1,
                Some(_) => unsuccessful += 1,
                None => absent += 1,
            }
        }
        summary.last_attempts = Some((success, unsuccessful, absent));
        Some((&self.root, summary))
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
    pub fn switch_task(&self, kind: Kind) -> Option<Task> {
        (self.kind != kind).then(|| {
            Task::Scripts(Box::new(Request::Reload(
                self.root.clone(),
                self.profiles.clone(),
                kind,
                String::new(),
            )))
        })
    }
    pub fn back(&mut self) {
        self.return_declaration = None;
        self.mode = Mode::List;
        self.region = Region::Queue;
        self.details_scroll = 0;
        self.feedback = None;
    }
    pub fn back_from_edit(&mut self) {
        if let Some(draft) = self.return_declaration.take() {
            self.mode = Mode::Declaration(draft);
            self.feedback = None;
        } else {
            self.back();
        }
    }
    pub(super) fn dirty(&self) -> bool {
        match &self.mode {
            Mode::Declaration(draft) => draft.dirty(),
            Mode::SourceName(path) => path.as_str() != "scripts/new.sh",
            Mode::SourceEditor(draft) => match &draft.change {
                template_files::Change::Create(path) => {
                    path != Path::new("scripts/new.sh")
                        || draft.buffer.text() != "#!/bin/sh\nset -eu\n"
                }
                template_files::Change::Edit(source) => draft.buffer.text() != source.text(),
                _ => false,
            },
            _ => false,
        }
    }
    pub(super) fn any_dirty(&self) -> bool {
        self.dirty()
            || self
                .return_declaration
                .as_ref()
                .is_some_and(|draft| draft.dirty())
    }
    pub(super) fn restore_declaration_after_source(&mut self, old: &Page, failed: bool) {
        if self.root != old.root {
            return;
        }
        if let Some(mut draft) = old.return_declaration.clone() {
            if !failed
                && let Mode::SourceEditor(source) = &old.mode
                && let template_files::Change::Create(path) = &source.change
            {
                draft.set_source(path.clone());
            }
            // Worker loaded Sources after saving. Restore the declaration
            // catalog and the previously indexed state of the declared view.
            self.catalog = old.catalog.clone();
            self.latest = old.latest.clone();
            self.blockers = old.blockers.clone();
            self.selected = old.selected;
            self.search.query = old.search.query.clone();
            self.mode = Mode::Declaration(draft);
            self.kind = Kind::Declared;
            self.feedback = failed.then(|| "Source could not be saved; draft retained.".into());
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
        self.visible()
            .contains(&self.selected)
            .then(|| self.rows.get(self.selected).map(|r| &r.declaration))
            .flatten()
    }
    fn history(&self) -> Option<&scripts::Attempt> {
        self.attempts.get(self.history_selected)
    }
    fn source_row(&self) -> Option<&template_files::Row> {
        self.visible()
            .contains(&self.source_selected)
            .then(|| self.sources.get(self.source_selected))
            .flatten()
    }
    fn selection(&self) -> usize {
        match self.kind {
            Kind::Declared => self.selected,
            Kind::Sources => self.source_selected,
            Kind::History => self.history_selected,
        }
    }
    pub fn row(&mut self, index: usize) {
        if !self.is_destination() || !self.visible().contains(&index) {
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
            d.focus_at(index);
        }
    }
    fn picker(&self) -> Option<Picker> {
        let Mode::Declaration(draft) = &self.mode else {
            return None;
        };
        draft.picker(self.catalog.as_ref()?, &self.sources)
    }

    pub(super) fn apply_picker(&mut self, picker: &Picker, index: usize) {
        if picker.creates_source(index) && matches!(self.mode, Mode::Declaration(_)) {
            if let Mode::Declaration(draft) =
                std::mem::replace(&mut self.mode, Mode::SourceName("scripts/new.sh".into()))
            {
                self.return_declaration = Some(draft);
            }
            self.feedback = None;
        } else if let Mode::Declaration(draft) = &mut self.mode {
            picker.apply(draft, index);
            self.feedback = None;
        }
    }
    pub fn paste(&mut self, text: &str) {
        let result = match &mut self.mode {
            Mode::List if self.search.editing => paste_field(&mut self.search.query, text),
            Mode::SourceEditor(d) => d.buffer.paste(text),
            Mode::SourceName(field) => paste_field(field, text),
            Mode::Declaration(d) => d.paste(text),
            _ => Ok(()),
        };
        if let Err(e) = result {
            self.feedback = Some(e.to_string());
        }
        if self.search.editing && self.kind != Kind::History {
            self.ensure_visible();
        }
    }
    fn visible(&self) -> Vec<usize> {
        match self.kind {
            Kind::Declared => self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    self.search
                        .matches(&format!(
                            "{} {} {} {}",
                            r.declaration.id,
                            r.declaration.source.display(),
                            r.declaration.description.as_deref().unwrap_or(""),
                            self.declaration_state(r)
                        ))
                        .then_some(i)
                })
                .collect(),
            Kind::Sources => self
                .sources
                .iter()
                .enumerate()
                .filter_map(|(i, r)| self.search.matches(&r.path.to_string_lossy()).then_some(i))
                .collect(),
            Kind::History => (0..self.attempts.len()).collect(),
        }
    }
    fn ensure_visible(&mut self) {
        let visible = self.visible();
        if !visible.contains(&self.selection())
            && let Some(first) = visible.first()
        {
            self.row(*first);
        }
    }
    pub(super) fn filtering(&self) -> bool {
        self.is_destination() && self.search.editing
    }
    fn declaration_state(&self, row: &scripts::Listing) -> &'static str {
        match self.blockers.get(&row.declaration.id) {
            Some(ListingBlocker::InactiveProfile(_)) => "Inactive",
            Some(_) => "Blocked",
            None if !row.declaration.requires.is_empty() => "Tools unchecked",
            None => self
                .latest
                .get(&row.declaration.id)
                .map_or("Not run", |a| a.status.label()),
        }
    }
    fn blocker(&self) -> Option<&ListingBlocker> {
        self.current().and_then(|d| self.blockers.get(&d.id))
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
                KeyCode::F(4) => d.toggle_group(),
                KeyCode::F(3 | 5 | 6) if d.argument_key(key) => (),
                KeyCode::Tab | KeyCode::Down => d.move_focus(true),
                KeyCode::BackTab | KeyCode::Up => d.move_focus(false),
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
                    Err(e) => {
                        if let Some((field, _)) = d.invalid_field() {
                            d.focus_at(field);
                        }
                        error = Some(e.to_string());
                    }
                },
                _ => {
                    d.edit(key);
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
                if self.search.editing {
                    match key.code {
                        KeyCode::Esc => {
                            if hist {
                                self.search.query = self.applied_history_query.as_str().into();
                            }
                            self.search.editing = false;
                            self.feedback = None;
                        }
                        KeyCode::Enter if hist => match parse_history_filter(&self.search.query) {
                            Ok(_) => {
                                self.search.editing = false;
                                return self.task(Request::Reload(
                                    root,
                                    profiles,
                                    self.kind,
                                    self.search.query.to_string(),
                                ));
                            }
                            Err(e) => self.feedback = Some(e.to_string()),
                        },
                        KeyCode::Enter => self.search.editing = false,
                        _ => {
                            self.search.query.key_limited(key, 4096);
                            if !hist {
                                self.ensure_visible();
                            }
                            self.feedback = None;
                        }
                    }
                    return None;
                }
                if key.code == KeyCode::Char('/') {
                    self.region = Region::Queue;
                    self.search.editing = true;
                    return None;
                }
                if key.code == KeyCode::Delete {
                    self.search.query = "".into();
                    self.ensure_visible();
                    if hist {
                        return self.task(Request::Reload(
                            root,
                            profiles,
                            self.kind,
                            String::new(),
                        ));
                    }
                    return None;
                }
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
                    | KeyCode::Down
                    | KeyCode::Char('j')
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End => {
                        let visible = self.visible();
                        let current = visible
                            .iter()
                            .position(|i| *i == self.selection())
                            .unwrap_or(0);
                        let index = match key.code {
                            KeyCode::Up => current.saturating_sub(1),
                            KeyCode::Down | KeyCode::Char('j') => current.saturating_add(1),
                            KeyCode::PageUp => current.saturating_sub(self.viewport.page()),
                            KeyCode::PageDown => current.saturating_add(self.viewport.page()),
                            KeyCode::Home => 0,
                            _ => usize::MAX,
                        };
                        if let Some(id) = visible.get(index.min(visible.len().saturating_sub(1))) {
                            self.row(*id);
                        }
                    }
                    KeyCode::F(5) => {
                        return self.task(Request::Reload(
                            root,
                            profiles,
                            self.kind,
                            self.search.query.to_string(),
                        ));
                    }
                    KeyCode::F(6) if hist => {
                        return self.task(Request::OlderHistory(
                            root,
                            self.next_history.clone()?,
                            self.history_filter.clone(),
                        ));
                    }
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
                    KeyCode::Char('r') if declared && key.modifiers.is_empty() => {
                        if self.blocker().is_none() {
                            return self.task(Request::Run(
                                root,
                                profiles,
                                self.current()?.id.clone(),
                            ));
                        }
                        self.region = Region::Details;
                    }
                    KeyCode::Char('p') if declared => {
                        if let Some(ListingBlocker::RequiredScriptNotRun(id)) = self.blocker()
                            && let Some(index) =
                                self.rows.iter().position(|row| &row.declaration.id == id)
                        {
                            self.search.query = "".into();
                            self.region = Region::Queue;
                            self.row(index);
                        }
                    }
                    KeyCode::Char('a') if declared => {
                        return self.task(Request::EditDeclaration(root, None));
                    }
                    KeyCode::Char('e') if declared => {
                        return self.task(Request::EditDeclaration(
                            root,
                            Some(self.current()?.clone()),
                        ));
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
                let values = d.display();
                let (start, end, group) = d.group();
                let argument_label = d.argument_label();
                ui::prose(
                    frame,
                    Rect::new(area.x, area.y, area.width, 1),
                    &format!("{group} · Field {} of {}", d.focus + 1, LABELS.len()),
                    ui::heading(),
                );
                let fields = (start..end)
                    .map(|index| {
                        let label = match index {
                            0 if d.before.is_some() => "Script ID (fixed)",
                            8 => argument_label.as_str(),
                            _ => LABELS[index],
                        };
                        (label, values[index].as_str())
                    })
                    .collect::<Vec<_>>();
                let choices = PICKER_ROWS
                    .iter()
                    .filter(|&&i| (start..end).contains(&i))
                    .map(|&i| i - start)
                    .collect::<Vec<_>>();
                if let Some(title) = d.picker_title() {
                    button(app, title, "Space", KeyCode::Char(' '));
                }
                button(
                    app,
                    if start == 0 {
                        "Advanced fields"
                    } else {
                        "Basic fields"
                    },
                    "F4",
                    KeyCode::F(4),
                );
                if d.focus == 8 {
                    if d.argument_count() < 64 {
                        button(app, "Add argument", "F3", KeyCode::F(3));
                    }
                    if d.argument_count() > 0 {
                        button(app, "Remove argument", "F5", KeyCode::F(5));
                    }
                    if d.argument_count() > 1 {
                        button(app, "Next argument", "F6", KeyCode::F(6));
                    }
                }
                ui::field_page(
                    frame,
                    Rect::new(
                        area.x,
                        area.y + 1,
                        area.width,
                        area.height.saturating_sub(1),
                    ),
                    &fields,
                    d.focus - start,
                    &app.hits,
                    |index| Target::FormControl(index + start, false),
                    ui::FormActions {
                        cursor: d.cursor(),
                        choices: &choices,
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
        use ratatui::text::Span;
        use ui::collection::{Collection, Header, RowTargets};
        use ui::design::Tone;
        let visible = self.visible();
        let (labels, rows, empty, title): (_, Vec<[String; 3]>, _, _) = match self.kind {
            Kind::Declared => (
                ["SCRIPT", "POLICY", "STATUS"],
                self.rows
                    .iter()
                    .map(|r| {
                        [
                            r.declaration.id.clone(),
                            if r.declaration.policy == Policy::OnChange {
                                "On-change"
                            } else {
                                "Manual"
                            }
                            .into(),
                            self.declaration_state(r).into(),
                        ]
                    })
                    .collect(),
                "No scripts are set up for this repository. Choose Add declaration to select a source file and set up a script.",
                "Declared scripts",
            ),
            Kind::Sources => (
                ["SOURCE PATH", "REFS", ""],
                self.sources
                    .iter()
                    .map(|r| {
                        [
                            r.path.display().to_string(),
                            r.mappings.to_string(),
                            String::new(),
                        ]
                    })
                    .collect(),
                "No script sources found under scripts/. Choose New source to create one.",
                "Script sources",
            ),
            Kind::History => (
                ["SCRIPT", "UTC START", "STATUS"],
                self.attempts
                    .iter()
                    .map(|a| {
                        [
                            a.script.clone(),
                            short_timestamp(a.started, area.width >= 56),
                            format!(
                                "{}{}",
                                a.status.label(),
                                if a.status != Status::Succeeded && a.reconciled_at.is_none() {
                                    " !"
                                } else {
                                    ""
                                }
                            ),
                        ]
                    })
                    .collect(),
                "No script runs recorded. Open Declared, select a script, and choose Review run.",
                "Script history",
            ),
        };
        let [filter_area, hint_area, body] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .areas(area);
        ui::design::filter_cursor(
            frame,
            filter_area,
            "Filter",
            &self.search.query,
            self.search
                .editing
                .then(|| self.search.query.cursor())
                .filter(|_| app.hits.input_focus_allowed() && !app.is_busy()),
        );
        app.hits.click(
            filter_area,
            Target::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
        );
        let hint = if let Some(feedback) = &self.feedback {
            feedback.as_str()
        } else if self.kind == Kind::History {
            "Exact script ID · status:failed · since:2026-01-01"
        } else if let Some(blocker) = self.blocker() {
            blocker_short(blocker)
        } else {
            "Checks run only during an approved review."
        };
        ui::prose(
            frame,
            hint_area,
            hint,
            if self.feedback.is_some() || self.blocker().is_some() {
                ui::design::Tone::Attention.style()
            } else {
                ui::muted()
            },
        );
        if self.search.editing {
            button(
                app,
                if self.kind == Kind::History {
                    "Search"
                } else {
                    "Done"
                },
                "Enter",
                KeyCode::Enter,
            );
            button(app, "Leave filter", "Esc", KeyCode::Esc);
        } else {
            match self.kind {
                Kind::Declared => {
                    if self.current().is_some() {
                        button(app, "Details", "Enter", KeyCode::Enter);
                        if let Some(blocker) = self.blocker() {
                            let action = blocker_action(blocker);
                            app.presented(action.0, action.1, action.2);
                        } else {
                            button(app, "Review run", "r", KeyCode::Char('r'));
                        }
                        button(app, "Edit declaration", "e", KeyCode::Char('e'));
                        button(app, "Review removal", "d", KeyCode::Char('d'));
                    }
                    button(app, "Add declaration", "a", KeyCode::Char('a'));
                }
                Kind::Sources => {
                    button(app, "New source", "n", KeyCode::Char('n'));
                    if self.source_row().is_some() {
                        button(app, "View source", "Enter", KeyCode::Enter);
                        button(app, "Edit source", "e", KeyCode::Char('e'));
                    }
                }
                Kind::History => {
                    if self.next_history.is_some() {
                        button(app, "Load older attempts", "F6", KeyCode::F(6));
                    }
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
            button(app, "Filter", "/", KeyCode::Char('/'));
            if !self.search.query.is_empty() {
                button(app, "Clear filter", "Delete", KeyCode::Delete);
            }
            button(app, "Refresh", "F5", KeyCode::F(5));
        }
        if visible.is_empty() {
            let error = self
                .sources_error
                .as_deref()
                .filter(|_| self.kind == Kind::Sources);
            let message = error.unwrap_or(if !self.search.query.is_empty() {
                "No matches. Clear or change the filter."
            } else {
                empty
            });
            ui::reader::Reader::new(&app.hits)
                .with_wheel(Wheel::Overlay)
                .report(
                    frame,
                    body,
                    if error.is_some() {
                        "Could not list script sources"
                    } else {
                        title
                    },
                    ratatui::text::Text::from(vec![ratatui::text::Line::styled(
                        ui::inline(message),
                        if error.is_some() {
                            Tone::Error.style()
                        } else {
                            ui::muted()
                        },
                    )]),
                    self.details_scroll,
                    true,
                );
            return;
        }
        let active = if self.search.editing {
            Region::Queue
        } else {
            self.region
        };
        let workspace = Workspace::new(Scope::Scripts, body, active, true);
        workspace.bind(&app.hits);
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
            // Keep the status/UTC date visible in a compact queue.
            let widths = match self.kind {
                Kind::Declared => [
                    Constraint::Min(8),
                    Constraint::Length(9),
                    Constraint::Length(15),
                ],
                Kind::Sources => [
                    Constraint::Min(14),
                    Constraint::Length(4),
                    Constraint::Length(0),
                ],
                Kind::History => [
                    Constraint::Min(8),
                    Constraint::Length(if queue.width >= 53 { 16 } else { 10 }),
                    Constraint::Length(14),
                ],
            };
            let collection = Collection::new(widths, Header::Heading(labels))
                .titled(title, active == Region::Queue);
            let selected = visible.iter().position(|id| *id == self.selection());
            let window = collection.window(queue, &self.viewport, visible.len(), selected);
            app.hits.set_page_rows(collection.capacity(queue) as u16);
            collection.draw(
                frame,
                queue,
                window.range.map(|i| {
                    let id = visible[i];
                    let [name, detail, status] = &rows[id];
                    let tone = match self.kind {
                        Kind::Declared
                            if self.blockers.contains_key(&self.rows[id].declaration.id) =>
                        {
                            Tone::Attention
                        }
                        Kind::Declared => self
                            .latest
                            .get(&self.rows[id].declaration.id)
                            .map_or(Tone::Neutral, |a| status_tone(a.status)),
                        Kind::History => status_tone(self.attempts[id].status),
                        Kind::Sources => Tone::Neutral,
                    };
                    (
                        id,
                        TableRow::new([
                            Span::raw(ui::inline(name)),
                            Span::raw(ui::inline(detail)),
                            Span::styled(ui::inline(status), tone.style()),
                        ]),
                    )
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
                if d.execution == scripts::ExecutionMode::Terminal {
                    lines.push(Line::raw(
                        "Interactive terminal · output not captured or exported",
                    ));
                }
                if let Some(description) = &d.description {
                    lines.push(Line::raw(ui::inline(description)));
                }
                let last = self.latest.get(&d.id);
                if let Some(blocker) = self.blocker() {
                    lines.push(field("Blocked", &blocker_text(blocker), Tone::Attention));
                    lines.push(Line::raw(blocker_action(blocker).0));
                } else {
                    lines.push(field(
                        "Readiness",
                        "Not checked · review to verify source and prerequisites",
                        Tone::Neutral,
                    ));
                }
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
                        last.map_or("Not run", |a| a.status.label()),
                        last.map_or(Tone::Neutral, |a| status_tone(a.status)),
                    ),
                    field("Required tools", &d.requires.join(", "), Tone::Neutral),
                    field(
                        "Required files",
                        &d.requires_files.join(", "),
                        Tone::Neutral,
                    ),
                    field(
                        "Arguments",
                        &d.args
                            .iter()
                            .map(|a| serde_json::to_string(a).unwrap_or_default())
                            .collect::<Vec<_>>()
                            .join(", "),
                        Tone::Neutral,
                    ),
                    field(
                        "Inputs",
                        &d.inputs
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        Tone::Neutral,
                    ),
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
                        field("Status", a.status.label(), status_tone(a.status)),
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
fn source_inventory(host: &HostContext, root: &Path) -> (Vec<template_files::Row>, Option<String>) {
    match template_files::list_scripts(host, root) {
        Ok(rows) => (rows, None),
        Err(error) => (vec![], Some(error.to_string())),
    }
}
fn blocker_short(blocker: &ListingBlocker) -> &'static str {
    match blocker {
        ListingBlocker::InactiveProfile(_)
        | ListingBlocker::InactiveScript(_)
        | ListingBlocker::InactiveTool(_)
        | ListingBlocker::InactiveFile(_) => {
            "A script or required item is not active. Open Profiles."
        }
        ListingBlocker::MissingRequiredFile(_) => "A required file is not in place. Open Files.",
        ListingBlocker::RequiredScriptNotRun(_) => {
            "Run the required preceding script successfully first."
        }
        ListingBlocker::MissingSource(_) | ListingBlocker::InvalidSource(_) => {
            "A script file is missing or unreadable. Open Sources."
        }
        ListingBlocker::UntrackedSource(_) => "Git could not verify a script file. Open Git.",
        ListingBlocker::GitUnavailable => {
            "Dort cannot check Git. Check that Git is installed, then refresh."
        }
        ListingBlocker::PrerequisitesUnavailable(_) => {
            "Dort could not check required tools. Open Tools."
        }
    }
}
fn blocker_text(blocker: &ListingBlocker) -> String {
    match blocker {
        ListingBlocker::InactiveProfile(profiles) => {
            format!("Inactive · {} profile", profiles.join(", "))
        }
        ListingBlocker::InactiveScript(id) => format!("Required script {id} is inactive"),
        ListingBlocker::InactiveTool(id) => format!("Required tool {id} is inactive"),
        ListingBlocker::InactiveFile(id) => format!("Required file {id} is inactive"),
        ListingBlocker::MissingRequiredFile(id) => format!("Required file {id} is not deployed"),
        ListingBlocker::RequiredScriptNotRun(id) => {
            format!(
                "Dort could not confirm a successful run of required script {id}. Run it first."
            )
        }
        ListingBlocker::MissingSource(path) => {
            format!(
                "A file this script needs is missing: {}. Open Sources.",
                path.display()
            )
        }
        ListingBlocker::InvalidSource(path) => format!(
            "Dort could not read {} as a file for this script. Open Sources.",
            path.display()
        ),
        ListingBlocker::UntrackedSource(path) => format!(
            "Git did not report {} as a tracked file without conflicts. Check Git status before running the script.",
            path.display()
        ),
        ListingBlocker::GitUnavailable => {
            "Dort cannot check Git. Check that Git is installed, then refresh.".into()
        }
        ListingBlocker::PrerequisitesUnavailable(error) => error.clone(),
    }
}
fn blocker_action(blocker: &ListingBlocker) -> (&'static str, &'static str, Target) {
    use super::{app::Tab, shell::Action};
    match blocker {
        ListingBlocker::InactiveProfile(_)
        | ListingBlocker::InactiveScript(_)
        | ListingBlocker::InactiveTool(_)
        | ListingBlocker::InactiveFile(_) => (
            "Open Profiles",
            "Ctrl-T",
            Target::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL)),
        ),
        ListingBlocker::MissingRequiredFile(_) => (
            "Open Files",
            "f",
            Target::Action(Action::Destination(Tab::Files)),
        ),
        ListingBlocker::RequiredScriptNotRun(_) => (
            "Select preceding script",
            "p",
            Target::Key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE)),
        ),
        ListingBlocker::MissingSource(_) | ListingBlocker::InvalidSource(_) => (
            "Open Sources",
            "2",
            Target::Key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE)),
        ),
        ListingBlocker::UntrackedSource(_) => (
            "Open Git",
            "g",
            Target::Action(Action::Destination(Tab::Git)),
        ),
        ListingBlocker::GitUnavailable => (
            "Refresh",
            "F5",
            Target::Key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE)),
        ),
        ListingBlocker::PrerequisitesUnavailable(_) => (
            "Open Tools",
            "t",
            Target::Action(Action::Destination(Tab::Tools)),
        ),
    }
}
fn parse_history_filter(query: &str) -> Result<HistoryFilter> {
    let mut result = HistoryFilter::default();
    for term in query.split_whitespace() {
        let (field, value) = term.split_once(':').unwrap_or(("script", term));
        if value.is_empty() {
            return Err(invalid("Enter a filter value."));
        }
        match field {
            "script" if result.script.is_none() => result.script = Some(value.to_owned()),
            "status" if result.status.is_none() => {
                result.status = Some(match value {
                    "succeeded" => Status::Succeeded,
                    "failed" => Status::Failed,
                    "spawn_failed" | "could-not-start" => Status::SpawnFailed,
                    "timed_out" | "timed-out" => Status::TimedOut,
                    "cancelled" => Status::Cancelled,
                    "interrupted" => Status::Interrupted,
                    _ => {
                        return Err(invalid(
                            "Status: succeeded, failed, spawn_failed, timed_out, cancelled, interrupted.",
                        ));
                    }
                })
            }
            "since" if result.since.is_none() => {
                let date_error = || invalid("Use since:YYYY-MM-DD (UTC).");
                let [year, month, day]: [&str; 3] = value
                    .split('-')
                    .collect::<Vec<_>>()
                    .try_into()
                    .map_err(|_| date_error())?;
                let month = time::Month::try_from(month.parse::<u8>().map_err(|_| date_error())?)
                    .map_err(|_| date_error())?;
                let date = time::Date::from_calendar_date(
                    year.parse().map_err(|_| date_error())?,
                    month,
                    day.parse().map_err(|_| date_error())?,
                )
                .map_err(|_| date_error())?;
                result.since = Some(
                    u64::try_from(date.midnight().assume_utc().unix_timestamp())
                        .map_err(|_| date_error())?,
                );
            }
            _ => {
                return Err(invalid(
                    "Use one script ID, status:NAME, and since:YYYY-MM-DD (UTC).",
                ));
            }
        }
    }
    Ok(result)
}
fn short_timestamp(seconds: u64, with_time: bool) -> String {
    time::OffsetDateTime::from_unix_timestamp(seconds as i64)
        .map(|t| {
            if with_time {
                format!("{} {:02}:{:02}", t.date(), t.hour(), t.minute())
            } else {
                t.date().to_string()
            }
        })
        .unwrap_or_else(|_| "Unknown".into())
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
            && matches!(&self.shell.overlay,Some(Overlay::Scripts(page)) if page.editing() || page.filtering())
    }
    pub(super) fn script_picker_label(&self) -> Option<&'static str> {
        if !self.entering_script_input() {
            return None;
        }
        let Some(Overlay::Scripts(page)) = &self.shell.overlay else {
            return None;
        };
        if let Mode::Declaration(draft) = &page.mode {
            draft.picker_title()
        } else {
            None
        }
    }
    pub(super) fn open_script_picker(&mut self) -> bool {
        if !self.entering_script_input() {
            return false;
        }
        let Some(picker) = self.scripts_page().and_then(|page| page.picker()) else {
            return false;
        };
        self.choice = Some(super::choice::Choice::script_picker(picker));
        self.hits.clear();
        true
    }

    pub(super) fn scripts_key(&mut self, key: KeyEvent) -> Option<Task> {
        if key.code == KeyCode::Char(' ') && key.modifiers.is_empty() && self.open_script_picker() {
            return None;
        }
        if key.code == KeyCode::Esc
            && matches!(&self.shell.overlay, Some(Overlay::Scripts(page)) if page.editing())
        {
            if !self.defer_draft_exit(super::app::DraftExit::Back) {
                self.scripts_page()?.back_from_edit();
            }
            return None;
        }
        let rows = self.hits.page_rows();
        self.scripts_page()?.key(key, rows)
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn indexed_filter_parses_combined_criteria_and_rejects_ambiguous_input() {
        assert_eq!(parse_history_filter("").unwrap(), HistoryFilter::default());
        let f = parse_history_filter("setup status:failed since:2026-01-01").unwrap();
        assert_eq!(f.script.as_deref(), Some("setup"));
        assert_eq!(f.status, Some(Status::Failed));
        assert_eq!(f.since, Some(1767225600));
        for query in [
            "status:unknown",
            "status:",
            "since:2026-02-31",
            "a b",
            "status:failed status:succeeded",
        ] {
            assert!(parse_history_filter(query).is_err(), "{query}");
        }
    }
}
