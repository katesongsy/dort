use super::{click_label, key, render};
use crate::tui::appearance::{HEADING, INK, QUIET, WARNING};
use crate::tui::{
    actions::{Task, perform},
    app::App,
    views,
};
use dort_core::{
    context::HostContext,
    local::RepositoryRegistry,
    platform::{Architecture, Platform},
    state::WriterLock,
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::Modifier,
};
use std::{fs, path::PathBuf};

fn buffer(app: &App, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| views::draw(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

fn locate(buffer: &Buffer, needle: &str) -> (u16, u16) {
    for y in 0..buffer.area.height {
        let row: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        if let Some(byte) = row.find(needle) {
            return (row[..byte].chars().count() as u16, y);
        }
    }
    panic!("missing {needle}");
}

struct Fixture {
    _temp: tempfile::TempDir,
    host: HostContext,
    repo: PathBuf,
    app: App,
}

impl Fixture {
    fn new(manifest: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        let home = root.join("home");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir(&home).unwrap();
        fs::write(repo.join("dort.toml"), manifest).unwrap();
        let host =
            HostContext::new(home, None, None, Platform::Linux, Architecture::X86_64).unwrap();
        RepositoryRegistry::register(&host, &WriterLock::acquire(&host).unwrap(), &repo).unwrap();
        let mut fixture = Self {
            _temp: temp,
            host,
            repo,
            app: App::new(false),
        };
        fixture.run(Task::Refresh);
        fixture.press(KeyCode::Char('f'));
        fixture
    }

    /// Passive reads never mark the app busy; the loop completes them directly.
    fn passive(&mut self, task: Task) {
        let output = perform(task, &self.host, Some(self.repo.clone()), |_| Ok(())).unwrap();
        assert!(self.app.complete_task(Ok(output)).is_none());
    }
    fn run(&mut self, task: Task) {
        self.app.start(matches!(&task, Task::Execute(_)));
        let follow =
            self.app
                .complete_task(perform(task, &self.host, Some(self.repo.clone()), |_| {
                    Ok(())
                }));
        assert!(follow.is_none());
    }

    fn key(&mut self, code: KeyCode) -> Option<Task> {
        self.app.key(key(code), 80, 24)
    }

    fn press(&mut self, code: KeyCode) {
        assert!(self.key(code).is_none());
    }

    fn run_key(&mut self, code: KeyCode) {
        let task = self.key(code).expect("key should start a task");
        self.run(task);
    }

    fn review_source(&mut self) -> Option<Task> {
        self.app.key(
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
            80,
            24,
        )
    }

    fn run_review_source(&mut self) {
        let task = self.review_source().expect("Ctrl-S should open review");
        self.run(task);
    }

    fn screen(&self) -> String {
        render(&self.app, 80, 24)
    }
}

#[test]
fn template_files_inventory_opens_by_click_and_previews_only_the_selected_source() {
    let manifest = "schema=1\n[[files]]\nid='legacy'\nmode='template'\nsource='legacy.txt'\ntarget='~/.legacy'\n\n[[files]]\nid='editor'\nmode='template'\nsource='templates/editor.jinja'\ntarget='~/.editor'\n\n[[files]]\nid='inline'\nmode='template'\ntemplate='inline sample'\ntarget='~/.inline'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/editor.jinja"), "editable-marker").unwrap();
    fs::write(f.repo.join("legacy.txt"), "legacy-marker").unwrap();
    f.run(Task::Refresh);
    f.press(KeyCode::Char('4'));
    let screen = f.screen();
    assert!(
        screen.contains("Template file") && screen.contains("In dort.toml"),
        "{screen}"
    );
    let task = click_label(&mut f.app, 80, 24, "5 Templates").unwrap();
    f.run(task);
    let screen = f.screen();
    assert!(
        screen.lines().any(|row| row.contains("legacy.txt")
            && row.contains(" 1 ")
            && row.contains("Read only")),
        "{screen}"
    );
    assert!(
        screen
            .lines()
            .any(|row| row.contains("templates/editor.jinja")
                && row.contains(" 1 ")
                && row.contains("Editable")),
        "{screen}"
    );
    assert!(!screen.contains("-marker"));
    f.run_key(KeyCode::Enter);
    let screen = f.screen();
    assert!(screen.contains("|legacy-marker|"));
    assert!(!screen.contains("editable-marker") && !screen.contains("Edit template file"));
    f.press(KeyCode::Enter);
    assert!(f.screen().contains("|legacy-marker|"));
    f.press(KeyCode::Esc);
    f.press(KeyCode::Down);
    f.run_key(KeyCode::Enter);
    assert!(f.screen().contains("|editable-marker|"));
}

#[test]
fn template_files_create_checks_folder_and_guards_dirty_draft_and_exact_review() {
    let mut f = Fixture::new("schema=1\n");
    f.run_key(KeyCode::Char('5'));
    f.press(KeyCode::Char('n'));
    f.app.paste_generated("new.jinja", 80, 24);
    f.press(KeyCode::Tab);
    let text = "setting=value\n".repeat(60);
    f.app.paste_generated(&text, 80, 24);
    f.press(KeyCode::Enter);
    assert!(!f.repo.join("templates").exists());
    f.press(KeyCode::Esc);
    assert!(f.screen().contains("Discard unsaved changes?"));
    f.press(KeyCode::Esc);
    assert!(
        f.app
            .key(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                80,
                24
            )
            .is_none()
    );
    assert!(f.screen().contains("Discard your changes and quit Dort?"));
    f.press(KeyCode::Enter);
    f.run_review_source();
    let screen = f.screen();
    assert!(
        screen.contains("Create folder: templates | permissions 0755")
            && screen.contains("Create template file: templates/new.jinja"),
        "{screen}"
    );
    assert!(!f.repo.join("templates").exists());
    let path = f.repo.join("templates/new.jinja");
    assert!(f.screen().contains("Read remaining effects"));
    f.press(KeyCode::Char('y'));
    f.press(KeyCode::Enter);
    assert!(!path.exists());
    assert!(!f.repo.join("templates").exists());
    f.press(KeyCode::End);
    assert!(f.screen().contains("y Create template file"));
    f.run_key(KeyCode::Char('y'));
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}\n"));
    assert!(
        f.screen()
            .contains("Created templates/ with permissions 0755.")
            && f.screen().contains("Created template file.")
    );
    f.press(KeyCode::Esc);
    assert!(f.screen().contains("No template files to show."));
    assert!(!f.screen().contains("templates/new.jinja"));
    let manifest = "schema=1\n[[files]]\nid='new'\nmode='template'\nsource='templates/new.jinja'\ntarget='~/.new'\n";
    fs::write(f.repo.join("dort.toml"), manifest).unwrap();
    f.press(KeyCode::Char('4'));
    f.run_key(KeyCode::Char('5'));
    assert!(f.screen().contains("templates/new.jinja"));
    f.run_key(KeyCode::Enter);
    f.press(KeyCode::Enter);
    f.app.paste_generated("last", 80, 24);
    f.run_review_source();
    f.press(KeyCode::End);
    assert!(f.screen().contains("y Save template file"));
    f.run_key(KeyCode::Char('y'));
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}\nlast"));
    let screen = f.screen();
    assert!(
        screen.contains("Reviewed copy") && screen.contains("Replaced entry"),
        "{screen}"
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
        manifest
    );
}

#[test]
fn template_files_quit_from_a_focused_field_keeps_or_discards_the_draft() {
    let mut f = Fixture::new("schema=1\n");
    f.run_key(KeyCode::Char('5'));
    f.press(KeyCode::Char('n'));
    f.app.paste_generated("new.jinja", 80, 24);
    let quit = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(f.app.key(quit, 80, 24).is_none());
    assert!(f.screen().contains("Discard your changes and quit Dort?"));
    f.press(KeyCode::Esc);
    assert!(f.screen().contains("templates/new.jinja"));
    assert!(f.app.key(quit, 80, 24).is_none());
    f.press(KeyCode::Char('d'));
    assert!(f.app.should_quit());
    assert!(!f.repo.join("templates").exists());
}

#[test]
fn template_files_delete_refuses_referenced_files_and_leaves_read_only_rows_alone() {
    let manifest = "schema=1\n[[files]]\nid='legacy'\nmode='template'\nsource='legacy.txt'\ntarget='~/.legacy'\n\n[[files]]\nid='used'\nmode='template'\nsource='templates/used.jinja'\ntarget='~/.used'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/used.jinja"), "used-marker").unwrap();
    fs::write(f.repo.join("legacy.txt"), "legacy-marker").unwrap();
    f.run_key(KeyCode::Char('5'));
    let screen = f.screen();
    assert!(
        screen
            .lines()
            .any(|row| row.contains("legacy.txt") && row.contains("Read only")),
        "{screen}"
    );
    f.press(KeyCode::Char('d'));
    assert!(
        !f.screen().contains("Delete template file"),
        "read-only rows stay read only"
    );
    f.press(KeyCode::Down);
    assert!(crate::tui::tests::has_action(&f.app, "Delete"));
    f.run_key(KeyCode::Char('d'));
    let screen = f.screen();
    assert!(
        screen.contains("Mappings still use this template file: used (source)"),
        "{screen}"
    );
    assert!(f.repo.join("templates/used.jinja").exists());
}

#[test]
fn template_draft_page_keys_move_the_buffer_cursor_without_changing_text() {
    let mut f = Fixture::new("schema=1\n");
    f.run_key(KeyCode::Char('5'));
    f.press(KeyCode::Char('n'));
    f.app.paste_generated("new.jinja", 80, 24);
    f.press(KeyCode::Tab);
    let text: String = (0..80).map(|i| format!("line-{i:02}\n")).collect();
    f.app.paste_generated(&text, 80, 24);
    let bottom = f.screen();
    assert!(bottom.contains("line-79"));
    f.press(KeyCode::PageUp);
    let previous = f.screen();
    assert_ne!(previous, bottom);
    f.press(KeyCode::PageDown);
    assert_eq!(f.screen(), bottom);
    for (ch, screen) in [('b', previous), ('f', bottom)] {
        let alias = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
        assert!(f.app.key(alias, 80, 24).is_none());
        assert_eq!(f.screen(), screen);
    }
    let Some(Task::ReviewTemplate(_, _, actual)) = f.review_source() else {
        panic!("expected a template review");
    };
    assert_eq!(actual, text);
}

#[test]
fn template_file_draft_edits_through_the_external_editor_and_keeps_the_repository_file() {
    use crate::tui::template_editor::Edit;
    for (w, h) in [(48, 14), (80, 24)] {
        let mut f = Fixture::new("schema=1\n");
        f.run_key(KeyCode::Char('5'));
        f.press(KeyCode::Char('n'));
        f.app.paste_generated("new.jinja", w, h);
        let screen = render(&f.app, w, h);
        assert!(!screen.contains("Editor"), "{w}: {screen}");
        f.press(KeyCode::Tab);
        let label = if w < 80 {
            "F5 Editor"
        } else {
            "F5 Open in editor"
        };
        let screen = render(&f.app, w, h);
        assert!(screen.contains(label), "{w}: {screen}");
        assert!(f.app.key(key(KeyCode::F(5)), w, h).is_none());
        assert!(std::mem::take(&mut f.app.shell.open_template_editor));
        f.app
            .finish_template_edit(Edit::with_config(None, None, "").and_then(Edit::run));
        let screen = render(&f.app, w, h);
        assert!(screen.contains("Set VISUAL or EDITOR"), "{w}: {screen}");
        assert!(f.app.form_has_focus() && f.app.preview.is_none());
        let result = Edit::with_config(
            Some("/bin/sh -c 'printf \"edited = 1\\n\" > \"$1\"' editor".into()),
            None,
            "",
        )
        .and_then(Edit::run);
        f.app.finish_template_edit(result);
        let screen = render(&f.app, w, h);
        assert!(screen.contains("edited = 1"), "{w}: {screen}");
        assert!(f.app.form_has_focus() && f.app.preview.is_none());
        assert!(!f.repo.join("templates").exists());
        assert_eq!(
            fs::read_to_string(f.repo.join("dort.toml")).unwrap(),
            "schema=1\n"
        );
        // The same control works by click, and the reviewed draft keeps the text.
        assert!(click_label(&mut f.app, w, h, label).is_none());
        assert!(std::mem::take(&mut f.app.shell.open_template_editor));
        f.run_review_source();
        let screen = render(&f.app, w, h);
        assert!(
            screen.contains("Create template file: templates/new.jinja"),
            "{w}: {screen}"
        );
        let review = f.app.preview.as_ref().expect("review opened").text.clone();
        assert!(review.contains("|edited = 1\\n|"), "{w}: {review}");
        f.press(KeyCode::Esc);
        assert!(!f.repo.join("templates").exists());
    }
}

#[test]
fn template_source_pane_offers_edit_and_delete_at_narrow_and_wide_widths() {
    let manifest = "schema=1\n[[files]]\nid='legacy'\nmode='template'\nsource='legacy.txt'\ntarget='~/.legacy'\n\n[[files]]\nid='used'\nmode='template'\nsource='templates/used.jinja'\ntarget='~/.used'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/used.jinja"), "used-marker\n").unwrap();
    fs::write(f.repo.join("legacy.txt"), "legacy-marker\n").unwrap();
    f.run_key(KeyCode::Char('5'));
    // Read only rows keep view only.
    f.run_key(KeyCode::Enter);
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        f.app.resize(w, h);
        let screen = render(&f.app, w, h);
        assert!(screen.contains("Template source"), "{w}: {screen}");
        assert!(
            !crate::tui::tests::has_action(&f.app, "Delete template file"),
            "{w}: read only rows cannot delete"
        );
    }
    f.press(KeyCode::Esc);
    f.press(KeyCode::Down);
    f.run_key(KeyCode::Enter);
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        f.app.resize(w, h);
        let screen = render(&f.app, w, h);
        assert!(screen.contains("|used-marker\\n|"), "{w}: {screen}");
        assert!(
            crate::tui::tests::has_action(&f.app, "Edit template file")
                && crate::tui::tests::has_action(&f.app, "Delete template file"),
            "{w}: source pane offers both actions"
        );
        if w >= 80 {
            assert!(
                screen.contains("Enter Edit template file")
                    && screen.contains("d Delete template file"),
                "{w}: {screen}"
            );
        }
        // The keys the footer shows still work from the source pane.
        f.press(KeyCode::Enter);
        assert!(f.screen().contains("templates/used.jinja"), "{w}");
        f.press(KeyCode::Esc);
        f.run_key(KeyCode::Enter);
        let task = f.key(KeyCode::Char('d')).expect("delete review");
        f.run(task);
        let screen = render(&f.app, w, h);
        assert!(
            screen
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("Mappings still use this template file: used (source)"),
            "{w}: {screen}"
        );
        f.press(KeyCode::Esc);
        assert!(f.repo.join("templates/used.jinja").exists());
    }
}

#[test]
fn template_files_split_previews_the_selected_source_without_opening_it() {
    let manifest = "schema=1\n[[files]]\nid='used'\nmode='template'\nsource='templates/used.jinja'\ntarget='~/.used'\n\n[[files]]\nid='other'\nmode='template'\nsource='templates/other.jinja'\ntarget='~/.other'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/used.jinja"), "used-marker\n").unwrap();
    fs::write(f.repo.join("templates/other.jinja"), "other-marker\n").unwrap();
    f.run_key(KeyCode::Char('5'));
    // Narrow terminals keep Enter-then-view.
    f.app.resize(48, 14);
    assert!(crate::tui::templates::next(&mut f.app).is_none());
    let screen = render(&f.app, 48, 14);
    assert!(
        !screen.contains("other-marker") && screen.contains("other.j"),
        "{screen}"
    );
    // Wide terminals read the selected template into the pane beside the list.
    f.app.resize(120, 30);
    let task = crate::tui::templates::next(&mut f.app).expect("split preview read");
    f.passive(task);
    let screen = render(&f.app, 120, 30);
    assert!(
        screen.contains("Template source") && screen.contains("|other-marker\\n|"),
        "{screen}"
    );
    assert!(
        screen
            .lines()
            .any(|line| line.contains("templates/other.jinja")
                && line.contains("1 mapping")
                && line.contains("0644")),
        "{screen}"
    );
    assert!(screen.contains("used.j"), "{screen}");
    // A different row loads its own text.
    assert!(f.app.key(key(KeyCode::Down), 120, 30).is_none());
    let task = crate::tui::templates::next(&mut f.app).expect("preview follows the selection");
    f.passive(task);
    let screen = render(&f.app, 120, 30);
    assert!(
        screen.contains("|used-marker\\n|") && !screen.contains("|other-marker\\n|"),
        "{screen}"
    );
    // Tab focuses the reading pane, which scrolls and hands focus back on Esc.
    assert!(f.app.key(key(KeyCode::Tab), 120, 30).is_none());
    assert!(f.app.inventory.details);
    assert!(f.app.key(key(KeyCode::Down), 120, 30).is_none());
    let scrolled = f.app.details_scroll;
    assert!(scrolled > 0, "the reading pane scrolls");
    assert_eq!(f.app.templates.selected_index(), 1);
    assert!(f.app.key(key(KeyCode::Esc), 120, 30).is_none());
    assert!(!f.app.inventory.details && f.app.details_scroll == 0);
    // The reading pane is a real control: clicking it focuses.
    render(&f.app, 120, 30);
    let (column, row) = crate::tui::tests::target_position(&f.app, 120, 30, |target| {
        matches!(
            target,
            crate::tui::input::Target::Workspace(
                crate::tui::workspace::Scope::Files(crate::tui::inventory::Page::Templates),
                crate::tui::workspace::Region::Details
            )
        )
    });
    assert!(
        f.app
            .mouse(
                ratatui::crossterm::event::MouseEvent {
                    kind: ratatui::crossterm::event::MouseEventKind::Down(
                        ratatui::crossterm::event::MouseButton::Left
                    ),
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                },
                120,
                30
            )
            .is_none()
    );
    assert!(f.app.inventory.details);
    // Enter still opens the full source view.
    f.run_key(KeyCode::Enter);
    let screen = render(&f.app, 120, 30);
    assert!(
        screen.contains("Template source") && screen.contains("|used-marker\\n|"),
        "{screen}"
    );
    f.press(KeyCode::Esc);
    assert!(render(&f.app, 120, 30).contains("used.j"));
}

#[test]
fn template_source_view_highlights_jinja_tags() {
    let manifest = "schema=1\n[[files]]\nid='editor'\nmode='template'\nsource='templates/editor.jinja'\ntarget='~/.editor'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(
        f.repo.join("templates/editor.jinja"),
        "hi {{ user.name }}\n{% if x %}y{% endif %}\n{# note #}\n",
    )
    .unwrap();
    f.run(Task::Refresh);
    f.run_key(KeyCode::Char('5'));
    f.run_key(KeyCode::Enter);
    let screen = f.screen();
    // Contents lines keep their frame and escape the line ending.
    assert!(screen.contains("|hi {{ user.name }}\\n|"), "{screen}");
    let buffer = buffer(&f.app, 80, 24);
    let (x, y) = locate(&buffer, "hi {{ user.name }}");
    assert_eq!(buffer[(x, y)].fg, INK);
    assert_eq!(buffer[(x, y)].modifier, Modifier::empty());
    assert_eq!(
        buffer[(locate(&buffer, "{{ user.name }}").0, y)].modifier,
        Modifier::BOLD
    );
    let (x, y) = locate(&buffer, "{% if x %}");
    assert_eq!(buffer[(x, y)].fg, HEADING);
    assert_eq!(buffer[(locate(&buffer, "if x %}").0, y)].fg, WARNING);
    assert_eq!(buffer[locate(&buffer, "# note #")].fg, QUIET);
}

fn click_host_values(f: &mut Fixture, width: u16, height: u16) -> Option<Task> {
    use crate::tui::{input::Target, shell::Action};
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    render(&f.app, width, height);
    let (column, row) = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .find(|&(x, y)| {
            f.app
                .hits
                .target(x, y)
                .is_some_and(|target| matches!(target, Target::Action(Action::HostValues)))
        })
        .expect("Host values button is visible");
    f.app.mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        width,
        height,
    )
}

#[test]
fn template_files_host_values_open_by_key_and_click_and_esc_keeps_the_selection() {
    let manifest = "schema=1\n[[files]]\nid='used'\nmode='template'\nsource='templates/used.jinja'\ntarget='~/.used'\n\n[[files]]\nid='other'\nmode='template'\nsource='templates/other.jinja'\ntarget='~/.other'\n";
    let mut f = Fixture::new(manifest);
    fs::create_dir(f.repo.join("templates")).unwrap();
    fs::write(f.repo.join("templates/used.jinja"), "used-marker\n").unwrap();
    fs::write(f.repo.join("templates/other.jinja"), "other-marker\n").unwrap();
    f.run(Task::Refresh);
    f.run_key(KeyCode::Char('5'));
    f.press(KeyCode::Down);
    assert!(
        f.screen().contains("› templates/used.jinja"),
        "{}",
        f.screen()
    );
    let task = f.key(KeyCode::Char('i')).expect("host values");
    assert!(matches!(task, Task::HostValues));
    f.run(task);
    let screen = f.screen();
    assert!(screen.contains("Files / Host values"), "{screen}");
    assert!(screen.contains("host.os: linux"), "{screen}");
    f.press(KeyCode::F(1));
    let help = f.screen();
    assert!(
        help.contains("Host values")
            && help.contains("Press i for the six host values this computer supplies.")
            && help.contains("Esc returns to")
            && help.contains("Templates."),
        "{help}"
    );
    f.press(KeyCode::Esc);
    f.press(KeyCode::Esc);
    let screen = f.screen();
    assert!(
        screen.contains("› templates/used.jinja"),
        "selection lost: {screen}"
    );
    assert!(!screen.contains("host.os:"), "{screen}");

    let task = click_host_values(&mut f, 140, 30).expect("click reaches Host values");
    assert!(matches!(task, Task::HostValues));
    f.run(task);
    let screen = render(&f.app, 140, 30);
    assert!(screen.contains("Files / Host values"), "{screen}");
    f.press(KeyCode::Esc);
    let screen = f.screen();
    assert!(
        screen.contains("› templates/used.jinja"),
        "selection lost after click: {screen}"
    );
}
