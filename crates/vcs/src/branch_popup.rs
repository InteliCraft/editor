//! The Git branches popup the header's VCS widget opens
//! (`GitBranchesTreePopup`): a search field, the repository actions, then
//! the Recent, Local and Remote branches, each with its own actions in a
//! second step to the right.

use actions::{ActiveKeymap, display_shortcut};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, Render,
    ScrollHandle, SharedString, Subscription, WeakEntity, Window, div,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{JbPopup, SearchField, Separator};

use crate::Repository;
use crate::branch_dialog::{self, BranchDialogKind};
use crate::git::model::BranchKind;
use crate::session::VcsSession;

/// The key context of the popup.
pub const KEY_CONTEXT: &str = "GitBranchesPopup";

gpui_kit::actions!(
    git_branches_popup,
    [
        /// Selects the next row.
        SelectNext,
        /// Selects the previous row.
        SelectPrevious,
        /// Runs the selected row: an action, or Checkout for a branch.
        Confirm,
        /// Opens the selected branch's actions.
        OpenStep,
        /// Closes the branch actions, or the popup.
        Close,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("right", OpenStep, context),
        KeyBinding::new("escape", Close, context),
        KeyBinding::new("left", Close, context),
    ]);
}

/// A repository action at the top of the popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupAction {
    UpdateProject,
    Commit,
    Push,
    NewBranch,
    CheckoutRevision,
}

impl PopupAction {
    const ALL: [Self; 5] = [
        Self::UpdateProject,
        Self::Commit,
        Self::Push,
        Self::NewBranch,
        Self::CheckoutRevision,
    ];

    fn text(self) -> &'static str {
        match self {
            Self::UpdateProject => "Update Project…",
            Self::Commit => "Commit…",
            Self::Push => "Push…",
            Self::NewBranch => "New Branch…",
            Self::CheckoutRevision => "Checkout Tag or Revision…",
        }
    }

    fn action_id(self) -> &'static str {
        match self {
            Self::UpdateProject => "Vcs.UpdateProject",
            Self::Commit => "CheckinProject",
            Self::Push => "Vcs.Push",
            Self::NewBranch => "Git.Branch",
            Self::CheckoutRevision => "Git.CheckoutRevision",
        }
    }

    fn icon(self) -> Option<IconKey> {
        match self {
            Self::UpdateProject => Some(icons::vcs::UPDATE),
            Self::Commit => Some(icons::vcs::COMMIT),
            Self::Push => Some(icons::vcs::PUSH),
            Self::NewBranch => Some(icons::general::ADD),
            Self::CheckoutRevision => None,
        }
    }
}

/// A branch action in the second step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchAction {
    Checkout,
    NewBranchFrom,
    Rename,
    Delete,
}

impl BranchAction {
    fn text(self, branch: &str) -> String {
        match self {
            Self::Checkout => "Checkout".to_owned(),
            Self::NewBranchFrom => format!("New Branch from '{branch}'…"),
            Self::Rename => "Rename…".to_owned(),
            Self::Delete => "Delete".to_owned(),
        }
    }
}

/// One row of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PopupRow {
    Action(PopupAction),
    Separator,
    Header(&'static str),
    Branch {
        name: String,
        kind: BranchKind,
        current: bool,
        /// Under "Recent": keyed apart from the same branch under "Local".
        recent: bool,
    },
}

impl PopupRow {
    fn is_selectable(&self) -> bool {
        matches!(self, Self::Action(_) | Self::Branch { .. })
    }
}

/// The popup's content.
pub struct BranchPopup {
    session: WeakEntity<VcsSession>,
    repository: Entity<Repository>,
    query: Entity<InputState>,
    rows: Vec<PopupRow>,
    selected: Option<usize>,
    /// The branch row whose actions are open, and the selected action.
    step: Option<(usize, usize)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl BranchPopup {
    pub fn new(
        session: WeakEntity<VcsSession>,
        repository: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.rebuild(cx);
                }
            }),
            cx.observe(&repository, |this, _, cx| this.rebuild(cx)),
        ];
        let mut this = Self {
            session,
            repository,
            query,
            rows: Vec::new(),
            selected: None,
            step: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.rebuild(cx);
        this
    }

    /// The rows shown for the current query.
    pub fn rows(&self) -> &[PopupRow] {
        &self.rows
    }

    pub fn query_input(&self) -> &Entity<InputState> {
        &self.query
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_lowercase();
        let repository = self.repository.read(cx);
        let current = repository
            .head()
            .and_then(|head| head.branch())
            .map(str::to_owned);
        let matches = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
        let mut rows = Vec::new();
        if query.is_empty() {
            rows.extend(PopupAction::ALL.into_iter().map(PopupRow::Action));
        }
        let branch = |name: &str, kind, recent| PopupRow::Branch {
            name: name.to_owned(),
            kind,
            current: kind == BranchKind::Local && Some(name) == current.as_deref(),
            recent,
        };
        let recent: Vec<PopupRow> = repository
            .recent_branches()
            .iter()
            .filter(|name| matches(name))
            .map(|name| branch(name, BranchKind::Local, true))
            .collect();
        for (header, group) in [
            ("Recent", recent),
            (
                "Local",
                repository
                    .branches()
                    .iter()
                    .filter(|b| b.kind() == BranchKind::Local && matches(b.name()))
                    .map(|b| branch(b.name(), BranchKind::Local, false))
                    .collect(),
            ),
            (
                "Remote",
                repository
                    .branches()
                    .iter()
                    .filter(|b| b.kind() == BranchKind::Remote && matches(b.name()))
                    .map(|b| branch(b.name(), BranchKind::Remote, false))
                    .collect(),
            ),
        ] {
            if group.is_empty() {
                continue;
            }
            if !rows.is_empty() {
                rows.push(PopupRow::Separator);
            }
            rows.push(PopupRow::Header(header));
            rows.extend(group);
        }
        self.rows = rows;
        self.step = None;
        // A search selects its first branch; otherwise nothing is selected
        // until the keyboard moves.
        self.selected = if query.is_empty() {
            None
        } else {
            self.rows
                .iter()
                .position(|row| matches!(row, PopupRow::Branch { .. }))
        };
        cx.notify();
    }

    fn branch_actions(&self, row: usize) -> Vec<BranchAction> {
        let Some(PopupRow::Branch { kind, current, .. }) = self.rows.get(row) else {
            return Vec::new();
        };
        match (kind, current) {
            (BranchKind::Local, true) => vec![BranchAction::NewBranchFrom, BranchAction::Rename],
            (BranchKind::Local, false) => vec![
                BranchAction::Checkout,
                BranchAction::NewBranchFrom,
                BranchAction::Rename,
                BranchAction::Delete,
            ],
            (BranchKind::Remote, _) => vec![
                BranchAction::Checkout,
                BranchAction::NewBranchFrom,
                BranchAction::Delete,
            ],
        }
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some((row, action)) = self.step {
            let count = self.branch_actions(row).len();
            if count > 0 {
                let next = if forward {
                    (action + 1) % count
                } else {
                    (action + count - 1) % count
                };
                self.step = Some((row, next));
                cx.notify();
            }
            return;
        }
        let selectable: Vec<usize> = (0..self.rows.len())
            .filter(|ix| self.rows[*ix].is_selectable())
            .collect();
        if selectable.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|selected| selectable.iter().position(|ix| *ix == selected));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => selectable.len() - 1,
            (Some(at), true) => (at + 1) % selectable.len(),
            (Some(at), false) => (at + selectable.len() - 1) % selectable.len(),
        };
        self.selected = Some(selectable[next]);
        self.scroll.scroll_to_item(selectable[next]);
        cx.notify();
    }

    /// Opens the branch actions of `row`.
    pub fn open_step(&mut self, row: usize, cx: &mut Context<Self>) {
        if matches!(self.rows.get(row), Some(PopupRow::Branch { .. })) {
            self.selected = Some(row);
            self.step = Some((row, 0));
            cx.notify();
        }
    }

    /// Runs the popup action, closing the popup.
    pub fn run_action(&mut self, action: PopupAction, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        let id = action.action_id();
        window.defer(cx, move |window, cx| {
            actions::run_action(id, window, cx);
        });
    }

    /// Runs `action` on the branch of `row`, closing the popup.
    pub fn run_branch_action(
        &mut self,
        row: usize,
        action: BranchAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PopupRow::Branch { name, kind, .. }) = self.rows.get(row).cloned() else {
            return;
        };
        window.close_dialog(cx);
        let repository = self.repository.clone();
        let session = self.session.clone();
        match action {
            BranchAction::Checkout => repository.update(cx, |repository, cx| {
                let title = format!("Checked out {name}");
                match kind {
                    BranchKind::Local => repository.run(
                        title,
                        move |git| async move { git.checkout(&name).await },
                        cx,
                    ),
                    BranchKind::Remote => {
                        let local = name
                            .split_once('/')
                            .map_or(name.clone(), |(_, rest)| rest.to_owned());
                        let local_exists = repository
                            .branches()
                            .iter()
                            .any(|b| b.kind() == BranchKind::Local && b.name() == local);
                        repository.run(
                            title,
                            move |git| async move {
                                if local_exists {
                                    git.checkout(&local).await
                                } else {
                                    git.checkout_remote(&name, &local).await
                                }
                            },
                            cx,
                        )
                    }
                };
            }),
            BranchAction::NewBranchFrom => {
                window.defer(cx, move |window, cx| {
                    if let Some(session) = session.upgrade() {
                        session
                            .update(cx, |session, cx| session.new_branch(Some(name), window, cx));
                    }
                });
            }
            BranchAction::Rename => {
                window.defer(cx, move |window, cx| {
                    branch_dialog::open(
                        BranchDialogKind::Rename { old: name.clone() },
                        format!("Rename Branch {name}"),
                        repository,
                        window,
                        cx,
                    );
                });
            }
            BranchAction::Delete if kind == BranchKind::Remote => {
                window.defer(cx, move |window, cx| {
                    if let Some(session) = session.upgrade() {
                        session.update(cx, |session, cx| {
                            session.delete_remote_branch(name, window, cx)
                        });
                    }
                });
            }
            BranchAction::Delete => repository.update(cx, |repository, cx| {
                repository.run(
                    format!("Deleted branch {name}"),
                    move |git| async move { git.delete_branch(&name).await },
                    cx,
                );
            }),
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, action)) = self.step {
            if let Some(action) = self.branch_actions(row).get(action).copied() {
                self.run_branch_action(row, action, window, cx);
            }
            return;
        }
        match self.selected.and_then(|ix| self.rows.get(ix)).cloned() {
            Some(PopupRow::Action(action)) => self.run_action(action, window, cx),
            Some(PopupRow::Branch { current: false, .. }) => {
                let row = self.selected.unwrap_or_default();
                self.run_branch_action(row, BranchAction::Checkout, window, cx);
            }
            Some(PopupRow::Branch { current: true, .. }) => {
                let row = self.selected.unwrap_or_default();
                self.open_step(row, cx);
            }
            _ => {}
        }
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.step.take().is_some() {
            cx.notify();
        } else {
            window.close_dialog(cx);
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let text = *cx.ij_tokens().text();
        match &self.rows[ix] {
            PopupRow::Separator => div()
                .py(ij_px(popup.separator_insets().top, cx))
                .px(ij_px(popup.selection_inset(), cx))
                .child(Separator::horizontal())
                .into_any_element(),
            PopupRow::Header(title) => div()
                .h(ij_px(list.row_height(), cx))
                .flex()
                .items_center()
                .px(ij_px(
                    popup.selection_inset() + popup.selection_inner_insets().left,
                    cx,
                ))
                .text_color(text.info_foreground())
                .child(*title)
                .into_any_element(),
            PopupRow::Action(action) => {
                let shortcut = ActiveKeymap::get(cx)
                    .and_then(|keymap| keymap.shortcuts(action.action_id()).first())
                    .map(|shortcut| SharedString::from(display_shortcut(shortcut)));
                let action = *action;
                self.row_frame(
                    ("git-popup-action", ix),
                    ix,
                    Some(action.icon()),
                    action.text().into(),
                    shortcut.map(|s| div().child(s).into_any_element()),
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.run_action(action, window, cx)),
                )
                .into_any_element()
            }
            PopupRow::Branch {
                name,
                kind,
                current,
                recent,
            } => {
                let id = SharedString::from(format!(
                    "git-branch-{}-{}",
                    if *recent { "recent" } else { "all" },
                    name
                ));
                // The current branch is starred, as IntelliJ marks it.
                let icon = current.then_some(icons::nodes::STAR);
                let chevron = IjIcon::new(icons::general::CHEVRON_RIGHT)
                    .size(IconSize::Small)
                    .into_any_element();
                let _ = kind;
                self.row_frame(id, ix, Some(icon), name.clone().into(), Some(chevron), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_step(ix, cx)))
                    .into_any_element()
            }
        }
    }

    /// A selectable row: an optional icon slot, the text and a trailing
    /// element, with the popup selection shape (`Popup.Selection.*`).
    fn row_frame(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        ix: usize,
        icon: Option<Option<IconKey>>,
        label: SharedString,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let text = *cx.ij_tokens().text();
        let inner = popup.selection_inner_insets();
        let selected = self.selected == Some(ix) || self.step.is_some_and(|(row, _)| row == ix);
        let foreground = if selected {
            list.selection_foreground()
        } else {
            list.foreground()
        };
        let secondary = if selected {
            list.selection_foreground()
        } else {
            text.info_foreground()
        };
        let icon_size = ij_px(IconSize::Small.base_size() as i32, cx);
        div().id(id).px(ij_px(popup.selection_inset(), cx)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .h(ij_px(list.row_height(), cx))
                .pl(ij_px(inner.left, cx))
                .pr(ij_px(inner.right, cx))
                .gap(ij_px(popup.icon_gap(), cx))
                .rounded(ij_radius(popup.selection_arc(), cx))
                .whitespace_nowrap()
                .text_color(foreground)
                .when(selected, |this| this.bg(list.selection_background()))
                .when(!selected, |this| {
                    this.hover(|this| this.bg(list.hover_background()))
                })
                .when_some(icon, |this, icon| {
                    this.child(
                        div()
                            .flex_none()
                            .size(icon_size)
                            .when_some(icon, |this, icon| this.child(IjIcon::new(icon))),
                    )
                })
                .child(div().flex_1().min_w_0().overflow_hidden().child(label))
                .when_some(trailing, |this, trailing| {
                    this.child(div().flex_none().text_color(secondary).child(trailing))
                }),
        )
    }

    fn render_step(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (row, selected) = self.step?;
        let PopupRow::Branch { name, .. } = self.rows.get(row)? else {
            return None;
        };
        let list = *cx.ij_tokens().list();
        let popup = *cx.ij_tokens().popup();
        let vcs = *cx.ij_tokens().vcs();
        let rows: Vec<AnyElement> = self
            .branch_actions(row)
            .into_iter()
            .enumerate()
            .map(|(ix, action)| {
                let is_selected = ix == selected;
                div()
                    .id(SharedString::from(format!("git-branch-action-{ix}")))
                    .px(ij_px(popup.selection_inset(), cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_branch_action(row, action, window, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(ij_px(list.row_height(), cx))
                            .px(ij_px(popup.selection_inner_insets().left, cx))
                            .rounded(ij_radius(popup.selection_arc(), cx))
                            .whitespace_nowrap()
                            .text_color(if is_selected {
                                list.selection_foreground()
                            } else {
                                list.foreground()
                            })
                            .when(is_selected, |this| this.bg(list.selection_background()))
                            .when(!is_selected, |this| {
                                this.hover(|this| this.bg(list.hover_background()))
                            })
                            .child(action.text(name)),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            JbPopup::new()
                .w(ij_px(vcs.popup_step_width(), cx))
                .py(ij_px(popup.body_top_inset(), cx))
                .children(rows)
                .into_any_element(),
        )
    }
}

impl Focusable for BranchPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BranchPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vcs = *cx.ij_tokens().vcs();
        let popup = *cx.ij_tokens().popup();
        let rows: Vec<AnyElement> = (0..self.rows.len())
            .map(|ix| self.render_row(ix, cx))
            .collect();
        let empty = self.rows.is_empty();
        let step = self.render_step(cx);
        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(true, cx)))
            .on_action(
                cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(false, cx)),
            )
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(|this, _: &OpenStep, _, cx| {
                if let Some(row) = this.selected {
                    this.open_step(row, cx);
                }
            }))
            .on_action(cx.listener(Self::close))
            .flex()
            .flex_row()
            .items_start()
            .gap(ij_px(vcs.popup_step_gap(), cx))
            .child(
                JbPopup::new()
                    .w(ij_px(vcs.branch_popup_width(), cx))
                    .child(
                        div()
                            .p(ij_px(popup.selection_inset(), cx))
                            .child(SearchField::new(&self.query)),
                    )
                    .child(
                        div()
                            .id("git-branches-rows")
                            .max_h(ij_px(vcs.branch_popup_max_height(), cx))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pb(ij_px(popup.body_bottom_inset(), cx))
                            .children(rows)
                            .when(empty, |this| {
                                this.child(
                                    div()
                                        .p(ij_px(vcs.empty_text_padding(), cx))
                                        .text_color(cx.ij_tokens().text().info_foreground())
                                        .child("No branches found"),
                                )
                            }),
                    ),
            )
            .children(step)
    }
}

/// Opens the popup for `repository` under `anchor`, the header's VCS
/// widget (`JBPopup.showUnderneathOf`), or under the header's left end
/// when the widget has not been laid out; returns its content.
pub fn open(
    session: WeakEntity<VcsSession>,
    repository: Entity<Repository>,
    anchor: Option<gpui_kit::Bounds<gpui_kit::Pixels>>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<BranchPopup> {
    let view = cx.new(|cx| BranchPopup::new(session, repository, window, cx));
    let tokens = cx.ij_tokens();
    let offset = ij_px(tokens.vcs().branch_popup_offset(), cx);
    let position = match anchor {
        Some(widget) => gpui_kit::point(widget.left(), widget.bottom() + offset),
        None => gpui_kit::point(
            gpui_kit::Pixels::ZERO,
            ij_px(tokens.main_toolbar().height(), cx) + offset,
        ),
    };
    let focus = view.read(cx).query_input().read(cx).focus_handle(cx);
    crate::overlay::open_anchored(position, view.clone().into(), focus, window, cx);
    view
}
