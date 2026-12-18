//! The Project view's tree model: [`ProjectNode`] and its delegate.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{App, ElementId, Entity, SharedString};
use ij_assets::icons;
use ij_ui::{RowTextStyle, TreeDelegate, TreeNode};

use crate::file_icons::{file_icon, folder_icon};
use crate::rules::DirEntry;
use crate::vfs::Vfs;

/// A node of the Project view.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProjectNode {
    /// A project root, folder or file.
    Path(Arc<Path>),
    /// The "External Libraries" root.
    ExternalLibraries,
    /// The "Scratches and Consoles" root (`ScratchTreeStructureProvider`).
    Scratches,
}

impl ProjectNode {
    /// The node for `path`.
    pub fn path(path: impl AsRef<Path>) -> Self {
        Self::Path(Arc::from(path.as_ref()))
    }

    /// The file system path, `None` for synthetic nodes.
    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            Self::ExternalLibraries | Self::Scratches => None,
        }
    }
}

impl From<ProjectNode> for ElementId {
    fn from(node: ProjectNode) -> Self {
        match node {
            ProjectNode::Path(path) => {
                ElementId::Name(SharedString::from(format!("path:{}", path.display())))
            }
            ProjectNode::ExternalLibraries => ElementId::Name("external-libraries".into()),
            ProjectNode::Scratches => ElementId::Name("scratches-and-consoles".into()),
        }
    }
}

/// `~/…` for paths under the home directory, as IntelliJ shows root
/// locations (`FileUtil.getLocationRelativeToUserHome`).
pub fn location_text(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(&home).ok().map(PathBuf::from)) {
        Some(relative) if relative.as_os_str().is_empty() => "~".to_owned(),
        Some(relative) => format!("~{}{}", std::path::MAIN_SEPARATOR, relative.display()),
        None => path.display().to_string(),
    }
}

/// Supplies the Project view's nodes from the [`Vfs`]: the project roots,
/// then "External Libraries" and "Scratches and Consoles". Children appear once their folder is listed.
pub struct ProjectTree {
    vfs: Entity<Vfs>,
    roots: Vec<Arc<Path>>,
    name: SharedString,
    show_excluded: bool,
}

impl ProjectTree {
    pub(crate) fn new(vfs: Entity<Vfs>, roots: Vec<Arc<Path>>, name: SharedString) -> Self {
        Self {
            vfs,
            roots,
            name,
            show_excluded: true,
        }
    }

    /// Whether excluded folders are shown ("Show Excluded Files").
    pub fn shows_excluded(&self) -> bool {
        self.show_excluded
    }

    pub(crate) fn set_show_excluded(&mut self, show: bool) {
        self.show_excluded = show;
    }

    pub(crate) fn set_name(&mut self, name: SharedString) {
        self.name = name;
    }

    pub(crate) fn is_root(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| root.as_ref() == path)
    }

    /// Whether `path` is a listed folder or a root.
    pub(crate) fn is_dir(&self, path: &Path, cx: &App) -> bool {
        self.is_root(path) || self.vfs.read(cx).entry(path).is_some_and(DirEntry::is_dir)
    }
}

impl TreeDelegate for ProjectTree {
    type NodeId = ProjectNode;

    fn roots(&self, _: &App) -> Vec<ProjectNode> {
        self.roots
            .iter()
            .cloned()
            .map(ProjectNode::Path)
            .chain([ProjectNode::ExternalLibraries, ProjectNode::Scratches])
            .collect()
    }

    fn children(&self, node: &ProjectNode, cx: &App) -> Vec<ProjectNode> {
        let Some(path) = node.as_path() else {
            return Vec::new();
        };
        self.vfs
            .read(cx)
            .entries(path)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| self.show_excluded || !entry.is_excluded())
                    .map(|entry| ProjectNode::Path(entry.path().clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn is_expandable(&self, node: &ProjectNode, cx: &App) -> bool {
        match node {
            ProjectNode::Path(path) => self.is_dir(path, cx),
            ProjectNode::ExternalLibraries => true,
            // No scratch files yet, so nothing to expand.
            ProjectNode::Scratches => false,
        }
    }

    fn node(&self, node: &ProjectNode, cx: &App) -> TreeNode {
        let path = match node {
            ProjectNode::ExternalLibraries => {
                return TreeNode::new("External Libraries").icon(icons::nodes::LIBRARY);
            }
            ProjectNode::Scratches => {
                return TreeNode::new("Scratches and Consoles").icon(icons::file_types::SCRATCHES);
            }
            ProjectNode::Path(path) => path,
        };
        if self.is_root(path) {
            // `ProjectViewProjectNode`: the root name is bold.
            return TreeNode::new(self.name.clone())
                .icon(icons::nodes::MODULE)
                .bold(true)
                .secondary(location_text(path));
        }
        match self.vfs.read(cx).entry(path) {
            Some(entry) => {
                let icon = match entry.folder_role() {
                    Some(role) => folder_icon(role),
                    None => file_icon(entry.name()),
                };
                // Excluded folders and their contents use the ignored
                // file-status color, as do `.gitignore`d entries.
                let style = if entry.is_excluded() || entry.is_in_excluded() {
                    RowTextStyle::Excluded
                } else if entry.is_ignored() {
                    RowTextStyle::Ignored
                } else {
                    crate::FileStatuses::status(path, cx)
                        .map_or(RowTextStyle::Normal, crate::FileStatus::text_style)
                };
                let root = self
                    .roots
                    .iter()
                    .find(|root| path.starts_with(root.as_ref()))
                    .map(|root| root.as_ref());
                let file_color =
                    crate::FileColors::color_of(path, root, crate::FileColorPlace::ProjectView, cx);
                let node = TreeNode::new(entry.name().clone())
                    .icon(icon)
                    .text_style(style);
                match file_color {
                    Some(color) => node.background(color),
                    None => node,
                }
            }
            None => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let icon = file_icon(&name);
                TreeNode::new(name).icon(icon)
            }
        }
    }
}
