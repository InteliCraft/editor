//! The declarative widget tree of a plugin tool window.
//!
//! Plugins send a flat `ui-tree` (WIT has no recursive types);
//! [`UiNode::from_flat`] validates it and builds this recursive model, which
//! the workspace renders with `ij-ui` components.

use std::collections::HashSet;

use gpui_kit::SharedString;

/// Most nodes one tool window may hold.
pub const MAX_UI_NODES: usize = 10_000;
/// Deepest nesting of containers.
pub const MAX_UI_DEPTH: usize = 64;
/// Most rows one list or tree may hold.
pub const MAX_UI_ITEMS: usize = 50_000;

/// One node of a tool window's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiNode {
    id: SharedString,
    kind: UiKind,
    children: Vec<UiNode>,
}

impl UiNode {
    /// A node without children.
    pub fn new(id: impl Into<SharedString>, kind: UiKind) -> Self {
        Self {
            id: id.into(),
            kind,
            children: Vec::new(),
        }
    }

    /// Sets the children. Only [`UiKind::Column`] and [`UiKind::Row`] render
    /// them.
    pub fn with_children(mut self, children: Vec<UiNode>) -> Self {
        self.children = children;
        self
    }

    /// Stable id, unique within the tree. Derive the node's `ElementId` from
    /// it and pass it back in
    /// [`PluginManager::dispatch_ui_event`](crate::PluginManager::dispatch_ui_event).
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// What the node renders as.
    pub fn kind(&self) -> &UiKind {
        &self.kind
    }

    /// Children of a column or row, in layout order.
    pub fn children(&self) -> &[UiNode] {
        &self.children
    }

    /// The node with `id` in this subtree.
    pub fn find(&self, id: &str) -> Option<&UiNode> {
        if self.id.as_ref() == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// Number of nodes in this subtree, itself included.
    pub fn node_count(&self) -> usize {
        1 + self.children.iter().map(UiNode::node_count).sum::<usize>()
    }

    /// Builds the tree from the flat wire form: `nodes[root]` is the root and
    /// each node lists its children by index.
    pub fn from_flat(nodes: Vec<FlatUiNode>, root: u32) -> Result<Self, UiTreeError> {
        if nodes.len() > MAX_UI_NODES {
            return Err(UiTreeError::TooManyNodes(nodes.len()));
        }
        let mut ids = HashSet::with_capacity(nodes.len());
        for node in &nodes {
            if node.id.is_empty() {
                return Err(UiTreeError::EmptyId);
            }
            if !ids.insert(node.id.clone()) {
                return Err(UiTreeError::DuplicateId(node.id.to_string()));
            }
            node.kind.validate(&node.id)?;
            if !node.children.is_empty() && !node.kind.is_container() {
                return Err(UiTreeError::ChildrenOnLeaf(node.id.to_string()));
            }
        }
        let total = nodes.len();
        let mut slots: Vec<Option<FlatUiNode>> = nodes.into_iter().map(Some).collect();
        let tree = build(&mut slots, root, 0)?;
        if tree.node_count() != total {
            return Err(UiTreeError::UnreachableNodes);
        }
        Ok(tree)
    }
}

fn build(
    slots: &mut [Option<FlatUiNode>],
    index: u32,
    depth: usize,
) -> Result<UiNode, UiTreeError> {
    if depth > MAX_UI_DEPTH {
        return Err(UiTreeError::TooDeep);
    }
    let flat = slots
        .get_mut(index as usize)
        .ok_or(UiTreeError::IndexOutOfRange(index))?
        .take()
        // Taken already: the node has two parents or is its own ancestor.
        .ok_or(UiTreeError::NodeReused(index))?;
    let children = flat
        .children
        .iter()
        .map(|child| build(slots, *child, depth + 1))
        .collect::<Result<_, _>>()?;
    Ok(UiNode {
        id: flat.id,
        kind: flat.kind,
        children,
    })
}

/// One node of the flat wire form accepted by [`UiNode::from_flat`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatUiNode {
    id: SharedString,
    kind: UiKind,
    children: Vec<u32>,
}

impl FlatUiNode {
    /// A node whose children are indexes into the same list.
    pub fn new(id: impl Into<SharedString>, kind: UiKind, children: Vec<u32>) -> Self {
        Self {
            id: id.into(),
            kind,
            children,
        }
    }
}

/// What a [`UiNode`] renders as. Mirrors the WIT `ui-kind` variant.
///
/// Metrics are unscaled IntelliJ (JBUI) units: convert with
/// `ij_theme::ij_px`. Icons are expui icon keys such as `general/add`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UiKind {
    /// Children stacked top to bottom.
    Column {
        /// Gap between children.
        gap: u32,
        /// Padding around the children.
        padding: u32,
    },
    /// Children laid out left to right.
    Row {
        /// Gap between children.
        gap: u32,
        /// Padding around the children.
        padding: u32,
    },
    /// Body text.
    Text {
        /// The text.
        text: SharedString,
        /// Use the secondary text color.
        muted: bool,
        /// Use the editor font.
        monospace: bool,
    },
    /// A short caption.
    Label {
        /// The caption.
        text: SharedString,
    },
    /// A push button; reports [`UiEvent::Clicked`].
    Button {
        /// Button text.
        label: SharedString,
        /// Icon before the label.
        icon: Option<SharedString>,
        /// The default (accented) button.
        primary: bool,
        /// Whether it reacts to input.
        enabled: bool,
    },
    /// A single-selection list; reports [`UiEvent::Selected`] and
    /// [`UiEvent::Activated`].
    List {
        /// Rows, top to bottom.
        items: Vec<UiListItem>,
        /// Id of the selected row.
        selected: Option<SharedString>,
    },
    /// A single-selection tree; also reports [`UiEvent::Expanded`] and
    /// [`UiEvent::Collapsed`].
    Tree {
        /// Rows in depth-first order; a parent precedes its children.
        items: Vec<UiTreeItem>,
        /// Id of the selected row.
        selected: Option<SharedString>,
    },
    /// A single-line text field; reports [`UiEvent::InputChanged`] and
    /// [`UiEvent::InputSubmitted`].
    Input {
        /// Current value. Treat as controlled: reset the field only when
        /// this differs from what the field last reported.
        value: SharedString,
        /// Shown while empty.
        placeholder: Option<SharedString>,
        /// Whether it accepts input.
        enabled: bool,
    },
    /// A separator line across the container.
    Separator,
    /// An icon.
    Icon {
        /// Icon key.
        icon: SharedString,
    },
}

impl UiKind {
    /// Whether the node lays out children.
    pub fn is_container(&self) -> bool {
        matches!(self, Self::Column { .. } | Self::Row { .. })
    }

    fn validate(&self, node_id: &str) -> Result<(), UiTreeError> {
        let duplicate = |item: &SharedString| UiTreeError::DuplicateItemId {
            node: node_id.to_owned(),
            item: item.to_string(),
        };
        match self {
            Self::List { items, .. } => {
                if items.len() > MAX_UI_ITEMS {
                    return Err(UiTreeError::TooManyItems(node_id.to_owned()));
                }
                let mut seen = HashSet::with_capacity(items.len());
                for item in items {
                    if !seen.insert(&item.id) {
                        return Err(duplicate(&item.id));
                    }
                }
            }
            Self::Tree { items, .. } => {
                if items.len() > MAX_UI_ITEMS {
                    return Err(UiTreeError::TooManyItems(node_id.to_owned()));
                }
                let mut seen = HashSet::with_capacity(items.len());
                for item in items {
                    if let Some(parent) = &item.parent
                        && !seen.contains(parent)
                    {
                        return Err(UiTreeError::UnknownParent {
                            node: node_id.to_owned(),
                            item: item.id.to_string(),
                        });
                    }
                    if !seen.insert(&item.id) {
                        return Err(duplicate(&item.id));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// One row of a [`UiKind::List`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiListItem {
    id: SharedString,
    text: SharedString,
    icon: Option<SharedString>,
    secondary_text: Option<SharedString>,
}

impl UiListItem {
    /// A row with text only.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            icon: None,
            secondary_text: None,
        }
    }

    /// Sets the icon key.
    pub fn with_icon(mut self, icon: Option<SharedString>) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the greyed text after the main text.
    pub fn with_secondary_text(mut self, text: Option<SharedString>) -> Self {
        self.secondary_text = text;
        self
    }

    /// Row id, unique within the list.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Main text.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// Icon key, if any.
    pub fn icon(&self) -> Option<&SharedString> {
        self.icon.as_ref()
    }

    /// Greyed text after the main text, if any.
    pub fn secondary_text(&self) -> Option<&SharedString> {
        self.secondary_text.as_ref()
    }
}

/// One row of a [`UiKind::Tree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiTreeItem {
    id: SharedString,
    parent: Option<SharedString>,
    text: SharedString,
    icon: Option<SharedString>,
    expanded: bool,
}

impl UiTreeItem {
    /// A collapsed row under `parent` (`None` for a root row).
    pub fn new(
        id: impl Into<SharedString>,
        parent: Option<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            parent,
            text: text.into(),
            icon: None,
            expanded: false,
        }
    }

    /// Sets the icon key.
    pub fn with_icon(mut self, icon: Option<SharedString>) -> Self {
        self.icon = icon;
        self
    }

    /// Sets whether the row's children are shown.
    pub fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Row id, unique within the tree.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Id of the parent row; `None` for a root row.
    pub fn parent(&self) -> Option<&SharedString> {
        self.parent.as_ref()
    }

    /// Row text.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// Icon key, if any.
    pub fn icon(&self) -> Option<&SharedString> {
        self.icon.as_ref()
    }

    /// Whether the row's children are shown.
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }
}

/// Something the user did to a node. Mirrors the WIT `ui-event` variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A button was pressed.
    Clicked,
    /// The text of an input changed; carries the new value.
    InputChanged(String),
    /// Enter was pressed in an input; carries its value.
    InputSubmitted(String),
    /// A list or tree row was selected; carries the item id.
    Selected(String),
    /// A list or tree row was double-clicked or Enter was pressed on it.
    Activated(String),
    /// A tree row was expanded; carries the item id.
    Expanded(String),
    /// A tree row was collapsed; carries the item id.
    Collapsed(String),
}

/// Why a plugin's `ui-tree` was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiTreeError {
    /// More than [`MAX_UI_NODES`] nodes.
    TooManyNodes(usize),
    /// Nested deeper than [`MAX_UI_DEPTH`].
    TooDeep,
    /// A node has an empty id.
    EmptyId,
    /// Two nodes share an id.
    DuplicateId(String),
    /// A child or root index is past the end of the node list.
    IndexOutOfRange(u32),
    /// A node is the child of two parents, or its own ancestor.
    NodeReused(u32),
    /// Some nodes are not reachable from the root.
    UnreachableNodes,
    /// A node that is not a column or row has children.
    ChildrenOnLeaf(String),
    /// A list or tree has more than [`MAX_UI_ITEMS`] rows.
    TooManyItems(String),
    /// Two rows of a list or tree share an id.
    DuplicateItemId {
        /// The list or tree node.
        node: String,
        /// The repeated row id.
        item: String,
    },
    /// A tree row names a parent that does not precede it.
    UnknownParent {
        /// The tree node.
        node: String,
        /// The row with the bad parent.
        item: String,
    },
}

impl std::fmt::Display for UiTreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyNodes(count) => {
                write!(f, "{count} nodes exceed the limit of {MAX_UI_NODES}")
            }
            Self::TooDeep => write!(f, "nesting exceeds {MAX_UI_DEPTH} levels"),
            Self::EmptyId => write!(f, "a node has an empty id"),
            Self::DuplicateId(id) => write!(f, "duplicate node id `{id}`"),
            Self::IndexOutOfRange(index) => write!(f, "node index {index} is out of range"),
            Self::NodeReused(index) => write!(f, "node {index} is referenced more than once"),
            Self::UnreachableNodes => write!(f, "some nodes are not reachable from the root"),
            Self::ChildrenOnLeaf(id) => {
                write!(f, "node `{id}` is not a container but has children")
            }
            Self::TooManyItems(id) => write!(f, "node `{id}` exceeds {MAX_UI_ITEMS} rows"),
            Self::DuplicateItemId { node, item } => {
                write!(f, "node `{node}` has duplicate row id `{item}`")
            }
            Self::UnknownParent { node, item } => {
                write!(
                    f,
                    "row `{item}` of tree `{node}` names a parent that does not precede it"
                )
            }
        }
    }
}

impl std::error::Error for UiTreeError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn column() -> UiKind {
        UiKind::Column { gap: 0, padding: 0 }
    }

    fn label(text: &str) -> UiKind {
        UiKind::Label {
            text: text.to_owned().into(),
        }
    }

    #[test]
    fn builds_a_tree_from_the_flat_form() {
        // Root deliberately not at index 0.
        let tree = UiNode::from_flat(
            vec![
                FlatUiNode::new("a", label("A"), vec![]),
                FlatUiNode::new("root", column(), vec![0, 2]),
                FlatUiNode::new("inner", column(), vec![3]),
                FlatUiNode::new("b", label("B"), vec![]),
            ],
            1,
        )
        .unwrap();
        assert_eq!(tree.id(), "root");
        assert_eq!(tree.node_count(), 4);
        let ids: Vec<_> = tree
            .children()
            .iter()
            .map(|child| child.id().as_ref())
            .collect();
        assert_eq!(ids, ["a", "inner"]);
        assert_eq!(tree.find("b").unwrap().kind(), &label("B"));
        assert!(tree.find("missing").is_none());
    }

    #[test]
    fn rejects_malformed_trees() {
        let flat = |children: Vec<u32>| FlatUiNode::new("root", column(), children);
        assert_eq!(
            UiNode::from_flat(vec![], 0),
            Err(UiTreeError::IndexOutOfRange(0))
        );
        assert_eq!(
            UiNode::from_flat(vec![flat(vec![7])], 0),
            Err(UiTreeError::IndexOutOfRange(7))
        );
        // A cycle: the root is its own child.
        assert_eq!(
            UiNode::from_flat(vec![flat(vec![0])], 0),
            Err(UiTreeError::NodeReused(0))
        );
        // A diamond: one node under two parents.
        assert_eq!(
            UiNode::from_flat(
                vec![
                    flat(vec![1, 2]),
                    FlatUiNode::new("x", column(), vec![3]),
                    FlatUiNode::new("y", column(), vec![3]),
                    FlatUiNode::new("shared", label("s"), vec![]),
                ],
                0
            ),
            Err(UiTreeError::NodeReused(3))
        );
        assert_eq!(
            UiNode::from_flat(
                vec![flat(vec![]), FlatUiNode::new("orphan", label("o"), vec![])],
                0
            ),
            Err(UiTreeError::UnreachableNodes)
        );
        assert_eq!(
            UiNode::from_flat(
                vec![flat(vec![1]), FlatUiNode::new("root", label("o"), vec![])],
                0
            ),
            Err(UiTreeError::DuplicateId("root".into()))
        );
        assert_eq!(
            UiNode::from_flat(
                vec![
                    FlatUiNode::new("leaf", label("o"), vec![1]),
                    FlatUiNode::new("x", label("x"), vec![])
                ],
                0
            ),
            Err(UiTreeError::ChildrenOnLeaf("leaf".into()))
        );
        assert_eq!(
            UiNode::from_flat(vec![FlatUiNode::new("", column(), vec![])], 0),
            Err(UiTreeError::EmptyId)
        );
    }

    #[test]
    fn rejects_trees_that_are_too_deep_or_too_large() {
        let deep: Vec<_> = (0..=MAX_UI_DEPTH as u32 + 1)
            .map(|i| {
                let children = if i <= MAX_UI_DEPTH as u32 {
                    vec![i + 1]
                } else {
                    vec![]
                };
                FlatUiNode::new(format!("n{i}"), column(), children)
            })
            .collect();
        assert_eq!(UiNode::from_flat(deep, 0), Err(UiTreeError::TooDeep));

        let wide: Vec<_> = (0..=MAX_UI_NODES)
            .map(|i| FlatUiNode::new(format!("n{i}"), column(), vec![]))
            .collect();
        assert_eq!(
            UiNode::from_flat(wide, 0),
            Err(UiTreeError::TooManyNodes(MAX_UI_NODES + 1))
        );
    }

    #[test]
    fn validates_list_and_tree_rows() {
        let list = UiKind::List {
            items: vec![UiListItem::new("a", "A"), UiListItem::new("a", "again")],
            selected: None,
        };
        assert_eq!(
            UiNode::from_flat(vec![FlatUiNode::new("list", list, vec![])], 0),
            Err(UiTreeError::DuplicateItemId {
                node: "list".into(),
                item: "a".into()
            })
        );

        let tree = UiKind::Tree {
            items: vec![
                UiTreeItem::new("child", Some("parent".into()), "child"),
                UiTreeItem::new("parent", None, "parent"),
            ],
            selected: None,
        };
        assert_eq!(
            UiNode::from_flat(vec![FlatUiNode::new("tree", tree, vec![])], 0),
            Err(UiTreeError::UnknownParent {
                node: "tree".into(),
                item: "child".into()
            })
        );
    }
}
