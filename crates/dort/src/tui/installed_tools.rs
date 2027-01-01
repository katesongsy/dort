//! One current installed-package inventory and an independently reviewed declaration draft.
use super::input::Hits;
use super::{actions::Task, components as ui, input::Target, line_edit::LineEdit};
use crate::services::installed_tools as discovery;
use dort_core::model::Tool;
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    text::Line,
};
use ui::reader::{ReviewScroll, ReviewStage};
#[derive(Default)]
pub struct State {
    pub waiting: bool,
    pub preview: Option<discovery::Preview>,
    pub current: Option<discovery::Current>,
    pub selected: usize,
    viewport: super::navigation::ListViewport,
    pub details: bool,
    pub searching: bool,
    pub filter: LineEdit,
    pub error: Option<String>,
    scroll: u16,
    pub reader: ReviewScroll,
}
impl State {
    fn approval(&self, dry_run: bool, hits: &Hits) -> ui::approval::Approval {
        ui::approval::Approval::review(
            hits,
            ReviewStage::InstalledInspect,
            dry_run,
            self.preview.as_ref().is_none_or(|p| p.is_empty()),
        )
    }
    pub fn clear_review(&mut self) {
        self.waiting = false;
        self.preview = None;
    }
    pub fn completed(&mut self, current: discovery::Current) {
        self.current = Some(current);
        self.viewport = Default::default();
        self.selected = 0;
        self.details = false;
        self.error = None;
        self.scroll = 0;
    }
    pub fn invalidate_bound_npm(&mut self, repository: Option<&std::path::Path>, force: bool) {
        let Some(current) = &mut self.current else {
            return;
        };
        let manifest = repository.map(|root| root.join("dort.toml"));
        let old_len = current.reports.len();
        current.reports.retain(|report| {
            report.provider.description.query != dort_core::tools::inspection::Query::NpmGlobals
                || (!force
                    && (report.provider.description.npm_binding.is_none()
                        || report.manifest == manifest))
        });
        if current.reports.len() != old_len {
            current
                .unavailable
                .retain(|r| r.provider != dort_core::tools::inspection::Query::NpmGlobals);
            current.unavailable.push(discovery::Unavailable {
                provider: dort_core::tools::inspection::Query::NpmGlobals,
                reason: "The npm settings changed since the last check. Choose Check installed to see packages for the new settings.".into(),
            });
            self.clear_review();
            self.details = false;
            self.selected = 0;
            self.viewport = Default::default();
        }
    }
    pub fn rows(&self) -> Vec<(usize, usize)> {
        let Some(current) = &self.current else {
            return vec![];
        };
        if self.filter.is_empty() {
            return current.rows().collect();
        }
        let filter = self.filter.to_lowercase();
        current
            .rows()
            .filter(|&row| {
                current
                    .package(row)
                    .is_some_and(|(_, p)| p.package.to_lowercase().contains(&filter))
            })
            .collect()
    }
    pub fn seed(&self, declarations: &[Tool]) -> dort_core::Result<discovery::Seed> {
        let row = self.rows().get(self.selected).copied().ok_or_else(|| {
            dort_core::Error::Invalid("Select an installed package first.".into())
        })?;
        self.current.as_ref().unwrap().seed(row, declarations)
    }
    pub fn key(&mut self, key: KeyEvent, dry_run: bool, hits: &Hits) -> Option<Task> {
        if self.error.is_some() {
            if matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                self.error = None;
            }
            return None;
        }
        if self.searching {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.searching = false,
                _ => {
                    self.filter.key(key);
                    self.selected = 0;
                }
            }
            return None;
        }
        if self.preview.is_some() {
            match key.code {
                KeyCode::Esc => {
                    hits.invalidate_review();
                    self.clear_review();
                }
                _ if self.approval(dry_run, hits).accepts(key) => {
                    self.current = None;
                    return self
                        .preview
                        .take()
                        .map(|p| Task::ToolsInstalledInspect(p.approve()));
                }
                _ => self
                    .reader
                    .key(hits, ReviewStage::InstalledInspect, key.code),
            }
            return None;
        }
        if self.details {
            match key.code {
                KeyCode::Esc => self.close_details(),
                _ => self.scroll(key.code, hits.page_rows()),
            }
            return None;
        }
        let n = self.rows().len();
        if n == 0 {
            self.scroll(key.code, hits.page_rows());
        }
        self.selected = self.selected.min(n.saturating_sub(1));
        match key.code {
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Delete => {
                self.filter.clear();
                self.selected = 0;
            }
            KeyCode::Enter if n > 0 => {
                self.details = true;
                self.scroll = 0;
            }
            KeyCode::Down | KeyCode::PageDown => {
                self.selected = (self.selected
                    + if key.code == KeyCode::Down {
                        1
                    } else {
                        self.viewport.page()
                    })
                .min(n.saturating_sub(1))
            }
            KeyCode::Up | KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(if key.code == KeyCode::Up {
                    1
                } else {
                    self.viewport.page()
                })
            }
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = n.saturating_sub(1),
            _ => (),
        }
        None
    }
    pub(super) fn close_details(&mut self) {
        self.details = false;
        self.scroll = 0;
    }
    fn scroll(&mut self, code: KeyCode, page_rows: u16) {
        ui::reader::ScrollKeys::new(1, page_rows).apply(&mut self.scroll, code);
    }
    pub(in crate::tui) fn wheel_scroll(&mut self, code: KeyCode) {
        ui::reader::ScrollKeys::new(2, 2).apply(&mut self.scroll, code);
    }
    fn draw_package(
        &self,
        frame: &mut Frame,
        area: Rect,
        row: (usize, usize),
        hits: &super::input::Hits,
        focused: bool,
        declarations: &[Tool],
    ) {
        let Some((scope, package)) = self.current.as_ref().and_then(|c| c.package(row)) else {
            return;
        };
        let mut lines = vec![
            ui::metadata("Package", &package.package),
            ui::metadata("Version", &package.version),
            ui::metadata("Package manager", discovery::label(scope.query)),
            ui::metadata("Reported by", &scope.executable.display().to_string()),
            Line::raw(
                "From the last check. Packages may change; a package does not prove its command works.",
            ),
        ];
        let declared = discovery::declared_as(scope, package, declarations).collect::<Vec<_>>();
        if !declared.is_empty() {
            lines.insert(1, ui::metadata("Declared as", &declared.join(", ")));
        }
        if let Some(prefix) = &scope.npm_global_prefix {
            lines.push(ui::metadata(
                "Install location",
                &prefix.display().to_string(),
            ));
        }
        if let Some(npm) = &scope.npm_binding {
            lines.push(ui::metadata("Node", &npm.node.display().to_string()));
            lines.push(ui::metadata(
                "Install location",
                &npm.prefix.display().to_string(),
            ));
        }
        ui::reader::Reader::new(hits)
            .with_wheel(super::input::Wheel::Tools)
            .report(
                frame,
                area,
                "Installed package",
                lines.into(),
                self.scroll,
                focused,
            );
    }
    pub fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        dry_run: bool,
        hits: &Hits,
        declarations: &[Tool],
    ) {
        let action = |label, key, code| {
            hits.present(ui::ActionButton {
                label,
                key,
                target: Target::Key(KeyEvent::new(code, KeyModifiers::NONE)),
            })
        };
        if let Some(preview) = &self.preview {
            let review = preview.review();
            let mut lines = vec![Line::raw("Check packages with these package managers:")];
            for query in &review.inspections {
                lines.push(ui::metadata(
                    "Package manager",
                    discovery::label(query.provider.query),
                ));
                lines.push(ui::metadata(
                    "Program",
                    &query.provider.executable.display().to_string(),
                ));
                if let Some(probe) = query.prefix_probe {
                    lines.push(ui::metadata(
                        "Global location query",
                        &probe.arguments.join(" "),
                    ));
                    lines.push(Line::raw("PATH-only npm inventory. This is not a selected install location for declared packages."));
                }
                lines.push(ui::metadata(
                    "Arguments",
                    &query.provider.arguments.join(" "),
                ));
                lines.push(ui::metadata(
                    "HOME",
                    &query.provider.home.display().to_string(),
                ));
                lines.push(ui::metadata(
                    "Command paths",
                    &query
                        .provider
                        .trusted_search_path
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(":"),
                ));
                if let Some(npm) = &query.provider.npm_binding {
                    lines.push(ui::metadata("npm CLI", &npm.npm_cli.display().to_string()));
                    lines.push(ui::metadata(
                        "Install location",
                        &npm.prefix.display().to_string(),
                    ));
                }
            }
            for issue in review.unavailable {
                lines.push(ui::metadata(
                    discovery::label(issue.provider),
                    &issue.reason,
                ));
            }
            let top = if preview.is_empty() {
                0
            } else {
                3.min(area.height)
            };
            if top > 0 {
                ui::chrome_prose(
                    frame,
                    Rect::new(area.x, area.y, area.width, top),
                    "Checks can run package-manager configuration and plugins, and change caches. No packages are installed.",
                    ui::warning(),
                );
            }
            ui::reader::Reader::new(hits)
                .with_wheel(super::input::Wheel::Tools)
                .review(
                    frame,
                    Rect::new(
                        area.x,
                        area.y + top,
                        area.width,
                        area.height.saturating_sub(top),
                    ),
                    Some("Inspect installed tools"),
                    &lines.into(),
                    ReviewStage::InstalledInspect,
                    &self.reader,
                );
            self.approval(dry_run, hits)
                .present_key(hits, "Check installed");
            action("Back", "Esc", KeyCode::Esc);
            return;
        }
        if let Some(error) = &self.error {
            ui::design::notice(
                frame,
                area,
                "Could not read tools from the manifest",
                error,
                ui::design::Tone::Attention,
            );
            ui::done(hits);
            return;
        }
        let rows = self.rows();
        let selected = rows.get(self.selected).copied();
        let status = u16::from(self.current.is_some()).min(area.height);
        if let Some(current) = &self.current {
            let unavailable = current.reports.iter().filter(|r| !r.available()).count();
            let count = current.rows().count();
            let note = format!(
                "Last check: {count} package{}.{}",
                if count == 1 { "" } else { "s" },
                if unavailable == 0 {
                    String::new()
                } else {
                    format!(" {unavailable} checks unavailable.")
                }
            );
            ui::chrome_prose(
                frame,
                Rect::new(area.x, area.y, area.width, status),
                &note,
                ui::muted(),
            );
        }
        let filter_height = area.height.saturating_sub(status).min(1);
        ui::design::filter_cursor(
            frame,
            Rect::new(area.x, area.y + status, area.width, filter_height),
            "Filter",
            &self.filter,
            (self.searching).then(|| self.filter.cursor()),
        );
        let body = Rect::new(
            area.x,
            area.y + status + filter_height,
            area.width,
            area.height.saturating_sub(status + filter_height),
        );
        if rows.is_empty() {
            let mut lines = vec![Line::raw(if !self.filter.is_empty() {
                "No packages match this filter. Press Delete to clear it."
            } else if self.current.as_ref().is_some_and(|c| c.available()) {
                "The checked package managers reported no installed packages. Check Tools / Settings if you expected packages in another location."
            } else if self.current.is_some() {
                "Dort could not list packages from every package manager. Review the reasons below, then choose Check installed again."
            } else {
                "Installed packages have not been checked. Choose Check installed."
            })];
            if let Some(current) = &self.current {
                for report in &current.reports {
                    if let dort_core::tools::inspection::Observation::Unavailable { reason } =
                        &report.provider.observation
                    {
                        lines.push(ui::metadata(
                            discovery::label(report.provider.description.query),
                            &reason.to_string(),
                        ));
                    }
                }
                if current.reports.is_empty() {
                    for issue in &current.unavailable {
                        lines.push(ui::metadata(
                            discovery::label(issue.provider),
                            &issue.reason,
                        ));
                    }
                }
            }
            ui::reader::Reader::new(hits)
                .with_wheel(super::input::Wheel::Tools)
                .report(
                    frame,
                    body,
                    "Installed packages",
                    lines.into(),
                    self.scroll,
                    false,
                );
        } else {
            use super::workspace::{Region, Scope, Workspace};
            let active = Region::from_details(self.details && !self.searching);
            let workspace = Workspace::new(Scope::InstalledTools, body, active, true);
            workspace.bind(hits);
            if let (Some(pane), Some(row)) = (workspace.details, selected) {
                self.draw_package(
                    frame,
                    pane,
                    row,
                    hits,
                    active == Region::Details,
                    declarations,
                );
            }
            if active == Region::Details {
                action("Add declaration", "a", KeyCode::Char('a'));
                action("Back", "Esc", KeyCode::Esc);
                if !workspace.is_split() {
                    return;
                }
            }
            let list = workspace
                .queue_content(frame, "Installed packages")
                .expect("visible queue");
            let capacity = ui::design::pair_capacity(list);
            let version_status_width = (list.width / 3).clamp(20, 24).min(list.width);
            let first = self
                .viewport
                .start(rows.len(), capacity, selected.map(|_| self.selected));
            let values: Vec<_> = rows
                .iter()
                .enumerate()
                .skip(first)
                .take(capacity)
                .filter_map(|(identity, row)| {
                    self.current.as_ref()?.package(*row).map(|(scope, p)| {
                        let declared = discovery::declared_as(scope, p, declarations)
                            .next()
                            .is_some();
                        (
                            identity,
                            format!(
                                "{} ({})",
                                p.package,
                                scope
                                    .npm_binding
                                    .as_ref()
                                    .map(|b| format!("npm: {}", b.prefix.display()))
                                    .unwrap_or_else(|| discovery::label(scope.query).into())
                            ),
                            if declared {
                                let status = " (Declared)";
                                let version = ui::clip(
                                    &p.version,
                                    version_status_width.saturating_sub(status.len() as u16),
                                );
                                format!("{version}{status}")
                            } else {
                                p.version.clone()
                            },
                            declared,
                        )
                    })
                })
                .collect();
            let pairs = values
                .iter()
                .map(|(identity, name, version, _)| ui::design::PairRow {
                    identity: *identity,
                    values: [name, version],
                })
                .collect::<Vec<_>>();
            ui::design::styled_pairs(
                frame,
                list,
                ui::design::PairTable {
                    headers: ["PACKAGE / MANAGER", "VERSION / STATUS"],
                    rows: &pairs,
                    selected: self.selected,
                },
                hits,
                Target::ToolsRow,
                version_status_width,
                |identity| {
                    if values.get(identity - first).is_some_and(|row| row.3) {
                        ui::design::Tone::Success
                    } else {
                        ui::design::Tone::Neutral
                    }
                },
            );
            if active == Region::Queue {
                action("Package details", "Enter", KeyCode::Enter);
            }
            action("Add declaration", "a", KeyCode::Char('a'));
        }
        action("Check installed", "F5", KeyCode::F(5));
        if self.filter.is_empty() {
            action("Filter packages", "/", KeyCode::Char('/'));
        } else {
            action("Clear filter", "Delete", KeyCode::Delete);
        }
        action("Back", "Esc", KeyCode::Esc);
    }
}
