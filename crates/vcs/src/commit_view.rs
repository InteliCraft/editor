//! [`CommitView`]: the Commit tool window (`ChangesViewCommitPanel` over
//! `ChangesListView`): a toolbar, the tree of changes with check boxes,
//! then, below the splitter, Amend, the commit message and the Commit
//! buttons.

use std::collections::{BTreeMap, HashSet};

use actions::RunAction;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, IntoElement, MouseButton, Render, SharedString, Subscription, Task,
    Window, div, relative,
};
use ij_assets::{EDITOR_FONT_FAMILY, IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{ActionButton, HeaderTab, RowTextStyle, Separator, ToolWindowHeader};

use crate::git::model::{ChangeKind, FileChange};
use crate::git::read;
use crate::toolbar;
use crate::widgets::{CheckBox, PushButton, balloon};
use crate::{Repository, RepositoryEvent};

/// The key context of the Commit tool window's tree.
pub const KEY_CONTEXT: &str = "ChangesView";

/// What the Commit view asks its owner for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitViewEvent {
    /// Show the diff of a change (double click, Enter, Show Diff).
    ShowDiff(FileChange),
    /// Select the active editor's file in the tree (Select Opened File).
    LocateActiveFile,
}

/// The top-level groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeGroup {
    Conflicts,
    /// "Changes": tracked files.
    Changes,
    /// "Unversioned Files".
    Unversioned,
}

impl ChangeGroup {
    fn of(change: &FileChange) -> Self {
        if change.kind() == ChangeKind::Conflict {
            Self::Conflicts
        } else if change.kind().is_tracked() {
            Self::Changes
        } else {
            Self::Unversioned
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Conflicts => "Merge Conflicts",
            Self::Changes => "Changes",
            Self::Unversioned => "Unversioned Files",
        }
    }
}

/// A node of the changes tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeNode {
    Group(ChangeGroup),
    Dir(ChangeGroup, String),
    File(String),
}

impl ChangeNode {
    fn element_id(&self) -> ElementId {
        let key = match self {
            Self::Group(group) => format!("commit-group-{group:?}"),
            Self::Dir(group, dir) => format!("commit-dir-{group:?}-{dir}"),
            Self::File(path) => format!("commit-file-{path}"),
        };
        ElementId::from(SharedString::from(key))
    }
}

/// Whether a node's box is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Checked,
    Unchecked,
    Partial,
}

/// One visible row of the tree.
#[derive(Clone, Debug)]
pub struct ChangeRow {
    node: ChangeNode,
    depth: usize,
    label: SharedString,
    secondary: Option<SharedString>,
    icon: Option<IconKey>,
    /// The default changelist's name is bold.
    bold: bool,
    style: RowTextStyle,
    conflict: bool,
    expandable: bool,
    check: CheckState,
}

impl ChangeRow {
    pub fn node(&self) -> &ChangeNode {
        &self.node
    }

    pub fn label(&self) -> &SharedString {
        &self.label
    }

    pub fn check(&self) -> CheckState {
        self.check
    }

    pub fn style(&self) -> RowTextStyle {
        self.style
    }
}

/// The tabs of the Commit tool window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommitTab {
    /// The changes and the commit panel.
    #[default]
    Commit,
    /// The shelved changes, shown while there are any.
    Shelf,
}

/// The Commit tool window's content.
pub struct CommitView {
    repository: Entity<Repository>,
    shelf: Entity<crate::ShelfView>,
    tab: CommitTab,
    focus: FocusHandle,
    message: Entity<TextareaState>,
    amend: bool,
    group_by_directory: bool,
    checked: HashSet<String>,
    collapsed: HashSet<ChangeNode>,
    selected: Option<ChangeNode>,
    /// Whether the first row was selected once, as the tree does when it
    /// first fills.
    selected_initially: bool,
    /// The name of the repository's folder: the location of changes at
    /// its root.
    root_name: SharedString,
    rows: Vec<ChangeRow>,
    /// The title of the commit this view started, until it finishes.
    pending_commit: Option<SharedString>,
    merge_review: Option<Task<()>>,
    _amend_load: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CommitViewEvent> for CommitView {}

impl CommitView {
    pub fn new(
        repository: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message = cx.new(|cx| TextareaState::new(window, cx).placeholder("Commit Message"));
        let shelf = cx.new(|cx| crate::ShelfView::new(repository.clone(), cx));
        let subscriptions = vec![
            // "Wrap when typing reaches right margin".
            cx.subscribe_in(
                &message,
                window,
                |_, message, event: &gpui_kit::component::input::InputEvent, window, cx| {
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    let rules = crate::CommitMessageRules::get(cx);
                    let text = message.read(cx).value().to_string();
                    let Some(wrapped) = rules.wrap(&text) else {
                        return;
                    };
                    message.update(cx, |message, cx| {
                        let cursor = message.cursor();
                        message.set_value(wrapped, window, cx);
                        message.set_selected_range(cursor..cursor, cx);
                    });
                },
            ),
            cx.subscribe_in(&repository, window, Self::on_repository_event),
            cx.observe(&shelf, |this, shelf, cx| {
                // The Shelf tab goes away with the last shelved list.
                if shelf.read(cx).lists().is_empty() {
                    this.tab = CommitTab::Commit;
                }
                cx.notify();
            }),
        ];
        let root_name = repository
            .read(cx)
            .root()
            .file_name()
            .map(|name| SharedString::from(name.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let mut this = Self {
            repository,
            shelf,
            tab: CommitTab::Commit,
            focus: cx.focus_handle().tab_stop(true),
            message,
            amend: false,
            // IntelliJ's default grouping is none: files flat under their
            // changelist, each with its folder after the name.
            group_by_directory: false,
            checked: HashSet::new(),
            // Unversioned files start collapsed.
            collapsed: [ChangeNode::Group(ChangeGroup::Unversioned)]
                .into_iter()
                .collect(),
            selected: None,
            selected_initially: false,
            root_name,
            rows: Vec::new(),
            pending_commit: None,
            merge_review: None,
            _amend_load: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.sync_changes(cx);
        this
    }

    /// The Shelf tab's view.
    pub fn shelf_view(&self) -> &Entity<crate::ShelfView> {
        &self.shelf
    }

    /// The tab shown.
    pub fn tab(&self) -> CommitTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: CommitTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// Shelve Silently (Ctrl+Shift+H, the toolbar button): the selected
    /// (or checked) changes, shelved under the change list's name without a
    /// dialog (`ShelveSilentlyAction`). Returns whether anything was
    /// shelved.
    pub fn shelve_silently(&mut self, cx: &mut Context<Self>) -> bool {
        let changes = self.changes_to_shelve(cx);
        if changes.is_empty() {
            return false;
        }
        crate::shelf_view::shelve_now(&self.repository, &changes, "Changes".to_owned(), cx);
        true
    }

    /// The selected changes, else the checked ones.
    fn changes_to_shelve(&self, cx: &App) -> Vec<FileChange> {
        let mut changes = self.selected_changes(cx);
        if changes.is_empty() {
            changes = self
                .repository
                .read(cx)
                .changes()
                .iter()
                .filter(|change| self.checked.contains(change.path()))
                .cloned()
                .collect();
        }
        changes.retain(|change| change.kind() != ChangeKind::Conflict);
        changes
    }

    /// Shelve Changes…: the selected (or checked) changes, named in a
    /// dialog (`ShelveChangesAction`).
    pub fn shelve(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::ShelveDialog>> {
        let changes = self.changes_to_shelve(cx);
        if changes.is_empty() {
            return None;
        }
        // The name starts as the commit message, else the change list's
        // name ("Changes").
        let message = self.message.read(cx).value().to_string();
        let initial = message
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .unwrap_or("Changes")
            .to_owned();
        Some(crate::shelf_view::open_shelve_dialog(
            self.repository.clone(),
            changes,
            initial,
            window,
            cx,
        ))
    }

    /// The visible rows of the tree.
    pub fn rows(&self) -> &[ChangeRow] {
        &self.rows
    }

    /// The paths whose boxes are checked.
    pub fn checked_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.checked.iter().cloned().collect();
        paths.sort();
        paths
    }

    pub fn message_input(&self) -> &Entity<TextareaState> {
        &self.message
    }

    pub fn is_amend(&self) -> bool {
        self.amend
    }

    pub fn is_grouped_by_directory(&self) -> bool {
        self.group_by_directory
    }

    fn on_repository_event(
        &mut self,
        _: &Entity<Repository>,
        event: &RepositoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RepositoryEvent::StatusChanged => self.sync_changes(cx),
            RepositoryEvent::OperationFinished { title, result }
                if self.pending_commit.as_ref() == Some(title) =>
            {
                self.pending_commit = None;
                if result.is_ok() {
                    self.message
                        .update(cx, |message, cx| message.set_value("", window, cx));
                    self.amend = false;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// Follows the repository's changes. Changes start unchecked, as the
    /// non-modal commit's inclusion does until the user picks files;
    /// changes that are gone are forgotten.
    fn sync_changes(&mut self, cx: &mut Context<Self>) {
        let changes = self.repository.read(cx).changes().to_vec();
        let present: HashSet<String> = changes
            .iter()
            .filter(|c| c.kind() != ChangeKind::Conflict)
            .map(|c| c.path().to_owned())
            .collect();
        self.checked.retain(|path| present.contains(path));
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let changes = self.repository.read(cx).changes().to_vec();
        self.rows = build_rows(
            &changes,
            &self.checked,
            &self.collapsed,
            self.group_by_directory,
            &self.root_name,
        );
        if let Some(selected) = &self.selected
            && !self.rows.iter().any(|row| &row.node == selected)
        {
            self.selected = None;
        }
        if !self.selected_initially
            && let Some(first) = self.rows.first()
        {
            self.selected_initially = true;
            self.selected = Some(first.node.clone());
        }
        cx.notify();
    }

    fn changes_under(&self, node: &ChangeNode, cx: &App) -> Vec<FileChange> {
        self.repository
            .read(cx)
            .changes()
            .iter()
            .filter(|change| match node {
                ChangeNode::Group(group) => ChangeGroup::of(change) == *group,
                ChangeNode::Dir(group, dir) => {
                    ChangeGroup::of(change) == *group
                        && (change.dir() == dir || change.dir().starts_with(&format!("{dir}/")))
                }
                ChangeNode::File(path) => change.path() == path,
            })
            .cloned()
            .collect()
    }

    /// The changes of the selected node: a file, or everything under a
    /// folder or group.
    pub fn selected_changes(&self, cx: &App) -> Vec<FileChange> {
        self.selected
            .as_ref()
            .map(|node| self.changes_under(node, cx))
            .unwrap_or_default()
    }

    /// A group of conflicts opens one resolver at a time. Ordinary diffs
    /// are non-modal and can still all be opened together.
    pub(crate) fn show_diffs(&self, cx: &mut Context<Self>) {
        for change in self.selected_changes(cx) {
            let conflict = change.kind() == ChangeKind::Conflict;
            cx.emit(CommitViewEvent::ShowDiff(change));
            if conflict {
                break;
            }
        }
    }

    /// Checks or unchecks `node` and everything under it.
    pub fn set_checked(&mut self, node: &ChangeNode, checked: bool, cx: &mut Context<Self>) {
        for change in self.changes_under(node, cx) {
            if checked && change.kind() != ChangeKind::Conflict {
                self.checked.insert(change.path().to_owned());
            } else {
                self.checked.remove(change.path());
            }
        }
        self.rebuild(cx);
    }

    pub fn select(&mut self, node: ChangeNode, cx: &mut Context<Self>) {
        self.selected = Some(node);
        cx.notify();
    }

    /// The selected node, if any.
    pub fn selected(&self) -> Option<&ChangeNode> {
        self.selected.as_ref()
    }

    /// Selects the change of `path` (relative to the repository root),
    /// expanding its group or folder.
    pub fn select_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(change) = self
            .repository
            .read(cx)
            .changes()
            .iter()
            .find(|change| change.path() == path)
            .cloned()
        else {
            return;
        };
        let group = ChangeGroup::of(&change);
        self.collapsed.remove(&ChangeNode::Group(group));
        self.collapsed
            .remove(&ChangeNode::Dir(group, change.dir().to_owned()));
        self.selected = Some(ChangeNode::File(path.to_owned()));
        self.rebuild(cx);
    }

    pub fn toggle_expanded(&mut self, node: &ChangeNode, cx: &mut Context<Self>) {
        if !self.collapsed.remove(node) {
            self.collapsed.insert(node.clone());
        }
        self.rebuild(cx);
    }

    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.collapsed.clear();
        self.rebuild(cx);
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.collapsed = self
            .rows
            .iter()
            .filter(|row| row.expandable)
            .map(|row| row.node.clone())
            .collect();
        self.rebuild(cx);
    }

    pub fn set_group_by_directory(&mut self, group: bool, cx: &mut Context<Self>) {
        self.group_by_directory = group;
        self.rebuild(cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.repository
            .update(cx, |repository, cx| repository.refresh(cx));
    }

    pub fn focus_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repository.read(cx).is_merging() {
            window.focus(&self.focus, cx);
        } else {
            self.message
                .update(cx, |message, cx| message.focus(window, cx));
        }
    }

    /// Turns Amend on or off. Turning it on with an empty message puts the
    /// last commit's message in (`AmendCommitHandler`).
    pub fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.amend = amend;
        cx.notify();
        if !amend || !self.message.read(cx).value().trim().is_empty() {
            return;
        }
        let root = self.repository.read(cx).root().to_path_buf();
        self._amend_load = cx.spawn_in(window, async move |this, cx| {
            let last = cx
                .background_spawn(async move { read::log(&root, 0, 1) })
                .await
                .ok()
                .and_then(|log| log.into_iter().next());
            if let Some(commit) = last {
                let text = commit.message().trim_end().to_owned();
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.amend && this.message.read(cx).value().trim().is_empty() {
                        this.message
                            .update(cx, |message, cx| message.set_value(text, window, cx));
                    }
                });
            }
        });
    }

    fn review_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.merge_review.is_some() || self.repository.read(cx).running_operation().is_some() {
            return;
        }
        let git = self.repository.read(cx).git().clone();
        self.merge_review = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { crate::git::conflict::StagedMerge::review(&git).await },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.merge_review = None;
                match result {
                    Ok(merge) => {
                        crate::merge_dialog::review(this.repository.clone(), merge, window, cx)
                    }
                    Err(error) => window.push_notification(
                        balloon(
                            "merge-review-error",
                            "Cannot commit merge",
                            Some(format!("{error:#}").into()),
                            true,
                            cx,
                        ),
                        cx,
                    ),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Commits the checked files with the message; with `push`, pushes
    /// after a successful commit. Problems are reported in a balloon. A
    /// message that breaks the commit message inspections of Settings ›
    /// Commit asks first, with Commit Anyway.
    pub fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().to_string();
        let problems = crate::CommitMessageRules::get(cx).problems(&message);
        if problems.is_empty() || message.trim().is_empty() {
            self.commit_now(push, window, cx);
            return;
        }
        let view = cx.entity().downgrade();
        let description: SharedString = problems.join("\n").into();
        let ok_text = if self.amend {
            "Amend Commit Anyway"
        } else {
            "Commit Anyway"
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .title("Commit Message Has Problems")
                .description(description.clone())
                .ok_text(ok_text)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| view.commit_now(push, window, cx));
                    true
                })
        });
    }

    /// [`Self::commit`] without the message inspections.
    pub fn commit_now(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.repository.read(cx).is_merging() {
            self.review_merge(window, cx);
            return;
        }
        let message = self.message.read(cx).value().to_string();
        let changes: Vec<FileChange> = self
            .repository
            .read(cx)
            .changes()
            .iter()
            .filter(|change| self.checked.contains(change.path()))
            .cloned()
            .collect();
        let problem = if self
            .repository
            .read(cx)
            .changes()
            .iter()
            .any(|change| change.kind() == ChangeKind::Conflict)
        {
            Some("Resolve merge conflicts before committing.")
        } else if message.trim().is_empty() {
            Some("Specify commit message")
        } else if changes.is_empty() && !self.amend {
            Some("Select files to commit")
        } else {
            None
        };
        if let Some(problem) = problem {
            window.push_notification(balloon("vcs-commit-problem", problem, None, true, cx), cx);
            return;
        }
        let mut paths = Vec::new();
        let mut unversioned = Vec::new();
        for change in &changes {
            paths.push(change.path().to_owned());
            if let Some(old) = change.old_path() {
                paths.push(old.to_owned());
            }
            if change.kind() == ChangeKind::Unversioned {
                unversioned.push(change.path().to_owned());
            }
        }
        let count = changes.len();
        let title: SharedString = match count {
            1 => "1 file committed".into(),
            n => format!("{n} files committed").into(),
        };
        let title: SharedString = if push {
            format!("{title} and pushed").into()
        } else {
            title
        };
        let amend = self.amend;
        let started = self.repository.update(cx, |repository, cx| {
            repository.run(
                title.clone(),
                move |git| async move {
                    let output = git.commit(&message, &paths, &unversioned, amend).await?;
                    if push {
                        git.push().await?;
                    }
                    Ok(output)
                },
                cx,
            )
        });
        if started {
            self.pending_commit = Some(title);
            cx.notify();
        }
    }

    /// Rollback…: asks, then reverts the selected (or checked) changes.
    pub fn rollback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changes = self.selected_changes(cx);
        if changes.is_empty() {
            changes = self
                .repository
                .read(cx)
                .changes()
                .iter()
                .filter(|change| self.checked.contains(change.path()))
                .cloned()
                .collect();
        }
        self.confirm_rollback(changes, window, cx);
    }

    pub(crate) fn confirm_rollback(
        &self,
        mut changes: Vec<FileChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        changes
            .retain(|change| change.kind().is_tracked() && change.kind() != ChangeKind::Conflict);
        if changes.is_empty() {
            return;
        }
        let repository = self.repository.clone();
        let head = repository.read(cx).head().cloned();
        let affected: HashSet<_> = changes
            .iter()
            .flat_map(|change| std::iter::once(change.path()).chain(change.old_path()))
            .map(|path| repository.read(cx).absolute(path))
            .collect();
        let count = changes.len();
        let description: SharedString = match count {
            1 => format!("Roll back the changes of {}?", changes[0].path()).into(),
            n => format!("Roll back the changes of {n} files?").into(),
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let repository = repository.clone();
            let changes = changes.clone();
            let affected = affected.clone();
            let head = head.clone();
            alert
                .title("Rollback Changes")
                .description(description.clone())
                .ok_text("Rollback")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let dirty = editor::open_editors(cx).iter().any(|editor| {
                        let editor = editor.read(cx);
                        editor.is_dirty()
                            && editor.path().is_some_and(|path| affected.contains(path))
                    });
                    let problem = if dirty {
                        "Save or discard unsaved editor changes before rolling back."
                    } else if rollback_now(&repository, &changes, head.clone(), cx) {
                        return true;
                    } else {
                        "Another Git command is running."
                    };
                    window.push_notification(
                        balloon("vcs-rollback-problem", problem, None, true, cx),
                        cx,
                    );
                    false
                })
        });
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "ChangesView.Refresh" => self.refresh(cx),
            "ChangesView.Revert" | "ChangesView.Rollback" => self.rollback(window, cx),
            "ChangesView.Shelve" => {
                self.shelve(window, cx);
            }
            "ChangesView.ShelveSilently" => {
                self.shelve_silently(cx);
            }
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            _ => cx.propagate(),
        }
    }

    fn activate(&mut self, node: &ChangeNode, cx: &mut Context<Self>) {
        if let ChangeNode::File(_) = node {
            for change in self.changes_under(node, cx) {
                cx.emit(CommitViewEvent::ShowDiff(change));
            }
        } else {
            self.toggle_expanded(node, cx);
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.focus.clone();
        let has_selection = self.selected.is_some();
        let grouped = self.group_by_directory;
        let this = cx.entity().downgrade();
        let button = |id: &'static str, icon: IconKey, tooltip: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .tooltip(tooltip)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        // `ChangesViewToolbar`: Refresh, Rollback, Show Diff, Shelve, View
        // Options, then Select Opened File, Expand All and Collapse All.
        toolbar::row(cx)
            .child(toolbar::button(
                button("commit-refresh", icons::general::REFRESH, "Refresh")
                    .action("ChangesView.Refresh"),
                cx,
            ))
            .child(toolbar::button(
                button("commit-rollback", icons::vcs::REVERT, "Rollback…")
                    .action("ChangesView.Revert"),
                cx,
            ))
            .child(toolbar::button(
                button("commit-show-diff", icons::vcs::DIFF, "Show Diff")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_diffs(cx);
                    })),
                cx,
            ))
            .child(toolbar::button(
                button("commit-shelve", icons::vcs::SHELVE, "Shelve Silently")
                    .disabled(!has_selection)
                    .action("ChangesView.ShelveSilently"),
                cx,
            ))
            .child(toolbar::button(
                ActionButton::new("commit-view-options", icons::general::SHOW)
                    .tooltip("View Options")
                    .popup_menu(move |menu, _, _| view_options(menu, this.clone(), grouped)),
                cx,
            ))
            .child(toolbar::separator(cx))
            .child(toolbar::button(
                button(
                    "commit-locate",
                    icons::general::LOCATE,
                    "Select Opened File",
                )
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.emit(CommitViewEvent::LocateActiveFile)
                })),
                cx,
            ))
            .child(toolbar::button(
                button(
                    "commit-expand-all",
                    icons::general::EXPAND_ALL,
                    "Expand All",
                )
                .action("ExpandAll"),
                cx,
            ))
            .child(toolbar::button(
                button(
                    "commit-collapse-all",
                    icons::general::COLLAPSE_ALL,
                    "Collapse All",
                )
                .action("CollapseAll"),
                cx,
            ))
            .into_any_element()
    }

    fn render_row(&self, row: &ChangeRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().tree();
        let text = *cx.ij_tokens().text();
        let vcs = *cx.ij_tokens().vcs();
        let selected = self.selected.as_ref() == Some(&row.node);
        let (background, foreground) = match (selected, focused) {
            (true, true) => (
                Some(tokens.selection_background()),
                tokens.selection_foreground(),
            ),
            (true, false) => (
                Some(tokens.selection_inactive_background()),
                tokens.selection_inactive_foreground(),
            ),
            _ => (None, tokens.foreground()),
        };
        let label_color = if selected && focused {
            foreground
        } else {
            row.style.foreground(cx.ij_tokens()).unwrap_or(foreground)
        };
        let secondary_color = if selected && focused {
            foreground
        } else {
            text.info_foreground()
        };
        let chevron_size = IconSize::Small.base_size() as i32;
        let indent = ij_px(row.depth as i32 * vcs.change_tree_indent(), cx);
        let expanded = !self.collapsed.contains(&row.node);
        let node = row.node.clone();
        let toggle_node = row.node.clone();
        let check_node = row.node.clone();
        let activate_node = row.node.clone();
        let this = cx.entity().downgrade();
        let resolve_node = row.node.clone();
        let checked = row.check == CheckState::Checked;
        let gap = ij_px(vcs.check_box_gap(), cx);
        div()
            .id(row.node.element_id())
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.row_height(), cx))
            .mx(ij_px(tokens.content_insets().left, cx))
            .pl(indent)
            .rounded(ij_radius(tokens.selection_arc(), cx))
            .when_some(background, |this, bg| this.bg(bg))
            .when(background.is_none(), |this| {
                this.hover(|this| this.bg(tokens.hover_background()))
            })
            .whitespace_nowrap()
            .overflow_hidden()
            .text_color(foreground)
            .on_mouse_down(MouseButton::Right, {
                let node = node.clone();
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(node.clone(), cx);
                })
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select(node.clone(), cx);
                if event.click_count() == 2 {
                    this.activate(&activate_node, cx);
                }
            }))
            .child(
                div()
                    .id(SharedString::from(format!("{:?}-chevron", row.node)))
                    .flex_none()
                    .w(ij_px(chevron_size, cx))
                    .when(row.expandable, |el| {
                        el.child(IjIcon::new(if expanded {
                            icons::general::CHEVRON_DOWN
                        } else {
                            icons::general::CHEVRON_RIGHT
                        }))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_expanded(&toggle_node, cx)
                            },
                        ))
                    }),
            )
            .when(row.conflict && !row.expandable, |el| {
                let ChangeNode::File(path) = &row.node else {
                    return el;
                };
                el.child(
                    PushButton::new(
                        SharedString::from(format!("resolve-conflict-{path}")),
                        "Resolve…",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.activate(&resolve_node, cx);
                    })),
                )
            })
            .when(
                !row.conflict && !self.repository.read(cx).is_merging(),
                |el| {
                    el.child(
                        div().flex_none().ml(gap).child(
                            CheckBox::new(SharedString::from(format!("{:?}-check", row.node)))
                                .checked(checked)
                                .indeterminate(row.check == CheckState::Partial)
                                .on_click(move |checked, _, cx| {
                                    let checked = *checked;
                                    let _ = this.update(cx, |this, cx| {
                                        this.set_checked(&check_node, checked, cx)
                                    });
                                }),
                        ),
                    )
                },
            )
            .child(match row.icon {
                Some(icon) => div()
                    .flex_none()
                    .ml(gap)
                    .mr(ij_px(vcs.change_icon_text_gap(), cx))
                    .child(IjIcon::new(icon)),
                None => div().flex_none().ml(gap),
            })
            .child(
                div()
                    .text_color(label_color)
                    .when(row.bold, |this| this.font_weight(FontWeight::SEMIBOLD))
                    .child(row.label.clone()),
            )
            .when_some(row.secondary.clone(), |this, secondary| {
                this.child(
                    div()
                        .ml(ij_px(vcs.secondary_text_gap(), cx))
                        .text_color(secondary_color)
                        .child(secondary),
                )
            })
            .into_any_element()
    }

    /// The commit panel under the splitter (`ChangesViewCommitPanel`): the
    /// Amend row, the message field, which takes the height left, and the
    /// buttons.
    fn render_commit_panel(&self, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let vcs = *cx.ij_tokens().vcs();
        let component = *cx.ij_tokens().component();
        let text = *cx.ij_tokens().text();
        let editor = *cx.ij_tokens().code_editor();
        let insets = vcs.commit_panel_insets();
        let message_insets = vcs.commit_message_insets();
        let repository = self.repository.read(cx);
        let conflicts = repository
            .changes()
            .iter()
            .any(|change| change.kind() == ChangeKind::Conflict);
        let busy = repository.running_operation().is_some() || conflicts;
        if repository.is_merging() {
            return div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .p_3()
                .child(if conflicts {
                    "Resolve and stage all conflicts here or in Git, then refresh."
                } else {
                    "Review all staged changes to complete the merge. Unstaged edits stay on disk."
                })
                .child(
                    PushButton::new(
                        "commit-staged-merge",
                        if self.merge_review.is_some() {
                            "Preparing Review…"
                        } else {
                            "Commit Staged Merge…"
                        },
                    )
                    .disabled(busy || self.merge_review.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.review_merge(window, cx))),
                )
                .into_any_element();
        }
        let amend = self.amend;
        let this = cx.entity().downgrade();
        let commit_label = if amend { "Amend Commit" } else { "Commit" };
        let commit_push_label = if amend {
            "Amend Commit and Push…"
        } else {
            "Commit and Push…"
        };
        let focus = self.focus.clone();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .h(ij_px(vcs.commit_options_height(), cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .child(
                        CheckBox::new("commit-amend")
                            .label("Amend")
                            .checked(amend)
                            .on_click(move |checked, window, cx| {
                                let checked = *checked;
                                let _ =
                                    this.update(cx, |this, cx| this.set_amend(checked, window, cx));
                            }),
                    )
                    // The commit Amend edits: only the last one here.
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .ml(ij_px(vcs.commit_amend_link_gap(), cx))
                            .text_color(text.link_foreground())
                            .child("last commit")
                            .child(
                                div()
                                    .ml(ij_px(vcs.commit_link_icon_gap(), cx))
                                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
                            ),
                    )
                    .child(
                        div().ml(ij_px(vcs.commit_history_gap(), cx)).child(
                            ActionButton::new("commit-message-history", icons::general::HISTORY)
                                .tooltip("Commit Message History")
                                .disabled(true),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mt(ij_px(vcs.commit_message_top_gap(), cx))
                    .mx(ij_px(insets.left, cx))
                    .border_1()
                    .border_color(component.border_color())
                    .rounded(ij_radius(component.arc(), cx))
                    .bg(component.text_field_background())
                    .overflow_hidden()
                    .child(
                        Textarea::new(&self.message)
                            .appearance(false)
                            .xsmall()
                            .h_full()
                            .pt(ij_px(message_insets.top, cx))
                            .pb(ij_px(message_insets.bottom, cx))
                            .pl(ij_px(message_insets.left, cx))
                            .pr(ij_px(message_insets.right, cx))
                            .font_family(EDITOR_FONT_FAMILY)
                            .text_size(ij_px(editor.font_size(), cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(ij_px(vcs.commit_button_gap(), cx))
                    .mt(ij_px(vcs.commit_buttons_top_gap(), cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .child(
                        // The default button while the window is in use.
                        PushButton::new("commit-button", commit_label)
                            .default_button(active)
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.commit(false, window, cx)),
                            ),
                    )
                    .child(
                        PushButton::new("commit-and-push-button", commit_push_label)
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.commit(true, window, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .mr(ij_px(vcs.toolbar_button_insets().right, cx))
                            .child(
                                ActionButton::new("commit-options", icons::general::SETTINGS)
                                    .tooltip("Commit Options")
                                    .on_click(move |_, window, cx| window.focus(&focus, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// The view options (`ChangesViewManager`'s Group By): grouping by
/// directory or not.
/// The changes tree's context menu (`ChangesViewPopupMenu`): the actions
/// that exist here, in IntelliJ's order.
fn changes_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    view: gpui_kit::WeakEntity<CommitView>,
) -> gpui_kit::component::menu::PopupMenu {
    let item = |label: &'static str,
                run: fn(&mut CommitView, &mut Window, &mut Context<CommitView>)| {
        let view = view.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| run(view, window, cx));
        })
    };
    menu.item(item("Commit File…", |view, window, cx| {
        view.focus_message(window, cx)
    }))
    .item(item("Rollback…", CommitView::rollback))
    .separator()
    .item(item("Show Diff", |view, _, cx| {
        view.show_diffs(cx);
    }))
    .separator()
    .item(item("Shelve Changes…", |view, window, cx| {
        view.shelve(window, cx);
    }))
}

fn view_options(
    menu: gpui_kit::component::menu::PopupMenu,
    this: gpui_kit::WeakEntity<CommitView>,
    grouped: bool,
) -> gpui_kit::component::menu::PopupMenu {
    menu.item(
        PopupMenuItem::new("Group By Directory")
            .checked(grouped)
            .on_click(move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_group_by_directory(!grouped, cx));
            }),
    )
}

/// `header` with its bottom border: the header's last pixel row, drawn
/// in `ToolWindow.Header.borderColor` where the window has a toolbar under
/// it.
pub(crate) fn header_with_border(header: ToolWindowHeader, cx: &App) -> impl IntoElement {
    div().relative().flex_none().child(header).child(
        div().absolute().left_0().right_0().bottom_0().child(
            Separator::horizontal().color(cx.ij_tokens().tool_window().header_border_color()),
        ),
    )
}

fn rollback_now(
    repository: &Entity<Repository>,
    changes: &[FileChange],
    head: Option<crate::git::model::HeadState>,
    cx: &mut App,
) -> bool {
    let mut tracked = Vec::new();
    let mut added = Vec::new();
    for change in changes {
        match change.kind() {
            ChangeKind::Added => added.push(change.path().to_owned()),
            ChangeKind::Renamed => {
                added.push(change.path().to_owned());
                if let Some(old) = change.old_path() {
                    tracked.push(old.to_owned());
                }
            }
            ChangeKind::Unversioned => {}
            _ => tracked.push(change.path().to_owned()),
        }
    }
    let count = changes.len();
    let expected = changes.to_vec();
    repository.update(cx, |repository, cx| {
        repository.run(
            match count {
                1 => "Changes rolled back".to_owned(),
                n => format!("Changes of {n} files rolled back"),
            },
            move |git| async move {
                // A checkout or conflict may have replaced the selection
                // while the confirmation dialog was open.
                let current = read::status(git.root())?;
                anyhow::ensure!(
                    Some(read::head(git.root())?) == head
                        && expected
                            .iter()
                            .all(|change| current.binary_search(change).is_ok()),
                    "The selected changes or branch changed. Review them before rolling back."
                );
                git.rollback(&tracked, &added).await?;
                Ok(crate::git::cli::GitOutput::default())
            },
            cx,
        )
    })
}

/// The icon of a changed file's type.
pub(crate) fn file_icon(change: &FileChange) -> IconKey {
    project::file_icon(change.file_name())
}

fn count_text(count: usize) -> SharedString {
    match count {
        1 => "1 file".into(),
        n => format!("{n} files").into(),
    }
}

fn file_style(kind: ChangeKind) -> RowTextStyle {
    match kind {
        ChangeKind::Added => RowTextStyle::Added,
        ChangeKind::Unversioned => RowTextStyle::Unversioned,
        ChangeKind::Conflict | ChangeKind::Deleted | ChangeKind::Modified | ChangeKind::Renamed => {
            RowTextStyle::Modified
        }
    }
}

fn check_of(paths: &[&str], checked: &HashSet<String>) -> CheckState {
    let on = paths.iter().filter(|path| checked.contains(**path)).count();
    if on == 0 {
        CheckState::Unchecked
    } else if on == paths.len() {
        CheckState::Checked
    } else {
        CheckState::Partial
    }
}

/// Flattens the tree: the groups, then folders (when grouping by
/// directory) and files, skipping collapsed subtrees. Without grouping,
/// files are sorted by name and show their folder, or `root_name` for files
/// at the root, after the name.
pub fn build_rows(
    changes: &[FileChange],
    checked: &HashSet<String>,
    collapsed: &HashSet<ChangeNode>,
    group_by_directory: bool,
    root_name: &str,
) -> Vec<ChangeRow> {
    let mut rows = Vec::new();
    for group in [
        ChangeGroup::Conflicts,
        ChangeGroup::Changes,
        ChangeGroup::Unversioned,
    ] {
        let mut members: Vec<&FileChange> = changes
            .iter()
            .filter(|change| ChangeGroup::of(change) == group)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by_cached_key(|change| {
            (change.file_name().to_lowercase(), change.path().to_owned())
        });
        let node = ChangeNode::Group(group);
        let paths: Vec<&str> = members.iter().map(|change| change.path()).collect();
        let open = !collapsed.contains(&node);
        rows.push(ChangeRow {
            conflict: group == ChangeGroup::Conflicts,
            node: node.clone(),
            depth: 0,
            label: group.title().into(),
            secondary: Some(count_text(members.len())),
            icon: None,
            bold: group == ChangeGroup::Changes,
            style: RowTextStyle::Normal,
            expandable: true,
            check: check_of(&paths, checked),
        });
        if !open {
            continue;
        }
        let file_row =
            |change: &FileChange, depth: usize, secondary: Option<SharedString>| ChangeRow {
                conflict: group == ChangeGroup::Conflicts,
                node: ChangeNode::File(change.path().to_owned()),
                depth,
                label: change.file_name().to_owned().into(),
                secondary,
                icon: Some(file_icon(change)),
                bold: false,
                style: file_style(change.kind()),
                expandable: false,
                check: if checked.contains(change.path()) {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                },
            };
        if !group_by_directory {
            for change in &members {
                let dir = match change.dir() {
                    "" => root_name,
                    dir => dir,
                };
                let secondary = (!dir.is_empty()).then(|| SharedString::from(dir.to_owned()));
                rows.push(file_row(change, 1, secondary));
            }
            continue;
        }
        // One folder node per directory, with the files under it; files at
        // the root sit directly under the group.
        let mut dirs: BTreeMap<&str, Vec<&FileChange>> = BTreeMap::new();
        for change in &members {
            dirs.entry(change.dir()).or_default().push(change);
        }
        for (dir, files) in dirs {
            if dir.is_empty() {
                for change in files {
                    rows.push(file_row(change, 1, None));
                }
                continue;
            }
            let dir_node = ChangeNode::Dir(group, dir.to_owned());
            let paths: Vec<&str> = files.iter().map(|change| change.path()).collect();
            let open = !collapsed.contains(&dir_node);
            rows.push(ChangeRow {
                conflict: group == ChangeGroup::Conflicts,
                node: dir_node,
                depth: 1,
                label: dir.to_owned().into(),
                secondary: Some(count_text(files.len())),
                icon: Some(icons::nodes::FOLDER),
                bold: false,
                style: RowTextStyle::Normal,
                expandable: true,
                check: check_of(&paths, checked),
            });
            if open {
                for change in files {
                    rows.push(file_row(change, 2, None));
                }
            }
        }
    }
    rows
}

impl Focusable for CommitView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CommitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.focus.contains_focused(window, cx)
            || self
                .message
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx);
        let focused = self.focus.is_focused(window);
        let rows: Vec<AnyElement> = self
            .rows
            .clone()
            .iter()
            .map(|row| self.render_row(row, focused, cx))
            .collect();
        let empty = rows.is_empty();
        let toolbar = self.render_toolbar(cx);
        let panel = self.render_commit_panel(active, cx);
        let this = cx.entity().downgrade();
        let grouped = self.group_by_directory;
        let hide_focus = self.focus.clone();
        let tokens = cx.ij_tokens();
        let tree_top = tokens.vcs().commit_tree_top();
        let divider = tokens.vcs().splitter_divider();
        let proportion = tokens.vcs().commit_splitter_proportion();
        let has_shelf = !self.shelf.read(cx).lists().is_empty();
        let tab = if has_shelf {
            self.tab
        } else {
            CommitTab::Commit
        };
        let shelf = self.shelf.clone();
        let menu_view = cx.entity().downgrade();
        div()
            .id("commit-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.tool_window().background())
            .text_color(tokens.tree().foreground())
            .child(header_with_border(
                // With shelved changes the window has two contents, shown
                // as the header's tabs (`ChangesViewContentManager`).
                ToolWindowHeader::new("commit-header", if has_shelf { "" } else { "Commit" })
                    .when(has_shelf, |header| {
                        header
                            .tab(
                                HeaderTab::new("commit-tab-commit", "Commit")
                                    .selected(tab == CommitTab::Commit)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_tab(CommitTab::Commit, cx)
                                    })),
                            )
                            .tab(
                                HeaderTab::new("commit-tab-shelf", "Shelf")
                                    .selected(tab == CommitTab::Shelf)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_tab(CommitTab::Shelf, cx)
                                    })),
                            )
                    })
                    .active(active)
                    .always_show_actions(true)
                    // The header's toolbar buttons have the toolbar's button
                    // insets.
                    .action(toolbar::button(
                        ActionButton::new("tool-window-options", icons::general::MORE_VERTICAL)
                            .tooltip("Options")
                            .popup_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                view_options(menu, this.clone(), grouped)
                            }),
                        cx,
                    ))
                    .action(toolbar::button(
                        ActionButton::new("commit-hide", icons::general::HIDE)
                            .tooltip("Hide")
                            .on_click(move |_, window, cx| window.focus(&hide_focus, cx))
                            .action("HideActiveWindow"),
                        cx,
                    )),
                cx,
            ))
            .when(tab == CommitTab::Shelf, |this| {
                this.child(div().flex_1().min_h_0().child(shelf))
            })
            .when(tab == CommitTab::Commit, |this| {
                this.child(
                    // The splitter's two sides: the changes over the commit
                    // panel, with the one-pixel divider between them.
                    // The proportion is of the height without the divider:
                    // the padding takes it out of the percentage's basis.
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .pb(ij_px(divider, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_none()
                                .h(relative(proportion))
                                .min_h_0()
                                .context_menu(move |menu, _, _| {
                                    changes_menu(menu, menu_view.clone())
                                })
                                .child(toolbar)
                                .child(
                                    div()
                                        .id("commit-tree")
                                        .track_focus(&self.focus)
                                        .flex_1()
                                        .min_h_0()
                                        // IntelliJ's always-shown scroll bar.
                                        .overflow_y_scrollbar()
                                        .flex()
                                        .flex_col()
                                        .pt(ij_px(tree_top, cx))
                                        .children(rows)
                                        .when(empty, |this| {
                                            this.child(
                                                div()
                                                    .flex_1()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(
                                                        cx.ij_tokens()
                                                            .editor()
                                                            .empty_text_foreground(),
                                                    )
                                                    .child("No changes"),
                                            )
                                        }),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(panel),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_group_by_directory_with_counts_and_checks() {
        let changes = vec![
            FileChange::new("README.md", ChangeKind::Modified),
            FileChange::new("src/a.rs", ChangeKind::Modified),
            FileChange::new("src/b.rs", ChangeKind::Added),
            FileChange::new("notes.txt", ChangeKind::Unversioned),
        ];
        let checked: HashSet<String> = ["src/a.rs".to_owned()].into_iter().collect();
        let rows = build_rows(&changes, &checked, &HashSet::new(), true, "repo");
        let labels: Vec<(&str, Option<&str>)> = rows
            .iter()
            .map(|row| {
                (
                    row.label.as_ref(),
                    row.secondary.as_ref().map(|s| s.as_ref()),
                )
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                ("Changes", Some("3 files")),
                ("README.md", None),
                ("src", Some("2 files")),
                ("a.rs", None),
                ("b.rs", None),
                ("Unversioned Files", Some("1 file")),
                ("notes.txt", None),
            ]
        );
        assert_eq!(rows[0].check, CheckState::Partial);
        assert_eq!(rows[2].check, CheckState::Partial);
        assert_eq!(rows[3].check, CheckState::Checked);
        assert_eq!(rows[4].style, RowTextStyle::Added);
        assert_eq!(rows[6].style, RowTextStyle::Unversioned);

        let collapsed: HashSet<ChangeNode> = [ChangeNode::Group(ChangeGroup::Changes)]
            .into_iter()
            .collect();
        let flat = build_rows(&changes, &checked, &collapsed, false, "repo");
        assert_eq!(flat.len(), 3);
    }

    #[test]
    fn flat_rows_sort_by_name_and_show_the_folder() {
        let changes = vec![
            FileChange::new("README.md", ChangeKind::Modified),
            FileChange::new("src/main.rs", ChangeKind::Modified),
        ];
        let rows = build_rows(
            &changes,
            &HashSet::new(),
            &HashSet::new(),
            false,
            "inventory",
        );
        let labels: Vec<(&str, Option<&str>, bool)> = rows
            .iter()
            .map(|row| {
                (
                    row.label.as_ref(),
                    row.secondary.as_ref().map(|s| s.as_ref()),
                    row.icon.is_some(),
                )
            })
            .collect();
        // The changelist is bold and has no icon; files at the root show
        // the root folder's name.
        assert_eq!(
            labels,
            vec![
                ("Changes", Some("2 files"), false),
                ("main.rs", Some("src"), true),
                ("README.md", Some("inventory"), true),
            ]
        );
        assert!(rows[0].bold);
        assert!(rows.iter().all(|row| row.check == CheckState::Unchecked));
    }
}
