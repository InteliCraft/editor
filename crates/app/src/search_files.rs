//! Feeds Search Everywhere: the project's files (Go to File), its recent
//! files (Ctrl+E), and opening a chosen file in the active window.
//!
//! Files are indexed on the background executor when a project window
//! opens, and indexed again when the project's file system reports that
//! files appeared, disappeared or moved. Search reads the latest index of
//! the active window's project, so it never walks the disk on the UI
//! thread.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{App, AppContext as _, Entity, Global, Window};
use project::VfsEvent;
use search::{FileEntry, FileProvider, ToolWindowEntry};

use crate::{Intelicraft, ProjectSession};

/// The file index of every open project, by project root.
#[derive(Default)]
struct FileIndex {
    by_root: HashMap<PathBuf, Arc<[FileEntry]>>,
    revisions: HashMap<PathBuf, u64>,
    /// The root indexed most recently: the project Search falls back to
    /// when no window is active (while a popup takes focus, or headless).
    last_root: Option<PathBuf>,
}

impl Global for FileIndex {}

/// The [`FileProvider`] for the active project window.
pub struct ProjectFiles;

impl ProjectFiles {
    fn active_session(cx: &App) -> Option<Entity<ProjectSession>> {
        Intelicraft::session(cx.active_window()?, cx)
    }
}

impl FileProvider for ProjectFiles {
    fn files(&self, cx: &App) -> Arc<[FileEntry]> {
        let Some(index) = cx.try_global::<FileIndex>() else {
            return Arc::from([]);
        };
        let active_root =
            Self::active_session(cx).map(|session| session.read(cx).root().to_path_buf());
        active_root
            .as_ref()
            .or(index.last_root.as_ref())
            .and_then(|root| index.by_root.get(root).cloned())
            .unwrap_or_else(|| Arc::from([]))
    }

    fn recent_files(&self, cx: &App) -> Vec<FileEntry> {
        let Some(session) = Self::active_session(cx) else {
            return Vec::new();
        };
        let session = session.read(cx);
        let root = session.root().to_path_buf();
        session
            .project()
            .read(cx)
            .recent_files()
            .map(|path| entry_for(&root, path))
            .collect()
    }

    fn open_files(&self, cx: &App) -> Vec<PathBuf> {
        Self::active_session(cx)
            .map(|session| session.read(cx).open_files(cx))
            .unwrap_or_default()
    }

    fn edited_files(&self, cx: &App) -> Vec<FileEntry> {
        let Some(session) = Self::active_session(cx) else {
            return Vec::new();
        };
        let session = session.read(cx);
        let Some(workspace) = session.workspace() else {
            return Vec::new();
        };
        // The open files with unsaved changes, in recent order.
        let dirty: Vec<PathBuf> = workspace
            .read(cx)
            .items(cx)
            .into_iter()
            .filter_map(|(_, item)| crate::file_tab::FileTab::of(item.as_ref()))
            .map(|tab| tab.read(cx).editor().clone())
            .filter(|editor| editor.read(cx).is_dirty())
            .filter_map(|editor| editor.read(cx).path().map(Path::to_path_buf))
            .collect();
        let root = session.root().to_path_buf();
        session
            .project()
            .read(cx)
            .recent_files()
            .filter(|path| dirty.contains(path) || editor::recently_changed(path, cx))
            .map(|path| entry_for(&root, path))
            .collect()
    }

    fn tool_windows(&self, cx: &App) -> Vec<ToolWindowEntry> {
        let Some(workspace) =
            Self::active_session(cx).and_then(|session| session.read(cx).workspace())
        else {
            return Vec::new();
        };
        workspace
            .read(cx)
            .tool_windows()
            .read(cx)
            .descriptors()
            .map(|descriptor| {
                ToolWindowEntry::new(
                    descriptor.title().clone(),
                    descriptor.icon(),
                    descriptor.activate_action().clone(),
                )
            })
            .collect()
    }

    fn open(&self, path: &Path, window: &mut Window, cx: &mut App) {
        if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
            session.update(cx, |session, cx| {
                session.open_file(path, window, cx);
            });
        }
    }
}

/// Installs the file provider and starts indexing every project window,
/// now and when one opens later.
pub fn init(cx: &mut App) {
    cx.set_global(FileIndex::default());
    search::set_file_provider(std::rc::Rc::new(ProjectFiles), cx);
    cx.observe_new(|session: &mut ProjectSession, _, cx| {
        let root = session.root().to_path_buf();
        reindex(root.clone(), cx);
        let vfs = session.project().read(cx).vfs().clone();
        cx.subscribe(&vfs, move |_, _, event: &VfsEvent, cx| {
            if !matches!(event, VfsEvent::Changed(_) | VfsEvent::Listed(_)) {
                reindex(root.clone(), cx);
            }
        })
        .detach();
    })
    .detach();
}

pub(crate) fn project_files(root: &Path, cx: &App) -> Arc<[FileEntry]> {
    cx.try_global::<FileIndex>()
        .and_then(|index| index.by_root.get(root))
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn reindex(root: PathBuf, cx: &mut App) {
    // An earlier scan can finish after a manual invalidation. Publish
    // only the latest scan requested for this project.
    let revision = cx
        .default_global::<FileIndex>()
        .revisions
        .entry(root.clone())
        .or_default();
    *revision += 1;
    let revision = *revision;
    let walk_root = root.clone();
    let task = cx.background_spawn(async move { walk(&walk_root) });
    cx.spawn(async move |cx| {
        let files = task.await;
        cx.update(|cx| {
            let index = cx.default_global::<FileIndex>();
            if index.revisions.get(&root) != Some(&revision) {
                return;
            }
            index.last_root = Some(root.clone());
            index.by_root.insert(root, files);
        });
    })
    .detach();
}

/// Every file under `root` that is not ignored, hidden or in a build
/// output folder, in the order Search Everywhere ranks ties by.
fn walk(root: &Path) -> Arc<[FileEntry]> {
    let mut entries: Vec<FileEntry> = ignore::WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .require_git(false)
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(|entry| entry_for(root, entry.path()))
        .collect();
    entries.sort_by(|a, b| a.path().cmp(b.path()));
    entries.into()
}

fn entry_for(root: &Path, path: &Path) -> FileEntry {
    let directory = path
        .parent()
        .and_then(|parent| parent.strip_prefix(root).ok())
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    FileEntry::new(path, directory).with_icon(project::file_icon(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_skips_ignored_and_hidden_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        std::fs::write(root.join("target/debug/out"), "").unwrap();
        std::fs::write(root.join(".git/HEAD"), "").unwrap();

        let files = walk(root);
        let names: Vec<_> = files
            .iter()
            .map(|entry| entry.path().strip_prefix(root).unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [PathBuf::from("Cargo.toml"), PathBuf::from("src/main.rs")]
        );
    }

    #[test]
    fn entries_show_their_project_relative_directory() {
        let entry = entry_for(Path::new("/work/app"), Path::new("/work/app/src/lib.rs"));
        assert_eq!(entry.path(), Path::new("/work/app/src/lib.rs"));
    }
}
