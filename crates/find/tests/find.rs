//! UI integration tests of Find Usages, Show Usages and Find/Replace in
//! Files against a fake language service and a temporary project.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use editor::{FileEditor, Place};
use find::{FindPopup, FindToolWindow, UsageNode, UsageView};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    SharedLanguageService,
};
use lsp_types::{Location, Position, Range};

const LIB: &str = "pub fn answer() -> u32 {\n    42\n}\n";
const MAIN: &str = "fn main() {\n    let a = answer();\n    let b = answer();\n}\n";

/// `answer` is used twice in main.rs and declared in lib.rs.
struct FakeService {
    lib: PathBuf,
    main: PathBuf,
}

fn location(path: &Path, line: u32, start: u32, end: u32) -> Location {
    Location::new(
        lang_api::path_to_uri(path).unwrap(),
        Range::new(Position::new(line, start), Position::new(line, end)),
    )
}

impl LanguageService for FakeService {
    fn id(&self) -> SharedString {
        "fake".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(capability, Capability::References)
    }

    fn open_document(&self, _: &DocumentSnapshot) -> Result<()> {
        Ok(())
    }

    fn change_document(&self, _: &DocumentId, _: &DocumentChange) -> Result<()> {
        Ok(())
    }

    fn close_document(&self, _: &DocumentId) -> Result<()> {
        Ok(())
    }

    fn references(&self, _: &DocumentId, _: Position, _: bool) -> LangFuture<Vec<Location>> {
        Box::pin(futures::future::ready(Ok(vec![
            location(&self.main, 2, 12, 18),
            location(&self.main, 1, 12, 18),
            location(&self.lib, 0, 7, 13),
        ])))
    }
}

/// The test window: the editors navigation opened, the active one shown,
/// and the Find tool window under them.
struct Area {
    editors: Vec<Entity<FileEditor>>,
    active: usize,
    find: Entity<FindToolWindow>,
}

impl Render for Area {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(actions::handle_run_action)
            .child(
                div()
                    .h_1_2()
                    .children(self.editors.get(self.active).cloned()),
            )
            .child(div().h_1_2().child(self.find.clone()))
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    lib: PathBuf,
    main: PathBuf,
    area: Entity<Area>,
    handle: AnyWindowHandle,
}

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        let keymap = actions::KeymapLibrary::bundled()
            .and_then(|library| library.resolve(actions::LINUX_DEFAULT_KEYMAP))
            .unwrap();
        actions::install_keymap(&keymap, cx);
        ij_ui::init(cx);
        editor::init(cx);
        find::init(cx);
    });
}

fn open_in(
    area: &Entity<Area>,
    path: &Path,
    service: &SharedLanguageService,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FileEditor> {
    let existing = area
        .read(cx)
        .editors
        .iter()
        .position(|editor| editor.read(cx).path() == Some(path));
    let editor = match existing {
        Some(ix) => {
            area.update(cx, |area, cx| {
                area.active = ix;
                cx.notify();
            });
            area.read(cx).editors[ix].clone()
        }
        None => {
            let path = path.to_path_buf();
            let text = std::fs::read_to_string(&path).unwrap();
            let editor = cx.new(|cx| FileEditor::from_text(Some(path), &text, window, cx));
            editor
                .update(cx, |editor, cx| {
                    editor.attach_language_service(service.clone(), cx)
                })
                .unwrap();
            editor::track_open_editor(&editor, cx);
            area.update(cx, |area, cx| {
                area.editors.push(editor.clone());
                area.active = area.editors.len() - 1;
                cx.notify();
            });
            editor
        }
    };
    let focus = editor.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
    editor
}

/// A project with lib.rs and main.rs; main.rs open with the caret on
/// `answer`.
async fn open_project(cx: &mut TestAppContext) -> Fixture {
    setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("sample");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let lib = root.join("src/lib.rs");
    let main = root.join("src/main.rs");
    std::fs::write(&lib, LIB).unwrap();
    std::fs::write(&main, MAIN).unwrap();
    let service: SharedLanguageService = std::sync::Arc::new(FakeService {
        lib: lib.clone(),
        main: main.clone(),
    });
    let find_root = root.clone();
    let area = cx.update(|cx| {
        let find = cx.new(|cx| FindToolWindow::new(find_root, cx));
        cx.new(|_| Area {
            editors: Vec::new(),
            active: 0,
            find,
        })
    });
    let root_area = area.clone();
    let (handle, _) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1280.), px(900.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |_, _| root_area.clone(),
            )
        })
        .await
        .expect("open the test window");
    let host_area = area.downgrade();
    win(cx, handle, |window, cx| {
        let find = area.read(cx).find.clone();
        find::set_find_tool_window(window, find, cx);
        let host_service = service.clone();
        editor::set_navigation_host(cx, move |path, window, cx| {
            let area = host_area.upgrade()?;
            Some(open_in(&area, path, &host_service, window, cx))
        });
        let editor = open_in(&area, &main, &service, window, cx);
        editor.update(cx, |editor, cx| editor.select(26..26, cx));
    });
    draw(cx, handle);
    Fixture {
        _dir: dir,
        root,
        lib,
        main,
        area,
        handle,
    }
}

fn win<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap()
}

fn draw(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    win(cx, handle, |window, cx| window.render_frame(cx));
    cx.run_until_parked();
}

fn press(cx: &mut TestAppContext, handle: AnyWindowHandle, keys: &str) {
    for key in keys.split(' ') {
        win(cx, handle, |window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        });
        cx.run_until_parked();
    }
    draw(cx, handle);
}

fn place(fixture: &Fixture, cx: &mut TestAppContext) -> Place {
    cx.read(|cx| {
        let area = fixture.area.read(cx);
        area.editors[area.active].read(cx).place(cx).unwrap()
    })
}

fn find_tab(fixture: &Fixture, cx: &mut TestAppContext) -> Entity<UsageView> {
    cx.read(|cx| {
        let find = fixture.area.read(cx).find.clone();
        find.read(cx).selected_tab(cx).expect("a Find tab")
    })
}

fn text(editor: &Entity<FileEditor>, cx: &mut TestAppContext) -> String {
    cx.read(|cx| editor.read(cx).editor_state().read(cx).text().to_string())
}

#[gpui_kit::test]
async fn alt_f7_fills_the_find_window_and_enter_opens_a_usage(cx: &mut TestAppContext) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;

    press(cx, handle, "alt-f7");
    let tab = find_tab(&fixture, cx);
    let (title, usages, rows, preview) = cx.read(|cx| {
        let view = tab.read(cx);
        let rows: Vec<String> = view
            .tree()
            .read(cx)
            .visible_nodes()
            .map(|node| {
                let shown = view.tree().read(cx).node(node).unwrap();
                format!(
                    "{}{}",
                    shown.label(),
                    shown
                        .secondary_text()
                        .map(|count| format!(" ({count})"))
                        .unwrap_or_default()
                )
            })
            .collect();
        (
            view.title().clone(),
            view.usages(cx).len(),
            rows,
            view.preview_path().map(Path::to_path_buf),
        )
    });
    assert_eq!(title.as_ref(), "answer in Project Files");
    assert_eq!(usages, 3);
    assert_eq!(
        rows,
        [
            "answer",
            "Usages in Project Files (3 results)",
            "sample (3 results)",
            "src (3 results)",
            "lib.rs (1 result)",
            "pub fn answer() -> u32 {",
            "main.rs (2 results)",
            "let a = answer();",
            "let b = answer();",
        ]
    );
    assert_eq!(
        preview,
        Some(fixture.lib.clone()),
        "the first usage is previewed"
    );

    // The tree has focus: Down twice reaches main.rs's first usage, and
    // Enter opens it.
    let focused = win(cx, handle, |window, cx| {
        tab.read(cx)
            .tree()
            .read(cx)
            .focus_handle()
            .is_focused(window)
    });
    assert!(focused, "Find Usages focuses the usage tree");
    press(cx, handle, "down down enter");
    let to = place(&fixture, cx);
    assert_eq!(
        (to.path, to.position),
        (fixture.main.clone(), Position::new(1, 12))
    );

    // Next Occurrence (Ctrl+Alt+Down) goes on from the selection.
    press(cx, handle, "ctrl-alt-down");
    assert_eq!(place(&fixture, cx).position, Position::new(2, 12));
    let export = cx.read(|cx| tab.read(cx).export_text(cx));
    assert!(export.contains("main.rs  (2 results)"), "{export}");
    let _ = UsageNode::Usages;
}

#[gpui_kit::test]
async fn ctrl_alt_f7_shows_the_usages_popup(cx: &mut TestAppContext) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;

    // Show Usages is Ctrl+Alt+7 in the XWin keymap.
    press(cx, handle, "ctrl-alt-7");
    let popup = cx.read(find::open_show_usages).expect("the popup opened");
    let (count, locations) = cx.read(|cx| {
        let popup = popup.read(cx);
        (
            popup.count_text(),
            popup
                .usages()
                .iter()
                .map(|usage| usage.location().to_string())
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(count.as_ref(), "3 usages");
    assert_eq!(locations, ["lib.rs:1", "main.rs:2", "main.rs:3"]);

    press(cx, handle, "down");
    assert_eq!(cx.read(|cx| popup.read(cx).selected()), 1);

    // Open in Find Window: the same usages in a Find tab.
    win(cx, handle, |window, cx| {
        popup.update(cx, |popup, cx| popup.open_in_find_window(window, cx));
    });
    draw(cx, handle);
    assert!(
        !win(cx, handle, |window, cx| window.has_active_dialog(cx)),
        "the popup closed"
    );
    let tab = find_tab(&fixture, cx);
    assert_eq!(cx.read(|cx| tab.read(cx).usages(cx).len()), 3);

    // Again, and Enter opens the selected usage.
    win(cx, handle, |window, cx| {
        let editor = fixture.area.read(cx).editors[0].clone();
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    press(cx, handle, "ctrl-alt-7");
    press(cx, handle, "down down enter");
    let to = place(&fixture, cx);
    assert_eq!(
        (to.path, to.position),
        (fixture.main.clone(), Position::new(2, 12))
    );
}

fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    // The search runs on a real background thread.
    for _ in 0..50 {
        let searching = cx.read(|cx| {
            FindPopup::open_popup(cx).is_some_and(|popup| popup.read(cx).is_searching())
        });
        if !searching {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
    draw(cx, handle);
}

#[gpui_kit::test]
async fn invalid_regex_stays_in_the_popup_until_corrected(cx: &mut TestAppContext) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;
    std::fs::write(
        fixture.root.join("notes.txt"),
        "a[b
",
    )
    .unwrap();
    let popup = win(cx, handle, |window, cx| {
        find::open_find_popup_in(fixture.root.clone(), true, window, cx)
    });
    draw(cx, handle);
    win(cx, handle, |window, cx| {
        popup.update(cx, |popup, cx| {
            popup.set_options(false, false, true, window, cx);
        });
        window.input("[", cx);
    });
    settle(cx, handle);
    win(cx, handle, |window, cx| {
        assert!(window.try_find("find-search-error").is_some());
        popup.update(cx, |popup, cx| popup.replace_all(window, cx));
        assert!(window.has_active_dialog(cx));
    });
    press(cx, handle, "ctrl-enter");
    win(cx, handle, |window, cx| {
        assert!(window.has_active_dialog(cx));
        popup.update(cx, |popup, cx| {
            popup.set_options(false, false, false, window, cx)
        });
    });
    settle(cx, handle);
    win(cx, handle, |window, cx| {
        assert!(window.try_find("find-search-error").is_none());
        assert!(
            popup
                .read(cx)
                .results()
                .iter()
                .any(|usage| usage.file_name() == "notes.txt")
        );
    });
}

#[gpui_kit::test]
async fn find_in_files_lists_matches_and_opens_them(cx: &mut TestAppContext) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;
    std::fs::write(fixture.root.join("notes.txt"), "the answer is 42\n").unwrap();

    let root = fixture.root.clone();
    let popup = win(cx, handle, |window, cx| {
        find::open_find_popup_in(root, false, window, cx)
    });
    draw(cx, handle);
    win(cx, handle, |window, cx| window.input("answer", cx));
    settle(cx, handle);
    let found: Vec<(String, u32)> = cx.read(|cx| {
        popup
            .read(cx)
            .results()
            .iter()
            .map(|usage| (usage.file_name(), usage.line()))
            .collect()
    });
    assert_eq!(
        found,
        [
            ("notes.txt".to_owned(), 0),
            ("lib.rs".to_owned(), 0),
            ("main.rs".to_owned(), 1),
            ("main.rs".to_owned(), 2)
        ]
    );

    // Match Case and Words narrow it; Down and Enter open a result.
    win(cx, handle, |window, cx| {
        popup.update(cx, |popup, cx| {
            popup.set_options(true, true, false, window, cx)
        });
    });
    settle(cx, handle);
    assert_eq!(cx.read(|cx| popup.read(cx).results().len()), 4);
    press(cx, handle, "down enter");
    let to = place(&fixture, cx);
    assert_eq!(
        (to.path, to.position),
        (fixture.lib.clone(), Position::new(0, 7))
    );
    assert!(
        !win(cx, handle, |window, cx| window.has_active_dialog(cx)),
        "Enter closed the popup"
    );
    drop(popup);

    // Ctrl+Enter: Open in Find Window.
    let root = fixture.root.clone();
    let popup = win(cx, handle, |window, cx| {
        find::open_find_popup_in(root, false, window, cx)
    });
    settle(cx, handle);
    assert_eq!(
        cx.read(|cx| popup.read(cx).model().query().to_owned()),
        "answer"
    );
    press(cx, handle, "ctrl-enter");
    for _ in 0..50 {
        cx.run_until_parked();
        let done = cx.read(|cx| {
            let find = fixture.area.read(cx).find.clone();
            find.read(cx)
                .selected_tab(cx)
                .is_some_and(|tab| !tab.read(cx).is_searching())
        });
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let tab = find_tab(&fixture, cx);
    let (title, count) =
        cx.read(|cx| (tab.read(cx).title().clone(), tab.read(cx).usages(cx).len()));
    assert_eq!(title.as_ref(), "Occurrences of 'answer'");
    assert_eq!(count, 4);
}

#[gpui_kit::test]
async fn replace_in_files_changes_two_files_with_one_undo(cx: &mut TestAppContext) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;
    // Both files open, main.rs focused.
    let (main, lib) = win(cx, handle, |window, cx| {
        let navigate = |path: &Path, window: &mut Window, cx: &mut App| {
            editor::open_place(
                &Place {
                    path: path.to_path_buf(),
                    position: Position::new(0, 0),
                },
                window,
                cx,
            )
            .unwrap()
        };
        let lib = navigate(&fixture.lib, window, cx);
        let main = navigate(&fixture.main, window, cx);
        (main, lib)
    });
    draw(cx, handle);

    let root = fixture.root.clone();
    let popup = win(cx, handle, |window, cx| {
        find::open_find_popup_in(root, true, window, cx)
    });
    draw(cx, handle);
    win(cx, handle, |window, cx| {
        window.input("answer", cx);
        let replacement = popup.read(cx).replacement_input().clone();
        replacement.update(cx, |input, cx| input.set_value("reply", window, cx));
    });
    settle(cx, handle);
    assert_eq!(cx.read(|cx| popup.read(cx).results().len()), 3);

    win(cx, handle, |window, cx| {
        popup.update(cx, |popup, cx| popup.replace_all(window, cx));
    });
    for _ in 0..50 {
        cx.run_until_parked();
        if text(&main, cx).contains("reply") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    draw(cx, handle);
    assert_eq!(
        text(&main, cx),
        "fn main() {\n    let a = reply();\n    let b = reply();\n}\n"
    );
    assert_eq!(text(&lib, cx), "pub fn reply() -> u32 {\n    42\n}\n");

    // One Undo in main.rs reverts both files.
    win(cx, handle, |window, cx| {
        let focus = main.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    press(cx, handle, "ctrl-z");
    assert_eq!(text(&main, cx), MAIN);
    assert_eq!(text(&lib, cx), LIB);
}

#[gpui_kit::test]
async fn the_rename_preview_lists_the_changes_and_do_refactor_applies_them(
    cx: &mut TestAppContext,
) {
    let fixture = open_project(cx).await;
    let handle = fixture.handle;
    let (main, lib) = win(cx, handle, |window, cx| {
        let open = |path: &Path, window: &mut Window, cx: &mut App| {
            editor::open_place(
                &Place {
                    path: path.to_path_buf(),
                    position: Position::new(0, 0),
                },
                window,
                cx,
            )
            .unwrap()
        };
        (
            open(&fixture.main, window, cx),
            open(&fixture.lib, window, cx),
        )
    });
    draw(cx, handle);

    let edit_at = |line: u32, character: u32| {
        lsp_types::TextEdit::new(
            Range::new(
                Position::new(line, character),
                Position::new(line, character + 6),
            ),
            "reply".into(),
        )
    };
    let uri = |path: &Path| lang_api::path_to_uri(path).unwrap();
    let edit = lsp_types::WorkspaceEdit::new(
        [
            (uri(&fixture.lib), vec![edit_at(0, 7)]),
            (uri(&fixture.main), vec![edit_at(1, 12), edit_at(2, 12)]),
        ]
        .into_iter()
        .collect(),
    );
    win(cx, handle, |window, cx| {
        find::show_refactoring_preview(edit, "Rename".into(), window, cx)
    });
    draw(cx, handle);
    let tab = find_tab(&fixture, cx);
    assert!(cx.read(|cx| tab.read(cx).is_refactoring_preview()));
    // Nothing changes until Do Refactor.
    assert_eq!(text(&main, cx), MAIN);

    win(cx, handle, |window, cx| {
        tab.update(cx, |tab, cx| tab.do_refactor(window, cx))
    });
    draw(cx, handle);
    assert_eq!(
        text(&main, cx),
        "fn main() {\n    let a = reply();\n    let b = reply();\n}\n"
    );
    assert_eq!(text(&lib, cx), "pub fn reply() -> u32 {\n    42\n}\n");
    let tabs = cx.read(|cx| {
        let find = fixture.area.read(cx).find.clone();
        find.read(cx).selected_tab(cx)
    });
    assert!(tabs.is_none(), "Do Refactor closed the preview tab");
}
