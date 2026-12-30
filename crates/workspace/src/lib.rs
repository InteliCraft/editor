//! The Intelicraft main frame (IntelliJ New UI, Islands).
//!
//! [`Workspace`] is the root view of a project window. It lays out, as
//! IntelliJ does:
//!
//! - the header: a client-side decorated title bar holding the main
//!   toolbar (main menu, project widget, VCS widget, run configuration,
//!   Run/Debug, Search Everywhere, Settings) over the Islands frame
//!   gradient;
//! - the left and right tool window stripes, with bottom tool windows in
//!   the bottom group of the left stripe;
//! - the tool window islands, managed by [`ToolWindowManager`];
//! - the editor area: gpui-base's dock, skinned as IntelliJ editor tab
//!   strips, hosting [`EditorItem`]s;
//! - the status bar, with a [`StatusBarWidgetRegistry`].
//!
//! Every command is an `actions` id: the workspace registers specs for the
//! main menu and handlers for the commands it owns (tool window activation,
//! splitting, theme switching, …), and its root routes `RunAction` to the
//! registry.
//!
//! Call [`init`] once after `actions::init`, `ij_theme::init` and
//! `ij_ui::init`; [`Workspace::new`] calls it if needed.

mod editor_area;
mod editor_item;
mod header;
pub mod macros;
mod main_menu;
mod notifications;
mod persistence;
mod status_bar;
mod tool_window;
mod workspace;

use actions::ActionRegistry;
use gpui_kit::component::TitleBar;
use gpui_kit::{App, Global, KeyBinding, WindowBounds, WindowDecorations, WindowOptions, px, size};

pub use editor_item::{
    EditorItem, EditorItemRegistry, EditorItemState, EditorItemView, EditorPanel, PLACEHOLDER_KIND,
    PlaceholderEditor,
};
pub use gpui_kit::base::dock::PanelId;
pub use header::FrameButtons;
pub use main_menu::{main_menu_actions, main_menu_groups};
pub use notifications::{
    NOTIFICATIONS_TOOL_WINDOW, Notification, NotificationCenter, NotificationCenterEvent,
    NotificationDisplayType, NotificationEntry, NotificationGroup, NotificationId,
    NotificationKind, NotificationLink, NotificationsView, format_timestamp, notification_groups,
    notify, notify_with_balloon, register_notification_group, set_notification_display_types,
};
/// The notification group ids Intelicraft registers.
pub mod notification_group_ids {
    /// "Plugin Updates": the marketplace found updates.
    pub const PLUGIN_UPDATES: &str = "Plugin Updates";
    /// "IDE Updates": a new version of the application is ready.
    pub const IDE_UPDATES: &str = "IDE Updates";
    /// "Plugin Notifications": what plugins show.
    pub const PLUGINS: &str = "Plugin Notifications";
    /// "Language Servers": a server is missing or a tool was installed.
    pub const LANGUAGE_SERVERS: &str = "Language Servers";
    /// "File Saving": a file could not be saved.
    pub const FILE_SAVING: &str = "File Saving";
    /// "Vcs Notifications": Git operations that worked.
    pub const VCS_NOTIFICATIONS: &str = "Vcs Notifications";
    /// "Vcs Important Messages": Git operations that failed.
    pub const VCS_IMPORTANT: &str = "Vcs Important Messages";
}
pub use persistence::{LayoutStore, WorkspaceLayout};
pub use status_bar::{StatusBarWidgetRegistry, StatusWidgetScope, TextStatusWidget, widget_ids};
pub use tool_window::{
    PlaceholderToolWindow, ToolWindowAnchor, ToolWindowContentFactory, ToolWindowDescriptor,
    ToolWindowEvent, ToolWindowManager,
};
pub use workspace::{
    ProjectInfo, RunWidgetState, SplitDirection, Workspace, set_presentation_assistant,
    toggle_theme,
};

gpui_kit::actions!(
    workspace,
    [
        /// Moves focus from a tool window back to the editor (`Escape`).
        FocusEditor,
        /// Closes the topmost workspace overlay (`Escape`).
        CloseOverlay,
    ]
);

/// The key context of a tool window's content.
pub const TOOL_WINDOW_CONTEXT: &str = "ToolWindow";

/// Marks that [`init`] ran.
struct Initialized;

impl Global for Initialized {}

/// Binds the workspace keys and registers its action specs and handlers.
/// Idempotent.
pub fn init(cx: &mut App) {
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    actions::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", FocusEditor, Some(TOOL_WINDOW_CONTEXT)),
        KeyBinding::new("escape", CloseOverlay, Some("SearchEverywhereStub")),
    ]);
    main_menu::register_specs(cx);
    workspace::register_editor_panel_builder(cx);
    register_handlers(cx);
}

/// The options of a project window: a client-side decorated window (the
/// header is the title bar, as IntelliJ's custom frame decorations on
/// Linux), centered at the initial size.
pub fn window_options(cx: &App) -> WindowOptions {
    // The initial frame size, not an IntelliJ metric: IntelliJ sizes a new
    // frame from the screen, and this is a comfortable default for 1080p.
    let initial = size(px(1280.), px(800.));
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, initial, cx)),
        window_decorations: Some(WindowDecorations::Client),
        // The Wayland app id and X11 class: the desktop file's name, so the
        // shell shows its icon and name for the window.
        app_id: Some("dev.intelicraft.Intelicraft".into()),
        ..TitleBar::window_options()
    }
}

pub(crate) fn ensure_init(cx: &mut App) {
    init(cx);
}

/// The handlers of the commands the workspace owns. Each runs on the
/// workspace of the window the action was dispatched in.
fn register_handlers(cx: &mut App) {
    use workspace::with_workspace;

    let registry = ActionRegistry::global_mut(cx);
    macros::register(registry);
    registry.on_run("ToggleFullScreen", |window, _| window.toggle_fullscreen());
    registry.on_run("ToggleZenMode", |window, cx| {
        with_workspace(window, cx, Workspace::toggle_zen_mode);
    });
    registry.on_run("HideActiveWindow", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            let manager = this.tool_windows().clone();
            let active = manager.read(cx).active(window, cx);
            if let Some(id) = active {
                manager.update(cx, |manager, cx| manager.hide(&id, window, cx));
                this.focus_editor_area(window, cx);
            }
        });
    });
    registry.on_run("HideAllWindows", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            this.tool_windows()
                .clone()
                .update(cx, |manager, cx| manager.hide_all(window, cx));
            this.focus_editor_area(window, cx);
        });
    });
    registry.on_run("StoreDefaultLayout", |window, cx| {
        with_workspace(window, cx, |this, _, cx| {
            this.tool_windows()
                .clone()
                .update(cx, |manager, _| manager.store_current_layout());
        });
    });
    registry.on_run("RestoreDefaultLayout", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            this.tool_windows()
                .clone()
                .update(cx, |manager, cx| manager.restore_current_layout(window, cx));
        });
    });
    registry.on_run("RestoreFactoryDefaultLayout", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            this.tool_windows()
                .clone()
                .update(cx, |manager, cx| manager.restore_default_layout(window, cx));
        });
    });
    registry.on_run("JumpToLastWindow", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            let manager = this.tool_windows().clone();
            let last = manager.read(cx).last_active().cloned();
            if let Some(id) = last {
                manager.update(cx, |manager, cx| manager.activate(&id, window, cx));
            }
        });
    });
    registry.on_run("SplitVertically", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            this.split(SplitDirection::Right, window, cx)
        });
    });
    registry.on_run("SplitHorizontally", |window, cx| {
        with_workspace(window, cx, |this, window, cx| {
            this.split(SplitDirection::Down, window, cx)
        });
    });
    // Window | Editor Tabs: Select Next/Previous Tab (Alt+Right/Left).
    for (id, forward) in [("NextTab", true), ("PreviousTab", false)] {
        registry.on_run(id, move |window, cx| {
            with_workspace(window, cx, |this, window, cx| {
                this.select_adjacent_tab(forward, window, cx)
            });
        });
    }
    registry.on_run("UnsplitAll", |window, cx| {
        with_workspace(window, cx, |this, window, cx| this.unsplit_all(window, cx));
    });
    // `CloseContent` (Ctrl+F4) closes the active editor tab; `CloseEditor`
    // is its keymap-less twin.
    for id in ["CloseContent", "CloseEditor"] {
        registry.on_run(id, |window, cx| {
            with_workspace(window, cx, |this, window, cx| {
                if let Some(tab) = this.active_tab() {
                    this.close_tab(tab, window, cx);
                }
            });
        });
    }
    registry.on_run("QuickChangeLookAndFeel", |_, cx| toggle_theme(cx));
    if !registry.has_handler("SearchEverywhere") {
        registry.on_run("SearchEverywhere", |window, cx| {
            with_workspace(window, cx, |this, window, cx| {
                this.open_search_everywhere(window, cx)
            });
        });
    }
}
