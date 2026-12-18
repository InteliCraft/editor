//! [`PluginUiBridge`]: keeps every workspace window in step with the
//! plugins' tool windows, status bar widgets and notifications.

use std::collections::{HashMap, HashSet};

use actions::{ActionId, ActionRegistry};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, SharedString, Subscription, WeakEntity,
    Window,
};
use plugin_host::{
    Notification, PluginEvent, PluginManager, StatusWidget, ToolWindow, ToolWindowAnchor,
};
use workspace::{StatusWidgetScope, ToolWindowDescriptor, Workspace};

use crate::balloon::plugin_balloon;
use crate::icons::resolve_icon;
use crate::status_widget::PluginStatusWidget;
use crate::tool_window_view::{PluginToolWindowEvent, PluginToolWindowView};
use crate::windows::WorkspaceWindows;

/// The status bar order of plugin widgets: left of the built-in caret
/// position widget (order 10), in registration order.
pub const PLUGIN_STATUS_WIDGET_ORDER: i32 = 0;

/// Shows the UI contributions of plugins in workspace windows.
///
/// For every attached workspace it registers each plugin tool window (a
/// stripe button from the anchor, icon and title; a [`PluginToolWindowView`]
/// as content) and each status widget (a [`PluginStatusWidget`]), keeps
/// their content current, removes them when their plugin stops, and shows
/// plugin notifications as balloons in the active workspace window. User
/// input in a tool window goes back to the plugin through
/// [`PluginManager::dispatch_ui_event`].
pub struct PluginUiBridge {
    manager: Entity<PluginManager>,
    windows: WorkspaceWindows,
    slots: Vec<WorkspaceSlot>,
    notification_count: u64,
    _subscription: Subscription,
}

impl PluginUiBridge {
    /// A bridge for the plugins of `manager`. Attach workspace windows with
    /// [`Self::attach_workspace`].
    pub fn new(manager: Entity<PluginManager>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&manager, |this, _, event: &PluginEvent, cx| {
            this.on_plugin_event(event, cx);
        });
        Self {
            manager,
            windows: WorkspaceWindows::new(),
            slots: Vec::new(),
            notification_count: 0,
            _subscription: subscription,
        }
    }

    /// The plugin manager.
    pub fn manager(&self) -> &Entity<PluginManager> {
        &self.manager
    }

    /// The attached workspace windows, shared with
    /// [`WorkspaceEditorHost`](crate::WorkspaceEditorHost).
    pub fn workspace_windows(&self) -> WorkspaceWindows {
        self.windows.clone()
    }

    /// Shows the plugins' contributions in `workspace`, the root of
    /// `window`, from now on. Attaching a window twice does nothing; a
    /// released workspace is detached by itself.
    pub fn attach_workspace(
        &mut self,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = window.window_handle();
        if self.slots.iter().any(|slot| slot.window == handle) {
            return;
        }
        self.windows.insert(handle, workspace);
        cx.observe_release(workspace, move |this, _, cx| {
            this.detach_window(handle, cx);
        })
        .detach();
        // Plugins subscribed to `active-editor-changed` hear of tab switches.
        cx.observe(workspace, |this, _, cx| {
            this.manager
                .update(cx, |manager, cx| manager.check_active_editor(cx));
        })
        .detach();
        let mut slot = WorkspaceSlot {
            window: handle,
            workspace: workspace.downgrade(),
            tool_windows: HashMap::new(),
            widgets: HashMap::new(),
        };
        let snapshot = Snapshot::of(&self.manager, cx);
        let mut removed = Vec::new();
        slot.sync(
            workspace,
            &self.manager,
            &snapshot,
            &mut removed,
            window,
            cx,
        );
        self.slots.push(slot);
    }

    /// The content view of the tool window `key` ([`ToolWindow::key`]) in
    /// the workspace of `window`.
    pub fn tool_window_view(
        &self,
        window: AnyWindowHandle,
        key: &str,
    ) -> Option<Entity<PluginToolWindowView>> {
        self.slot(window)
            .and_then(|slot| slot.tool_windows.get(key))
            .map(|tool_window| tool_window.view.clone())
    }

    /// The view of the status widget `key` ([`StatusWidget::key`]) in the
    /// workspace of `window`.
    pub fn status_widget_view(
        &self,
        window: AnyWindowHandle,
        key: &str,
    ) -> Option<Entity<PluginStatusWidget>> {
        self.slot(window)
            .and_then(|slot| slot.widgets.get(key))
            .cloned()
    }

    fn slot(&self, window: AnyWindowHandle) -> Option<&WorkspaceSlot> {
        self.slots.iter().find(|slot| slot.window == window)
    }

    fn detach_window(&mut self, window: AnyWindowHandle, cx: &mut Context<Self>) {
        self.windows.remove(window);
        let Some(ix) = self.slots.iter().position(|slot| slot.window == window) else {
            return;
        };
        let slot = self.slots.remove(ix);
        let removed: Vec<ActionId> = slot
            .tool_windows
            .into_values()
            .map(|tool_window| tool_window.activate_action)
            .collect();
        self.release_actions(removed, cx);
    }

    fn on_plugin_event(&mut self, event: &PluginEvent, cx: &mut Context<Self>) {
        match event {
            PluginEvent::NotificationRequested {
                plugin_id,
                notification,
            } => self.show_notification(plugin_id, notification, cx),
            PluginEvent::ToolWindowRegistered { .. }
            | PluginEvent::ToolWindowContentChanged { .. }
            | PluginEvent::ToolWindowUnregistered { .. }
            | PluginEvent::StatusWidgetChanged { .. }
            | PluginEvent::StatusWidgetRemoved { .. }
            | PluginEvent::StatusChanged { .. }
            | PluginEvent::PluginsChanged => self.sync(cx),
            _ => {}
        }
    }

    /// Brings every attached workspace in line with the manager.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let snapshot = Snapshot::of(&self.manager, cx);
        let manager = self.manager.clone();
        let mut removed = Vec::new();
        self.slots.retain(|slot| slot.workspace.upgrade().is_some());
        for slot in &mut self.slots {
            let Some(workspace) = slot.workspace.upgrade() else {
                continue;
            };
            let result = slot.window.update(cx, |_, window, cx| {
                slot.sync(&workspace, &manager, &snapshot, &mut removed, window, cx);
            });
            if let Err(error) = result {
                log::warn!("cannot update the plugin contributions of a window: {error:#}");
            }
        }
        self.release_actions(removed, cx);
    }

    /// Drops the activation actions of removed tool windows that no
    /// workspace shows any more.
    fn release_actions(&mut self, removed: Vec<ActionId>, cx: &mut App) {
        for action in removed {
            let still_used = self.slots.iter().any(|slot| {
                slot.tool_windows
                    .values()
                    .any(|tool_window| tool_window.activate_action == action)
            });
            if !still_used && cx.has_global::<ActionRegistry>() {
                let registry = ActionRegistry::global_mut(cx);
                registry.unregister(action.as_str());
                registry.remove_handler(action.as_str());
            }
        }
    }

    fn show_notification(
        &mut self,
        plugin_id: &SharedString,
        notification: &Notification,
        cx: &mut Context<Self>,
    ) {
        let Some((window, _)) = self.windows.active(cx) else {
            log::info!(
                "no workspace window for the notification of {plugin_id}: {}",
                notification.title()
            );
            return;
        };
        self.notification_count += 1;
        let key = SharedString::from(format!("{plugin_id}#{}", self.notification_count));
        let notification = notification.clone();
        let result = window.update(cx, |_, window, cx| {
            let balloon = plugin_balloon(key, &notification, cx);
            let record = crate::balloon::plugin_notification_record(&notification)
                .with_group(workspace::notification_group_ids::PLUGINS);
            workspace::notify_with_balloon(window, record, balloon, cx);
        });
        if let Err(error) = result {
            log::warn!("cannot show the notification of {plugin_id}: {error:#}");
        }
    }
}

/// The plugins' UI contributions at one moment.
struct Snapshot {
    tool_windows: Vec<ToolWindow>,
    widgets: Vec<StatusWidget>,
}

impl Snapshot {
    fn of(manager: &Entity<PluginManager>, cx: &App) -> Self {
        let manager = manager.read(cx);
        Self {
            tool_windows: manager.tool_windows().cloned().collect(),
            widgets: manager.status_widgets().cloned().collect(),
        }
    }
}

/// One attached workspace and what the bridge registered in it.
struct WorkspaceSlot {
    window: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    tool_windows: HashMap<SharedString, ToolWindowSlot>,
    widgets: HashMap<SharedString, Entity<PluginStatusWidget>>,
}

struct ToolWindowSlot {
    /// What the stripe button was built from.
    frame: Frame,
    activate_action: ActionId,
    view: Entity<PluginToolWindowView>,
    _events: Subscription,
}

/// The parts of a tool window that its descriptor is built from.
#[derive(Clone, Debug, PartialEq)]
struct Frame {
    title: SharedString,
    icon: SharedString,
    anchor: ToolWindowAnchor,
}

impl Frame {
    fn of(tool_window: &ToolWindow) -> Self {
        Self {
            title: tool_window.title().clone(),
            icon: tool_window.icon().clone(),
            anchor: tool_window.anchor(),
        }
    }
}

fn workspace_anchor(anchor: ToolWindowAnchor) -> workspace::ToolWindowAnchor {
    match anchor {
        ToolWindowAnchor::Left => workspace::ToolWindowAnchor::Left,
        ToolWindowAnchor::Right => workspace::ToolWindowAnchor::Right,
        ToolWindowAnchor::Bottom => workspace::ToolWindowAnchor::Bottom,
    }
}

impl WorkspaceSlot {
    fn sync(
        &mut self,
        workspace: &Entity<Workspace>,
        manager: &Entity<PluginManager>,
        snapshot: &Snapshot,
        removed: &mut Vec<ActionId>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.sync_tool_windows(
            workspace,
            manager,
            &snapshot.tool_windows,
            removed,
            window,
            cx,
        );
        self.sync_widgets(workspace, &snapshot.widgets, cx);
    }

    fn sync_tool_windows(
        &mut self,
        workspace: &Entity<Workspace>,
        manager: &Entity<PluginManager>,
        tool_windows: &[ToolWindow],
        removed: &mut Vec<ActionId>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let desired: HashMap<SharedString, &ToolWindow> = tool_windows
            .iter()
            .map(|tool_window| (tool_window.key(), tool_window))
            .collect();
        let stale: Vec<SharedString> = self
            .tool_windows
            .iter()
            .filter(|(key, slot)| {
                desired
                    .get(*key)
                    .is_none_or(|tool_window| Frame::of(tool_window) != slot.frame)
            })
            .map(|(key, _)| key.clone())
            .collect();
        let manager_of_tool_windows = workspace.read(cx).tool_windows().clone();
        for key in stale {
            if let Some(slot) = self.tool_windows.remove(&key) {
                manager_of_tool_windows.update(cx, |manager, cx| manager.unregister(&key, cx));
                removed.push(slot.activate_action);
            }
        }

        for tool_window in tool_windows {
            let key = tool_window.key();
            if let Some(slot) = self.tool_windows.get(&key) {
                slot.view.update(cx, |view, cx| {
                    view.set_content(tool_window.content().cloned(), window, cx);
                });
                continue;
            }
            let view = cx.new(|cx| PluginToolWindowView::new(tool_window, window, cx));
            let events = {
                let manager = manager.clone();
                cx.subscribe(&view, move |view, event: &PluginToolWindowEvent, cx| {
                    let PluginToolWindowEvent::Ui { node_id, event } = event;
                    let (plugin_id, tool_window_id) = {
                        let view = view.read(cx);
                        (view.plugin_id().clone(), view.tool_window_id().clone())
                    };
                    let sent = manager.read(cx).dispatch_ui_event(
                        &plugin_id,
                        &tool_window_id,
                        node_id,
                        event.clone(),
                    );
                    if !sent {
                        log::debug!("{plugin_id} is not running; dropped a UI event");
                    }
                })
            };
            let content = view.clone();
            let descriptor = ToolWindowDescriptor::new(
                key.clone(),
                tool_window.title().clone(),
                resolve_icon(tool_window.icon()),
                workspace_anchor(tool_window.anchor()),
                move |_, _| content.clone().into(),
            );
            let activate_action = descriptor.activate_action().clone();
            workspace.update(cx, |workspace, cx| {
                workspace.register_tool_window(descriptor, window, cx);
            });
            self.tool_windows.insert(
                key,
                ToolWindowSlot {
                    frame: Frame::of(tool_window),
                    activate_action,
                    view,
                    _events: events,
                },
            );
        }
    }

    fn sync_widgets(
        &mut self,
        workspace: &Entity<Workspace>,
        widgets: &[StatusWidget],
        cx: &mut App,
    ) {
        let status_bar = workspace.read(cx).status_bar().clone();
        let desired: HashSet<SharedString> = widgets.iter().map(StatusWidget::key).collect();
        let stale: Vec<SharedString> = self
            .widgets
            .keys()
            .filter(|key| !desired.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            self.widgets.remove(&key);
            status_bar.update(cx, |status_bar, cx| status_bar.remove(&key, cx));
        }
        for widget in widgets {
            let key = widget.key();
            if let Some(view) = self.widgets.get(&key) {
                view.update(cx, |view, cx| view.set_widget(widget.clone(), cx));
                continue;
            }
            let view = cx.new(|_| PluginStatusWidget::new(widget.clone()));
            status_bar.update(cx, |status_bar, cx| {
                status_bar.add(
                    key.clone(),
                    PLUGIN_STATUS_WIDGET_ORDER,
                    StatusWidgetScope::Always,
                    view.clone().into(),
                    cx,
                );
            });
            self.widgets.insert(key, view);
        }
    }
}
