//! [`HierarchyView`]: the Hierarchy tool window, for Call Hierarchy
//! (Ctrl+Alt+H) and Type Hierarchy (Ctrl+H).
//!
//! IntelliJ's `HierarchyBrowserBaseEx`: a toolbar over a lazily built tree
//! rooted at the element under the caret. The call hierarchy toggles
//! between "Caller Methods Hierarchy" and "Callee Methods Hierarchy"
//! (`CallHierarchyBrowserBase`), the type hierarchy between "Supertypes
//! Hierarchy" and "Subtypes Hierarchy" (`TypeHierarchyBrowserBase`). The
//! scope selector shows "All", the only scope a language server answers
//! for. Children load when a node expands; Enter or a double click opens
//! the element.

use std::collections::HashMap;
use std::path::PathBuf;

use actions::RunAction;
use editor::FileEditor;
use gpui_kit::base::actions::Confirm;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClipboardItem, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, Task, WeakEntity, Window, div,
};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{
    ActionButton, HeaderTab, LazyTree, ToolWindowHeader, TreeDelegate, TreeEvent, TreeNode,
    TreeState,
};
use lang_api::lsp_types::{CallHierarchyItem, Position, SymbolKind, TypeHierarchyItem, Uri};
use lang_api::{Capability, SharedLanguageService};

use crate::empty_text;

/// The key context of the Hierarchy view.
const KEY_CONTEXT: &str = "HierarchyView";

/// "Caller Methods Hierarchy" (`CallHierarchyBrowserBase`'s caller toggle).
pub const CALLER_HIERARCHY: &str = "Hierarchy.Callers";
/// "Callee Methods Hierarchy".
pub const CALLEE_HIERARCHY: &str = "Hierarchy.Callees";
/// "Supertypes Hierarchy" (`TypeHierarchyBrowserBase.ViewSupertypesHierarchyAction`).
pub const SUPERTYPES_HIERARCHY: &str = "Hierarchy.Supertypes";
/// "Subtypes Hierarchy".
pub const SUBTYPES_HIERARCHY: &str = "Hierarchy.Subtypes";
/// Sort Alphabetically (`HierarchyBrowserBaseEx.AlphaSortAction`).
pub const SORT_ALPHABETICALLY: &str = "Hierarchy.SortAlphabetically";
/// Refresh (`HierarchyBrowserBaseEx.RefreshAction`).
pub const REFRESH: &str = "Hierarchy.Refresh";
/// Close (`HierarchyBrowserBase.CloseAction`): empties the view.
pub const CLOSE: &str = "Hierarchy.Close";
/// Export to Text File (`CommonActionsManager.createExportToTextFileAction`):
/// the tree as indented text, copied to the clipboard.
pub const EXPORT: &str = "ExportToTextFile";

/// What the tree shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HierarchyKind {
    /// Who calls the root, recursively.
    Callers,
    /// What the root calls.
    Callees,
    /// The root's supertypes.
    Supertypes,
    /// The root's subtypes.
    Subtypes,
}

impl HierarchyKind {
    fn is_call(self) -> bool {
        matches!(self, Self::Callers | Self::Callees)
    }

    /// `IdeBundle` "title.hierarchy.callers.of" and its siblings.
    fn title(self, name: &str) -> String {
        match self {
            Self::Callers => format!("Callers of {name}"),
            Self::Callees => format!("Callees of {name}"),
            Self::Supertypes => format!("Supertypes of {name}"),
            Self::Subtypes => format!("Subtypes of {name}"),
        }
    }
}

/// An element of the hierarchy.
#[derive(Clone, Debug)]
enum Item {
    Call(CallHierarchyItem),
    Type(TypeHierarchyItem),
}

impl Item {
    fn name(&self) -> &str {
        match self {
            Self::Call(item) => &item.name,
            Self::Type(item) => &item.name,
        }
    }

    fn detail(&self) -> Option<&str> {
        match self {
            Self::Call(item) => item.detail.as_deref(),
            Self::Type(item) => item.detail.as_deref(),
        }
        .filter(|detail| !detail.is_empty())
    }

    fn kind(&self) -> SymbolKind {
        match self {
            Self::Call(item) => item.kind,
            Self::Type(item) => item.kind,
        }
    }

    fn uri(&self) -> &Uri {
        match self {
            Self::Call(item) => &item.uri,
            Self::Type(item) => &item.uri,
        }
    }

    fn position(&self) -> Position {
        match self {
            Self::Call(item) => item.selection_range.start,
            Self::Type(item) => item.selection_range.start,
        }
    }
}

/// A node: its index path from the root, so that ids are stable for one
/// tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HierarchyNodeId(SharedString);

impl HierarchyNodeId {
    fn root(ix: usize) -> Self {
        Self(ix.to_string().into())
    }

    fn child(&self, ix: usize) -> Self {
        Self(format!("{}/{ix}", self.0).into())
    }
}

impl From<HierarchyNodeId> for ElementId {
    fn from(id: HierarchyNodeId) -> Self {
        ElementId::from(id.0)
    }
}

struct Node {
    item: Item,
    /// The call sites, for "(2 usages)".
    usages: usize,
    /// `None` until loaded.
    children: Option<Vec<HierarchyNodeId>>,
}

/// Supplies the Hierarchy tree.
pub struct HierarchyTree {
    nodes: HashMap<HierarchyNodeId, Node>,
    roots: Vec<HierarchyNodeId>,
    sorted: bool,
}

impl HierarchyTree {
    fn new() -> Self {
        Self {
            nodes: HashMap::new(),
            roots: Vec::new(),
            sorted: false,
        }
    }

    /// The names of `node`'s loaded children, in tree order.
    pub fn child_names(&self, node: &HierarchyNodeId, cx: &App) -> Vec<SharedString> {
        self.children(node, cx)
            .iter()
            .filter_map(|child| self.nodes.get(child))
            .map(|child| SharedString::from(child.item.name().to_owned()))
            .collect()
    }

    /// The roots.
    pub fn root_ids(&self) -> &[HierarchyNodeId] {
        &self.roots
    }

    /// Where `node`'s element is.
    fn place(&self, node: &HierarchyNodeId) -> Option<editor::Place> {
        let item = &self.nodes.get(node)?.item;
        Some(editor::Place {
            path: lang_api::uri_to_path(item.uri())?,
            position: item.position(),
        })
    }
}

impl TreeDelegate for HierarchyTree {
    type NodeId = HierarchyNodeId;

    fn roots(&self, _: &App) -> Vec<HierarchyNodeId> {
        self.roots.clone()
    }

    fn children(&self, node: &HierarchyNodeId, _: &App) -> Vec<HierarchyNodeId> {
        let mut children = self
            .nodes
            .get(node)
            .and_then(|node| node.children.clone())
            .unwrap_or_default();
        if self.sorted {
            children.sort_by_cached_key(|child| {
                self.nodes
                    .get(child)
                    .map(|node| node.item.name().to_lowercase())
                    .unwrap_or_default()
            });
        }
        children
    }

    fn is_expandable(&self, node: &HierarchyNodeId, _: &App) -> bool {
        self.nodes.get(node).is_some_and(|node| {
            node.children
                .as_ref()
                .is_none_or(|children| !children.is_empty())
        })
    }

    fn node(&self, node: &HierarchyNodeId, _: &App) -> TreeNode {
        let Some(node) = self.nodes.get(node) else {
            return TreeNode::new("");
        };
        // The container in parentheses, as `CallHierarchyNodeDescriptor`
        // prints the class: "put(String) (Store)".
        let mut secondary = node.item.detail().map(|detail| format!("({detail})"));
        if node.usages > 1 {
            let usages = format!("({} usages)", node.usages);
            secondary = Some(match secondary {
                Some(detail) => format!("{detail}  {usages}"),
                None => usages,
            });
        }
        let mut tree_node = TreeNode::new(node.item.name().to_owned())
            .icon(crate::structure::symbol_icon(node.item.kind()));
        if let Some(secondary) = secondary {
            tree_node = tree_node.secondary(secondary);
        }
        tree_node
    }
}

/// The Hierarchy tool window.
pub struct HierarchyView {
    tree: Entity<TreeState<HierarchyTree>>,
    kind: HierarchyKind,
    service: Option<SharedLanguageService>,
    /// The prepared elements the tree is rooted at.
    roots: Vec<Item>,
    /// The editor the hierarchy was asked from, for Back.
    editor: Option<WeakEntity<FileEditor>>,
    /// "Callers of main", or the empty text.
    title: Option<SharedString>,
    /// Bumped by every new hierarchy; older answers are dropped.
    revision: u64,
    loads: HashMap<HierarchyNodeId, Task<()>>,
    prepare: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for HierarchyView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.read(cx).focus_handle().clone()
    }
}

impl HierarchyView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(HierarchyTree::new(), cx));
        let subscriptions = vec![cx.subscribe_in(&tree, window, Self::on_tree_event)];
        Self {
            tree,
            kind: HierarchyKind::Callers,
            service: None,
            roots: Vec::new(),
            editor: None,
            title: None,
            revision: 0,
            loads: HashMap::new(),
            prepare: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// The tree's state.
    pub fn tree(&self) -> &Entity<TreeState<HierarchyTree>> {
        &self.tree
    }

    /// What the tree shows.
    pub fn kind(&self) -> HierarchyKind {
        self.kind
    }

    /// "Callers of main", once a hierarchy is shown.
    pub fn title(&self) -> Option<&SharedString> {
        self.title.as_ref()
    }

    /// Call Hierarchy (Ctrl+Alt+H) for the element at `editor`'s caret:
    /// its callers.
    pub fn show_call_hierarchy(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        self.prepare(editor, HierarchyKind::Callers, cx);
    }

    /// Type Hierarchy (Ctrl+H) for the type at `editor`'s caret: its
    /// subtypes.
    pub fn show_type_hierarchy(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        self.prepare(editor, HierarchyKind::Subtypes, cx);
    }

    fn prepare(
        &mut self,
        editor: &Entity<FileEditor>,
        kind: HierarchyKind,
        cx: &mut Context<Self>,
    ) {
        self.revision += 1;
        let revision = self.revision;
        self.kind = kind;
        self.editor = Some(editor.downgrade());
        let capability = if kind.is_call() {
            Capability::CallHierarchy
        } else {
            Capability::TypeHierarchy
        };
        let request = editor
            .read(cx)
            .caret_request(cx)
            .filter(|(service, _, _)| service.supports(capability));
        let Some((service, document, position)) = request else {
            self.service = None;
            self.show(Vec::new(), cx);
            return;
        };
        let roots = if kind.is_call() {
            let request = service.prepare_call_hierarchy(&document, position);
            cx.background_spawn(async move {
                request
                    .await
                    .map(|items| items.into_iter().map(Item::Call).collect::<Vec<_>>())
            })
        } else {
            let request = service.prepare_type_hierarchy(&document, position);
            cx.background_spawn(async move {
                request
                    .await
                    .map(|items| items.into_iter().map(Item::Type).collect::<Vec<_>>())
            })
        };
        self.service = Some(service);
        self.prepare = cx.spawn(async move |this, cx| {
            let roots = roots.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.revision == revision {
                    this.show(roots, cx);
                }
            })
            .ok();
        });
    }

    /// Empties the view, as closing its tab does.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.loads.clear();
        self.title = None;
        self.roots.clear();
        self.tree.update(cx, |tree, cx| {
            let delegate = tree.delegate_mut();
            delegate.nodes.clear();
            delegate.roots.clear();
            tree.refresh(cx);
        });
        cx.notify();
    }

    /// The tree as text, two spaces per level: each element's name, then
    /// its container. Only loaded levels are written.
    pub fn export_text(&self, cx: &App) -> String {
        fn visit(
            tree: &HierarchyTree,
            ids: Vec<HierarchyNodeId>,
            depth: usize,
            out: &mut String,
            cx: &App,
        ) {
            for id in ids {
                let Some(node) = tree.nodes.get(&id) else {
                    continue;
                };
                out.push_str(&"  ".repeat(depth));
                out.push_str(node.item.name());
                if let Some(detail) = node.item.detail() {
                    out.push_str(&format!(" ({detail})"));
                }
                out.push('\n');
                visit(tree, tree.children(&id, cx), depth + 1, out, cx);
            }
        }
        let tree = self.tree.read(cx).delegate();
        let mut out = String::new();
        visit(tree, tree.roots(cx), 0, &mut out, cx);
        out
    }

    /// Roots the tree at `roots` and loads their first level.
    fn show(&mut self, roots: Vec<Item>, cx: &mut Context<Self>) {
        self.revision += 1;
        self.loads.clear();
        self.title = roots
            .first()
            .map(|root| self.kind.title(root.name()).into());
        self.roots = roots.clone();
        let ids: Vec<HierarchyNodeId> = (0..roots.len()).map(HierarchyNodeId::root).collect();
        self.tree.update(cx, |tree, cx| {
            let delegate = tree.delegate_mut();
            delegate.nodes.clear();
            for (id, item) in ids.iter().zip(roots) {
                delegate.nodes.insert(
                    id.clone(),
                    Node {
                        item,
                        usages: 0,
                        children: None,
                    },
                );
            }
            delegate.roots = ids.clone();
            tree.refresh(cx);
            if let Some(first) = ids.first() {
                tree.select(first, cx);
            }
        });
        for id in ids {
            self.load(&id, true, cx);
        }
        cx.notify();
    }

    /// Switches between callers and callees, or supertypes and subtypes,
    /// for the same root.
    pub fn set_kind(&mut self, kind: HierarchyKind, cx: &mut Context<Self>) {
        if kind.is_call() != self.kind.is_call() || kind == self.kind {
            return;
        }
        self.kind = kind;
        let roots = self.roots.clone();
        self.show(roots, cx);
    }

    /// Asks for the hierarchy of the same root again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.clone();
        self.show(roots, cx);
    }

    /// Loads `node`'s children, then expands it when `expand`.
    fn load(&mut self, node: &HierarchyNodeId, expand: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let Some(item) = self
            .tree
            .read(cx)
            .delegate()
            .nodes
            .get(node)
            .filter(|node| node.children.is_none())
            .map(|node| node.item.clone())
        else {
            return;
        };
        if self.loads.contains_key(node) {
            return;
        }
        let kind = self.kind;
        let request: Task<Vec<(Item, usize)>> = match (kind, item) {
            (HierarchyKind::Callers, Item::Call(item)) => {
                let request = service.incoming_calls(item);
                cx.background_spawn(async move {
                    request
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|call| (Item::Call(call.from), call.from_ranges.len()))
                        .collect()
                })
            }
            (HierarchyKind::Callees, Item::Call(item)) => {
                let request = service.outgoing_calls(item);
                cx.background_spawn(async move {
                    request
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|call| (Item::Call(call.to), call.from_ranges.len()))
                        .collect()
                })
            }
            (HierarchyKind::Supertypes, Item::Type(item)) => {
                let request = service.supertypes(item);
                cx.background_spawn(async move {
                    request
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|item| (Item::Type(item), 0))
                        .collect()
                })
            }
            (HierarchyKind::Subtypes, Item::Type(item)) => {
                let request = service.subtypes(item);
                cx.background_spawn(async move {
                    request
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|item| (Item::Type(item), 0))
                        .collect()
                })
            }
            _ => return,
        };
        let revision = self.revision;
        let parent = node.clone();
        let task = cx.spawn(async move |this, cx| {
            let children = request.await;
            this.update(cx, |this, cx| {
                if this.revision != revision {
                    return;
                }
                this.loads.remove(&parent);
                this.tree.update(cx, |tree, cx| {
                    let delegate = tree.delegate_mut();
                    let ids: Vec<HierarchyNodeId> =
                        (0..children.len()).map(|ix| parent.child(ix)).collect();
                    for (id, (item, usages)) in ids.iter().zip(children) {
                        delegate.nodes.insert(
                            id.clone(),
                            Node {
                                item,
                                usages,
                                children: None,
                            },
                        );
                    }
                    if let Some(node) = delegate.nodes.get_mut(&parent) {
                        node.children = Some(ids);
                    }
                    tree.refresh(cx);
                    if expand {
                        tree.expand(&parent, cx);
                    }
                });
                cx.notify();
            })
            .ok();
        });
        self.loads.insert(node.clone(), task);
    }

    /// Expands every loaded node.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        let collapsed: Vec<HierarchyNodeId> = {
            let tree = self.tree.read(cx);
            tree.visible_nodes()
                .filter(|node| !tree.is_expanded(node) && tree.delegate().is_expandable(node, cx))
                .cloned()
                .collect()
        };
        for node in collapsed {
            self.load(&node, true, cx);
            self.tree.update(cx, |tree, cx| tree.expand(&node, cx));
        }
    }

    /// Collapses everything below the roots.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            let roots = tree.delegate().roots.clone();
            let expanded: Vec<HierarchyNodeId> = tree
                .visible_nodes()
                .filter(|node| tree.is_expanded(node) && !roots.contains(node))
                .cloned()
                .collect();
            for node in expanded.iter().rev() {
                tree.collapse(node, cx);
            }
        });
    }

    /// Opens `node`'s element, as Edit Source does.
    pub fn navigate(
        &mut self,
        node: &HierarchyNodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.tree.read(cx).delegate().place(node) else {
            return;
        };
        let from = self
            .editor
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .and_then(|editor| editor.read(cx).place(cx));
        editor::navigate(from, &place, window, cx);
    }

    /// The file of `node`'s element.
    pub fn node_path(&self, node: &HierarchyNodeId, cx: &App) -> Option<PathBuf> {
        self.tree
            .read(cx)
            .delegate()
            .place(node)
            .map(|place| place.path)
    }

    fn on_tree_event(
        &mut self,
        _: &Entity<TreeState<HierarchyTree>>,
        event: &TreeEvent<HierarchyNodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::Expanded(node) => self.load(node, false, cx),
            TreeEvent::Activated(node) => self.navigate(node, window, cx),
            _ => {}
        }
    }

    /// Enter on any node opens it; loading is on expansion.
    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.tree.read(cx).lead().cloned() {
            self.navigate(&node, window, cx);
            cx.stop_propagation();
        }
    }

    fn on_run_action(&mut self, action: &RunAction, _: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            CALLER_HIERARCHY => self.set_kind(HierarchyKind::Callers, cx),
            CALLEE_HIERARCHY => self.set_kind(HierarchyKind::Callees, cx),
            SUPERTYPES_HIERARCHY => self.set_kind(HierarchyKind::Supertypes, cx),
            SUBTYPES_HIERARCHY => self.set_kind(HierarchyKind::Subtypes, cx),
            SORT_ALPHABETICALLY => {
                self.tree.update(cx, |tree, cx| {
                    let sorted = !tree.delegate().sorted;
                    tree.delegate_mut().sorted = sorted;
                    tree.refresh(cx);
                });
                cx.notify();
            }
            REFRESH => self.refresh(cx),
            CLOSE => self.close(cx),
            EXPORT => cx.write_to_clipboard(ClipboardItem::new_string(self.export_text(cx))),
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            _ => cx.propagate(),
        }
    }

    /// The toolbar above the tree (`HierarchyBrowserBaseEx.createToolbar`):
    /// the view toggles, sorting and the scope, then Refresh, Expand All and
    /// Collapse All.
    fn toolbar(&self, empty: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().code_insight();
        let text = *cx.ij_tokens().text();
        let buttons = *cx.ij_tokens().action_button();
        let component = *cx.ij_tokens().component();
        let insets = tokens.hierarchy_toolbar_insets();
        let focus = self.tree.read(cx).focus_handle().clone();
        let button =
            |id: &'static str, icon: IconKey, action: &'static str, tooltip: &'static str| {
                let focus = focus.clone();
                ActionButton::new(id, icon)
                    .action(action)
                    .tooltip(tooltip)
                    .on_click(move |_, window, cx| window.focus(&focus, cx))
            };
        let sorted = self.tree.read(cx).delegate().sorted;
        let toggles = if self.kind.is_call() {
            vec![
                button(
                    "hierarchy-callers",
                    icons::hierarchy::SUPERTYPES,
                    CALLER_HIERARCHY,
                    "Caller Methods Hierarchy",
                )
                .selected(self.kind == HierarchyKind::Callers),
                button(
                    "hierarchy-callees",
                    icons::hierarchy::SUBTYPES,
                    CALLEE_HIERARCHY,
                    "Callee Methods Hierarchy",
                )
                .selected(self.kind == HierarchyKind::Callees),
            ]
        } else {
            vec![
                button(
                    "hierarchy-supertypes",
                    icons::hierarchy::SUPERTYPES,
                    SUPERTYPES_HIERARCHY,
                    "Supertypes Hierarchy",
                )
                .selected(self.kind == HierarchyKind::Supertypes),
                button(
                    "hierarchy-subtypes",
                    icons::hierarchy::SUBTYPES,
                    SUBTYPES_HIERARCHY,
                    "Subtypes Hierarchy",
                )
                .selected(self.kind == HierarchyKind::Subtypes),
            ]
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .children(toggles)
            .child(
                button(
                    "hierarchy-sort",
                    icons::object_browser::SORT_ALPHABETICALLY,
                    SORT_ALPHABETICALLY,
                    "Sort Alphabetically",
                )
                .selected(sorted),
            )
            .child(
                // The scope selector: "Scope:" and the only scope, "All".
                div()
                    .id("hierarchy-scope")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(tokens.hierarchy_scope_gap(), cx))
                    .px(ij_px(tokens.hierarchy_scope_gap(), cx))
                    .text_color(text.foreground())
                    .whitespace_nowrap()
                    .child("Scope:")
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .h(ij_px(buttons.size().height, cx))
                            .pl(ij_px(tokens.hierarchy_scope_gap() * 2, cx))
                            .pr(ij_px(tokens.hierarchy_scope_gap(), cx))
                            .gap(ij_px(tokens.hierarchy_scope_gap(), cx))
                            .rounded(ij_radius(component.arc(), cx))
                            .border(ij_px_f(1., cx))
                            .border_color(component.border_color())
                            .child("All")
                            .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
                    ),
            )
            .child(button(
                "hierarchy-refresh",
                icons::general::REFRESH,
                REFRESH,
                "Refresh",
            ))
            .child(
                button(
                    "hierarchy-expand-all",
                    icons::general::EXPAND_ALL,
                    "ExpandAll",
                    "Expand All",
                )
                .disabled(empty),
            )
            .child(
                button(
                    "hierarchy-collapse-all",
                    icons::general::COLLAPSE_ALL,
                    "CollapseAll",
                    "Collapse All",
                )
                .disabled(empty),
            )
            .child(
                button(
                    "hierarchy-export",
                    icons::general::EXPORT,
                    EXPORT,
                    "Export to Text File",
                )
                .disabled(empty),
            )
            .child(button("hierarchy-close", icons::general::CLOSE, CLOSE, "Close").disabled(empty))
    }
}

impl Render for HierarchyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.tree.read(cx).focus_handle().clone();
        let active = focus.contains_focused(window, cx);
        let empty = self.roots.is_empty();
        let mut header = ToolWindowHeader::new("hierarchy-header", "Hierarchy").active(active);
        if let Some(title) = &self.title {
            let entity = cx.weak_entity();
            header = header.tab(
                HeaderTab::new("hierarchy-tab", title.clone())
                    .selected(true)
                    .on_close(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| this.close(cx));
                    }),
            );
        }
        let header = header.action(
            ActionButton::new("hierarchy-hide", icons::general::HIDE)
                .action("HideActiveWindow")
                .tooltip("Hide"),
        );
        div()
            .id("hierarchy-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(self.toolbar(empty, cx))
            .child(
                div()
                    .id("hierarchy-tree")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .capture_action(cx.listener(Self::on_confirm))
                    .child(LazyTree::new(&self.tree))
                    .when(empty, |this| this.child(empty_text("No hierarchy to show"))),
            )
    }
}
