//! The Keymap page's action tree, grouped as IntelliJ's
//! `ActionTreeGroupUtil.createMainGroup` groups it: Editor Actions, Main
//! Menu with its groups and separators ([`super::groups`]), Plugins with a
//! group per plugin, and Other.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use actions::{ActionId, ActionRegistry, ResolvedKeymap, Shortcut, display_shortcut};
use gpui_kit::{App, SharedString};
use ij_assets::IconKey;

use super::groups::{self, Item};

/// `ActionsTreeUtil.getMainMenuTitle()`.
pub(crate) const MAIN_MENU: &str = "Main Menu";
/// `editor.actions.group.title`.
pub(crate) const EDITOR_ACTIONS: &str = "Editor Actions";
/// `plugins.group.title`.
pub(crate) const PLUGINS: &str = "Plugins";
/// `other.group.title`.
pub(crate) const OTHER: &str = "Other";

/// The order of IntelliJ's main menu (`MainMenu` in `PlatformActions.xml`
/// and `IdeaActions.xml`); groups it does not list follow by name.
const MAIN_MENU_ORDER: [&str; 12] = [
    "File", "Edit", "View", "Navigate", "Code", "Refactor", "Build", "Run", "Tools", "Git",
    "Window", "Help",
];

/// A group of the tree.
#[derive(Clone, Debug)]
pub(crate) struct GroupNode {
    /// The group's path from the root, `"Main Menu | Edit"`: its identity.
    key: SharedString,
    title: SharedString,
    children: Vec<Node>,
}

#[derive(Clone, Debug)]
pub(crate) enum Node {
    Group(GroupNode),
    Action(ActionId),
    /// A separator, by its place among the group's own children.
    Separator(usize),
}

impl GroupNode {
    fn new(key: SharedString, title: impl Into<SharedString>) -> Self {
        Self {
            key,
            title: title.into(),
            children: Vec::new(),
        }
    }

    /// Whether an action is anywhere under the group.
    fn has_actions(&self) -> bool {
        self.children.iter().any(|node| match node {
            Node::Action(_) => true,
            Node::Group(group) => group.has_actions(),
            Node::Separator(_) => false,
        })
    }

    /// `Group.normalizeSeparators`: none first, none last, never two in a
    /// row.
    fn normalize_separators(&mut self) {
        let mut kept: Vec<Node> = Vec::with_capacity(self.children.len());
        for node in self.children.drain(..) {
            let separator = matches!(node, Node::Separator(_));
            let after_separator = matches!(kept.last(), None | Some(Node::Separator(_)));
            if separator && after_separator {
                continue;
            }
            kept.push(node);
        }
        if matches!(kept.last(), Some(Node::Separator(_))) {
            kept.pop();
        }
        self.children = kept;
    }

    /// Adds IntelliJ's `items` that are in `known`; a sub-group without
    /// any is left out.
    fn add_items(
        &mut self,
        items: &'static [Item],
        known: &HashSet<ActionId>,
        placed: &mut HashSet<ActionId>,
    ) {
        for (index, item) in items.iter().enumerate() {
            match item {
                Item::Action(id) => {
                    if let Some(id) = known.get(*id) {
                        placed.insert(id.clone());
                        self.children.push(Node::Action(id.clone()));
                    }
                }
                Item::Separator => self.children.push(Node::Separator(index)),
                Item::Group(title, items) => {
                    let key = SharedString::from(format!("{} | {title}", self.key));
                    let mut group = GroupNode::new(key, *title);
                    group.add_items(items, known, placed);
                    if group.has_actions() {
                        self.children.push(Node::Group(group));
                    }
                }
            }
        }
        self.normalize_separators();
    }

    fn child_group(&mut self, title: &str) -> &mut GroupNode {
        let position = self
            .children
            .iter()
            .position(|node| matches!(node, Node::Group(group) if group.title == title));
        let index = match position {
            Some(index) => index,
            None => {
                let key = SharedString::from(format!("{} | {title}", self.key));
                self.children
                    .push(Node::Group(GroupNode::new(key, title.to_owned())));
                self.children.len() - 1
            }
        };
        match &mut self.children[index] {
            Node::Group(group) => group,
            Node::Action(_) | Node::Separator(_) => unreachable!("the position is a group's"),
        }
    }
}

/// What a plugin contributed, for the Plugins group.
#[derive(Clone, Debug)]
pub(crate) struct PluginActions {
    pub(crate) name: SharedString,
    pub(crate) actions: Vec<ActionId>,
}

/// The tree's top-level groups and how to label actions.
pub(crate) struct ActionTree {
    roots: Vec<GroupNode>,
    texts: HashMap<ActionId, SharedString>,
    descriptions: HashMap<ActionId, SharedString>,
    icons: HashMap<ActionId, SharedString>,
    paths: HashMap<ActionId, SharedString>,
}

/// One visible row.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) key: RowKey,
    pub(crate) depth: usize,
    pub(crate) text: SharedString,
    pub(crate) matches: Vec<Range<usize>>,
    pub(crate) expandable: bool,
    pub(crate) expanded: bool,
    pub(crate) shortcuts: Vec<Shortcut>,
    pub(crate) modified: bool,
    /// The action's icon (`Presentation.getIcon`); groups show a folder.
    pub(crate) icon: Option<IconKey>,
}

impl Row {
    /// Whether the row is a separator line.
    pub(crate) fn is_separator(&self) -> bool {
        matches!(self.key, RowKey::Separator { .. })
    }
}

/// A row's identity: a group by its path, an action by its group and id
/// (an action can show in several groups).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RowKey {
    Group(SharedString),
    Action {
        group: SharedString,
        id: ActionId,
    },
    /// A separator, by its group and its place in it.
    Separator {
        group: SharedString,
        index: usize,
    },
}

impl RowKey {
    pub(crate) fn action_id(&self) -> Option<&ActionId> {
        match self {
            RowKey::Action { id, .. } => Some(id),
            RowKey::Group(_) | RowKey::Separator { .. } => None,
        }
    }

    /// The row's element id.
    pub(crate) fn element_id(&self) -> SharedString {
        match self {
            RowKey::Group(key) => format!("keymap-group-{key}").into(),
            RowKey::Action { group, id } => format!("keymap-action-{group}/{id}").into(),
            RowKey::Separator { group, index } => {
                format!("keymap-separator-{group}/{index}").into()
            }
        }
    }
}

/// What the tree shows: everything, actions whose text matches a query, or
/// actions with a shortcut starting with a keystroke.
pub(crate) enum TreeFilter<'a> {
    None,
    Text(&'a str),
    Shortcut(&'a Shortcut),
}

impl ActionTree {
    /// The tree of the registered actions and the actions `keymap` binds.
    pub(crate) fn build(keymap: &ResolvedKeymap, plugins: &[PluginActions], cx: &App) -> Self {
        let registry = cx.try_global::<ActionRegistry>();
        let mut texts = HashMap::new();
        let mut descriptions = HashMap::new();
        let mut icons = HashMap::new();
        let mut editor = GroupNode::new(EDITOR_ACTIONS.into(), EDITOR_ACTIONS);
        let mut main_menu = GroupNode::new(MAIN_MENU.into(), MAIN_MENU);
        let mut other = GroupNode::new(OTHER.into(), OTHER);
        let mut placed: HashSet<ActionId> = HashSet::new();

        let mut ids: Vec<ActionId> = Vec::new();
        let mut seen = HashSet::new();
        if let Some(registry) = registry {
            for spec in registry.specs() {
                if seen.insert(spec.id().clone()) {
                    ids.push(spec.id().clone());
                }
                texts.insert(spec.id().clone(), spec.text().clone());
                if let Some(description) = spec.description() {
                    descriptions.insert(spec.id().clone(), description.clone());
                }
                if let Some(icon) = spec.icon() {
                    icons.insert(spec.id().clone(), icon.clone());
                }
            }
        }
        for (id, _) in keymap.entries() {
            if seen.insert(id.clone()) {
                ids.push(id.clone());
            }
        }

        // Main Menu: IntelliJ's groups, for the actions there are; then
        // the actions a menu shows that IntelliJ's groups do not list (a
        // plugin's, added to Tools), under the menu's own path.
        // Only registered actions: an id a keymap binds that nothing
        // registered stays in Other, as before.
        let known: HashSet<ActionId> = texts.keys().cloned().collect();
        main_menu.add_items(groups::MAIN_MENU, &known, &mut placed);
        if let Some(registry) = registry {
            for id in &ids {
                if placed.contains(id) {
                    continue;
                }
                let Some(path) = registry.group_path(id).filter(|path| !path.is_empty()) else {
                    continue;
                };
                let mut group = &mut main_menu;
                for title in path {
                    group = group.child_group(title);
                }
                group.children.push(Node::Action(id.clone()));
                placed.insert(id.clone());
            }
        }
        sort_main_menu(&mut main_menu);

        // Editor Actions: the editor's own actions, by id
        // (`createEditorActionsGroup` sorts them).
        let mut editor_ids: Vec<&ActionId> = ids
            .iter()
            .filter(|id| !placed.contains(*id) && id.as_str().starts_with("Editor"))
            .collect();
        editor_ids.sort();
        for id in editor_ids {
            editor.children.push(Node::Action(id.clone()));
            placed.insert(id.clone());
        }

        // Plugins: a group per plugin, by name.
        let mut plugins_group = GroupNode::new(PLUGINS.into(), PLUGINS);
        let mut plugins: Vec<&PluginActions> = plugins.iter().collect();
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        for plugin in plugins {
            let mut actions = plugin.actions.clone();
            actions.sort_by_key(|id| text_of(&texts, id).to_lowercase());
            let group = plugins_group.child_group(&plugin.name);
            for id in actions {
                placed.insert(id.clone());
                group.children.push(Node::Action(id));
            }
        }

        // Other: everything else, by text.
        let mut rest: Vec<&ActionId> = ids.iter().filter(|id| !placed.contains(*id)).collect();
        rest.sort_by_key(|id| text_of(&texts, id).to_lowercase());
        other
            .children
            .extend(rest.into_iter().map(|id| Node::Action(id.clone())));

        let roots = vec![editor, main_menu, plugins_group, other];
        let mut paths = HashMap::new();
        for root in &roots {
            collect_paths(root, &mut paths);
        }
        Self {
            roots,
            texts,
            descriptions,
            icons,
            paths,
        }
    }

    /// The text an action shows: its template text where the main menu
    /// overrides it, else its spec's, else its id
    /// (`ActionsTreeUtil.getTemplatePresentation`).
    pub(crate) fn text(&self, id: &str) -> SharedString {
        if let Some(text) = groups::template_text(id) {
            return text.into();
        }
        self.texts
            .get(id)
            .cloned()
            .unwrap_or_else(|| SharedString::from(id.to_owned()))
    }

    /// The icon before an action's text: its spec's, else IntelliJ's.
    pub(crate) fn icon(&self, id: &str) -> Option<IconKey> {
        self.icons
            .get(id)
            .and_then(|name| IconKey::from_name(name))
            .or_else(|| groups::template_icon(id))
    }

    /// The path of the first group showing `id`, `"Main Menu | Navigate"`.
    pub(crate) fn group_path(&self, id: &str) -> Option<&SharedString> {
        self.paths.get(id)
    }

    /// Every action, in tree order, once.
    pub(crate) fn action_ids(&self) -> Vec<ActionId> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for root in &self.roots {
            collect_actions(root, &mut seen, &mut out);
        }
        out
    }

    /// Every group key, for Expand All.
    pub(crate) fn group_keys(&self) -> Vec<SharedString> {
        let mut out = Vec::new();
        for root in &self.roots {
            collect_groups(root, &mut out);
        }
        out
    }

    /// Whether `id` passes `filter`.
    pub(crate) fn matches(
        &self,
        id: &ActionId,
        keymap: &ResolvedKeymap,
        filter: &TreeFilter<'_>,
    ) -> bool {
        match filter {
            TreeFilter::None => true,
            TreeFilter::Text(query) => {
                let text = self.text(id).to_lowercase();
                text.contains(query)
                    || id.as_str().to_lowercase().contains(query)
                    || self
                        .descriptions
                        .get(id.as_str())
                        .is_some_and(|d| d.to_lowercase().contains(query))
            }
            TreeFilter::Shortcut(prefix) => keymap
                .shortcuts(id)
                .iter()
                .any(|shortcut| shortcut.starts_with(prefix)),
        }
    }

    /// The rows shown: under `filter` every group with a match is open and
    /// empty groups are gone; without one, the groups in `expanded`.
    pub(crate) fn rows(
        &self,
        keymap: &ResolvedKeymap,
        parent: Option<&ResolvedKeymap>,
        expanded: &HashSet<SharedString>,
        filter: &TreeFilter<'_>,
    ) -> Vec<Row> {
        let mut rows = Vec::new();
        let context = RowContext {
            tree: self,
            keymap,
            parent,
            expanded,
            filter,
        };
        for root in &self.roots {
            context.push_group(root, 0, &mut rows);
        }
        rows
    }
}

struct RowContext<'a> {
    tree: &'a ActionTree,
    keymap: &'a ResolvedKeymap,
    parent: Option<&'a ResolvedKeymap>,
    expanded: &'a HashSet<SharedString>,
    filter: &'a TreeFilter<'a>,
}

impl RowContext<'_> {
    fn filtering(&self) -> bool {
        !matches!(self.filter, TreeFilter::None)
    }

    fn modified(&self, id: &str) -> bool {
        // `ActionsTree.isShortcutCustomized`: differs from the parent.
        self.parent
            .is_some_and(|parent| parent.shortcuts(id) != self.keymap.shortcuts(id))
    }

    /// Adds the group's row and, when open, its children's. Returns whether
    /// anything under it matched and whether anything under it is modified.
    fn push_group(&self, group: &GroupNode, depth: usize, rows: &mut Vec<Row>) -> (bool, bool) {
        let at = rows.len();
        let open = self.filtering() || self.expanded.contains(&group.key);
        let mut children = Vec::new();
        let mut any = false;
        let mut modified = false;
        for child in &group.children {
            match child {
                Node::Group(sub) => {
                    let (sub_any, sub_modified) = self.push_group(sub, depth + 1, &mut children);
                    any |= sub_any;
                    modified |= sub_modified;
                }
                // Separators show in the whole tree only: a filtered one
                // lists matches (`ActionsTreeUtil.actionMatchesFilter`).
                Node::Separator(_) if self.filtering() => {}
                Node::Separator(index) => children.push(Row {
                    key: RowKey::Separator {
                        group: group.key.clone(),
                        index: *index,
                    },
                    depth: depth + 1,
                    text: SharedString::default(),
                    matches: Vec::new(),
                    expandable: false,
                    expanded: false,
                    shortcuts: Vec::new(),
                    modified: false,
                    icon: None,
                }),
                Node::Action(id) => {
                    let action_modified = self.modified(id);
                    modified |= action_modified;
                    if !self.tree.matches(id, self.keymap, self.filter) {
                        continue;
                    }
                    any = true;
                    let text = self.tree.text(id);
                    let matches = match self.filter {
                        TreeFilter::Text(query) => text
                            .to_lowercase()
                            .find(query)
                            .map(|start| std::iter::once(start..start + query.len()).collect())
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    children.push(Row {
                        key: RowKey::Action {
                            group: group.key.clone(),
                            id: id.clone(),
                        },
                        depth: depth + 1,
                        text,
                        matches,
                        expandable: false,
                        expanded: false,
                        shortcuts: self.keymap.shortcuts(id).to_vec(),
                        modified: action_modified,
                        icon: self.tree.icon(id),
                    });
                }
            }
        }
        if self.filtering() && !any {
            return (false, modified);
        }
        rows.insert(
            at,
            Row {
                key: RowKey::Group(group.key.clone()),
                depth,
                text: group.title.clone(),
                matches: Vec::new(),
                expandable: !group.children.is_empty(),
                expanded: open && !group.children.is_empty(),
                shortcuts: Vec::new(),
                modified,
                icon: None,
            },
        );
        if open {
            rows.extend(children);
        }
        (any, modified)
    }
}

fn text_of(texts: &HashMap<ActionId, SharedString>, id: &ActionId) -> String {
    texts
        .get(id)
        .map(|text| text.to_string())
        .unwrap_or_else(|| id.to_string())
}

fn sort_main_menu(main_menu: &mut GroupNode) {
    let rank = |node: &Node| match node {
        Node::Group(group) => (
            MAIN_MENU_ORDER
                .iter()
                .position(|title| *title == group.title.as_ref())
                .unwrap_or(MAIN_MENU_ORDER.len()),
            group.title.clone(),
        ),
        Node::Action(_) | Node::Separator(_) => (usize::MAX, SharedString::default()),
    };
    main_menu.children.sort_by_key(rank);
}

fn collect_paths(group: &GroupNode, paths: &mut HashMap<ActionId, SharedString>) {
    for child in &group.children {
        match child {
            Node::Group(sub) => collect_paths(sub, paths),
            Node::Action(id) => {
                paths.entry(id.clone()).or_insert_with(|| group.key.clone());
            }
            Node::Separator(_) => {}
        }
    }
}

fn collect_actions(group: &GroupNode, seen: &mut HashSet<ActionId>, out: &mut Vec<ActionId>) {
    for child in &group.children {
        match child {
            Node::Group(sub) => collect_actions(sub, seen, out),
            Node::Action(id) => {
                if seen.insert(id.clone()) {
                    out.push(id.clone());
                }
            }
            Node::Separator(_) => {}
        }
    }
}

fn collect_groups(group: &GroupNode, out: &mut Vec<SharedString>) {
    out.push(group.key.clone());
    for child in &group.children {
        if let Node::Group(sub) = child {
            collect_groups(sub, out);
        }
    }
}

/// The shortcuts of a row as one line of text, for tests and accessibility.
pub(crate) fn shortcuts_text(shortcuts: &[Shortcut]) -> SharedString {
    shortcuts
        .iter()
        .map(display_shortcut)
        .collect::<Vec<_>>()
        .join(", ")
        .into()
}
