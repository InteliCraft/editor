//! [`StructureView`]: the Structure tool window.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use actions::RunAction;
use editor::{FileEditor, FileEditorEvent, LoadState};
use gpui_kit::base::actions::Confirm;
use gpui_kit::base::input::{InputEvent, Rope, RopeExt as _};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, App, Context, ElementId, Entity, EntityId, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Subscription, Task, WeakEntity, Window, div,
};
use ij_assets::{IconKey, icons};
use ij_ui::{
    ActionButton, LazyTree, ToolWindowHeader, TreeDelegate, TreeEvent, TreeNode, TreeState,
};
use lang_api::lsp_types::{self, DocumentSymbol, DocumentSymbolResponse, SymbolKind};
use lang_api::{Capability, DocumentId, ServiceRegistry, SharedLanguageService};

use crate::empty_text;

/// The key context of the Structure view.
const KEY_CONTEXT: &str = "StructureView";

/// How long the view waits after an edit before asking for the symbols
/// again, as IntelliJ rebuilds the structure after typing settles.
const REFRESH_DELAY: Duration = Duration::from_millis(300);

/// The Options menu's "Sort › Alphabetically" and the header's sort
/// toggle.
pub const SORT_ALPHABETICALLY: &str = "StructureView.SortAlphabetically";
/// "Navigate with Single Click": selecting a symbol moves the caret.
pub const AUTOSCROLL_TO_SOURCE: &str = "StructureView.AutoscrollToSource";
/// "Always Select Opened Element": the caret selects its symbol.
pub const AUTOSCROLL_FROM_SOURCE: &str = "StructureView.AutoscrollFromSource";

/// Finds the language service that answers document symbols for an editor.
pub type ServiceLookup = Rc<dyn Fn(&FileEditor, &App) -> Option<SharedLanguageService>>;

/// The best service of the editor's language in the [`ServiceRegistry`].
fn registry_lookup(editor: &FileEditor, cx: &App) -> Option<SharedLanguageService> {
    let language = editor.language()?;
    ServiceRegistry::try_global(cx)?.best(language.id(), Capability::DocumentSymbols)
}

/// A node of the Structure tree: the file, or a symbol by its path of names
/// from the file, so it survives a refresh that keeps the symbol.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StructureNodeId(SharedString);

impl StructureNodeId {
    fn file(key: &str) -> Self {
        Self(key.to_owned().into())
    }

    fn child(&self, name: &str, duplicate: usize) -> Self {
        if duplicate == 0 {
            Self(format!("{}/{name}", self.0).into())
        } else {
            Self(format!("{}/{name}~{duplicate}", self.0).into())
        }
    }
}

impl From<StructureNodeId> for ElementId {
    fn from(id: StructureNodeId) -> Self {
        ElementId::from(id.0)
    }
}

/// A symbol as the service reported it, with byte offsets.
#[derive(Clone, Debug)]
struct RawSymbol {
    name: String,
    detail: Option<String>,
    kind: SymbolKind,
    range: Range<usize>,
    target: usize,
    children: Vec<RawSymbol>,
}

#[derive(Clone, Debug)]
struct Symbol {
    name: SharedString,
    detail: Option<SharedString>,
    kind: SymbolKind,
    range: Range<usize>,
    target: usize,
    parent: Option<StructureNodeId>,
    children: Vec<StructureNodeId>,
}

/// The symbols of one file.
#[derive(Clone, Debug)]
struct Outline {
    root: StructureNodeId,
    name: SharedString,
    icon: IconKey,
    symbols: HashMap<StructureNodeId, Symbol>,
    /// Top-level symbols, in source order.
    top: Vec<StructureNodeId>,
}

impl Outline {
    /// The innermost symbol whose range holds `offset`.
    fn symbol_at(&self, offset: usize) -> Option<StructureNodeId> {
        let mut found = None;
        let mut level = &self.top;
        while let Some(id) = level.iter().find(|id| {
            let range = &self.symbols[*id].range;
            range.start <= offset && offset < range.end
        }) {
            found = Some(id.clone());
            level = &self.symbols[id].children;
        }
        found
    }
}

/// Supplies the Structure tree: the file as the root, its symbols below in
/// source order or sorted by name.
pub struct StructureTree {
    outline: Option<Outline>,
    sorted: bool,
}

impl StructureTree {
    fn new() -> Self {
        Self {
            outline: None,
            sorted: false,
        }
    }

    /// Whether the tree shows any symbol.
    pub fn is_empty(&self) -> bool {
        self.outline
            .as_ref()
            .is_none_or(|outline| outline.top.is_empty())
    }

    /// The byte offset a node navigates to: the start of the symbol's name.
    pub fn target(&self, node: &StructureNodeId) -> Option<usize> {
        let outline = self.outline.as_ref()?;
        outline.symbols.get(node).map(|symbol| symbol.target)
    }

    /// The file node, when a file is shown.
    pub fn root(&self) -> Option<&StructureNodeId> {
        self.outline.as_ref().map(|outline| &outline.root)
    }

    fn ordered(&self, ids: &[StructureNodeId]) -> Vec<StructureNodeId> {
        let mut ids = ids.to_vec();
        if self.sorted
            && let Some(outline) = &self.outline
        {
            // `AlphaComparator`: names, ignoring case; the sort is stable,
            // so equal names keep source order.
            ids.sort_by_cached_key(|id| outline.symbols[id].name.to_lowercase());
        }
        ids
    }

    /// The ancestors of `node`, outermost first, the file included.
    fn ancestors(&self, node: &StructureNodeId) -> Vec<StructureNodeId> {
        let Some(outline) = &self.outline else {
            return Vec::new();
        };
        let mut chain = Vec::new();
        let mut parent = outline
            .symbols
            .get(node)
            .and_then(|symbol| symbol.parent.clone());
        while let Some(id) = parent {
            parent = outline.symbols[&id].parent.clone();
            chain.push(id);
        }
        chain.push(outline.root.clone());
        chain.reverse();
        chain
    }
}

impl TreeDelegate for StructureTree {
    type NodeId = StructureNodeId;

    fn roots(&self, _: &App) -> Vec<StructureNodeId> {
        match &self.outline {
            Some(outline) if !outline.top.is_empty() => vec![outline.root.clone()],
            _ => Vec::new(),
        }
    }

    fn children(&self, node: &StructureNodeId, _: &App) -> Vec<StructureNodeId> {
        let Some(outline) = &self.outline else {
            return Vec::new();
        };
        if *node == outline.root {
            return self.ordered(&outline.top);
        }
        outline
            .symbols
            .get(node)
            .map(|symbol| self.ordered(&symbol.children))
            .unwrap_or_default()
    }

    fn is_expandable(&self, node: &StructureNodeId, _: &App) -> bool {
        let Some(outline) = &self.outline else {
            return false;
        };
        if *node == outline.root {
            return !outline.top.is_empty();
        }
        outline
            .symbols
            .get(node)
            .is_some_and(|symbol| !symbol.children.is_empty())
    }

    fn node(&self, node: &StructureNodeId, _: &App) -> TreeNode {
        let Some(outline) = &self.outline else {
            return TreeNode::new("");
        };
        if *node == outline.root {
            return TreeNode::new(outline.name.clone()).icon(outline.icon);
        }
        let Some(symbol) = outline.symbols.get(node) else {
            return TreeNode::new("");
        };
        let mut tree_node = TreeNode::new(symbol.name.clone()).icon(symbol_icon(symbol.kind));
        if let Some(detail) = &symbol.detail {
            tree_node = tree_node.secondary(detail.clone());
        }
        tree_node
    }
}

/// The New UI node icon of a symbol kind (`AllIcons.Nodes`).
pub(crate) fn symbol_icon(kind: SymbolKind) -> IconKey {
    use icons::nodes;
    match kind {
        SymbolKind::FILE => icons::file_types::TEXT,
        SymbolKind::MODULE => nodes::MODULE,
        SymbolKind::NAMESPACE | SymbolKind::PACKAGE => nodes::PACKAGE,
        SymbolKind::CLASS | SymbolKind::STRUCT | SymbolKind::OBJECT => nodes::CLASS,
        SymbolKind::METHOD => nodes::METHOD,
        SymbolKind::PROPERTY | SymbolKind::KEY => nodes::PROPERTY,
        SymbolKind::FIELD | SymbolKind::ENUM_MEMBER | SymbolKind::EVENT => nodes::FIELD,
        SymbolKind::CONSTRUCTOR => nodes::CONSTRUCTOR,
        SymbolKind::ENUM => nodes::ENUM,
        SymbolKind::INTERFACE => nodes::INTERFACE,
        SymbolKind::FUNCTION | SymbolKind::OPERATOR => nodes::FUNCTION,
        SymbolKind::VARIABLE => nodes::VARIABLE,
        SymbolKind::CONSTANT
        | SymbolKind::STRING
        | SymbolKind::NUMBER
        | SymbolKind::BOOLEAN
        | SymbolKind::NULL => nodes::CONSTANT,
        SymbolKind::ARRAY => nodes::DATA_COLUMN,
        SymbolKind::TYPE_PARAMETER => nodes::TYPE,
        _ => nodes::UNKNOWN,
    }
}

/// The byte offset of an LSP (UTF-16) position in `text`, clamped.
fn lsp_offset(text: &Rope, position: lsp_types::Position) -> usize {
    let row = position.line as usize;
    if row >= text.lines_len() {
        return text.len();
    }
    let start = text.line_start_offset(row);
    let line = text.slice_line(row).to_string();
    let wanted = position.character as usize;
    let mut units = 0;
    for (ix, ch) in line.char_indices() {
        if units >= wanted {
            return start + ix;
        }
        units += ch.len_utf16();
    }
    start + line.len()
}

fn raw_range(text: &Rope, range: lsp_types::Range) -> Range<usize> {
    let start = lsp_offset(text, range.start);
    start..lsp_offset(text, range.end).max(start)
}

fn raw_nested(symbol: DocumentSymbol, text: &Rope) -> RawSymbol {
    let detail = symbol.detail.filter(|detail| !detail.is_empty());
    RawSymbol {
        name: symbol.name,
        detail,
        kind: symbol.kind,
        range: raw_range(text, symbol.range),
        target: lsp_offset(text, symbol.selection_range.start),
        children: symbol
            .children
            .unwrap_or_default()
            .into_iter()
            .map(|child| raw_nested(child, text))
            .collect(),
    }
}

/// Nests flat symbols by range containment.
fn nest_flat(mut flat: Vec<RawSymbol>) -> Vec<RawSymbol> {
    flat.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    fn attach(stack: &mut Vec<RawSymbol>, roots: &mut Vec<RawSymbol>) {
        let done = stack.pop().expect("a symbol to attach");
        match stack.last_mut() {
            Some(parent) => parent.children.push(done),
            None => roots.push(done),
        }
    }
    let mut roots = Vec::new();
    let mut stack: Vec<RawSymbol> = Vec::new();
    for symbol in flat {
        while stack
            .last()
            .is_some_and(|open| symbol.range.start >= open.range.end)
        {
            attach(&mut stack, &mut roots);
        }
        stack.push(symbol);
    }
    while !stack.is_empty() {
        attach(&mut stack, &mut roots);
    }
    roots
}

fn raw_symbols(response: Option<DocumentSymbolResponse>, text: &Rope) -> Vec<RawSymbol> {
    match response {
        None => Vec::new(),
        Some(DocumentSymbolResponse::Nested(symbols)) => symbols
            .into_iter()
            .map(|symbol| raw_nested(symbol, text))
            .collect(),
        Some(DocumentSymbolResponse::Flat(symbols)) => nest_flat(
            symbols
                .into_iter()
                .map(|symbol| {
                    let range = raw_range(text, symbol.location.range);
                    RawSymbol {
                        name: symbol.name,
                        detail: None,
                        kind: symbol.kind,
                        target: range.start,
                        range,
                        children: Vec::new(),
                    }
                })
                .collect(),
        ),
    }
}

/// Assigns ids to `raw` under `parent`, in source order, and stores them.
fn insert_symbols(
    raw: Vec<RawSymbol>,
    parent_id: &StructureNodeId,
    parent: Option<&StructureNodeId>,
    symbols: &mut HashMap<StructureNodeId, Symbol>,
) -> Vec<StructureNodeId> {
    let mut raw = raw;
    raw.sort_by_key(|symbol| symbol.range.start);
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut ids = Vec::with_capacity(raw.len());
    for symbol in raw {
        let duplicate = seen.entry(symbol.name.clone()).or_default();
        let id = parent_id.child(&symbol.name, *duplicate);
        *duplicate += 1;
        let children = insert_symbols(symbol.children, &id, Some(&id), symbols);
        symbols.insert(
            id.clone(),
            Symbol {
                name: symbol.name.into(),
                detail: symbol.detail.map(Into::into),
                kind: symbol.kind,
                range: symbol.range,
                target: symbol.target,
                parent: parent.cloned(),
                children,
            },
        );
        ids.push(id);
    }
    ids
}

/// The editor the view follows.
struct Followed {
    id: EntityId,
    editor: WeakEntity<FileEditor>,
    _subscriptions: Vec<Subscription>,
}

/// The Structure tool window (`StructureViewComponent`): the document
/// symbols of the active editor's file as a tree under the file.
///
/// - The symbols come from the best language service answering document
///   symbols; they refresh when the file loads, a moment after edits, and
///   when its problems change. A file without one shows "Nothing to show".
/// - The file and its top-level symbols start expanded; expansion and
///   selection survive refreshes.
/// - Enter or a double click moves the editor's caret to the symbol and
///   focuses the editor; with "Navigate with Single Click" (on by default)
///   selecting a symbol moves the caret too.
/// - With "Always Select Opened Element" the symbol under the caret is
///   selected as the caret moves.
/// - The header has Sort Alphabetically, Expand All, Collapse All, the
///   Options menu and Hide.
pub struct StructureView {
    tree: Entity<TreeState<StructureTree>>,
    followed: Option<Followed>,
    lookup: ServiceLookup,
    navigate_on_select: bool,
    follow_caret: bool,
    /// The node the caret selected, whose selection must not navigate.
    selected_from_source: Option<StructureNodeId>,
    /// Bumped by every request; an older answer is dropped.
    revision: u64,
    fetch: Task<()>,
    /// The pending [`Self::refresh_soon`].
    debounce: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for StructureView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.read(cx).focus_handle().clone()
    }
}

impl StructureView {
    /// An empty view; [`Self::set_editor`] gives it a file.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(StructureTree::new(), cx));
        let subscriptions = vec![
            cx.subscribe_in(&tree, window, Self::on_tree_event),
            cx.observe_global::<ServiceRegistry>(|this, cx| this.refresh(cx)),
        ];
        Self {
            tree,
            followed: None,
            lookup: Rc::new(registry_lookup),
            navigate_on_select: true,
            follow_caret: false,
            selected_from_source: None,
            revision: 0,
            fetch: Task::ready(()),
            debounce: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// Replaces how the view finds the language service of an editor. The
    /// default asks the [`ServiceRegistry`].
    pub fn set_service_lookup(
        &mut self,
        lookup: impl Fn(&FileEditor, &App) -> Option<SharedLanguageService> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.lookup = Rc::new(lookup);
        self.refresh(cx);
    }

    /// The tree's state: expansion, selection and speed search.
    pub fn tree(&self) -> &Entity<TreeState<StructureTree>> {
        &self.tree
    }

    /// The editor whose file is shown, if it is still open.
    pub fn editor(&self) -> Option<Entity<FileEditor>> {
        self.followed
            .as_ref()
            .and_then(|followed| followed.editor.upgrade())
    }

    /// Follows `editor`, or shows nothing for `None`.
    pub fn set_editor(&mut self, editor: Option<Entity<FileEditor>>, cx: &mut Context<Self>) {
        let id = editor.as_ref().map(Entity::entity_id);
        if id == self.followed.as_ref().map(|followed| followed.id) {
            return;
        }
        self.followed = editor.map(|editor| {
            let state = editor.read(cx).editor_state().clone();
            let subscriptions = vec![
                cx.subscribe(
                    &editor,
                    |this, _, event: &FileEditorEvent, cx| match event {
                        FileEditorEvent::Loaded => this.refresh(cx),
                        FileEditorEvent::Saved | FileEditorEvent::ProblemsChanged { .. } => {
                            this.refresh_soon(cx)
                        }
                        FileEditorEvent::CaretMoved { .. } => this.select_from_caret(cx),
                        _ => {}
                    },
                ),
                cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.refresh_soon(cx);
                    }
                }),
            ];
            Followed {
                id: editor.entity_id(),
                editor: editor.downgrade(),
                _subscriptions: subscriptions,
            }
        });
        self.refresh(cx);
    }

    /// Asks for the symbols again now.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.debounce = Task::ready(());
        self.revision += 1;
        let revision = self.revision;
        let Some(editor) = self.editor() else {
            self.fetch = Task::ready(());
            self.show(None, cx);
            return;
        };
        let editor = editor.read(cx);
        if *editor.load_state() == LoadState::Loading {
            // `Loaded` asks again.
            return;
        }
        let service = (self.lookup)(editor, cx);
        let document = editor
            .path()
            .and_then(|path| DocumentId::from_path(path).ok());
        // Without a language server, or when it gives no symbols, the
        // grammar's `outline.scm` does.
        let outline = editor
            .outline_symbols(cx)
            .map(DocumentSymbolResponse::Nested);
        let Some(path) = editor.path() else {
            self.fetch = Task::ready(());
            self.show(None, cx);
            return;
        };
        let key = path.to_string_lossy().into_owned();
        let name = editor.title();
        let icon = project::file_icon(&name);
        let text = editor.editor_state().read(cx).text().clone();
        let (Some(service), Some(document)) = (service, document) else {
            self.fetch = Task::ready(());
            let outline = outline.map(|response| {
                let root = StructureNodeId::file(&key);
                let mut symbols = HashMap::new();
                let top = insert_symbols(
                    raw_symbols(Some(response), &text),
                    &root,
                    None,
                    &mut symbols,
                );
                Outline {
                    root,
                    name,
                    icon,
                    symbols,
                    top,
                }
            });
            self.show(outline, cx);
            return;
        };
        let request = service.document_symbols(&document);
        self.fetch = cx.spawn(async move |this, cx| {
            let response = request.await;
            this.update(cx, |this, cx| {
                if this.revision != revision {
                    return;
                }
                let has_symbols = |response: &Option<DocumentSymbolResponse>| match response {
                    Some(DocumentSymbolResponse::Nested(symbols)) => !symbols.is_empty(),
                    Some(DocumentSymbolResponse::Flat(symbols)) => !symbols.is_empty(),
                    None => false,
                };
                let response = match response {
                    Ok(response) if !has_symbols(&response) && outline.is_some() => Ok(outline),
                    Err(_) if outline.is_some() => Ok(outline),
                    other => other,
                };
                match response {
                    Ok(response) => {
                        let root = StructureNodeId::file(&key);
                        let mut symbols = HashMap::new();
                        let top =
                            insert_symbols(raw_symbols(response, &text), &root, None, &mut symbols);
                        let outline = Outline {
                            root,
                            name,
                            icon,
                            symbols,
                            top,
                        };
                        this.show(Some(outline), cx);
                    }
                    // Keep what is shown: the next edit asks again.
                    Err(error) => log::debug!("document symbols failed: {error:#}"),
                }
            })
            .ok();
        });
    }

    /// Asks for the symbols again once changes settle, as after an edit.
    ///
    /// An answer already on its way still shows meanwhile; each new call
    /// restarts the wait.
    pub fn refresh_soon(&mut self, cx: &mut Context<Self>) {
        self.debounce = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            this.update(cx, |this, cx| this.refresh(cx)).ok();
        });
    }

    fn show(&mut self, outline: Option<Outline>, cx: &mut Context<Self>) {
        let fresh = outline.as_ref().map(|outline| {
            let mut expand = vec![outline.root.clone()];
            expand.extend(outline.top.iter().cloned());
            expand
        });
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().outline = outline;
            tree.refresh(cx);
            // A file seen for the first time opens two levels, as
            // `StructureViewComponent` expands to depth 2.
            if let Some(expand) = fresh
                && !tree.is_expanded(&expand[0])
            {
                for node in &expand {
                    tree.expand(node, cx);
                }
            }
        });
        self.select_from_caret(cx);
        cx.notify();
    }

    /// Whether symbols are sorted by name rather than kept in source order.
    pub fn is_sorted_alphabetically(&self, cx: &App) -> bool {
        self.tree.read(cx).delegate().sorted
    }

    /// Sorts symbols by name, or back in source order.
    pub fn set_sorted_alphabetically(&mut self, sorted: bool, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().sorted = sorted;
            tree.refresh(cx);
        });
        cx.notify();
    }

    /// Whether selecting a symbol moves the caret ("Navigate with Single
    /// Click").
    pub fn navigates_on_select(&self) -> bool {
        self.navigate_on_select
    }

    /// Turns "Navigate with Single Click" on or off.
    pub fn set_navigate_on_select(&mut self, on: bool, cx: &mut Context<Self>) {
        self.navigate_on_select = on;
        cx.notify();
    }

    /// Whether the caret selects its symbol ("Always Select Opened
    /// Element").
    pub fn follows_caret(&self) -> bool {
        self.follow_caret
    }

    /// Turns "Always Select Opened Element" on or off.
    pub fn set_follow_caret(&mut self, on: bool, cx: &mut Context<Self>) {
        self.follow_caret = on;
        if on {
            self.select_from_caret(cx);
        }
        cx.notify();
    }

    /// Expands every symbol.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            loop {
                let collapsed: Vec<StructureNodeId> = tree
                    .visible_nodes()
                    .filter(|node| {
                        !tree.is_expanded(node) && tree.delegate().is_expandable(node, cx)
                    })
                    .cloned()
                    .collect();
                if collapsed.is_empty() {
                    break;
                }
                for node in &collapsed {
                    tree.expand(node, cx);
                }
            }
        });
    }

    /// Collapses every symbol; the file stays open.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            let root = tree.delegate().root().cloned();
            let expanded: Vec<StructureNodeId> = tree
                .visible_nodes()
                .filter(|node| tree.is_expanded(node) && Some(*node) != root.as_ref())
                .cloned()
                .collect();
            for node in expanded.iter().rev() {
                tree.collapse(node, cx);
            }
        });
    }

    /// Selects the symbol under the caret when "Always Select Opened
    /// Element" is on.
    fn select_from_caret(&mut self, cx: &mut Context<Self>) {
        if !self.follow_caret {
            return;
        }
        let Some(editor) = self.editor() else {
            return;
        };
        let offset = editor.read(cx).editor_state().read(cx).cursor();
        let target = {
            let tree = self.tree.read(cx);
            tree.delegate()
                .outline
                .as_ref()
                .and_then(|outline| outline.symbol_at(offset))
                .filter(|node| tree.selection() != std::slice::from_ref(node))
        };
        let Some(target) = target else {
            return;
        };
        self.selected_from_source = Some(target.clone());
        self.tree.update(cx, |tree, cx| {
            for ancestor in tree.delegate().ancestors(&target) {
                tree.expand(&ancestor, cx);
            }
            tree.select(&target, cx);
        });
    }

    /// Moves the editor's caret to `node`, focusing the editor with
    /// `focus`.
    pub fn navigate(
        &mut self,
        node: &StructureNodeId,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor() else {
            return;
        };
        let Some(offset) = self.tree.read(cx).delegate().target(node) else {
            return;
        };
        editor.update(cx, |editor, cx| editor.select(offset..offset, cx));
        if focus {
            let handle = editor.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    fn on_tree_event(
        &mut self,
        tree: &Entity<TreeState<StructureTree>>,
        event: &TreeEvent<StructureNodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::Activated(node) => self.navigate(node, true, window, cx),
            TreeEvent::SelectionChanged => {
                let selection = tree.read(cx).selection().to_vec();
                let from_source = self.selected_from_source.take();
                if let [node] = selection.as_slice()
                    && self.navigate_on_select
                    && from_source.as_ref() != Some(node)
                {
                    self.navigate(node, false, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Enter on any symbol navigates, as `EditSource` does in the Structure
    /// view; only the file node still toggles.
    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let lead = self.tree.read(cx).lead().cloned();
        if let Some(node) = lead
            && self.tree.read(cx).delegate().target(&node).is_some()
        {
            self.navigate(&node, true, window, cx);
            cx.stop_propagation();
        }
    }

    fn on_run_action(&mut self, action: &RunAction, _: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            SORT_ALPHABETICALLY => {
                let sorted = !self.is_sorted_alphabetically(cx);
                self.set_sorted_alphabetically(sorted, cx);
            }
            AUTOSCROLL_TO_SOURCE => {
                let on = !self.navigate_on_select;
                self.set_navigate_on_select(on, cx);
            }
            AUTOSCROLL_FROM_SOURCE => {
                let on = !self.follow_caret;
                self.set_follow_caret(on, cx);
            }
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            _ => cx.propagate(),
        }
    }

    fn header(&self, active: bool, empty: bool, cx: &mut Context<Self>) -> ToolWindowHeader {
        let focus = self.tree.read(cx).focus_handle().clone();
        // A header button focuses the tree and then dispatches its action
        // there, as a click in a tool window activates it.
        let button = |id: &'static str, icon, action: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .action(action)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let options_focus = focus.clone();
        let sorted = self.is_sorted_alphabetically(cx);
        let navigate = self.navigate_on_select;
        let follow = self.follow_caret;
        ToolWindowHeader::new("structure-header", "Structure")
            .active(active)
            .action(
                button(
                    "structure-sort-alphabetically",
                    icons::object_browser::SORT_ALPHABETICALLY,
                    SORT_ALPHABETICALLY,
                )
                .tooltip("Sort Alphabetically")
                .selected(sorted),
            )
            .action(
                button(
                    "structure-expand-all",
                    icons::general::EXPAND_ALL,
                    "ExpandAll",
                )
                .disabled(empty),
            )
            .action(
                button(
                    "structure-collapse-all",
                    icons::general::COLLAPSE_ALL,
                    "CollapseAll",
                )
                .disabled(empty),
            )
            .options_menu(move |menu, _, _| {
                options_menu(menu, options_focus.clone(), sorted, navigate, follow)
            })
            .action(
                button("structure-hide", icons::general::HIDE, "HideActiveWindow").tooltip("Hide"),
            )
    }
}

/// The Options (⋮) menu (`StructureViewComponent.getViewActions` and the
/// navigation toggles).
fn options_menu(
    menu: PopupMenu,
    focus: FocusHandle,
    sorted: bool,
    navigate: bool,
    follow: bool,
) -> PopupMenu {
    let run = |id: &'static str| RunAction::new(id).boxed_clone();
    menu.action_context(focus)
        .label("Sort")
        .menu_with_check("Alphabetically", sorted, run(SORT_ALPHABETICALLY))
        .separator()
        .menu_with_check(
            "Navigate with Single Click",
            navigate,
            run(AUTOSCROLL_TO_SOURCE),
        )
        .menu_with_check(
            "Always Select Opened Element",
            follow,
            run(AUTOSCROLL_FROM_SOURCE),
        )
}

impl Render for StructureView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.tree.read(cx).focus_handle().clone();
        let active = focus.contains_focused(window, cx);
        let empty = self.tree.read(cx).delegate().is_empty();
        let header = self.header(active, empty, cx);
        div()
            .id("structure-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("structure-tree")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .capture_action(cx.listener(Self::on_confirm))
                    .child(LazyTree::new(&self.tree))
                    .when(empty, |this| this.child(empty_text("Nothing to show"))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str, range: Range<usize>) -> RawSymbol {
        RawSymbol {
            name: name.to_owned(),
            detail: None,
            kind: SymbolKind::FUNCTION,
            target: range.start,
            range,
            children: Vec::new(),
        }
    }

    #[test]
    fn flat_symbols_nest_by_range() {
        let nested = nest_flat(vec![
            raw("b", 20..30),
            raw("Outer", 0..50),
            raw("a", 5..10),
            raw("after", 60..70),
        ]);
        let names: Vec<_> = nested.iter().map(|symbol| symbol.name.as_str()).collect();
        assert_eq!(names, ["Outer", "after"]);
        let inner: Vec<_> = nested[0]
            .children
            .iter()
            .map(|symbol| symbol.name.as_str())
            .collect();
        assert_eq!(inner, ["a", "b"]);
    }

    #[test]
    fn utf16_positions_become_byte_offsets() {
        let text = Rope::from("ä𝄞x\nfn y");
        assert_eq!(lsp_offset(&text, lsp_types::Position::new(0, 3)), 6);
        assert_eq!(lsp_offset(&text, lsp_types::Position::new(1, 3)), 11);
        assert_eq!(
            lsp_offset(&text, lsp_types::Position::new(9, 0)),
            text.len()
        );
    }

    #[test]
    fn duplicate_names_get_distinct_ids() {
        let root = StructureNodeId::file("/f.rs");
        let mut symbols = HashMap::new();
        let ids = insert_symbols(
            vec![raw("impl Store", 10..20), raw("impl Store", 0..5)],
            &root,
            None,
            &mut symbols,
        );
        assert_eq!(
            ids,
            [
                StructureNodeId("/f.rs/impl Store".into()),
                StructureNodeId("/f.rs/impl Store~1".into())
            ]
        );
        assert_eq!(symbols[&ids[0]].range, 0..5);
    }
}
