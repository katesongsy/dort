//! Install records and record close. Closing does not replay an install.
use super::input::Hits;
use super::{actions::Task, components as ui, input::Target, line_edit::LineEdit};
use dort_core::tools::{inspection::NpmBinding, install};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    text::Line,
};
use ui::design::Tone;
use ui::reader::{ReviewScroll, ReviewStage};

fn tone(status: install::Status) -> Tone {
    use install::Status;
    match status {
        Status::Unresolved => Tone::Attention,
        Status::ExplicitlyClosed => Tone::Neutral,
        Status::NoOp | Status::ExactReported | Status::CurrentReported => Tone::Success,
        Status::ProcessFailed
        | Status::ProcessUnavailable
        | Status::PackageAbsent
        | Status::PackageConflict => Tone::Error,
        Status::ProcessUnverified
        | Status::DeadlineElapsed
        | Status::PackageUnavailable
        | Status::OutcomeUnavailable => Tone::Attention,
    }
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Attempts,
    CloseInputs,
    LoadingClose,
    CloseReview,
}
#[derive(Default)]
pub struct State {
    pub mode: Mode,
    pub close_preview: Option<install::ClosePreview>,
    pub close_request: Option<install::CloseRequest>,
    pub attempts: Vec<install::Attempt>,
    next: Option<String>,
    pub error: Option<String>,
    pub selected: usize,
    viewport: super::navigation::ListViewport,
    pub fields: [LineEdit; 4],
    pub close_npm: bool,
    pub close_brew: bool,
    drafts: [[LineEdit; 4]; 2],
    pub focus: usize,
    pub details: bool,
    pub scroll: u16,
    reader: ReviewScroll,
    pub scope: Option<install::Scope>,
}
pub enum Outcome {
    Back,
    Task(Box<Task>),
}
impl State {
    pub fn clear_approvals(&mut self) {
        self.close_preview = None;
        if matches!(self.mode, Mode::LoadingClose | Mode::CloseReview) {
            self.mode = Mode::Attempts;
        }
    }
    pub fn text_entry(&self) -> bool {
        self.mode == Mode::CloseInputs
    }
    pub fn open_attempts(&mut self) -> Task {
        self.clear_approvals();
        self.mode = Mode::Attempts;
        self.details = false;
        self.error = None;
        Task::ToolAttempts(None)
    }
    pub fn attempts_ready(&mut self, result: Result<install::AttemptPage, String>, append: bool) {
        if !append {
            self.attempts.clear();
            self.next = None;
        }
        match result {
            Ok(page) => {
                self.attempts.extend(page.rows);
                self.next = page.next;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.mode = Mode::Attempts;
        self.selected = self.selected.min(self.attempts.len().saturating_sub(1));
        self.scroll = 0;
    }
    pub fn preparation_failed(&mut self, error: &str) {
        self.clear_approvals();
        self.error = Some(error.into());
    }
    fn prepare_close(&mut self) -> Option<Task> {
        let attempt = self.attempts.get(self.selected)?;
        if !attempt.unresolved {
            return None;
        }
        self.scope = attempt.scope.clone();
        let request = install::CloseRequest {
            id: attempt.id.clone(),
            executable: None,
            search_dirs: vec![],
            npm_binding: None,
            brew_prefix: None,
        };
        self.close_request = Some(request.clone());
        self.error = None;
        if attempt.scope.is_some() {
            self.mode = Mode::LoadingClose;
            Some(Task::ToolClosePrepare(request))
        } else {
            if !self.close_npm && !self.close_brew {
                self.close_brew = true;
            }
            self.mode = Mode::CloseInputs;
            self.focus = 0;
            None
        }
    }
    pub(super) fn close_field_count(&self) -> usize {
        if self.close_npm {
            4
        } else if self.close_brew {
            3
        } else {
            2
        }
    }
    pub(super) fn closure_provider(&self) -> usize {
        if self.close_npm { 0 } else { 1 }
    }
    pub(super) fn choose_closure_provider(&mut self, selected: usize) {
        if selected >= 2 || self.mode != Mode::CloseInputs {
            return;
        }
        self.drafts[self.closure_provider()] = self.fields.clone();
        self.close_npm = selected == 0;
        self.close_brew = selected == 1;
        self.fields = self.drafts[selected].clone();
        self.focus = 0;
    }
    pub fn close_reviewed(&mut self, preview: install::ClosePreview) {
        self.reader = ReviewScroll::default();
        self.close_preview = Some(preview);
        self.mode = Mode::CloseReview;
        self.scroll = 0;
    }
    pub fn closed(&mut self, result: Result<install::Attempt, String>) {
        self.clear_approvals();
        self.mode = Mode::Attempts;
        self.details = true;
        match result {
            Ok(attempt) => {
                if let Some(old) = self.attempts.iter_mut().find(|a| a.id == attempt.id) {
                    *old = attempt;
                }
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn submit_fields(&mut self, paths: super::local_paths::LocalPaths<'_>) -> Option<Task> {
        let count = self.close_field_count();
        if let Some(i) = self.fields[..count]
            .iter()
            .position(|field| field.is_empty())
        {
            self.focus = i;
            self.error = Some("Complete the package manager settings first.".into());
            return None;
        }
        let request = self.close_request.as_mut()?;
        request.executable = Some(paths.expand_home(&self.fields[0]));
        request.search_dirs = paths.search_dirs(&self.fields[1]);
        request.brew_prefix = self.close_brew.then(|| paths.expand_home(&self.fields[2]));
        request.npm_binding = self.close_npm.then(|| NpmBinding {
            runtime_tool: "historical-runtime".into(),
            node: paths.expand_home(&self.fields[0]),
            npm_cli: paths.expand_home(&self.fields[2]),
            prefix: paths.expand_home(&self.fields[3]),
        });
        self.mode = Mode::LoadingClose;
        Some(Task::ToolClosePrepare(request.clone()))
    }
    fn approval(&self, dry_run: bool, hits: &Hits) -> ui::approval::Approval {
        ui::approval::Approval::review(
            hits,
            ReviewStage::CloseRecord,
            dry_run,
            self.close_preview.is_none(),
        )
    }

    pub fn key(
        &mut self,
        key: KeyEvent,
        dry_run: bool,
        hits: &Hits,
        paths: super::local_paths::LocalPaths<'_>,
    ) -> Option<Outcome> {
        if self.mode == Mode::CloseInputs {
            let n = self.close_field_count();
            let task = match key.code {
                KeyCode::Esc => {
                    self.mode = Mode::Attempts;
                    None
                }
                KeyCode::Tab => {
                    self.focus = (self.focus + 1) % n;
                    None
                }
                KeyCode::BackTab => {
                    self.focus = (self.focus + n - 1) % n;
                    None
                }
                KeyCode::Enter => self.submit_fields(paths),
                _ => {
                    self.fields[self.focus.min(n - 1)].key(key);
                    None
                }
            };
            return task.map(|t| Outcome::Task(Box::new(t)));
        }
        if self.mode == Mode::CloseReview {
            match key.code {
                KeyCode::Esc => {
                    hits.invalidate_review();
                    self.clear_approvals();
                }
                _ if self.approval(dry_run, hits).accepts(key) => {
                    return self
                        .close_preview
                        .take()
                        .map(|p| Outcome::Task(Box::new(Task::ToolClose(Box::new(p.approve())))));
                }
                _ => self.reader.key(hits, ReviewStage::CloseRecord, key.code),
            }
            return None;
        }
        if self.details {
            match key.code {
                KeyCode::Esc => {
                    self.details = false;
                    self.scroll = 0;
                }
                KeyCode::Char('x') => {
                    return self.prepare_close().map(|t| Outcome::Task(Box::new(t)));
                }
                _ => self.scroll(key.code, hits.page_rows()),
            }
            return None;
        }
        match key.code {
            KeyCode::Esc => return Some(Outcome::Back),
            KeyCode::Enter if !self.attempts.is_empty() => {
                self.details = true;
                self.scroll = 0;
            }
            KeyCode::F(3) if self.next.is_some() => {
                return Some(Outcome::Task(Box::new(Task::ToolAttempts(
                    self.next.clone(),
                ))));
            }
            KeyCode::F(5) => return Some(Outcome::Task(Box::new(self.open_attempts()))),
            KeyCode::Char('x') => return self.prepare_close().map(|t| Outcome::Task(Box::new(t))),
            KeyCode::Down | KeyCode::PageDown => {
                let count = if key.code == KeyCode::Down {
                    1
                } else {
                    self.viewport.page()
                };
                self.selected = (self.selected + count).min(self.attempts.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::PageUp => {
                let count = if key.code == KeyCode::Up {
                    1
                } else {
                    self.viewport.page()
                };
                self.selected = self.selected.saturating_sub(count);
            }
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = self.attempts.len().saturating_sub(1),
            _ => (),
        }
        None
    }
    fn scroll(&mut self, code: KeyCode, page_rows: u16) {
        ui::reader::ScrollKeys::new(1, page_rows)
            .with_end()
            .apply(&mut self.scroll, code);
    }
    pub(in crate::tui) fn wheel_scroll(&mut self, code: KeyCode) {
        ui::reader::ScrollKeys::new(2, 2)
            .with_end()
            .apply(&mut self.scroll, code);
    }
    fn draw_attempt(
        &self,
        frame: &mut Frame,
        area: Rect,
        hits: &super::input::Hits,
        focused: bool,
    ) {
        let mut lines = vec![];
        if let Some(attempt) = self.attempts.get(self.selected) {
            let s = attempt.summary();
            lines.extend([
                ui::metadata("Record", &attempt.id),
                ui::reader::metadata_styled("Status", s.status.label(), tone(s.status).style()),
                Line::raw(s.explanation),
                Line::raw(s.package_note()),
            ]);
            if let Some(scope) = &attempt.scope {
                lines.push(ui::metadata("Tool", &scope.tool));
                lines.push(ui::metadata(
                    "Package",
                    &format!("{} {}", scope.package, scope.version),
                ));
                lines.push(ui::metadata(
                    "Program",
                    &scope.executable.display().to_string(),
                ));
                lines.push(ui::metadata(
                    "Repository",
                    &scope.repository.display().to_string(),
                ));
            }
            lines.push(ui::metadata(
                "Record closed",
                if attempt.explicitly_closed {
                    "Yes; this does not prove installation succeeded"
                } else {
                    "No"
                },
            ));
        }
        if let Some(e) = &self.error {
            lines.push(ui::metadata("Problem", e));
        }
        ui::reader::Reader::new(hits)
            .with_wheel(super::input::Wheel::Tools)
            .report(
                frame,
                area,
                "Installation details",
                lines.into(),
                self.scroll,
                focused,
            );
    }
    pub fn draw(&self, frame: &mut Frame, area: Rect, dry_run: bool, hits: &super::input::Hits) {
        let action = |label, key, code| {
            hits.present(ui::ActionButton {
                label,
                key,
                target: Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            })
        };
        if self.mode == Mode::CloseInputs {
            let labels = if self.close_npm {
                [
                    "Node program",
                    "Command search directories",
                    "npm CLI script",
                    "Global prefix",
                ]
            } else {
                [
                    "Package manager program",
                    "Command search directories",
                    "Homebrew prefix",
                    "",
                ]
            };
            let fields = labels
                .iter()
                .zip(&self.fields)
                .take(self.close_field_count())
                .map(|(a, b)| (*a, b.as_str()))
                .collect::<Vec<_>>();
            ui::field_page(frame,area,&fields,self.focus,hits,|i|Target::ToolInstallControl(i,false),ui::FormActions { cursor: Some(self.fields[self.focus.min(self.close_field_count() - 1)].cursor()),choices:&[],toggles:&[],buttons:&[ui::ActionButton {label:"Review close",key:"Enter",target:Target::ToolInstallControl(4,true)},ui::ActionButton {label:"Change package manager",key:"F4",target:Target::ToolInstallProvider},ui::ActionButton {label:"Back",key:"Esc",target:Target::Back}],feedback:Some(ui::Feedback {text:self.error.as_deref().unwrap_or("The original record is damaged. Choose the package manager and its paths for a fresh check. Nothing is retried."),tone:ui::design::Tone::Attention})});
            return;
        }
        if let Some(preview) = &self.close_preview {
            let r = preview.review();
            let mut lines = vec![
                Line::raw("Close installation record"),
                ui::metadata("Record", r.attempt_id),
                ui::metadata("Program", &r.query.executable.display().to_string()),
                ui::metadata("Arguments", &r.query.arguments.join(" ")),
                ui::metadata("HOME", &r.query.home.display().to_string()),
                ui::metadata(
                    "Search path",
                    &r.query
                        .trusted_search_path
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(":"),
                ),
                Line::raw(r.explanation),
                Line::raw(r.query.warning),
            ];
            if let Some(binding) = &r.query.npm_binding {
                lines.push(ui::metadata("Node", &binding.node.display().to_string()));
                lines.push(ui::metadata(
                    "npm CLI",
                    &binding.npm_cli.display().to_string(),
                ));
                lines.push(ui::metadata(
                    "Prefix",
                    &binding.prefix.display().to_string(),
                ));
            }
            if let Some(prefix) = r.brew_prefix {
                lines.push(ui::metadata(
                    "Homebrew prefix",
                    &prefix.display().to_string(),
                ));
            }
            for args in &r.fresh_probes {
                lines.push(ui::metadata("Fresh probe arguments", &args.join(" ")));
            }
            ui::reader::Reader::new(hits)
                .with_wheel(super::input::Wheel::Tools)
                .review(
                    frame,
                    area,
                    Some("Close installation record"),
                    &lines.into(),
                    ReviewStage::CloseRecord,
                    &self.reader,
                );
            self.approval(dry_run, hits)
                .present_key(hits, "Confirm close");
            action("Cancel", "Esc", KeyCode::Esc);
            return;
        }
        let selected = self.attempts.get(self.selected);
        use super::workspace::{Region, Scope, Workspace};
        let active = Region::from_details(self.details && selected.is_some());
        let workspace = Workspace::new(Scope::InstallAttempts, area, active, selected.is_some());
        workspace.bind(hits);
        if let Some(pane) = workspace.details {
            self.draw_attempt(frame, pane, hits, active == Region::Details);
        }
        if active == Region::Details {
            if selected.is_some_and(|a| a.unresolved) {
                action("Close record", "x", KeyCode::Char('x'));
            }
            action("Back", "Esc", KeyCode::Esc);
            if !workspace.is_split() {
                return;
            }
        }
        let list = if selected.is_some() {
            workspace
                .queue_content(frame, "Installation history")
                .expect("visible queue")
        } else {
            area
        };
        let capacity = ui::design::pair_capacity(list);
        let first = self.viewport.start(
            self.attempts.len(),
            capacity,
            selected.map(|_| self.selected),
        );
        let rows = self
            .attempts
            .iter()
            .enumerate()
            .skip(first)
            .take(capacity)
            .map(|(index, attempt)| ui::design::PairRow {
                identity: index,
                values: [
                    attempt
                        .scope
                        .as_ref()
                        .map_or("Unknown tool", |s| s.tool.as_str()),
                    attempt.summary().status.label(),
                ],
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            ui::design::notice(
                frame,
                area,
                if self.error.is_some() {
                    "History unavailable"
                } else {
                    "No installation history"
                },
                self.error
                    .as_deref()
                    .unwrap_or("Install records appear here after an approved install."),
                if self.error.is_some() {
                    ui::design::Tone::Attention
                } else {
                    ui::design::Tone::Neutral
                },
            );
        } else {
            let right = rows
                .iter()
                .map(|row| row.values[1].chars().count() as u16)
                .max()
                .unwrap_or(0)
                .max("OUTCOME".len() as u16)
                .min((list.width / 2).max(6));
            ui::design::styled_pairs(
                frame,
                list,
                ui::design::PairTable {
                    headers: ["TOOL", "OUTCOME"],
                    rows: &rows,
                    selected: self.selected,
                },
                hits,
                Target::ToolAttemptRow,
                right,
                |index| tone(self.attempts[index].summary().status),
            );
            if active == Region::Queue {
                action("Install record", "Enter", KeyCode::Enter);
            }
            if selected.is_some_and(|a| a.unresolved) {
                action("Close record", "x", KeyCode::Char('x'));
            }
        }
        if active == Region::Queue && self.next.is_some() {
            action("Load older", "F3", KeyCode::F(3));
        }
        action("Refresh history", "F5", KeyCode::F(5));
        action("Back", "Esc", KeyCode::Esc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_install_status_has_an_explicit_tone() {
        for (status, expected) in [
            (install::Status::Unresolved, Tone::Attention),
            (install::Status::ExplicitlyClosed, Tone::Neutral),
            (install::Status::NoOp, Tone::Success),
            (install::Status::ExactReported, Tone::Success),
            (install::Status::CurrentReported, Tone::Success),
            (install::Status::ProcessFailed, Tone::Error),
            (install::Status::ProcessUnavailable, Tone::Error),
            (install::Status::ProcessUnverified, Tone::Attention),
            (install::Status::DeadlineElapsed, Tone::Attention),
            (install::Status::PackageAbsent, Tone::Error),
            (install::Status::PackageConflict, Tone::Error),
            (install::Status::PackageUnavailable, Tone::Attention),
            (install::Status::OutcomeUnavailable, Tone::Attention),
        ] {
            assert_eq!(tone(status), expected, "{:?}", status.label());
        }
    }
}
