//! Where the application keeps its state between sessions.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use workspace::LayoutStore;

/// Where layouts, window placements, project metadata and the recent
/// projects list are stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Storage {
    /// The user's configuration directory, `<config>/intelicraft`.
    #[default]
    User,
    /// An explicit directory, for tests and portable setups.
    Dir(PathBuf),
    /// Nothing is read or written: every window starts from the defaults.
    None,
}

impl Storage {
    /// The directory everything is stored under.
    pub fn dir(&self) -> Option<PathBuf> {
        match self {
            Self::User => dirs::config_dir().map(|dir| dir.join("intelicraft")),
            Self::Dir(dir) => Some(dir.clone()),
            Self::None => None,
        }
    }

    /// The layout store of the project at `root`.
    pub fn layout_store(&self, root: &Path) -> Option<LayoutStore> {
        match self {
            Self::User => LayoutStore::for_project(root),
            Self::Dir(dir) => Some(LayoutStore::at(
                dir.join("workspace")
                    .join(format!("{}.toml", root_hash(root))),
            )),
            Self::None => None,
        }
    }

    /// The file holding the window placement of the project at `root`,
    /// beside its layout.
    pub fn window_placement_file(&self, root: &Path) -> Option<PathBuf> {
        self.layout_store(root)
            .map(|store| store.path().with_extension("window.toml"))
    }

    /// The run configurations of the project at `root`, beside its layout.
    pub fn run_configurations_file(&self, root: &Path) -> Option<PathBuf> {
        self.layout_store(root)
            .map(|store| store.path().with_extension("run.toml"))
    }

    /// The line breakpoints of the project at `root`, beside its layout.
    pub fn breakpoints_file(&self, root: &Path) -> Option<PathBuf> {
        self.layout_store(root)
            .map(|store| store.path().with_extension("breakpoints.toml"))
    }

    /// Where [`project::Project`] metadata is kept.
    pub fn project_metadata_dir(&self) -> Option<PathBuf> {
        self.dir().map(|dir| dir.join("projects"))
    }

    /// The user settings (theme, zoom, editor font).
    pub fn settings_file(&self) -> Option<PathBuf> {
        self.dir().map(|dir| dir.join("settings.toml"))
    }

    /// The recent projects list.
    pub fn recent_projects_file(&self) -> Option<PathBuf> {
        self.dir().map(|dir| dir.join("recent-projects.toml"))
    }
}

fn root_hash(root: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_holds_every_file() {
        let storage = Storage::Dir("/state".into());
        let layout = storage.layout_store(Path::new("/a")).unwrap();
        assert!(layout.path().starts_with("/state/workspace"));
        assert_ne!(
            layout.path(),
            storage.layout_store(Path::new("/b")).unwrap().path()
        );
        let placement = storage.window_placement_file(Path::new("/a")).unwrap();
        assert_eq!(placement, layout.path().with_extension("window.toml"));
        assert_eq!(
            storage.breakpoints_file(Path::new("/a")).unwrap(),
            layout.path().with_extension("breakpoints.toml")
        );
        assert_eq!(
            storage.recent_projects_file().unwrap(),
            Path::new("/state/recent-projects.toml")
        );
    }

    #[test]
    fn no_storage_has_no_files() {
        assert!(Storage::None.layout_store(Path::new("/a")).is_none());
        assert!(Storage::None.project_metadata_dir().is_none());
        assert!(Storage::None.recent_projects_file().is_none());
    }
}
