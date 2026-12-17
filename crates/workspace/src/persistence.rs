//! The saved layout of a workspace: open tool windows, their sizes, and the
//! editor tabs, in `<config>/intelicraft/workspace/<project-hash>.toml`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gpui_kit::SharedString;
use gpui_kit::base::dock::DockAreaState;
use serde::{Deserialize, Serialize};

use crate::tool_window::ToolWindowAnchor;

/// The schema version written into every layout file.
const LAYOUT_VERSION: u32 = 1;

/// A workspace layout as written to disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    version: u32,
    #[serde(default)]
    visible_tool_windows: Vec<SharedString>,
    #[serde(default)]
    weights: Weights,
    /// The editor area as gpui-base's dock state, in JSON: the state holds
    /// JSON values (`null` for an item without persisted state) that TOML
    /// cannot express.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    editor_area: Option<String>,
}

/// Tool window weights by anchor; a table with fixed keys so the TOML reads
/// naturally.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Weights {
    #[serde(skip_serializing_if = "Option::is_none")]
    left: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    right: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bottom: Option<f32>,
}

impl WorkspaceLayout {
    pub(crate) fn new(
        visible_tool_windows: Vec<SharedString>,
        weights: &HashMap<ToolWindowAnchor, f32>,
        editor_area: Option<&DockAreaState>,
    ) -> Self {
        Self {
            version: LAYOUT_VERSION,
            visible_tool_windows,
            weights: Weights {
                left: weights.get(&ToolWindowAnchor::Left).copied(),
                right: weights.get(&ToolWindowAnchor::Right).copied(),
                bottom: weights.get(&ToolWindowAnchor::Bottom).copied(),
            },
            editor_area: editor_area.and_then(|state| serde_json::to_string(state).ok()),
        }
    }

    /// The ids of the open tool windows.
    pub fn visible_tool_windows(&self) -> &[SharedString] {
        &self.visible_tool_windows
    }

    /// The weight of each side that was resized.
    pub fn weights(&self) -> HashMap<ToolWindowAnchor, f32> {
        [
            (ToolWindowAnchor::Left, self.weights.left),
            (ToolWindowAnchor::Right, self.weights.right),
            (ToolWindowAnchor::Bottom, self.weights.bottom),
        ]
        .into_iter()
        .filter_map(|(anchor, weight)| weight.map(|weight| (anchor, weight)))
        .collect()
    }

    /// The editor area, if one was saved and still parses.
    pub fn editor_area(&self) -> Option<DockAreaState> {
        self.editor_area
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
    }
}

/// Where a workspace keeps its layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutStore {
    path: PathBuf,
}

impl LayoutStore {
    /// The store for the project at `project_root`:
    /// `<config>/intelicraft/workspace/<hash of the root>.toml`. `None` when
    /// the platform has no config directory.
    pub fn for_project(project_root: &Path) -> Option<Self> {
        let mut hasher = DefaultHasher::new();
        project_root.hash(&mut hasher);
        let file = format!("{:016x}.toml", hasher.finish());
        dirs::config_dir().map(|dir| Self {
            path: dir.join("intelicraft").join("workspace").join(file),
        })
    }

    /// A store at an explicit file, for tests and tools.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the layout; `Ok(None)` when there is no file yet. A file of
    /// another schema version is ignored.
    pub fn load(&self) -> Result<Option<WorkspaceLayout>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", self.path.display()));
            }
        };
        let layout: WorkspaceLayout =
            toml::from_str(&text).with_context(|| format!("parsing {}", self.path.display()))?;
        Ok((layout.version == LAYOUT_VERSION).then_some(layout))
    }

    /// Writes the layout, creating the directory.
    pub fn save(&self, layout: &WorkspaceLayout) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string(layout).context("serializing the workspace layout")?;
        std::fs::write(&self.path, text).with_context(|| format!("writing {}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trips_through_toml() {
        let weights = HashMap::from([(ToolWindowAnchor::Left, 0.25)]);
        let layout = WorkspaceLayout::new(vec!["Project".into()], &weights, None);
        let text = toml::to_string(&layout).unwrap();
        let back: WorkspaceLayout = toml::from_str(&text).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.weights().get(&ToolWindowAnchor::Left), Some(&0.25));
    }

    #[test]
    fn project_stores_differ_by_root() {
        let a = LayoutStore::for_project(Path::new("/a"));
        let b = LayoutStore::for_project(Path::new("/b"));
        if let (Some(a), Some(b)) = (a, b) {
            assert_ne!(a.path(), b.path());
            assert!(a.path().ends_with(a.path().file_name().unwrap()));
        }
    }
}
