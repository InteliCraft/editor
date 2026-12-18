//! Integration tests of the refactoring and hierarchy wiring in the
//! composed application: Ctrl+Alt+H opens the Hierarchy tool window, and
//! the Actions on Save settings reach the editor's save.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, Focusable as _, SharedString, TestAppContext,
};
use intelicraft::{AppOptions, FileTab, Intelicraft, Storage};
use lang_api::lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, Position, Range, SymbolKind,
};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    path_to_uri,
};
use project::ProjectNode;
use workspace::Workspace;

const MAIN_RS: &str = "fn main() {\n    answer();\n}\n\nfn answer() -> u32 {\n    42\n}\n";

fn fixture(dir: &Path) -> PathBuf {
    let root = dir.canonicalize().unwrap().join("sample");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"sample\"\n").unwrap();
    std::fs::write(root.join("src/main.rs"), MAIN_RS).unwrap();
    root
}

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
}

/// `answer` is called by `main`.
struct Calls {
    main: PathBuf,
}

impl Calls {
    fn item(&self, name: &str, line: u32) -> CallHierarchyItem {
        let range = Range::new(
            Position::new(line, 3),
            Position::new(line, 3 + name.len() as u32),
        );
        CallHierarchyItem {
            name: name.to_owned(),
            kind: SymbolKind::FUNCTION,
            tags: None,
            detail: None,
            uri: path_to_uri(&self.main).unwrap(),
            range,
            selection_range: range,
            data: None,
        }
    }
}

impl LanguageService for Calls {
    fn id(&self) -> SharedString {
        "calls".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        capability == Capability::CallHierarchy
    }

    fn open_document(&self, _: &DocumentSnapshot) -> anyhow::Result<()> {
        Ok(())
    }

    fn change_document(&self, _: &DocumentId, _: &DocumentChange) -> anyhow::Result<()> {
        Ok(())
    }

    fn close_document(&self, _: &DocumentId) -> anyhow::Result<()> {
        Ok(())
    }

    fn prepare_call_hierarchy(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<CallHierarchyItem>> {
        ready(vec![self.item("answer", 4)])
    }

    fn incoming_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyIncomingCall>> {
        ready(if item.name == "answer" {
            vec![CallHierarchyIncomingCall {
                from: self.item("main", 0),
                from_ranges: vec![Range::new(Position::new(1, 4), Position::new(1, 10))],
            }]
        } else {
            Vec::new()
        })
    }
}

async fn open(
    cx: &mut TestAppContext,
    root: &Path,
    state: PathBuf,
) -> (AnyWindowHandle, Entity<Workspace>) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(
            AppOptions::in_memory().with_storage(Storage::Dir(state)),
            cx,
        );
    });
    let opened = cx.update(|cx| intelicraft::open_project(root, cx));
    let opened = opened.await.expect("open the project window");
    cx.run_until_parked();
    opened
}

/// The keystroke the active keymap binds to `action`.
fn key_for(action: &str, cx: &App) -> String {
    let keymap = actions::ActiveKeymap::get(cx).expect("an installed keymap");
    keymap
        .shortcuts(action)
        .iter()
        .find_map(|shortcut| match shortcut {
            actions::Shortcut::Keyboard(keys) => keys.to_gpui().ok(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no keyboard shortcut for {action}"))
}

#[gpui_kit::test]
async fn ctrl_alt_h_opens_the_hierarchy_window_on_the_callers(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = fixture(dir.path());
    let (window, workspace) = open(cx, &root, dir.path().join("state")).await;
    let main = root.join("src/main.rs");
    let session = cx.read(|cx| Intelicraft::session(window, cx).expect("a project session"));
    let view = cx.read(|cx| session.read(cx).project_view().clone());
    view.update(cx, |view, cx| view.select_in_project_view(&main, cx));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        let tree = view.read(cx).tree().clone();
        tree.update(cx, |tree, cx| tree.select(&ProjectNode::path(&main), cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let editor = cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx).expect("an active tab");
        FileTab::of(item.as_ref())
            .unwrap()
            .read(cx)
            .editor()
            .clone()
    });
    let service = Arc::new(Calls { main: main.clone() });
    editor.update(cx, |editor, cx| {
        editor.attach_language_service(service, cx).unwrap();
        let caret = MAIN_RS.find("fn answer").unwrap() + 3;
        editor.select(caret..caret, cx);
    });
    cx.update_window(window, |_, window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.render_frame(cx);
        let key = key_for("CallHierarchy", cx);
        window.press(&key, cx);
    })
    .unwrap();
    cx.run_until_parked();

    let manager = cx.read(|cx| workspace.read(cx).tool_windows().clone());
    cx.read(|cx| {
        assert!(
            manager
                .read(cx)
                .is_visible(code_views::HIERARCHY_TOOL_WINDOW)
        )
    });
    let hierarchy = cx.read(|cx| session.read(cx).hierarchy_view().clone());
    cx.read(|cx| {
        let view = hierarchy.read(cx);
        assert_eq!(
            view.title().map(SharedString::as_ref),
            Some("Callers of answer")
        );
        let tree = view.tree().read(cx);
        let root = tree.delegate().root_ids()[0].clone();
        assert_eq!(tree.delegate().child_names(&root, cx), ["main"]);
    });
}
