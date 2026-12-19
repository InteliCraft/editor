//! UI integration tests of the Hierarchy tool window: a real view beside a
//! real file editor in a headless window, a fake language service for the
//! hierarchy, driven by IntelliJ's keys (Ctrl+Alt+H, Ctrl+H).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use code_views::{HierarchyKind, HierarchyView};
use editor::FileEditor;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Entity, Focusable as _, IntoElement, Render, SharedString,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use lang_api::lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, Position, Range,
    SymbolKind, TypeHierarchyItem, Uri,
};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    path_to_uri,
};

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
}

fn main_path() -> PathBuf {
    std::env::temp_dir().join("intelicraft-hierarchy-main.rs")
}

fn uri() -> Uri {
    path_to_uri(&main_path()).unwrap()
}

fn line(line: u32) -> Range {
    Range::new(Position::new(line, 3), Position::new(line, 6))
}

fn call(name: &str, at: u32) -> CallHierarchyItem {
    CallHierarchyItem {
        name: name.to_owned(),
        kind: SymbolKind::FUNCTION,
        tags: None,
        detail: Some("crate".to_owned()),
        uri: uri(),
        range: line(at),
        selection_range: line(at),
        data: None,
    }
}

fn type_item(name: &str, at: u32) -> TypeHierarchyItem {
    TypeHierarchyItem {
        name: name.to_owned(),
        kind: SymbolKind::INTERFACE,
        tags: None,
        detail: None,
        uri: uri(),
        range: line(at),
        selection_range: line(at),
        data: None,
    }
}

/// `add` is called twice by `main` and once by `helper`, which `main`
/// calls; `add` calls `checked_add`. `Shape` has the subtypes `Circle` and
/// `Square` and the supertype `Drawable`.
struct FakeHierarchy;

impl LanguageService for FakeHierarchy {
    fn id(&self) -> SharedString {
        "fake-hierarchy".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::CallHierarchy | Capability::TypeHierarchy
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

    fn prepare_call_hierarchy(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<CallHierarchyItem>> {
        ready(vec![call("add", 0)])
    }

    fn incoming_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyIncomingCall>> {
        let incoming = |from: CallHierarchyItem, sites: usize| CallHierarchyIncomingCall {
            from,
            from_ranges: vec![line(9); sites],
        };
        ready(match item.name.as_str() {
            "add" => vec![incoming(call("main", 4), 2), incoming(call("helper", 2), 1)],
            "helper" => vec![incoming(call("main", 4), 1)],
            _ => Vec::new(),
        })
    }

    fn outgoing_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyOutgoingCall>> {
        ready(match item.name.as_str() {
            "add" => vec![CallHierarchyOutgoingCall {
                to: call("checked_add", 7),
                from_ranges: vec![line(1)],
            }],
            _ => Vec::new(),
        })
    }

    fn prepare_type_hierarchy(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(vec![type_item("Shape", 0)])
    }

    fn subtypes(&self, item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(match item.name.as_str() {
            "Shape" => vec![type_item("Circle", 3), type_item("Square", 5)],
            _ => Vec::new(),
        })
    }

    fn supertypes(&self, item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(match item.name.as_str() {
            "Shape" => vec![type_item("Drawable", 8)],
            _ => Vec::new(),
        })
    }
}

/// The editor and the Hierarchy view; Ctrl+Alt+H and Ctrl+H reach the
/// registry's handlers here, as they reach the workspace's in the app.
struct Root {
    editor: Entity<FileEditor>,
    hierarchy: Entity<HierarchyView>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .on_action(actions::handle_run_action)
            .child(div().size_full().child(self.editor.clone()))
            .child(div().size_full().child(self.hierarchy.clone()))
    }
}

const TEXT: &str =
    "fn add() {}\n\nfn helper() {}\n\nfn main() {}\n\n\nfn checked_add() {}\nfn Drawable\n";

async fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Root>) {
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
    std::fs::write(main_path(), TEXT).unwrap();
    let (window, root) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1200.), px(600.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let editor =
                        cx.new(|cx| FileEditor::from_text(Some(main_path()), TEXT, window, cx));
                    let hierarchy = cx.new(|cx| HierarchyView::new(window, cx));
                    cx.new(|_| Root { editor, hierarchy })
                },
            )
        })
        .await
        .unwrap();
    let (editor, hierarchy) =
        root.read_with(cx, |root, _| (root.editor.clone(), root.hierarchy.clone()));
    editor.update(cx, |editor, cx| {
        editor
            .attach_language_service(Arc::new(FakeHierarchy), cx)
            .unwrap();
        editor.select(4..4, cx);
    });
    cx.update(|cx| {
        let registry = actions::ActionRegistry::global_mut(cx);
        let (call_editor, call_view) = (editor.clone(), hierarchy.clone());
        registry.on_run("CallHierarchy", move |_, cx| {
            call_view.update(cx, |view, cx| view.show_call_hierarchy(&call_editor, cx));
        });
        let (type_editor, type_view) = (editor.clone(), hierarchy.clone());
        registry.on_run("TypeHierarchy", move |_, cx| {
            type_view.update(cx, |view, cx| view.show_type_hierarchy(&type_editor, cx));
        });
    });
    focus_editor(window, &root, cx);
    (window, root)
}

fn focus_editor(window: AnyWindowHandle, root: &Entity<Root>, cx: &mut TestAppContext) {
    let editor = root.read_with(cx, |root, _| root.editor.clone());
    cx.update_window(window, |_, window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    })
    .unwrap();
    settle(window, cx);
}

fn settle(window: AnyWindowHandle, cx: &mut TestAppContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.background_executor.run_until_parked();
    }
}

fn press(window: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| window.press(key, cx))
        .unwrap();
    settle(window, cx);
}

/// The visible rows: names indented by depth.
fn rows(root: &Entity<Root>, cx: &mut TestAppContext) -> Vec<String> {
    root.read_with(cx, |root, cx| {
        let tree = root.hierarchy.read(cx).tree().read(cx);
        tree.visible_nodes()
            .map(|id| {
                let node = tree.node(id).unwrap();
                let depth = id_depth(id);
                format!("{}{}", "  ".repeat(depth), node.label())
            })
            .collect()
    })
}

fn id_depth(id: &code_views::HierarchyNodeId) -> usize {
    format!("{id:?}").matches('/').count()
}

#[gpui_kit::test]
async fn ctrl_alt_h_shows_the_callers_and_expands_lazily(cx: &mut TestAppContext) {
    let (window, root) = open(cx).await;
    press(window, "ctrl-alt-h", cx);
    let hierarchy = root.read_with(cx, |root, _| root.hierarchy.clone());
    assert_eq!(
        hierarchy.read_with(cx, |view, _| view.title().cloned()),
        Some(SharedString::from("Callers of add"))
    );
    assert_eq!(rows(&root, cx), ["add", "  main", "  helper"]);
    let secondary = root.read_with(cx, |root, cx| {
        let tree = root.hierarchy.read(cx).tree().read(cx);
        let main = tree.visible_nodes().nth(1).unwrap().clone();
        tree.node(&main).unwrap().secondary_text().cloned()
    });
    assert_eq!(secondary, Some(SharedString::from("(crate)  (2 usages)")));

    // Expanding `helper` asks for its callers.
    let helper = root.read_with(cx, |root, cx| {
        root.hierarchy
            .read(cx)
            .tree()
            .read(cx)
            .visible_nodes()
            .nth(2)
            .unwrap()
            .clone()
    });
    hierarchy.update(cx, |view, cx| {
        view.tree().update(cx, |tree, cx| tree.expand(&helper, cx))
    });
    settle(window, cx);
    assert_eq!(rows(&root, cx), ["add", "  main", "  helper", "    main"]);

    // The Callee toggle re-roots on the same element.
    hierarchy.update(cx, |view, cx| view.set_kind(HierarchyKind::Callees, cx));
    settle(window, cx);
    assert_eq!(
        hierarchy.read_with(cx, |view, _| view.title().cloned()),
        Some(SharedString::from("Callees of add"))
    );
    assert_eq!(rows(&root, cx), ["add", "  checked_add"]);
}

#[gpui_kit::test]
async fn enter_on_a_node_opens_its_element(cx: &mut TestAppContext) {
    let (window, root) = open(cx).await;
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let record = opened.clone();
    let editor = root.read_with(cx, |root, _| root.editor.clone());
    cx.update(|cx| {
        editor::set_navigation_host(cx, move |path, _, _| {
            *record.borrow_mut() = Some(path.to_path_buf());
            Some(editor.clone())
        });
    });
    press(window, "ctrl-alt-h", cx);
    let hierarchy = root.read_with(cx, |root, _| root.hierarchy.clone());
    cx.update_window(window, |_, window, cx| {
        let focus = hierarchy.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    })
    .unwrap();
    press(window, "down", cx);
    press(window, "enter", cx);
    assert_eq!(opened.borrow().clone(), Some(main_path()));
    // `main` is on line 5: the caret goes to its name.
    let caret = root.read_with(cx, |root, cx| root.editor.read(cx).caret());
    assert_eq!(caret, (5, 4));
}

#[gpui_kit::test]
async fn ctrl_h_shows_the_subtypes_and_supertypes(cx: &mut TestAppContext) {
    let (window, root) = open(cx).await;
    press(window, "ctrl-h", cx);
    let hierarchy = root.read_with(cx, |root, _| root.hierarchy.clone());
    assert_eq!(
        hierarchy.read_with(cx, |view, _| view.title().cloned()),
        Some(SharedString::from("Subtypes of Shape"))
    );
    assert_eq!(rows(&root, cx), ["Shape", "  Circle", "  Square"]);
    hierarchy.update(cx, |view, cx| view.set_kind(HierarchyKind::Supertypes, cx));
    settle(window, cx);
    assert_eq!(rows(&root, cx), ["Shape", "  Drawable"]);
}
