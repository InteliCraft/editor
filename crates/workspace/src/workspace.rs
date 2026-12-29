//! [`Workspace`]: the root view of a project window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use actions::{
    ActionId, ActionRegistry, ActionSpec, ActiveKeymap, DoubleModifierDetector, RunAction,
};
use anyhow::Result;
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::dock::{
    DockArea, DockEvent, DockPlacement, InsertTarget, PaneRef, PanelId, PanelInfo, register_panel,
};
use gpui_kit::base::{HandleEdge, Placement, resize_handle};
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyElement, AnyView, AnyWindowHandle, App, Axis, Context, DismissEvent,
    DragMoveEvent, Entity, FocusHandle, Focusable, Global, IntoElement, KeyDownEvent,
    ModifiersChangedEvent, Render, SharedString, Subscription, Task, WeakEntity, Window, anchored,
    deferred, div, relative,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, IjThemeKind, ij_px, ij_px_f};
use ij_ui::{
    ActionButton, IjMenu, Island, IslandKind, JbPopup, MenuBarStep, MenuKind, SearchField,
    Separator, StripeButton, StripeSide, ToolWindowHeader, ToolbarButton, island_insets,
};

use crate::editor_area::{IjDockRenderer, editor_panel, panel_id_of};
use crate::editor_item::{
    EDITOR_PANEL_NAME, EditorItem, EditorItemRegistry, EditorItemState, EditorPanel,
    EditorPanelEvent, PlaceholderEditor,
};
use crate::header::{
    FrameButtonRow, FrameButtons, ProductIcon, ProjectWidget, frame_gradient,
    next_project_color_index, project_color_index, valid_color_index,
};
use crate::main_menu;
use crate::persistence::{LayoutStore, WorkspaceLayout};
use crate::status_bar::StatusBarWidgetRegistry;
use crate::tool_window::{
    ToolWindowAnchor, ToolWindowDescriptor, ToolWindowEvent, ToolWindowManager,
};
use crate::{CloseOverlay, FocusEditor};

/// A main toolbar item's slot: the button inside `MainToolbar.Icon.insets`.
fn toolbar_slot(cx: &App) -> gpui_kit::Div {
    let insets = cx.ij_tokens().main_toolbar().button_insets();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h_full()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
}

/// The layout to restore when leaving Zen Mode.
struct ZenLayout {
    fullscreen: bool,
    visible: Vec<SharedString>,
}

/// The expanded main menu bar (`ExpandableMenu`): which group is open,
/// and what its items act on.
struct MainMenuBar {
    group: usize,
    menu: Option<(Entity<IjMenu>, [Subscription; 2])>,
    action_context: FocusHandle,
    target: main_menu::MenuTarget,
    tool_windows: Rc<[(ActionId, SharedString)]>,
}

/// The project a workspace shows: its name and root, and what the header
/// widgets display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectInfo {
    name: SharedString,
    root: PathBuf,
    branch: Option<SharedString>,
    run_configuration: Option<SharedString>,
    home: bool,
}

impl ProjectInfo {
    /// The project `name` at `root`.
    pub fn new(name: impl Into<SharedString>, root: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
            branch: None,
            run_configuration: None,
            home: false,
        }
    }

    /// The frame without a project (IntelliJ's Home frame): the header
    /// shows a home widget named `name` instead of the project widget, and
    /// no Run widget.
    pub fn home(name: impl Into<SharedString>, root: impl Into<PathBuf>) -> Self {
        Self {
            home: true,
            ..Self::new(name, root)
        }
    }

    /// Whether this is the Home frame.
    pub fn is_home(&self) -> bool {
        self.home
    }

    /// The VCS branch the VCS widget shows.
    pub fn branch(mut self, branch: impl Into<SharedString>) -> Self {
        self.branch = Some(branch.into());
        self
    }

    /// The selected run configuration.
    pub fn run_configuration(mut self, name: impl Into<SharedString>) -> Self {
        self.run_configuration = Some(name.into());
        self
    }

    /// The name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The branch the VCS widget shows, if any.
    pub fn branch_name(&self) -> Option<&SharedString> {
        self.branch.as_ref()
    }

    /// The selected run configuration, if any.
    pub fn run_configuration_name(&self) -> Option<&SharedString> {
        self.run_configuration.as_ref()
    }

    /// The root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// What the header's Run widget shows (IntelliJ's `RedesignedRunWidget`).
/// Its buttons dispatch the actions `ChooseRunConfiguration`, `Run`,
/// `Debug` and `Stop`; whoever owns run configurations handles them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunWidgetState {
    /// The selected configuration; `None` shows "Current File".
    pub configuration: Option<SharedString>,
    /// The configuration's type icon; the application icon when `None`.
    pub icon: Option<IconKey>,
    /// Whether the selected configuration can run now.
    pub runnable: bool,
    /// Whether it can be debugged.
    pub debuggable: bool,
    /// How many of the project's runs are active: Run becomes a filled
    /// Rerun and the filled Stop appears while any is.
    pub running: usize,
    /// How many debug sessions are alive: Debug becomes a filled Rerun
    /// Debug, the selected configuration's icon gets the live dot, and
    /// Stop appears.
    pub debugging: usize,
    /// Whether a debug session is suspended: Run becomes Resume.
    pub paused: bool,
}

/// Which way Split Right / Split Down divides the active editor group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SplitDirection {
    /// A new group to the right (`SplitVertically`).
    Right,
    /// A new group below (`SplitHorizontally`).
    Down,
}

/// The workspaces by window, so registry actions reach the workspace of the
/// window they run in.
#[derive(Default)]
struct WorkspaceWindows(HashMap<AnyWindowHandle, WeakEntity<Workspace>>);

impl Global for WorkspaceWindows {}

/// The drag payload of a tool window resize handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResizeToolWindow(ToolWindowAnchor);

impl Render for ResizeToolWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::Empty
    }
}

/// The stand-in for Search Everywhere until the search feature registers
/// its own `SearchEverywhere` handler.
struct SearchEverywhereStub {
    query: Entity<InputState>,
}

impl Render for SearchEverywhereStub {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = cx.ij_tokens().text().info_foreground();
        let row = cx.ij_tokens().list().row_height();
        JbPopup::new().title("Search Everywhere").w_full().child(
            div()
                .flex()
                .flex_col()
                .p(ij_px(cx.ij_tokens().popup().selection_inset(), cx))
                .child(SearchField::new(&self.query))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(ij_px(row * 3, cx))
                        .text_color(hint)
                        .child("Type to search classes, files, symbols and actions"),
                ),
        )
    }
}

/// The root view of a project window: the Islands main frame with the
/// header, the tool window stripes and islands, the editor area and the
/// status bar.
///
/// # Extension points
///
/// - tool windows: [`Self::register_tool_window`] with any content view;
/// - editor tabs: [`Self::open_item`] with an [`EditorItem`]; restoring a
///   session goes through [`EditorItemRegistry`];
/// - status bar: [`Self::status_bar`], a [`StatusBarWidgetRegistry`];
/// - actions: every command is an [`ActionId`] in the `actions` registry.
pub struct Workspace {
    project: ProjectInfo,
    run_widget: RunWidgetState,
    color_index: usize,
    frame_buttons: FrameButtons,
    focus: FocusHandle,
    editor_focus: FocusHandle,
    tool_windows: Entity<ToolWindowManager>,
    dock: Entity<DockArea>,
    status_bar: Entity<StatusBarWidgetRegistry>,
    panel_subscriptions: HashMap<PanelId, Subscription>,
    active_panel: Option<PanelId>,
    detector: DoubleModifierDetector,
    /// The expanded main menu bar and its open group.
    main_menu: Option<MainMenuBar>,
    zen: Option<ZenLayout>,
    /// What had focus when the last mouse button went down, before the
    /// click moved it: the main menu acts on that view.
    focus_before_click: Option<FocusHandle>,
    /// Where the header's VCS widget was last laid out, for the branch
    /// popup to open under it.
    vcs_widget_bounds: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    /// Where the Run widget's configuration selector was last laid out,
    /// for the run configurations popup to open under it.
    run_selector_bounds: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    search: Option<Entity<SearchEverywhereStub>>,
    action_hint: Option<ActionHint>,
    empty_editor: Option<AnyView>,
    store: Option<LayoutStore>,
    save_task: Option<Task<()>>,
    /// The balloon history the Notifications tool window shows.
    notifications: Entity<crate::NotificationCenter>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// A workspace for `project`. With a `store`, the saved layout is
    /// restored now (tool window visibility as tool windows register) and
    /// changes are saved back.
    pub fn new(
        project: ProjectInfo,
        store: Option<LayoutStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::ensure_init(cx);
        let saved = store.as_ref().and_then(|store| match store.load() {
            Ok(layout) => layout,
            Err(error) => {
                eprintln!("intelicraft: ignoring the saved workspace layout: {error:#}");
                None
            }
        });

        let tool_windows = cx.new(|_| ToolWindowManager::new());
        let dock = cx.new(|cx| {
            DockArea::new("editor-area", Some(1), window, cx).with_renderer(Rc::new(IjDockRenderer))
        });
        dock.update(cx, |dock, cx| dock.set_center_emptiable(true, window, cx));
        let status_bar = cx.new(StatusBarWidgetRegistry::new);
        let notifications = cx.new(|_| crate::NotificationCenter::new());

        if let Some(layout) = &saved {
            tool_windows.update(cx, |manager, _| {
                manager.restore(layout.visible_tool_windows().to_vec(), layout.weights());
            });
            if let Some(state) = layout.editor_area() {
                dock.update(cx, |dock, cx| {
                    if let Err(error) = dock.load(state, window, cx) {
                        eprintln!("intelicraft: ignoring the saved editor tabs: {error:#}");
                    }
                });
            }
        }

        let subscriptions = vec![
            cx.subscribe_in(&tool_windows, window, |this, _, event, _, cx| {
                this.sync_notifications_panel(cx);
                match event {
                    ToolWindowEvent::LayoutChanged => this.schedule_save(cx),
                    ToolWindowEvent::Registered(_) => cx.notify(),
                }
            }),
            cx.observe(&notifications, |_, _, cx| cx.notify()),
            cx.subscribe_in(&dock, window, |this, _, event, window, cx| {
                if let DockEvent::LayoutChanged = event {
                    this.sync_panels(window, cx);
                    this.schedule_save(cx);
                }
            }),
            cx.observe(&tool_windows, |_, _, cx| cx.notify()),
            cx.observe(&status_bar, |_, _, cx| cx.notify()),
        ];

        window.on_window_should_close(cx, Self::can_close_window);
        let window_handle = window.window_handle();
        let weak = cx.weak_entity();
        cx.default_global::<WorkspaceWindows>()
            .0
            .insert(window_handle, weak);
        cx.on_release(move |_, cx| {
            if cx.has_global::<WorkspaceWindows>() {
                cx.global_mut::<WorkspaceWindows>().0.remove(&window_handle);
            }
        })
        .detach();

        let color_index = Self::resolve_color_index(&project, store.as_ref(), saved.as_ref());
        let new_color = saved.as_ref().and_then(WorkspaceLayout::color_index) != Some(color_index);
        let focus = cx.focus_handle();
        let editor_focus = cx.focus_handle();
        let mut this = Self {
            color_index,
            run_widget: RunWidgetState {
                configuration: project.run_configuration.clone(),
                runnable: project.run_configuration.is_some(),
                debuggable: project.run_configuration.is_some(),
                ..RunWidgetState::default()
            },
            frame_buttons: FrameButtons::default(),
            project,
            focus,
            editor_focus,
            tool_windows,
            dock,
            status_bar,
            panel_subscriptions: HashMap::new(),
            active_panel: None,
            detector: DoubleModifierDetector::new(),
            main_menu: None,
            zen: None,
            focus_before_click: None,
            vcs_widget_bounds: Default::default(),
            run_selector_bounds: Default::default(),
            search: None,
            action_hint: None,
            empty_editor: None,
            store,
            save_task: None,
            notifications,
            _subscriptions: subscriptions,
        };
        this.sync_panels(window, cx);
        this.focus_editor_area(window, cx);
        if new_color {
            // Keep the new project's color with its layout.
            this.schedule_save(cx);
        }
        this
    }

    /// The workspace of `window`, if it has one.
    pub fn for_window(window: &Window, cx: &App) -> Option<Entity<Workspace>> {
        cx.try_global::<WorkspaceWindows>()
            .and_then(|windows| windows.0.get(&window.window_handle()))
            .and_then(WeakEntity::upgrade)
    }

    /// Whether closing would still discard edits, e.g. after a failed save.
    pub fn has_unsaved_changes(&self, cx: &App) -> bool {
        self.items(cx).iter().any(|(_, item)| item.is_modified(cx))
    }

    /// The custom frame and native close requests share this guard. A
    /// dirty window closes asynchronously only after all saves succeeded.
    pub(crate) fn can_close_window(window: &mut Window, cx: &mut App) -> bool {
        let Some(workspace) = Self::for_window(window, cx) else {
            return true;
        };
        if !workspace.read(cx).has_unsaved_changes(cx) {
            return true;
        }
        let items = workspace.read(cx).items(cx);
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            for (_, item) in items {
                // A previous view may already have saved this document.
                let save = cx.update(|cx| item.is_modified(cx).then(|| item.save_before_close(cx)));
                if let Some(save) = save
                    && !save.await
                {
                    return;
                }
            }
            let _ = handle.update(cx, |_, window, cx| {
                if !workspace.read(cx).has_unsaved_changes(cx) {
                    window.remove_window();
                }
            });
        })
        .detach();
        false
    }

    /// The project.
    pub fn project(&self) -> &ProjectInfo {
        &self.project
    }

    /// The project's palette entry, as `ProjectWindowCustomizerService`
    /// resolves it: the entry saved with the layout; for a project opened
    /// the first time, the entry after the last new project's (saved back);
    /// without a store, the path's hash.
    fn resolve_color_index(
        project: &ProjectInfo,
        store: Option<&LayoutStore>,
        saved: Option<&WorkspaceLayout>,
    ) -> usize {
        if let Some(index) = valid_color_index(saved.and_then(WorkspaceLayout::color_index)) {
            return index;
        }
        let Some(store) = store else {
            return project_color_index(project.root());
        };
        // `Random().nextInt(COLOR_COUNT)` for the first project ever.
        let random = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos() as usize);
        let index = next_project_color_index(store.last_color_index(), random);
        if let Err(error) = store.save_last_color_index(index) {
            eprintln!("intelicraft: could not save the project color: {error:#}");
        }
        index
    }

    /// The palette entry of the frame gradient and the project avatar.
    pub fn project_color_index(&self) -> usize {
        self.color_index
    }

    /// Gives the project the palette entry `index` (wrapped into the
    /// palette), as choosing a color in the project widget does, and saves
    /// it with the layout.
    pub fn set_project_color_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index % crate::header::PROJECT_COLOR_COUNT as usize;
        if self.color_index != index {
            self.color_index = index;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// The window bounds of the header's VCS widget, once laid out;
    /// IntelliJ opens the branch popup under it.
    pub fn vcs_widget_bounds(&self) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.vcs_widget_bounds.get()
    }

    /// The window bounds of the Run widget's configuration selector, once
    /// laid out; IntelliJ opens the run configurations popup under it.
    pub fn run_selector_bounds(&self) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.run_selector_bounds.get()
    }

    /// Shows `branch` in the header's VCS widget (hidden when `None`).
    /// Clicking it dispatches `Vcs.Branches`.
    pub fn set_branch(&mut self, branch: Option<SharedString>, cx: &mut Context<Self>) {
        if self.project.branch != branch {
            self.project.branch = branch;
            cx.notify();
        }
    }

    /// What the Run widget shows.
    pub fn run_widget(&self) -> &RunWidgetState {
        &self.run_widget
    }

    /// Updates the Run widget.
    pub fn set_run_widget(&mut self, state: RunWidgetState, cx: &mut Context<Self>) {
        if self.run_widget != state {
            self.project.run_configuration = state.configuration.clone();
            self.run_widget = state;
            cx.notify();
        }
    }

    /// Chooses the window buttons the header draws. The default follows
    /// the desktop.
    pub fn set_frame_buttons(&mut self, buttons: FrameButtons, cx: &mut Context<Self>) {
        self.frame_buttons = buttons;
        cx.notify();
    }

    /// The tool window manager.
    pub fn tool_windows(&self) -> &Entity<ToolWindowManager> {
        &self.tool_windows
    }

    /// The status bar widgets.
    pub fn status_bar(&self) -> &Entity<StatusBarWidgetRegistry> {
        &self.status_bar
    }

    /// The notifications of this window, shown by the Notifications tool
    /// window.
    pub fn notifications(&self) -> &Entity<crate::NotificationCenter> {
        &self.notifications
    }

    /// Opening the Notifications tool window reads its notifications.
    fn sync_notifications_panel(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .tool_windows
            .read(cx)
            .is_visible(crate::NOTIFICATIONS_TOOL_WINDOW);
        self.notifications
            .update(cx, |center, cx| center.set_panel_visible(visible, cx));
    }

    /// The editor area's dock.
    pub fn dock(&self) -> &Entity<DockArea> {
        &self.dock
    }

    /// The window's root focus handle.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The focus handle of the empty editor area.
    pub fn editor_area_focus(&self) -> &FocusHandle {
        &self.editor_focus
    }

    /// Shows `view` in the editor island while no editor tab is open, in
    /// place of IntelliJ's shortcut hints (the Home frame's quick actions).
    pub fn set_empty_editor(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.empty_editor = view;
        cx.notify();
    }

    /// Registers a tool window and its activation action (spec and handler).
    pub fn register_tool_window(
        &mut self,
        descriptor: ToolWindowDescriptor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = descriptor.id().clone();
        let action = descriptor.activate_action().clone();
        let registry = ActionRegistry::global_mut(cx);
        registry.register(ActionSpec::new(action.clone(), descriptor.title().clone()));
        registry.on_run(action, move |window, cx| {
            let id = id.clone();
            with_workspace(window, cx, move |this, window, cx| {
                this.tool_windows
                    .update(cx, |manager, cx| manager.activate_or_hide(&id, window, cx));
            });
        });
        self.tool_windows
            .update(cx, |manager, cx| manager.register(descriptor, window, cx));
    }

    // Editor tabs.

    fn center_panels(&self, cx: &App) -> Vec<Entity<EditorPanel>> {
        let dock = self.dock.read(cx);
        dock.layout(DockPlacement::Center)
            .map(|tree| {
                tree.panels()
                    .filter_map(|id| dock.panel(id).and_then(editor_panel).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Subscribes to new panels, forgets removed ones, and keeps the active
    /// panel valid.
    fn sync_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panels = self.center_panels(cx);
        let ids: Vec<PanelId> = panels.iter().map(panel_id_of).collect();
        self.panel_subscriptions.retain(|id, _| ids.contains(id));
        for panel in &panels {
            let id = panel_id_of(panel);
            if let std::collections::hash_map::Entry::Vacant(slot) =
                self.panel_subscriptions.entry(id)
            {
                slot.insert(cx.subscribe_in(
                    panel,
                    window,
                    move |this, _, event: &EditorPanelEvent, _, cx| {
                        let EditorPanelEvent::Focused = event;
                        if this.active_panel != Some(id) {
                            this.active_panel = Some(id);
                            cx.notify();
                        }
                    },
                ));
            }
        }
        if self
            .active_panel
            .is_none_or(|active| !ids.contains(&active))
        {
            self.active_panel = self.displayed_panel(cx).or_else(|| ids.first().copied());
        }
        cx.notify();
    }

    /// The panel displayed by the first tab group.
    fn displayed_panel(&self, cx: &App) -> Option<PanelId> {
        let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
        let mut found = None;
        tree.root().walk(&mut |node| {
            if found.is_none()
                && let PaneRef::Tabs { panels, active_ix } = node.kind()
            {
                found = panels.get(active_ix).or_else(|| panels.first()).copied();
            }
        });
        found
    }

    fn panel_entity(&self, id: PanelId, cx: &App) -> Option<Entity<EditorPanel>> {
        self.dock.read(cx).panel(id).and_then(editor_panel).cloned()
    }

    /// The editor tabs, in tree order, with their items.
    pub fn items(&self, cx: &App) -> Vec<(PanelId, Rc<dyn EditorItem>)> {
        self.center_panels(cx)
            .into_iter()
            .map(|panel| (panel_id_of(&panel), panel.read(cx).item().clone()))
            .collect()
    }

    /// The active editor tab.
    pub fn active_tab(&self) -> Option<PanelId> {
        self.active_panel
    }

    /// The item of the active editor tab.
    pub fn active_item(&self, cx: &App) -> Option<Rc<dyn EditorItem>> {
        self.active_panel
            .and_then(|id| self.panel_entity(id, cx))
            .map(|panel| panel.read(cx).item().clone())
    }

    /// The number of editor tab groups.
    pub fn editor_group_count(&self, cx: &App) -> usize {
        let Some(tree) = self.dock.read(cx).layout(DockPlacement::Center) else {
            return 0;
        };
        let mut count = 0;
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind()
                && !panels.is_empty()
            {
                count += 1;
            }
        });
        count
    }

    /// Opens `item` in a new tab of the active group, makes it active and
    /// focuses it.
    pub fn open_item(
        &mut self,
        item: Rc<dyn EditorItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PanelId {
        let target_group = self.active_group(cx);
        let panel = cx.new(|cx| EditorPanel::new(item, window, cx));
        let id = panel_id_of(&panel);
        self.dock.update(cx, |dock, cx| {
            dock.add_panel(panel.clone(), DockPlacement::Center, None, window, cx);
            if let Some(node) = target_group
                && dock
                    .layout(DockPlacement::Center)
                    .and_then(|tree| tree.find_panel_node(id))
                    != Some(node)
            {
                dock.move_panel(
                    id,
                    InsertTarget::Tabs {
                        node,
                        ix: None,
                        activate: true,
                    },
                    window,
                    cx,
                );
            }
            dock.select_panel(id, window, cx);
        });
        self.sync_panels(window, cx);
        self.activate_tab(id, window, cx);
        id
    }

    /// Shows `tab` in its group and focuses it.
    pub fn activate_tab(&mut self, tab: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.panel_entity(tab, cx) else {
            return;
        };
        self.dock
            .update(cx, |dock, cx| dock.select_panel(tab, window, cx));
        self.active_panel = Some(tab);
        let focus = panel.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// Closes `tab`.
    pub fn close_tab(&mut self, tab: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.panel_entity(tab, cx) else {
            return;
        };
        let item = panel.read(cx).item().clone();
        if item.is_modified(cx) {
            let saved = item.save_before_close(cx);
            cx.spawn_in(window, async move |this, cx| {
                if saved.await {
                    let _ = this.update_in(cx, |this, window, cx| {
                        // A new edit may have arrived while saving.
                        if !item.is_modified(cx) {
                            this.close_tab(tab, window, cx);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        self.dock
            .update(cx, |dock, cx| dock.remove_panel(panel, window, cx));
        self.sync_panels(window, cx);
        if self.active_panel.is_none() {
            self.editor_focus.focus(window, cx);
        }
    }

    /// The group of the active tab.
    fn active_group(&self, cx: &App) -> Option<gpui_kit::base::dock::NodeId> {
        let id = self.active_panel?;
        self.dock
            .read(cx)
            .layout(DockPlacement::Center)?
            .find_panel_node(id)
    }

    /// Split Right / Split Down: a copy of the active tab in a new group
    /// beside the active one.
    pub fn split(
        &mut self,
        direction: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_panel else {
            return;
        };
        let Some(node) = self.active_group(cx) else {
            return;
        };
        let Some(panel) = self.panel_entity(active, cx) else {
            return;
        };
        let item = panel.read(cx).item().clone();
        let moved = match item.duplicate(window, cx) {
            Some(copy) => {
                let copy = cx.new(|cx| EditorPanel::new(copy, window, cx));
                self.dock.update(cx, |dock, cx| {
                    dock.add_panel(copy.clone(), DockPlacement::Center, None, window, cx);
                });
                panel_id_of(&copy)
            }
            None => active,
        };
        let placement = match direction {
            SplitDirection::Right => Placement::Right,
            SplitDirection::Down => Placement::Bottom,
        };
        self.dock.update(cx, |dock, cx| {
            dock.split_at(node, moved, placement, window, cx)
        });
        self.sync_panels(window, cx);
        self.activate_tab(moved, window, cx);
    }

    /// The editor tab groups in tree order: each group's node and tabs.
    fn tab_groups(&self, cx: &App) -> Vec<(gpui_kit::base::dock::NodeId, Vec<PanelId>)> {
        let Some(tree) = self.dock.read(cx).layout(DockPlacement::Center) else {
            return Vec::new();
        };
        let mut groups = Vec::new();
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind()
                && !panels.is_empty()
            {
                groups.push((node.id(), panels.to_vec()));
            }
        });
        groups
    }

    /// Select Next Tab / Select Previous Tab (`NextTab`, `PreviousTab`):
    /// the neighbouring tab of the active tab's group, wrapping around.
    pub fn select_adjacent_tab(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_panel else {
            return;
        };
        let groups = self.tab_groups(cx);
        let Some(tabs) = groups
            .iter()
            .map(|(_, tabs)| tabs)
            .find(|tabs| tabs.contains(&active))
        else {
            return;
        };
        let Some(ix) = tabs.iter().position(|tab| *tab == active) else {
            return;
        };
        let next = if forward {
            (ix + 1) % tabs.len()
        } else {
            (ix + tabs.len() - 1) % tabs.len()
        };
        let next = tabs[next];
        self.activate_tab(next, window, cx);
    }

    /// Unsplit All (`UnsplitAll`): every tab moves into the first group,
    /// and a split's copy of a tab that group shows already closes.
    pub fn unsplit_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self.tab_groups(cx);
        let Some(((target, first), rest)) = groups.split_first() else {
            return;
        };
        let state_of = |this: &Self, id: PanelId, cx: &App| {
            this.panel_entity(id, cx)
                .and_then(|panel| panel.read(cx).item().persisted_state(cx))
        };
        let mut shown: Vec<_> = first
            .iter()
            .filter_map(|id| state_of(self, *id, cx))
            .collect();
        let active = self.active_panel;
        let mut keep_active = active;
        for (_, tabs) in rest {
            for &id in tabs {
                let state = state_of(self, id, cx);
                let duplicate = state
                    .as_ref()
                    .and_then(|state| shown.iter().position(|shown| shown == state));
                match duplicate {
                    Some(_) => {
                        if let Some(panel) = self.panel_entity(id, cx) {
                            if active == Some(id) {
                                keep_active = self.tab_with_state(state.as_ref(), first, cx);
                            }
                            self.dock
                                .update(cx, |dock, cx| dock.remove_panel(panel, window, cx));
                        }
                    }
                    None => {
                        let target = *target;
                        self.dock.update(cx, |dock, cx| {
                            dock.move_panel(
                                id,
                                InsertTarget::Tabs {
                                    node: target,
                                    ix: None,
                                    activate: false,
                                },
                                window,
                                cx,
                            )
                        });
                        shown.extend(state);
                    }
                }
            }
        }
        self.sync_panels(window, cx);
        if let Some(tab) = keep_active {
            self.activate_tab(tab, window, cx);
        }
    }

    /// The tab of `tabs` whose item has `state`.
    fn tab_with_state(
        &self,
        state: Option<&crate::EditorItemState>,
        tabs: &[PanelId],
        cx: &App,
    ) -> Option<PanelId> {
        let state = state?;
        tabs.iter().copied().find(|id| {
            self.panel_entity(*id, cx)
                .and_then(|panel| panel.read(cx).item().persisted_state(cx))
                .as_ref()
                == Some(state)
        })
    }

    /// Moves focus to the active editor, or to the empty editor area.
    pub fn focus_editor_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_panel.and_then(|id| self.panel_entity(id, cx)) {
            Some(panel) => {
                let focus = panel.read(cx).focus_handle(cx);
                focus.focus(window, cx);
            }
            None => self.editor_focus.focus(window, cx),
        }
    }

    /// Whether focus is in the editor area.
    pub fn is_editor_area_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor_focus.contains_focused(window, cx)
            || self
                .center_panels(cx)
                .iter()
                .any(|panel| panel.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    // Persistence.

    /// The current layout.
    pub fn layout(&self, cx: &App) -> WorkspaceLayout {
        let manager = self.tool_windows.read(cx);
        let dock = self.dock.read(cx).dump(cx);
        // Zen mode is transient. Do not persist a stripped-down layout.
        let visible = self
            .zen
            .as_ref()
            .map_or_else(|| manager.visible_ids(), |state| state.visible.clone());
        WorkspaceLayout::new(visible, manager.weights(), Some(&dock))
            .with_color_index(self.color_index)
    }

    /// Writes the layout to the store now. Without a store it does nothing.
    pub fn save_layout(&self, cx: &App) -> Result<()> {
        match &self.store {
            Some(store) => store.save(&self.layout(cx)),
            None => Ok(()),
        }
    }

    /// Schedules persistence after an item's saved identity or the layout changes.
    pub fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SAVE_DELAY_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = this.save_layout(cx) {
                    eprintln!("intelicraft: could not save the workspace layout: {error:#}");
                }
            });
        }));
    }

    /// Temporarily hide tool windows, stripes and the status bar and
    /// return to the window's previous fullscreen state on exit.
    pub(crate) fn toggle_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.zen.take() {
            if state.fullscreen != window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            self.tool_windows.update(cx, |manager, cx| {
                manager.hide_all(window, cx);
                for id in state.visible {
                    manager.show(&id, window, cx);
                }
            });
        } else {
            self.zen = Some(ZenLayout {
                fullscreen: window.is_fullscreen(),
                visible: self.tool_windows.read(cx).visible_ids(),
            });
            if !window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            self.tool_windows
                .update(cx, |manager, cx| manager.hide_all(window, cx));
        }
        self.focus_editor_area(window, cx);
        cx.notify();
    }

    // Overlays.

    /// Expands the main menu bar in place of the hamburger button, with
    /// the File menu open (`ExpandableMenu.switchState`).
    pub fn open_main_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_main_menu(0, window, cx);
    }

    fn start_main_menu(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tool_windows: Rc<[(ActionId, SharedString)]> = self
            .tool_windows
            .read(cx)
            .descriptors()
            .map(|descriptor| {
                (
                    descriptor.activate_action().clone(),
                    descriptor.title().clone(),
                )
            })
            .collect();
        // Items act on, and are enabled for, the focused view; dismissing
        // the menu returns focus there.
        let action_context = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let target = main_menu::MenuTarget::capture(window);
        self.main_menu = Some(MainMenuBar {
            group,
            menu: None,
            action_context,
            target,
            tool_windows,
        });
        self.open_main_menu_group(group, window, cx);
    }

    /// Opens the popup of the main menu group `group` under its name.
    fn open_main_menu_group(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.main_menu.as_mut() else {
            return;
        };
        let action_context = bar.action_context.clone();
        let target = bar.target.clone();
        let tool_windows = bar.tool_windows.clone();
        let menu = IjMenu::build(MenuKind::Main, window, cx, move |menu, window, cx| {
            main_menu::build_group(
                group,
                menu.action_context(action_context.clone()),
                &tool_windows,
                &target,
                window,
                cx,
            )
        });
        let dismiss = cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
            this.close_main_menu(
                menu.read(cx).focus_handle(cx).contains_focused(window, cx),
                window,
                cx,
            );
        });
        let step = cx.subscribe_in(&menu, window, |this, _, step: &MenuBarStep, window, cx| {
            let Some(bar) = &this.main_menu else {
                return;
            };
            let count = main_menu::main_menu_groups().count();
            let group = match step {
                MenuBarStep::Previous => (bar.group + count - 1) % count,
                MenuBarStep::Next => (bar.group + 1) % count,
            };
            this.open_main_menu_group(group, window, cx);
            if let Some(menu) = this.main_menu.as_ref().and_then(|bar| bar.menu.as_ref()) {
                menu.0.update(cx, |menu, cx| menu.select_first(cx));
            }
        });
        menu.read(cx).focus_handle(cx).focus(window, cx);
        bar.group = group;
        bar.menu = Some((menu, [dismiss, step]));
        cx.notify();
    }

    /// Collapses the main menu bar; `restore_focus` gives the focus back
    /// to the view the menu acted on.
    fn close_main_menu(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(bar) = self.main_menu.take()
            && restore_focus
        {
            bar.action_context.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether the main menu is open.
    pub fn is_main_menu_open(&self) -> bool {
        self.main_menu.is_some()
    }

    /// The open popup of the main menu bar, if any.
    pub fn main_menu_popup(&self) -> Option<Entity<IjMenu>> {
        self.main_menu
            .as_ref()
            .and_then(|bar| bar.menu.as_ref())
            .map(|(menu, _)| menu.clone())
    }

    /// Opens the Search Everywhere stand-in.
    pub fn open_search_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search everywhere"));
        query.read(cx).focus_handle(cx).focus(window, cx);
        self.search = Some(cx.new(|_| SearchEverywhereStub { query }));
        cx.notify();
    }

    /// Whether the Search Everywhere stand-in is open.
    pub fn is_search_everywhere_open(&self) -> bool {
        self.search.is_some()
    }

    fn close_overlay(&mut self, _: &CloseOverlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.focus_editor_area(window, cx);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn on_focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor_area(window, cx);
    }

    fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self
            .detector
            .modifiers_changed(&event.modifiers, Instant::now())
        else {
            return;
        };
        let ids: Vec<ActionId> = ActiveKeymap::get(cx)
            .map(|keymap| keymap.double_modifier_actions(key).cloned().collect())
            .unwrap_or_default();
        for id in ids {
            window.dispatch_action(RunAction::new(id).boxed_clone(), cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) {
        if !event.keystroke.is_modifier_key() {
            self.detector.key_pressed(Instant::now());
        }
    }

    // Rendering.

    fn render_header(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().main_toolbar();
        let persistent =
            ij_ui::AppearanceOptions::get(cx).enabled(ij_ui::AppearanceOption::MainMenuBar);
        TitleBar::new()
            // The header draws IntelliJ's window buttons itself.
            .window_controls(false)
            .h(ij_px(tokens.height(), cx))
            .bg(IjColor::TRANSPARENT)
            .border_color(IjColor::TRANSPARENT)
            .pl(ij_px(tokens.product_icon_inset(), cx))
            .text_color(tokens.foreground())
            .child(ProductIcon)
            .when(!persistent && self.main_menu.is_none(), |this| {
                this.child(
                    div()
                        .flex_none()
                        .ml(ij_px(tokens.product_icon_gap(), cx))
                        .child(
                            ToolbarButton::icon("main-menu", icons::general::MENU)
                                .tooltip("Main Menu")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    // The menu acts on the view that had
                                    // focus before the click, as IntelliJ's
                                    // menus act on the last focused
                                    // component.
                                    if let Some(before) = this.focus_before_click.take() {
                                        before.focus(window, cx);
                                    }
                                    this.open_main_menu(window, cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("main-toolbar")
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .map(
                        |this| match self.main_menu.as_ref().filter(|_| !persistent) {
                            // The expanded menu bar takes the hamburger's place
                            // and the left widgets'; the rest of the toolbar
                            // stays, dimmed under a shadow that closes the menu
                            // when clicked (`ExpandableMenu.ShadowComponent`).
                            Some(_) => {
                                let shadow = tokens
                                    .background()
                                    .with_alpha(cx.ij_tokens().menu().bar_shadow_alpha());
                                this.ml(ij_px(tokens.product_icon_gap(), cx))
                                    .child(self.render_main_menu_bar(cx))
                                    .child(
                                        div()
                                            .relative()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .pr(ij_px(tokens.placeholder_inset(), cx))
                                            .children(self.render_toolbar_end(cx))
                                            .child(
                                                div()
                                                    .id("main-menu-shadow")
                                                    .absolute()
                                                    .inset_0()
                                                    .occlude()
                                                    .bg(shadow)
                                                    .on_mouse_down(
                                                        gpui_kit::MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            this.close_main_menu(true, window, cx);
                                                        }),
                                                    ),
                                            ),
                                    )
                            }
                            None => this
                                .px(ij_px(tokens.placeholder_inset(), cx))
                                .children(self.render_toolbar_start(cx))
                                .children(self.render_toolbar_end(cx)),
                        },
                    ),
            )
            .child(FrameButtonRow::new(self.frame_buttons.clone()))
    }

    /// The main toolbar's left widgets: the project (or home) widget and
    /// the VCS widget.
    fn render_toolbar_start(&self, cx: &App) -> Vec<AnyElement> {
        let mut children = Vec::new();
        if self.project.home {
            children.push(
                toolbar_slot(cx)
                    .child(
                        ToolbarButton::widget("home-widget", self.project.name.clone())
                            .leading_icon(icons::general::HOME, IconSize::Small)
                            .chevron(true)
                            .on_click(|event, window, cx| {
                                crate::header::project_menu(true, event, window, cx)
                            }),
                    )
                    .into_any_element(),
            );
        } else {
            children.push(
                toolbar_slot(cx)
                    .child(ProjectWidget::new(
                        "project-widget",
                        self.project.name.clone(),
                        self.color_index,
                        self.project.root(),
                    ))
                    .into_any_element(),
            );
        }
        if let Some(branch) = self.project.branch.clone() {
            let bounds = self.vcs_widget_bounds.clone();
            children.push(
                toolbar_slot(cx)
                    .relative()
                    .child(
                        ToolbarButton::widget("vcs-widget", branch)
                            .leading_icon(icons::toolwindows::VCS, IconSize::Small)
                            .tooltip("Git Branch")
                            .action("Vcs.Branches"),
                    )
                    .child(
                        gpui_kit::canvas(
                            move |widget, _, _| bounds.set(Some(widget)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .into_any_element(),
            );
        }
        children
    }

    /// The main toolbar's right part: the Run widget, Search Everywhere and
    /// Settings, after a flexible gap.
    fn render_toolbar_end(&self, cx: &App) -> Vec<AnyElement> {
        let mut children = vec![div().flex_1().into_any_element()];
        if !self.project.home {
            children.push(self.render_run_widget(cx).into_any_element());
        }
        children.push(
            toolbar_slot(cx)
                .child(
                    ToolbarButton::icon("search-everywhere", icons::general::SEARCH)
                        .action("SearchEverywhere"),
                )
                .into_any_element(),
        );
        children.push(
            toolbar_slot(cx)
                .child(
                    ToolbarButton::icon("settings", icons::general::SETTINGS)
                        .action("ShowSettings"),
                )
                .into_any_element(),
        );
        children
    }

    /// The expanded main menu bar (`IdeJMenuBar` in `ExpandableMenu`): the
    /// group names, the open one selected with its popup under it.
    /// Pressing a name opens its group, or closes the open one; while a
    /// group is open, pointing at another opens that one.
    fn render_main_menu_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().menu();
        let toolbar = *cx.ij_tokens().main_toolbar();
        let outer = tokens.bar_selection_outer_insets();
        let open = self
            .main_menu
            .as_ref()
            .and_then(|bar| bar.menu.as_ref().map(|(menu, _)| (bar.group, menu.clone())));
        div()
            .id("main-menu-bar")
            .flex()
            .flex_row()
            .flex_none()
            .h_full()
            .pr(ij_px(tokens.bar_panel_right_padding(), cx))
            .children(main_menu::main_menu_groups().enumerate().map(|(ix, name)| {
                let selected = open.as_ref().is_some_and(|(group, _)| *group == ix);
                let popup = open
                    .as_ref()
                    .filter(|(group, _)| *group == ix)
                    .map(|(_, menu)| menu.clone());
                div()
                    .id(SharedString::from(format!("main-menu-group:{name}")))
                    .test_support()
                    .relative()
                    .flex()
                    .flex_none()
                    .h_full()
                    .pt(ij_px(outer.top, cx))
                    .pb(ij_px(outer.bottom, cx))
                    .role(gpui_kit::Role::MenuItem)
                    .aria_label(name)
                    .on_mouse_down(
                        gpui_kit::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if this
                                .main_menu
                                .as_ref()
                                .is_some_and(|bar| bar.group == ix && bar.menu.is_some())
                            {
                                this.close_main_menu(true, window, cx);
                            } else if this.main_menu.is_none() {
                                if let Some(before) = this.focus_before_click.take() {
                                    before.focus(window, cx);
                                }
                                this.start_main_menu(ix, window, cx);
                            } else {
                                this.open_main_menu_group(ix, window, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, _, window, cx| {
                        let switch = this
                            .main_menu
                            .as_ref()
                            .is_some_and(|bar| bar.menu.is_some() && bar.group != ix);
                        if switch {
                            this.open_main_menu_group(ix, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .px(ij_px(tokens.bar_item_padding(), cx))
                            .rounded(ij_theme::ij_radius(tokens.bar_selection_arc(), cx))
                            .text_color(toolbar.foreground())
                            .when(selected, |this| this.bg(toolbar.button_hover_background()))
                            .child(name),
                    )
                    .when_some(popup, |this, menu| {
                        // The popup opens under the group, one pixel below
                        // the toolbar (`JMenu.getPopupMenuOrigin`).
                        this.child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom(-ij_px(tokens.bar_popup_offset(), cx))
                                .child(
                                    deferred(
                                        anchored()
                                            .snap_to_window()
                                            .child(div().occlude().child(menu)),
                                    )
                                    .with_priority(1),
                                ),
                        )
                    })
            }))
    }

    /// The Run widget (`RedesignedRunWidget`): the run configuration
    /// selector, Run, Debug and More, each inside the widget's directional
    /// gap, then the slot the Stop button takes while something runs
    /// (`InactiveStopActionPlaceholder`) and the toolbar's right border.
    ///
    /// Without a run configuration the selector reads "Current File" and
    /// Run and Debug are disabled: nothing here can run a file yet. Run and
    /// Debug draw 16px icons in their 30px buttons, unlike the 20px icons of
    /// the other toolbar buttons.
    fn render_run_widget(&self, cx: &App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().main_toolbar();
        let insets = tokens.button_insets();
        let gap = ij_px(tokens.run_button_gap(), cx);
        let state = &self.run_widget;
        let runnable = state.runnable;
        let running = state.running > 0;
        let debugging = state.debugging > 0;
        let live = running || debugging;
        let selector = match state.configuration.clone() {
            Some(name) => ToolbarButton::widget("run-configuration", name)
                .leading_icon(
                    state.icon.unwrap_or(icons::run_configurations::APPLICATION),
                    IconSize::Small,
                )
                .badge(live.then(|| tokens.run_live_badge().into())),
            None => ToolbarButton::widget("run-configuration", "Current File"),
        }
        .action("ChooseRunConfiguration");
        // A suspended debug session turns Run into Resume
        // (`XDebuggerResumeAction` in the widget's executor group).
        let (run, run_action, run_tooltip) = match (state.paused, running, runnable) {
            (true, _, _) => (icons::run::RESUME, "Resume", "Resume Program"),
            (false, true, _) => (icons::run::RERUN_STROKE, "Run", "Rerun"),
            (false, false, true) => (icons::run::RUN, "Run", "Run"),
            (false, false, false) => (icons::run::RUN_STROKE, "Run", "Run"),
        };
        let run_enabled = runnable || state.paused;
        let debug = match (debugging, state.debuggable) {
            (true, _) => icons::run::RESTART_DEBUG_STROKE,
            (false, true) => icons::run::DEBUG,
            (false, false) => icons::run::DEBUG_STROKE,
        };
        // On their fills, IntelliJ paints the stroke variants
        // (`RunWidgetButtonLook.paintIcon`, `toStrokeIcon`).
        let debuggable = state.debuggable;
        let selector_bounds = self.run_selector_bounds.clone();
        let running_fill = tokens.run_running_background().into();
        let button = |cx: &App| {
            div()
                .flex_none()
                .px(gap)
                .h(ij_px(tokens.button_size().height, cx))
        };
        div()
            .id("run-widget")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h_full()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pr(ij_px(tokens.run_toolbar_right_inset(), cx))
            .child(
                button(cx).child(
                    div().relative().child(selector).child(
                        gpui_kit::canvas(
                            move |widget, _, _| selector_bounds.set(Some(widget)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
                ),
            )
            .child(
                button(cx).child(
                    ToolbarButton::icon("run", run)
                        .leading_icon(run, IconSize::Small)
                        .tooltip(run_tooltip)
                        .action(run_action)
                        .fill((running && !state.paused).then_some(running_fill))
                        .disabled(!run_enabled),
                ),
            )
            .child(
                button(cx).child(
                    ToolbarButton::icon("debug", debug)
                        .leading_icon(debug, IconSize::Small)
                        .tooltip(if debugging { "Rerun Debug" } else { "Debug" })
                        .action("Debug")
                        .fill(debugging.then_some(running_fill))
                        .disabled(!debuggable && !debugging),
                ),
            )
            .when(live, |this| {
                this.child(
                    button(cx).child(
                        ToolbarButton::icon("stop", icons::run::STOP_STROKE)
                            .leading_icon(icons::run::STOP_STROKE, IconSize::Small)
                            .tooltip("Stop")
                            .action("Stop")
                            .fill(Some(tokens.run_stop_background().into())),
                    ),
                )
            })
            .child(
                button(cx).child(
                    ToolbarButton::icon("run-more", icons::general::MORE_VERTICAL)
                        .tooltip("More Actions")
                        .on_click(|event, window, cx| {
                            ij_ui::open_context_menu(
                                event.position(),
                                window,
                                cx,
                                |mut menu, window, cx| {
                                    for id in [
                                        "ChooseRunConfiguration",
                                        "ChooseDebugConfiguration",
                                        "editRunConfigurations",
                                        "ViewBreakpoints",
                                    ] {
                                        if let Some(text) = actions::action_text(id, cx) {
                                            menu = menu.item(
                                                ij_ui::MenuItem::run_action(id, text, cx).disabled(
                                                    !actions::is_action_enabled(id, window, cx),
                                                ),
                                            );
                                        }
                                    }
                                    menu
                                },
                            );
                        }),
                ),
            )
            .when(!live, |this| {
                this.child(button(cx).w(ij_px(tokens.button_size().width, cx) + gap + gap))
            })
    }

    fn stripe_button(
        &self,
        descriptor: &ToolWindowDescriptor,
        side: StripeSide,
        window: &Window,
        cx: &Context<Self>,
    ) -> StripeButton {
        let manager = self.tool_windows.read(cx);
        let id = descriptor.id().clone();
        StripeButton::new(
            SharedString::from(format!("stripe-{id}")),
            descriptor.icon(),
            descriptor.title().clone(),
        )
        .side(side)
        .badge(
            (id.as_ref() == crate::NOTIFICATIONS_TOOL_WINDOW)
                .then(|| self.notifications.read(cx).unread_kind())
                .flatten()
                .map(|kind| crate::notifications::badge_color(kind, cx)),
        )
        .open(manager.is_visible(&id))
        .focused(manager.is_active(&id, window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.tool_windows
                .update(cx, |manager, cx| manager.toggle(&id, window, cx));
        }))
    }

    /// The frame of a stripe: the buttons' column, the line toward the pane
    /// (`ToolWindowLeftToolbar.createBorder`) and the line under the header
    /// (`ToolWindowToolbar.init`). Both lines are transparent in Islands, so
    /// only their room is kept.
    fn stripe_frame(&self, side: StripeSide, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
        let tokens = *cx.ij_tokens().stripe_toolbar();
        let line = ij_px(tokens.border_width(), cx);
        let id = match side {
            StripeSide::Left => "left-stripe",
            _ => "right-stripe",
        };
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_none()
            .w(ij_px(
                tokens.button_size().width + tokens.border_width(),
                cx,
            ))
            .pt(ij_px(tokens.top_border_width(), cx))
            .map(|this| match side {
                StripeSide::Left => this.pr(line),
                _ => this.pl(line),
            })
    }

    /// The line between the groups of a stripe (`StripeButtonSeparator`).
    fn stripe_separator(&self, side: StripeSide, cx: &App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().stripe_toolbar();
        let icon_padding = match side {
            StripeSide::Left => tokens.left_icon_padding(),
            _ => tokens.right_icon_padding(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(ij_px(tokens.separator_height(), cx))
            .pl(ij_px(icon_padding.left + tokens.separator_inset(), cx))
            .pr(ij_px(icon_padding.right + tokens.separator_inset(), cx))
            .child(Separator::horizontal().color(tokens.separator_color()))
    }

    fn open_tool_window_menu(
        &mut self,
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let manager = self.tool_windows.clone();
        ij_ui::open_context_menu(event.position(), window, cx, |mut menu, _, cx| {
            for descriptor in manager.read(cx).descriptors() {
                let id = descriptor.id().clone();
                let windows = manager.clone();
                let item = ij_ui::MenuItem::run_action(
                    descriptor.activate_action().as_str(),
                    descriptor.title().clone(),
                    cx,
                )
                .icon(descriptor.icon())
                .on_click(move |window, cx| {
                    windows.update(cx, |manager, cx| manager.activate(&id, window, cx));
                });
                menu = menu.item(item);
            }
            menu
        });
    }

    fn render_left_stripe(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let manager = self.tool_windows.read(cx);
        let side = StripeSide::Left;
        let (split, top): (Vec<_>, Vec<_>) = manager
            .stripe(ToolWindowAnchor::Left)
            .into_iter()
            .partition(|descriptor| manager.is_split(descriptor.id()));
        let button =
            |descriptor: &ToolWindowDescriptor| self.stripe_button(descriptor, side, window, cx);
        let top: Vec<_> = top.into_iter().map(button).collect();
        let split: Vec<_> = split.into_iter().map(button).collect();
        // The bottom group grows upward from the status bar: the first tool
        // window of the default layout is the lowest button.
        let bottom: Vec<_> = manager
            .stripe(ToolWindowAnchor::Bottom)
            .into_iter()
            .rev()
            .map(button)
            .collect();
        self.stripe_frame(side, cx)
            .children(top)
            .when(!split.is_empty(), |this| {
                this.child(self.stripe_separator(side, cx)).children(split)
            })
            .child(
                // `MoreSquareStripeButton`: the tool windows without a
                // stripe button.
                StripeButton::new(
                    "stripe-more",
                    icons::general::MORE_HORIZONTAL,
                    "More tool windows",
                )
                .side(side)
                .on_click(cx.listener(Self::open_tool_window_menu)),
            )
            .child(div().flex_1())
            .children(bottom)
    }

    fn render_right_stripe(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let manager = self.tool_windows.read(cx);
        let side = StripeSide::Right;
        let buttons: Vec<_> = manager
            .stripe(ToolWindowAnchor::Right)
            .into_iter()
            .map(|descriptor| self.stripe_button(descriptor, side, window, cx))
            .collect();
        (!buttons.is_empty()).then(|| {
            self.stripe_frame(side, cx)
                .children(buttons)
                .into_any_element()
        })
    }

    fn render_tool_window(
        &self,
        anchor: ToolWindowAnchor,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let manager = self.tool_windows.read(cx);
        let descriptor = manager.visible_on(anchor)?;
        let id = descriptor.id().clone();
        let content = manager.content(&id)?;
        let focus = manager.focus_handle(&id)?;
        let active = manager.is_active(&id, window, cx);
        let weight = manager.weight(anchor);
        let (axis, edge) = match anchor {
            ToolWindowAnchor::Left => (Axis::Horizontal, HandleEdge::Trailing),
            ToolWindowAnchor::Right => (Axis::Horizontal, HandleEdge::Leading),
            ToolWindowAnchor::Bottom => (Axis::Vertical, HandleEdge::Leading),
        };
        let hide_id = id.clone();
        let options_id = id.clone();
        // Content with its own header (the Project view) draws it itself.
        let header = (!descriptor.has_own_header()).then(|| {
            ToolWindowHeader::new(
                SharedString::from(format!("tool-window-header-{id}")),
                descriptor.title().clone(),
            )
            .active(active)
            .action(
                ActionButton::new(
                    SharedString::from(format!("tool-window-options-{id}")),
                    icons::general::MORE_VERTICAL,
                )
                .tooltip("Options")
                .on_click(cx.listener(
                    move |this, event: &gpui_kit::ClickEvent, window, cx| {
                        let manager = this.tool_windows.clone();
                        let id = options_id.clone();
                        ij_ui::open_context_menu(event.position(), window, cx, |menu, _, cx| {
                            menu.item(ij_ui::MenuItem::new("Hide").on_click(move |window, cx| {
                                manager.update(cx, |manager, cx| manager.hide(&id, window, cx));
                            }))
                            .item(ij_ui::MenuItem::run_action(
                                "HideAllWindows",
                                "Hide All Tool Windows",
                                cx,
                            ))
                            .separator()
                            .item(ij_ui::MenuItem::run_action(
                                "StoreDefaultLayout",
                                "Save Layout",
                                cx,
                            ))
                            .item(ij_ui::MenuItem::run_action(
                                "RestoreDefaultLayout",
                                "Restore Layout",
                                cx,
                            ))
                        });
                    },
                )),
            )
            .action(
                ActionButton::new(
                    SharedString::from(format!("tool-window-hide-{id}")),
                    icons::general::HIDE,
                )
                .tooltip("Hide")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tool_windows
                        .update(cx, |manager, cx| manager.hide(&hide_id, window, cx));
                    cx.stop_propagation();
                })),
            )
        });
        let handle = resize_handle::<ResizeToolWindow, ResizeToolWindow>(
            SharedString::from(format!("tool-window-resize-{id}")),
            axis,
        )
        .inside(edge)
        .with_appearance(Rc::new(|_, _, _| Some(div().into_any_element())))
        .on_drag(ResizeToolWindow(anchor), |drag, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| *drag)
        });
        let island = Island::new(IslandKind::ToolWindow)
            .relative()
            .size_full()
            .children(header)
            .child(
                div()
                    .id(SharedString::from(format!("tool-window-content-{id}")))
                    .key_context("ToolWindow")
                    .track_focus(&focus)
                    .flex_1()
                    .min_h_0()
                    .child(content),
            )
            .child(handle);
        // The tool window's component: its share of the pane, with the
        // island inside the island insets.
        let holder = island_holder(cx)
            .group(ij_ui::TOOL_WINDOW_GROUP)
            .flex_none()
            .map(|this| match anchor {
                ToolWindowAnchor::Bottom => this.w_full().h(relative(weight)),
                _ => this.h_full().w(relative(weight)),
            })
            .child(island);
        Some(holder.into_any_element())
    }

    fn render_editor_area(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        if self.dock.read(cx).is_empty(DockPlacement::Center, cx) {
            return island_holder(cx)
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.render_empty_editor(window, cx))
                .into_any_element();
        }
        // Every tab group pads itself by the island insets
        // (`IjTabGroupRenderer::frame`).
        div()
            .id("editor-area")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.dock.clone())
            .into_any_element()
    }

    /// The empty editor area with IntelliJ's hints
    /// (`EditorEmptyTextPainter`).
    fn render_empty_editor(&self, _: &Window, cx: &Context<Self>) -> AnyElement {
        if let Some(view) = &self.empty_editor {
            return Island::new(IslandKind::Editor)
                .size_full()
                .child(
                    div()
                        .id("empty-editor")
                        .track_focus(&self.editor_focus)
                        .size_full()
                        .child(view.clone()),
                )
                .into_any_element();
        }
        let tokens = *cx.ij_tokens().editor();
        let keymap = ActiveKeymap::get(cx);
        let shortcut = |id: &str, all: bool| -> Option<String> {
            let shortcuts = keymap?.shortcuts(id);
            if all {
                // Gestures first, joined with "or" (`getShortcutsText`).
                let mut sorted: Vec<_> = shortcuts.iter().collect();
                sorted.sort_by_key(|shortcut| {
                    !matches!(shortcut, actions::Shortcut::DoubleModifier(_))
                });
                let texts: Vec<String> =
                    sorted.into_iter().map(actions::display_shortcut).collect();
                (!texts.is_empty()).then(|| texts.join(" or "))
            } else {
                shortcuts
                    .iter()
                    .find(|shortcut| matches!(shortcut, actions::Shortcut::Keyboard(_)))
                    .map(actions::display_shortcut)
            }
        };
        let project_hidden = !self.tool_windows.read(cx).is_visible("Project")
            && self.tool_windows.read(cx).descriptor("Project").is_some();
        let mut lines: Vec<(&'static str, Option<String>)> =
            vec![("Search Everywhere", shortcut("SearchEverywhere", true))];
        if project_hidden {
            lines.push(("Project View", shortcut("ActivateProjectToolWindow", false)));
        }
        lines.extend([
            ("Go to File", shortcut("GotoFile", false)),
            ("Recent Files", shortcut("RecentFiles", false)),
            ("Navigation Bar", shortcut("ShowNavBar", false)),
        ]);
        let mut rows: Vec<AnyElement> = lines
            .into_iter()
            .filter_map(|(text, shortcut)| {
                let shortcut = shortcut?;
                Some(
                    div()
                        .flex()
                        .flex_row()
                        .child(SharedString::new_static(text))
                        .child("\u{a0}")
                        .child(
                            div()
                                .text_color(tokens.empty_text_shortcut_foreground())
                                .child(SharedString::from(shortcut)),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        rows.push(
            div()
                .child("Drop files here to open them")
                .into_any_element(),
        );

        Island::new(IslandKind::Editor)
            .size_full()
            .child(
                div()
                    .id("empty-editor")
                    .track_focus(&self.editor_focus)
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .h(relative(tokens.empty_text_height_ratio())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .text_size(ij_px(tokens.empty_text_font_size(), cx))
                            .line_height(relative(tokens.empty_text_line_spacing()))
                            .text_color(tokens.empty_text_foreground())
                            .whitespace_nowrap()
                            .children(rows),
                    ),
            )
            .into_any_element()
    }

    /// The navigation bar in the status bar (`NavBarPanel` in the New UI):
    /// the path from the project to the file, then the symbols around the
    /// caret. The project carries the module icon, the file its type icon,
    /// and chevrons separate the items.
    fn render_navigation_bar(
        &self,
        item: Option<&Rc<dyn EditorItem>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let tokens = *cx.ij_tokens().status_bar();
        let gap = ij_px(tokens.breadcrumbs_gap(), cx);
        let mut crumbs = item.map(|item| item.breadcrumbs(cx)).unwrap_or_default();
        if crumbs.is_empty() {
            crumbs.push(self.project.name.clone());
        }
        let file = item.map(|item| (item.tab_title(cx), item.tab_icon(cx)));
        let mut children: Vec<AnyElement> = Vec::new();
        for (ix, crumb) in crumbs.into_iter().enumerate() {
            let icon = if ix == 0 {
                Some(icons::nodes::MODULE)
            } else {
                file.as_ref()
                    .filter(|(title, _)| *title == crumb)
                    .and_then(|(_, icon)| *icon)
            };
            if ix > 0 {
                children.push(
                    div()
                        .flex_none()
                        .mx(gap)
                        .child(IjIcon::new(icons::general::CHEVRON_RIGHT))
                        .into_any_element(),
                );
            }
            if let Some(icon) = icon {
                children.push(
                    div()
                        .flex_none()
                        .mr(gap)
                        .child(IjIcon::new(icon))
                        .into_any_element(),
                );
            }
            children.push(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(crumb)
                    .into_any_element(),
            );
        }
        div()
            .id("status-breadcrumbs")
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            // The first item's own inset, as before every later item.
            .pl(gap)
            .text_size(ij_px(
                ij_theme::tokens::UI_FONT_SIZE + tokens.font_size_offset(),
                cx,
            ))
            .text_color(tokens.breadcrumbs_foreground())
            .children(children)
    }

    fn render_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().status_bar();
        let item = self.active_item(cx);
        let widgets = self.status_bar.read(cx).visible_views(item.is_some());
        div()
            .id("status-bar")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.height(tokens.text_height()), cx))
            .px(ij_px(tokens.horizontal_padding(), cx))
            .when_else(
                ij_ui::AppearanceOptions::get(cx).enabled(ij_ui::AppearanceOption::NavigationBar),
                |this| this.child(self.render_navigation_bar(item.as_ref(), cx)),
                |this| this.child(div().flex_1()),
            )
            .children(widgets)
    }

    fn render_overlays(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some(hint) = &self.action_hint
            && cx
                .try_global::<PresentationAssistant>()
                .is_some_and(|p| p.0)
        {
            let status = cx.ij_tokens().status_bar();
            let gap = ij_px(cx.ij_tokens().settings().label_gap(), cx);
            overlays.push(
                deferred(
                    div()
                        .id("presentation-assistant")
                        .test_support()
                        .absolute()
                        .bottom(ij_px(status.height(status.text_height()), cx) + gap)
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            JbPopup::new()
                                .max_w(relative(0.8))
                                .child(div().p(gap).text_ellipsis().child(hint.text.clone())),
                        ),
                )
                .into_any_element(),
            );
        }
        let toolbar = *cx.ij_tokens().main_toolbar();
        if let Some(search) = &self.search {
            overlays.push(
                deferred(
                    div()
                        .id("search-everywhere-overlay")
                        .absolute()
                        .top(ij_px(toolbar.height(), cx))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("search-everywhere")
                                .key_context("SearchEverywhereStub")
                                .occlude()
                                .w(relative(SEARCH_POPUP_WIDTH))
                                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                                    this.search = None;
                                    this.focus_editor_area(window, cx);
                                    cx.notify();
                                }))
                                .child(search.clone()),
                        ),
                )
                .into_any_element(),
            );
        }
        overlays
    }

    fn on_resize_drag(
        &mut self,
        event: &DragMoveEvent<ResizeToolWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ResizeToolWindow(anchor) = *event.drag(cx);
        let bounds = event.bounds;
        let position = event.event.position;
        let weight = match anchor {
            ToolWindowAnchor::Left => (position.x - bounds.left()) / bounds.size.width,
            ToolWindowAnchor::Right => (bounds.right() - position.x) / bounds.size.width,
            ToolWindowAnchor::Bottom => (bounds.bottom() - position.y) / bounds.size.height,
        };
        if weight.is_finite() {
            self.tool_windows
                .update(cx, |manager, cx| manager.set_weight(anchor, weight, cx));
        }
    }
}

/// How long layout changes settle before they are written.
const SAVE_DELAY_MS: u64 = 500;
/// The Search Everywhere stand-in's share of the window width.
const SEARCH_POPUP_WIDTH: f32 = 0.5;

struct PresentationAssistant(bool);

impl Global for PresentationAssistant {}

/// Show the name and current shortcut of commands dispatched through a project window.
pub fn set_presentation_assistant(enabled: bool, cx: &mut App) {
    cx.set_global(PresentationAssistant(enabled));
}

struct ActionHint {
    text: SharedString,
    _hide: Task<()>,
}

impl Workspace {
    fn show_action_hint(
        &mut self,
        action: &RunAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Capture runs before the focused view handles the command. Do not
        // interrupt dispatch or display an unavailable keymap alternative.
        if !cx
            .try_global::<PresentationAssistant>()
            .is_some_and(|p| p.0)
            || !actions::is_action_enabled(action.id(), window, cx)
        {
            return;
        }
        let Some(spec) = ActionRegistry::global(cx).spec(action.id()) else {
            return;
        };
        let text = match ij_ui::shortcut_text(action.id(), cx) {
            Some(shortcut) => format!("{}   {shortcut}", spec.text()).into(),
            None => spec.text().clone(),
        };
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.action_hint = None;
                cx.notify();
            });
        });
        self.action_hint = Some(ActionHint { text, _hide: hide });
        cx.notify();
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens();
        let gradient_center = self.gradient_center(cx);
        // The line around a client-side decorated frame on Linux
        // (`Window.undecorated.border`); a maximized or full-screen window
        // has none.
        let frame_border =
            if cfg!(target_os = "linux") && !window.is_maximized() && !window.is_fullscreen() {
                tokens.main_window().frame_border_width()
            } else {
                0
            };
        let frame_border_color = tokens.main_window().frame_border_color();
        let islands = tokens.island().enabled();
        let left = self.render_tool_window(ToolWindowAnchor::Left, window, cx);
        let right = self.render_tool_window(ToolWindowAnchor::Right, window, cx);
        let bottom = self.render_tool_window(ToolWindowAnchor::Bottom, window, cx);
        let editor = self.render_editor_area(window, cx);
        let overlays = self.render_overlays(cx);

        let pane = div()
            .id("tool-window-pane")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_drag_move(cx.listener(Self::on_resize_drag))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .children(left)
                    .child(div().flex().flex_col().flex_1().min_w_0().child(editor))
                    .children(right),
            )
            .children(bottom);

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(tokens.main_window().background())
            .when(frame_border > 0, |this| {
                this.border(ij_px(frame_border, cx))
                    .border_color(frame_border_color)
            })
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_color(tokens.text().foreground())
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.focus_before_click = window.focused(cx);
            }))
            .capture_action(cx.listener(Self::show_action_hint))
            .on_action(actions::handle_run_action)
            .on_action(cx.listener(Self::on_focus_editor))
            .on_action(cx.listener(Self::close_overlay))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_key_down(cx.listener(Self::on_key_down))
            .when(
                islands && ij_ui::AppearanceOptions::get(cx).project_colors(),
                |this| this.child(frame_gradient(gradient_center, self.color_index, cx)),
            )
            .child(self.render_header(window, cx))
            .when(
                ij_ui::AppearanceOptions::get(cx).enabled(ij_ui::AppearanceOption::MainMenuBar),
                |this| {
                    this.child(
                        div()
                            .flex_none()
                            .h(ij_px(tokens.menu().item_height(), cx))
                            .child(self.render_main_menu_bar(cx)),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .when(self.zen.is_none(), |this| {
                        this.child(self.render_left_stripe(window, cx))
                    })
                    .child(pane)
                    .when(self.zen.is_none(), |this| {
                        this.children(self.render_right_stripe(window, cx))
                    }),
            )
            .when(self.zen.is_none(), |this| {
                this.child(self.render_status_bar(cx))
            })
            .children(overlays)
    }
}

impl Workspace {
    /// The x of the project widget icon center (`gradientOffsetRelativeToRootPane`):
    /// the product icon and its gap, the main menu button, the toolbar
    /// placeholder's border, the widget's slot and margin, and half the avatar.
    fn gradient_center(&self, cx: &App) -> gpui_kit::Pixels {
        let toolbar = cx.ij_tokens().main_toolbar();
        let offset = toolbar.product_icon_inset()
            + toolbar.product_icon_size()
            + toolbar.product_icon_gap()
            + toolbar.button_size().width
            + toolbar.placeholder_inset()
            + toolbar.button_insets().left
            + toolbar.dropdown_insets().left
            + toolbar.button_icon_size() / 2;
        ij_px_f(offset as f32, cx)
    }
}

/// The component an island is painted in: the island sits inside the island
/// insets, so neighbouring holders need no gap.
fn island_holder(cx: &App) -> gpui_kit::Div {
    let insets = island_insets(cx);
    div()
        .flex()
        .flex_col()
        .pt(ij_px(insets.top, cx))
        .pl(ij_px(insets.left, cx))
        .pb(ij_px(insets.bottom, cx))
        .pr(ij_px(insets.right, cx))
}

/// Runs `f` on the workspace of `window`.
pub(crate) fn with_workspace(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
) {
    if let Some(workspace) = Workspace::for_window(window, cx) {
        workspace.update(cx, |workspace, cx| f(workspace, window, cx));
    }
}

/// Switches between Islands Dark and Islands Light.
pub fn toggle_theme(cx: &mut App) {
    let next = if cx.ij_theme().is_dark() {
        IjThemeKind::IslandsLight
    } else {
        IjThemeKind::IslandsDark
    };
    ij_theme::set_active(next, cx);
}

/// Registers the dock builder that restores editor tabs from a layout.
pub(crate) fn register_editor_panel_builder(cx: &mut App) {
    PlaceholderEditor::register(cx);
    register_panel(cx, EDITOR_PANEL_NAME, |context, window, cx| {
        let item = match context.info() {
            PanelInfo::Panel(value) => serde_json::from_value::<EditorItemState>(value.clone())
                .ok()
                .and_then(|state| EditorItemRegistry::build(&state, window, cx)),
            _ => None,
        };
        let item = item.unwrap_or_else(|| {
            Rc::new(cx.new(|cx| PlaceholderEditor::new("Unavailable", cx))) as Rc<dyn EditorItem>
        });
        std::sync::Arc::new(cx.new(|cx| EditorPanel::new(item, window, cx)))
    });
}
