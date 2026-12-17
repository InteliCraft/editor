//! The `project-view` scene: the real Project tool window over a fixture
//! Rust workspace written to a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, IntoElement, Window, div};
use ij_ui::{Island, IslandKind, IslandsFrame};
use project::{Project, ProjectView};

/// The fixture: a Cargo workspace with two crates, docs, CI, and a built
/// `target/` that the view shows as excluded.
const FILES: &[(&str, &str)] = &[
    (".git/HEAD", "ref: refs/heads/main\n"),
    (".gitignore", "/target\n*.log\n"),
    (".github/workflows/ci.yml", "name: CI\n"),
    ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
    ("Cargo.lock", "version = 4\n"),
    ("README.md", "# intelicraft\n"),
    ("LICENSE-MIT", "MIT\n"),
    ("rustfmt.toml", "edition = \"2024\"\n"),
    ("build.log", "ok\n"),
    ("crates/app/Cargo.toml", "[package]\nname = \"app\"\n"),
    ("crates/app/src/main.rs", "fn main() {}\n"),
    ("crates/core/Cargo.toml", "[package]\nname = \"core\"\n"),
    ("crates/core/src/lib.rs", "pub mod vfs;\n"),
    ("crates/core/src/vfs.rs", "pub struct Vfs;\n"),
    ("crates/core/src/sort.rs", "\n"),
    ("crates/core/src/watch2.rs", "\n"),
    ("crates/core/src/watch10.rs", "\n"),
    ("crates/core/tests/sorting.rs", "\n"),
    ("crates/core/benches/listing.rs", "\n"),
    ("docs/architecture.md", "# Architecture\n"),
    ("docs/logo.svg", "<svg/>\n"),
    ("target/debug/app", "\n"),
    ("target/CACHEDIR.TAG", "\n"),
];

/// Writes the fixture under the system temp folder, replacing an older
/// copy, and returns its root.
fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot")
        .join("intelicraft");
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
    Ok(root)
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    cx.new(|cx| ProjectScene::new(&root, window, cx)).into()
}

struct ProjectScene {
    view: Entity<ProjectView>,
}

impl ProjectScene {
    fn new(root: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project = cx.new(|cx| Project::with_metadata_dir(root, None, cx));
        let view = cx.new(|cx| ProjectView::new(project, window, cx));
        let selected = root.join("crates/core/src/vfs.rs");
        view.update(cx, |view, cx| {
            view.select_in_project_view(selected, cx);
        });
        let focus = view.read(cx).tree().read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        Self { view }
    }
}

impl Render for ProjectScene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        IslandsFrame::new()
            .size_full()
            .flex_row()
            .child(
                Island::new(IslandKind::ToolWindow)
                    .w_80()
                    .h_full()
                    .child(self.view.clone()),
            )
            .child(
                Island::new(IslandKind::Editor)
                    .flex_1()
                    .h_full()
                    .child(div()),
            )
    }
}
