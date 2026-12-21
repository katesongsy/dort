//! Visible controls, inline details and context-specific keyboard contracts.
use super::{
    actions::{Data, Output, Task},
    app::{App, Tab},
    shell::{Action, Form, Overlay},
    tests::render,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
fn key(app: &mut App, code: KeyCode, w: u16, h: u16) -> Option<Task> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE), w, h)
}
#[test]
fn choice_and_more_selection_page_by_the_rendered_rows() {
    use crate::tui::components::{ActionButton, menu::Item};
    use crate::tui::input::Target;
    use crate::tui::more::More;

    let mut app = App::new(false);
    let long = "segment/".repeat(24);
    let ids: Vec<String> = (0..20).map(|i| format!("id-{i:02}-{long}")).collect();
    app.open_sensitive_name_choice(ids);
    render(&app, 48, 14);
    let page = usize::from(app.hits.page_rows());
    assert!(page > 3, "choice pages by rendered rows");
    let first = render(&app, 48, 14);
    assert!(key(&mut app, KeyCode::PageDown, 48, 14).is_none());
    let second = render(&app, 48, 14);
    assert_ne!(first, second);
    assert!(key(&mut app, KeyCode::PageUp, 48, 14).is_none());
    assert_eq!(render(&app, 48, 14), first);
    app.choice = None;

    let items = (0..20)
        .map(|_| Item {
            action: ActionButton {
                label: "Action",
                key: "a",
                target: Target::Back,
            },
            reason: None,
        })
        .collect();
    app.more = Some(More::new("More actions", items));
    render(&app, 48, 14);
    let page = usize::from(app.hits.page_rows());
    assert!(page > 3, "menu pages by rendered rows");
    let first = render(&app, 48, 14);
    assert!(key(&mut app, KeyCode::PageDown, 48, 14).is_none());
    assert_eq!(app.more.as_ref().unwrap().selected, page);
    let second = render(&app, 48, 14);
    assert_ne!(first, second);
    assert!(key(&mut app, KeyCode::PageUp, 48, 14).is_none());
    assert_eq!(app.more.as_ref().unwrap().selected, 0);
    assert_eq!(render(&app, 48, 14), first);
}
#[test]
fn local_inputs_metadata_pages_by_the_rendered_details_height() {
    use crate::tui::local_inputs::Panel;
    use crate::tui::shell::Overlay;
    use dort_core::generated::local_inputs::Row;

    let rows = (0..12)
        .map(|i| Row {
            name: format!("input-{i}"),
            value: Some("value-".repeat(80)),
        })
        .collect();
    let mut app = App::new(false);
    app.shell.local_inputs = Some(Panel::new("fixture".into(), rows));
    app.shell.overlay = Some(Overlay::Form(Form::LocalInputs));
    render(&app, 48, 14);
    let page = app.shell.page_rows.get();
    assert!(page > 2, "metadata pages by the rendered details height");
    let first = render(&app, 48, 14);
    assert!(key(&mut app, KeyCode::PageDown, 48, 14).is_none());
    let second = render(&app, 48, 14);
    assert_ne!(first, second);
    let ctrl = |app: &mut App, ch| {
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL),
                48,
                14
            )
            .is_none()
        );
    };
    ctrl(&mut app, 'b');
    assert_eq!(render(&app, 48, 14), first);
    ctrl(&mut app, 'f');
    assert_eq!(render(&app, 48, 14), second);
}

#[test]
fn local_shortcuts_keep_guards() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut app = App::new(false);
        app.go_tab(Tab::Checks);
        assert!(matches!(
            key(&mut app, KeyCode::Char('2'), w, h),
            Some(Task::Diagnostics)
        ));
        assert!(app.tab == Tab::Checks && app.showing_diagnostics);
        app.go_tab(Tab::Files);
        assert!(matches!(
            key(&mut app, KeyCode::Char('3'), w, h),
            Some(Task::IgnoredPaths)
        ));
        assert!(app.preview.is_none());
    }
}
#[test]
fn form_pages_keep_controls_draft_focus_and_explicit_metadata_at_all_sizes() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut app = App::new(false);
        app.shell.overlay = Some(Overlay::Form(Form::Adopt));
        super::tests::focus_form(&mut app);
        app.shell.adoption.target = format!("~/{}", "long-segment/".repeat(35)).into();
        let before = app.shell.adoption.target.clone();
        let screen = render(&app, w, h);
        assert!(screen.contains("TARGET") && screen.starts_with("Dort /"));
        assert!(key(&mut app, KeyCode::PageDown, w, h).is_none());
        assert!(app.shell.scroll > 0);
        assert!(key(&mut app, KeyCode::PageUp, w, h).is_none());
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
                w,
                h
            )
            .is_none()
        );
        assert_eq!(app.shell.scroll, 0);
        assert_eq!(app.shell.adoption.target, before);
        key(&mut app, KeyCode::F(3), w, h);
        assert!(app.shell.form_details);
        for code in [KeyCode::PageDown, KeyCode::PageDown, KeyCode::PageUp] {
            let old = app.shell.scroll;
            let rows = app.shell.page_rows.get();
            assert!(rows > 2, "metadata pages by the rendered viewport");
            assert!(key(&mut app, code, w, h).is_none());
            assert_eq!(
                app.shell.scroll,
                if code == KeyCode::PageDown {
                    old.saturating_add(rows)
                } else {
                    old.saturating_sub(rows)
                }
            );
            let screen = render(&app, w, h);
            assert!(screen.contains("Draft details"));
            assert_eq!(app.shell.adoption.target, before);
            assert_eq!(app.shell.adoption.focused, 0);
            assert!(app.preview.is_none());
        }
        key(&mut app, KeyCode::Home, w, h);
        assert_eq!(app.shell.scroll, 0);
        assert_eq!(app.shell.adoption.target, before);
        key(&mut app, KeyCode::Esc, w, h);
        assert!(!app.shell.form_details && app.shell.adoption.focused == 0);
    }
}
#[test]
fn compact_list_pages_never_open_details_and_x_clears_marks_without_marking() {
    let mut app = App::new(false);
    app.tab = Tab::Files;
    app.complete(Ok(Output::Data(Data {
        files: (0..30)
            .map(|n| (format!("entry-{n:02}"), "metadata".into()))
            .collect(),
        ..Default::default()
    })));
    render(&app, 48, 14);
    for code in [KeyCode::PageDown, KeyCode::PageUp, KeyCode::Home] {
        assert!(key(&mut app, code, 48, 14).is_none());
        assert!(!app.inventory.details);
        assert!(render(&app, 48, 14).contains("FILE"));
    }
    key(&mut app, KeyCode::Char('x'), 48, 14);
    assert!(app.inventory.managed_marks.is_empty());
    key(&mut app, KeyCode::Char(' '), 48, 14);
    assert_eq!(app.inventory.managed_marks.len(), 1);
    key(&mut app, KeyCode::Char('x'), 48, 14);
    assert!(app.inventory.managed_marks.is_empty());
    key(&mut app, KeyCode::Char('x'), 48, 14);
    assert!(app.inventory.managed_marks.is_empty());
    key(&mut app, KeyCode::Char(' '), 48, 14);
    assert_eq!(app.inventory.managed_marks.len(), 1);
    key(&mut app, KeyCode::Char(' '), 48, 14);
    assert!(app.inventory.managed_marks.is_empty());
    assert!(!app.page_actions().contains(&Action::Inspect));
    key(&mut app, KeyCode::Enter, 48, 14);
    assert!(app.inventory.details);
}
#[test]
fn x_clears_discover_marks_and_footer_presents_it() {
    let mut app = App::new(false);
    app.tab = Tab::Files;
    app.files_page = super::inventory::Page::Discover;
    app.inventory.candidate_marks =
        std::collections::BTreeSet::from([std::path::PathBuf::from("/synthetic/home/file")]);
    render(&app, 100, 30);
    let actions = super::workbench::actions(&app);
    assert!(
        actions
            .iter()
            .any(|a| a.key == "x" && a.label == "Clear marks"),
        "missing x Clear marks"
    );
    assert!(key(&mut app, KeyCode::Char('x'), 100, 30).is_none());
    assert!(app.inventory.candidate_marks.is_empty());
}
#[test]
fn marked_editor_pages_keep_table_review_controls_and_drafts_inline() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut app = App::new(false);
        let paths = [std::path::PathBuf::from(format!(
            "/synthetic/home/{}/config",
            "segment/".repeat(30)
        ))]
        .into_iter()
        .collect();
        app.batch_editor = Some(super::batch_ui::Editor::new(
            &paths,
            std::path::Path::new("/synthetic/home"),
        ));
        let original = app.batch_editor.as_ref().unwrap().drafts[0].target.clone();
        for code in [
            KeyCode::PageDown,
            KeyCode::PageDown,
            KeyCode::PageUp,
            KeyCode::Home,
        ] {
            let screen = render(&app, w, h);
            assert!(
                screen.contains("TARGET")
                    && super::tests::has_action(&app, "Review all")
                    && super::tests::has_action(&app, "Edit item")
            );
            assert!(key(&mut app, code, w, h).is_none());
            let editor = app.batch_editor.as_ref().unwrap();
            assert!(
                !editor.item_form
                    && editor.focused == editor.drafts.len() * super::shell::AdoptionDraft::FIELDS
            );
            assert_eq!(editor.drafts[0].target, original);
            assert!(app.preview.is_none());
        }
        assert_eq!(app.batch_editor.as_ref().unwrap().scroll, 0);
        key(&mut app, KeyCode::Char('e'), w, h);
        for _ in 0..3 {
            key(&mut app, KeyCode::Tab, w, h);
        }
        let screen = render(&app, w, h);
        assert!(screen.lines().last().unwrap().contains("Done"));
        assert!(key(&mut app, KeyCode::Enter, w, h).is_none());
        assert!(!app.batch_editor.as_ref().unwrap().item_form);
    }
}
#[test]
fn help_pages_over_a_retained_file_filter() {
    let (w, h) = (48, 14);
    let mut app = App::new(false);
    app.tab = Tab::Files;
    for code in [KeyCode::Char('/'), KeyCode::Char('f'), KeyCode::Char('b')] {
        assert!(key(&mut app, code, w, h).is_none());
    }
    let filter = render(&app, w, h);
    assert!(filter.contains("fb"));
    let ctrl = |app: &mut App, ch| {
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL),
                w,
                h
            )
            .is_none()
        );
    };
    ctrl(&mut app, 'f');
    ctrl(&mut app, 'b');
    assert_eq!(render(&app, w, h), filter);

    assert!(key(&mut app, KeyCode::F(1), w, h).is_none());
    let top = render(&app, w, h);
    assert!(top.contains("Help"));
    assert!(key(&mut app, KeyCode::PageDown, w, h).is_none());
    let next = render(&app, w, h);
    assert_ne!(next, top);
    assert!(key(&mut app, KeyCode::PageUp, w, h).is_none());
    assert_eq!(render(&app, w, h), top);
    ctrl(&mut app, 'f');
    assert_eq!(render(&app, w, h), next);
    ctrl(&mut app, 'b');
    assert_eq!(render(&app, w, h), top);
    assert!(key(&mut app, KeyCode::Esc, w, h).is_none());
    assert_eq!(render(&app, w, h), filter);
}
#[test]
fn active_task_pages_scroll_activity_instead_of_the_retained_form() {
    let mut app = App::new(false);
    app.shell.overlay = Some(Overlay::Form(Form::Adopt));
    super::tests::focus_form(&mut app);
    app.shell.adoption.target = "~/.retained".into();
    app.start(false);
    app.shell.scroll = 9;
    render(&app, 48, 14);
    let page = app.hits.page_rows();
    assert!(page > 1, "activity pages by the visible panel height");
    key(&mut app, KeyCode::PageDown, 48, 14);
    assert_eq!(app.details_scroll, page);
    assert_eq!(app.shell.scroll, 9);
    for (ch, offset) in [('b', 0), ('f', page)] {
        assert!(
            app.key(
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL),
                48,
                14
            )
            .is_none()
        );
        assert_eq!(app.details_scroll, offset);
        assert_eq!(app.shell.scroll, 9);
    }
    key(&mut app, KeyCode::Home, 48, 14);
    assert_eq!(app.details_scroll, 0);
    assert_eq!(app.shell.scroll, 9);
    assert_eq!(app.shell.adoption.target, "~/.retained");
    assert!(app.preview.is_none());
}
#[test]
fn paging_copy_describes_scrolling_instead_of_opening_details() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        let mut app = App::new(false);
        for tab in [
            Tab::Overview,
            Tab::Files,
            Tab::Recovery,
            Tab::Checks,
            Tab::Git,
        ] {
            app.tab = tab;
            for _ in 0..80 {
                for line in render(&app, w, h).lines() {
                    assert!(
                        !line.contains("PgDn") || line.contains("Scroll"),
                        "ambiguous paging hint in workspace"
                    );
                }
                key(&mut app, KeyCode::PageDown, w, h);
            }
        }
        for form in [Form::Init, Form::Adopt, Form::Check] {
            app.shell.overlay = Some(Overlay::Form(form));
            super::tests::focus_form(&mut app);
            key(&mut app, KeyCode::Home, w, h);
            for _ in 0..80 {
                for line in render(&app, w, h).lines() {
                    assert!(
                        !line.contains("PgDn") || line.contains("Scroll"),
                        "ambiguous paging hint in form"
                    );
                }
                key(&mut app, KeyCode::PageDown, w, h);
            }
        }
    }
}
#[test]
fn workspace_toolbar_has_one_row_and_overlay_uses_reclaimed_space() {
    let mut app = App::new(false);
    app.tab = Tab::Files;
    app.complete(Ok(Output::Data(Data {
        repository: Some("/synthetic/repository".into()),
        ..Default::default()
    })));
    let screen = render(&app, 80, 24);
    let rows: Vec<_> = screen.lines().collect();
    assert!(rows.last().unwrap().contains("F2 More"));
    assert_eq!(screen.matches("F2").count(), 1);
    assert_eq!(screen.matches("F1").count(), 1);
    assert!(super::workbench::actions(&app).iter().any(|a| matches!(
        a.target,
        super::input::Target::Action(super::shell::Action::Apply)
    )));
    assert!(!screen.contains("[Inspect"));
    key(&mut app, KeyCode::F(1), 48, 14);
    assert_eq!(app.dialog_title(), Some("Help"));
    let screen = render(&app, 48, 14);
    assert!(screen.starts_with("Dort /"));
    key(&mut app, KeyCode::F(1), 48, 14);
    assert!(app.help.is_none());
}
