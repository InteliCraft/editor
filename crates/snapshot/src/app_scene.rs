//! The `app` scene: the composed IDE frame, as `cargo run -p intelicraft`
//! builds it, over a fixture Rust project: the Project view with the tree,
//! two file editor tabs, and the status bar following the caret.

use std::fs;
use std::path::PathBuf;

use editor::FileEditorEvent;
use gpui_kit::{AnyView, App, Focusable as _, Window, WindowButton};
use intelicraft::{AppOptions, Intelicraft};
use workspace::{FrameButtons, ToolWindowAnchor};

/// The Project tool window's share of the tool window pane in the
/// references.
const PROJECT_WEIGHT: f32 = 462. / 1202.;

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
    // IntelliJ creates `.idea` when it opens the folder.
    (".idea/.gitignore", "/workspace.xml\n"),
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
///
/// `cargo xtask visual-diff` points the temp folder at
/// `.cache/visual-fixtures`, and the IntelliJ references were captured from
/// `.cache/visual-fixtures/inventory`: the fixture goes to that very path, so
/// the root's location text matches the references. Anywhere else it keeps a folder of its own.
/// With `nested`, the fixture always goes to `intelicraft-snapshot-app/inventory`
/// under the temp folder, where the Search Everywhere reference found it.
fn write_fixture(nested: bool) -> std::io::Result<PathBuf> {
    let temp = std::env::temp_dir();
    let root = if temp.ends_with("visual-fixtures") && !nested {
        temp.join("inventory")
    } else {
        temp.join("intelicraft-snapshot-app").join("inventory")
    };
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
    build_at(false, window, cx)
}

/// [`build`], with the fixture at `intelicraft-snapshot-app/inventory`
/// under the temp folder when `nested` (see [`write_fixture`]).
pub fn build_at(nested: bool, window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture(nested).expect("write the project fixture");
    // Nothing of the user's is read or written, and no plugin or language
    // server runs.
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    // The palette entry IntelliJ gave the fixture: its recent projects'
    // `RecentProjectColorInfo associatedIndex="6"`.
    workspace.update(cx, |workspace, cx| workspace.set_project_color_index(6, cx));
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
                .map_or(0, |offset| offset + "Self { name, ".len());
            // As IntelliJ opens a file at a position: the caret line a
            // third of the way down.
            editor.update(cx, |editor, cx| editor.navigate_to(caret, cx));
        }
    })
    .detach();
    // The references show the Project tool window at the width IntelliJ
    // gave it on a 1920px screen and kept when the frame shrank to 1280:
    // 462 of the pane's 1202px.
    // The capture's desktop (KDE) was set to show only a close button.
    workspace.update(cx, |workspace, cx| {
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
    });
    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.set_weight(ToolWindowAnchor::Left, PROJECT_WEIGHT, cx);
    });
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let view = session.read(cx).project_view().clone();
        view.update(cx, |view, cx| view.select_in_project_view(store, cx));
    }
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
