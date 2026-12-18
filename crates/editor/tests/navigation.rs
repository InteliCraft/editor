//! GPUI tests of the Go to actions and the usage highlights against a fake
//! language service, driven by the keys of the Linux keymap.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use editor::{FileEditor, LoadState, Place, UsagesMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestAppContext, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    SharedLanguageService,
};
use lsp_types::{
    DocumentHighlight, DocumentHighlightKind, GotoDefinitionResponse, Location, Position, Range,
};

const LIB: &str = "pub fn answer() -> u32 {\n    42\n}\n";
const MAIN: &str = "fn main() {\n    let a = answer();\n    let b = answer();\n}\n";

/// Definitions lead from `answer` in main.rs to lib.rs; `answer` in lib.rs
/// is its own declaration. Two implementations, and the read and write
/// occurrences of `answer` in main.rs.
struct FakeService {
    lib: PathBuf,
    main: PathBuf,
}

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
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
        matches!(
            capability,
            Capability::Definition
                | Capability::Implementation
                | Capability::TypeDefinition
                | Capability::References
                | Capability::DocumentHighlight
        )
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

    fn definition(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(Some(GotoDefinitionResponse::Scalar(location(
            &self.lib, 0, 7, 13,
        ))))
    }

    fn implementation(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(Some(GotoDefinitionResponse::Array(vec![
            location(&self.lib, 0, 7, 13),
            location(&self.main, 2, 12, 18),
        ])))
    }

    fn document_highlight(
        &self,
        document: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<DocumentHighlight>> {
        if lang_api::uri_to_path(document.uri()).as_deref() != Some(self.main.as_path()) {
            return ready(Vec::new());
        }
        ready(vec![
            DocumentHighlight {
                range: Range::new(Position::new(1, 12), Position::new(1, 18)),
                kind: Some(DocumentHighlightKind::READ),
            },
            DocumentHighlight {
                range: Range::new(Position::new(2, 12), Position::new(2, 18)),
                kind: Some(DocumentHighlightKind::WRITE),
            },
        ])
    }
}

/// The editor area of the test window: the file editors navigation
/// opened, the active one shown.
#[derive(Default)]
struct Area {
    editors: Vec<Entity<FileEditor>>,
    active: usize,
}

impl Render for Area {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.editors.get(self.active).cloned())
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    lib: PathBuf,
    main: PathBuf,
    area: Entity<Area>,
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
    });
}

/// Opens (or shows) `path` in the area, attached to `service`.
fn open_in(
    area: &Entity<Area>,
    path: &Path,
    service: &SharedLanguageService,
    window: &mut Window,
    cx: &mut gpui_kit::App,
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
            let editor = cx.new(|cx| {
                FileEditor::from_text(
                    Some(path.clone()),
                    &std::fs::read_to_string(&path).unwrap(),
                    window,
                    cx,
                )
            });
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

/// main.rs open and focused, the caret at `caret`; navigation opens files
/// in the same area.
async fn open_main(cx: &mut TestAppContext, caret: usize) -> (Fixture, AnyWindowHandle) {
    setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let lib = root.join("lib.rs");
    let main = root.join("main.rs");
    std::fs::write(&lib, LIB).unwrap();
    std::fs::write(&main, MAIN).unwrap();
    let service: SharedLanguageService = std::sync::Arc::new(FakeService {
        lib: lib.clone(),
        main: main.clone(),
    });
    let area = cx.update(|cx| cx.new(|_| Area::default()));
    let root_area = area.clone();
    let (handle, _) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1280.), px(800.)),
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
    let host_service = service.clone();
    win(cx, handle, |window, cx| {
        editor::set_navigation_host(cx, move |path, window, cx| {
            let area = host_area.upgrade()?;
            Some(open_in(&area, path, &host_service, window, cx))
        });
        let editor = open_in(&area, &main, &service, window, cx);
        editor.update(cx, |editor, cx| editor.select(caret..caret, cx));
    });
    draw(cx, handle);
    (
        Fixture {
            _dir: dir,
            lib,
            main,
            area,
        },
        handle,
    )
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

fn active(fixture: &Fixture, cx: &mut TestAppContext) -> Entity<FileEditor> {
    cx.read(|cx| {
        let area = fixture.area.read(cx);
        area.editors[area.active].clone()
    })
}

fn place(fixture: &Fixture, cx: &mut TestAppContext) -> Place {
    let editor = active(fixture, cx);
    cx.read(|cx| editor.read(cx).place(cx).unwrap())
}

/// The offset of `answer` on line 1 of main.rs.
const ANSWER_IN_MAIN: usize = 24;

#[gpui_kit::test]
async fn ctrl_b_opens_the_declaration_in_another_file_and_back_returns(cx: &mut TestAppContext) {
    let (fixture, handle) = open_main(cx, ANSWER_IN_MAIN + 2).await;
    let from = place(&fixture, cx);
    assert_eq!(from.path, fixture.main);

    press(cx, handle, "ctrl-b");
    let to = place(&fixture, cx);
    assert_eq!(to.path, fixture.lib, "Ctrl+B opened lib.rs");
    assert_eq!(to.position, Position::new(0, 7), "at `answer`");
    let editor = active(&fixture, cx);
    assert_eq!(
        cx.read(|cx| editor.read(cx).load_state().clone()),
        LoadState::Loaded
    );

    win(cx, handle, |window, cx| {
        assert!(editor::go_back(Some(to.clone()), window, cx));
    });
    draw(cx, handle);
    assert_eq!(place(&fixture, cx), from, "Back returns to the call");
}

#[gpui_kit::test]
async fn several_implementations_open_the_chooser(cx: &mut TestAppContext) {
    let (fixture, handle) = open_main(cx, ANSWER_IN_MAIN + 2).await;

    press(cx, handle, "ctrl-alt-b");
    let chooser = cx
        .read(editor::open_target_chooser)
        .expect("the chooser opened");
    let (title, rows) = cx.read(|cx| {
        let chooser = chooser.read(cx);
        (chooser.title().clone(), chooser.rows())
    });
    drop(chooser);
    assert_eq!(title.as_ref(), "Choose Implementation of answer (2 found)");
    assert_eq!(
        rows,
        [
            ("pub fn answer() -> u32 {".into(), "lib.rs:1".into()),
            ("let b = answer();".into(), "main.rs:3".into()),
        ]
    );

    press(cx, handle, "down enter");
    assert!(
        cx.read(editor::open_target_chooser).is_none(),
        "Enter closes it"
    );
    let to = place(&fixture, cx);
    assert_eq!(
        (to.path, to.position),
        (fixture.main.clone(), Position::new(2, 12))
    );
}

#[gpui_kit::test]
async fn ctrl_b_on_the_declaration_shows_its_usages(cx: &mut TestAppContext) {
    let (fixture, handle) = open_main(cx, ANSWER_IN_MAIN + 2).await;
    let shown: Rc<RefCell<Vec<(UsagesMode, SharedString)>>> = Rc::default();
    let record = shown.clone();
    cx.update(|cx| {
        editor::set_usages_host(cx, move |query, mode, _, _| {
            record.borrow_mut().push((mode, query.symbol().clone()));
        })
    });
    press(cx, handle, "ctrl-b");
    assert_eq!(place(&fixture, cx).path, fixture.lib);
    assert!(shown.borrow().is_empty());

    // On `answer` in lib.rs, its own declaration.
    press(cx, handle, "ctrl-b");
    assert_eq!(*shown.borrow(), [(UsagesMode::Popup, "answer".into())]);

    // Alt+F7, and Ctrl+Alt+7 (Show Usages in the XWin keymap), ask too.
    press(cx, handle, "alt-f7 ctrl-alt-7");
    assert_eq!(
        shown.borrow()[1..],
        [
            (UsagesMode::FindWindow, "answer".into()),
            (UsagesMode::Popup, "answer".into())
        ]
    );
}

#[gpui_kit::test]
async fn the_identifier_under_the_caret_is_highlighted_once_the_caret_rests(
    cx: &mut TestAppContext,
) {
    let (fixture, handle) = open_main(cx, ANSWER_IN_MAIN + 2).await;
    let editor = active(&fixture, cx);
    let highlights = |cx: &mut TestAppContext| cx.read(|cx| editor.read(cx).usage_highlights());

    // The caret moves onto `answer`: highlights after the daemon's delay.
    editor.update(cx, |editor, cx| {
        editor.select(ANSWER_IN_MAIN + 1..ANSWER_IN_MAIN + 1, cx)
    });
    draw(cx, handle);
    cx.executor().advance_clock(Duration::from_millis(500));
    draw(cx, handle);
    let (caret, persistent) = highlights(cx);
    assert_eq!(caret, [24..30, 46..52]);
    assert!(persistent.is_empty());

    // Highlight Usages in File keeps them until Escape.
    press(cx, handle, "ctrl-shift-f7");
    assert_eq!(highlights(cx).1, [24..30, 46..52]);
    press(cx, handle, "escape");
    assert!(highlights(cx).1.is_empty());

    // Typing removes the highlights.
    win(cx, handle, |window, cx| window.input("x", cx));
    draw(cx, handle);
    assert!(highlights(cx).0.is_empty());
}
