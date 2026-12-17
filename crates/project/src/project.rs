//! [`Project`]: an open project's roots, name, exclusions and recent files.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, SharedString};
use serde::{Deserialize, Serialize};

use crate::vfs::Vfs;

/// IntelliJ's Recent Files list keeps 50 files (`ide.max.recent.files`
/// default, `EditorHistoryManager`).
const MAX_RECENT_FILES: usize = 50;

/// What a [`Project`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectEvent {
    /// The persisted metadata finished loading.
    MetadataLoaded,
    /// The recent files changed.
    RecentFilesChanged,
}

/// The persisted part of a project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Metadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    excluded: Vec<PathBuf>,
    #[serde(default)]
    recent_files: Vec<PathBuf>,
}

/// An open project: its roots, display name, explicitly excluded folders,
/// recently opened files (for Recent Files, Ctrl+E), and its [`Vfs`].
///
/// Metadata is persisted per project in `<config>/intelicraft/projects/`
/// rather than inside the project, so opening a folder never writes to it.
pub struct Project {
    roots: Vec<PathBuf>,
    name: SharedString,
    excluded: Vec<PathBuf>,
    recent_files: VecDeque<PathBuf>,
    metadata_file: Option<PathBuf>,
    vfs: Entity<Vfs>,
}

impl EventEmitter<ProjectEvent> for Project {}

impl Project {
    /// Opens the folder `root` as a project, with metadata in the user's
    /// config directory.
    pub fn open(root: impl Into<PathBuf>, cx: &mut Context<Self>) -> Self {
        let dir = dirs::config_dir().map(|dir| dir.join("intelicraft").join("projects"));
        Self::with_metadata_dir(root, dir, cx)
    }

    /// Opens `root` with metadata stored in `metadata_dir`, or nowhere when
    /// `None`.
    pub fn with_metadata_dir(
        root: impl Into<PathBuf>,
        metadata_dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let root: PathBuf = root.into();
        let name: SharedString = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned())
            .into();
        let metadata_file = metadata_dir.map(|dir| dir.join(metadata_file_name(&root, &name)));
        let roots = vec![root];
        let vfs = cx.new(|cx| Vfs::new(roots.clone(), Vec::new(), cx));
        if let Some(file) = metadata_file.clone() {
            cx.spawn(async move |this, cx| {
                let metadata = cx
                    .background_spawn(async move { load_metadata(&file) })
                    .await;
                if let Ok(Some(metadata)) = metadata {
                    this.update(cx, |project, cx| project.apply_metadata(metadata, cx))
                        .ok();
                }
            })
            .detach();
        }
        Self {
            roots,
            name,
            excluded: Vec::new(),
            recent_files: VecDeque::new(),
            metadata_file,
            vfs,
        }
    }

    fn apply_metadata(&mut self, metadata: Metadata, cx: &mut Context<Self>) {
        if let Some(name) = metadata.name {
            self.name = name.into();
        }
        if !metadata.excluded.is_empty() {
            self.excluded = metadata.excluded;
            let excluded = self.excluded.clone();
            self.vfs
                .update(cx, |vfs, cx| vfs.set_excluded(excluded, cx));
        }
        // Files opened before the metadata arrived stay on top.
        for file in metadata.recent_files {
            if !self.recent_files.contains(&file) {
                self.recent_files.push_back(file);
            }
        }
        self.recent_files.truncate(MAX_RECENT_FILES);
        cx.emit(ProjectEvent::MetadataLoaded);
        cx.notify();
    }

    /// The project roots; the first is the main root.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The main root.
    pub fn root(&self) -> &Path {
        &self.roots[0]
    }

    /// The display name: the root folder's name unless renamed.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Folders excluded explicitly, on top of the default excluded folders.
    pub fn excluded_roots(&self) -> &[PathBuf] {
        &self.excluded
    }

    /// The project's file system.
    pub fn vfs(&self) -> &Entity<Vfs> {
        &self.vfs
    }

    /// Recently opened files, most recent first.
    pub fn recent_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.recent_files.iter()
    }

    /// Records that `path` was opened, moving it to the top of the recent
    /// files, and saves the metadata.
    pub fn file_opened(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.recent_files.retain(|file| file != path);
        self.recent_files.push_front(path.to_path_buf());
        self.recent_files.truncate(MAX_RECENT_FILES);
        cx.emit(ProjectEvent::RecentFilesChanged);
        cx.notify();
        self.save(cx);
    }

    /// Saves the metadata on the background executor.
    fn save(&self, cx: &mut Context<Self>) {
        let Some(file) = self.metadata_file.clone() else {
            return;
        };
        let default_name = self
            .root()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let metadata = Metadata {
            name: (Some(self.name.to_string()) != default_name).then(|| self.name.to_string()),
            excluded: self.excluded.clone(),
            recent_files: self.recent_files.iter().cloned().collect(),
        };
        cx.background_spawn(async move {
            if let Err(error) = save_metadata(&file, &metadata) {
                eprintln!("intelicraft: saving project metadata: {error:#}");
            }
        })
        .detach();
    }
}

/// `<name>-<hash of the root path>.toml`: readable and unique.
fn metadata_file_name(root: &Path, name: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hasher);
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}-{:016x}.toml", hasher.finish())
}

fn load_metadata(file: &Path) -> Result<Option<Metadata>> {
    match fs::read_to_string(file) {
        Ok(text) => Ok(Some(
            toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", file.display())),
    }
}

fn save_metadata(file: &Path, metadata: &Metadata) -> Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, toml::to_string_pretty(metadata)?)
        .with_context(|| format!("writing {}", file.display()))
}
