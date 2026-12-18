//! [`LazyTree`]: a virtualized tree whose children load on expansion.

use std::collections::HashSet;
use std::fmt::Debug;
use std::hash::Hash;
use std::ops::Range;

use gpui_kit::base::actions::{
    Cancel, Confirm, SelectDown, SelectFirst, SelectLast, SelectLeft, SelectRight, SelectUp,
};
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarAxis};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, Entity, EventEmitter, FocusHandle, KeyBinding, KeyDownEvent,
    ListHorizontalSizingBehavior, MouseButton, MouseDownEvent, Pixels, Point, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, div, uniform_list,
};
use gpui_kit::{IntoElement, Role, TestSupportExt as _};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::row::{RowTextStyle, TreeRow};
use crate::style::{padding, ui_font_size};

/// The key context of a focused [`LazyTree`].
const CONTEXT: &str = "IjTree";

gpui_kit::actions!(ij_tree, [ExtendSelectionUp, ExtendSelectionDown]);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(CONTEXT)),
        KeyBinding::new("shift-up", ExtendSelectionUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", ExtendSelectionDown, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
    ]);
}

/// How a tree node is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    label: SharedString,
    icon: Option<IconKey>,
    secondary: Option<SharedString>,
    prefix: Option<SharedString>,
    emphasis: Vec<Range<usize>>,
    bold: bool,
    style: RowTextStyle,
    background: Option<gpui_kit::Hsla>,
}

impl TreeNode {
    /// A node labelled `label`. Speed search matches the label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            secondary: None,
            prefix: None,
            emphasis: Vec::new(),
            bold: false,
            style: RowTextStyle::Normal,
            background: None,
        }
    }

    /// A background under the row, such as the scope's file color
    /// (`ProjectViewTree.getFileColorFor`).
    pub fn background(mut self, color: impl Into<gpui_kit::Hsla>) -> Self {
        self.background = Some(color.into());
        self
    }

    /// The row background, if any.
    pub fn background_color(&self) -> Option<gpui_kit::Hsla> {
        self.background
    }

    /// Dimmer text before the label, such as a usage's line number.
    pub fn prefix(mut self, text: impl Into<SharedString>) -> Self {
        self.prefix = Some(text.into());
        self
    }

    /// Byte ranges of the label drawn bold, such as a usage in its line
    /// (`UsageTreeColors`).
    pub fn emphasis(mut self, ranges: impl IntoIterator<Item = Range<usize>>) -> Self {
        self.emphasis = ranges.into_iter().collect();
        self
    }

    /// The node icon.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Dimmer text after the label, such as a path.
    pub fn secondary(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary = Some(text.into());
        self
    }

    /// Draws the label bold, as IntelliJ shows a project root.
    pub fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    /// Paints the label in a semantic style, such as a file status.
    pub fn text_style(mut self, style: RowTextStyle) -> Self {
        self.style = style;
        self
    }

    /// The label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The secondary text, if any.
    pub fn secondary_text(&self) -> Option<&SharedString> {
        self.secondary.as_ref()
    }

    /// The icon, if any.
    pub fn icon_key(&self) -> Option<IconKey> {
        self.icon
    }

    /// Whether the label is bold.
    pub fn is_bold(&self) -> bool {
        self.bold
    }

    /// The label's text style.
    pub fn style(&self) -> RowTextStyle {
        self.style
    }
}

/// Supplies a [`LazyTree`]'s nodes.
///
/// Children are asked for only when their parent is expanded. A delegate
/// that loads them asynchronously returns what it has and calls
/// [`TreeState::refresh`] when more arrives.
pub trait TreeDelegate: 'static {
    /// A stable node identity. It keys expansion and selection and becomes
    /// the row's `ElementId`.
    type NodeId: Clone + Eq + Hash + Debug + Into<ElementId> + 'static;

    /// The top-level nodes.
    fn roots(&self, cx: &App) -> Vec<Self::NodeId>;

    /// The children of an expanded node.
    fn children(&self, node: &Self::NodeId, cx: &App) -> Vec<Self::NodeId>;

    /// Whether `node` can have children; such nodes get a chevron.
    fn is_expandable(&self, node: &Self::NodeId, cx: &App) -> bool;

    /// How `node` is shown.
    fn node(&self, node: &Self::NodeId, cx: &App) -> TreeNode;
}

/// What a [`TreeState`] reports to its owner.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TreeEvent<Id> {
    /// The selection changed.
    SelectionChanged,
    /// A leaf was activated with Enter or a double click.
    Activated(Id),
    /// A node was expanded.
    Expanded(Id),
    /// A node was collapsed.
    Collapsed(Id),
    /// The context menu was requested on `node` at `position` (window
    /// coordinates). The node is selected first.
    ContextMenu {
        /// The node under the pointer.
        node: Id,
        /// Where the menu should open.
        position: Point<Pixels>,
    },
}

#[derive(Clone, Debug)]
struct VisibleRow<Id> {
    id: Id,
    depth: usize,
    expandable: bool,
    node: TreeNode,
}

/// The retained state of a [`LazyTree`]: the delegate, expansion,
/// selection, the speed search query, focus, and scrolling.
pub struct TreeState<D: TreeDelegate> {
    delegate: D,
    rows: Vec<VisibleRow<D::NodeId>>,
    expanded: HashSet<D::NodeId>,
    selection: Vec<D::NodeId>,
    anchor: Option<D::NodeId>,
    lead: Option<D::NodeId>,
    query: String,
    focus_handle: FocusHandle,
    scroll_handle: UniformListScrollHandle,
}

impl<D: TreeDelegate> EventEmitter<TreeEvent<D::NodeId>> for TreeState<D> {}

impl<D: TreeDelegate> TreeState<D> {
    /// A tree over `delegate`, every node collapsed.
    pub fn new(delegate: D, cx: &mut Context<Self>) -> Self {
        let mut state = Self {
            delegate,
            rows: Vec::new(),
            expanded: HashSet::new(),
            selection: Vec::new(),
            anchor: None,
            lead: None,
            query: String::new(),
            focus_handle: cx.focus_handle().tab_stop(true),
            scroll_handle: UniformListScrollHandle::new(),
        };
        state.rebuild(cx);
        state
    }

    /// The delegate.
    pub fn delegate(&self) -> &D {
        &self.delegate
    }

    /// The delegate, mutably. Call [`Self::refresh`] after changing what it
    /// returns.
    pub fn delegate_mut(&mut self) -> &mut D {
        &mut self.delegate
    }

    /// The focus handle of the tree.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Asks the delegate again for the visible nodes.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rebuild(cx);
        cx.notify();
    }

    /// The visible nodes, top to bottom.
    pub fn visible_nodes(&self) -> impl Iterator<Item = &D::NodeId> {
        self.rows.iter().map(|row| &row.id)
    }

    /// The selected nodes, in selection order.
    pub fn selection(&self) -> &[D::NodeId] {
        &self.selection
    }

    /// The node keyboard navigation moves from.
    pub fn lead(&self) -> Option<&D::NodeId> {
        self.lead.as_ref()
    }

    /// Whether `node` is expanded.
    pub fn is_expanded(&self, node: &D::NodeId) -> bool {
        self.expanded.contains(node)
    }

    /// The speed search query; empty when speed search is off.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Expands `node`, loading its children.
    pub fn expand(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        if self.expanded.insert(node.clone()) {
            self.rebuild(cx);
            cx.emit(TreeEvent::Expanded(node.clone()));
            cx.notify();
        }
    }

    /// Collapses `node`. A selection inside it moves to `node`.
    pub fn collapse(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        if self.expanded.remove(node) {
            self.rebuild(cx);
            let visible: HashSet<&D::NodeId> = self.rows.iter().map(|row| &row.id).collect();
            let lost = self.selection.iter().any(|id| !visible.contains(id));
            if lost {
                self.selection.retain(|id| visible.contains(id));
                if !self.selection.contains(node) {
                    self.selection.push(node.clone());
                }
                self.lead = Some(node.clone());
                self.anchor = Some(node.clone());
                cx.emit(TreeEvent::SelectionChanged);
            }
            cx.emit(TreeEvent::Collapsed(node.clone()));
            cx.notify();
        }
    }

    /// Expands a collapsed node and collapses an expanded one.
    pub fn toggle(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        if self.is_expanded(node) {
            self.collapse(node, cx);
        } else {
            self.expand(node, cx);
        }
    }

    /// Selects `node` alone.
    pub fn select(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        self.selection = vec![node.clone()];
        self.anchor = Some(node.clone());
        self.set_lead(node.clone(), cx);
        cx.emit(TreeEvent::SelectionChanged);
        cx.notify();
    }

    /// Adds `node` to the selection or removes it, as a Ctrl/Cmd click does.
    pub fn toggle_selected(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        if let Some(ix) = self.selection.iter().position(|id| id == node) {
            self.selection.remove(ix);
        } else {
            self.selection.push(node.clone());
        }
        self.anchor = Some(node.clone());
        self.set_lead(node.clone(), cx);
        cx.emit(TreeEvent::SelectionChanged);
        cx.notify();
    }

    /// Selects the visible nodes from the anchor to `node`, as a Shift click
    /// does.
    pub fn select_range_to(&mut self, node: &D::NodeId, cx: &mut Context<Self>) {
        let anchor = self.anchor.clone().unwrap_or_else(|| node.clone());
        let (Some(from), Some(to)) = (self.row_index(&anchor), self.row_index(node)) else {
            self.select(node, cx);
            return;
        };
        let range = from.min(to)..=from.max(to);
        self.selection = self.rows[range].iter().map(|row| row.id.clone()).collect();
        self.anchor = Some(anchor);
        self.set_lead(node.clone(), cx);
        cx.emit(TreeEvent::SelectionChanged);
        cx.notify();
    }

    /// Sets the speed search query and selects the first matching node at
    /// or after the lead.
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.query = query.into();
        if !self.query.is_empty() {
            let start = self
                .lead
                .as_ref()
                .and_then(|lead| self.row_index(lead))
                .unwrap_or(0);
            let count = self.rows.len();
            let found = (0..count)
                .map(|offset| (start + offset) % count)
                .find(|&ix| match_range(&self.rows[ix].node.label, &self.query).is_some());
            if let Some(ix) = found {
                let id = self.rows[ix].id.clone();
                self.select(&id, cx);
            }
        }
        cx.notify();
    }

    /// How `node` is shown, if it is visible.
    pub fn node(&self, node: &D::NodeId) -> Option<&TreeNode> {
        self.row_index(node).map(|ix| &self.rows[ix].node)
    }

    /// The byte ranges of `node`'s label that match the speed search query.
    pub fn matches(&self, node: &D::NodeId) -> Vec<Range<usize>> {
        self.row_index(node)
            .and_then(|ix| match_range(&self.rows[ix].node.label, &self.query))
            .into_iter()
            .collect()
    }

    fn row_index(&self, node: &D::NodeId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id == node)
    }

    fn set_lead(&mut self, node: D::NodeId, _: &mut Context<Self>) {
        if let Some(ix) = self.row_index(&node) {
            self.scroll_handle
                .scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        self.lead = Some(node);
    }

    fn rebuild(&mut self, cx: &App) {
        fn visit<D: TreeDelegate>(
            delegate: &D,
            expanded: &HashSet<D::NodeId>,
            nodes: Vec<D::NodeId>,
            depth: usize,
            rows: &mut Vec<VisibleRow<D::NodeId>>,
            cx: &App,
        ) {
            for id in nodes {
                let expandable = delegate.is_expandable(&id, cx);
                let node = delegate.node(&id, cx);
                let open = expandable && expanded.contains(&id);
                rows.push(VisibleRow {
                    id: id.clone(),
                    depth,
                    expandable,
                    node,
                });
                if open {
                    let children = delegate.children(&id, cx);
                    visit(delegate, expanded, children, depth + 1, rows, cx);
                }
            }
        }
        let mut rows = Vec::new();
        visit(
            &self.delegate,
            &self.expanded,
            self.delegate.roots(cx),
            0,
            &mut rows,
            cx,
        );
        self.rows = rows;
    }

    fn lead_index(&self) -> Option<usize> {
        self.lead.as_ref().and_then(|lead| self.row_index(lead))
    }

    fn move_lead(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        let target = match self.lead_index() {
            Some(ix) => (ix as isize + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        } as usize;
        let id = self.rows[target].id.clone();
        if extend {
            self.select_range_to(&id, cx);
        } else {
            self.select(&id, cx);
        }
    }

    fn on_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lead(-1, false, cx);
    }

    fn on_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lead(1, false, cx);
    }

    fn on_extend_up(&mut self, _: &ExtendSelectionUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lead(-1, true, cx);
    }

    fn on_extend_down(&mut self, _: &ExtendSelectionDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lead(1, true, cx);
    }

    fn on_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.first() {
            let id = row.id.clone();
            self.select(&id, cx);
        }
    }

    fn on_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.last() {
            let id = row.id.clone();
            self.select(&id, cx);
        }
    }

    /// Left: collapse an expanded node, else move to the parent.
    fn on_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.lead_index() else {
            return;
        };
        let row = &self.rows[ix];
        if row.expandable && self.expanded.contains(&row.id) {
            let id = row.id.clone();
            self.collapse(&id, cx);
        } else if let Some(parent) = self.rows[..ix]
            .iter()
            .rev()
            .find(|candidate| candidate.depth < row.depth)
        {
            let id = parent.id.clone();
            self.select(&id, cx);
        }
    }

    /// Right: expand a collapsed node, else move to the first child.
    fn on_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.lead_index() else {
            return;
        };
        let row = &self.rows[ix];
        if !row.expandable {
            return;
        }
        if !self.expanded.contains(&row.id) {
            let id = row.id.clone();
            self.expand(&id, cx);
        } else if let Some(child) = self.rows.get(ix + 1).filter(|next| next.depth > row.depth) {
            let id = child.id.clone();
            self.select(&id, cx);
        }
    }

    /// Enter: toggle a node with children, activate a leaf.
    fn on_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.lead_index() else {
            return;
        };
        let row = &self.rows[ix];
        let id = row.id.clone();
        if row.expandable {
            self.toggle(&id, cx);
        } else {
            cx.emit(TreeEvent::Activated(id));
        }
    }

    fn on_cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            cx.propagate();
        } else {
            self.set_query("", cx);
        }
    }

    /// Typing starts or extends the speed search; Backspace shortens it.
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        if keystroke.key == "backspace" {
            if !self.query.is_empty() {
                let mut query = self.query.clone();
                query.pop();
                self.set_query(query, cx);
                cx.stop_propagation();
            }
            return;
        }
        let Some(typed) = keystroke.key_char.as_deref() else {
            return;
        };
        if typed.is_empty() || typed.chars().any(char::is_control) {
            return;
        }
        if self.query.is_empty() && typed.trim().is_empty() {
            return;
        }
        let query = format!("{}{typed}", self.query);
        self.set_query(query, cx);
        cx.stop_propagation();
    }

    fn on_row_click(
        &mut self,
        id: &D::NodeId,
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let modifiers = event.modifiers();
        if modifiers.shift {
            self.select_range_to(id, cx);
        } else if modifiers.secondary(cx) {
            self.toggle_selected(id, cx);
        } else {
            self.select(id, cx);
            if event.click_count() == 2 {
                let expandable = self
                    .row_index(id)
                    .is_some_and(|ix| self.rows[ix].expandable);
                if expandable {
                    self.toggle(id, cx);
                } else {
                    cx.emit(TreeEvent::Activated(id.clone()));
                }
            }
        }
    }

    fn on_row_right_click(
        &mut self,
        id: &D::NodeId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if !self.selection.contains(id) {
            self.select(id, cx);
        }
        cx.emit(TreeEvent::ContextMenu {
            node: id.clone(),
            position: event.position,
        });
    }
}

/// Case-insensitive substring match: the byte range of the first
/// occurrence of `query` in `label`.
fn match_range(label: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<(usize, char)> = label.char_indices().collect();
    (0..chars.len()).find_map(|start| {
        let mut pos = start;
        for expected in &query {
            let (_, actual) = *chars.get(pos)?;
            if actual.to_lowercase().next() != Some(*expected) {
                return None;
            }
            pos += 1;
        }
        let begin = chars[start].0;
        let end = chars.get(pos).map_or(label.len(), |(ix, _)| *ix);
        Some(begin..end)
    })
}

/// A virtualized tree over a [`TreeState`].
///
/// - Rows are [`TreeRow`]s keyed by the delegate's node ids, rendered only
///   while visible (`uniform_list`: every row has the same height).
/// - Click selects, Ctrl/Cmd click toggles, Shift click extends; double
///   click or Enter toggles a node or activates a leaf.
/// - Up, Down, Home, End move; Shift+Up/Down extend; Left collapses or goes
///   to the parent; Right expands or goes to the first child.
/// - Typing starts speed search: matching text is highlighted and the first
///   match selected; Backspace edits and Escape ends it.
/// - A right click selects the node and emits [`TreeEvent::ContextMenu`].
///
/// The tree paints no background, so it takes its container's: the tool
/// window background in a tool window, `Tree.background` elsewhere.
#[derive(IntoElement)]
pub struct LazyTree<D: TreeDelegate> {
    state: Entity<TreeState<D>>,
}

impl<D: TreeDelegate> LazyTree<D> {
    /// A tree showing `state`.
    pub fn new(state: &Entity<TreeState<D>>) -> Self {
        Self {
            state: state.clone(),
        }
    }
}

impl<D: TreeDelegate> RenderOnce for LazyTree<D> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().tree();
        let state = self.state.read(cx);
        let focus_handle = state.focus_handle.clone();
        let focused = focus_handle.contains_focused(window, cx);
        let row_count = state.rows.len();
        // The list is as wide as its widest row, which it measures: the row
        // with the most indented text, as near as characters tell.
        let widest_row = state
            .rows
            .iter()
            .enumerate()
            .max_by_key(|(_, row)| {
                let secondary = row.node.secondary.as_ref().map_or(0, |text| text.len() + 1);
                row.depth * 4 + row.node.label.len() + secondary
            })
            .map(|(ix, _)| ix);
        let scroll_handle = state.scroll_handle.clone();
        let query = state.query.clone();
        let insets = tokens.content_insets();
        let entity = self.state.clone();
        let list_entity = self.state.clone();
        let id = ElementId::from(SharedString::from(format!(
            "lazy-tree-{}",
            entity.entity_id()
        )));

        let list = uniform_list("rows", row_count, move |range, _window, cx| {
            let state = list_entity.read(cx);
            range
                .filter_map(|ix| state.rows.get(ix))
                .map(|row| {
                    let node_id = row.id.clone();
                    let selected = state.selection.contains(&row.id);
                    let expanded = state.expanded.contains(&row.id);
                    let matches = match_range(&row.node.label, &state.query);
                    let click_entity = list_entity.clone();
                    let click_id = node_id.clone();
                    let menu_entity = list_entity.clone();
                    let menu_id = node_id.clone();
                    let toggle_entity = list_entity.clone();
                    let toggle_id = node_id.clone();
                    let mut tree_row = TreeRow::new("row", row.node.label.clone())
                        .depth(row.depth)
                        .expandable(row.expandable)
                        .expanded(expanded)
                        .selected(selected)
                        .focused(focused)
                        .bold(row.node.bold)
                        .text_style(row.node.style)
                        .matches(matches)
                        .on_toggle(move |_, _, cx| {
                            toggle_entity.update(cx, |state, cx| state.toggle(&toggle_id, cx));
                        });
                    if let Some(icon) = row.node.icon {
                        tree_row = tree_row.icon(icon);
                    }
                    if let Some(secondary) = row.node.secondary.clone() {
                        tree_row = tree_row.secondary(secondary);
                    }
                    if let Some(prefix) = row.node.prefix.clone() {
                        tree_row = tree_row.prefix(prefix);
                    }
                    if !row.node.emphasis.is_empty() {
                        tree_row = tree_row.emphasis(row.node.emphasis.clone());
                    }
                    div()
                        .id(node_id.into())
                        .test_support()
                        .role(Role::TreeItem)
                        .aria_label(row.node.label.clone())
                        .aria_selected(selected)
                        .when_some(row.node.background, |this, color| this.bg(color))
                        .when(row.expandable, |this| this.aria_expanded(expanded))
                        .on_click(move |event, window, cx| {
                            click_entity.update(cx, |state, cx| {
                                state.on_row_click(&click_id, event, window, cx)
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            menu_entity.update(cx, |state, cx| {
                                state.on_row_right_click(&menu_id, event, window, cx)
                            });
                        })
                        .child(tree_row)
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&scroll_handle)
        // Swing's `JTree` in a `JBScrollPane`: rows wider than the view
        // scroll sideways, under IntelliJ's always-shown scroll bars.
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(widest_row)
        .size_full()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx));

        let popup = cx.ij_tokens().popup();
        let search = (!query.is_empty()).then(|| {
            padding(div(), cx.ij_tokens().popup().selection_inner_insets(), cx)
                .absolute()
                .top_0()
                .left(ij_px(insets.left, cx))
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(cx.ij_tokens().component().text_field_icon_gap(), cx))
                .h(ij_px(tokens.row_height(), cx))
                .bg(popup.background())
                .border_1()
                .border_color(popup.border_color())
                .rounded(ij_px(popup.corner_radius(), cx))
                .text_size(ui_font_size(0, cx))
                .text_color(popup.header_foreground())
                .child(IjIcon::new(icons::general::SEARCH))
                .child(SharedString::from(query))
        });

        div()
            .id(id)
            .test_support()
            .role(Role::Tree)
            .key_context(CONTEXT)
            .track_focus(&focus_handle)
            .relative()
            .size_full()
            .on_action(window.listener_for(&entity, TreeState::on_up))
            .on_action(window.listener_for(&entity, TreeState::on_down))
            .on_action(window.listener_for(&entity, TreeState::on_extend_up))
            .on_action(window.listener_for(&entity, TreeState::on_extend_down))
            .on_action(window.listener_for(&entity, TreeState::on_first))
            .on_action(window.listener_for(&entity, TreeState::on_last))
            .on_action(window.listener_for(&entity, TreeState::on_left))
            .on_action(window.listener_for(&entity, TreeState::on_right))
            .on_action(window.listener_for(&entity, TreeState::on_confirm))
            .on_action(window.listener_for(&entity, TreeState::on_cancel))
            .on_key_down(window.listener_for(&entity, TreeState::on_key_down))
            .child(list)
            .scrollbar(&scroll_handle, ScrollbarAxis::Both)
            .children(search)
    }
}

#[cfg(test)]
mod tests {
    use super::match_range;

    #[test]
    fn speed_search_matches_case_insensitively() {
        assert_eq!(match_range("MainView.rs", "view"), Some(4..8));
        assert_eq!(match_range("Straße", "SSE"), None);
        assert_eq!(match_range("Ärger", "är"), Some(0..3));
        assert_eq!(match_range("lib.rs", ""), None);
        assert_eq!(match_range("lib.rs", "x"), None);
    }
}
