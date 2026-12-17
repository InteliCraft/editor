//! The `app` scene: the composed IDE frame, as `cargo run -p intelicraft`
//! builds it, over a fixture Rust project: the Project view with the tree,
//! two file editor tabs, and the status bar following the caret.

use std::fs;
use std::path::PathBuf;

use editor::FileEditorEvent;
use gpui_kit::{AnyView, App, Focusable as _, Window};
use intelicraft::{AppOptions, Intelicraft};

/// The file shown in the active tab.
const STORE_RS: &str = include_str!("../fixtures/editor_sample.rs.txt");

const MAIN_RS: &str = "\
mod store;

use store::Store;

fn main() {
    let mut store = Store::new(\"inventory\");
    store.put(\"widgets\", b\"42\").expect(\"a small value\");
    println!(\"{} entries\", store.len());
}
";

/// The fixture: a small Cargo package with a built `target/`.
const FILES: &[(&str, &str)] = &[
    (".git/HEAD", "ref: refs/heads/main\n"),
    (".gitignore", "/target\n"),
    (
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("Cargo.lock", "version = 4\n"),
    ("README.md", "# inventory\n"),
    ("src/main.rs", MAIN_RS),
    ("src/store.rs", STORE_RS),
    ("tests/store.rs", "#[test]\nfn puts_and_gets() {}\n"),
    ("target/CACHEDIR.TAG", "\n"),
];

/// Writes the fixture under the system temp folder, replacing an older
/// copy, and returns its root.
fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-app")
        .join("inventory");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    for (path, text) in FILES {
        let file = root.join(path);
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, text)?;
    }
    root.canonicalize()
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    // Nothing of the user's is read or written, and no plugin or language
    // server runs.
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    intelicraft::open_file(&workspace, &root.join("src/main.rs"), window, cx);
    let store = root.join("src/store.rs");
    let tab = intelicraft::open_file(&workspace, &store, window, cx);

    // Once the file is in the editor: the caret inside `new`, and the file
    // selected in the Project view.
    let editor = tab.read(cx).editor().clone();
    cx.subscribe(&editor, |editor, event: &FileEditorEvent, cx| {
        if let FileEditorEvent::Loaded = event {
            let caret = STORE_RS
                .find("Self { name")
                .map_or(0, |offset| offset + "Self { name".len());
            editor.update(cx, |editor, cx| editor.select(caret..caret, cx));
        }
    })
    .detach();
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let view = session.read(cx).project_view().clone();
        view.update(cx, |view, cx| view.select_in_project_view(store, cx));
    }
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
