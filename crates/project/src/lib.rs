//! Projects for Intelicraft: the virtual file system, the project model,
//! the recent projects list, and the Project tool window.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`Vfs`] | An entity over `std::fs`: lazy directory listing off the main thread, file watching with debounced, coalesced [`VfsEvent`]s, exclusion and `.gitignore` rules, file I/O. |
//! | [`Project`] | An open project: roots, name, excluded folders, recent files, persisted metadata, and its [`Vfs`]. |
//! | [`RecentProjects`] | The global list of recently opened projects, persisted as TOML in the config directory. |
//! | [`ProjectView`] | The Project tool window content: header, lazy tree, speed search, context menu, file operations. |
//!
//! Call [`init`] once after `actions::init` and `ij_ui::init`: it registers
//! the action specs the view handles and loads the recent projects.
//!
//! # Hosting the Project view
//!
//! ```no_run
//! # use gpui_kit::{AppContext as _, Context, Window};
//! # fn host(window: &mut Window, cx: &mut gpui_kit::App) {
//! let project = cx.new(|cx| project::Project::open("/path/to/project", cx));
//! let view = cx.new(|cx| project::ProjectView::new(project, window, cx));
//! // Subscribe to `ProjectViewEvent::OpenFile` and render `view` in the
//! // Project tool window island.
//! # }
//! ```

mod avatar;
mod file_colors;
mod file_icons;
mod file_status;
mod project;
mod recent;
mod rules;
mod sort;
mod vfs;
mod view;
mod watch;

pub use avatar::{PROJECT_COLOR_COUNT, color_index, initials};
pub use file_colors::{FileColorName, FileColorPlace, FileColors, FileScope};
pub use file_icons::{file_icon, folder_icon};
pub use file_status::{FileStatus, FileStatuses};
pub use project::{Project, ProjectEvent};
pub use recent::{RecentProject, RecentProjects};
pub use rules::{DirEntry, ExcludeRules, FolderRole, compare_entries, is_hidden_name};
pub use sort::natural_cmp;
pub use vfs::Vfs;
pub use view::{
    BeforeRename, KEY_CONTEXT, ProjectNode, ProjectTree, ProjectView, ProjectViewEvent,
    location_text,
};
pub use watch::{RawChange, VfsEvent, WATCH_DEBOUNCE, coalesce, raw_changes};

use actions::{ActionRegistry, ActionSpec};

/// The actions the Project view handles, with IntelliJ's ids and texts so
/// its keymaps and Find Action apply.
const ACTIONS: &[(&str, &str, &str)] = &[
    (
        "SelectInProjectView",
        "Select Opened File",
        "general/locate",
    ),
    ("ExpandAll", "Expand All", "general/expandAll"),
    ("CollapseAll", "Collapse All", "general/collapseAll"),
    ("NewFile", "File", "fileTypes/text"),
    ("NewDir", "Directory", "nodes/folder"),
    ("RenameElement", "Rename…", ""),
    ("$Delete", "Delete…", "general/delete"),
    ("CopyPaths", "Copy Absolute Path", "general/copy"),
    ("RevealIn", "Files", ""),
];

/// Registers the Project view's action specs and loads the recent projects
/// global. The view handles the actions itself while it has focus.
pub fn init(cx: &mut gpui_kit::App) {
    let registry = ActionRegistry::global_mut(cx);
    for (id, text, icon) in ACTIONS {
        let mut spec = ActionSpec::new(*id, *text);
        if !icon.is_empty() {
            spec = spec.with_icon(*icon);
        }
        registry.register(spec);
    }
    RecentProjects::init(cx);
}
