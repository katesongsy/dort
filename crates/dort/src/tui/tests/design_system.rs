//! Actual-component gallery and semantic cell checks; fixture-only, no provider processes.
use super::{
    appearance::Appearance,
    components::{
        self as ui,
        design::{self, PairRow, PairTable, PaneFocus, StripAction, Tone},
        reader::{field, section},
    },
    input::{Hits, Target},
    shell::Action,
};
use crate::tui::appearance::{BLOCKER, CANVAS, HEADING, INK, LABEL, SUCCESS, WARNING};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
    text::Line,
    widgets::Paragraph,
};

fn gallery(width: u16, height: u16, ascii: bool, mono: bool) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let hits = Hits::default();
    terminal
        .draw(|frame| {
            let rect = frame.area();
            hits.begin(rect);
            frame.render_widget(
                Paragraph::new("Shared components / fixture").style(ui::heading()),
                Rect::new(0, 0, width, 1),
            );
            design::filter_cursor(
                frame,
                Rect::new(0, 1, width, 1),
                "Filter packages",
                "rg",
                Some("rg".len()),
            );
            let rows = [
                PairRow {
                    identity: 0,
                    values: ["node", "22.11.0"],
                },
                PairRow {
                    identity: 1,
                    values: ["ripgrep", "14.1.0"],
                },
            ];
            design::pairs(
                frame,
                Rect::new(0, 3, width, 4),
                PairTable {
                    headers: ["PACKAGE", "VERSION"],
                    rows: &rows,
                    selected: 1,
                },
                &hits,
                Target::ToolsRow,
            );
            frame.render_widget(
                Paragraph::new(design::badge("Manifest saved", Tone::Success)),
                Rect::new(0, 7, width, 1),
            );
            frame.render_widget(
                Paragraph::new(design::badge("Installer failed", Tone::Error)),
                Rect::new(0, 8, width, 1),
            );
            frame.render_widget(
                Paragraph::new(design::badge("Package reported present", Tone::Neutral)),
                Rect::new(0, 9, width, 1),
            );
            design::notice(
                frame,
                Rect::new(0, 10, width, height.saturating_sub(11)),
                "Root/native effects",
                "No automatic rollback. Tool readiness is not verified.",
                Tone::Attention,
            );
            design::action_strip(
                frame,
                Rect::new(0, height - 1, width, 1),
                &[
                    StripAction {
                        key: "Enter",
                        label: "Details",
                        target: Target::Continue,
                        primary: true,
                    },
                    StripAction {
                        key: "F2",
                        label: "More",
                        target: Target::Back,
                        primary: false,
                    },
                    StripAction {
                        key: "F1",
                        label: "Help",
                        target: Target::Action(Action::Help),
                        primary: false,
                    },
                ],
                &hits,
            );
        })
        .unwrap();
    let mut buffer = terminal.backend().buffer().clone();
    Appearance::classify(
        Some("xterm-256color"),
        None,
        None,
        Some(if ascii { "C" } else { "C.UTF-8" }),
        if mono { Some("1") } else { None },
    )
    .apply(&mut buffer);
    buffer
}
fn workflow_gallery(kind: &str, width: u16, height: u16, ascii: bool, mono: bool) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let hits = Hits::default();
    terminal.draw(|frame| {
        hits.begin(frame.area());
        let areas = ui::chrome::shell(frame, "Fixture", super::app::Tab::Tools, false, false, &hits, None);
        let mut footer = areas.footer;
        match kind {
            "Help" => {
                let dialog = design::choice_dialog(frame, "Help", &hits);
                let area = dialog.body;
                footer = dialog.footer;
                static GUIDE: ui::help::Guide = ui::help::Guide {
                    title: "Tools",
                    intro: "Inspect metadata before choosing a change.",
                    sections: &[ui::help::Section {
                        label: "Package checks",
                        text: "Choose Check installed to review the package managers before running a check.",
                    }],
                };
                ui::help::draw(frame, area, &GUIDE, 0);
            }
            "Choices" => {
                let dialog = design::choice_dialog(frame, "Choose package manager", &hits);
                footer = dialog.footer;
                ui::choice::draw(frame, dialog.body, &hits, ui::choice::View {
                    rows: &[("Homebrew", "available"), ("npm", "unavailable")],
                    column: "SCOPE", described: false, selected: 1, details: false, scroll: 0, note: None, feedback: None,
                });
            }
            "More" => {
                let dialog = design::choice_dialog(frame, "More", &hits);
                footer = dialog.footer;
                ui::menu::draw(frame, dialog.body, &[
                    ui::menu::Item { action: ui::ActionButton { label: "Details", key: "F3", target: Target::Back }, reason: None },
                    ui::menu::Item { action: ui::ActionButton { label: "Dependencies", key: "F4", target: Target::Back }, reason: None },
                ], 0, false, None, &hits);
            }
            "Dashboard" => ui::dashboard::draw(frame, areas.body, "Scope facts", &[
                ui::dashboard::Metric { label: "Linked", value: "4 linked".into(), compact: "4 linked".into(), style: ui::success() },
                ui::dashboard::Metric { label: "Unavailable", value: "1 unavailable".into(), compact: "1 unavailable".into(), style: ui::warning() },
            ], ui::review_text("Repository: /fixture/repository\nProfiles: default\nUnavailable is not an empty observation."), 0, &hits),
            "Reader" => {
                ui::report(frame, areas.body, "Operation details", ui::review_text(
                    "Repository: /fixture/repository\nOperation: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nState: unresolved\nClosing does not repair or roll back effects."
                ), 0, true);
            }
            "Result" => {
                let lines = vec![
                    design::badge("Installer failed", Tone::Error),
                    ui::metadata("Process", "failed"),
                    ui::metadata("Package", "reported present"),
                    ui::metadata("Readiness", "not verified"),
                ];
                ui::report(frame, areas.body, "Installation outcome", ratatui::text::Text::from(lines), 0, true);
            }
            _ => unreachable!(),
        }
        let dialog = matches!(kind, "Help" | "Choices" | "More");
        let primary = match kind { "Choices" => "Choose", "More" => "Open", "Result" => "Fresh review", "Dashboard" => "Apply", _ => "Back" };
        let mut actions = vec![StripAction { key: if primary == "Back" { "Esc" } else { "Enter" }, label: primary, target: Target::Back, primary: primary != "Back" }];
        if !dialog {
            actions.extend([
                StripAction { key: "F2", label: "More", target: Target::More, primary: false },
                StripAction { key: "F1", label: "Help", target: Target::Action(Action::Help), primary: false },
            ]);
        }
        design::action_strip(frame, footer, &actions, &hits);
    }).unwrap();
    let mut buffer = terminal.backend().buffer().clone();
    Appearance::classify(
        Some("xterm-256color"),
        None,
        None,
        Some(if ascii { "C" } else { "C.UTF-8" }),
        if mono { Some("1") } else { None },
    )
    .apply(&mut buffer);
    buffer
}

#[test]
fn workflow_components_render_at_every_supported_gallery_size() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        for (ascii, mono) in [(false, false), (true, true)] {
            for kind in ["Help", "Choices", "More", "Dashboard", "Reader", "Result"] {
                let buffer = workflow_gallery(kind, w, h, ascii, mono);
                let rendered = text(&buffer);
                assert!(rendered.contains("Dort / Fixture"), "{kind} {w}");
                let footer: String = (0..w).map(|x| buffer[(x, h - 1)].symbol()).collect();
                assert_eq!(
                    footer.trim().is_empty(),
                    matches!(kind, "Help" | "Choices" | "More"),
                    "{kind} {w}"
                );
                if kind == "Help" {
                    assert!(
                        rendered.contains("Package checks")
                            && rendered.contains("Choose Check installed")
                    );
                    let has_style = |label: &str, emphasis: Modifier| {
                        buffer.content.windows(label.len()).any(|cells| {
                            cells.iter().map(|cell| cell.symbol()).collect::<String>() == label
                                && cells.iter().all(|cell| cell.modifier == emphasis)
                        })
                    };
                    let title = if mono {
                        Modifier::BOLD | Modifier::UNDERLINED
                    } else {
                        Modifier::BOLD
                    };
                    assert!(has_style("Tools", title));
                    assert!(has_style("Package checks", Modifier::BOLD));
                    assert!(has_style("Inspect metadata", Modifier::empty()));
                }
                if kind == "Result" {
                    for fact in ["Installer failed", "reported present", "not verified"] {
                        assert!(rendered.contains(fact), "{w}: {fact}");
                    }
                }
            }
        }
    }
}

#[test]
fn dashboard_rules_stay_neutral_between_semantic_headings() {
    let buffer = workflow_gallery("Dashboard", 48, 14, false, false);
    assert_eq!(buffer[(1, 1)].symbol(), "L");
    assert_eq!(buffer[(1, 1)].fg, SUCCESS);
    assert!(!buffer[(1, 1)].modifier.contains(Modifier::DIM));
    assert_eq!(buffer[(25, 1)].symbol(), "U");
    assert_eq!(buffer[(25, 1)].fg, WARNING);
    assert!(!buffer[(25, 1)].modifier.contains(Modifier::DIM));
    for x in [22, 47] {
        let cell = &buffer[(x, 1)];
        assert_eq!(cell.symbol(), "─");
        assert_eq!((cell.fg, cell.bg), (INK, CANVAS));
        assert_eq!(cell.modifier, Modifier::DIM);
    }
}

#[test]
fn compact_shell_keeps_dry_run_and_tools_help_visible() {
    let mut app = super::app::App::new(true);
    app.tab = super::app::Tab::Tools;
    let rendered = super::tests::render(&app, 48, 14);
    let lines: Vec<_> = rendered.lines().collect();
    assert!(lines[0].contains("[DRY RUN]"));
    assert!(lines.last().unwrap().contains("F1 Help"));
    let mut terminal = Terminal::new(TestBackend::new(48, 14)).unwrap();
    terminal
        .draw(|frame| {
            ui::chrome::shell(
                frame,
                "Tools / Installation needs attention",
                super::app::Tab::Tools,
                true,
                false,
                &Hits::default(),
                None,
            );
        })
        .unwrap();
    assert_eq!(
        text(terminal.backend().buffer()).lines().next().unwrap(),
        "Dort / Tools / Installation needs a... [DRY RUN]"
    );
}

#[test]
fn scope_header_prioritizes_task_title_and_keeps_scope_available() {
    for width in [48, 80, 140] {
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        for (dry_run, repository) in [(false, "Installs: this host"), (true, "No repository")] {
            terminal
                .draw(|frame| {
                    ui::chrome::shell(
                        frame,
                        "Tools / Close installation record",
                        super::app::Tab::Tools,
                        dry_run,
                        false,
                        &Hits::default(),
                        Some(ui::chrome::Scope {
                            repository,
                            profiles: None,
                            switch: false,
                            switch_profiles: false,
                        }),
                    );
                })
                .unwrap();
            let rendered = text(terminal.backend().buffer());
            let header = rendered.lines().next().unwrap();
            assert!(
                header.starts_with("Dort / Tools / Close installation record")
                    || width == 48 && dry_run,
                "{rendered}"
            );
            assert!(
                rendered
                    .lines()
                    .take(2)
                    .any(|line| line.contains(repository)),
                "{rendered}"
            );
            if dry_run {
                assert!(header.contains("[DRY RUN]"), "{rendered}");
            }
            if width < 107 {
                assert!(
                    rendered
                        .lines()
                        .take(2)
                        .any(|line| line.contains("F8 Sections")),
                    "{rendered}"
                );
            } else {
                assert!(header.contains(repository), "{rendered}");
                assert!(header.contains("Close installation record"), "{rendered}");
            }
        }
    }
}

fn dialog_gallery(width: u16, height: u16, ascii: bool, mono: bool) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let hits = Hits::default();
    terminal
        .draw(|frame| {
            let area = frame.area();
            hits.begin(area);
            frame.render_widget(
                Paragraph::new("Tools / fixture background").style(ui::heading()),
                area,
            );
            let dialog = design::choice_dialog(frame, "More actions", &hits);
            let rows = [
                PairRow {
                    identity: 0,
                    values: ["Inspection details", "Metadata"],
                },
                PairRow {
                    identity: 1,
                    values: ["Inspect again", "Review"],
                },
            ];
            design::pairs(
                frame,
                dialog.body,
                PairTable {
                    headers: ["ACTION", "EFFECT"],
                    rows: &rows,
                    selected: 0,
                },
                &hits,
                Target::MoreRow,
            );
            design::action_strip(
                frame,
                dialog.footer,
                &[
                    StripAction {
                        key: "Enter",
                        label: "Open",
                        target: Target::Continue,
                        primary: true,
                    },
                    StripAction {
                        key: "Esc",
                        label: "Back",
                        target: Target::Back,
                        primary: false,
                    },
                    StripAction {
                        key: "F1",
                        label: "Help",
                        target: Target::Action(Action::Help),
                        primary: false,
                    },
                ],
                &hits,
            );
            assert!(!hits.input_focus_allowed());
            assert!(matches!(hits.target(0, 0), Some(Target::DismissDialog)));
            assert!(matches!(
                hits.target(0, height - 1),
                Some(Target::DismissDialog)
            ));
            assert!(hits.target(dialog.body.x, dialog.body.y - 1).is_none());
            assert!(matches!(
                hits.target(dialog.footer.x, dialog.footer.y),
                Some(Target::Continue)
            ));
        })
        .unwrap();
    let mut buffer = terminal.backend().buffer().clone();
    Appearance::classify(
        Some("xterm"),
        None,
        None,
        Some(if ascii { "C" } else { "C.UTF-8" }),
        if mono { Some("1") } else { None },
    )
    .apply(&mut buffer);
    buffer
}

#[test]
fn foreground_gallery_captures_background_and_has_one_action_strip() {
    for (w, h) in [(48, 14), (80, 24), (140, 40), (180, 48)] {
        for (ascii, mono) in [(false, false), (true, true)] {
            let buffer = dialog_gallery(w, h, ascii, mono);
            let rendered = text(&buffer);
            assert!(rendered.contains("More actions") && rendered.contains("Inspection details"));
            assert_eq!(rendered.matches("F1 Help").count(), 1);
            let rows: Vec<_> = rendered.lines().collect();
            let title = rows
                .iter()
                .position(|row| row.contains("More actions"))
                .unwrap();
            let footer = rows
                .iter()
                .position(|row| row.contains("Esc Back"))
                .unwrap();
            assert_eq!(footer - title + 2, usize::from((h - 2).min(32)));
            assert!(rows[footer + 1].trim().chars().count() >= usize::from((w - 2).min(144)));
            assert!(footer + 1 < usize::from(h - 1));
            let (before, _) = rows[footer].split_once("Enter Open").unwrap();
            let primary = &buffer[(before.chars().count() as u16, footer as u16)];
            assert!(
                primary
                    .modifier
                    .contains(Modifier::BOLD | Modifier::REVERSED)
            );
            assert!(!primary.modifier.contains(Modifier::DIM));
            assert_eq!(primary.fg == primary.bg, mono);
            if ascii {
                assert!(rendered.is_ascii());
            }
        }
    }
}

fn text(buffer: &Buffer) -> String {
    buffer
        .content
        .chunks(buffer.area.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
#[test]
fn component_roles_survive_compact_ascii_and_monochrome_without_private_data() {
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        for ascii in [false, true] {
            for mono in [false, true] {
                let buffer = gallery(w, h, ascii, mono);
                let rendered = text(&buffer);
                for label in [
                    "PACKAGE",
                    "VERSION",
                    "ripgrep",
                    "14.1.0",
                    "Manifest saved",
                    "Installer failed",
                    "Package reported present",
                    "Root/native effects",
                    "Enter Details",
                    "F2 More",
                    "F1 Help",
                ] {
                    assert!(rendered.contains(label), "missing {label}: {rendered}");
                }
                assert!(rendered.lines().last().unwrap().contains("Enter Details"));
                let footer = usize::from((h - 1) * w);
                assert!(
                    buffer.content[footer + 1]
                        .modifier
                        .contains(Modifier::BOLD | Modifier::REVERSED)
                );
                let secondary_label = " Enter Details ".len() + 1 + " F2 ".len();
                assert!(
                    !buffer.content[footer + secondary_label]
                        .modifier
                        .contains(Modifier::BOLD)
                );
                assert!(
                    buffer
                        .content
                        .iter()
                        .any(|cell| cell.modifier.contains(Modifier::REVERSED))
                );
                if ascii {
                    assert!(rendered.is_ascii());
                }
                if mono {
                    assert!(
                        buffer
                            .content
                            .iter()
                            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
                    );
                } else {
                    assert!(buffer.content.iter().any(|cell| cell.fg == BLOCKER));
                    assert!(buffer.content.iter().any(|cell| cell.fg == WARNING));
                }
            }
        }
    }
}
#[test]
fn structured_reader_keeps_roles_in_color_and_monochrome() {
    let mut terminal = Terminal::new(TestBackend::new(86, 10)).unwrap();
    terminal
        .draw(|frame| {
            ui::report(
                frame,
                frame.area(),
                "Operation details",
                vec![
                    section("Provenance\nnotes"),
                    field("Snapshot", "Finished", Tone::Neutral),
                    field("Status", "Finished", Tone::Success),
                    field("Stop if", "Backup exists", Tone::Attention),
                    field("Blocker", "Writer busy", Tone::Error),
                    field("Path\u{1b}", "backup\u{202e}\nnext", Tone::Neutral),
                    Line::styled("Optional hint", ui::note()),
                ]
                .into(),
                0,
                PaneFocus::Active,
            );
        })
        .unwrap();
    let color = terminal.backend().buffer();
    let mut mono = color.clone();
    Appearance::classify(None, None, None, Some("C.UTF-8"), Some("1")).apply(&mut mono);
    assert_eq!(text(color), text(&mono));
    let roles = [
        (
            (0, 1),
            "P",
            Modifier::BOLD,
            Color::Rgb(145, 202, 255),
            117,
            Color::LightCyan,
        ),
        (
            (0, 2),
            "S",
            Modifier::BOLD,
            Color::Rgb(132, 168, 197),
            110,
            Color::Gray,
        ),
        (
            (10, 2),
            "F",
            Modifier::empty(),
            Color::Rgb(243, 247, 252),
            255,
            Color::White,
        ),
        (
            (8, 3),
            "F",
            Modifier::empty(),
            Color::Rgb(169, 223, 153),
            150,
            Color::LightGreen,
        ),
        (
            (9, 4),
            "B",
            Modifier::BOLD,
            Color::Rgb(246, 197, 117),
            222,
            Color::LightYellow,
        ),
        (
            (9, 5),
            "W",
            Modifier::BOLD,
            Color::Rgb(255, 150, 149),
            210,
            Color::LightRed,
        ),
        (
            (0, 7),
            "O",
            Modifier::empty(),
            Color::Rgb(145, 153, 163),
            247,
            Color::Gray,
        ),
    ];
    for term in ["xterm-direct", "xterm-ghostty", "xterm-256color", "xterm"] {
        let mut rendered = color.clone();
        Appearance::default()
            .with_color_depth(Some(term), None)
            .apply(&mut rendered);
        assert_eq!(text(&rendered), text(color));
        for (pos, symbol, emphasis, direct, indexed, basic) in roles {
            let fg = match term {
                "xterm-direct" | "xterm-ghostty" => direct,
                "xterm-256color" => Color::Indexed(indexed),
                _ => basic,
            };
            let cell = &rendered[pos];
            assert_eq!(cell.symbol(), symbol, "{term}");
            assert_eq!(
                (cell.fg, cell.modifier),
                (fg, emphasis),
                "{term} at {pos:?}"
            );
        }
    }
    for (y, fragment, ink, color_mod, mono_mod) in [
        (
            0,
            "Operation details",
            HEADING,
            Modifier::BOLD | Modifier::UNDERLINED,
            Modifier::BOLD | Modifier::UNDERLINED,
        ),
        (
            0,
            "[Active]",
            HEADING,
            Modifier::BOLD | Modifier::UNDERLINED,
            Modifier::BOLD | Modifier::UNDERLINED,
        ),
        (
            1,
            "Provenance\\nnotes",
            HEADING,
            Modifier::BOLD,
            Modifier::BOLD | Modifier::UNDERLINED,
        ),
        (2, "Snapshot:", LABEL, Modifier::BOLD, Modifier::BOLD),
        (
            2,
            "Finished",
            Color::Reset,
            Modifier::empty(),
            Modifier::empty(),
        ),
        (3, "Finished", SUCCESS, Modifier::empty(), Modifier::BOLD),
        (4, "Backup exists", WARNING, Modifier::BOLD, Modifier::BOLD),
        (5, "Writer busy", BLOCKER, Modifier::BOLD, Modifier::BOLD),
        (6, "Path\\u{1b}:", LABEL, Modifier::BOLD, Modifier::BOLD),
        (
            6,
            "backup\\u{202e}\\nnext",
            Color::Reset,
            Modifier::empty(),
            Modifier::empty(),
        ),
    ] {
        let row: String = (0..color.area.width)
            .map(|x| color[(x, y)].symbol())
            .collect();
        let byte = row
            .find(fragment)
            .unwrap_or_else(|| panic!("missing {fragment}: {row}"));
        let start = row[..byte].chars().count() as u16;
        for x in start..start + fragment.len() as u16 {
            assert_eq!(
                (color[(x, y)].fg, color[(x, y)].modifier),
                (ink, color_mod),
                "{fragment}"
            );
            assert_eq!(
                (mono[(x, y)].fg, mono[(x, y)].modifier),
                (Color::Reset, mono_mod),
                "{fragment}"
            );
        }
    }
}

#[test]
fn aligned_reader_fields_count_display_cells_after_the_colon() {
    let mut terminal = Terminal::new(TestBackend::new(48, 8)).unwrap();
    terminal
        .draw(|frame| {
            let fields = ui::reader::fields(
                vec![
                    ("名", "One".into(), Tone::Neutral),
                    ("abc", "Two".into(), Tone::Neutral),
                ],
                true,
            );
            ui::report(
                frame,
                frame.area(),
                "Fields",
                fields.collect::<Vec<_>>().into(),
                0,
                PaneFocus::Active,
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(2, 1)].symbol(), ":");
    assert_eq!(buffer[(3, 2)].symbol(), ":");
    assert_eq!(buffer[(5, 1)].symbol(), "O");
    assert_eq!(buffer[(5, 2)].symbol(), "T");
}

#[test]
fn active_reader_is_named_independently_of_row_selection() {
    let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
    terminal
        .draw(|frame| {
            let list = Rect::new(0, 0, 26, 8);
            let block = ui::pane("Records", PaneFocus::Inactive);
            let rows = block.inner(list);
            frame.render_widget(block, list);
            design::pairs(
                frame,
                rows,
                PairTable {
                    headers: ["Name", "Version"],
                    rows: &[PairRow {
                        identity: 1,
                        values: ["Chosen", "1.0"],
                    }],
                    selected: 1,
                },
                &Hits::default(),
                Target::ToolsRow,
            );
            ui::report(
                frame,
                Rect::new(28, 0, 32, 8),
                "Details",
                "Inspection".into(),
                0,
                PaneFocus::Active,
            );
        })
        .unwrap();
    let mut buffer = terminal.backend().buffer().clone();
    Appearance::classify(None, None, None, Some("C.UTF-8"), Some("1")).apply(&mut buffer);
    let rendered = text(&buffer);
    assert!(rendered.contains("Details [Active]"));
    assert!(!rendered.contains("Records [Active]"));
    assert_eq!(rendered.matches("[Active]").count(), 1);
    assert!(buffer[(0, 2)].modifier.contains(Modifier::REVERSED));
    assert!(!buffer[(29, 0)].modifier.contains(Modifier::REVERSED));
}

#[test]
fn shared_filter_escapes_metadata_and_positions_its_focused_caret() {
    let mut terminal = Terminal::new(TestBackend::new(80, 4)).unwrap();
    terminal
        .draw(|frame| {
            design::filter_cursor(
                frame,
                Rect::new(0, 0, 80, 1),
                "Filter",
                "x\u{202e}\u{1b}",
                Some("x\u{202e}\u{1b}".len()),
            );
        })
        .unwrap();
    let rendered = text(terminal.backend().buffer());
    assert!(rendered.contains("\\u{202e}") && rendered.contains("\\u{1b}"));
    assert!(!rendered.contains('\u{202e}') && !rendered.contains('\u{1b}'));
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .any(|cell| cell.fg == HEADING)
    );
    let expected_x = 8 + ui::inline("x\u{202e}\u{1b}").len() as u16;
    assert_eq!(
        terminal.get_cursor_position().unwrap(),
        (expected_x, 0).into()
    );
}
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn css(color: Color, background: bool) -> String {
    match color {
        Color::Reset => if background { "#10141c" } else { "#e6edf3" }.into(),
        Color::Black => "#10141c".into(),
        Color::Red | Color::LightRed => "#ff8a93".into(),
        Color::Green | Color::LightGreen => "#7bd99b".into(),
        Color::Yellow | Color::LightYellow => "#f2c66d".into(),
        Color::Blue | Color::LightBlue => "#98b8ff".into(),
        Color::Magenta | Color::LightMagenta => "#c9a5f5".into(),
        Color::Cyan | Color::LightCyan => "#66d9ef".into(),
        Color::White | Color::Gray => "#e6edf3".into(),
        Color::DarkGray => "#94a3b8".into(),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(index @ 16..=231) => {
            let levels = [0, 95, 135, 175, 215, 255];
            let index = usize::from(index - 16);
            let (r, g, b) = (levels[index / 36], levels[index / 6 % 6], levels[index % 6]);
            format!("#{r:02x}{g:02x}{b:02x}")
        }
        Color::Indexed(index @ 232..=255) => {
            let gray = 8 + (index - 232) * 10;
            format!("#{gray:02x}{gray:02x}{gray:02x}")
        }
        Color::Indexed(_) => "#a9b6c7".into(),
    }
}
pub(super) fn html(buffer: &Buffer) -> String {
    let mut output = String::from("<pre>");
    for row in buffer.content.chunks(buffer.area.width as usize) {
        for cell in row {
            let mut fg = css(cell.fg, false);
            let mut bg = css(cell.bg, true);
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.modifier.contains(Modifier::DIM) {
                fg = format!("color-mix(in srgb, {fg} 65%, {bg})");
            }
            let weight = if cell.modifier.contains(Modifier::BOLD) {
                "bold"
            } else {
                "normal"
            };
            let underline = if cell.modifier.contains(Modifier::UNDERLINED) {
                "underline"
            } else {
                "none"
            };
            output.push_str(&format!("<span style=\"color:{fg};background:{bg};font-weight:{weight};text-decoration:{underline}\">{}</span>", escape(cell.symbol())));
        }
        output.push('\n');
    }
    output.push_str("</pre>");
    output
}
/// Optional isolated-child export. No normal test writes a gallery artifact.
#[test]
fn component_gallery_export_probe() {
    let Ok(directory) = std::env::var("DORT_TUI_GALLERY_DIR") else {
        return;
    };
    let path = std::path::PathBuf::from(directory);
    assert!(path.is_absolute() && path.canonicalize().unwrap() == path);
    let allowed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../temp")
        .canonicalize()
        .unwrap();
    assert!(
        path.starts_with(&allowed) && path != allowed,
        "gallery exports stay below repository temp/"
    );
    let mut output = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>Dort actual component gallery</title><style>body{background:#10141c;color:#e6edf3;padding:24px;font:14px monospace}pre{line-height:1.35;overflow:auto;border:1px solid #46556b;padding:8px}h2{font-size:16px}</style><h1>Actual Ratatui component gallery</h1><p>Fixture-only cells from shared components. Reference colors, not a screenshot of a user's terminal. No real provider or application data. Inspect changes; exporting does not approve a visual baseline.</p>",
    );
    for (w, h) in [(48, 14), (80, 24), (140, 40)] {
        for (ascii, mono) in [(false, false), (true, true)] {
            output.push_str(&format!(
                "<h2>{w}×{h} — ASCII {ascii}, monochrome {mono}</h2>"
            ));
            output.push_str(&html(&gallery(w, h, ascii, mono)));
            output.push_str("<h2>Foreground choice / same action-strip location</h2>");
            output.push_str(&html(&dialog_gallery(w, h, ascii, mono)));
            for kind in ["Help", "Choices", "More", "Dashboard", "Reader", "Result"] {
                output.push_str(&format!("<h2>{kind} / actual shared components</h2>"));
                output.push_str(&html(&workflow_gallery(kind, w, h, ascii, mono)));
            }
        }
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path.join("components.html"))
        .unwrap();
    file.write_all(output.as_bytes()).unwrap();
}
