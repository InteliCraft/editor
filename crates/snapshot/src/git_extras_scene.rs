//! The `blame` and `notifications` scenes, over the commit fixture. No
//! IntelliJ captures yet.
//!
//! - `blame`: `src/store.rs` annotated with Git Blame after three more
//!   commits by three authors, with one uncommitted line;
//! - `notifications`: the Notifications tool window with the history of a
//!   session's balloons, the two newest unread.

use gpui_kit::{AnyView, App, Focusable as _, Window};
use vcs::VcsSession;
use workspace::{NOTIFICATIONS_TOOL_WINDOW, Notification};

use crate::vcs_scene::{fixture_root, frame, write_history};

const ALICE: (&str, &str) = ("Alice Martin", "alice@example.com");
const BOB: (&str, &str) = ("Bob Chen", "bob@example.com");

const STORE_RS: &str = "\
use std::collections::BTreeMap;

/// A named map of byte values.
pub struct Store {
    name: String,
    entries: BTreeMap<String, Vec<u8>>,
}

impl Store {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), entries: BTreeMap::new() }
    }

    pub fn put(&mut self, key: &str, value: &[u8]) -> Result<(), String> {
        if key.is_empty() {
            return Err(\"empty key\".to_owned());
        }
        self.entries.insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.entries.get(key).map(Vec::as_slice)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}
";

pub fn build_blame(window: &mut Window, cx: &mut App) -> AnyView {
    let repo = write_history(&fixture_root("blame"));
    // Three more hands on the store: a doc comment, key checks and `get`.
    let base = std::fs::read_to_string(repo.path("src/store.rs")).unwrap_or_default();
    let documented = base.replace(
        "pub struct Store {",
        "/// A named map of byte values.\npub struct Store {",
    );
    repo.write("src/store.rs", &documented);
    repo.commit_all("Document the store");
    let checked = documented.replace(
        "    pub fn put(&mut self, key: &str, value: &[u8]) -> Result<(), String> {\n",
        "    pub fn put(&mut self, key: &str, value: &[u8]) -> Result<(), String> {\n        \
         if key.is_empty() {\n            return Err(\"empty key\".to_owned());\n        }\n",
    );
    repo.write("src/store.rs", &checked);
    repo.commit_all_as("Refuse empty keys", ALICE);
    let with_get = STORE_RS.to_owned();
    repo.write("src/store.rs", &with_get);
    repo.commit_all_as("Add get", BOB);
    // A local edit: annotated as not committed yet (left blank).
    repo.write(
        "src/store.rs",
        &with_get.replace(
            "    pub fn len(",
            "    /// The number of keys.\n    pub fn len(",
        ),
    );
    let root = repo.root().to_path_buf();
    let workspace = frame(&root, window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("src/store.rs"), window, cx);
    let editor = tab.read(cx).editor().clone();
    let porcelain = repo.git(&["blame", "--porcelain", "--", "src/store.rs"]);
    let blame = vcs::git::blame::Blame::parse(&porcelain);
    if let Some(session) = VcsSession::for_window(window, cx) {
        let annotated = editor.clone();
        session.update(cx, |session, cx| {
            session.show_blame(annotated, blame, window, cx)
        });
    }
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}

pub fn build_notifications(window: &mut Window, cx: &mut App) -> AnyView {
    let root = crate::vcs_scene::commit_fixture("notifications");
    let workspace = frame(&root, window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("README.md"), window, cx);
    let readme = tab.read(cx).editor().clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let center = workspace.read(cx).notifications().clone();
    center.update(cx, |center, cx| {
        // Read earlier: seen while the window was open before.
        center.add(
            Notification::info("Pushed main to origin/main", "2 commits")
                .with_timestamp(now - 86_400 - 3_600),
            cx,
        );
        center.add(
            Notification::error(
                "Update Project failed",
                "fatal: unable to access 'https://example.com/inventory.git/': Could not resolve host",
            )
            .with_timestamp(now - 3 * 3_600),
            cx,
        );
        center.add(
            Notification::warning(
                "Cargo project not found",
                "The project has no Cargo.toml at its root.",
            )
            .with_link("Open Settings", "ShowSettings")
            .with_timestamp(now - 2 * 3_600),
            cx,
        );
        center.set_panel_visible(true, cx);
        center.set_panel_visible(false, cx);
        // New since: highlighted.
        center.add(
            Notification::info("Changes shelved successfully", "")
                .with_timestamp(now - 5 * 60),
            cx,
        );
        center.add(
            Notification::info("1 file committed", "Use the store from main")
                .with_link("View Commit", "Vcs.ShowTabbedFileHistory")
                .with_timestamp(now - 20),
            cx,
        );
    });
    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.show(NOTIFICATIONS_TOOL_WINDOW, window, cx);
    });
    let focus = readme.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
