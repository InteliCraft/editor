//! [`LogView`]: the Git tool window (`VcsLogContentProvider`). Its Log tab
//! (`VcsLogPanel` / `MainFrame`) holds the branches panel on the left
//! (`BranchesDashboardTreeComponent` with its tool strip), the filter bar
//! over the commit table with its graph (`VcsLogGraphTable`), and the
//! changes and details of the selected commit on the right. The Console
//! tab lists the git commands run (`GitVcsConsoleWriter`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, DismissEvent, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, IntoElement, KeyBinding, MouseButton,
    PathBuilder, Pixels, Render, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, canvas, div, fill, point, relative, uniform_list,
};
use ij_assets::{EDITOR_FONT_FAMILY, IconKey, IconSize, IjIcon, icons};
use ij_theme::tokens::{UI_FONT_SIZE, VcsLogTokens};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, RowTextStyle, Separator};

use crate::git::graph::{GraphBuilder, GraphRow, RowPoint};
use crate::git::model::{BranchKind, ChangeKind, Commit, CommitId, FileChange, RefLabel};
use crate::git::read;
use crate::toolbar;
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
    /// The commit context menu's Cherry-Pick.
    CherryPick(CommitId),
    /// The commit context menu's Checkout Revision.
    CheckoutRevision(CommitId),
    /// The commit context menu's New Branch….
    NewBranchFrom(CommitId),
    /// Delete on a remote branch of the branches panel: its full name,
    /// `origin/feature`.
    DeleteRemoteBranch(String),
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
    /// The text is a regular expression (`.*`).
    regex: bool,
    /// The text matches case (`Cc`).
    match_case: bool,
    branch: Option<String>,
    user: Option<String>,
    date: Option<DateFilter>,
}

/// What the first page of the log reads besides commits: the ref labels
/// and `user.name`.
type FirstPage = (HashMap<CommitId, Vec<RefLabel>>, Option<String>);

/// The tool window's content tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitTab {
    Log,
    Console,
}

/// A row of the branches tree.
struct BranchRow {
    key: String,
    depth: i32,
    label: SharedString,
    kind: BranchRowKind,
    /// The branch the row filters the log to.
    branch: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchRowKind {
    /// HEAD, Local, Remote: no icon.
    Group { expandable: bool },
    /// A folder of branches (`feature/`).
    Folder,
    /// A branch; the current one shows the current-branch tag.
    Branch { current: bool },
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
    /// The commit `HEAD` points at.
    head_commit: Option<CommitId>,
    /// The commits shown: indexes into `commits`.
    visible: Vec<usize>,
    filters: LogFilters,
    history_path: Option<String>,
    selected: Option<CommitId>,
    details: Option<(CommitId, Vec<FileChange>)>,
    loading: bool,
    exhausted: bool,
    generation: u64,
    /// Branch tree nodes the user collapsed, by key.
    collapsed_branches: HashSet<String>,
    branch_input: Entity<InputState>,
    branches_visible: bool,
    details_visible: bool,
    tab: GitTab,
    console_open: bool,
    /// `user.name`: that author's commits are bold (`MyCommitsHighlighter`).
    user_name: Option<String>,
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
        let branch_input = cx.new(|cx| InputState::new(window, cx).placeholder("Branch or tag"));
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
            cx.subscribe(&branch_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // The Console shows the commands as they finish.
            cx.subscribe(&repository, |this, _, event, cx| {
                if this.tab == GitTab::Console
                    && matches!(event, RepositoryEvent::OperationFinished { .. })
                {
                    cx.notify();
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
            head_commit: None,
            visible: Vec::new(),
            filters: LogFilters::default(),
            history_path: None,
            selected: None,
            details: None,
            loading: false,
            exhausted: false,
            generation: 0,
            collapsed_branches: HashSet::new(),
            branch_input,
            branches_visible: true,
            details_visible: true,
            tab: GitTab::Log,
            console_open: true,
            user_name: None,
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
        self.visible.clear();
        self.graph = GraphBuilder::new();
        self.exhausted = false;
        self.loading = false;
        self.load_more(cx);
    }

    pub(crate) fn show_history(
        &mut self,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_tab(GitTab::Log, cx);
        self.history_path = path;
        self.filters = LogFilters::default();
        self.filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.selected = None;
        self.details = None;
        self._details_load = Task::ready(());
        self.scroll = UniformListScrollHandle::new();
        self.reload(cx);
    }

    /// Reads the next page, unless one is loading or the log is complete.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.exhausted {
            return;
        }
        self.loading = true;
        let root = self.repository.read(cx).root().to_path_buf();
        let history = self
            .history_path
            .clone()
            .map(|path| (self.repository.read(cx).git().clone(), path));
        let skip = self.commits.len();
        let generation = self.generation;
        let need_labels = skip == 0;
        self._load = cx.spawn(async move |this, cx| {
            let page = cx
                .background_spawn(async move {
                    let commits = match history {
                        Some((git, path)) => {
                            read::file_history(&git, &path, skip, LOG_PAGE_SIZE).await?
                        }
                        None => read::log(&root, skip, LOG_PAGE_SIZE)?,
                    };
                    let labels = if need_labels {
                        Some((read::ref_labels(&root)?, read::user_name(&root)))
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
        labels: Option<FirstPage>,
        head: Option<CommitId>,
        cx: &mut Context<Self>,
    ) {
        if let Some((labels, user_name)) = labels {
            self.labels = labels;
            self.user_name = user_name;
            self.head_commits.clear();
            self.head_commits.extend(head.clone());
            self.head_commit = head;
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
        // Nothing is selected until the user picks a commit.
        self.apply_filters(cx);
    }

    fn apply_filters(&mut self, cx: &mut Context<Self>) {
        let filters = &self.filters;
        let pattern = if filters.regex {
            regex::Regex::new(&filters.text).ok()
        } else {
            regex::Regex::new(&regex::escape(&filters.text)).ok()
        };
        let pattern = pattern.and_then(|pattern| {
            regex::RegexBuilder::new(pattern.as_str())
                .case_insensitive(!filters.match_case)
                .build()
                .ok()
        });
        let text_matches = |text: &str| pattern.as_ref().is_none_or(|re| re.is_match(text));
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
                (filters.text.is_empty()
                    || text_matches(commit.message())
                    || commit
                        .id()
                        .as_str()
                        .starts_with(&filters.text.to_lowercase())
                    || text_matches(commit.author().name()))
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
        if self
            .selected
            .as_ref()
            .is_some_and(|id| !self.visible.iter().any(|ix| self.commits[*ix].id() == id))
        {
            self.selected = None;
            self.details = None;
            self._details_load = Task::ready(());
        }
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

    /// Reads the text filter as a regular expression (`.*`).
    pub fn set_regex(&mut self, regex: bool, cx: &mut Context<Self>) {
        self.filters.regex = regex;
        self.apply_filters(cx);
    }

    /// Matches the text filter's case (`Cc`).
    pub fn set_match_case(&mut self, match_case: bool, cx: &mut Context<Self>) {
        self.filters.match_case = match_case;
        self.apply_filters(cx);
    }

    /// The content tab shown.
    pub fn tab(&self) -> GitTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: GitTab, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == GitTab::Console {
            self.console_open = true;
        }
        cx.notify();
    }

    /// Selects `commit` and reads the files it changed.
    pub fn select(&mut self, commit: CommitId, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&commit) {
            return;
        }
        self.selected = Some(commit.clone());
        self.details = None;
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

    /// Selects `commit` and scrolls to it, as a click on an annotation
    /// does (`VcsLogNavigationUtil.jumpToRevision`).
    pub fn reveal(&mut self, commit: CommitId, cx: &mut Context<Self>) {
        if let Some(at) = self
            .visible
            .iter()
            .position(|ix| self.commits[*ix].id() == &commit)
        {
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        self.select(commit, cx);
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

    /// The header (`ToolWindowHeader` with `ContentTabLabel`s): the title,
    /// the Log and Console tabs as pills, New Tab and its menu, then
    /// Options and Hide.
    fn render_header(&self, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let log = *cx.ij_tokens().vcs_log();
        let label = tokens.header_label_insets();
        let toolbar = tokens.header_toolbar_insets();
        let background = if active {
            tokens.header_background()
        } else {
            tokens.header_inactive_background()
        };
        let islands = cx.ij_tokens().island().enabled();
        let island_radius = ij_radius(cx.ij_tokens().island().arc(), cx);
        let tab = self.tab;
        let mut tabs =
            vec![self.render_tab(GitTab::Log, "Log", tab == GitTab::Log, false, active, cx)];
        if self.console_open {
            tabs.push(self.render_tab(
                GitTab::Console,
                "Console",
                tab == GitTab::Console,
                true,
                active,
                cx,
            ));
        }
        let hide_focus = self.focus.clone();
        let this = cx.entity().downgrade();
        let new_tab_menu = {
            let this = this.clone();
            move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                let this = this.clone();
                menu.item(PopupMenuItem::new("Console").on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.set_tab(GitTab::Console, cx));
                }))
            }
        };
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("git-header")
                    .flex()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .h(ij_px(tokens.header_height(), cx))
                    .bg(background)
                    .when(islands, |this| this.rounded_t(island_radius))
                    .text_color(cx.ij_tokens().text().foreground())
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .pl(ij_px(label.left, cx))
                            .pr(ij_px(label.right, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Git"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .ml(ij_px(log.header_tabs_start(), cx))
                            .gap(ij_px(log.header_tab_gap(), cx))
                            .children(tabs),
                    )
                    .child(
                        ActionButton::new("git-new-tab", icons::general::ADD)
                            .tooltip("New Tab")
                            .popup_menu(new_tab_menu.clone()),
                    )
                    .child(
                        ActionButton::new("git-new-tab-menu", icons::general::CHEVRON_DOWN)
                            .tooltip("More Tabs")
                            .popup_menu(new_tab_menu),
                    )
                    .child(div().flex_1().min_w_0())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_none()
                            .pl(ij_px(toolbar.left, cx))
                            .pr(ij_px(toolbar.right, cx))
                            .child(toolbar::button(
                                ActionButton::new("git-options", icons::general::MORE_VERTICAL)
                                    .tooltip("Options")
                                    .popup_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                        presentation_menu(menu, this.clone())
                                    }),
                                cx,
                            ))
                            .child(toolbar::button(
                                ActionButton::new("git-hide", icons::general::HIDE)
                                    .tooltip("Hide")
                                    .on_click(move |_, window, cx| window.focus(&hide_focus, cx))
                                    .action("HideActiveWindow"),
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .child(Separator::horizontal().color(tokens.header_border_color())),
            )
            .into_any_element()
    }

    /// A content tab: a pill when selected (`ContentTabLabel` in the New
    /// UI), with a close button when `closable`.
    fn render_tab(
        &self,
        tab: GitTab,
        label: &'static str,
        selected: bool,
        closable: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = *cx.ij_tokens().editor_tabs();
        let tool_window = *cx.ij_tokens().tool_window();
        let log = *cx.ij_tokens().vcs_log();
        let background = if active {
            tabs.selected_background()
        } else {
            tabs.selected_inactive_background()
        };
        let border = if active {
            tabs.selected_border_color()
        } else {
            tabs.selected_inactive_background()
        };
        let id = SharedString::from(format!("git-tab-{label}"));
        let close_group = SharedString::from(format!("git-tab-close-{label}"));
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tabs.shape_height(), cx))
            .px(ij_px(log.header_tab_padding(), cx))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .rounded(ij_radius(tabs.shape_arc(), cx))
            .when(selected, |this| this.bg(background).border_color(border))
            .when(!selected, |this| {
                this.hover(move |style| style.bg(tool_window.header_tab_hover_background()))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_tab(tab, cx)))
            .child(label)
            .when(closable, |this| {
                this.child(
                    div()
                        .id(close_group.clone())
                        .group(close_group.clone())
                        .relative()
                        .flex_none()
                        .ml(ij_px(log.header_tab_close_gap(), cx))
                        .size(ij_px(IconSize::Small.base_size() as i32, cx))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.console_open = false;
                            this.tab = GitTab::Log;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .group_hover(close_group.clone(), |style| style.invisible())
                                .child(IjIcon::new(icons::general::CLOSE_SMALL)),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .invisible()
                                .group_hover(close_group, |style| style.visible())
                                .child(IjIcon::new(icons::general::CLOSE_SMALL_HOVERED)),
                        ),
                )
            })
            .into_any_element()
    }

    /// The branches panel's tool strip (`BranchesDashboardTreeComponent`'s
    /// vertical toolbar): hide the panel, New Branch…, Fetch.
    fn render_branch_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.focus.clone();
        let fetch_focus = self.focus.clone();
        let visible = self.branches_visible;
        let vertical = |button: ActionButton, cx: &App| {
            let insets = cx.ij_tokens().vcs().toolbar_button_insets();
            // A vertical toolbar turns the button insets around.
            div()
                .flex_none()
                .pt(ij_px(insets.left, cx))
                .pb(ij_px(insets.right, cx))
                .pl(ij_px(insets.top, cx))
                .pr(ij_px(insets.bottom, cx))
                .child(button)
        };
        toolbar::column(cx)
            .h_full()
            .child(vertical(
                ActionButton::new(
                    "git-branches-toggle",
                    if visible {
                        icons::general::CHEVRON_LEFT
                    } else {
                        icons::general::CHEVRON_RIGHT
                    },
                )
                .tooltip(if visible {
                    "Hide Branches"
                } else {
                    "Show Branches"
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.branches_visible = !this.branches_visible;
                    cx.notify();
                })),
                cx,
            ))
            .child(toolbar::separator_horizontal(cx))
            .child(vertical(
                ActionButton::new("git-branches-new", icons::general::ADD)
                    .tooltip("New Branch…")
                    .on_click(move |_, window, cx| window.focus(&focus, cx))
                    .action("Git.Branch"),
                cx,
            ))
            .child(vertical(
                ActionButton::new("git-branches-fetch", icons::vcs::FETCH)
                    .tooltip("Fetch")
                    .on_click(move |_, window, cx| window.focus(&fetch_focus, cx))
                    .action("Git.Fetch"),
                cx,
            ))
            .into_any_element()
    }

    /// The branches tree's rows: HEAD, then Local and Remote with branch
    /// names split into folders at `/`, filtered by the search field.
    fn branch_rows(&self, cx: &App) -> Vec<BranchRow> {
        let repository = self.repository.read(cx);
        let current = repository
            .head()
            .and_then(|head| head.branch())
            .map(str::to_owned);
        let query = self.branch_input.read(cx).value().trim().to_lowercase();
        let mut rows = vec![BranchRow {
            key: "HEAD".into(),
            depth: 0,
            label: "HEAD (Current Branch)".into(),
            kind: BranchRowKind::Group { expandable: false },
            branch: current.clone(),
        }];
        for (title, kind) in [("Local", BranchKind::Local), ("Remote", BranchKind::Remote)] {
            let mut names: Vec<&str> = repository
                .branches()
                .iter()
                .filter(|branch| branch.kind() == kind)
                .map(|branch| branch.name())
                .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
                .collect();
            if names.is_empty() {
                continue;
            }
            // The current branch first, then by name (folders among them).
            names.sort_by_key(|name| (Some(*name) != current.as_deref(), name.to_owned()));
            rows.push(BranchRow {
                key: title.into(),
                depth: 0,
                label: title.into(),
                kind: BranchRowKind::Group { expandable: true },
                branch: None,
            });
            if self.collapsed_branches.contains(title) {
                continue;
            }
            let mut shown_folders: HashSet<String> = HashSet::new();
            for name in names {
                let parts: Vec<&str> = name.split('/').collect();
                let mut hidden = false;
                for depth in 0..parts.len() - 1 {
                    let key = format!("{title}/{}", parts[..=depth].join("/"));
                    if !hidden && shown_folders.insert(key.clone()) {
                        rows.push(BranchRow {
                            key: key.clone(),
                            depth: depth as i32 + 1,
                            label: parts[depth].to_owned().into(),
                            kind: BranchRowKind::Folder,
                            branch: None,
                        });
                    }
                    hidden |= self.collapsed_branches.contains(&key);
                }
                if hidden {
                    continue;
                }
                rows.push(BranchRow {
                    key: format!("{title}/{name}"),
                    depth: parts.len() as i32,
                    label: parts[parts.len() - 1].to_owned().into(),
                    kind: BranchRowKind::Branch {
                        current: kind == BranchKind::Local && Some(name) == current.as_deref(),
                    },
                    branch: Some(name.to_owned()),
                });
            }
        }
        rows
    }

    fn render_branches(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
        let margin = ij_px(log.search_field_margin(), cx);
        let rows: Vec<AnyElement> = self
            .branch_rows(cx)
            .into_iter()
            .map(|row| self.render_branch_row(row, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(ij_px(log.branches_panel_width(), cx))
            .h_full()
            .child(div().flex_none().p(margin).child(search_input(
                &self.branch_input,
                IjIcon::new(icons::general::SEARCH).into_any_element(),
                None,
                cx,
            )))
            .child(
                div()
                    .id("git-branches-tree")
                    .flex_1()
                    .min_h_0()
                    // IntelliJ's always-shown scroll bars.
                    .overflow_y_scrollbar()
                    .pt(ij_px(log.branch_tree_top(), cx) - margin)
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_branch_row(&self, row: BranchRow, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
        let tree = *cx.ij_tokens().tree();
        let icon_size = IconSize::Small.base_size() as i32;
        let selected = row.branch.is_some()
            && matches!(row.kind, BranchRowKind::Branch { .. })
            && self.filters.branch == row.branch;
        let expandable = matches!(
            row.kind,
            BranchRowKind::Folder | BranchRowKind::Group { expandable: true }
        );
        let expanded = !self.collapsed_branches.contains(&row.key);
        let key = row.key.clone();
        let branch = row.branch.clone();
        let kind = row.kind;
        let current_color = log.current_branch_icon_color();
        let background = cx.ij_tokens().tool_window().background();
        let remote_branch = row.branch.clone().filter(|_| {
            row.key.starts_with("Remote/") && matches!(kind, BranchRowKind::Branch { .. })
        });
        div()
            .id(SharedString::from(format!("git-branches-{}", row.key)))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tree.row_height(), cx))
            .pl(ij_px(
                log.branch_tree_left() + row.depth * log.branch_tree_indent(),
                cx,
            ))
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match kind {
                BranchRowKind::Branch { .. } => {
                    let next = if this.filters.branch == branch {
                        None
                    } else {
                        branch.clone()
                    };
                    this.set_branch_filter(next, cx);
                }
                _ if expandable => {
                    if !this.collapsed_branches.remove(&key) {
                        this.collapsed_branches.insert(key.clone());
                    }
                    cx.notify();
                }
                _ => {}
            }))
            .child(
                div()
                    .flex_none()
                    .w(ij_px(icon_size, cx))
                    .when(expandable, |this| {
                        this.child(IjIcon::new(if expanded {
                            icons::general::CHEVRON_DOWN
                        } else {
                            icons::general::CHEVRON_RIGHT
                        }))
                    }),
            )
            .map(|this| match kind {
                BranchRowKind::Group { .. } => this.child(
                    div()
                        .ml(ij_px(log.branch_group_text_gap(), cx))
                        .child(row.label.clone()),
                ),
                _ => this
                    .child(
                        div()
                            .flex_none()
                            .ml(ij_px(log.branch_icon_gap(), cx))
                            .mr(ij_px(log.branch_text_gap(), cx))
                            .size(ij_px(icon_size, cx))
                            .map(|this| match kind {
                                BranchRowKind::Folder => {
                                    this.child(IjIcon::new(icons::nodes::FOLDER))
                                }
                                BranchRowKind::Branch { current: true } => this.child(tag_icon(
                                    vec![current_color.into()],
                                    true,
                                    background,
                                    cx,
                                )),
                                _ => this.child(IjIcon::new(icons::toolwindows::VCS)),
                            }),
                    )
                    .child(row.label.clone()),
            })
            .map(|this| match remote_branch {
                Some(name) => {
                    let view = cx.entity().downgrade();
                    this.context_menu(move |menu, _, _| {
                        let view = view.clone();
                        let name = name.clone();
                        menu.item(PopupMenuItem::new("Delete").on_click(move |_, _, cx| {
                            let _ = view.update(cx, |_, cx| {
                                cx.emit(LogViewEvent::DeleteRemoteBranch(name.clone()))
                            });
                        }))
                    })
                    .into_any_element()
                }
                None => this.into_any_element(),
            })
    }

    fn render_filter_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let log = *cx.ij_tokens().vcs_log();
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
                        menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                            move |_, _, cx| {
                                let value = value.clone();
                                let _ =
                                    this.update(cx, |this, cx| this.set_branch_filter(value, cx));
                            },
                        ));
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
                        menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                            move |_, _, cx| {
                                let value = value.clone();
                                let _ = this.update(cx, |this, cx| this.set_user_filter(value, cx));
                            },
                        ));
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
                            PopupMenuItem::new(label)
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
        let filter_focus = self.filter_input.clone();
        let margin = ij_px(log.search_field_margin(), cx);
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(ij_px(log.filter_bar_height(), cx))
            .child(
                div()
                    .flex_none()
                    .w(ij_px(log.filter_field_width(), cx))
                    .m(margin)
                    .child(self.render_text_filter(cx)),
            )
            .child(div().w(ij_px(log.filter_bar_gap(), cx) - margin))
            .child(branch_menu)
            .child(user_menu)
            .child(date_menu)
            .child(div().flex_1().min_w_0())
            // The filters that do not fit: Paths.
            .child(
                ActionButton::new("git-filter-more", icons::general::CHEVRON_RIGHT)
                    .tooltip("More Filters")
                    .popup_menu(|menu, _, _| {
                        menu.item(PopupMenuItem::new("Paths: All").checked(true))
                    }),
            )
            .child(div().w(ij_px(log.filter_overflow_gap(), cx)))
            .child(
                toolbar::row(cx)
                    .p_0()
                    .pr(ij_px(cx.ij_tokens().vcs().toolbar_insets().right, cx))
                    .child(toolbar::button(
                        ActionButton::new("git-log-refresh", icons::general::REFRESH)
                            .tooltip("Refresh")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
                        cx,
                    ))
                    .child(toolbar::button(
                        ActionButton::new("git-log-presentation", icons::general::SHOW)
                            .tooltip("View Options")
                            .popup_menu(move |menu, _, _| presentation_menu(menu, this.clone())),
                        cx,
                    ))
                    .child(toolbar::button(
                        ActionButton::new("git-log-go-to", icons::general::SEARCH)
                            .tooltip("Go to Hash/Branch/Tag")
                            .on_click(move |_, window, cx| {
                                filter_focus.update(cx, |input, cx| input.focus(window, cx))
                            }),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// The text filter (`VcsLogTextFilterField`): a history-search field
    /// with the regex and match-case toggles inside.
    fn render_text_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let regex = self.filters.regex;
        let match_case = self.filters.match_case;
        let toggle = |id: &'static str, icon: IconKey, tooltip: &'static str, on: bool| {
            ActionButton::new(id, icon).tooltip(tooltip).selected(on)
        };
        let toggles = div()
            .flex()
            .flex_row()
            .items_center()
            .child(toolbar::button(
                toggle("git-filter-regex", icons::inline::REGEX, "Regex", regex).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_regex(!regex, cx)),
                ),
                cx,
            ))
            .child(toolbar::button(
                toggle(
                    "git-filter-case",
                    icons::inline::MATCH_CASE,
                    "Match Case",
                    match_case,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_match_case(!match_case, cx)
                })),
                cx,
            ))
            .into_any_element();
        search_input(
            &self.filter_input,
            IjIcon::new(icons::inline::SEARCH_HISTORY).into_any_element(),
            Some(toggles),
            cx,
        )
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.visible.len();
        let tokens = *cx.ij_tokens().vcs_log();
        let row_height = ij_px(tokens.row_height(), cx);
        let lanes = if self.history_path.is_none() && self.filters.is_empty() {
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
            .vertical_scrollbar(&self.scroll)
            .context_menu({
                let this = cx.entity().downgrade();
                move |menu, _, cx| commit_menu(menu, this.clone(), cx)
            })
            .into_any_element()
    }

    /// The ref labels of `commit`, as `GitRefManager.groupForTable` groups
    /// them: `HEAD` joins the current branch's label, in front.
    fn label_groups(&self, commit: &CommitId, cx: &App) -> Vec<(String, Vec<Hsla>)> {
        let log = *cx.ij_tokens().vcs_log();
        let labels = self.labels.get(commit).map_or(&[][..], Vec::as_slice);
        let color = |label: &RefLabel| -> Hsla {
            match label {
                RefLabel::Head => log.head_color(),
                RefLabel::LocalBranch(_) => log.local_branch_color(),
                RefLabel::RemoteBranch(_) => log.remote_branch_color(),
                RefLabel::Tag(_) => log.tag_color(),
            }
            .into()
        };
        let has_head =
            labels.contains(&RefLabel::Head) || self.head_commit.as_ref() == Some(commit);
        let current = self
            .repository
            .read(cx)
            .head()
            .and_then(|head| head.branch())
            .map(str::to_owned);
        let mut groups: Vec<(String, Vec<Hsla>)> = Vec::new();
        let mut head_used = false;
        for label in labels {
            match label {
                RefLabel::Head => {}
                RefLabel::LocalBranch(name)
                    if has_head && !head_used && current.as_deref() == Some(name) =>
                {
                    head_used = true;
                    groups.insert(
                        0,
                        (name.clone(), vec![color(&RefLabel::Head), color(label)]),
                    );
                }
                other => groups.push((other.text().to_owned(), vec![color(other)])),
            }
        }
        if has_head && !head_used {
            groups.insert(0, ("HEAD".to_owned(), vec![color(&RefLabel::Head)]));
        }
        groups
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
        // Merge commits are grayed (`MergeCommitsHighlighter`).
        let foreground = if commit.is_merge() && !(selected && focused) {
            text.info_foreground()
        } else {
            foreground
        };
        let row_background = background.unwrap_or(cx.ij_tokens().tool_window().background());
        let graph = (lanes > 0)
            .then(|| self.graph.rows().get(ix).cloned())
            .flatten();
        let is_head_commit = self.head_commit.as_ref() == Some(commit.id());
        let lane_width = graph_lane_width(&log, cx);
        let labels = self.label_groups(commit.id(), cx);
        let id = commit.id().clone();
        let padding = ij_px(log.cell_padding(), cx);
        let author = commit.author();
        let mine = self.user_name.as_deref() == Some(author.name());
        // The author is starred when someone else committed
        // (`VcsUserUtil.isSamePerson` fails).
        let author_text = if author.name() == commit.committer().name()
            && author.email() == commit.committer().email()
        {
            author.name().to_owned()
        } else {
            format!("{}*", author.name())
        };
        let label_size = ij_px(UI_FONT_SIZE - log.label_font_size_decrease(), cx);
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
            .on_mouse_down(MouseButton::Right, {
                let id = id.clone();
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(id.clone(), cx);
                })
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
                        this.child(graph_cell(
                            graph,
                            log,
                            lane_width,
                            is_head_commit,
                            row_background,
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .ml(ij_px_f(
                        log.graph_text_gap() as f32 * log.row_height() as f32
                            / log.graph_base_row_height() as f32,
                        cx,
                    ))
                    .child(commit.subject().to_owned()),
            )
            .when(!labels.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .gap(ij_px(log.label_gap(), cx))
                        .text_size(label_size)
                        .text_color(log.reference_foreground())
                        .children(labels.into_iter().map(|(name, colors)| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ij_px(log.label_icon_text_gap(), cx))
                                .child(tag_icon(colors, false, row_background, cx))
                                .child(name)
                        })),
                )
            })
            .child(
                div()
                    .flex_none()
                    .w(ij_px(log.author_column_width(), cx))
                    .px(padding)
                    .overflow_hidden()
                    .when(mine, |this| this.font_weight(FontWeight::SEMIBOLD))
                    .child(author_text),
            )
            .child(
                div()
                    .flex_none()
                    .w(ij_px(log.date_column_width(), cx))
                    .px(padding)
                    .overflow_hidden()
                    .child(format_date(author.time(), local_offset(author.time()))),
            )
            .into_any_element()
    }

    /// The changes and details of the selected commit, or their empty
    /// texts.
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
            .iter()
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
            let date = format_date(author.time(), local_offset(author.time()));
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
        let empty_text = |label: &'static str, top: i32, cx: &App| {
            div()
                .flex()
                .justify_center()
                .pt(ij_px(top, cx))
                .text_color(text.info_foreground())
                .child(label)
                .into_any_element()
        };
        let has_selection = commit.is_some();
        let toolbar = toolbar::row(cx)
            .child(toolbar::button(
                ActionButton::new("git-details-diff", icons::vcs::DIFF)
                    .tooltip("Show Diff")
                    .disabled(changes.is_empty())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let Some((commit, changes)) = this.details.clone() else {
                            return;
                        };
                        if let Some(change) = changes.into_iter().next() {
                            cx.emit(LogViewEvent::ShowCommitDiff { commit, change });
                        }
                    })),
                cx,
            ))
            .child(div().flex_1())
            .child(toolbar::button(
                ActionButton::new("git-details-expand", icons::general::EXPAND_ALL)
                    .tooltip("Expand All")
                    .disabled(true),
                cx,
            ))
            .child(toolbar::button(
                ActionButton::new("git-details-collapse", icons::general::COLLAPSE_ALL)
                    .tooltip("Collapse All")
                    .disabled(true),
                cx,
            ));
        div()
            .id("git-details")
            .flex()
            .flex_col()
            .flex_none()
            .w(ij_px(log.details_width(), cx))
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .h(relative(log.details_proportion()))
                    .child(toolbar)
                    .child(
                        div()
                            .id("git-details-files")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(has_selection, |this| this.children(file_rows))
                            .when(!has_selection, |this| {
                                this.child(empty_text(
                                    "Select commit to view changes",
                                    log.empty_text_top(),
                                    cx,
                                ))
                            }),
                    ),
            )
            .child(Separator::horizontal())
            .child(
                div()
                    .id("git-details-message")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when_some(message, |this, message| this.child(message))
                    .when(!has_selection, |this| {
                        this.child(empty_text(
                            "Commit details",
                            log.details_empty_text_top(),
                            cx,
                        ))
                    }),
            )
            .into_any_element()
    }

    /// The Console tab: the git commands run in this window and what they
    /// printed.
    fn render_console(&self, cx: &mut Context<Self>) -> AnyElement {
        let editor = *cx.ij_tokens().code_editor();
        let text = *cx.ij_tokens().text();
        let lines = self.repository.read(cx).git().console_lines();
        let padding = ij_px(cx.ij_tokens().vcs_log().cell_padding(), cx);
        div()
            .id("git-console")
            .size_full()
            .overflow_y_scroll()
            .p(padding)
            .font_family(EDITOR_FONT_FAMILY)
            .text_size(ij_px(editor.font_size(), cx))
            .whitespace_nowrap()
            .when(lines.is_empty(), |this| {
                this.text_color(text.info_foreground())
                    .child("No git commands run yet")
            })
            .children(lines.into_iter().map(|line| {
                let command = line.starts_with('[');
                div()
                    .when(!command, |this| this.text_color(text.info_foreground()))
                    .child(line)
            }))
            .into_any_element()
    }
}

/// The view options (`Vcs.Log.PresentationSettings`): the branches panel
/// and the details pane.
/// The commit table's context menu (`Vcs.Log.ContextMenu`): the actions
/// that exist here, in IntelliJ's order.
fn commit_menu(menu: PopupMenu, this: gpui_kit::WeakEntity<LogView>, cx: &App) -> PopupMenu {
    let selected = this
        .upgrade()
        .and_then(|view| view.read(cx).selected.clone());
    let Some(commit) = selected else {
        return menu;
    };
    let item = |label: &'static str, event: fn(CommitId) -> LogViewEvent| {
        let this = this.clone();
        let commit = commit.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(event(commit.clone())));
        })
    };
    let hash = commit.to_string();
    menu.item(
        PopupMenuItem::new("Copy Revision Number").on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(hash.clone()));
        }),
    )
    .item(item("Cherry-Pick", LogViewEvent::CherryPick))
    .separator()
    .item(item("Checkout Revision", LogViewEvent::CheckoutRevision))
    .separator()
    .item(item("New Branch…", LogViewEvent::NewBranchFrom))
}

fn presentation_menu(menu: PopupMenu, this: gpui_kit::WeakEntity<LogView>) -> PopupMenu {
    let Some(view) = this.upgrade() else {
        return menu;
    };
    let (branches, details) = (view.downgrade(), view.downgrade());
    menu.item(
        PopupMenuItem::new("Show Branches").on_click(move |_, _, cx| {
            let _ = branches.update(cx, |view, cx| {
                view.branches_visible = !view.branches_visible;
                cx.notify();
            });
        }),
    )
    .item(
        PopupMenuItem::new("Show Details").on_click(move |_, _, cx| {
            let _ = details.update(cx, |view, cx| {
                view.details_visible = !view.details_visible;
                cx.notify();
            });
        }),
    )
}

/// A search field of the log (`SearchTextField`): `icon` before the text,
/// `suffix` (toggles) inside the right end.
fn search_input(
    state: &Entity<InputState>,
    icon: AnyElement,
    suffix: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let component = *cx.ij_tokens().component();
    let log = *cx.ij_tokens().vcs_log();
    let margin = component.text_field_margin();
    // Toggles at the end reach the border; text alone keeps the margin.
    let right = if suffix.is_some() { 0 } else { margin.right };
    // Extra small: the frame keeps the least end padding after the
    // toggles.
    let input = Input::new(state)
        .xsmall()
        .prefix(icon)
        .when_some(suffix, |input, suffix| input.suffix(suffix));
    // `Input::h` only sizes multi-line inputs: set the style's height.
    Styled::h(input, ij_px(log.search_field_height(), cx))
        .text_size(ij_px(UI_FONT_SIZE, cx))
        .pl(ij_px(margin.right, cx))
        .pr(ij_px(right, cx))
        .gap(ij_px(log.search_field_icon_gap(), cx))
        .bg(component.text_field_background())
        .border_color(component.border_color())
        .rounded(ij_radius(component.arc(), cx))
        .into_any_element()
}

/// The width of one lane at the table's row height
/// (`PaintParameters.getElementWidth`).
fn graph_lane_width(log: &VcsLogTokens, cx: &App) -> Pixels {
    ij_px_f(
        log.lane_width() as f32 * log.row_height() as f32 / log.graph_base_row_height() as f32,
        cx,
    )
}

/// Rounds a diameter down to an odd number of pixels
/// (`PaintUtil.alignToInt(.., FLOOR, ODD)`), as the graph's circles are.
fn odd_floor(diameter: f32) -> f32 {
    let floor = diameter.floor();
    if floor as i32 % 2 == 0 {
        floor - 1.
    } else {
        floor
    }
}

/// One row's graph: the edges and the commit's circle
/// (`SimpleGraphCellPainter`); the current commit is a ring with a dot
/// (`HeadNodePainter`).
fn graph_cell(
    graph: GraphRow,
    log: VcsLogTokens,
    lane_width: Pixels,
    head: bool,
    background: IjColor,
    cx: &App,
) -> AnyElement {
    let scale = log.row_height() as f32 / log.graph_base_row_height() as f32;
    let thickness = ij_px_f(log.line_thickness() * scale, cx);
    let radius = ij_px_f(odd_floor(2. * log.circle_radius() as f32 * scale) / 2., cx);
    let outer_radius = ij_px_f(
        odd_floor(2. * (log.circle_radius() + log.head_node_radius_delta()) as f32 * scale) / 2.,
        cx,
    );
    let delta = ij_px_f((log.head_node_radius_delta() as f32 * scale).floor(), cx);
    let color = move |id: i32| -> Hsla { log.graph_color(id).into() };
    let background: Hsla = background.into();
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
            let mut circle = |radius: Pixels, fill_color: Hsla| {
                let bounds = Bounds::new(
                    point(center.x - radius, center.y - radius),
                    gpui_kit::size(radius * 2., radius * 2.),
                );
                window.paint_quad(fill(bounds, fill_color).corner_radii(radius));
            };
            let node = color(graph.node_color());
            if head {
                circle(outer_radius, node);
                circle(outer_radius - delta, background);
                circle(outer_radius - delta * 2., node);
            } else {
                circle(radius, node);
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// A tag icon on `TagPainter`'s 16px grid: one outlined tag per color,
/// each 2/6.25 of the size right of the one behind it, the front one
/// dotted (`LabelIcon.paintTagsForNewUi`); `filled` paints the current
/// branch's solid tag (`currentBranch.svg`).
fn tag_icon(colors: Vec<Hsla>, filled: bool, background: IjColor, cx: &App) -> AnyElement {
    let log = *cx.ij_tokens().vcs_log();
    let size = log.label_icon_size() as f32;
    let step = size / 6.25 * 2.;
    let count = colors.len().max(1);
    let width = (size + step * (count - 1) as f32).round();
    let background: Hsla = background.into();
    let stroke = ij_px_f(size / 16., cx);
    let unit = ij_px_f(size / 16., cx);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let at = |offset: f32, x: f32, y: f32| {
                point(
                    bounds.left() + unit * (x + offset / (size / 16.)),
                    bounds.top() + unit * y,
                )
            };
            let outline = |offset: f32, mut path: PathBuilder| {
                path.move_to(at(offset, 13.4495, 7.5001));
                path.line_to(at(offset, 7.01028, 13.9394));
                path.cubic_bezier_to(
                    at(offset, 6.30317, 13.9394),
                    at(offset, 6.81502, 14.1347),
                    at(offset, 6.49843, 14.1347),
                );
                path.line_to(at(offset, 2.06053, 9.69679));
                path.cubic_bezier_to(
                    at(offset, 2.06053, 8.98968),
                    at(offset, 1.86527, 9.50152),
                    at(offset, 1.86527, 9.18494),
                );
                path.line_to(at(offset, 8.49978, 2.55035));
                path.cubic_bezier_to(
                    at(offset, 8.92404, 2.40893),
                    at(offset, 8.61106, 2.43907),
                    at(offset, 8.76824, 2.38667),
                );
                path.line_to(at(offset, 12.6363, 2.93926));
                path.cubic_bezier_to(
                    at(offset, 13.0606, 3.36352),
                    at(offset, 12.8563, 2.97069),
                    at(offset, 13.0292, 3.14354),
                );
                path.line_to(at(offset, 13.5909, 7.07584));
                path.cubic_bezier_to(
                    at(offset, 13.4495, 7.5001),
                    at(offset, 13.6132, 7.23163),
                    at(offset, 13.5608, 7.38882),
                );
                path.close();
                path.build().ok()
            };
            let dot = |offset: f32, color: Hsla, window: &mut Window| {
                let center = at(offset, 10.5, 5.5);
                let bounds = Bounds::new(
                    point(center.x - unit, center.y - unit),
                    gpui_kit::size(unit * 2., unit * 2.),
                );
                window.paint_quad(fill(bounds, color).corner_radii(unit));
            };
            for (ix, color) in colors.iter().rev().enumerate() {
                let offset = step * ix as f32;
                let front = ix == count - 1;
                if filled {
                    if let Some(path) = outline(offset, PathBuilder::fill()) {
                        window.paint_path(path, *color);
                    }
                    if let Some(path) = outline(offset, PathBuilder::stroke(stroke)) {
                        window.paint_path(path, *color);
                    }
                    dot(offset, background, window);
                    continue;
                }
                if let Some(path) = outline(offset, PathBuilder::fill()) {
                    window.paint_path(path, background);
                }
                if let Some(path) = outline(offset, PathBuilder::stroke(stroke)) {
                    window.paint_path(path, *color);
                }
                if front {
                    dot(offset, *color, window);
                }
            }
        },
    )
    .flex_none()
    .w(ij_px_f(width, cx))
    .h(ij_px_f(size, cx))
    .into_any_element()
}

/// The local time zone's offset at `seconds`, in seconds east of UTC: the
/// log shows times in the system zone, as `DateFormatUtil` does.
pub fn local_offset(seconds: i64) -> i32 {
    jiff::Timestamp::from_second(seconds)
        .map(|time| jiff::tz::TimeZone::system().to_offset(time).seconds())
        .unwrap_or(0)
}

/// Whether the system formats dates the US way (`LC_TIME`, then `LC_ALL`,
/// then `LANG`, as IntelliJ's system date format follows).
fn us_dates() -> bool {
    ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .is_some_and(|locale| locale.starts_with("en_US") || locale == "C" || locale == "POSIX")
}

/// Formats a commit time as IntelliJ's log does with the system's date
/// format (`DateFormatUtil.formatDateTime`), at `offset` seconds east of
/// UTC: `03/03/2026, 20:00` in most locales, `3/3/26, 8:00 PM` in the US.
pub fn format_date(seconds: i64, offset: i32) -> String {
    format_date_as(seconds, offset, us_dates())
}

fn format_date_as(seconds: i64, offset: i32, us: bool) -> String {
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
    if !us {
        return format!("{day:02}/{month:02}/{year}, {hour:02}:{minute:02}");
    }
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
        let header = self.render_header(active, cx);
        let body =
            match self.tab {
                GitTab::Console => self.render_console(cx),
                GitTab::Log => {
                    let strip = self.render_branch_strip(cx);
                    let branches = (self.branches_visible && self.history_path.is_none())
                        .then(|| self.render_branches(cx));
                    let filters = self.render_filter_bar(cx);
                    let table = self.render_table(cx);
                    let details = self.details_visible.then(|| self.render_details(cx));
                    div()
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .size_full()
                        .child(strip)
                        .child(Separator::vertical())
                        .when_some(branches, |this, branches| {
                            this.child(branches).child(Separator::vertical())
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .when_some(self.history_path.clone(), |el, path| {
                                    el.child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .items_center()
                                            .px_2()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(format!("File history — {path}")),
                                            )
                                            .child(
                                                crate::PushButton::new(
                                                    "git-log-all",
                                                    "Show All Commits",
                                                )
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.show_history(None, window, cx)
                                                })),
                                            ),
                                    )
                                })
                                .when(self.history_path.is_none(), |el| el.child(filters))
                                .child(table),
                        )
                        .when_some(details, |this, details| {
                            this.child(Separator::vertical()).child(details)
                        })
                        .into_any_element()
                }
            };
        let tokens = cx.ij_tokens();
        div()
            .id("git-log-view")
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.tool_window().background())
            .text_color(tokens.tree().foreground())
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_like_intellij() {
        // 2026-03-02 10:00 UTC.
        assert_eq!(
            format_date_as(1_772_445_600, 0, true),
            "3/2/26, 10:00\u{202F}AM"
        );
        assert_eq!(
            format_date_as(1_772_445_600 + 5 * 3600, 0, true),
            "3/2/26, 3:00\u{202F}PM"
        );
        assert_eq!(format_date_as(0, 3600, true), "1/1/70, 1:00\u{202F}AM");
        assert_eq!(
            format_date_as(1_772_445_600, 2 * 3600, false),
            "02/03/2026, 12:00"
        );
    }
}
