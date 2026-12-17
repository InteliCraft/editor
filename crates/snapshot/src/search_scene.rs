//! The `search-everywhere` scene: Search Everywhere on the All tab over the
//! composed IDE frame of the `app` scene, searching for "store" across the
//! fixture project's files, their text and the registered actions.
//!
//! IntelliJ's reference also lists a few actions and an option that
//! Intelicraft does not have.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AnyView, App, Window};
use intelicraft::Intelicraft;
use search::{FileEntry, FileProvider, SearchTab, SymbolNavigator, SymbolsContributor};

/// The fixture project's files, listed when the scene is built: the app
/// indexes them on the background executor, which could finish after the
/// popup's first search.
struct FixtureFiles {
    files: Arc<[FileEntry]>,
}

impl FixtureFiles {
    fn new(root: &Path) -> Self {
        let mut paths = Vec::new();
        walk(root, &mut paths);
        paths.sort();
        let files = paths
            .into_iter()
            .map(|path| {
                let directory = path
                    .parent()
                    .and_then(|parent| parent.strip_prefix(root).ok())
                    .map(|relative| relative.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                FileEntry::new(&path, directory).with_icon(project::file_icon(&name))
            })
            .collect();
        Self { files }
    }
}

/// Every file under `dir`, without hidden folders and `target`.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" {
                walk(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

impl FileProvider for FixtureFiles {
    fn files(&self, _: &App) -> Arc<[FileEntry]> {
        self.files.clone()
    }

    fn recent_files(&self, _: &App) -> Vec<FileEntry> {
        Vec::new()
    }

    fn open(&self, _: &Path, _: &mut Window, _: &mut App) {}
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    let root = Intelicraft::session(window.window_handle(), cx)
        .map(|session| session.read(cx).root().to_path_buf());
    if let Some(root) = root {
        search::set_file_provider(Rc::new(FixtureFiles::new(&root)), cx);
    }
    // Classes and Symbols, over an index without Rust symbols, as in
    // IntelliJ IDEA Community, which has no Rust support.
    let index: Arc<dyn lang_api::SymbolIndex> = Arc::new(lang_api::InMemorySymbolIndex::new());
    let navigate: SymbolNavigator = Rc::new(|_, _, _| {});
    search::register_contributor(
        Rc::new(SymbolsContributor::classes(index.clone(), navigate.clone())),
        cx,
    );
    search::register_contributor(Rc::new(SymbolsContributor::symbols(index, navigate)), cx);
    window.defer(cx, |window, cx| {
        search::open_search_with_query(SearchTab::All, "store", window, cx);
    });
    view
}
