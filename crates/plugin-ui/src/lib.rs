//! The bridge between WebAssembly plugins and the workspace UI.
//!
//! - [`PluginUiBridge`] follows a [`PluginManager`](plugin_host::PluginManager)
//!   and, in every attached workspace window, registers each plugin tool
//!   window (stripe button from its anchor, icon and title; a
//!   [`PluginToolWindowView`] as content) and each status bar widget (a
//!   [`PluginStatusWidget`] whose click runs its action), and removes them
//!   when the plugin stops. Plugin notifications become balloons
//!   ([`plugin_balloon`]) in the active workspace window, with links that
//!   run action ids.
//! - [`PluginToolWindowView`] draws a plugin's [`UiNode`](plugin_host::UiNode)
//!   tree with `ij-ui` and gpui-kit components and reports user input back
//!   to the plugin. Inputs, lists and trees keep focus and state across
//!   content updates for nodes whose id stays.
//! - [`WorkspaceEditorHost`] implements [`EditorHost`](plugin_host::EditorHost)
//!   over the workspaces' [`FileEditor`](editor::FileEditor)s.
//!
//! # Wiring it into the application
//!
//! 1. In app init, after `actions::init`, `ij_theme::init`, `ij_ui::init`
//!    and `workspace::init`, create the manager and the bridge, and install
//!    the editor host. Keep both entities alive for the whole session (in
//!    an app global or the app's root state):
//!
//!    ```ignore
//!    let manager = cx.new(|cx| PluginManager::new(PluginHostConfig::for_user(), cx));
//!    let bridge = cx.new(|cx| PluginUiBridge::new(manager.clone(), cx));
//!    let windows = bridge.read(cx).workspace_windows();
//!    manager.update(cx, |manager, cx| {
//!        manager.set_editor_host(Rc::new(
//!            WorkspaceEditorHost::new(windows)
//!                // Builds the editor tab for a file a plugin opens.
//!                .with_open_file(Rc::new(|path, window, cx| {
//!                    Some(Rc::new(app_file_tab(path, window, cx)) as Rc<dyn EditorItem>)
//!                }))
//!                // Only when the tab view wraps the `FileEditor`.
//!                .with_file_editor_resolver(Rc::new(|item, cx| {
//!                    item.view().downcast::<AppFileTab>().ok()
//!                        .map(|tab| tab.read(cx).file_editor().clone())
//!                })),
//!        ));
//!        manager.set_project_root(Some(project_root.clone()));
//!        manager.discover(cx);
//!        manager.enable_all(cx);
//!    });
//!    ```
//!
//!    Creating the bridge before enabling plugins is not required: attaching
//!    a workspace registers everything the plugins contributed so far.
//!
//! 2. When a workspace window opens, attach it inside the window's build
//!    closure, after creating the workspace:
//!
//!    ```ignore
//!    gpui_kit::open_window(workspace::window_options(cx), cx, move |window, cx| {
//!        let workspace = cx.new(|cx| Workspace::new(project, store, window, cx));
//!        bridge.update(cx, |bridge, cx| bridge.attach_workspace(&workspace, window, cx));
//!        workspace
//!    })
//!    ```
//!
//!    Closing the window (releasing the workspace) detaches it.
//!
//! The editor host's methods run while the manager is being updated; it
//! never reads the manager, and the application's `OpenFileFn` and resolver
//! must not either.

mod balloon;
mod bridge;
mod editor_host;
mod icons;
mod status_widget;
mod tool_window_view;
mod windows;

pub use balloon::{
    PluginBalloon, balloon_action_element_id, plugin_balloon, plugin_notification_record,
};
pub use bridge::{PLUGIN_STATUS_WIDGET_ORDER, PluginUiBridge};
pub use editor_host::{
    FileEditorResolver, OpenFileFn, WorkspaceEditorHost, document_path, document_uri, position_of,
};
pub use icons::{FALLBACK_ICON, lookup_icon, resolve_icon};
pub use status_widget::{PluginStatusWidget, status_widget_element_id};
pub use tool_window_view::{PluginToolWindowEvent, PluginToolWindowView, node_element_id};
pub use windows::WorkspaceWindows;
