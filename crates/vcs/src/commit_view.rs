//! [`CommitView`]: the Commit tool window (`ChangesViewCommitPanel` over
//! `ChangesListView`): a toolbar, the tree of changes with check boxes,
//! then the commit message, Amend, and the Commit buttons.

use std::collections::{BTreeMap, HashSet};

use actions::RunAction;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, SharedString, Subscription, Task, Window, div,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{ActionButton, RowTextStyle, Separator, ToolWindowHeader};

use crate::git::model::{ChangeKind, FileChange};
use crate::git::read;
use crate::widgets::{CheckBox, PushButton, balloon};
use crate::{Repository, RepositoryEvent};

/// The key context of the Commit tool window's tree.
pub const KEY_CONTEXT: &str = "ChangesView";

/// What the Commit view asks its owner for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitViewEvent {
    /// Show the diff of a change (double click, Enter, Show Diff).
    ShowDiff(FileChange),
}

/// The two top-level groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeGroup {
    /// "Changes": tracked files.
    Changes,
    /// "Unversioned Files".
    Unversioned,
}

impl ChangeGroup {
    fn of(change: &FileChange) -> Self {
        if change.kind().is_tracked() {
            Self::Changes
        } else {
            Self::Unversioned
        }
    }

    fn title(self) -> &'static str {
        match self {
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
    icon: IconKey,
    style: RowTextStyle,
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

/// The Commit tool window's content.
pub struct CommitView {
    repository: Entity<Repository>,
    focus: FocusHandle,
    message: Entity<TextareaState>,
    amend: bool,
    group_by_directory: bool,
    checked: HashSet<String>,
    /// Every path seen, so a change that appears later is checked once.
    known: HashSet<String>,
    collapsed: HashSet<ChangeNode>,
    selected: Option<ChangeNode>,
    rows: Vec<ChangeRow>,
    /// The title of the commit this view started, until it finishes.
    pending_commit: Option<SharedString>,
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
        let subscriptions = vec![cx.subscribe_in(&repository, window, Self::on_repository_event)];
        let mut this = Self {
            repository,
            focus: cx.focus_handle().tab_stop(true),
            message,
            amend: false,
            group_by_directory: true,
            checked: HashSet::new(),
            known: HashSet::new(),
            collapsed: HashSet::new(),
            selected: None,
            rows: Vec::new(),
            pending_commit: None,
            _amend_load: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.sync_changes(cx);
        this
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

    /// Follows the repository's changes: new tracked changes start checked
    /// and unversioned files unchecked, as IntelliJ's default changelist
    /// does; changes that are gone are forgotten.
    fn sync_changes(&mut self, cx: &mut Context<Self>) {
        let changes = self.repository.read(cx).changes().to_vec();
        let present: HashSet<String> = changes.iter().map(|c| c.path().to_owned()).collect();
        for change in &changes {
            if self.known.insert(change.path().to_owned()) && change.kind().is_tracked() {
                self.checked.insert(change.path().to_owned());
            }
        }
        self.checked.retain(|path| present.contains(path));
        self.known.retain(|path| present.contains(path));
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let changes = self.repository.read(cx).changes().to_vec();
        self.rows = build_rows(
            &changes,
            &self.checked,
            &self.collapsed,
            self.group_by_directory,
        );
        if let Some(selected) = &self.selected
            && !self.rows.iter().any(|row| &row.node == selected)
        {
            self.selected = None;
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

    /// Checks or unchecks `node` and everything under it.
    pub fn set_checked(&mut self, node: &ChangeNode, checked: bool, cx: &mut Context<Self>) {
        for change in self.changes_under(node, cx) {
            if checked {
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
        self.message
            .update(cx, |message, cx| message.focus(window, cx));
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

    /// Commits the checked files with the message; with `push`, pushes
    /// after a successful commit. Problems are reported in a balloon.
    pub fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().to_string();
        let changes: Vec<FileChange> = self
            .repository
            .read(cx)
            .changes()
            .iter()
            .filter(|change| self.checked.contains(change.path()))
            .cloned()
            .collect();
        let problem = if message.trim().is_empty() {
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
        changes.retain(|change| change.kind().is_tracked());
        if changes.is_empty() {
            return;
        }
        let repository = self.repository.clone();
        let count = changes.len();
        let description: SharedString = match count {
            1 => format!("Roll back the changes of {}?", changes[0].file_name()).into(),
            n => format!("Roll back the changes of {n} files?").into(),
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let repository = repository.clone();
            let changes = changes.clone();
            alert
                .title("Rollback Changes")
                .description(description.clone())
                .ok_text("Rollback")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    rollback_now(&repository, &changes, cx);
                    true
                })
        });
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "ChangesView.Refresh" => self.refresh(cx),
            "ChangesView.Revert" => self.rollback(window, cx),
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
        let insets = cx.ij_tokens().tool_window().header_toolbar_insets();
        let focus = self.focus.clone();
        let has_selection = self.selected.is_some();
        let grouped = self.group_by_directory;
        let button = |id: &'static str, icon: IconKey, tooltip: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .tooltip(tooltip)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(
                button("commit-refresh", icons::general::REFRESH, "Refresh")
                    .action("ChangesView.Refresh"),
            )
            .child(
                button("commit-rollback", icons::vcs::REVERT, "Rollback…")
                    .action("ChangesView.Revert"),
            )
            .child(
                button("commit-show-diff", icons::vcs::DIFF, "Show Diff")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        for change in this.selected_changes(cx) {
                            cx.emit(CommitViewEvent::ShowDiff(change));
                        }
                    })),
            )
            .child(div().flex_1())
            .child(
                ActionButton::new("commit-group-by", icons::actions::GROUP_BY_PACKAGE)
                    .tooltip("Group By Directory")
                    .selected(grouped)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_group_by_directory(!grouped, cx)
                    })),
            )
            .child(
                button(
                    "commit-expand-all",
                    icons::general::EXPAND_ALL,
                    "Expand All",
                )
                .action("ExpandAll"),
            )
            .child(
                button(
                    "commit-collapse-all",
                    icons::general::COLLAPSE_ALL,
                    "Collapse All",
                )
                .action("CollapseAll"),
            )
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
        let level = tokens.left_child_indent() + tokens.right_child_indent();
        let chevron_size = IconSize::Small.base_size() as i32;
        let indent = ij_px(row.depth as i32 * level, cx);
        let expanded = !self.collapsed.contains(&row.node);
        let node = row.node.clone();
        let toggle_node = row.node.clone();
        let check_node = row.node.clone();
        let activate_node = row.node.clone();
        let this = cx.entity().downgrade();
        let checked = row.check == CheckState::Checked;
        div()
            .id(row.node.element_id())
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(tokens.row_height(), cx))
            .mx(ij_px(tokens.content_insets().left, cx))
            .pl(indent)
            .rounded(ij_radius(tokens.selection_arc(), cx))
            .when_some(background, |this, bg| this.bg(bg))
            .when(background.is_none(), |this| {
                this.hover(|this| this.bg(tokens.hover_background()))
            })
            .whitespace_nowrap()
            .text_color(foreground)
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
            .child(
                div().flex_none().ml(ij_px(vcs.check_box_gap(), cx)).child(
                    CheckBox::new(SharedString::from(format!("{:?}-check", row.node)))
                        .checked(checked)
                        .indeterminate(row.check == CheckState::Partial)
                        .on_click(move |checked, _, cx| {
                            let checked = *checked;
                            let _ = this
                                .update(cx, |this, cx| this.set_checked(&check_node, checked, cx));
                        }),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .ml(ij_px(vcs.check_box_gap(), cx))
                    .mr(ij_px(tokens.icon_text_gap(), cx))
                    .child(IjIcon::new(row.icon)),
            )
            .child(div().text_color(label_color).child(row.label.clone()))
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

    fn render_commit_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let vcs = *cx.ij_tokens().vcs();
        let insets = vcs.commit_panel_insets();
        let busy = self.repository.read(cx).running_operation().is_some();
        let amend = self.amend;
        let this = cx.entity().downgrade();
        let commit_label = if amend { "Amend Commit" } else { "Commit" };
        let commit_push_label = if amend {
            "Amend Commit and Push…"
        } else {
            "Commit and Push…"
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(Separator::horizontal())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .pt(ij_px(insets.top, cx))
                    .child(
                        CheckBox::new("commit-amend")
                            .label("Amend")
                            .checked(amend)
                            .on_click(move |checked, window, cx| {
                                let checked = *checked;
                                let _ =
                                    this.update(cx, |this, cx| this.set_amend(checked, window, cx));
                            }),
                    ),
            )
            .child(
                div()
                    .px(ij_px(insets.left, cx))
                    .pt(ij_px(insets.top, cx))
                    .child(
                        Textarea::new(&self.message)
                            .h(ij_px(vcs.commit_message_height(), cx))
                            .appearance(false),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(vcs.commit_button_gap(), cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .child(
                        PushButton::new("commit-button", commit_label)
                            .default_button(true)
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
                    ),
            )
            .into_any_element()
    }
}

fn rollback_now(repository: &Entity<Repository>, changes: &[FileChange], cx: &mut App) {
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
    repository.update(cx, |repository, cx| {
        repository.run(
            match count {
                1 => "Changes rolled back".to_owned(),
                n => format!("Changes of {n} files rolled back"),
            },
            move |git| async move {
                git.rollback(&tracked, &added).await?;
                Ok(crate::git::cli::GitOutput::default())
            },
            cx,
        );
    });
}

/// The icon of a changed file's type.
fn file_icon(change: &FileChange) -> IconKey {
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
        ChangeKind::Deleted | ChangeKind::Modified | ChangeKind::Renamed => RowTextStyle::Modified,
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
/// directory) and files, skipping collapsed subtrees.
pub fn build_rows(
    changes: &[FileChange],
    checked: &HashSet<String>,
    collapsed: &HashSet<ChangeNode>,
    group_by_directory: bool,
) -> Vec<ChangeRow> {
    let mut rows = Vec::new();
    for group in [ChangeGroup::Changes, ChangeGroup::Unversioned] {
        let members: Vec<&FileChange> = changes
            .iter()
            .filter(|change| ChangeGroup::of(change) == group)
            .collect();
        if members.is_empty() {
            continue;
        }
        let node = ChangeNode::Group(group);
        let paths: Vec<&str> = members.iter().map(|change| change.path()).collect();
        let open = !collapsed.contains(&node);
        rows.push(ChangeRow {
            node: node.clone(),
            depth: 0,
            label: group.title().into(),
            secondary: Some(count_text(members.len())),
            icon: match group {
                ChangeGroup::Changes => icons::vcs::CHANGELIST,
                ChangeGroup::Unversioned => icons::vcs::SHOW_UNVERSIONED_FILES,
            },
            style: RowTextStyle::Normal,
            expandable: true,
            check: check_of(&paths, checked),
        });
        if !open {
            continue;
        }
        let file_row =
            |change: &FileChange, depth: usize, secondary: Option<SharedString>| ChangeRow {
                node: ChangeNode::File(change.path().to_owned()),
                depth,
                label: change.file_name().to_owned().into(),
                secondary,
                icon: file_icon(change),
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
                let dir = change.dir();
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
                node: dir_node,
                depth: 1,
                label: dir.to_owned().into(),
                secondary: Some(count_text(files.len())),
                icon: icons::nodes::FOLDER,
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
        let panel = self.render_commit_panel(cx);
        let tokens = cx.ij_tokens();
        div()
            .id("commit-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.tool_window().background())
            .text_color(tokens.tree().foreground())
            .child(ToolWindowHeader::new("commit-header", "Commit").active(active))
            .child(toolbar)
            .child(
                div()
                    .id("commit-tree")
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .when(empty, |this| {
                        this.child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(tokens.editor().empty_text_foreground())
                                .child("No changes"),
                        )
                    }),
            )
            .child(panel)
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
        let rows = build_rows(&changes, &checked, &HashSet::new(), true);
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
        let flat = build_rows(&changes, &checked, &collapsed, false);
        assert_eq!(flat.len(), 3);
    }
}
