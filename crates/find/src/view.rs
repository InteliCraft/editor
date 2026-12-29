//! The Find tool window (`UsageViewContentManagerImpl`, `UsageViewImpl`):
//! one closable tab per search, each a usage tree with a vertical toolbar
//! on its left and a preview of the selected usage on its right.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use actions::RunAction;
use editor::{FileEditor, UsageQuery};
use futures::StreamExt as _;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Render,
    SharedString, Subscription, Task, Window, div, relative,
};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{
    ActionButton, HeaderTab, LazyTree, Separator, TOOL_WINDOW_GROUP, ToolWindowHeader, TreeEvent,
    TreeState,
};

use crate::search::{FindModel, search_text};
use crate::tree::{Grouping, UsageNode, UsageTree};
use crate::usage::{Usage, usages_from_locations};

/// The id of the Find tool window (`ToolWindowId.FIND`).
pub const FIND_TOOL_WINDOW: &str = "Find";

/// What a tab searched for, so Rerun can search again.
#[derive(Clone)]
pub enum UsageSource {
    /// Find Usages of a symbol.
    References(UsageQuery),
    /// Find in Files.
    Text(FindModel),
    /// A fixed list, as Show Usages hands over.
    Fixed,
}

/// What a [`UsageView`] tells its tool window.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageViewEvent {
    /// The usages changed.
    Updated,
    /// Do Refactor or Cancel of a refactoring preview: close the tab.
    Close,
}

/// One tab of the Find tool window.
pub struct UsageView {
    id: u64,
    title: SharedString,
    root: PathBuf,
    source: UsageSource,
    tree: Entity<TreeState<UsageTree>>,
    preview: Option<(PathBuf, Entity<FileEditor>)>,
    searching: bool,
    _search: Task<()>,
    cancel: Arc<AtomicBool>,
    /// A refactoring preview's edit and command name, applied by Do Refactor.
    refactoring: Option<(lsp_types::WorkspaceEdit, SharedString)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<UsageViewEvent> for UsageView {}

fn quoted(text: &str) -> String {
    format!("'{text}'")
}

impl UsageView {
    /// A tab for `source`, searching at once.
    pub fn new(
        id: u64,
        root: PathBuf,
        source: UsageSource,
        usages: Vec<Usage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (title, target, label, noun) = match &source {
            UsageSource::References(query) => {
                let symbol = query.symbol().clone();
                let scope = if query.file_only() {
                    "Current File"
                } else {
                    "Project Files"
                };
                (
                    SharedString::from(format!("{symbol} in {scope}")),
                    Some(symbol),
                    SharedString::from(format!("Usages in {scope}")),
                    "result",
                )
            }
            UsageSource::Text(model) => (
                SharedString::from(format!("Occurrences of {}", quoted(model.query()))),
                None,
                SharedString::from(format!(
                    "Occurrences of {} in {}",
                    quoted(model.query()),
                    model.scope().presentable(&root)
                )),
                "result",
            ),
            UsageSource::Fixed => (
                SharedString::from("Usages"),
                None,
                SharedString::from("Usages in Project Files"),
                "result",
            ),
        };
        let tree =
            cx.new(|cx| TreeState::new(UsageTree::new(root.clone(), target, label, noun), cx));
        let subscriptions = vec![cx.subscribe_in(&tree, window, Self::on_tree_event)];
        let mut this = Self {
            id,
            title,
            root,
            source,
            tree,
            preview: None,
            searching: false,
            _search: Task::ready(()),
            cancel: Arc::new(AtomicBool::new(false)),
            refactoring: None,
            _subscriptions: subscriptions,
        };
        if matches!(this.source, UsageSource::Fixed) {
            this.set_usages(usages, window, cx);
        } else {
            this.rerun(window, cx);
        }
        this
    }

    /// A tab for usages already found, such as Show Usages hands over:
    /// the usages of `symbol`, which Rerun searches again with `query`.
    pub fn with_usages(
        id: u64,
        root: PathBuf,
        symbol: SharedString,
        query: Option<UsageQuery>,
        usages: Vec<Usage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(id, root, UsageSource::Fixed, Vec::new(), window, cx);
        if let Some(query) = query {
            this.source = UsageSource::References(query);
        }
        this.title = format!("{symbol} in Project Files").into();
        this.tree.update(cx, |tree, cx| {
            *tree.delegate_mut() = UsageTree::new(
                this.root.clone(),
                Some(symbol),
                "Usages in Project Files",
                "result",
            );
            tree.refresh(cx);
        });
        this.set_usages(usages, window, cx);
        this
    }

    /// The tab's title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The usage tree.
    pub fn tree(&self) -> &Entity<TreeState<UsageTree>> {
        &self.tree
    }

    /// The usages found so far.
    pub fn usages(&self, cx: &App) -> Rc<Vec<Usage>> {
        self.tree.read(cx).delegate().usages().clone()
    }

    /// Whether the search is still running.
    pub fn is_searching(&self) -> bool {
        self.searching
    }

    /// The file the preview shows.
    pub fn preview_path(&self) -> Option<&Path> {
        self.preview.as_ref().map(|(path, _)| path.as_path())
    }

    /// Rerun (`UsageViewImpl.refreshUsages`): search again.
    pub fn rerun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        match self.source.clone() {
            UsageSource::References(query) => {
                let request = query.service().references(
                    query.document(),
                    query.position(),
                    query.include_declaration(),
                );
                self.searching = true;
                self._search = cx.spawn_in(window, async move |this, cx| {
                    let locations = request.await.unwrap_or_default();
                    let _ = this.update_in(cx, |this, window, cx| {
                        let mut usages = usages_from_locations(locations, cx);
                        if query.file_only() {
                            usages.retain(|usage| usage.path() == query.path());
                        }
                        this.searching = false;
                        this.set_usages(usages, window, cx);
                    });
                });
            }
            UsageSource::Text(model) => {
                let buffers = open_buffers(cx);
                let root = self.root.clone();
                let cancel = self.cancel.clone();
                let (sender, mut receiver) = futures::channel::mpsc::unbounded::<Vec<Usage>>();
                cx.background_executor()
                    .spawn(async move {
                        let result = search_text(&root, &model, &buffers, &cancel, |batch| {
                            sender.unbounded_send(batch).is_ok()
                        });
                        if let Err(error) = result {
                            log::debug!("find in files: {error:#}");
                        }
                    })
                    .detach();
                self.searching = true;
                self.set_usages(Vec::new(), window, cx);
                self._search = cx.spawn_in(window, async move |this, cx| {
                    while let Some(batch) = receiver.next().await {
                        let updated = this.update_in(cx, |this, window, cx| {
                            let mut usages = this.usages(cx).as_ref().clone();
                            usages.extend(batch);
                            this.set_usages(usages, window, cx);
                        });
                        if updated.is_err() {
                            return;
                        }
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.searching = false;
                        cx.notify();
                    });
                });
            }
            UsageSource::Fixed => {}
        }
        cx.notify();
    }

    fn set_usages(&mut self, usages: Vec<Usage>, window: &mut Window, cx: &mut Context<Self>) {
        let first = usages.first().cloned();
        let had_selection = !self.tree.read(cx).selection().is_empty();
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().set_usages(Rc::new(usages));
            tree.refresh(cx);
        });
        self.expand_all(cx);
        if !had_selection && let Some(first) = first {
            self.tree
                .update(cx, |tree, cx| tree.select(&UsageTree::node_of(&first), cx));
            self.show_preview(&first, window, cx);
        }
        cx.emit(UsageViewEvent::Updated);
        cx.notify();
    }

    /// Expand All.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            // Expanding reveals children; repeat until nothing new opens.
            loop {
                let closed: Vec<UsageNode> = tree
                    .visible_nodes()
                    .filter(|node| !matches!(node, UsageNode::Usage(_) | UsageNode::Target))
                    .filter(|node| !tree.is_expanded(node))
                    .cloned()
                    .collect();
                if closed.is_empty() || tree.delegate().usages().is_empty() {
                    break;
                }
                for node in &closed {
                    tree.expand(node, cx);
                }
            }
        });
    }

    /// Collapse All.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            let open: Vec<UsageNode> = tree
                .visible_nodes()
                .filter(|node| tree.is_expanded(node))
                .cloned()
                .collect();
            for node in open.iter().rev() {
                tree.collapse(node, cx);
            }
        });
    }

    /// The selected usage.
    pub fn selected_usage(&self, cx: &App) -> Option<Usage> {
        let tree = self.tree.read(cx);
        let node = tree.lead()?;
        tree.delegate().usage(node).cloned()
    }

    fn on_tree_event(
        &mut self,
        _: &Entity<TreeState<UsageTree>>,
        event: &TreeEvent<UsageNode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::SelectionChanged => {
                if let Some(usage) = self.selected_usage(cx) {
                    self.show_preview(&usage, window, cx);
                }
            }
            TreeEvent::Activated(node) => {
                let usage = self.tree.read(cx).delegate().usage(node).cloned();
                if let Some(usage) = usage {
                    open_usage(&usage, window, cx);
                }
            }
            _ => {}
        }
    }

    fn show_preview(&mut self, usage: &Usage, window: &mut Window, cx: &mut Context<Self>) {
        let path = usage.path().to_path_buf();
        let editor = match &self.preview {
            Some((shown, editor)) if *shown == path => editor.clone(),
            _ => {
                let editor = cx.new(|cx| FileEditor::open(path.clone(), window, cx));
                self.preview = Some((path, editor.clone()));
                editor
            }
        };
        let position = usage.start();
        editor.update(cx, |editor, cx| editor.navigate_to_position(position, cx));
        cx.notify();
    }

    /// Next or Previous Occurrence (Ctrl+Alt+Down/Up): selects the next
    /// usage, wrapping, and opens it.
    pub fn go_to_occurrence(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let usages = self.usages(cx);
        if usages.is_empty() {
            return;
        }
        let current = self.selected_usage(cx);
        let index = current
            .and_then(|current| usages.iter().position(|usage| *usage == current))
            .map(|index| {
                if forward {
                    (index + 1) % usages.len()
                } else {
                    (index + usages.len() - 1) % usages.len()
                }
            })
            .unwrap_or(0);
        let usage = usages[index].clone();
        let ancestors = self.tree.read(cx).delegate().ancestors(&usage);
        self.tree.update(cx, |tree, cx| {
            for node in &ancestors {
                tree.expand(node, cx);
            }
            tree.select(&UsageTree::node_of(&usage), cx);
        });
        open_usage(&usage, window, cx);
    }

    /// The tree as text, as Export to Text File writes it.
    pub fn export_text(&self, cx: &App) -> String {
        let tree = self.tree.read(cx);
        let delegate = tree.delegate();
        let mut out = String::new();
        fn visit(
            delegate: &UsageTree,
            nodes: Vec<UsageNode>,
            depth: usize,
            out: &mut String,
            cx: &App,
        ) {
            use ij_ui::TreeDelegate as _;
            for node in nodes {
                let shown = delegate.node(&node, cx);
                out.push_str(&"  ".repeat(depth));
                if let Some(usage) = delegate.usage(&node) {
                    out.push_str(&format!("{}  {}", usage.line() + 1, usage.code()));
                } else {
                    out.push_str(shown.label());
                    if let Some(count) = shown.secondary_text() {
                        out.push_str(&format!("  ({count})"));
                    }
                }
                out.push('\n');
                let children = delegate.children(&node, cx);
                visit(delegate, children, depth + 1, out, cx);
            }
        }
        use ij_ui::TreeDelegate as _;
        visit(delegate, delegate.roots(cx), 0, &mut out, cx);
        out
    }

    fn set_grouping(&mut self, grouping: Grouping, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_usage(cx);
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().set_grouping(grouping);
            tree.refresh(cx);
        });
        self.expand_all(cx);
        if let Some(usage) = selected {
            self.tree
                .update(cx, |tree, cx| tree.select(&UsageTree::node_of(&usage), cx));
        }
        let _ = window;
        cx.notify();
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        let mut grouping = self.tree.read(cx).delegate().grouping();
        match action.id().as_str() {
            "Rerun" => self.rerun(window, cx),
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            "NextOccurence" => self.go_to_occurrence(true, window, cx),
            "PreviousOccurence" => self.go_to_occurrence(false, window, cx),
            "ExportToTextFile" => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.export_text(cx)))
            }
            "UsageGrouping.Module" => {
                grouping.module = !grouping.module;
                self.set_grouping(grouping, window, cx);
            }
            "UsageGrouping.Directory" => {
                grouping.directory = !grouping.directory;
                self.set_grouping(grouping, window, cx);
            }
            _ => cx.propagate(),
        }
    }

    /// The vertical toolbar on the tab's left (`UsageViewImpl.createActionsToolbar`).
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focus = self.tree.read(cx).focus_handle().clone();
        let empty = self.tree.read(cx).delegate().usages().is_empty();
        let button = |id: &'static str, icon, action: &'static str, tooltip: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .tooltip(tooltip)
                .action(action)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let grouping = self.tree.read(cx).delegate().grouping();
        let menu_focus = focus.clone();
        let tokens = *cx.ij_tokens().find();
        div()
            .flex()
            .flex_col()
            .items_center()
            .flex_none()
            .w(ij_px(tokens.find_window_toolbar_width(), cx))
            .pt(ij_px(
                cx.ij_tokens().tool_window().header_toolbar_insets().top,
                cx,
            ))
            .gap(ij_px(2, cx))
            // `UsageViewImpl.createActions`' order: Rerun, the occurrence
            // navigation, then the view options and the tree.
            .child(button("find-rerun", icons::run::RERUN, "Rerun", "Rerun"))
            .child(
                button(
                    "find-previous",
                    icons::general::UP,
                    "PreviousOccurence",
                    "Previous Occurrence",
                )
                .disabled(empty),
            )
            .child(
                button(
                    "find-next",
                    icons::general::DOWN,
                    "NextOccurence",
                    "Next Occurrence",
                )
                .disabled(empty),
            )
            .child(Separator::horizontal())
            .child(
                ActionButton::new("find-group-by", icons::general::SHOW)
                    .tooltip("View Options")
                    .popup_menu(move |menu, _, _| group_menu(menu, menu_focus.clone(), grouping)),
            )
            .child(
                button(
                    "find-expand-all",
                    icons::general::EXPAND_ALL,
                    "ExpandAll",
                    "Expand All",
                )
                .disabled(empty),
            )
            .child(
                button(
                    "find-collapse-all",
                    icons::general::COLLAPSE_ALL,
                    "CollapseAll",
                    "Collapse All",
                )
                .disabled(empty),
            )
            .child(Separator::horizontal())
            .child(
                button(
                    "find-export",
                    icons::general::EXPORT,
                    "ExportToTextFile",
                    "Export to Text File",
                )
                .disabled(empty),
            )
    }
}

/// View Options › Group By.
fn group_menu(menu: PopupMenu, focus: FocusHandle, grouping: Grouping) -> PopupMenu {
    let run = |id: &'static str| RunAction::new(id).boxed_clone();
    menu.action_context(focus)
        .label("Group By")
        .menu_with_check("Module", grouping.module, run("UsageGrouping.Module"))
        .menu_with_check(
            "Directory",
            grouping.directory,
            run("UsageGrouping.Directory"),
        )
}

/// Opens `usage` in an editor tab, as Enter or a double click on a usage
/// does (`UsageInfo2UsageAdapter.navigate`).
pub(crate) fn open_usage(usage: &Usage, window: &mut Window, cx: &mut App) {
    let to = usage.place();
    window.defer(cx, move |window, cx| {
        editor::navigate(None, &to, window, cx);
    });
}

/// The text of every open editor with unsaved changes, which Find in Files
/// searches instead of the disk.
pub(crate) fn open_buffers(cx: &App) -> HashMap<PathBuf, String> {
    editor::open_editors(cx)
        .into_iter()
        .filter(|editor| editor.read(cx).is_dirty())
        .filter_map(|editor| {
            let editor = editor.read(cx);
            Some((
                editor.path()?.to_path_buf(),
                editor.editor_state().read(cx).text().to_string(),
            ))
        })
        .collect()
}

impl UsageView {
    /// Make this tab a refactoring preview: the tree lists what `edit`
    /// changes, and Do Refactor applies it as the command `label`.
    pub fn set_refactoring(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        label: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.title = format!("Refactoring Preview: {label}").into();
        self.refactoring = Some((edit, label));
        cx.notify();
    }

    /// Whether the tab is a refactoring preview.
    pub fn is_refactoring_preview(&self) -> bool {
        self.refactoring.is_some()
    }

    /// Do Refactor: apply the previewed edit and close the tab.
    pub fn do_refactor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((edit, label)) = self.refactoring.take() {
            editor::apply_workspace_edit(edit, label, window, cx).detach_and_log_err(cx);
        }
        cx.emit(UsageViewEvent::Close);
    }

    /// IntelliJ's refactoring preview buttons under the usage tree
    /// (`UsageViewImpl.addPerformOperationAction`).
    fn refactoring_buttons(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        self.refactoring.as_ref()?;
        let gap = ij_px(cx.ij_tokens().vcs().commit_button_gap(), cx);
        let inset = ij_px(cx.ij_tokens().vcs().dialog_gap(), cx);
        let this = cx.entity().downgrade();
        let cancel = this.clone();
        Some(
            div()
                .flex()
                .flex_row()
                .gap(gap)
                .p(inset)
                .child(
                    ij_ui::PushButton::new("do-refactor", "Do Refactor")
                        .default_button(true)
                        .on_click(move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.do_refactor(window, cx));
                        }),
                )
                .child(
                    ij_ui::PushButton::new("cancel-refactor", "Cancel").on_click(
                        move |_, _, cx| {
                            let _ = cancel.update(cx, |this, cx| {
                                this.refactoring = None;
                                cx.emit(UsageViewEvent::Close);
                            });
                        },
                    ),
                )
                .into_any_element(),
        )
    }
}

impl Render for UsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let proportion = cx.ij_tokens().find().find_window_tree_proportion();
        let background = cx.ij_tokens().tool_window().background();
        let separator = cx.ij_tokens().separator().color();
        let buttons = self.refactoring_buttons(cx);
        div()
            .id(SharedString::from(format!("usage-view-{}", self.id)))
            .on_action(cx.listener(Self::on_run_action))
            .flex()
            .flex_row()
            .size_full()
            .min_h_0()
            .bg(background)
            .child(self.toolbar(cx))
            .child(
                div()
                    .id("usage-tree")
                    .relative()
                    .h_full()
                    .w(relative(proportion))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(LazyTree::new(&self.tree)))
                    .children(buttons),
            )
            .child(div().h_full().w(ij_px(1, cx)).bg(separator))
            .child(
                div()
                    .id("usage-preview")
                    .relative()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .children(self.preview.as_ref().map(|(_, editor)| editor.clone())),
            )
    }
}

/// The Find tool window: its tabs, one per search.
pub struct FindToolWindow {
    root: PathBuf,
    tabs: Vec<Entity<UsageView>>,
    selected: Option<u64>,
    next_id: u64,
    focus: FocusHandle,
}

/// What the Find tool window tells its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum FindToolWindowEvent {
    /// The last tab closed: the tool window hides.
    Empty,
}

impl EventEmitter<FindToolWindowEvent> for FindToolWindow {}

impl FindToolWindow {
    /// An empty Find tool window for the project at `root`.
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            root,
            tabs: Vec::new(),
            selected: None,
            next_id: 1,
            focus: cx.focus_handle(),
        }
    }

    /// The project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The tabs, in order.
    pub fn tabs(&self) -> &[Entity<UsageView>] {
        &self.tabs
    }

    /// The selected tab.
    pub fn selected_tab(&self, cx: &App) -> Option<Entity<UsageView>> {
        let selected = self.selected?;
        self.tabs
            .iter()
            .find(|tab| tab.read(cx).id == selected)
            .cloned()
    }

    /// Adds a tab searching `source` and selects it.
    pub fn add_search(
        &mut self,
        source: UsageSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<UsageView> {
        let id = self.take_id();
        let root = self.root.clone();
        let view = cx.new(|cx| UsageView::new(id, root, source, Vec::new(), window, cx));
        self.add_tab(view.clone(), cx);
        view
    }

    /// Searches `source` in the selected tab's place, as Find in Files does
    /// without "Open results in new tab"; adds a tab when none is
    /// selected or the selected one previews a refactoring.
    pub fn replace_search(
        &mut self,
        source: UsageSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<UsageView> {
        let reusable = self
            .selected_tab(cx)
            .filter(|tab| !tab.read(cx).is_refactoring_preview());
        let Some(old) = reusable else {
            return self.add_search(source, window, cx);
        };
        let old_id = old.read(cx).id;
        let id = self.take_id();
        let root = self.root.clone();
        let view = cx.new(|cx| UsageView::new(id, root, source, Vec::new(), window, cx));
        self.add_tab(view.clone(), cx);
        // In the old tab's place.
        if let Some(index) = self.tabs.iter().position(|tab| tab.read(cx).id == old_id) {
            let new = self.tabs.pop().expect("the tab just added");
            self.tabs[index] = new;
        }
        cx.notify();
        view
    }

    /// Adds a tab with the usages of `symbol` found already.
    pub fn add_usages(
        &mut self,
        symbol: SharedString,
        query: Option<UsageQuery>,
        usages: Vec<Usage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<UsageView> {
        let id = self.take_id();
        let root = self.root.clone();
        let view = cx.new(|cx| UsageView::with_usages(id, root, symbol, query, usages, window, cx));
        self.add_tab(view.clone(), cx);
        view
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn add_tab(&mut self, view: Entity<UsageView>, cx: &mut Context<Self>) {
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&view, |this, view, event, cx| {
            if *event == UsageViewEvent::Close {
                let id = view.read(cx).id;
                this.close_tab(id, cx);
            }
        })
        .detach();
        self.selected = Some(view.read(cx).id);
        self.tabs.push(view);
        cx.notify();
    }

    /// Closes the tab `id`.
    pub fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.read(cx).id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.selected == Some(id) {
            self.selected = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map(|tab| tab.read(cx).id);
        }
        if self.tabs.is_empty() {
            cx.emit(FindToolWindowEvent::Empty);
        }
        cx.notify();
    }

    fn header(&self, active: bool, cx: &mut Context<Self>) -> ToolWindowHeader {
        let mut header = ToolWindowHeader::new("find-header", "Find").active(active);
        for tab in &self.tabs {
            let id = tab.read(cx).id;
            let title = tab.read(cx).title.clone();
            let entity = cx.weak_entity();
            let close = cx.weak_entity();
            header = header.tab(
                HeaderTab::new(SharedString::from(format!("find-tab-{id}")), title)
                    .selected(self.selected == Some(id))
                    .on_click(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.selected = Some(id);
                            cx.notify();
                        });
                    })
                    .on_close(move |_, _, cx| {
                        let _ = close.update(cx, |this, cx| this.close_tab(id, cx));
                    }),
            );
        }
        header.action(
            ActionButton::new("find-hide", icons::general::HIDE)
                .tooltip("Hide")
                .action("HideActiveWindow"),
        )
    }
}

impl Focusable for FindToolWindow {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.selected_tab(cx) {
            Some(tab) => tab.read(cx).tree.read(cx).focus_handle().clone(),
            None => self.focus.clone(),
        }
    }
}

impl Render for FindToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.focus.contains_focused(window, cx)
            || self.tabs.iter().any(|tab| {
                tab.read(cx)
                    .tree
                    .read(cx)
                    .focus_handle()
                    .contains_focused(window, cx)
            });
        let header = self.header(active, cx);
        let content = self.selected_tab(cx);
        div()
            .id("find-tool-window")
            .group(TOOL_WINDOW_GROUP)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.ij_tokens().tool_window().background())
            .child(header)
            .child(div().flex_1().min_h_0().children(content))
    }
}

/// The tab activation helper for tests: the selected tab's id.
impl UsageView {
    /// The tab's id within its tool window.
    pub fn id(&self) -> u64 {
        self.id
    }
}
