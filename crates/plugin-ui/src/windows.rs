//! [`WorkspaceWindows`]: the workspace windows plugins can reach.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{AnyWindowHandle, App, Entity, WeakEntity};
use workspace::Workspace;

/// The open workspace windows, most recently attached last. Cheap to clone;
/// clones share the list.
///
/// [`PluginUiBridge::attach_workspace`](crate::PluginUiBridge::attach_workspace)
/// adds windows; [`WorkspaceEditorHost`](crate::WorkspaceEditorHost) reads
/// them. Closed windows drop out by themselves.
#[derive(Clone, Default)]
pub struct WorkspaceWindows {
    windows: Rc<RefCell<Vec<Attached>>>,
}

/// A window and its workspace.
type Attached = (AnyWindowHandle, WeakEntity<Workspace>);

impl WorkspaceWindows {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the workspace of `window`, replacing one already listed for it.
    pub fn insert(&self, window: AnyWindowHandle, workspace: &Entity<Workspace>) {
        let mut windows = self.windows.borrow_mut();
        windows.retain(|(handle, _)| *handle != window);
        windows.push((window, workspace.downgrade()));
    }

    /// Forgets `window`.
    pub fn remove(&self, window: AnyWindowHandle) {
        self.windows
            .borrow_mut()
            .retain(|(handle, _)| *handle != window);
    }

    /// The live workspaces, oldest first.
    pub fn all(&self) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
        let mut windows = self.windows.borrow_mut();
        windows.retain(|(_, workspace)| workspace.upgrade().is_some());
        windows
            .iter()
            .filter_map(|(handle, workspace)| Some((*handle, workspace.upgrade()?)))
            .collect()
    }

    /// The workspace of the active window, else the most recently attached
    /// one.
    pub fn active(&self, cx: &App) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
        let all = self.all();
        let active = cx.active_window();
        all.iter()
            .find(|(handle, _)| Some(*handle) == active)
            .or_else(|| all.last())
            .cloned()
    }
}
