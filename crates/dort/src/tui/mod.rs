#[cfg(test)]
#[path = "tests/action_keys.rs"]
mod action_keys_tests;
mod actions;
#[cfg(test)]
#[path = "tests/adoption_defaults.rs"]
mod adoption_defaults_tests;
mod app;
pub(crate) mod appearance;
#[cfg(test)]
#[path = "tests/appearance.rs"]
mod appearance_tests;
#[cfg(test)]
#[path = "tests/batch.rs"]
mod batch_tests;
mod batch_ui;
#[cfg(test)]
#[path = "tests/calm_controls.rs"]
mod calm_controls_tests;
mod choice;
mod compare;
mod components;
mod configuration;
#[cfg(test)]
#[path = "tests/consistency.rs"]
mod consistency_tests;
mod context;
#[cfg(test)]
#[path = "tests/convert.rs"]
mod convert_tests;
#[cfg(test)]
#[path = "tests/declaration_changes.rs"]
mod declaration_changes_tests;
mod declared_tools;
#[cfg(test)]
#[path = "tests/declared_workflow.rs"]
mod declared_workflow_tests;
#[cfg(test)]
#[path = "tests/design_system.rs"]
mod design_system_tests;
#[cfg(test)]
#[path = "tests/design.rs"]
mod design_tests;
#[cfg(test)]
#[path = "tests/direct_input.rs"]
mod direct_input_tests;
mod discover_content;
#[cfg(test)]
#[path = "tests/discover.rs"]
mod discover_tests;
mod discovery_tree;
mod events;
mod external_tools;
mod files;
mod forms;
mod full_check;
mod generated;
#[cfg(test)]
#[path = "tests/generated.rs"]
mod generated_tests;
mod git;
#[cfg(test)]
#[path = "tests/git.rs"]
mod git_tests;
mod help;
#[cfg(test)]
#[path = "tests/help.rs"]
mod help_tests;
#[cfg(test)]
#[path = "tests/action_hints.rs"]
mod hints;
#[cfg(test)]
#[path = "tests/hints.rs"]
mod hints_tests;
mod host_values;
#[cfg(test)]
#[path = "tests/ignore.rs"]
mod ignore_tests;
mod ignored;
mod input;
mod installed_tools;
#[cfg(test)]
#[path = "tests/installed_tools.rs"]
mod installed_tools_tests;
#[cfg(test)]
#[path = "tests/interaction.rs"]
mod interaction_tests;
mod inventory;
mod line_edit;
mod local_inputs;
mod local_paths;
mod more;
mod navigation;
#[cfg(test)]
#[path = "tests/navigation.rs"]
mod navigation_tests;
mod observations;
mod path_fields;
mod path_picker;
#[cfg(test)]
#[path = "tests/picker.rs"]
mod picker_tests;
mod pickers;
mod profiles;
mod recovery;
#[cfg(test)]
#[path = "tests/recovery.rs"]
mod recovery_tests;
#[cfg(test)]
#[path = "tests/responsiveness.rs"]
mod responsiveness_tests;
mod review;
mod scripts;
mod secrets;
mod shell;
mod startup;
mod surface;
#[cfg(test)]
#[path = "tests/task_surface.rs"]
mod task_surface_tests;
mod task_surfaces;
mod template_buffer;
mod template_editor;
mod template_syntax;
mod templates;
#[cfg(test)]
mod tests;
mod tool_declaration;
#[cfg(test)]
#[path = "tests/tool_declaration.rs"]
mod tool_declaration_tests;
mod tools;
mod tools_install;
#[cfg(test)]
#[path = "tests/tools_install.rs"]
mod tools_install_tests;
#[cfg(test)]
#[path = "tests/tools_provider_fixture.rs"]
mod tools_provider_fixture;
#[cfg(test)]
#[path = "tests/tools.rs"]
mod tools_tests;
#[cfg(test)]
#[path = "tests/tools_ux.rs"]
mod tools_ux_tests;
mod tree;
mod views;
mod visibility;
mod workbench;
#[cfg(test)]
#[path = "tests/workflow.rs"]
mod workflow_tests;
mod workspace;

use actions::{Output, Task};
use app::App;
use dort_core::{Error, Result, context::HostContext};
use events::Worker;
use external_tools::{Programs, Tool};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyEventKind},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = ratatui::crossterm::execute!(
            std::io::stdout(),
            event::DisableMouseCapture,
            event::DisableBracketedPaste
        );
        ratatui::restore();
    }
}
fn terminal_error(source: std::io::Error) -> Error {
    Error::Io {
        operation: "run interactive terminal",
        path: PathBuf::from("<terminal>"),
        source,
    }
}
pub fn run(
    host: HostContext,
    repository: Option<PathBuf>,
    dry_run: bool,
    launch_directory: PathBuf,
    git: std::result::Result<PathBuf, String>,
    appearance: appearance::Appearance,
    reduced_motion: bool,
) -> Result<()> {
    let mut app = App::new(dry_run);
    app.appearance = appearance;
    app.reduced_motion = reduced_motion;
    if repository.is_some() {
        app.origin = "--repo override";
    }
    app.repository =
        repository.map(|root| crate::services::resolve_root(&root, &launch_directory, &host.home));
    app.launch_directory = launch_directory;
    app.home = host.home.clone();
    app.git = git;
    app.external_programs = Programs {
        lazygit: crate::environment::resolve_executable(Tool::Lazygit.command()),
        yazi: crate::environment::resolve_executable(Tool::Yazi.command()),
    };
    std::thread::scope(|scope| {
        terminal_session(|terminal, worker| run_loop(terminal, &host, app, worker, scope))
    })
}
fn terminal_session(
    action: impl FnOnce(&mut DefaultTerminal, &mut Option<Worker>) -> Result<()>,
) -> Result<()> {
    let mut worker = None;
    let guard = TerminalGuard;
    let mut terminal = ratatui::try_init().map_err(terminal_error)?;
    ratatui::crossterm::execute!(std::io::stdout(), event::EnableMouseCapture)
        .map_err(terminal_error)?;
    let result = action(&mut terminal, &mut worker);
    drop(guard);
    drop(worker);
    result
}
/// The text an external editor may change: the focused template draft only.
fn template_draft_text(app: &App) -> Option<String> {
    match app.shell.overlay {
        Some(shell::Overlay::Form(shell::Form::TemplateFile)) => app
            .shell
            .template_file
            .as_ref()
            .and_then(|screen| screen.draft())
            .map(|draft| draft.text().to_owned()),
        Some(shell::Overlay::Form(shell::Form::Generated)) => app
            .shell
            .generated
            .as_ref()
            .map(|draft| draft.template.text().to_owned()),
        _ => None,
    }
}
fn edit_template(terminal: &mut DefaultTerminal, paste_enabled: bool, app: &mut App) -> Result<()> {
    let Some(text) = template_draft_text(app) else {
        return Ok(());
    };
    let prepare = || {
        let mut edit = template_editor::Edit::prepare(&text)?;
        let terminal = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .and_then(|file| edit.attach_tty(&file).map(|()| file))
            .map_err(|_| {
                Error::Invalid(
                    "Could not open the terminal for the editor. Use the Template field instead."
                        .into(),
                )
            })?;
        Ok((edit, terminal))
    };
    let (edit, editor_tty) = match prepare() {
        Ok(prepared) => prepared,
        Err(error) => {
            app.finish_template_edit(Err(error));
            return Ok(());
        }
    };
    let result = suspend_for_foreground(terminal, paste_enabled, &editor_tty, || edit.run())?;
    app.finish_template_edit(result);
    Ok(())
}

fn suspend_for_foreground<T>(
    terminal: &mut DefaultTerminal,
    paste_enabled: bool,
    tty_file: &std::fs::File,
    run: impl FnOnce() -> Result<T>,
) -> Result<Result<T>> {
    use ratatui::crossterm::{cursor, execute, terminal as tty};
    let _signals = template_editor::ForegroundSignals::retain_parent().map_err(terminal_error)?;
    let suspend = execute!(
        std::io::stdout(),
        event::DisableMouseCapture,
        event::DisableBracketedPaste,
        cursor::Show
    )
    .and_then(|()| ratatui::try_restore())
    .and_then(|()| rustix::termios::tcgetattr(tty_file).map_err(Into::into));
    let result = match suspend {
        Ok(cooked) => {
            let result = run();
            if rustix::termios::tcgetpgrp(tty_file).map_err(|error| terminal_error(error.into()))?
                != rustix::process::getpgrp()
            {
                return Err(Error::Invalid(
                    "Dort could not reclaim the foreground terminal.".into(),
                ));
            }
            rustix::termios::tcsetattr(tty_file, rustix::termios::OptionalActions::Now, &cooked)
                .map_err(|error| terminal_error(error.into()))?;
            result
        }
        Err(error) => Err(terminal_error(error)),
    };
    tty::enable_raw_mode().map_err(terminal_error)?;
    execute!(
        std::io::stdout(),
        tty::LeaveAlternateScreen,
        tty::EnterAlternateScreen,
        tty::Clear(tty::ClearType::All),
        event::EnableMouseCapture
    )
    .map_err(terminal_error)?;
    if paste_enabled {
        execute!(std::io::stdout(), event::EnableBracketedPaste).map_err(terminal_error)?;
    }
    *terminal = DefaultTerminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))
        .map_err(terminal_error)?;
    Ok(result)
}
fn edit_secret(
    terminal: &mut DefaultTerminal,
    paste_enabled: bool,
    host: &HostContext,
    repository: PathBuf,
    id: String,
    app: &mut App,
) -> Result<()> {
    let prepared = (|| {
        dort_core::secrets::editable_entry(host, &repository, &id)?;
        let mut command = crate::services::secrets::editor()?;
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .and_then(|file| {
                crate::services::secrets::attach_tty(&mut command, &file).map(|()| file)
            })
            .map_err(|_| Error::Invalid("Could not open the editor terminal.".into()))?;
        Ok((tty, command))
    })();
    let result = match prepared {
        Ok((tty, mut command)) => suspend_for_foreground(terminal, paste_enabled, &tty, || {
            eprintln!("{}", crate::services::secrets::EDITOR_NOTICE);
            dort_core::secrets::PreparedSecretEdit::prepare(host, &repository, &id, &mut command)
        })?,
        Err(error) => Err(error),
    };
    app.finish_secret_edit(result);
    Ok(())
}

fn run_loop<'s>(
    terminal: &mut DefaultTerminal,
    host: &HostContext,
    mut app: App,
    worker: &mut Option<Worker>,
    scope: &'s std::thread::Scope<'s, '_>,
) -> Result<()> {
    app.begin_startup_read();
    let mut startup: Option<std::sync::mpsc::Receiver<startup::Update>> = None;
    let mut queued = None;
    let mut deferred_event = None;
    let mut dirty = true;
    let animation_clock = Instant::now();
    let declaration_interval = Duration::from_secs(2);
    let mut next_declaration_poll = animation_clock + declaration_interval;
    let mut accept_declaration_poll = false;
    let mut last_size = None;
    let mut bracketed_paste = false;
    loop {
        if app.should_quit() {
            return Ok(());
        }
        let size = terminal.size().map_err(terminal_error)?;
        if last_size != Some(size) {
            dirty = true;
            last_size = Some(size);
            app.resize(size.width, size.height);
        }
        if let Some(updates) = &startup {
            while app.startup_pending() {
                match updates.try_recv() {
                    Ok(update) => {
                        app.accept_startup(update);
                        dirty = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        return Err(Error::Invalid(
                            "Could not finish reading the repository.".into(),
                        ));
                    }
                }
            }
        }
        discover_content::sync(&mut app, size.width, size.height);
        app.sync_git_preview();
        if let Some(active) = worker.as_mut() {
            let events = active.drain();
            if !events.is_empty() {
                dirty = true;
                apply_events(&mut app, events);
            }
            if active.finished() {
                let joined = active.join();
                let remaining = active.drain();
                if !remaining.is_empty() {
                    apply_events(&mut app, remaining);
                }
                let output = joined.map_err(|_| {
                    Error::Invalid(
                        "A background task failed. Check Recovery before writing.".into(),
                    )
                })?;
                *worker = None;
                let accept_poll = std::mem::take(&mut accept_declaration_poll);
                match output {
                    Ok(Output::DeclarationsUnchanged) => {}
                    Ok(Output::DeclarationsReloaded(previous, data)) => {
                        if accept_poll && queued.is_none() && deferred_event.is_none() {
                            dirty |= app.accept_declaration_reload(&previous, *data);
                        }
                    }
                    Err(error) if app.exit_requested() => return Err(error),
                    other => {
                        dirty = true;
                        if let Some(task) = app.complete_task(other) {
                            queued = Some(task);
                        }
                    }
                }
            }
        }
        if app.should_quit() {
            return Ok(());
        }
        if worker.is_none()
            && queued
                .as_ref()
                .is_some_and(|task| !waits_for_startup(&app, task))
            && let Some(task) = queued.take()
        {
            if needs_terminal(&task) {
                app.invalidate_discovery_for_write(&task);
                let result = match std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open("/dev/tty")
                {
                    Ok(tty) => suspend_for_foreground(terminal, bracketed_paste, &tty, || {
                        actions::perform_scoped(task, host, app.repository.clone(), &[], |_| Ok(()))
                    })?,
                    Err(error) => Err(terminal_error(error)),
                };
                if let Some(next) = app.complete_task(result) {
                    queued = Some(next);
                }
            } else {
                launch(task, host, &mut app, worker)?;
            }
            dirty = true;
        }
        discover_content::sync(&mut app, size.width, size.height);
        if worker.is_none()
            && queued.is_none()
            && !app.loading_repository()
            && let Some(task) = app
                .next_startup_page()
                .or_else(|| compare::next(&mut app))
                .or_else(|| discovery_tree::next(&app))
                .or_else(|| discover_content::next(&mut app))
                .or_else(|| templates::next(&mut app))
                .or_else(|| app.next_git_preview())
        {
            launch(task, host, &mut app, worker)?;
            dirty = true;
        }
        dirty |= app.motion.update(
            animation_clock.elapsed(),
            app.is_busy() && app.help.is_none() && size.width >= 48 && size.height >= 14,
            app.reduced_motion,
            app.appearance.ascii(),
        );
        if dirty {
            terminal
                .draw(|frame| {
                    // Normalize against the frame actually rendered, not only queued
                    // resize events: a visible below-floor frame must clear all consent.
                    let area = frame.area();
                    app.resize(area.width, area.height);
                    views::draw(frame, &app);
                })
                .map_err(terminal_error)?;
            dirty = false;
        }
        if worker.is_none()
            && queued.is_none()
            && let Some(task) = app.next_event_copies()
        {
            launch(task, host, &mut app, worker)?;
        }
        if worker.is_none()
            && queued.is_none()
            && deferred_event.is_none()
            && Instant::now() >= next_declaration_poll
            && let Some(task) = app.poll_declarations()
        {
            launch(task, host, &mut app, worker)?;
            next_declaration_poll = Instant::now() + declaration_interval;
            accept_declaration_poll = true;
        }
        if startup.is_none() {
            startup =
                Some(startup::start(scope, host, app.repository.clone()).map_err(terminal_error)?);
        }
        // Coalesce a bounded burst before preparing the next passive view/read.
        for index in 0..64 {
            let generated_flow = matches!(
                app.shell.overlay,
                Some(shell::Overlay::Form(
                    shell::Form::Generated | shell::Form::LocalInputs | shell::Form::TemplateFile
                ))
            );
            let generated_flow =
                generated_flow || app.entering_secret_input() || app.entering_script_input();
            if generated_flow != bracketed_paste {
                if generated_flow {
                    ratatui::crossterm::execute!(std::io::stdout(), event::EnableBracketedPaste)
                } else {
                    ratatui::crossterm::execute!(std::io::stdout(), event::DisableBracketedPaste)
                }
                .map_err(terminal_error)?;
                bracketed_paste = generated_flow;
            }
            let timeout = if index != 0 {
                Duration::ZERO
            } else if worker.is_some() || app.startup_pending() {
                Duration::from_millis(10)
            } else {
                Duration::from_millis(50)
            };
            let incoming = if index == 0
                && let Some(incoming) = deferred_event.take()
            {
                incoming
            } else {
                if !event::poll(timeout).map_err(terminal_error)? {
                    break;
                }
                event::read().map_err(terminal_error)?
            };
            dirty = true;
            // More consumes the current frame's typed controls. After a coalesced edit/
            // selection, draw that state first; never reuse a previous scope's actions.
            if index > 0
                && matches!(&incoming, Event::Key(key) if key.kind == KeyEventKind::Press && key.code == event::KeyCode::F(2))
            {
                deferred_event = Some(incoming);
                break;
            }
            match incoming {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let size = terminal.size().map_err(terminal_error)?;
                    if let Some(task) = app.key(key, size.width, size.height) {
                        dispatch(task, host, &mut app, worker, &mut queued)?;
                    }
                }
                Event::Mouse(mouse) => {
                    let size = terminal.size().map_err(terminal_error)?;
                    if let Some(task) = app.mouse(mouse, size.width, size.height) {
                        dispatch(task, host, &mut app, worker, &mut queued)?;
                    }
                }
                Event::Paste(text) if bracketed_paste => {
                    let size = terminal.size().map_err(terminal_error)?;
                    if app.entering_script_input() {
                        if let Some(page) = app.scripts_page() {
                            page.paste(&text);
                        }
                    } else if app.entering_secret_input() {
                        app.paste_secret_input(&text);
                    } else if !app.paste_resolution(&text) {
                        app.paste_generated(&text, size.width, size.height);
                    }
                }
                Event::Resize(width, height) => app.resize(width, height),
                _ => (),
            }
            accept_declaration_poll &= app.can_reload_declarations();
            if let Some((root, id)) = app.open_secret_editor.take() {
                edit_secret(terminal, bracketed_paste, host, root, id, &mut app)?;
                break;
            }
            if std::mem::take(&mut app.shell.open_template_editor) {
                edit_template(terminal, bracketed_paste, &mut app)?;
                break;
            }
            if let Some(launch) = app.external_launch.take() {
                app.invalidate_discovery();
                let task = match launch.run(terminal, bracketed_paste)? {
                    Ok(status) => {
                        if !status.success() {
                            app.error = Some(launch.tool.stopped(status));
                        }
                        match launch.tool {
                            Tool::Lazygit if status.success() => app.git_task(),
                            Tool::Lazygit => {
                                app.git_view.scope_changed();
                                None
                            }
                            Tool::Yazi => Some(Task::Refresh),
                        }
                    }
                    Err(error) => {
                        app.error = Some(error.to_string());
                        None
                    }
                };
                if let Some(task) = task {
                    dispatch(task, host, &mut app, worker, &mut queued)?;
                }
                break;
            }
            if app.should_quit() {
                break;
            }
        }
    }
}
fn apply_events(app: &mut App, events: Vec<task_surfaces::LogEntry>) {
    let Some(latest) = events.last() else {
        return;
    };
    let label = components::inline(&latest.label);
    let status = match latest.progress {
        Some(dort_core::adoption::StepProgress { position, total }) if total > 1 => {
            format!("{label} · {position} of {total}")
        }
        _ => label,
    };
    if let Some(activity) = &mut app.activity {
        for entry in events {
            activity.record(entry);
        }
    }
    if !app.exit_requested() {
        app.status = components::StatusText::chrome(status);
    }
}
fn waits_for_startup(app: &App, task: &Task) -> bool {
    if matches!(task, Task::OperationHistory | Task::SearchHistory(..)) {
        return false;
    }
    app.loading_repository()
        || (app.startup_pending()
            && (writes(task)
                || matches!(
                    task,
                    Task::Select(_) | Task::Refresh | Task::RefreshMappings(_) | Task::History
                )))
}

fn dispatch(
    task: Task,
    host: &HostContext,
    app: &mut App,
    worker: &mut Option<Worker>,
    queued: &mut Option<Task>,
) -> Result<()> {
    if worker.is_some() || waits_for_startup(app, &task) || needs_terminal(&task) {
        app.start(writes(&task));
        *queued = Some(task);
        Ok(())
    } else {
        launch(task, host, app, worker)
    }
}
fn needs_terminal(task: &Task) -> bool {
    matches!(task, Task::Execute(approved) if approved.needs_terminal())
}
fn writes(task: &Task) -> bool {
    match task {
        Task::Execute(actions::Approved::FullCheck(_)) => false,
        Task::Execute(actions::Approved::Scripts(p)) if p.check_only() => false,
        Task::Execute(_)
        | Task::ExportScriptOutput(..)
        | Task::ToolClose(_)
        | Task::ToolsInstallMissing(_)
        | Task::ToolsSettingsSave {
            preview_only: false,
            ..
        } => true,
        _ => false,
    }
}

fn launch(
    task: Task,
    host: &HostContext,
    app: &mut App,
    worker: &mut Option<Worker>,
) -> Result<()> {
    if matches!(
        task,
        Task::DiscoverContent(_)
            | Task::DriftDiff(_)
            | Task::EventCopies(_)
            | Task::DiscoveryTree(_)
            | Task::GitPreview(_)
            | Task::PreviewTemplate(..)
            | Task::PollDeclarations(_)
    ) {
        debug_assert!(worker.is_none());
        *worker = Some(
            Worker::start(task, host.clone(), app.repository.clone()).map_err(terminal_error)?,
        );
        return Ok(());
    }
    let writing = writes(&task);
    if writing {
        app.invalidate_discovery_for_write(&task);
    }
    let refreshing = matches!(task, Task::Refresh | Task::RefreshMappings(_));
    let completed = refreshing && app.status.starts_with("Completed.");
    let activity = task_surfaces::Activity::for_task(&task, app);
    if !refreshing {
        app.result.visible = false;
    }
    debug_assert!(worker.is_none(), "only one owned worker at a time");
    *worker =
        Some(Worker::start(task, host.clone(), app.repository.clone()).map_err(terminal_error)?);
    app.activity = Some(activity);
    app.start(writing);
    if completed {
        app.status = "Completed. Refreshing...".into();
    }
    Ok(())
}
