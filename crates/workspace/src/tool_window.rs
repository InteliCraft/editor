//! Tool windows: their descriptors and the [`ToolWindowManager`] that shows,
//! hides, activates and sizes them.

use std::collections::HashMap;
use std::rc::Rc;

use actions::ActionId;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, App, Context, EventEmitter, FocusHandle, IntoElement, Render, SharedString, Window,
};
use ij_assets::IconKey;
use serde::{Deserialize, Serialize};

/// Where a tool window docks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ToolWindowAnchor {
    /// Beside the editor, on the left. Its button is in the top group of the
    /// left stripe.
    Left,
    /// Beside the editor, on the right, with its button on the right stripe.
    Right,
    /// Under the editor. As in the New UI, its button is in the bottom group
    /// of the left stripe.
    Bottom,
}

impl ToolWindowAnchor {
    /// Every anchor, in stripe order.
    pub const ALL: [Self; 3] = [Self::Left, Self::Bottom, Self::Right];
}

/// Builds the content of a tool window the first time it is shown.
pub type ToolWindowContentFactory = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// What a tool window is: id, title, icon, anchor, and how to build its
/// content.
///
/// The content is any view; plugins render theirs into a view of their own
/// and register it here like any built-in tool window.
///
/// ```no_run
/// use gpui_kit::{AppContext as _, div, Empty};
/// use ij_assets::icons;
/// use workspace::{ToolWindowAnchor, ToolWindowDescriptor};
///
/// let project = ToolWindowDescriptor::new(
///     "Project",
///     "Project",
///     icons::toolwindows::PROJECT,
///     ToolWindowAnchor::Left,
///     |_, cx| cx.new(|_| Empty).into(),
/// )
/// .default_visible(true);
/// ```
#[derive(Clone)]
pub struct ToolWindowDescriptor {
    id: SharedString,
    title: SharedString,
    icon: IconKey,
    anchor: ToolWindowAnchor,
    default_visible: bool,
    stripe_button: bool,
    own_header: bool,
    focus_target: Option<FocusHandle>,
    activate_action: ActionId,
    content: ToolWindowContentFactory,
}

impl ToolWindowDescriptor {
    /// A tool window called `id`, shown with `title` and `icon` on `anchor`.
    ///
    /// The activation action defaults to IntelliJ's naming,
    /// `Activate<id without spaces>ToolWindow`, so the keymap's `Alt+1`,
    /// `Alt+4`, `Alt+9` and `Alt+F12` reach the tool windows called
    /// `Project`, `Run`, `Version Control` and `Terminal`.
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: IconKey,
        anchor: ToolWindowAnchor,
        content: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        let id = id.into();
        let activate_action = ActionId::from(activate_action_id(&id));
        Self {
            id,
            title: title.into(),
            icon,
            anchor,
            default_visible: false,
            stripe_button: true,
            own_header: false,
            focus_target: None,
            activate_action,
            content: Rc::new(content),
        }
    }

    /// Whether the tool window is open in a new project. Default `false`.
    pub fn default_visible(mut self, visible: bool) -> Self {
        self.default_visible = visible;
        self
    }

    /// Whether the stripe shows a button while the tool window is closed
    /// (`WindowInfo.isShowStripeButton`). Default `true`. IntelliJ keeps
    /// tool windows such as Run off the stripe until they have content; an
    /// open tool window always has its button.
    pub fn stripe_button(mut self, show: bool) -> Self {
        self.stripe_button = show;
        self
    }

    /// Whether the content draws its own tool window header, such as the
    /// Project view with its pane selector and tree actions. The workspace
    /// then draws none. Default `false`.
    pub fn own_header(mut self, own_header: bool) -> Self {
        self.own_header = own_header;
        self
    }

    /// The handle inside the content that takes keyboard focus when the
    /// tool window is activated, such as a tree. Without one, focus goes to
    /// the frame around the content.
    pub fn focus_target(mut self, focus: FocusHandle) -> Self {
        self.focus_target = Some(focus);
        self
    }

    /// Replaces the activation action id.
    pub fn with_activate_action(mut self, id: impl Into<ActionId>) -> Self {
        self.activate_action = id.into();
        self
    }

    /// The stable id, also the persistence key.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The header and stripe title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The stripe icon.
    pub fn icon(&self) -> IconKey {
        self.icon
    }

    /// The anchor.
    pub fn anchor(&self) -> ToolWindowAnchor {
        self.anchor
    }

    /// Whether it is open in a new project.
    pub fn is_default_visible(&self) -> bool {
        self.default_visible
    }

    /// Whether the stripe shows a button while the tool window is closed.
    pub fn has_stripe_button(&self) -> bool {
        self.stripe_button
    }

    /// Whether the content draws its own header.
    pub fn has_own_header(&self) -> bool {
        self.own_header
    }

    /// The action that activates it.
    pub fn activate_action(&self) -> &ActionId {
        &self.activate_action
    }
}

/// `ActivateToolWindowAction.Manager.getActionIdForToolWindow`.
pub(crate) fn activate_action_id(id: &str) -> String {
    let compact: String = id.chars().filter(|c| !c.is_whitespace()).collect();
    format!("Activate{compact}ToolWindow")
}

/// A registered tool window and its live state.
struct Entry {
    descriptor: ToolWindowDescriptor,
    visible: bool,
    content: Option<AnyView>,
    focus: FocusHandle,
}

/// What the [`ToolWindowManager`] reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ToolWindowEvent {
    /// A tool window was registered or unregistered.
    Registered(SharedString),
    /// Visibility or sizes changed; the layout should be saved.
    LayoutChanged,
}

/// The registry and layout of the tool windows of one workspace.
///
/// One tool window is visible per anchor, as in IntelliJ's default (unsplit)
/// mode: showing one hides the other on the same side. Sizes are weights,
/// the share of the tool window pane a side takes (`WindowInfoImpl.weight`):
/// 0.25 beside the editor and 0.33 under it, as in the New UI's default
/// layout.
pub struct ToolWindowManager {
    entries: Vec<Entry>,
    weights: HashMap<ToolWindowAnchor, f32>,
    /// Ids the saved layout listed as visible, consulted when a tool window
    /// registers.
    restored_visible: Option<Vec<SharedString>>,
    last_active: Option<SharedString>,
    /// The current layout as Window | Layouts saved it (`StoreDefaultLayout`):
    /// the open tool windows and the weights. `None` is the default layout.
    stored_layout: Option<StoredLayout>,
}

/// A tool window layout: which tool windows are open and how much of the
/// pane each side takes (`ToolWindowLayout`'s window infos).
#[derive(Clone, Debug, PartialEq)]
struct StoredLayout {
    visible: Vec<SharedString>,
    weights: HashMap<ToolWindowAnchor, f32>,
}

impl EventEmitter<ToolWindowEvent> for ToolWindowManager {}

/// `WindowInfoImpl.DEFAULT_WEIGHT`: the share of the pane a tool window
/// takes unless the default layout says otherwise.
pub(crate) const DEFAULT_WEIGHT: f32 = 0.33;
/// The weight the New UI's default layout gives the tool windows beside the
/// editor: Project, Commit, Structure and Notifications
/// (`DefaultToolWindowStripeBuilderImpl.addPlatformDefaultsV2` in
/// `platform/platform-impl/src/com/intellij/toolWindow/defaultToolWindowlayoutProvider.kt`).
pub(crate) const DEFAULT_SIDE_WEIGHT: f32 = 0.25;

/// The stripes of the New UI's default layout, in the order
/// `addPlatformDefaultsV2` adds the tool windows.
const DEFAULT_LEFT_STRIPE: [&str; 3] = ["Project", "Commit", "Structure"];
const DEFAULT_RIGHT_STRIPE: [&str; 5] = [
    "Notifications",
    "AIAssistant",
    "Database",
    "Gradle",
    "Maven",
];
const DEFAULT_BOTTOM_STRIPE: [&str; 5] = [
    "Version Control",
    "Problems",
    "Problems View",
    "Terminal",
    "Services",
];
/// The tool windows the default layout marks `isSplit`: they share their
/// side with another tool window, and their buttons follow a separator.
const DEFAULT_SPLIT: [&str; 1] = ["Structure"];

/// Where `id` sits on its stripe in the default layout; tool windows the
/// layout does not name follow the ones it does.
fn default_stripe_position(anchor: ToolWindowAnchor, id: &str) -> usize {
    let stripe: &[&str] = match anchor {
        ToolWindowAnchor::Left => &DEFAULT_LEFT_STRIPE,
        ToolWindowAnchor::Right => &DEFAULT_RIGHT_STRIPE,
        ToolWindowAnchor::Bottom => &DEFAULT_BOTTOM_STRIPE,
    };
    stripe
        .iter()
        .position(|other| *other == id)
        .unwrap_or(stripe.len())
}

/// The weight of a side nobody resized yet.
fn default_weight(anchor: ToolWindowAnchor) -> f32 {
    match anchor {
        ToolWindowAnchor::Left | ToolWindowAnchor::Right => DEFAULT_SIDE_WEIGHT,
        ToolWindowAnchor::Bottom => DEFAULT_WEIGHT,
    }
}
/// The smallest and largest weight a resize may set.
const WEIGHT_RANGE: (f32, f32) = (0.05, 0.85);

impl ToolWindowManager {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            weights: HashMap::new(),
            restored_visible: None,
            last_active: None,
            stored_layout: None,
        }
    }

    /// Applies a saved layout: weights now, visibility as tool windows
    /// register.
    pub(crate) fn restore(
        &mut self,
        visible: Vec<SharedString>,
        weights: HashMap<ToolWindowAnchor, f32>,
    ) {
        self.weights = weights;
        self.restored_visible = Some(visible);
    }

    /// Adds a tool window, or replaces the one with the same id. It opens if
    /// the saved layout lists it, or by default when there is no saved layout.
    pub fn register(
        &mut self,
        descriptor: ToolWindowDescriptor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = descriptor.id.clone();
        let visible = match &self.restored_visible {
            Some(ids) => ids.contains(&id),
            None => descriptor.default_visible,
        };
        let entry = Entry {
            descriptor,
            visible: false,
            content: None,
            focus: cx.focus_handle(),
        };
        match self.position(&id) {
            Some(ix) => self.entries[ix] = entry,
            None => self.entries.push(entry),
        }
        if visible {
            self.set_visible(&id, true, window, cx);
        }
        cx.emit(ToolWindowEvent::Registered(id));
        cx.notify();
    }

    /// Removes a tool window.
    pub fn unregister(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.position(id) {
            let entry = self.entries.remove(ix);
            cx.emit(ToolWindowEvent::Registered(entry.descriptor.id));
            cx.emit(ToolWindowEvent::LayoutChanged);
            cx.notify();
        }
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.descriptor.id.as_ref() == id)
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.descriptor.id.as_ref() == id)
    }

    /// The registered descriptors, in registration order.
    pub fn descriptors(&self) -> impl Iterator<Item = &ToolWindowDescriptor> {
        self.entries.iter().map(|entry| &entry.descriptor)
    }

    /// The tool windows with a button on the `anchor` stripe, in stripe
    /// order: the default layout's order, then registration order. A closed
    /// tool window without a stripe button is left out.
    pub fn stripe(&self, anchor: ToolWindowAnchor) -> Vec<&ToolWindowDescriptor> {
        let mut entries: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| entry.descriptor.anchor == anchor)
            .filter(|entry| entry.descriptor.stripe_button || entry.visible)
            .collect();
        // The sort is stable, so registration order breaks ties.
        entries.sort_by_key(|entry| default_stripe_position(anchor, &entry.descriptor.id));
        entries.into_iter().map(|entry| &entry.descriptor).collect()
    }

    /// Whether `id` is a split tool window in the default layout: its stripe
    /// button follows the separator.
    pub fn is_split(&self, id: &str) -> bool {
        DEFAULT_SPLIT.contains(&id)
    }

    /// The descriptor of `id`.
    pub fn descriptor(&self, id: &str) -> Option<&ToolWindowDescriptor> {
        self.entry(id).map(|entry| &entry.descriptor)
    }

    /// Whether `id` is open.
    pub fn is_visible(&self, id: &str) -> bool {
        self.entry(id).is_some_and(|entry| entry.visible)
    }

    /// Whether `id` holds keyboard focus.
    pub fn is_active(&self, id: &str, window: &Window, cx: &App) -> bool {
        self.entry(id)
            .is_some_and(|entry| entry.visible && entry.focus.contains_focused(window, cx))
    }

    /// The id of the tool window that holds focus, if any.
    pub fn active(&self, window: &Window, cx: &App) -> Option<SharedString> {
        self.entries
            .iter()
            .find(|entry| entry.visible && entry.focus.contains_focused(window, cx))
            .map(|entry| entry.descriptor.id.clone())
    }

    /// The open tool window on `anchor`.
    pub fn visible_on(&self, anchor: ToolWindowAnchor) -> Option<&ToolWindowDescriptor> {
        self.entries
            .iter()
            .find(|entry| entry.visible && entry.descriptor.anchor == anchor)
            .map(|entry| &entry.descriptor)
    }

    /// The ids of the open tool windows.
    pub fn visible_ids(&self) -> Vec<SharedString> {
        self.entries
            .iter()
            .filter(|entry| entry.visible)
            .map(|entry| entry.descriptor.id.clone())
            .collect()
    }

    /// The share of the pane the `anchor` side takes.
    pub fn weight(&self, anchor: ToolWindowAnchor) -> f32 {
        self.weights
            .get(&anchor)
            .copied()
            .unwrap_or_else(|| default_weight(anchor))
    }

    /// Every weight set so far.
    pub(crate) fn weights(&self) -> &HashMap<ToolWindowAnchor, f32> {
        &self.weights
    }

    /// Sets the share of the pane the `anchor` side takes, clamped.
    pub fn set_weight(&mut self, anchor: ToolWindowAnchor, weight: f32, cx: &mut Context<Self>) {
        let weight = weight.clamp(WEIGHT_RANGE.0, WEIGHT_RANGE.1);
        if (self.weight(anchor) - weight).abs() < f32::EPSILON {
            return;
        }
        self.weights.insert(anchor, weight);
        cx.emit(ToolWindowEvent::LayoutChanged);
        cx.notify();
    }

    /// The content view of an open tool window.
    pub(crate) fn content(&self, id: &str) -> Option<AnyView> {
        self.entry(id).and_then(|entry| entry.content.clone())
    }

    /// The focus handle wrapping a tool window's content.
    pub fn focus_handle(&self, id: &str) -> Option<FocusHandle> {
        self.entry(id).map(|entry| entry.focus.clone())
    }

    fn set_visible(
        &mut self,
        id: &str,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.position(id) else {
            return;
        };
        if self.entries[ix].visible == visible {
            return;
        }
        if visible {
            let anchor = self.entries[ix].descriptor.anchor;
            for entry in &mut self.entries {
                if entry.descriptor.anchor == anchor {
                    entry.visible = false;
                }
            }
            if self.entries[ix].content.is_none() {
                let factory = self.entries[ix].descriptor.content.clone();
                self.entries[ix].content = Some(factory(window, cx));
            }
        }
        self.entries[ix].visible = visible;
        cx.emit(ToolWindowEvent::LayoutChanged);
        cx.notify();
    }

    /// Opens `id` without moving focus.
    pub fn show(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_visible(id, true, window, cx);
    }

    /// Closes `id`.
    pub fn hide(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_visible(id, false, window, cx);
    }

    /// Opens `id` and moves focus into it.
    pub fn activate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_visible(id, true, window, cx);
        if let Some(entry) = self.entry(id) {
            entry
                .descriptor
                .focus_target
                .as_ref()
                .unwrap_or(&entry.focus)
                .focus(window, cx);
            self.last_active = Some(entry.descriptor.id.clone());
        }
    }

    /// The stripe button: closes an open tool window, opens and activates a
    /// closed one.
    pub fn toggle(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_visible(id) {
            self.hide(id, window, cx);
        } else {
            self.activate(id, window, cx);
        }
    }

    /// The activation action (`Alt+1` and friends): hides the tool window
    /// when it has focus, otherwise opens and focuses it
    /// (`ActivateToolWindowAction.actionPerformed`).
    pub fn activate_or_hide(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_active(id, window, cx) {
            self.hide(id, window, cx);
        } else {
            self.activate(id, window, cx);
        }
    }

    /// The tool window most recently activated, for `JumpToLastWindow`.
    pub fn last_active(&self) -> Option<&SharedString> {
        self.last_active.as_ref()
    }

    /// Window | Layouts | Save Changes in Current Layout
    /// (`StoreDefaultLayout`): remembers the open tool windows and the
    /// weights as the current layout.
    pub fn store_current_layout(&mut self) {
        self.stored_layout = Some(StoredLayout {
            visible: self.visible_ids(),
            weights: self.weights.clone(),
        });
    }

    /// Window | Layouts | Restore Current Layout (`RestoreDefaultLayout`):
    /// opens and closes the tool windows and sets the weights as the
    /// current layout has them; the default layout until one was saved.
    pub fn restore_current_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.stored_layout.clone() {
            Some(layout) => self.apply_layout(&layout.visible, layout.weights, window, cx),
            None => self.restore_default_layout(window, cx),
        }
    }

    /// Window | Layouts | Default (`RestoreFactoryDefaultLayout`): the
    /// tool windows open by default, at the default weights.
    pub fn restore_default_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible: Vec<SharedString> = self
            .entries
            .iter()
            .filter(|entry| entry.descriptor.default_visible)
            .map(|entry| entry.descriptor.id.clone())
            .collect();
        self.apply_layout(&visible, HashMap::new(), window, cx);
    }

    fn apply_layout(
        &mut self,
        visible: &[SharedString],
        weights: HashMap<ToolWindowAnchor, f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in self.visible_ids() {
            if !visible.contains(&id) {
                self.set_visible(&id, false, window, cx);
            }
        }
        for id in visible {
            self.set_visible(id, true, window, cx);
        }
        self.weights = weights;
        cx.emit(ToolWindowEvent::LayoutChanged);
        cx.notify();
    }

    /// Closes every tool window (`HideAllWindows`).
    pub fn hide_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.visible_ids();
        for id in ids {
            self.set_visible(&id, false, window, cx);
        }
    }
}

/// Tool window content that only shows a centered hint, for tool windows
/// whose feature has not been built yet.
pub struct PlaceholderToolWindow {
    text: SharedString,
}

impl PlaceholderToolWindow {
    /// A placeholder showing `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }

    /// A content factory for [`ToolWindowDescriptor::new`].
    pub fn factory(
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |_, cx| cx.new(|_| PlaceholderToolWindow::new(text.clone())).into()
    }
}

impl Render for PlaceholderToolWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ij_ui::EmptyState::new("placeholder-tool-window").line(self.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_orders_the_stripes() {
        let left = |id| default_stripe_position(ToolWindowAnchor::Left, id);
        assert!(left("Project") < left("Commit"));
        assert!(left("Commit") < left("Structure"));
        assert!(left("Structure") < left("A Plugin"));
        let bottom = |id| default_stripe_position(ToolWindowAnchor::Bottom, id);
        assert!(bottom("Version Control") < bottom("Problems View"));
        assert!(bottom("Terminal") < bottom("Services"));
        assert_eq!(default_weight(ToolWindowAnchor::Left), 0.25);
        assert_eq!(default_weight(ToolWindowAnchor::Bottom), 0.33);
    }

    #[test]
    fn activation_ids_follow_intellij() {
        assert_eq!(activate_action_id("Project"), "ActivateProjectToolWindow");
        assert_eq!(
            activate_action_id("Version Control"),
            "ActivateVersionControlToolWindow"
        );
        assert_eq!(
            activate_action_id("Problems View"),
            "ActivateProblemsViewToolWindow"
        );
    }
}
