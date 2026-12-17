//! [`ProblemsView`]: the Problems tool window's "File" tab.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::ops::Range;
use std::path::Path;

use actions::RunAction;
use editor::{FileEditor, FileEditorEvent};
use gpui_kit::base::input::{DiagnosticSeverity, RopeExt as _};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, App, Context, ElementId, Entity, EntityId, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Subscription, WeakEntity, Window, div,
};
use ij_assets::{IconKey, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{
    ActionButton, HeaderTab, LazyTree, ToolWindowHeader, TreeDelegate, TreeEvent, TreeNode,
    TreeState,
};

use crate::empty_text;

/// The key context of the Problems view.
const KEY_CONTEXT: &str = "ProblemsView";

/// "Open Files with Single Click": selecting a problem moves the caret.
pub const AUTOSCROLL_TO_SOURCE: &str = "ProblemsView.AutoscrollToSource";

/// One problem of the file: a diagnostic the editor shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    severity: DiagnosticSeverity,
    message: SharedString,
    range: Range<usize>,
    line: usize,
    column: usize,
}

impl Problem {
    /// The severity.
    pub fn severity(&self) -> DiagnosticSeverity {
        self.severity
    }

    /// The message.
    pub fn message(&self) -> &SharedString {
        &self.message
    }

    /// The byte range in the file.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The one-based line.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The one-based column.
    pub fn column(&self) -> usize {
        self.column
    }
}

/// `ProblemsViewNodeComparator` with "Sort By Severity": errors first.
fn severity_rank(severity: DiagnosticSeverity) -> u8 {
    match severity {
        DiagnosticSeverity::Error => 0,
        DiagnosticSeverity::Warning => 1,
        DiagnosticSeverity::Info => 2,
        DiagnosticSeverity::Hint => 3,
    }
}

/// The icon of a severity (`HighlightDisplayLevel` icons in the New UI): an
/// information-level diagnostic is a weak warning, as the editor's
/// inspection widget counts it.
fn severity_icon(severity: DiagnosticSeverity) -> IconKey {
    match severity {
        DiagnosticSeverity::Error => icons::status::ERROR,
        DiagnosticSeverity::Warning => icons::status::WARNING,
        DiagnosticSeverity::Info => icons::status::WARNING_OUTLINE,
        DiagnosticSeverity::Hint => icons::status::INFO_OUTLINE,
    }
}

/// `problems.view.file.problems`.
fn problem_count_text(count: usize) -> String {
    if count == 1 {
        "1 problem".to_owned()
    } else {
        format!("{count} problems")
    }
}

/// A node of the Problems tree: the file, or one problem by its severity,
/// message and occurrence, so it survives edits that only move it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProblemNodeId(SharedString);

impl From<ProblemNodeId> for ElementId {
    fn from(id: ProblemNodeId) -> Self {
        ElementId::from(id.0)
    }
}

/// The file and its problems.
#[derive(Clone, Debug)]
struct FileProblems {
    root: ProblemNodeId,
    name: SharedString,
    location: Option<String>,
    icon: IconKey,
    /// Sorted by severity, then position.
    problems: Vec<(ProblemNodeId, Problem)>,
}

/// Supplies the Problems tree: the file as the root, its problems below.
pub struct ProblemsTree {
    file: Option<FileProblems>,
}

impl ProblemsTree {
    /// The problems shown, in display order.
    pub fn problems(&self) -> impl Iterator<Item = (&ProblemNodeId, &Problem)> {
        self.file
            .iter()
            .flat_map(|file| file.problems.iter().map(|(id, problem)| (id, problem)))
    }

    /// The problem behind `node`.
    pub fn problem(&self, node: &ProblemNodeId) -> Option<&Problem> {
        self.problems()
            .find(|(id, _)| *id == node)
            .map(|(_, problem)| problem)
    }

    /// The file node.
    pub fn root(&self) -> Option<&ProblemNodeId> {
        self.file.as_ref().map(|file| &file.root)
    }

    /// How many problems the file has.
    pub fn count(&self) -> usize {
        self.file.as_ref().map_or(0, |file| file.problems.len())
    }
}

impl TreeDelegate for ProblemsTree {
    type NodeId = ProblemNodeId;

    fn roots(&self, _: &App) -> Vec<ProblemNodeId> {
        match &self.file {
            Some(file) if !file.problems.is_empty() => vec![file.root.clone()],
            _ => Vec::new(),
        }
    }

    fn children(&self, node: &ProblemNodeId, _: &App) -> Vec<ProblemNodeId> {
        match &self.file {
            Some(file) if file.root == *node => {
                file.problems.iter().map(|(id, _)| id.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn is_expandable(&self, node: &ProblemNodeId, _: &App) -> bool {
        self.root() == Some(node)
    }

    fn node(&self, node: &ProblemNodeId, _: &App) -> TreeNode {
        let Some(file) = &self.file else {
            return TreeNode::new("");
        };
        if file.root == *node {
            // `FileNode.update`: the name, its folder, and the count.
            let mut secondary = String::new();
            if let Some(location) = &file.location {
                secondary.push(' ');
                secondary.push_str(location);
                secondary.push_str("  ");
            }
            secondary.push_str(&problem_count_text(file.problems.len()));
            return TreeNode::new(file.name.clone())
                .icon(file.icon)
                .secondary(secondary);
        }
        match self.problem(node) {
            // `ProblemNode.update`: the message and " :line".
            Some(problem) => TreeNode::new(problem.message.clone())
                .icon(severity_icon(problem.severity))
                .secondary(format!(":{}", problem.line)),
            None => TreeNode::new(""),
        }
    }
}

/// The editor the view follows.
struct Followed {
    id: EntityId,
    editor: WeakEntity<FileEditor>,
    _subscriptions: Vec<Subscription>,
}

/// The Problems tool window's "File" tab (`HighlightingPanel`): the
/// diagnostics of the active editor's file under the file node.
///
/// - The list follows the editor's diagnostics, sorted by severity then
///   position. Each row shows the severity icon, the message and the line.
/// - The tab title carries the count; with none, "No problems in <file>",
///   and without a file, "Open file in editor to see problems".
/// - Enter or a double click moves the editor's caret to the problem and
///   focuses the editor; "Open Files with Single Click" also moves it on
///   selection.
/// - The left toolbar has Expand All and Collapse All.
pub struct ProblemsView {
    tree: Entity<TreeState<ProblemsTree>>,
    followed: Option<Followed>,
    signature: Option<u64>,
    navigate_on_select: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ProblemsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.read(cx).focus_handle().clone()
    }
}

impl ProblemsView {
    /// An empty view; [`Self::set_editor`] gives it a file.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(ProblemsTree { file: None }, cx));
        let subscriptions = vec![cx.subscribe_in(&tree, window, Self::on_tree_event)];
        Self {
            tree,
            followed: None,
            signature: None,
            navigate_on_select: false,
            _subscriptions: subscriptions,
        }
    }

    /// The tree's state: expansion, selection and speed search.
    pub fn tree(&self) -> &Entity<TreeState<ProblemsTree>> {
        &self.tree
    }

    /// The editor whose problems are shown, if it is still open.
    pub fn editor(&self) -> Option<Entity<FileEditor>> {
        self.followed
            .as_ref()
            .and_then(|followed| followed.editor.upgrade())
    }

    /// How many problems are shown: the number in the tab title.
    pub fn count(&self, cx: &App) -> usize {
        self.tree.read(cx).delegate().count()
    }

    /// What the view says when it shows no problem, if it shows none.
    pub fn empty_text(&self, cx: &App) -> Option<SharedString> {
        let tree = self.tree.read(cx).delegate();
        match &tree.file {
            None => Some("Open file in editor to see problems".into()),
            Some(file) if file.problems.is_empty() => {
                Some(format!("No problems in {}", file.name).into())
            }
            Some(_) => None,
        }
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
                cx.subscribe(&editor, |this, _, event: &FileEditorEvent, cx| {
                    if matches!(
                        event,
                        FileEditorEvent::ProblemsChanged { .. } | FileEditorEvent::Loaded
                    ) {
                        this.sync(cx);
                    }
                }),
                // Messages can change while the counts stay the same.
                cx.observe(&state, |this, _, cx| this.sync(cx)),
            ];
            Followed {
                id: editor.entity_id(),
                editor: editor.downgrade(),
                _subscriptions: subscriptions,
            }
        });
        self.signature = None;
        self.sync(cx);
    }

    /// Reads the editor's diagnostics again; nothing changes when they are
    /// the same.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let file = self
            .editor()
            .map(|editor| read_problems(editor.read(cx), cx));
        let signature = file.as_ref().map(|file| {
            let mut hasher = DefaultHasher::new();
            file.root.hash(&mut hasher);
            for (id, problem) in &file.problems {
                id.hash(&mut hasher);
                problem.range.hash(&mut hasher);
            }
            hasher.finish()
        });
        if signature == self.signature && signature.is_some() {
            return;
        }
        self.signature = signature;
        let expand = file.as_ref().map(|file| file.root.clone());
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().file = file;
            tree.refresh(cx);
            if let Some(root) = expand {
                tree.expand(&root, cx);
            }
        });
        cx.notify();
    }

    /// Whether selecting a problem moves the caret ("Open Files with Single
    /// Click").
    pub fn navigates_on_select(&self) -> bool {
        self.navigate_on_select
    }

    /// Turns "Open Files with Single Click" on or off.
    pub fn set_navigate_on_select(&mut self, on: bool, cx: &mut Context<Self>) {
        self.navigate_on_select = on;
        cx.notify();
    }

    /// Moves the editor's caret to the problem `node`, focusing the editor
    /// with `focus`.
    pub fn navigate(
        &mut self,
        node: &ProblemNodeId,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor() else {
            return;
        };
        let Some(offset) = self
            .tree
            .read(cx)
            .delegate()
            .problem(node)
            .map(|problem| problem.range.start)
        else {
            return;
        };
        editor.update(cx, |editor, cx| editor.select(offset..offset, cx));
        if focus {
            let handle = editor.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// Expands the file node.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            if let Some(root) = tree.delegate().root().cloned() {
                tree.expand(&root, cx);
            }
        });
    }

    /// Collapses the file node.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            if let Some(root) = tree.delegate().root().cloned() {
                tree.collapse(&root, cx);
            }
        });
    }

    fn on_tree_event(
        &mut self,
        tree: &Entity<TreeState<ProblemsTree>>,
        event: &TreeEvent<ProblemNodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::Activated(node) => self.navigate(node, true, window, cx),
            TreeEvent::SelectionChanged if self.navigate_on_select => {
                let selection = tree.read(cx).selection().to_vec();
                if let [node] = selection.as_slice() {
                    self.navigate(node, false, window, cx);
                }
            }
            _ => {}
        }
    }

    fn on_run_action(&mut self, action: &RunAction, _: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            AUTOSCROLL_TO_SOURCE => {
                let on = !self.navigate_on_select;
                self.set_navigate_on_select(on, cx);
            }
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            _ => cx.propagate(),
        }
    }

    fn header(&self, active: bool, cx: &mut Context<Self>) -> ToolWindowHeader {
        let focus = self.tree.read(cx).focus_handle().clone();
        let count = self.count(cx);
        // `ProblemsViewPanel.getName`: the tab name, then the count.
        let tab = if count > 0 {
            format!("File  {count}")
        } else {
            "File".to_owned()
        };
        let options_focus = focus.clone();
        let hide_focus = focus.clone();
        let navigate = self.navigate_on_select;
        ToolWindowHeader::new("problems-header", "Problems")
            .active(active)
            .tab(HeaderTab::new("problems-tab-file", tab).selected(true))
            .options_menu(move |menu, _, _| options_menu(menu, options_focus.clone(), navigate))
            .action(
                ActionButton::new("problems-hide", icons::general::HIDE)
                    .action("HideActiveWindow")
                    .tooltip("Hide")
                    .on_click(move |_, window, cx| window.focus(&hide_focus, cx)),
            )
    }

    /// The vertical toolbar left of the tree
    /// (`ProblemsView.ToolWindow.Toolbar`).
    fn toolbar(&self, empty: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let focus = self.tree.read(cx).focus_handle().clone();
        let insets = cx.ij_tokens().tool_window().vertical_toolbar_insets();
        let button = |id: &'static str, icon, action: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .action(action)
                .disabled(empty)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(button(
                "problems-expand-all",
                icons::general::EXPAND_ALL,
                "ExpandAll",
            ))
            .child(button(
                "problems-collapse-all",
                icons::general::COLLAPSE_ALL,
                "CollapseAll",
            ))
            .into_any_element()
    }
}

/// The Options (⋮) menu (`ProblemsView.ToolWindow.SecondaryActions`).
fn options_menu(menu: PopupMenu, focus: FocusHandle, navigate: bool) -> PopupMenu {
    menu.action_context(focus).menu_with_check(
        "Open Files with Single Click",
        navigate,
        RunAction::new(AUTOSCROLL_TO_SOURCE).boxed_clone(),
    )
}

/// The problems the editor shows: errors, warnings and weak warnings
/// (hints are not problems, as the inspection widget does not count them).
fn read_problems(editor: &FileEditor, cx: &App) -> FileProblems {
    let name = editor.title();
    let key = editor
        .path()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let root = ProblemNodeId(key.clone().into());
    let location = editor
        .path()
        .and_then(Path::parent)
        .map(project::location_text);
    let state = editor.editor_state().read(cx);
    let text = state.text();
    let mut problems: Vec<Problem> = state
        .diagnostics()
        .map(|set| {
            set.iter()
                .filter(|entry| entry.severity != DiagnosticSeverity::Hint)
                .map(|entry| {
                    let position = text.offset_to_position(entry.range.start);
                    Problem {
                        severity: entry.severity,
                        message: entry.message.clone(),
                        range: entry.range.clone(),
                        line: position.line as usize + 1,
                        column: position.character as usize + 1,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    problems.sort_by_key(|problem| (severity_rank(problem.severity), problem.range.start));
    let mut seen = std::collections::HashMap::<(u8, SharedString), usize>::new();
    let problems = problems
        .into_iter()
        .map(|problem| {
            let occurrence = seen
                .entry((severity_rank(problem.severity), problem.message.clone()))
                .or_default();
            let id = ProblemNodeId(
                format!(
                    "{key}#{}:{}:{occurrence}",
                    severity_rank(problem.severity),
                    problem.message
                )
                .into(),
            );
            *occurrence += 1;
            (id, problem)
        })
        .collect();
    FileProblems {
        root,
        name: name.clone(),
        location,
        icon: project::file_icon(&name),
        problems,
    }
}

impl Render for ProblemsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.tree.read(cx).focus_handle().clone();
        let active = focus.contains_focused(window, cx);
        let empty = self.empty_text(cx);
        let header = self.header(active, cx);
        let toolbar = self.toolbar(empty.is_some(), cx);
        div()
            .id("problems-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(toolbar)
                    .child(
                        div()
                            .id("problems-tree")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(LazyTree::new(&self.tree))
                            .when_some(empty, |this, text| this.child(empty_text(text, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_like_intellij() {
        assert_eq!(problem_count_text(1), "1 problem");
        assert_eq!(problem_count_text(3), "3 problems");
    }

    #[test]
    fn errors_sort_before_warnings() {
        assert!(
            severity_rank(DiagnosticSeverity::Error) < severity_rank(DiagnosticSeverity::Warning)
        );
        assert!(
            severity_rank(DiagnosticSeverity::Warning) < severity_rank(DiagnosticSeverity::Info)
        );
    }
}
