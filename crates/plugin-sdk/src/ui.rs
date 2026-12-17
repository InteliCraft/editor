//! Builders for tool window content.
//!
//! Content is a tree of [`Node`]s, each with a stable string id. The host
//! renders it with native IDE components and reports input through
//! [`Plugin::on_ui_event`](crate::Plugin::on_ui_event), naming the node by id.
//!
//! ```
//! use plugin_sdk::ui;
//!
//! let content = ui::column("root")
//!     .gap(8)
//!     .padding(12)
//!     .child(ui::text("count", "Clicked 3 times"))
//!     .child(ui::button("increment", "Increment").primary());
//! assert_eq!(content.into_tree().nodes.len(), 3);
//! ```

pub use crate::bindings::intelicraft::plugin::types::{
    ButtonProps, InputProps, LayoutProps, ListItem, ListProps, TextProps, TreeItem, TreeProps,
    UiEvent, UiKind, UiNode, UiTree,
};

/// One node of a tool window's content, with its children.
#[derive(Clone, Debug)]
pub struct Node {
    id: String,
    kind: UiKind,
    children: Vec<Node>,
}

impl Node {
    fn new(id: impl Into<String>, kind: UiKind) -> Self {
        Self {
            id: id.into(),
            kind,
            children: Vec::new(),
        }
    }

    /// The node's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The node's children.
    pub fn children(&self) -> &[Node] {
        &self.children
    }

    /// Appends a child. Only columns and rows show children.
    pub fn child(mut self, child: Node) -> Self {
        self.children.push(child);
        self
    }

    /// Appends several children.
    pub fn children_from(mut self, children: impl IntoIterator<Item = Node>) -> Self {
        self.children.extend(children);
        self
    }

    /// Column or row: gap between children, in unscaled IntelliJ units.
    pub fn gap(mut self, gap: u32) -> Self {
        if let UiKind::Column(layout) | UiKind::Row(layout) = &mut self.kind {
            layout.gap = gap;
        }
        self
    }

    /// Column or row: padding around the children, in unscaled IntelliJ units.
    pub fn padding(mut self, padding: u32) -> Self {
        if let UiKind::Column(layout) | UiKind::Row(layout) = &mut self.kind {
            layout.padding = padding;
        }
        self
    }

    /// Text: use the secondary text color.
    pub fn muted(mut self) -> Self {
        if let UiKind::Text(text) = &mut self.kind {
            text.muted = true;
        }
        self
    }

    /// Text: use the editor font.
    pub fn monospace(mut self) -> Self {
        if let UiKind::Text(text) = &mut self.kind {
            text.monospace = true;
        }
        self
    }

    /// Button: make it the default (accented) button.
    pub fn primary(mut self) -> Self {
        if let UiKind::Button(button) = &mut self.kind {
            button.primary = true;
        }
        self
    }

    /// Button: icon key shown before the label.
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        if let UiKind::Button(button) = &mut self.kind {
            button.icon = Some(icon.into());
        }
        self
    }

    /// Button or input: disable it.
    pub fn disabled(mut self) -> Self {
        match &mut self.kind {
            UiKind::Button(button) => button.enabled = false,
            UiKind::Input(input) => input.enabled = false,
            _ => {}
        }
        self
    }

    /// Input: placeholder shown while empty.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        if let UiKind::Input(input) = &mut self.kind {
            input.placeholder = Some(placeholder.into());
        }
        self
    }

    /// List: appends a row.
    pub fn item(mut self, id: impl Into<String>, text: impl Into<String>) -> Self {
        if let UiKind::List(list) = &mut self.kind {
            list.items.push(ListItem {
                id: id.into(),
                text: text.into(),
                icon: None,
                secondary_text: None,
            });
        }
        self
    }

    /// List: appends a fully specified row.
    pub fn list_item(mut self, item: ListItem) -> Self {
        if let UiKind::List(list) = &mut self.kind {
            list.items.push(item);
        }
        self
    }

    /// Tree: appends a row under `parent` (`None` for a root row). A parent
    /// must be added before its children.
    pub fn tree_item(
        mut self,
        id: impl Into<String>,
        parent: Option<&str>,
        text: impl Into<String>,
    ) -> Self {
        if let UiKind::Tree(tree) = &mut self.kind {
            tree.items.push(TreeItem {
                id: id.into(),
                parent: parent.map(str::to_owned),
                text: text.into(),
                icon: None,
                expanded: true,
            });
        }
        self
    }

    /// List or tree: id of the selected row.
    pub fn selected(mut self, item_id: impl Into<String>) -> Self {
        match &mut self.kind {
            UiKind::List(list) => list.selected = Some(item_id.into()),
            UiKind::Tree(tree) => tree.selected = Some(item_id.into()),
            _ => {}
        }
        self
    }

    /// Flattens the tree into the wire form. The root is node 0.
    pub fn into_tree(self) -> UiTree {
        let mut nodes = Vec::new();
        let root = flatten(self, &mut nodes);
        UiTree { nodes, root }
    }
}

fn flatten(node: Node, nodes: &mut Vec<UiNode>) -> u32 {
    let index = nodes.len();
    nodes.push(UiNode {
        id: node.id,
        kind: node.kind,
        children: Vec::new(),
    });
    let children = node
        .children
        .into_iter()
        .map(|child| flatten(child, nodes))
        .collect();
    nodes[index].children = children;
    index as u32
}

fn layout() -> LayoutProps {
    LayoutProps { gap: 0, padding: 0 }
}

/// Children stacked top to bottom.
pub fn column(id: impl Into<String>) -> Node {
    Node::new(id, UiKind::Column(layout()))
}

/// Children laid out left to right.
pub fn row(id: impl Into<String>) -> Node {
    Node::new(id, UiKind::Row(layout()))
}

/// Body text.
pub fn text(id: impl Into<String>, text: impl Into<String>) -> Node {
    Node::new(
        id,
        UiKind::Text(TextProps {
            text: text.into(),
            muted: false,
            monospace: false,
        }),
    )
}

/// A short caption.
pub fn label(id: impl Into<String>, text: impl Into<String>) -> Node {
    Node::new(id, UiKind::Label(text.into()))
}

/// A push button; reports [`UiEvent::Clicked`].
pub fn button(id: impl Into<String>, label: impl Into<String>) -> Node {
    Node::new(
        id,
        UiKind::Button(ButtonProps {
            label: label.into(),
            icon: None,
            primary: false,
            enabled: true,
        }),
    )
}

/// A single-selection list; reports [`UiEvent::Selected`] and
/// [`UiEvent::Activated`].
pub fn list(id: impl Into<String>) -> Node {
    Node::new(
        id,
        UiKind::List(ListProps {
            items: Vec::new(),
            selected: None,
        }),
    )
}

/// A single-selection tree; reports selection, activation, expansion.
pub fn tree(id: impl Into<String>) -> Node {
    Node::new(
        id,
        UiKind::Tree(TreeProps {
            items: Vec::new(),
            selected: None,
        }),
    )
}

/// A single-line text field; reports [`UiEvent::InputChanged`] and
/// [`UiEvent::InputSubmitted`].
pub fn input(id: impl Into<String>, value: impl Into<String>) -> Node {
    Node::new(
        id,
        UiKind::Input(InputProps {
            value: value.into(),
            placeholder: None,
            enabled: true,
        }),
    )
}

/// A separator line across its container.
pub fn separator(id: impl Into<String>) -> Node {
    Node::new(id, UiKind::Separator)
}

/// An icon by key, for example `general/information`.
pub fn icon(id: impl Into<String>, key: impl Into<String>) -> Node {
    Node::new(id, UiKind::Icon(key.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_depth_first_with_root_at_zero() {
        let tree = column("root")
            .gap(8)
            .child(
                row("header")
                    .child(icon("logo", "general/information"))
                    .child(label("title", "Hi")),
            )
            .child(separator("rule"))
            .child(button("go", "Go").primary().disabled())
            .into_tree();

        assert_eq!(tree.root, 0);
        let ids: Vec<_> = tree.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["root", "header", "logo", "title", "rule", "go"]);
        assert_eq!(tree.nodes[0].children, [1, 4, 5]);
        assert_eq!(tree.nodes[1].children, [2, 3]);
        assert!(matches!(&tree.nodes[0].kind, UiKind::Column(layout) if layout.gap == 8));
        assert!(matches!(
            &tree.nodes[5].kind,
            UiKind::Button(button) if button.primary && !button.enabled
        ));
    }

    #[test]
    fn kind_specific_builders_ignore_other_kinds() {
        let node = text("t", "hello").primary().gap(4).muted();
        assert!(node.children().is_empty());
        let tree = node.into_tree();
        assert!(matches!(&tree.nodes[0].kind, UiKind::Text(text) if text.muted && !text.monospace));
    }

    #[test]
    fn list_and_tree_rows() {
        let tree = column("root")
            .child(
                list("files")
                    .item("a", "a.rs")
                    .item("b", "b.rs")
                    .selected("b"),
            )
            .child(tree("outline").tree_item("mod", None, "mod").tree_item(
                "fn",
                Some("mod"),
                "fn main",
            ))
            .into_tree();
        assert!(matches!(
            &tree.nodes[1].kind,
            UiKind::List(list) if list.items.len() == 2 && list.selected.as_deref() == Some("b")
        ));
        assert!(matches!(
            &tree.nodes[2].kind,
            UiKind::Tree(tree) if tree.items[1].parent.as_deref() == Some("mod")
        ));
    }
}
