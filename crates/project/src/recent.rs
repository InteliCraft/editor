//! [`RecentProjects`]: the persisted list of recently opened projects.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use gpui_kit::{App, AppContext as _, Global, SharedString};
use serde::{Deserialize, Serialize};

use crate::avatar;

/// IntelliJ keeps 50 recent projects (`RecentProjectsManagerBase`, the
/// `ide.max.recent.projects` default).
const MAX_RECENT_PROJECTS: usize = 50;

/// One recently opened project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    path: PathBuf,
    name: String,
    /// Seconds since the Unix epoch.
    last_opened: u64,
    /// A palette entry chosen by the user; `None` derives it from the path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_index: Option<usize>,
}

impl RecentProject {
    /// A project at `path` called `name`, opened at `last_opened` (seconds
    /// since the Unix epoch).
    pub fn new(path: impl Into<PathBuf>, name: impl Into<String>, last_opened: u64) -> Self {
        Self {
            path: path.into(),
            name: name.into(),
            last_opened,
            color_index: None,
        }
    }

    /// Pins the avatar's palette entry.
    pub fn with_color_index(mut self, index: usize) -> Self {
        self.color_index = Some(index % avatar::PROJECT_COLOR_COUNT);
        self
    }

    /// The project root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// When the project was last opened, in seconds since the Unix epoch.
    pub fn last_opened(&self) -> u64 {
        self.last_opened
    }

    /// The avatar's palette entry.
    pub fn color_index(&self) -> usize {
        self.color_index
            .unwrap_or_else(|| avatar::color_index(&self.path.to_string_lossy()))
    }

    /// The avatar's initials.
    pub fn initials(&self) -> SharedString {
        avatar::initials(&self.name).into()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct RecentFile {
    #[serde(default, rename = "project")]
    projects: Vec<RecentProject>,
}

/// The recently opened projects, most recent first, persisted as TOML.
///
/// Installed as a GPUI global by [`RecentProjects::init`] from
/// [`RecentProjects::default_file`]; views observe the global to refresh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentProjects {
    file: Option<PathBuf>,
    projects: Vec<RecentProject>,
}

impl Global for RecentProjects {}

impl RecentProjects {
    /// `<config dir>/intelicraft/recent-projects.toml`.
    pub fn default_file() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("intelicraft").join("recent-projects.toml"))
    }

    /// An in-memory list that is never saved.
    pub fn in_memory(projects: Vec<RecentProject>) -> Self {
        let mut list = Self {
            file: None,
            projects,
        };
        list.sort();
        list
    }

    /// Loads the list from `file`; a missing file is an empty list.
    pub fn load(file: impl Into<PathBuf>) -> Result<Self> {
        let file = file.into();
        let projects = match fs::read_to_string(&file) {
            Ok(text) => {
                toml::from_str::<RecentFile>(&text)
                    .with_context(|| format!("parsing {}", file.display()))?
                    .projects
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", file.display()));
            }
        };
        let mut list = Self {
            file: Some(file),
            projects,
        };
        list.sort();
        Ok(list)
    }

    /// Writes the list to its file, if it has one.
    pub fn save(&self) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(&RecentFile {
            projects: self.projects.clone(),
        })?;
        fs::write(file, text).with_context(|| format!("writing {}", file.display()))
    }

    /// The projects, most recent first.
    pub fn projects(&self) -> &[RecentProject] {
        &self.projects
    }

    /// Records that the project at `path` was opened at `now` (seconds since
    /// the Unix epoch), moving it to the top.
    pub fn record_opened(&mut self, path: &Path, name: impl Into<String>, now: u64) {
        let color = self
            .projects
            .iter()
            .find(|project| project.path == path)
            .and_then(|project| project.color_index);
        self.projects.retain(|project| project.path != path);
        let mut project = RecentProject::new(path, name, now);
        project.color_index = color;
        self.projects.insert(0, project);
        self.projects.truncate(MAX_RECENT_PROJECTS);
    }

    /// Removes the project at `path` from the list.
    pub fn remove(&mut self, path: &Path) {
        self.projects.retain(|project| project.path != path);
    }

    fn sort(&mut self) {
        self.projects
            .sort_by_key(|project| std::cmp::Reverse(project.last_opened));
    }

    /// Loads the list from [`Self::default_file`] and installs it as the
    /// global. A list that fails to load is replaced by an empty one.
    pub fn init(cx: &mut App) {
        let list = Self::default_file()
            .and_then(|file| Self::load(file).ok())
            .unwrap_or_default();
        cx.set_global(list);
    }

    /// The global list. Empty before [`Self::init`].
    pub fn global(cx: &App) -> &Self {
        static EMPTY: RecentProjects = RecentProjects {
            file: None,
            projects: Vec::new(),
        };
        cx.try_global::<Self>().unwrap_or(&EMPTY)
    }

    /// Changes the global list and saves it on the background executor.
    pub fn update_global(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let mut list = cx.try_global::<Self>().cloned().unwrap_or_default();
        change(&mut list);
        let saved = list.clone();
        cx.set_global(list);
        cx.background_spawn(async move {
            if let Err(error) = saved.save() {
                eprintln!("intelicraft: saving recent projects: {error:#}");
            }
        })
        .detach();
    }

    /// Records in the global list that `path` was opened now.
    pub fn opened(path: &Path, name: impl Into<String>, cx: &mut App) {
        let name = name.into();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        Self::update_global(cx, |list| list.record_opened(path, name, now));
    }
}
