//! [`LogView`]: the Git tool window's Log tab (`VcsLogPanel` / `MainFrame`):
//! the branches panel on the left, the filter bar over the commit table
//! with its graph (`VcsLogGraphTable`), and the details of the selected
//! commit on the right.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, DismissEvent, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyBinding, PathBuilder, Pixels,
    Render, ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window,
    canvas, div, fill, point, uniform_list,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::tokens::VcsLogTokens;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{HeaderTab, RowTextStyle, SearchField, Separator, ToolWindowHeader};

use crate::git::graph::{GraphBuilder, GraphRow, RowPoint};
use crate::git::model::{BranchKind, ChangeKind, Commit, CommitId, FileChange, RefLabel};
use crate::git::read;
use crate::{Repository, RepositoryEvent};

/// The key context of the commit table.
pub const KEY_CONTEXT: &str = "VcsLogTable";

/// How many commits one page of the log reads.
pub const LOG_PAGE_SIZE: usize = 1000;

/// How close to the end of the loaded rows scrolling reads the next page.
const LOAD_AHEAD_ROWS: usize = 200;

gpui_kit::actions!(
    vcs_log,
    [
        /// Selects the next commit.
        SelectNextCommit,
        /// Selects the previous commit.
        SelectPreviousCommit,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextCommit, context),
        KeyBinding::new("up", SelectPreviousCommit, context),
    ]);
}

/// What the log asks its owner for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogViewEvent {
    /// Show what `commit` changed in `change`.
    ShowCommitDiff {
        commit: CommitId,
        change: FileChange,
    },
}

/// The date filter's choices (`VcsLogDateFilter` presets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateFilter {
    Last24Hours,
    Last7Days,
    Last30Days,
}

impl DateFilter {
    fn text(self) -> &'static str {
        match self {
            Self::Last24Hours => "Last 24 hours",
            Self::Last7Days => "Last 7 days",
            Self::Last30Days => "Last 30 days",
        }
    }

    fn seconds(self) -> i64 {
        match self {
            Self::Last24Hours => 24 * 3600,
            Self::Last7Days => 7 * 24 * 3600,
            Self::Last30Days => 30 * 24 * 3600,
        }
    }
}

/// The filters of the filter bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilters {
    text: String,
    branch: Option<String>,
    user: Option<String>,
    date: Option<DateFilter>,
}

impl LogFilters {
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.branch.is_none() && self.user.is_none() && self.date.is_none()
    }
}

/// The Log tab's content.
pub struct LogView {
    repository: Entity<Repository>,
    focus: FocusHandle,
    filter_input: Entity<InputState>,
    commits: Vec<Commit>,
    graph: GraphBuilder,
    labels: HashMap<CommitId, Vec<RefLabel>>,
    /// Commits on the current branch, among those loaded.
    head_commits: HashSet<CommitId>,
    /// The commits shown: indexes into `commits`.
    visible: Vec<usize>,
    filters: LogFilters,
    selected: Option<CommitId>,
    details: Option<(CommitId, Vec<FileChange>)>,
    loading: bool,
    exhausted: bool,
    generation: u64,
    branches_open: HashSet<&'static str>,
    scroll: UniformListScrollHandle,
    _load: Task<()>,
    _details_load: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<LogViewEvent> for LogView {}

impl LogView {
    pub fn new(
        repository: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Text or hash"));
        let subscriptions = vec![
            cx.subscribe(&repository, |this, _, event, cx| {
                if matches!(
                    event,
                    RepositoryEvent::HeadChanged | RepositoryEvent::BranchesChanged
                ) {
                    this.reload(cx);
                }
            }),
            cx.subscribe(&filter_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filters.text = input.read(cx).value().trim().to_owned();
                    this.apply_filters(cx);
                }
            }),
        ];
        let mut this = Self {
            repository,
            focus: cx.focus_handle().tab_stop(true),
            filter_input,
            commits: Vec::new(),
            graph: GraphBuilder::new(),
            labels: HashMap::new(),
            head_commits: HashSet::new(),
            visible: Vec::new(),
            filters: LogFilters::default(),
            selected: None,
            details: None,
            loading: false,
            exhausted: false,
            generation: 0,
            branches_open: ["HEAD", "Local", "Remote"].into_iter().collect(),
            scroll: UniformListScrollHandle::new(),
            _load: Task::ready(()),
            _details_load: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    /// The commits loaded so far, in log order.
    pub fn commits(&self) -> &[Commit] {
        &self.commits
    }

    /// The commits the table shows after filtering.
    pub fn visible_commits(&self) -> impl Iterator<Item = &Commit> {
        self.visible.iter().map(|ix| &self.commits[*ix])
    }

    /// The graph rows, one per loaded commit.
    pub fn graph_rows(&self) -> &[GraphRow] {
        self.graph.rows()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn selected(&self) -> Option<&CommitId> {
        self.selected.as_ref()
    }

    /// Reads the log again from the first page.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.commits.clear();
        self.graph = GraphBuilder::new();
        self.exhausted = false;
        self.loading = false;
        self.load_more(cx);
    }

    /// Reads the next page, unless one is loading or the log is complete.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.exhausted {
            return;
        }
        self.loading = true;
        let root = self.repository.read(cx).root().to_path_buf();
        let skip = self.commits.len();
        let generation = self.generation;
        let need_labels = skip == 0;
        self._load = cx.spawn(async move |this, cx| {
            let page = cx
                .background_spawn(async move {
                    let commits = read::log(&root, skip, LOG_PAGE_SIZE)?;
                    let labels = if need_labels {
                        Some(read::ref_labels(&root)?)
                    } else {
                        None
                    };
                    let head = read::head(&root)
                        .ok()
                        .and_then(|head| head.commit().cloned());
                    anyhow::Ok((commits, labels, head))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match page {
                    Ok((commits, labels, head)) => this.append(commits, labels, head, cx),
                    Err(error) => {
                        log::warn!("cannot read the log: {error:#}");
                        this.exhausted = true;
                        cx.notify();
                    }
                }
            });
        });
    }

    fn append(
        &mut self,
        commits: Vec<Commit>,
        labels: Option<HashMap<CommitId, Vec<RefLabel>>>,
        head: Option<CommitId>,
        cx: &mut Context<Self>,
    ) {
        if let Some(labels) = labels {
            self.labels = labels;
            self.head_commits.clear();
            self.head_commits.extend(head);
        }
        if commits.len() < LOG_PAGE_SIZE {
            self.exhausted = true;
        }
        for commit in commits {
            let labels = self.labels.get(commit.id()).map_or(&[][..], Vec::as_slice);
            self.graph.push(&commit, labels);
            // First-parent and merged ancestry of HEAD: the current branch.
            if self.head_commits.contains(commit.id()) {
                self.head_commits.extend(commit.parents().iter().cloned());
            }
            self.commits.push(commit);
        }
        if self.selected.is_none()
            && let Some(first) = self.commits.first()
        {
            let id = first.id().clone();
            self.select(id, cx);
        }
        self.apply_filters(cx);
    }

    fn apply_filters(&mut self, cx: &mut Context<Self>) {
        let filters = &self.filters;
        let text = filters.text.to_lowercase();
        let reachable: Option<HashSet<&CommitId>> = filters.branch.as_ref().map(|branch| {
            let tip = self
                .labels
                .iter()
                .find(|(_, labels)| {
                    labels.iter().any(|label| {
                        matches!(label, RefLabel::LocalBranch(name) | RefLabel::RemoteBranch(name) if name == branch)
                    })
                })
                .map(|(id, _)| id);
            let mut set: HashSet<&CommitId> = tip.into_iter().collect();
            for commit in &self.commits {
                if set.contains(commit.id()) {
                    set.extend(commit.parents());
                }
            }
            set
        });
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs() as i64);
        self.visible = self
            .commits
            .iter()
            .enumerate()
            .filter(|(_, commit)| {
                (text.is_empty()
                    || commit.message().to_lowercase().contains(&text)
                    || commit.id().as_str().starts_with(&text)
                    || commit.author().name().to_lowercase().contains(&text))
                    && reachable
                        .as_ref()
                        .is_none_or(|set| set.contains(commit.id()))
                    && filters
                        .user
                        .as_ref()
                        .is_none_or(|user| commit.author().name() == user)
                    && filters
                        .date
                        .is_none_or(|date| commit.author().time() >= now - date.seconds())
            })
            .map(|(ix, _)| ix)
            .collect();
        cx.notify();
    }

    /// Filters to the commits reachable from `branch` (or none).
    pub fn set_branch_filter(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        self.filters.branch = branch;
        self.apply_filters(cx);
    }

    pub fn set_user_filter(&mut self, user: Option<String>, cx: &mut Context<Self>) {
        self.filters.user = user;
        self.apply_filters(cx);
    }

    pub fn set_date_filter(&mut self, date: Option<DateFilter>, cx: &mut Context<Self>) {
        self.filters.date = date;
        self.apply_filters(cx);
    }

    /// Selects `commit` and reads the files it changed.
    pub fn select(&mut self, commit: CommitId, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&commit) {
            return;
        }
        self.selected = Some(commit.clone());
        let root = self.repository.read(cx).root().to_path_buf();
        self._details_load = cx.spawn(async move |this, cx| {
            let id = commit.clone();
            let changes = cx
                .background_spawn(async move { read::commit_changes(&root, &id) })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.selected.as_ref() == Some(&commit) {
                    this.details = Some((commit, changes));
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = self.selected.as_ref().and_then(|selected| {
            self.visible
                .iter()
                .position(|ix| self.commits[*ix].id() == selected)
        });
        let next = match (at, forward) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(self.visible.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
        };
        if let Some(&ix) = self.visible.get(next) {
            let id = self.commits[ix].id().clone();
            self.scroll.scroll_to_item(next, ScrollStrategy::Top);
            self.select(id, cx);
        }
    }

    fn maybe_load_more(&mut self, cx: &mut Context<Self>) {
        let top = self.scroll.0.borrow().base_handle.logical_scroll_top().0;
        if top + LOAD_AHEAD_ROWS >= self.visible.len() {
            self.load_more(cx);
        }
    }

    fn render_header(&self, active: bool) -> ToolWindowHeader {
        ToolWindowHeader::new("git-header", "Git")
            .active(active)
            .tab(HeaderTab::new("git-tab-log", "Log").selected(true))
    }

    fn render_branches(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
        let tree = *cx.ij_tokens().tree();
        let repository = self.repository.read(cx);
        let current = repository
            .head()
            .and_then(|head| head.branch())
            .map(str::to_owned);
        let head_text = repository.head().map(|head| head.display_text());
        let mut groups: Vec<(&'static str, Vec<(String, BranchKind)>)> = vec![(
            "HEAD",
            head_text
                .map(|text| vec![(text, BranchKind::Local)])
                .unwrap_or_default(),
        )];
        for (title, kind) in [("Local", BranchKind::Local), ("Remote", BranchKind::Remote)] {
            let names: Vec<(String, BranchKind)> = repository
                .branches()
                .iter()
                .filter(|branch| branch.kind() == kind)
                .map(|branch| (branch.name().to_owned(), kind))
                .collect();
            if !names.is_empty() {
                groups.push((title, names));
            }
        }
        let filter = self.filters.branch.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (title, names) in groups {
            let open = self.branches_open.contains(title);
            let is_head = title == "HEAD";
            rows.push(
                self.branch_row(
                    SharedString::from(format!("git-branches-group-{title}")),
                    0,
                    Some(open),
                    None,
                    title.into(),
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !this.branches_open.remove(title) {
                        this.branches_open.insert(title);
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
            if !open {
                continue;
            }
            for (name, kind) in names {
                let selected = filter.as_deref() == Some(name.as_str()) && !is_head;
                let icon = if is_head || current.as_deref() == Some(name.as_str()) {
                    Some(icons::nodes::STAR)
                } else {
                    None
                };
                let filter_name = (!is_head).then(|| name.clone());
                let _ = kind;
                rows.push(
                    self.branch_row(
                        SharedString::from(format!("git-branches-{title}-{name}")),
                        1,
                        None,
                        Some(icon),
                        name.into(),
                        selected,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let next = if this.filters.branch == filter_name {
                            None
                        } else {
                            filter_name.clone()
                        };
                        this.set_branch_filter(next, cx);
                    }))
                    .into_any_element(),
                );
            }
        }
        div()
            .id("git-branches-panel")
            .flex_none()
            .w(ij_px(log.branches_panel_width(), cx))
            .h_full()
            .overflow_y_scroll()
            .py(ij_px(tree.content_insets().top, cx))
            .children(rows)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn branch_row(
        &self,
        id: SharedString,
        depth: i32,
        expanded: Option<bool>,
        icon: Option<Option<IconKey>>,
        label: SharedString,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let tree = *cx.ij_tokens().tree();
        let level = tree.left_child_indent() + tree.right_child_indent();
        let icon_size = ij_px(IconSize::Small.base_size() as i32, cx);
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(tree.row_height(), cx))
            .mx(ij_px(tree.content_insets().left, cx))
            .pl(ij_px(depth * level, cx))
            .gap(ij_px(tree.icon_text_gap(), cx))
            .rounded(ij_radius(tree.selection_arc(), cx))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_color(if selected {
                tree.selection_foreground()
            } else {
                tree.foreground()
            })
            .when(selected, |this| this.bg(tree.selection_background()))
            .when(!selected, |this| {
                this.hover(|this| this.bg(tree.hover_background()))
            })
            .when_some(expanded, |this, open| {
                this.child(IjIcon::new(if open {
                    icons::general::CHEVRON_DOWN
                } else {
                    icons::general::CHEVRON_RIGHT
                }))
            })
            .when_some(icon, |this, icon| {
                this.child(
                    div()
                        .flex_none()
                        .size(icon_size)
                        .when_some(icon, |this, icon| this.child(IjIcon::new(icon))),
                )
            })
            .child(label)
    }

    fn render_filter_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
        let tool_window = *cx.ij_tokens().tool_window();
        let insets = tool_window.header_toolbar_insets();
        let repository = self.repository.read(cx);
        let branches: Vec<String> = repository
            .branches()
            .iter()
            .map(|branch| branch.name().to_owned())
            .collect();
        let mut users: Vec<String> = self
            .commits
            .iter()
            .map(|commit| commit.author().name().to_owned())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        users.sort();
        let this = cx.entity().downgrade();
        let branch_menu = {
            let this = this.clone();
            let branches = branches.clone();
            let current = self.filters.branch.clone();
            filter_menu(
                "git-filter-branch",
                "Branch",
                self.filters.branch.clone(),
                move |menu, _, _| {
                    let mut menu = menu;
                    for (label, value) in std::iter::once(("All".to_owned(), None))
                        .chain(branches.iter().map(|b| (b.clone(), Some(b.clone()))))
                    {
                        let this = this.clone();
                        let checked = current == value;
                        menu = menu.item(
                            gpui_kit::component::menu::PopupMenuItem::new(label)
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    let value = value.clone();
                                    let _ = this
                                        .update(cx, |this, cx| this.set_branch_filter(value, cx));
                                }),
                        );
                    }
                    menu
                },
                cx,
            )
        };
        let user_menu = {
            let this = this.clone();
            let current = self.filters.user.clone();
            filter_menu(
                "git-filter-user",
                "User",
                self.filters.user.clone(),
                move |menu, _, _| {
                    let mut menu = menu;
                    for (label, value) in std::iter::once(("All".to_owned(), None))
                        .chain(users.iter().map(|u| (u.clone(), Some(u.clone()))))
                    {
                        let this = this.clone();
                        let checked = current == value;
                        menu = menu.item(
                            gpui_kit::component::menu::PopupMenuItem::new(label)
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    let value = value.clone();
                                    let _ =
                                        this.update(cx, |this, cx| this.set_user_filter(value, cx));
                                }),
                        );
                    }
                    menu
                },
                cx,
            )
        };
        let date_menu = {
            let this = this.clone();
            let current = self.filters.date;
            filter_menu(
                "git-filter-date",
                "Date",
                self.filters.date.map(|date| date.text().to_owned()),
                move |menu, _, _| {
                    let mut menu = menu;
                    for (label, value) in [
                        ("All", None),
                        (
                            DateFilter::Last24Hours.text(),
                            Some(DateFilter::Last24Hours),
                        ),
                        (DateFilter::Last7Days.text(), Some(DateFilter::Last7Days)),
                        (DateFilter::Last30Days.text(), Some(DateFilter::Last30Days)),
                    ] {
                        let this = this.clone();
                        menu = menu.item(
                            gpui_kit::component::menu::PopupMenuItem::new(label)
                                .checked(current == value)
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        this.update(cx, |this, cx| this.set_date_filter(value, cx));
                                }),
                        );
                    }
                    menu
                },
                cx,
            )
        };
        let paths_menu = filter_menu(
            "git-filter-paths",
            "Paths",
            None,
            |menu, _, _| {
                menu.item(gpui_kit::component::menu::PopupMenuItem::new("All").checked(true))
                    .item(
                        gpui_kit::component::menu::PopupMenuItem::new("Select Folders…")
                            .disabled(true),
                    )
            },
            cx,
        );
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(ij_px(tool_window.header_height(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(cx.ij_tokens().vcs().toolbar_gap(), cx))
            .child(
                div()
                    .w(ij_px(log.filter_field_width(), cx))
                    .child(SearchField::new(&self.filter_input)),
            )
            .child(branch_menu)
            .child(user_menu)
            .child(date_menu)
            .child(paths_menu)
            .into_any_element()
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.visible.len();
        let tokens = *cx.ij_tokens().vcs_log();
        let row_height = ij_px(tokens.row_height(), cx);
        let lanes = if self.filters.is_empty() {
            self.graph
                .rows()
                .iter()
                .map(GraphRow::width)
                .max()
                .unwrap_or(1)
        } else {
            0
        };
        let focused_table = self.focus.clone();
        div()
            .id("git-log-table")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &SelectNextCommit, _, cx| this.move_selection(true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectPreviousCommit, _, cx| this.move_selection(false, cx)),
            )
            .on_scroll(cx.listener(|this, _, _, cx| this.maybe_load_more(cx)))
            .flex_1()
            .min_h_0()
            .size_full()
            .child(
                uniform_list(
                    "git-log-rows",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let focused = focused_table.is_focused(window);
                        range
                            .map(|ix| this.render_commit_row(ix, lanes, row_height, focused, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .into_any_element()
    }

    fn render_commit_row(
        &self,
        visible_ix: usize,
        lanes: usize,
        row_height: Pixels,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ix = self.visible[visible_ix];
        let commit = &self.commits[ix];
        let log = *cx.ij_tokens().vcs_log();
        let tree = *cx.ij_tokens().tree();
        let text = *cx.ij_tokens().text();
        let selected = self.selected.as_ref() == Some(commit.id());
        let on_head = self.head_commits.contains(commit.id());
        let (background, foreground) = match (selected, focused) {
            (true, true) => (
                Some(tree.selection_background()),
                tree.selection_foreground(),
            ),
            (true, false) => (
                Some(tree.selection_inactive_background()),
                tree.selection_inactive_foreground(),
            ),
            (false, _) if on_head => (Some(log.current_branch_background()), tree.foreground()),
            _ => (None, tree.foreground()),
        };
        let secondary = if selected && focused {
            foreground
        } else {
            text.info_foreground()
        };
        let graph = (lanes > 0)
            .then(|| self.graph.rows().get(ix).cloned())
            .flatten();
        let lane_width = graph_lane_width(&log, cx);
        let labels = self.labels.get(commit.id()).cloned().unwrap_or_default();
        let id = commit.id().clone();
        let padding = ij_px(log.cell_padding(), cx);
        div()
            .id(ElementId::from(SharedString::from(format!(
                "git-commit-{}",
                commit.id()
            ))))
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(row_height)
            .whitespace_nowrap()
            .text_color(foreground)
            .when_some(background, |this, bg| this.bg(bg))
            .when(background.is_none(), |this| {
                this.hover(|this| this.bg(log.hovered_background()))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select(id.clone(), cx);
            }))
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .w(lane_width * lanes as f32)
                    .ml(padding)
                    .when_some(graph, |this, graph| {
                        this.child(graph_cell(graph, log, lane_width, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .ml(ij_px(log.graph_text_gap(), cx))
                    .gap(ij_px(log.label_gap(), cx))
                    .children(labels.iter().map(|label| ref_chip(label, &log, cx)))
                    .child(
                        div()
                            .ml(ij_px(log.label_gap(), cx))
                            .overflow_hidden()
                            .child(commit.subject().to_owned()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w(ij_px(log.author_column_width(), cx))
                    .px(padding)
                    .overflow_hidden()
                    .text_color(secondary)
                    .child(commit.author().name().to_owned()),
            )
            .child(
                div()
                    .flex_none()
                    .w(ij_px(log.date_column_width(), cx))
                    .px(padding)
                    .overflow_hidden()
                    .text_color(secondary)
                    .child(format_date(
                        commit.author().time(),
                        commit.author().offset(),
                    )),
            )
            .into_any_element()
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
        let tree = *cx.ij_tokens().tree();
        let text = *cx.ij_tokens().text();
        let commit = self
            .selected
            .as_ref()
            .and_then(|id| self.commits.iter().find(|commit| commit.id() == id));
        let changes = self
            .details
            .as_ref()
            .filter(|(id, _)| Some(id) == self.selected.as_ref())
            .map(|(_, changes)| changes.clone())
            .unwrap_or_default();
        let commit_id = commit.map(|commit| commit.id().clone());
        let file_rows: Vec<AnyElement> = changes
            .into_iter()
            .map(|change| {
                let style = match change.kind() {
                    ChangeKind::Added => RowTextStyle::Added,
                    ChangeKind::Unversioned => RowTextStyle::Unversioned,
                    _ => RowTextStyle::Modified,
                };
                let color = style
                    .foreground(cx.ij_tokens())
                    .unwrap_or(tree.foreground());
                let commit_id = commit_id.clone();
                let open = change.clone();
                div()
                    .id(SharedString::from(format!("git-details-{}", change.path())))
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(tree.row_height(), cx))
                    .mx(ij_px(tree.content_insets().left, cx))
                    .px(ij_px(tree.content_insets().left, cx))
                    .gap(ij_px(tree.icon_text_gap(), cx))
                    .rounded(ij_radius(tree.selection_arc(), cx))
                    .hover(|this| this.bg(tree.hover_background()))
                    .whitespace_nowrap()
                    .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2
                            && let Some(commit) = commit_id.clone()
                        {
                            cx.emit(LogViewEvent::ShowCommitDiff {
                                commit,
                                change: open.clone(),
                            });
                        }
                    }))
                    .child(IjIcon::new(project::file_icon(change.file_name())))
                    .child(div().text_color(color).child(change.file_name().to_owned()))
                    .when(!change.dir().is_empty(), |this| {
                        this.child(
                            div()
                                .text_color(text.info_foreground())
                                .child(change.dir().to_owned()),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let message: Option<AnyElement> = commit.map(|commit| {
            let author = commit.author();
            let date = format_date(author.time(), author.offset());
            let body = commit.message().trim_end();
            let body = body
                .split_once('\n')
                .map(|(_, rest)| rest.trim().to_owned())
                .unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap(ij_px(log.details_gap(), cx))
                .p(ij_px(log.cell_padding(), cx))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(commit.subject().to_owned()),
                )
                .when(!body.is_empty(), |this| this.child(div().child(body)))
                .child(
                    div()
                        .text_color(text.info_foreground())
                        .child(commit.id().short().to_owned()),
                )
                .child(div().text_color(text.info_foreground()).child(format!(
                    "{} <{}>",
                    author.name(),
                    author.email()
                )))
                .child(div().text_color(text.info_foreground()).child(date))
                .into_any_element()
        });
        div()
            .id("git-details")
            .flex()
            .flex_col()
            .flex_none()
            .w(ij_px(log.details_width(), cx))
            .h_full()
            .child(
                div()
                    .id("git-details-files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py(ij_px(tree.content_insets().top, cx))
                    .children(file_rows),
            )
            .child(Separator::horizontal())
            .child(
                div()
                    .id("git-details-message")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(message),
            )
            .into_any_element()
    }
}

/// The width of one lane at the table's row height
/// (`PaintParameters.getElementWidth`).
fn graph_lane_width(log: &VcsLogTokens, cx: &App) -> Pixels {
    ij_px_f(
        log.lane_width() as f32 * log.row_height() as f32 / log.graph_base_row_height() as f32,
        cx,
    )
}

/// One row's graph: the edges and the commit's circle
/// (`SimpleGraphCellPainter`).
fn graph_cell(graph: GraphRow, log: VcsLogTokens, lane_width: Pixels, cx: &App) -> AnyElement {
    let scale = log.row_height() as f32 / log.graph_base_row_height() as f32;
    let thickness = ij_px_f(log.line_thickness() * scale, cx);
    let radius = ij_px_f(log.circle_radius() as f32 * scale, cx);
    let color = move |id: i32| -> Hsla { log.graph_color(id).into() };
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let x = |lane: usize| bounds.left() + lane_width * (lane as f32 + 0.5);
            let y = |at: RowPoint| match at {
                RowPoint::Top => bounds.top(),
                RowPoint::Center => bounds.center().y,
                RowPoint::Bottom => bounds.bottom(),
            };
            for segment in graph.segments() {
                let mut path = PathBuilder::stroke(thickness);
                path.move_to(point(x(segment.from_lane()), y(segment.from())));
                path.line_to(point(x(segment.to_lane()), y(segment.to())));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color(segment.color()));
                }
            }
            let center = point(x(graph.node_lane()), bounds.center().y);
            let circle = Bounds::new(
                point(center.x - radius, center.y - radius),
                gpui_kit::size(radius * 2., radius * 2.),
            );
            window.paint_quad(fill(circle, color(graph.node_color())).corner_radii(radius));
        },
    )
    .size_full()
    .into_any_element()
}

/// A ref label: the ref's color as a tinted chip with its name.
fn ref_chip(label: &RefLabel, log: &VcsLogTokens, cx: &App) -> AnyElement {
    let color: Hsla = match label {
        RefLabel::Head => log.head_color(),
        RefLabel::LocalBranch(_) => log.local_branch_color(),
        RefLabel::RemoteBranch(_) => log.remote_branch_color(),
        RefLabel::Tag(_) => log.tag_color(),
    }
    .into();
    div()
        .flex_none()
        .px(ij_px(log.label_padding(), cx))
        .rounded(ij_radius(log.label_arc(), cx))
        .bg(color.opacity(0.2))
        .border_1()
        .border_color(color.opacity(0.6))
        .text_color(log.reference_foreground())
        .child(label.text().to_owned())
        .into_any_element()
}

/// Formats a commit time as IntelliJ's log does for the `en_US` locale
/// (`DateFormatUtil.formatDateTime`): `3/2/26, 10:00 AM`, in the commit's
/// own time zone.
pub fn format_date(seconds: i64, offset: i32) -> String {
    let local = seconds + offset as i64;
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let (hour12, meridiem) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!(
        "{month}/{day}/{:02}, {hour12}:{minute:02}\u{202F}{meridiem}",
        year % 100
    )
}

type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

#[derive(Default)]
struct MenuState {
    menu: Option<Entity<PopupMenu>>,
}

/// A filter of the filter bar: its name (or chosen value) and a chevron,
/// opening a menu of choices (`VcsLogPopupComponent`).
fn filter_menu(
    id: &'static str,
    name: &'static str,
    value: Option<String>,
    builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    cx: &mut Context<LogView>,
) -> AnyElement {
    let builder: MenuBuilder = Rc::new(builder);
    let action = *cx.ij_tokens().action_button();
    let text = *cx.ij_tokens().text();
    let label: SharedString = match &value {
        Some(value) => format!("{name}: {value}").into(),
        None => name.into(),
    };
    let trigger = gpui_kit::base::Button::new(id)
        .flex()
        .flex_row()
        .items_center()
        .h(ij_px(action.size().height, cx))
        .px(ij_px(cx.ij_tokens().vcs_log().filter_button_padding(), cx))
        .rounded(ij_radius(action.arc(), cx))
        .text_color(if value.is_some() {
            text.foreground()
        } else {
            text.info_foreground()
        })
        .hover(move |this| this.bg(action.hover_background()))
        .whitespace_nowrap()
        .child(label)
        .child(IjIcon::new(icons::general::CHEVRON_DOWN));
    let state_id = ElementId::from(SharedString::from(format!("{id}-menu-state")));
    Popover::new(SharedString::from(format!("{id}-popover")))
        .appearance(false)
        .overlay_closable(false)
        .anchor(Anchor::TopLeft)
        .trigger(trigger)
        .content(move |_, window, cx| {
            let state = window.use_keyed_state(state_id.clone(), cx, |_, _| MenuState::default());
            if let Some(menu) = state.read(cx).menu.clone() {
                return menu;
            }
            let builder = builder.clone();
            let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
                builder(menu, window, cx)
            });
            state.update(cx, |state, _| state.menu = Some(menu.clone()));
            menu.focus_handle(cx).focus(window, cx);
            let popover = cx.entity().downgrade();
            let weak_state = state.downgrade();
            window
                .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                    if let Some(popover) = popover.upgrade() {
                        popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                    }
                    _ = weak_state.update(cx, |state, _| state.menu = None);
                })
                .detach();
            menu
        })
        .into_any_element()
}

impl Focusable for LogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.focus.contains_focused(window, cx);
        let header = self.render_header(active);
        let branches = self.render_branches(cx);
        let filters = self.render_filter_bar(cx);
        let table = self.render_table(cx);
        let details = self.render_details(cx);
        let tokens = cx.ij_tokens();
        div()
            .id("git-log-view")
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.tool_window().background())
            .text_color(tokens.tree().foreground())
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(branches)
                    .child(Separator::vertical())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(filters)
                            .child(Separator::horizontal())
                            .child(table),
                    )
                    .child(Separator::vertical())
                    .child(details),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_like_intellij() {
        // 2026-03-02 10:00 UTC.
        assert_eq!(format_date(1_772_445_600, 0), "3/2/26, 10:00\u{202F}AM");
        assert_eq!(
            format_date(1_772_445_600 + 5 * 3600, 0),
            "3/2/26, 3:00\u{202F}PM"
        );
        assert_eq!(format_date(0, 3600), "1/1/70, 1:00\u{202F}AM");
    }
}
