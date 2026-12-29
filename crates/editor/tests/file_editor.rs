//! GPUI tests of `FileEditor`: typing, dirty tracking, caret events, file
//! loading and saving, language detection, and gutter clicks.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor::{FileEditor, FileEditorEvent, LineSeparator, LoadState};
use gpui_kit::base::input::{GutterColumn, InputHitArea};
use gpui_kit::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point, px};

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        editor::init(cx);
    });
}

/// A unique scratch directory under the system temp dir.
fn scratch_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("intelicraft-editor-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn record(
    editor: &Entity<FileEditor>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<FileEditorEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, event: &FileEditorEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    events
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn typing_marks_the_editor_dirty_and_moves_the_caret(cx: &mut TestAppContext) {
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(Some("src/main.rs".into()), "fn main() {}\n", window, cx)
    });
    let events = record(&editor, cx);
    draw(cx);
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    assert!(!editor.read_with(cx, |editor, _| editor.is_dirty()));

    cx.simulate_input("let");
    cx.run_until_parked();

    assert!(editor.read_with(cx, |editor, _| editor.is_dirty()));
    let events = events.borrow();
    assert!(events.contains(&FileEditorEvent::DirtyChanged { dirty: true }));
    assert!(events.contains(&FileEditorEvent::CaretMoved { line: 1, column: 4 }));
    // Typing the dirty marker on only once.
    let dirty_events = events
        .iter()
        .filter(|event| matches!(event, FileEditorEvent::DirtyChanged { .. }))
        .count();
    assert_eq!(dirty_events, 1);
}

#[gpui_kit::test]
fn editing_back_to_the_saved_text_clears_the_dirty_marker(cx: &mut TestAppContext) {
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(Some("notes.md".into()), "# Notes\n", window, cx)
    });
    let events = record(&editor, cx);
    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());
    cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.set_selected_range(0..0, cx);
            state.insert("x", window, cx);
        });
    });
    assert!(editor.read_with(cx, |editor, _| editor.is_dirty()));
    cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            state.set_selected_range(0..1, cx);
            state.replace("", window, cx);
        });
    });
    assert!(!editor.read_with(cx, |editor, _| editor.is_dirty()));
    let dirty: Vec<_> = events
        .borrow()
        .iter()
        .filter(|event| matches!(event, FileEditorEvent::DirtyChanged { .. }))
        .cloned()
        .collect();
    assert_eq!(
        dirty,
        [
            FileEditorEvent::DirtyChanged { dirty: true },
            FileEditorEvent::DirtyChanged { dirty: false },
        ]
    );
}

#[gpui_kit::test]
fn opens_and_saves_a_crlf_file(cx: &mut TestAppContext) {
    setup(cx);
    let dir = scratch_dir("crlf");
    let path = dir.join("Cargo.toml");
    std::fs::write(&path, "[package]\r\nname = \"demo\"\r\n").unwrap();

    let open_path = path.clone();
    let (editor, cx) =
        cx.add_window_view(move |window, cx| FileEditor::open(open_path, window, cx));
    let events = record(&editor, cx);
    cx.run_until_parked();

    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.load_state(), &LoadState::Loaded);
        assert_eq!(editor.line_separator(), LineSeparator::CrLf);
        assert_eq!(editor.language().map(|l| l.id().as_str()), Some("toml"));
        assert_eq!(
            editor.editor_state().read(cx).text().to_string(),
            "[package]\nname = \"demo\"\n"
        );
    });

    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());
    cx.update(|window, cx| {
        state.update(cx, |state, cx| {
            let end = state.text().len();
            state.set_selected_range(end..end, cx);
            state.insert("version = \"1.0.0\"\n", window, cx);
        });
    });
    assert!(editor.read_with(cx, |editor, _| editor.is_dirty()));

    let save = editor.update(cx, |editor, cx| editor.save(cx));
    cx.run_until_parked();
    let saved = std::fs::read(&path).unwrap();
    assert_eq!(
        saved,
        b"[package]\r\nname = \"demo\"\r\nversion = \"1.0.0\"\r\n"
    );
    drop(save);
    assert!(!editor.read_with(cx, |editor, _| editor.is_dirty()));
    let events = events.borrow();
    assert!(events.contains(&FileEditorEvent::Saved));
    assert!(events.contains(&FileEditorEvent::DirtyChanged { dirty: false }));
    std::fs::remove_dir_all(dir).ok();
}

#[gpui_kit::test]
fn a_missing_file_fails_to_load(cx: &mut TestAppContext) {
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::open(Path::new("/nonexistent/intelicraft/x.rs"), window, cx)
    });
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| {
        assert!(matches!(editor.load_state(), LoadState::Failed(_)));
    });
}

#[gpui_kit::test]
fn detects_languages_from_paths(cx: &mut TestAppContext) {
    setup(cx);
    cx.update(|cx| {
        let id = |path: &str| {
            editor::language_for_path(Path::new(path), cx).map(|language| language.id().clone())
        };
        assert_eq!(id("src/main.rs").unwrap().as_str(), "rust");
        assert_eq!(id("Cargo.lock").unwrap().as_str(), "toml");
        assert_eq!(id("app.tsx").unwrap().as_str(), "tsx");
        assert_eq!(id("script.py").unwrap().as_str(), "python");
        assert_eq!(id("Main.java").unwrap().as_str(), "java");
        assert_eq!(id("pom.xml").unwrap().as_str(), "xml");
        assert!(id("README").is_none());

        let rust = editor::language_for_path(Path::new("lib.rs"), cx);
        assert_eq!(editor::grammar_for(rust.as_ref()), "rust");
        let xml = editor::language_for_path(Path::new("pom.xml"), cx);
        assert_eq!(editor::grammar_for(xml.as_ref()), editor::PLAIN_TEXT);
    });
}

#[gpui_kit::test]
fn clicking_the_line_numbers_toggles_a_breakpoint(cx: &mut TestAppContext) {
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(
            Some("src/lib.rs".into()),
            "fn one() {}\nfn two() {}\nfn three() {}\n",
            window,
            cx,
        )
    });
    draw(cx);
    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());

    // Find a point over the line numbers of the second row.
    let target = cx.update(|_, cx| {
        let state = state.read(cx);
        let row = state.row_bounds(1).expect("row 1 is laid out");
        let y = row.center().y;
        let left = state.input_bounds().left() - px(200.);
        (0..400)
            .map(|dx| point(left + px(dx as f32), y))
            .find(|position| {
                state.hit_test(*position).is_some_and(|hit| {
                    matches!(
                        hit.area,
                        InputHitArea::Gutter {
                            column: Some(GutterColumn::LineNumbers),
                            ..
                        }
                    )
                })
            })
    });
    let target = target.expect("the line numbers are hit-testable");

    cx.simulate_click(target, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.breakpoint_rows(cx)),
        vec![1]
    );
    // The caret stayed on the first row.
    assert_eq!(editor.read_with(cx, |editor, _| editor.caret()), (1, 1));

    draw(cx);
    cx.simulate_click(target, Modifiers::none());
    cx.run_until_parked();
    assert!(
        editor
            .read_with(cx, |editor, cx| editor.breakpoint_rows(cx))
            .is_empty()
    );
}

#[gpui_kit::test]
fn diagnostics_drive_the_problem_counts(cx: &mut TestAppContext) {
    use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(Some("src/lib.rs".into()), "fn a() { b }\n", window, cx)
    });
    let events = record(&editor, cx);
    editor.update(cx, |editor, cx| {
        editor.set_diagnostics(
            [
                Diagnostic::new(Position::new(0, 9)..Position::new(0, 10), "unresolved")
                    .with_severity(DiagnosticSeverity::Error),
                Diagnostic::new(Position::new(0, 3)..Position::new(0, 4), "unused")
                    .with_severity(DiagnosticSeverity::Warning),
            ],
            cx,
        );
    });
    cx.run_until_parked();
    let counts = editor.read_with(cx, |editor, _| editor.problems());
    assert_eq!((counts.errors(), counts.warnings()), (1, 1));
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, FileEditorEvent::ProblemsChanged { .. }))
    );
}

#[gpui_kit::test]
fn breadcrumbs_follow_the_caret(cx: &mut TestAppContext) {
    setup(cx);
    let text = "struct Store;\n\nimpl Store {\n    fn put(&self) {\n        let x = 1;\n    }\n}\n";
    let (editor, cx) = cx.add_window_view(move |window, cx| {
        FileEditor::from_text(Some("src/store.rs".into()), text, window, cx)
    });
    draw(cx);
    let offset = text.find("let x").unwrap();
    editor.update(cx, |editor, cx| editor.select(offset..offset, cx));
    let labels: Vec<String> = editor.read_with(cx, |editor, cx| {
        editor
            .breadcrumbs(cx)
            .iter()
            .map(|crumb| crumb.label().to_string())
            .collect()
    });
    assert_eq!(labels, ["impl Store", "put()"]);
}

#[gpui_kit::test]
fn clicking_a_line_marker_reports_it_instead_of_toggling_a_breakpoint(cx: &mut TestAppContext) {
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(
            Some("src/main.rs".into()),
            "fn main() {}\n\nfn other() {}\n",
            window,
            cx,
        )
    });
    editor.update(cx, |editor, cx| {
        editor.set_line_markers([(0, ij_assets::icons::gutter::RUN)], cx)
    });
    draw(cx);
    let events = record(&editor, cx);
    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());

    let target = cx.update(|_, cx| {
        let state = state.read(cx);
        let y = state.row_bounds(0).expect("row 0 is laid out").center().y;
        let left = state.input_bounds().left() - px(200.);
        (0..400)
            .map(|dx| point(left + px(dx as f32), y))
            .find(|position| {
                state.hit_test(*position).is_some_and(|hit| {
                    matches!(
                        hit.area,
                        InputHitArea::Gutter {
                            column: Some(GutterColumn::Icons),
                            ..
                        }
                    )
                })
            })
    });
    let target = target.expect("the line marker column is hit-testable");
    cx.simulate_click(target, Modifiers::none());
    cx.run_until_parked();

    assert!(events.borrow().iter().any(|event| matches!(
        event,
        FileEditorEvent::LineMarkerClicked { row: 0, icon, .. } if *icon == ij_assets::icons::gutter::RUN
    )));
    assert!(
        editor
            .read_with(cx, |editor, cx| editor.breakpoint_rows(cx))
            .is_empty()
    );
}

#[gpui_kit::test]
fn change_markers_reach_the_gutter_and_the_stripe(cx: &mut TestAppContext) {
    use editor::{ChangeKind, ChangeMarker};
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(Some("src/lib.rs".into()), "a\nb\nc\n", window, cx)
    });
    editor.update(cx, |editor, cx| {
        editor.set_change_markers(
            [
                ChangeMarker::new(2..4, ChangeKind::Modified),
                ChangeMarker::new(6..6, ChangeKind::Deleted),
            ],
            cx,
        )
    });
    draw(cx);
    let markers = editor.read_with(cx, |editor, _| editor.change_markers().to_vec());
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0].kind, ChangeKind::Modified);
    let colors = editor.read_with(cx, |editor, _| editor.look().change_colors());
    assert_ne!(colors.modified, colors.added, "scheme colors resolved");
}

#[gpui_kit::test]
fn clicking_a_change_marker_reports_it(cx: &mut TestAppContext) {
    use editor::{ChangeKind, ChangeMarker};
    setup(cx);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        FileEditor::from_text(Some("src/lib.rs".into()), "a\nb\nc\n", window, cx)
    });
    let modified = ChangeMarker::new(2..4, ChangeKind::Modified);
    editor.update(cx, |editor, cx| {
        editor.set_change_markers([modified.clone()], cx)
    });
    draw(cx);
    let events = record(&editor, cx);
    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());

    let hit_on_row = |row: usize, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let state = state.read(cx);
            let y = state.row_bounds(row).expect("laid out").center().y;
            let left = state.input_bounds().left() - px(200.);
            (0..400)
                .map(|dx| point(left + px(dx as f32), y))
                .find(|position| {
                    state.hit_test(*position).is_some_and(|hit| {
                        matches!(
                            hit.area,
                            InputHitArea::Gutter {
                                column: Some(GutterColumn::Decorations),
                                ..
                            }
                        )
                    })
                })
        })
    };

    // Row 0 has no marker: nothing happens.
    let empty = hit_on_row(0, cx).expect("the change marker lane is hit-testable");
    cx.simulate_click(empty, Modifiers::none());
    cx.run_until_parked();
    assert!(events.borrow().is_empty());

    let target = hit_on_row(1, cx).unwrap();
    cx.simulate_click(target, Modifiers::none());
    cx.run_until_parked();
    let events = events.borrow();
    assert!(
        events.iter().any(|event| matches!(
            event,
            FileEditorEvent::ChangeMarkerClicked { marker, range, .. }
                if *marker == modified && *range == (2..4)
        )),
        "{events:?}"
    );
    assert!(
        editor
            .read_with(cx, |editor, cx| editor.breakpoint_rows(cx))
            .is_empty()
    );
}

/// Opens `text` as `path` with the default keymap installed, focused, with
/// the caret at `caret`.
fn keymap_editor<'a>(
    cx: &'a mut TestAppContext,
    path: &str,
    text: &str,
    caret: usize,
) -> (Entity<FileEditor>, &'a mut VisualTestContext) {
    setup(cx);
    cx.update(|cx| {
        let keymap = actions::KeymapLibrary::bundled()
            .unwrap()
            .resolve(actions::LINUX_DEFAULT_KEYMAP)
            .unwrap();
        actions::install_keymap(&keymap, cx);
    });
    let path = PathBuf::from(path);
    let text = text.to_owned();
    let (editor, cx) =
        cx.add_window_view(move |window, cx| FileEditor::from_text(Some(path), &text, window, cx));
    draw(cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| editor.select(caret..caret, cx));
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    draw(cx);
    (editor, cx)
}

fn text_of(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    })
}

#[gpui_kit::test]
fn ctrl_slash_comments_a_rust_line(cx: &mut TestAppContext) {
    let text = "fn main() {\n    let x = 1;\n}\n";
    let (editor, cx) = keymap_editor(cx, "src/main.rs", text, text.find("let").unwrap());
    cx.simulate_keystrokes("ctrl-/");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "fn main() {\n    // let x = 1;\n}\n");
    assert!(editor.read_with(cx, |editor, _| editor.is_dirty()));

    // Undo takes the comment off in one step and puts the caret back where
    // it was, without selecting the line.
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), text);
    let caret = text.find("let").unwrap();
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor
            .editor_state()
            .read(cx)
            .selected_range()),
        caret..caret
    );
}

#[gpui_kit::test]
fn ctrl_slash_toggles_a_typescript_line(cx: &mut TestAppContext) {
    let text = "const a = 1;\n// const b = 2;\n";
    let (editor, cx) = keymap_editor(cx, "src/index.ts", text, 0);
    cx.simulate_keystrokes("ctrl-/");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "// const a = 1;\n// const b = 2;\n");
    // The caret moved to the next line, which is commented: uncomment it.
    cx.simulate_keystrokes("ctrl-/");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "// const a = 1;\nconst b = 2;\n");
}

#[gpui_kit::test]
fn block_comment_wraps_the_selection(cx: &mut TestAppContext) {
    let text = "let x = 1 + 2;\n";
    let (editor, cx) = keymap_editor(cx, "src/main.rs", text, 0);
    let at = text.find("1 + 2").unwrap();
    editor.update(cx, |editor, cx| editor.select(at..at + 5, cx));
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(actions::RunAction::new("CommentByBlockComment")),
            cx,
        )
    });
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "let x = /*1 + 2*/;\n");
}

#[gpui_kit::test]
fn ctrl_d_duplicates_the_caret_line(cx: &mut TestAppContext) {
    let text = "a\nb\n";
    let (editor, cx) = keymap_editor(cx, "notes.txt", text, 0);
    cx.simulate_keystrokes("ctrl-d");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "a\na\nb\n");
}

/// Settings › Editor › General: what a save does to the text, the smart
/// Home key, soft wraps and the caret blink.
mod editor_options {
    use super::*;
    use editor::{EditorOptions, StripTrailingSpaces};

    fn set(cx: &mut VisualTestContext, change: impl FnOnce(&mut EditorOptions)) {
        cx.update(|_, cx| {
            let mut options = EditorOptions::get(cx);
            change(&mut options);
            editor::set_editor_options(options, cx);
        });
        cx.run_until_parked();
    }

    fn type_at(editor: &Entity<FileEditor>, offset: usize, text: &str, cx: &mut VisualTestContext) {
        let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());
        cx.update(|window, cx| {
            state.update(cx, |state, cx| {
                state.set_selected_range(offset..offset, cx);
                state.insert(text, window, cx);
            });
        });
    }

    #[gpui_kit::test]
    fn save_strips_trailing_spaces_of_modified_lines_and_adds_a_line_feed(cx: &mut TestAppContext) {
        setup(cx);
        let dir = scratch_dir("strip");
        let path = dir.join("notes.rs");
        std::fs::write(&path, "keep  \nedit\nlast").unwrap();
        let open_path = path.clone();
        let (editor, cx) =
            cx.add_window_view(move |window, cx| FileEditor::open(open_path, window, cx));
        cx.run_until_parked();
        set(cx, |options| {
            options.strip_trailing_spaces = StripTrailingSpaces::Modified;
            options.keep_trailing_spaces_on_caret_line = false;
            options.ensure_line_feed = true;
        });
        // "edit" becomes "edited   ".
        type_at(&editor, 11, "ed   ", cx);
        let save = editor.update(cx, |editor, cx| editor.save(cx));
        cx.run_until_parked();
        drop(save);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "keep  \nedited\nlast\n",
            "only the modified line is stripped"
        );
        // The editor shows what was saved.
        editor.read_with(cx, |editor, cx| {
            assert_eq!(
                editor.editor_state().read(cx).text().to_string(),
                "keep  \nedited\nlast\n"
            );
            assert!(!editor.is_dirty());
        });

        set(cx, |options| {
            options.strip_trailing_spaces = StripTrailingSpaces::All;
        });
        type_at(&editor, 0, "x", cx);
        let save = editor.update(cx, |editor, cx| editor.save(cx));
        cx.run_until_parked();
        drop(save);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "xkeep\nedited\nlast\n"
        );

        set(cx, |options| {
            options.strip_trailing_spaces = StripTrailingSpaces::None;
        });
        type_at(&editor, 0, "  ", cx);
        type_at(&editor, 7, "  ", cx);
        let save = editor.update(cx, |editor, cx| editor.save(cx));
        cx.run_until_parked();
        drop(save);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "  xkeep  \nedited\nlast\n"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[gpui_kit::test]
    fn home_goes_to_the_indent_first_when_smart_home_is_on(cx: &mut TestAppContext) {
        setup(cx);
        let (editor, cx) = cx.add_window_view(|window, cx| {
            FileEditor::from_text(
                Some("main.rs".into()),
                "fn f() {\n    let a;\n}\n",
                window,
                cx,
            )
        });
        draw(cx);
        cx.update(|window, cx| {
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        let cursor = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, cx| editor.editor_state().read(cx).cursor())
        };
        editor.update(cx, |editor, cx| editor.select(17..17, cx));
        cx.simulate_keystrokes("home");
        assert_eq!(cursor(cx), 13, "to the first non-whitespace character");
        cx.simulate_keystrokes("home");
        assert_eq!(cursor(cx), 9, "then to the line start");

        set(cx, |options| options.smart_home = false);
        editor.update(cx, |editor, cx| editor.select(17..17, cx));
        cx.simulate_keystrokes("home");
        assert_eq!(cursor(cx), 9, "plain Home goes to the line start");
    }

    #[gpui_kit::test]
    fn soft_wraps_and_caret_blinking_follow_the_options(cx: &mut TestAppContext) {
        setup(cx);
        let (markdown, cx) = cx.add_window_view(|window, cx| {
            FileEditor::from_text(Some("README.md".into()), "# Read me\n", window, cx)
        });
        let rust = cx.update(|window, cx| {
            gpui_kit::AppContext::new(cx, |cx| {
                FileEditor::from_text(Some("main.rs".into()), "fn main() {}\n", window, cx)
            })
        });
        markdown.read_with(cx, |editor, _| assert!(editor.is_soft_wrapped()));
        rust.read_with(cx, |editor, _| assert!(!editor.is_soft_wrapped()));

        set(cx, |options| {
            options.soft_wrap_files = "*.rs".into();
            options.caret_blinking = false;
        });
        markdown.read_with(cx, |editor, cx| {
            assert!(!editor.is_soft_wrapped());
            assert!(editor.caret_blink_period(cx).is_zero());
        });
        rust.read_with(cx, |editor, _| assert!(editor.is_soft_wrapped()));

        set(cx, |options| {
            options.caret_blinking = true;
            options.caret_blink_period_ms = 800;
            options.soft_wraps = false;
        });
        rust.read_with(cx, |editor, cx| {
            assert!(!editor.is_soft_wrapped());
            assert_eq!(editor.caret_blink_period(cx).as_millis(), 800);
        });
    }

    #[gpui_kit::test]
    fn the_editor_font_follows_the_options(cx: &mut TestAppContext) {
        setup(cx);
        let (_editor, cx) = cx.add_window_view(|window, cx| {
            FileEditor::from_text(Some("main.rs".into()), "fn main() {}\n", window, cx)
        });
        let before = cx.update(|_, cx| editor::EditorMetrics::resolve(cx).font_size());
        set(cx, |options| {
            options.font_size = 20.0;
            options.font_family = "Fira Code".into();
        });
        cx.update(|_, cx| {
            let metrics = editor::EditorMetrics::resolve(cx);
            assert!(metrics.font_size() > before);
            assert_eq!(metrics.family(), "Fira Code");
        });
    }
}

#[gpui_kit::test]
fn find_and_replace_take_input_away_from_the_document(cx: &mut TestAppContext) {
    let (editor, cx) = keymap_editor(cx, "README.md", "one two one", 0);
    for (shortcut, replace) in [("ctrl-f", false), ("ctrl-r", true)] {
        cx.simulate_keystrokes(shortcut);
        draw(cx);
        cx.simulate_keystrokes("o n e");
        draw(cx);
        assert_eq!(text_of(&editor, cx), "one two one");
        editor.read_with(cx, |editor, cx| {
            let session = editor.editor_state().read(cx).search_session();
            assert!(session.open);
            assert_eq!(session.replace_mode, replace);
            assert_eq!(session.query, "one");
            assert_eq!(session.matcher.matched_ranges().len(), 2);
        });
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(text_of(&editor, cx), "one two one");
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.update(|window, cx| {
            assert!(editor.focus_handle(cx).is_focused(window));
            assert!(
                !editor
                    .read(cx)
                    .editor_state()
                    .read(cx)
                    .search_session()
                    .open
            );
        });
    }
}

#[gpui_kit::test]
fn switching_from_find_to_replace_preserves_the_typed_query(cx: &mut TestAppContext) {
    let (editor, cx) = keymap_editor(cx, "README.md", "one two one", 0);
    cx.update(|_, cx| editor.update(cx, |editor, cx| editor.select(0..3, cx)));
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    cx.simulate_keystrokes("t w o");
    draw(cx);
    cx.simulate_keystrokes("ctrl-r");
    draw(cx);
    editor.read_with(cx, |editor, cx| {
        let session = editor.editor_state().read(cx).search_session();
        assert!(session.replace_mode);
        assert_eq!(session.query, "two");
    });
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    cx.simulate_keystrokes("o n e");
    draw(cx);
    editor.read_with(cx, |editor, cx| {
        let session = editor.editor_state().read(cx).search_session();
        assert!(!session.replace_mode);
        assert_eq!(session.query, "one");
    });
    assert_eq!(text_of(&editor, cx), "one two one");
}

#[gpui_kit::test]
fn occurrence_carets_edit_and_undo_together(cx: &mut TestAppContext) {
    let source = "city + city + city";
    let (editor, cx) = keymap_editor(cx, "main.ts", source, 2);
    cx.simulate_keystrokes("alt-j alt-j alt-j");
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |file, cx| {
            file.editor_state().read(cx).selections().len()
        })
    };
    assert_eq!(count(cx), 3);
    cx.simulate_keystrokes("alt-shift-j");
    assert_eq!(count(cx), 2);
    cx.simulate_input("town");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "town + town + city");
    // The engine separates replacing a selection from the subsequent typing.
    // Each undo step must apply to both carets together.
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text_of(&editor, cx), "t + t + city");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text_of(&editor, cx), source);
}

#[gpui_kit::test]
fn expands_template_at_unicode_offset_and_undoes_in_one_step(cx: &mut TestAppContext) {
    let text = "/* café */\n    sout";
    let (editor, cx) = keymap_editor(cx, "main.ts", text, text.len());
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let expanded = "/* café */\n    console.log();";
    assert_eq!(text_of(&editor, cx), expanded);
    assert_eq!(
        editor.read_with(cx, |file, cx| file.editor_state().read(cx).cursor()),
        expanded.find(')').unwrap()
    );
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text_of(&editor, cx), text);
}

#[gpui_kit::test]
fn move_lines_preserves_caret_and_final_newline(cx: &mut TestAppContext) {
    let (editor, cx) = keymap_editor(cx, "foo.rs", "abc\ndef\n", 1);
    cx.simulate_keystrokes("ctrl-shift-down");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "def\nabc\n");
    assert_eq!(
        editor.read_with(cx, |file, cx| file.editor_state().read(cx).cursor()),
        5
    );
}

#[gpui_kit::test]
fn disabling_local_history_stops_recording_without_deleting_snapshots(cx: &mut TestAppContext) {
    setup(cx);
    let dir = scratch_dir("history");
    let path = dir.join("test.txt");
    std::fs::write(&path, "original").unwrap();
    let history = dir.join("history");
    cx.update(|cx| editor::set_history_directory(Some(history.clone()), cx));
    let (editor, cx) = cx.add_window_view(move |window, cx| FileEditor::open(path, window, cx));
    cx.run_until_parked();
    let state = editor.read_with(cx, |editor, _| editor.editor_state().clone());
    for enabled in [true, false] {
        cx.update(|window, cx| {
            let mut options = editor::EditorOptions::get(cx);
            options.local_history = enabled;
            editor::set_editor_options(options, cx);
            state.update(cx, |state, cx| state.insert("edit", window, cx));
        });
        let save = editor.update(cx, |editor, cx| editor.save(cx));
        cx.run_until_parked();
        drop(save);
        assert!(!editor.read_with(cx, |editor, _| editor.is_dirty()));
        let folder = std::fs::read_dir(&history)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let versions: Vec<_> = std::fs::read_dir(folder).unwrap().collect();
        assert_eq!(versions.len(), 1);
        assert!(
            std::fs::read(versions[0].as_ref().unwrap().path())
                .unwrap()
                .ends_with(b"\0original")
        );
    }
    std::fs::remove_dir_all(dir).ok();
}
