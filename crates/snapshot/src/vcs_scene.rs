//! The Git scenes, over a fixture repository made with the git CLI with
//! fixed authors and dates, so commit ids and dates are the same each run:
//!
//! - `commit`: the frame with the Commit tool window open on two modified
//!   files and an unversioned one, README.md in the editor;
//! - `git-log`: the same, with the Git tool window's log of twelve commits
//!   below: a merge among them, branches, a tag and a remote branch.

use std::path::{Path, PathBuf};

use gpui_kit::{AnyView, App, Focusable as _, Window, WindowButton};
use ij_theme::ActiveIjTheme as _;
use intelicraft::AppOptions;
use vcs::testing::TestRepo;
use workspace::{FrameButtons, ToolWindowAnchor};

const MAIN_RS: &str = "\
mod store;

use store::Store;

fn main() {
    let mut store = Store::new(\"inventory\");
    store.put(\"widgets\", b\"42\").expect(\"a small value\");
    println!(\"{} entries\", store.len());
}
";

const STORE_RS: &str = "\
use std::collections::BTreeMap;

pub struct Store {
    name: String,
    entries: BTreeMap<String, Vec<u8>>,
}

impl Store {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), entries: BTreeMap::new() }
    }

    pub fn put(&mut self, key: &str, value: &[u8]) -> Result<(), String> {
        self.entries.insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}
";

const ALICE: (&str, &str) = ("Alice Martin", "alice@example.com");
const BOB: (&str, &str) = ("Bob Chen", "bob@example.com");

/// The fixture folder for `scene`, under the system temp folder.
pub(crate) fn fixture_root(scene: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("intelicraft-snapshot-{scene}"))
        .join("inventory")
}

/// The project's history: twelve commits with a feature branch merged
/// back, a tag, a second branch and a remote branch.
pub(crate) fn write_history(root: &Path) -> TestRepo {
    let repo = TestRepo::at(root);
    repo.write(".gitignore", "/target\n");
    repo.write(
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    repo.write("src/main.rs", "fn main() {}\n");
    repo.commit_all("Initial commit");
    repo.write("src/store.rs", "pub struct Store;\n");
    repo.commit_all_as("Add an empty store", ALICE);
    repo.write("README.md", "# inventory\n");
    repo.commit_all("Write a README");
    repo.git(&["tag", "v0.1.0"]);
    repo.git(&["checkout", "-q", "-b", "feature/entries"]);
    repo.write("src/store.rs", STORE_RS);
    repo.commit_all_as("Keep entries in a BTreeMap", BOB);
    repo.write("tests/store.rs", "#[test]\nfn puts_and_gets() {}\n");
    repo.commit_all_as("Test putting and getting", BOB);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", "# inventory\n\nA tiny key-value store.\n");
    repo.commit_all_as("Describe the project", ALICE);
    repo.write("Cargo.lock", "version = 4\n");
    repo.commit_all("Check in the lock file");
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "Merge branch 'feature/entries'",
        "feature/entries",
    ]);
    repo.write("src/main.rs", MAIN_RS);
    repo.commit_all("Use the store from main");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "fix/len"]);
    repo.write(
        "src/store.rs",
        &STORE_RS.replace("usize {", "usize {\n        // Counts keys.\n"),
    );
    repo.commit_all_as("Document len", BOB);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("CHANGELOG.md", "# Changelog\n\n## 0.1.0\n");
    repo.commit_all_as("Start a changelog", ALICE);
    repo.write(
        "CHANGELOG.md",
        "# Changelog\n\n## 0.1.0\n\n- First release.\n",
    );
    repo.commit_all("Fill in the changelog");
    repo
}

/// The palette entry IntelliJ gave the commit fixture: the
/// `RecentProjectColorInfo associatedIndex="7"` of its recent projects.
/// IntelliJ numbers new projects' colors in the order they are opened, so
/// the entry is not a function of the path; the scenes give it the same.
pub(crate) const COMMIT_FIXTURE_COLOR: usize = 7;

/// The composed frame over the fixture at `root`, with the frame buttons
/// the references show.
pub(crate) fn frame(
    root: &Path,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Entity<workspace::Workspace> {
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(root, window, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
        workspace.set_project_color_index(COMMIT_FIXTURE_COLOR, cx);
    });
    workspace
}

/// The working tree changes of both references: two modified files and a
/// new one (IntelliJ also showed its own untracked `.idea` folder).
fn write_changes(repo: &TestRepo) {
    repo.write(
        "src/main.rs",
        &MAIN_RS.replace(
            "    println!",
            "    store.put(\"gears\", b\"7\").ok();\n    println!",
        ),
    );
    repo.write(
        "README.md",
        "# inventory\n\nA tiny key-value store with tests.\n",
    );
    repo.write("notes.md", "# Notes\n");
}

/// The fixture with its changes, README.md open beside the Commit tool
/// window, as the references show it. Returns the frame and README.md's
/// editor.
fn commit_frame(
    scene: &str,
    window: &mut Window,
    cx: &mut App,
) -> (
    gpui_kit::Entity<workspace::Workspace>,
    gpui_kit::Entity<editor::FileEditor>,
) {
    let repo = write_history(&fixture_root(scene));
    write_changes(&repo);
    let root = repo.root().to_path_buf();
    let workspace = frame(&root, window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("README.md"), window, cx);
    let readme = tab.read(cx).editor().clone();
    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.set_weight(ToolWindowAnchor::Left, COMMIT_WEIGHT, cx);
        manager.show(vcs::COMMIT_TOOL_WINDOW, window, cx);
    });
    (workspace, readme)
}

/// The Commit tool window's share of the width in the references (its
/// island spans x 42 to 498 of 1280).
const COMMIT_WEIGHT: f32 = 0.384;
/// The Git tool window's share of the height in the git-log reference (its
/// island spans y 508 to 766 of 800).
const GIT_WEIGHT: f32 = 0.363;

pub fn build_commit(window: &mut Window, cx: &mut App) -> AnyView {
    let (workspace, readme) = commit_frame("commit", window, cx);
    // The dark reference was captured with the Commit tool window in use
    // (its stripe button, selection and default button are active); the
    // light one with the editor focused.
    if cx.ij_tokens().is_dark() {
        let tool_windows = workspace.read(cx).tool_windows().clone();
        tool_windows.update(cx, |manager, cx| {
            manager.activate(vcs::COMMIT_TOOL_WINDOW, window, cx)
        });
    } else {
        let focus = readme.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }
    workspace.into()
}

pub fn build_log(window: &mut Window, cx: &mut App) -> AnyView {
    let (workspace, _) = commit_frame("git-log", window, cx);
    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.set_weight(ToolWindowAnchor::Bottom, GIT_WEIGHT, cx);
        // The reference has the Git tool window in use.
        manager.activate(vcs::VCS_TOOL_WINDOW, window, cx);
    });
    workspace.into()
}

/// The commit references' repository under `scene`'s fixture folder: the
/// history and the working tree changes. The terminal and run-console
/// references were captured on it too.
pub(crate) fn commit_fixture(scene: &str) -> PathBuf {
    let repo = write_history(&fixture_root(scene));
    write_changes(&repo);
    repo.root().to_path_buf()
}
