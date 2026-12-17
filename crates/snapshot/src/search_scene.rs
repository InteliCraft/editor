//! The `search-everywhere` scene: the Search Everywhere popup on the All
//! tab over the main frame, searching for "work" across fixture classes,
//! files, symbols and the registered actions.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AnyView, App, Window};
use ij_assets::icons;
use lang_api::lsp_types::{Location, Position, Range, SymbolKind};
use lang_api::{DocumentId, InMemorySymbolIndex, IndexedSymbol, SymbolIndex, path_to_uri};
use search::{FileEntry, FileProvider, SearchTab, SymbolNavigator, SymbolsContributor};

const ROOT: &str = "/home/user/projects/intelicraft";

/// The fixture project's files.
struct SceneFiles;

impl FileProvider for SceneFiles {
    fn files(&self, _: &App) -> Arc<[FileEntry]> {
        let rust = |dir: &str, name: &str| {
            FileEntry::new(Path::new(ROOT).join(dir).join(name), dir.to_owned())
                .with_icon(icons::file_types::TEXT)
        };
        vec![
            rust("crates/workspace/src", "workspace.rs"),
            rust("crates/workspace/tests", "workspace.rs"),
            rust("crates/snapshot/src", "workspace_scene.rs"),
            FileEntry::new(
                Path::new(ROOT).join("crates/workspace/Cargo.toml"),
                "crates/workspace",
            )
            .with_icon(icons::file_types::TOML),
            FileEntry::new(
                Path::new(ROOT).join(".github/workflows/ci.yml"),
                ".github/workflows",
            )
            .with_icon(icons::file_types::YAML),
            FileEntry::new(Path::new(ROOT).join("docs/workflow.md"), "docs")
                .with_icon(icons::file_types::MARKDOWN),
            rust("crates/editor/src", "lib.rs"),
        ]
        .into()
    }

    fn recent_files(&self, cx: &App) -> Vec<FileEntry> {
        self.files(cx).iter().take(3).cloned().collect()
    }

    fn open(&self, _: &Path, _: &mut Window, _: &mut App) {}
}

fn symbol_index() -> Arc<dyn SymbolIndex> {
    let index = InMemorySymbolIndex::new();
    let file = |relative: &str| -> (DocumentId, lang_api::lsp_types::Uri) {
        let path = PathBuf::from(ROOT).join(relative);
        let uri = path_to_uri(&path).expect("absolute fixture path");
        (DocumentId::from_uri(uri.clone()), uri)
    };
    let at = |uri: &lang_api::lsp_types::Uri, line: u32| {
        Location::new(
            uri.clone(),
            Range::new(Position::new(line, 0), Position::new(line, 1)),
        )
    };
    let (workspace, uri) = file("crates/workspace/src/workspace.rs");
    index.update_file(
        &workspace,
        vec![
            IndexedSymbol::new("Workspace", SymbolKind::STRUCT, at(&uri, 158))
                .with_container("workspace"),
            IndexedSymbol::new("WorkspaceWindows", SymbolKind::STRUCT, at(&uri, 103))
                .with_container("workspace"),
            IndexedSymbol::new("with_workspace", SymbolKind::FUNCTION, at(&uri, 1205))
                .with_container("workspace"),
            IndexedSymbol::new("for_window", SymbolKind::METHOD, at(&uri, 267))
                .with_container("Workspace"),
        ],
    );
    let (persistence, uri) = file("crates/workspace/src/persistence.rs");
    index.update_file(
        &persistence,
        vec![
            IndexedSymbol::new("WorkspaceLayout", SymbolKind::STRUCT, at(&uri, 20))
                .with_container("workspace::persistence"),
            IndexedSymbol::new("workspace_layout_path", SymbolKind::FUNCTION, at(&uri, 88))
                .with_container("workspace::persistence"),
        ],
    );
    let (lib, uri) = file("crates/workspace/src/lib.rs");
    index.update_file(
        &lib,
        vec![
            IndexedSymbol::new("WORKSPACE_CONTEXT", SymbolKind::CONSTANT, at(&uri, 61))
                .with_container("workspace"),
            IndexedSymbol::new("WorkerPool", SymbolKind::STRUCT, at(&uri, 70))
                .with_container("workspace"),
        ],
    );
    Arc::new(index)
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    search::init(cx);
    search::set_file_provider(Rc::new(SceneFiles), cx);
    let index = symbol_index();
    let navigate: SymbolNavigator = Rc::new(|_, _, _| {});
    search::register_contributor(
        Rc::new(SymbolsContributor::classes(index.clone(), navigate.clone())),
        cx,
    );
    search::register_contributor(Rc::new(SymbolsContributor::symbols(index, navigate)), cx);
    // Two IntelliJ actions that "work" finds, so the Actions group shows.
    let registry = actions::ActionRegistry::global_mut(cx);
    for (id, text, icon) in [
        ("AddFrameworkSupport", "Add Framework Support…", None),
        (
            "Vcs.ToggleOffline",
            "Work Offline",
            Some("general/settings"),
        ),
    ] {
        let mut spec = actions::ActionSpec::new(id, text);
        if let Some(icon) = icon {
            spec = spec.with_icon(icon);
        }
        registry.register(spec);
        registry.on_run(id, |_, _| {});
    }
    let view = crate::workspace_scene::build(window, cx);
    window.defer(cx, |window, cx| {
        search::open_search_with_query(SearchTab::All, "work", window, cx);
    });
    view
}
