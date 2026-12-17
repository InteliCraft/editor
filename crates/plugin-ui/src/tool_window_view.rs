//! [`PluginToolWindowView`]: a plugin's [`UiNode`] tree drawn with IntelliJ
//! components.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle,
    IntoElement, KeyDownEvent, Render, Role, SharedString, Subscription, TestSupportExt as _,
    Window, div, uniform_list,
};
use ij_assets::{EDITOR_FONT_FAMILY, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{LazyTree, ListRow, Separator, TreeDelegate, TreeEvent, TreeNode, TreeState};
use plugin_host::{ToolWindow, UiEvent, UiKind, UiListItem, UiNode, UiTreeItem};

use crate::icons::resolve_icon;

/// The `ElementId` of the element drawing node `node_id` in the tool window
/// whose [`ToolWindow::key`] is `key`: `"<key>:<node id>"`, so nodes of
/// different plugins and tool windows never collide.
pub fn node_element_id(key: &str, node_id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("{key}:{node_id}")))
}

/// What a [`PluginToolWindowView`] reports: user input on a node, to be
/// passed to [`PluginManager::dispatch_ui_event`](plugin_host::PluginManager::dispatch_ui_event).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginToolWindowEvent {
    /// The user did `event` to the node `node_id`.
    Ui {
        /// The node's id in the plugin's tree.
        node_id: SharedString,
        /// What happened.
        event: UiEvent,
    },
}

/// The live state of one input node.
struct InputSlot {
    state: Entity<InputState>,
    placeholder: Option<SharedString>,
    /// The value in the plugin's latest tree.
    plugin_value: SharedString,
    /// Values reported to the plugin that it has not echoed back yet. A tree
    /// carrying one of them is stale, not a reset.
    unacknowledged: Vec<SharedString>,
    _subscription: Subscription,
}

/// The most values of an input kept while waiting for the plugin's echo.
const MAX_UNACKNOWLEDGED: usize = 64;

/// The live state of one list node.
struct ListSlot {
    focus: FocusHandle,
    /// The selected row as the user left it, until the plugin selects
    /// another one.
    selected: Option<SharedString>,
}

/// The live state of one tree node.
struct TreeSlot {
    state: Entity<TreeState<UiTreeDelegate>>,
    /// What the plugin was last told or last said: expanded rows.
    known_expanded: HashSet<SharedString>,
    /// What the plugin was last told or last said: the selected row.
    known_selected: Option<SharedString>,
    _subscription: Subscription,
}

/// The content of a plugin tool window.
///
/// Holds the plugin's latest [`UiNode`] tree and draws it: columns and rows
/// as flex containers with JBUI gaps and padding, text, labels, gpui-kit
/// buttons, [`ListRow`] lists, [`LazyTree`] trees, gpui-kit inputs,
/// [`Separator`]s and IntelliJ icons. Every element's id comes from the
/// node id through [`node_element_id`].
///
/// Input, list and tree nodes keep their state (focus, typed text,
/// expansion, scroll) across [`set_content`](Self::set_content) as long as
/// the node id stays. User input is emitted as [`PluginToolWindowEvent`].
pub struct PluginToolWindowView {
    plugin_id: SharedString,
    tool_window_id: SharedString,
    key: SharedString,
    content: Option<Arc<UiNode>>,
    inputs: HashMap<SharedString, InputSlot>,
    lists: HashMap<SharedString, ListSlot>,
    trees: HashMap<SharedString, TreeSlot>,
}

impl EventEmitter<PluginToolWindowEvent> for PluginToolWindowView {}

impl PluginToolWindowView {
    /// A view of `tool_window`'s current content.
    pub fn new(tool_window: &ToolWindow, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            plugin_id: tool_window.plugin_id().clone(),
            tool_window_id: tool_window.id().clone(),
            key: tool_window.key(),
            content: None,
            inputs: HashMap::new(),
            lists: HashMap::new(),
            trees: HashMap::new(),
        };
        this.set_content(tool_window.content().cloned(), window, cx);
        this
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// The tool window's id within its plugin.
    pub fn tool_window_id(&self) -> &SharedString {
        &self.tool_window_id
    }

    /// The tool window's [`ToolWindow::key`].
    pub fn key(&self) -> &SharedString {
        &self.key
    }

    /// The tree drawn now.
    pub fn content(&self) -> Option<&Arc<UiNode>> {
        self.content.as_ref()
    }

    /// The text field state of the input node `node_id`.
    pub fn input_state(&self, node_id: &str) -> Option<&Entity<InputState>> {
        self.inputs.get(node_id).map(|slot| &slot.state)
    }

    /// Replaces the tree. Nodes whose id stays keep their state (focus,
    /// text, scroll). An input takes the plugin's value only when the plugin
    /// changed it to something the field did not report itself; a list or
    /// tree takes the plugin's selection and expansion only where the plugin
    /// changed them.
    pub fn set_content(
        &mut self,
        content: Option<Arc<UiNode>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(old), Some(new)) = (&self.content, &content)
            && Arc::ptr_eq(old, new)
        {
            return;
        }
        let previous = self.content.take();
        let mut seen = HashSet::new();
        if let Some(root) = &content {
            self.sync_node(root, previous.as_deref(), &mut seen, window, cx);
        }
        self.inputs.retain(|id, _| seen.contains(id));
        self.lists.retain(|id, _| seen.contains(id));
        self.trees.retain(|id, _| seen.contains(id));
        self.content = content;
        cx.notify();
    }

    fn sync_node(
        &mut self,
        node: &UiNode,
        previous: Option<&UiNode>,
        seen: &mut HashSet<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = previous.and_then(|root| root.find(node.id()));
        match node.kind() {
            UiKind::Input {
                value,
                placeholder,
                enabled,
            } => {
                seen.insert(node.id().clone());
                self.sync_input(node.id(), value, placeholder.as_ref(), *enabled, window, cx);
            }
            UiKind::List { selected, .. } => {
                seen.insert(node.id().clone());
                let old_selected = match old.map(UiNode::kind) {
                    Some(UiKind::List { selected, .. }) => Some(selected.clone()),
                    _ => None,
                };
                let slot = self
                    .lists
                    .entry(node.id().clone())
                    .or_insert_with(|| ListSlot {
                        focus: cx.focus_handle().tab_stop(true),
                        selected: selected.clone(),
                    });
                if old_selected.as_ref() != Some(selected) {
                    slot.selected = selected.clone();
                }
            }
            UiKind::Tree { items, selected } => {
                seen.insert(node.id().clone());
                let old = match old.map(UiNode::kind) {
                    Some(UiKind::Tree { items, selected }) => Some((items, selected)),
                    _ => None,
                };
                self.sync_tree(node.id(), items, selected.as_ref(), old, cx);
            }
            _ => {}
        }
        for child in node.children() {
            self.sync_node(child, previous, seen, window, cx);
        }
    }

    fn sync_input(
        &mut self,
        node_id: &SharedString,
        value: &SharedString,
        placeholder: Option<&SharedString>,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.inputs.contains_key(node_id) {
            let state = cx.new(|cx| {
                let state = InputState::new(window, cx);
                match placeholder {
                    Some(placeholder) => state.placeholder(placeholder.clone()),
                    None => state,
                }
            });
            state.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
            let id = node_id.clone();
            let subscription = cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                let value = state.read(cx).value();
                let event = match event {
                    InputEvent::Change => {
                        if let Some(slot) = this.inputs.get_mut(&id) {
                            if slot.unacknowledged.len() >= MAX_UNACKNOWLEDGED {
                                slot.unacknowledged.remove(0);
                            }
                            slot.unacknowledged.push(value.clone());
                        }
                        UiEvent::InputChanged(value.to_string())
                    }
                    InputEvent::PressEnter { .. } => UiEvent::InputSubmitted(value.to_string()),
                    _ => return,
                };
                cx.emit(PluginToolWindowEvent::Ui {
                    node_id: id.clone(),
                    event,
                });
            });
            self.inputs.insert(
                node_id.clone(),
                InputSlot {
                    state,
                    placeholder: placeholder.cloned(),
                    plugin_value: value.clone(),
                    unacknowledged: Vec::new(),
                    _subscription: subscription,
                },
            );
        } else if let Some(slot) = self.inputs.get_mut(node_id) {
            let echoed = slot
                .unacknowledged
                .iter()
                .position(|reported| reported == value);
            match echoed {
                // The plugin caught up to a value the field reported.
                Some(ix) => {
                    slot.unacknowledged.drain(..=ix);
                }
                // The plugin resent the value it had: the user's text stands.
                None if slot.plugin_value == *value => {}
                // The plugin set a value of its own.
                None => {
                    slot.unacknowledged.clear();
                    if slot.state.read(cx).value() != *value {
                        slot.state
                            .update(cx, |state, cx| state.set_value(value.clone(), window, cx));
                    }
                }
            }
            slot.plugin_value = value.clone();
            if slot.placeholder.as_ref() != placeholder {
                slot.placeholder = placeholder.cloned();
                let text = placeholder.cloned().unwrap_or_default();
                slot.state
                    .update(cx, |state, cx| state.set_placeholder(text, window, cx));
            }
        }
        if let Some(slot) = self.inputs.get(node_id) {
            slot.state
                .update(cx, |state, cx| state.set_disabled(!enabled, cx));
        }
    }

    fn sync_tree(
        &mut self,
        node_id: &SharedString,
        items: &[UiTreeItem],
        selected: Option<&SharedString>,
        old: Option<(&Vec<UiTreeItem>, &Option<SharedString>)>,
        cx: &mut Context<Self>,
    ) {
        let delegate = UiTreeDelegate::new(items);
        let plugin_expanded: HashSet<SharedString> = items
            .iter()
            .filter(|item| item.is_expanded())
            .map(|item| item.id().clone())
            .collect();
        let Some(slot) = self.trees.get_mut(node_id) else {
            let state = cx.new(|cx| TreeState::new(delegate, cx));
            state.update(cx, |state, cx| {
                // Parents precede children, so expanding in order reveals
                // every expanded row.
                for item in items.iter().filter(|item| item.is_expanded()) {
                    state.expand(item.id(), cx);
                }
                if let Some(selected) = selected {
                    state.select(selected, cx);
                }
            });
            let id = node_id.clone();
            let subscription = cx.subscribe(&state, move |this, state, event, cx| {
                this.on_tree_event(&id, &state, event, cx);
            });
            self.trees.insert(
                node_id.clone(),
                TreeSlot {
                    state,
                    known_expanded: plugin_expanded,
                    known_selected: selected.cloned(),
                    _subscription: subscription,
                },
            );
            return;
        };
        let old_expanded: HashMap<&SharedString, bool> = old
            .map(|(items, _)| {
                items
                    .iter()
                    .map(|item| (item.id(), item.is_expanded()))
                    .collect()
            })
            .unwrap_or_default();
        let old_selected = old.map(|(_, selected)| selected.as_ref());
        slot.known_expanded = plugin_expanded;
        slot.known_selected = selected.cloned();
        slot.state.update(cx, |state, cx| {
            *state.delegate_mut() = delegate;
            state.refresh(cx);
            for item in items {
                if old_expanded.get(item.id()) == Some(&item.is_expanded()) {
                    continue;
                }
                if item.is_expanded() {
                    state.expand(item.id(), cx);
                } else {
                    state.collapse(item.id(), cx);
                }
            }
            if old_selected != Some(selected)
                && let Some(selected) = selected
            {
                state.select(selected, cx);
            }
        });
    }

    fn on_tree_event(
        &mut self,
        node_id: &SharedString,
        state: &Entity<TreeState<UiTreeDelegate>>,
        event: &TreeEvent<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.trees.get_mut(node_id) else {
            return;
        };
        let event = match event {
            TreeEvent::SelectionChanged => {
                let Some(selected) = state.read(cx).lead().cloned() else {
                    return;
                };
                if slot.known_selected.as_ref() == Some(&selected) {
                    return;
                }
                slot.known_selected = Some(selected.clone());
                UiEvent::Selected(selected.to_string())
            }
            TreeEvent::Activated(item) => UiEvent::Activated(item.to_string()),
            TreeEvent::Expanded(item) => {
                if !slot.known_expanded.insert(item.clone()) {
                    return;
                }
                UiEvent::Expanded(item.to_string())
            }
            TreeEvent::Collapsed(item) => {
                if !slot.known_expanded.remove(item) {
                    return;
                }
                UiEvent::Collapsed(item.to_string())
            }
            _ => return,
        };
        cx.emit(PluginToolWindowEvent::Ui {
            node_id: node_id.clone(),
            event,
        });
    }

    fn select_list_row(
        &mut self,
        node_id: &SharedString,
        item: &SharedString,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.lists.get_mut(node_id) else {
            return;
        };
        if slot.selected.as_ref() == Some(item) {
            return;
        }
        slot.selected = Some(item.clone());
        cx.emit(PluginToolWindowEvent::Ui {
            node_id: node_id.clone(),
            event: UiEvent::Selected(item.to_string()),
        });
        cx.notify();
    }

    fn on_list_row_click(
        &mut self,
        node_id: &SharedString,
        item: &SharedString,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.lists.get(node_id) {
            window.focus(&slot.focus, cx);
        }
        self.select_list_row(node_id, item, cx);
        if event.click_count() == 2 {
            cx.emit(PluginToolWindowEvent::Ui {
                node_id: node_id.clone(),
                event: UiEvent::Activated(item.to_string()),
            });
        }
    }

    /// Up and Down move the selection, Enter activates the selected row.
    fn on_list_key_down(
        &mut self,
        node_id: &SharedString,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(UiKind::List { items, .. }) = self
            .content
            .as_ref()
            .and_then(|root| root.find(node_id))
            .map(UiNode::kind)
        else {
            return;
        };
        if items.is_empty() {
            return;
        }
        let selected = self
            .lists
            .get(node_id)
            .and_then(|slot| slot.selected.as_ref());
        let current = selected.and_then(|id| items.iter().position(|item| item.id() == id));
        let modifiers = event.keystroke.modifiers;
        if modifiers.modified() {
            return;
        }
        let target = match event.keystroke.key.as_str() {
            "up" => current.map_or(items.len() - 1, |ix| ix.saturating_sub(1)),
            "down" => current.map_or(0, |ix| (ix + 1).min(items.len() - 1)),
            "home" => 0,
            "end" => items.len() - 1,
            "enter" => {
                if let Some(selected) = selected.cloned() {
                    cx.emit(PluginToolWindowEvent::Ui {
                        node_id: node_id.clone(),
                        event: UiEvent::Activated(selected.to_string()),
                    });
                    cx.stop_propagation();
                }
                return;
            }
            _ => return,
        };
        let item = items[target].id().clone();
        self.select_list_row(node_id, &item, cx);
        cx.stop_propagation();
    }

    fn render_node(
        &self,
        node: &UiNode,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = node_element_id(&self.key, node.id());
        let text = cx.ij_tokens().text();
        match node.kind() {
            UiKind::Column { gap, padding } | UiKind::Row { gap, padding } => {
                let column = matches!(node.kind(), UiKind::Column { .. });
                let children: Vec<AnyElement> = node
                    .children()
                    .iter()
                    .map(|child| {
                        let direction = if column {
                            Direction::Column
                        } else {
                            Direction::Row
                        };
                        self.render_node(child, direction, window, cx)
                    })
                    .collect();
                div()
                    .id(id)
                    .test_support()
                    .flex()
                    .when(column, |this| this.flex_col())
                    .when(!column, |this| this.flex_row().items_center())
                    .min_w_0()
                    .min_h_0()
                    .when(fills(node), |this| this.flex_1())
                    .when(column && direction == Direction::Column, |this| {
                        this.w_full()
                    })
                    .gap(ij_px(clamp_metric(*gap), cx))
                    .p(ij_px(clamp_metric(*padding), cx))
                    .children(children)
                    .into_any_element()
            }
            UiKind::Text {
                text: content,
                muted,
                monospace,
            } => div()
                .id(id)
                .test_support()
                .role(Role::Label)
                .aria_label(content.clone())
                .min_w_0()
                .text_color(if *muted {
                    text.info_foreground()
                } else {
                    text.foreground()
                })
                .when(*monospace, |this| this.font_family(EDITOR_FONT_FAMILY))
                .child(content.clone())
                .into_any_element(),
            UiKind::Label { text: content } => div()
                .id(id)
                .test_support()
                .role(Role::Label)
                .aria_label(content.clone())
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(text.foreground())
                .child(content.clone())
                .into_any_element(),
            UiKind::Button {
                label,
                icon,
                primary,
                enabled,
            } => {
                let node_id = node.id().clone();
                let minimum = cx.ij_tokens().button().minimum_size();
                Button::new(id)
                    .label(label.clone())
                    .when(*primary, |this| this.primary())
                    .when_some(icon.as_ref(), |this, icon| this.icon(resolve_icon(icon)))
                    .min_w(ij_px(minimum.width, cx))
                    .disabled(!enabled)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PluginToolWindowEvent::Ui {
                            node_id: node_id.clone(),
                            event: UiEvent::Clicked,
                        });
                    }))
                    .into_any_element()
            }
            UiKind::Input { enabled, .. } => match self.inputs.get(node.id()) {
                Some(slot) => Input::new(&slot.state)
                    .id(id)
                    .disabled(!enabled)
                    .when(direction == Direction::Column, |this| this.w_full())
                    .into_any_element(),
                None => div().into_any_element(),
            },
            UiKind::List { items, .. } => self.render_list(node, id, items, window, cx),
            UiKind::Tree { .. } => match self.trees.get(node.id()) {
                Some(slot) => div()
                    .id(id)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(LazyTree::new(&slot.state))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            UiKind::Separator => div()
                .id(id)
                .test_support()
                .role(Role::Splitter)
                .flex_none()
                .map(|this| match direction {
                    Direction::Column => this.w_full().child(Separator::horizontal()),
                    Direction::Row => this.h_full().child(Separator::vertical()),
                })
                .into_any_element(),
            UiKind::Icon { icon } => div()
                .id(id)
                .test_support()
                .role(Role::Image)
                .aria_label(icon.clone())
                .flex_none()
                .child(IjIcon::new(resolve_icon(icon)))
                .into_any_element(),
            _ => div().id(id).into_any_element(),
        }
    }

    fn render_list(
        &self,
        node: &UiNode,
        id: ElementId,
        items: &[UiListItem],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(slot) = self.lists.get(node.id()) else {
            return div().into_any_element();
        };
        let focused = slot.focus.contains_focused(window, cx);
        let selected = slot.selected.clone();
        let content = self.content.clone();
        let node_id = node.id().clone();
        let key = self.key.clone();
        let view = cx.entity().downgrade();
        let rows = uniform_list("rows", items.len(), move |range, _, _| {
            let Some(UiKind::List { items, .. }) = content
                .as_ref()
                .and_then(|root| root.find(&node_id))
                .map(UiNode::kind)
            else {
                return Vec::new();
            };
            range
                .filter_map(|ix| items.get(ix))
                .map(|item| {
                    let is_selected = selected.as_ref() == Some(item.id());
                    let row = ListRow::new("row", item.text().clone())
                        .selected(is_selected)
                        .focused(focused)
                        .when_some(item.icon(), |this, icon| this.icon(resolve_icon(icon)))
                        .when_some(item.secondary_text(), |this, text| {
                            this.secondary(text.clone())
                        });
                    let view = view.clone();
                    let list_id = node_id.clone();
                    let item_id = item.id().clone();
                    div()
                        .id(node_element_id(&key, &format!("{node_id}/{}", item.id())))
                        .test_support()
                        .role(Role::ListItem)
                        .aria_label(item.text().clone())
                        .aria_selected(is_selected)
                        .on_click(move |event, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.on_list_row_click(&list_id, &item_id, event, window, cx)
                            });
                        })
                        .child(row)
                })
                .collect::<Vec<_>>()
        })
        .size_full();
        let list_id = node.id().clone();
        div()
            .id(id)
            .test_support()
            .role(Role::List)
            .track_focus(&slot.focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                this.on_list_key_down(&list_id, event, cx)
            }))
            .child(rows)
            .into_any_element()
    }
}

/// The axis of the container a node sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Column,
    Row,
}

/// Plugins send `u32` metrics; anything past `i32` is nonsense.
fn clamp_metric(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// Whether the node takes the remaining space of its container: lists and
/// trees do, and so do containers holding one.
fn fills(node: &UiNode) -> bool {
    match node.kind() {
        UiKind::List { .. } | UiKind::Tree { .. } => true,
        kind if kind.is_container() => node.children().iter().any(fills),
        _ => false,
    }
}

impl Render for PluginToolWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.content.clone();
        let fill = root.as_deref().is_some_and(fills);
        div()
            .id(SharedString::from(format!(
                "plugin-tool-window-{}",
                self.key
            )))
            .size_full()
            .flex()
            .flex_col()
            .text_color(cx.ij_tokens().text().foreground())
            .map(|this| {
                if fill {
                    this.overflow_hidden()
                } else {
                    this.overflow_y_scroll()
                }
            })
            .when_some(root, |this, root| {
                this.child(self.render_node(&root, Direction::Column, window, cx))
            })
    }
}

/// A [`TreeDelegate`] over the rows of a [`UiKind::Tree`].
pub(crate) struct UiTreeDelegate {
    items: HashMap<SharedString, UiTreeItem>,
    roots: Vec<SharedString>,
    children: HashMap<SharedString, Vec<SharedString>>,
}

impl UiTreeDelegate {
    fn new(items: &[UiTreeItem]) -> Self {
        let mut roots = Vec::new();
        let mut children: HashMap<SharedString, Vec<SharedString>> = HashMap::new();
        for item in items {
            match item.parent() {
                Some(parent) => children
                    .entry(parent.clone())
                    .or_default()
                    .push(item.id().clone()),
                None => roots.push(item.id().clone()),
            }
        }
        Self {
            items: items
                .iter()
                .map(|item| (item.id().clone(), item.clone()))
                .collect(),
            roots,
            children,
        }
    }
}

impl TreeDelegate for UiTreeDelegate {
    type NodeId = SharedString;

    fn roots(&self, _: &App) -> Vec<SharedString> {
        self.roots.clone()
    }

    fn children(&self, node: &SharedString, _: &App) -> Vec<SharedString> {
        self.children.get(node).cloned().unwrap_or_default()
    }

    fn is_expandable(&self, node: &SharedString, _: &App) -> bool {
        self.children.get(node).is_some_and(|ids| !ids.is_empty())
    }

    fn node(&self, node: &SharedString, _: &App) -> TreeNode {
        match self.items.get(node) {
            Some(item) => {
                let tree_node = TreeNode::new(item.text().clone());
                match item.icon() {
                    Some(icon) => tree_node.icon(resolve_icon(icon)),
                    None => tree_node,
                }
            }
            None => TreeNode::new(node.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_ids_are_namespaced_by_tool_window() {
        assert_eq!(
            node_element_id("hello-toolwindow/hello", "count"),
            ElementId::from(SharedString::from("hello-toolwindow/hello:count"))
        );
        assert_ne!(
            node_element_id("a/x", "count"),
            node_element_id("b/x", "count")
        );
    }

    #[test]
    fn lists_trees_and_their_containers_fill() {
        let list = UiNode::new(
            "list",
            UiKind::List {
                items: Vec::new(),
                selected: None,
            },
        );
        let text = UiNode::new(
            "text",
            UiKind::Text {
                text: "hi".into(),
                muted: false,
                monospace: false,
            },
        );
        let column = |id: &str, children| {
            UiNode::new(id, UiKind::Column { gap: 0, padding: 0 }).with_children(children)
        };
        assert!(fills(&list));
        assert!(!fills(&text));
        assert!(fills(&column("a", vec![text.clone(), list])));
        assert!(!fills(&column("b", vec![text])));
    }

    #[test]
    fn tree_delegate_follows_parents() {
        let items = vec![
            UiTreeItem::new("a", None, "A"),
            UiTreeItem::new("a1", Some("a".into()), "A1"),
            UiTreeItem::new("b", None, "B"),
        ];
        let delegate = UiTreeDelegate::new(&items);
        assert_eq!(delegate.roots, vec![SharedString::from("a"), "b".into()]);
        assert_eq!(
            delegate.children.get("a").cloned(),
            Some(vec![SharedString::from("a1")])
        );
    }
}
