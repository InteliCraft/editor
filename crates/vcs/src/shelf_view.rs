//! The Shelf: the Shelve Changes dialog, and the Shelf tab of the Commit
//! tool window (`ShelvedChangesViewManager`): the shelved change lists,
//! newest first, each with its files, and Unshelve, Delete and Show Diff.

use std::collections::HashSet;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, MouseButton, Render, SharedString, Subscription, WeakEntity, Window, div,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::ActionButton;

use crate::git::cli::GitOutput;
use crate::git::model::{ChangeKind, FileChange};
use crate::git::shelf::{self, ShelvedChangeList};
use crate::toolbar;
use crate::widgets::PushButton;
use crate::{Repository, RepositoryEvent};

/// The title of a shelve operation, and of its notification.
pub(crate) const SHELVED: &str = "Changes shelved successfully";

/// A row of the Shelf tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ShelfNode {
    /// A change list, by its folder name.
    List(String),
    /// A file of a list: the list's folder name and the path.
    File(String, String),
}

impl ShelfNode {
    fn list(&self) -> &str {
        match self {
            Self::List(list) | Self::File(list, _) => list,
        }
    }

    fn element_id(&self) -> ElementId {
        match self {
            Self::List(list) => SharedString::from(format!("shelf-list-{list}")).into(),
            Self::File(list, path) => {
                SharedString::from(format!("shelf-file-{list}/{path}")).into()
            }
        }
    }
}

/// One row of the tree as it is drawn.
struct ShelfRow {
    node: ShelfNode,
    depth: i32,
    label: SharedString,
    secondary: Option<SharedString>,
    icon: ij_assets::IconKey,
    expandable: bool,
}

/// What the Shelf asks its owner for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShelfViewEvent {
    /// Show the shelved version of `path` against `HEAD`.
    ShowDiff {
        list: ShelvedChangeList,
        path: String,
    },
}

/// The Shelf tab's content.
pub struct ShelfView {
    repository: Entity<Repository>,
    lists: Vec<ShelvedChangeList>,
    selected: Option<ShelfNode>,
    collapsed: HashSet<String>,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<ShelfViewEvent> for ShelfView {}

impl ShelfView {
    pub fn new(repository: Entity<Repository>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&repository, |this, _, event, cx| {
            if matches!(event, RepositoryEvent::OperationFinished { .. }) {
                this.reload(cx);
            }
        });
        let mut this = Self {
            repository,
            lists: Vec::new(),
            selected: None,
            // Lists start collapsed, as IntelliJ's shelf tree does.
            collapsed: HashSet::new(),
            focus: cx.focus_handle().tab_stop(true),
            _subscription: subscription,
        };
        this.reload(cx);
        this
    }

    /// Reads the shelf folder again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let root = self.repository.read(cx).root().to_path_buf();
        self.lists = shelf::list(&root);
        let known: HashSet<&str> = self.lists.iter().map(|list| list.name()).collect();
        if self
            .selected
            .as_ref()
            .is_some_and(|node| !known.contains(node.list()))
        {
            self.selected = None;
        }
        cx.notify();
    }

    /// The shelved lists, newest first.
    pub fn lists(&self) -> &[ShelvedChangeList] {
        &self.lists
    }

    pub fn selected(&self) -> Option<&ShelfNode> {
        self.selected.as_ref()
    }

    pub fn select(&mut self, node: ShelfNode, cx: &mut Context<Self>) {
        self.selected = Some(node);
        cx.notify();
    }

    fn selected_list(&self) -> Option<ShelvedChangeList> {
        let name = self.selected.as_ref()?.list();
        self.lists.iter().find(|list| list.name() == name).cloned()
    }

    /// Unshelve: applies the selected list and removes it from the shelf.
    pub fn unshelve(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.selected_list() else {
            return;
        };
        self.repository.update(cx, |repository, cx| {
            repository.run(
                "Unshelve Changes",
                move |git| async move {
                    shelf::unshelve(&git, &list).await?;
                    Ok(GitOutput::default())
                },
                cx,
            );
        });
    }

    /// Delete: removes the selected list from the shelf.
    pub fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.selected_list() else {
            return;
        };
        match shelf::delete(&list) {
            Ok(()) => self.reload(cx),
            Err(error) => log::warn!("cannot delete the shelved list: {error:#}"),
        }
    }

    /// Show Diff: the selected file, or every file of the selected list.
    pub fn show_diff(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.selected_list() else {
            return;
        };
        let paths: Vec<String> = match &self.selected {
            Some(ShelfNode::File(_, path)) => vec![path.clone()],
            _ => list.files().to_vec(),
        };
        for path in paths {
            cx.emit(ShelfViewEvent::ShowDiff {
                list: list.clone(),
                path,
            });
        }
    }

    fn toggle(&mut self, list: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(list) {
            self.collapsed.insert(list.to_owned());
        }
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_selection = self.selected.is_some();
        // `ShelvedChangesToolbar` with the shared Show Diff, and Delete.
        toolbar::row(cx)
            .child(toolbar::button(
                ActionButton::new("shelf-unshelve", icons::vcs::UNSHELVE)
                    .tooltip("Unshelve")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.unshelve(cx))),
                cx,
            ))
            .child(toolbar::button(
                ActionButton::new("shelf-show-diff", icons::vcs::DIFF)
                    .tooltip("Show Diff")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show_diff(cx))),
                cx,
            ))
            .child(toolbar::separator(cx))
            .child(toolbar::button(
                ActionButton::new("shelf-delete", icons::general::DELETE)
                    .tooltip("Delete")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.delete(cx))),
                cx,
            ))
            .into_any_element()
    }

    fn render_row(&self, row: ShelfRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let ShelfRow {
            node,
            depth,
            label,
            secondary,
            icon,
            expandable,
        } = row;
        let tree = *cx.ij_tokens().tree();
        let text = *cx.ij_tokens().text();
        let vcs = *cx.ij_tokens().vcs();
        let selected = self.selected.as_ref() == Some(&node);
        let (background, foreground) = match (selected, focused) {
            (true, true) => (
                Some(tree.selection_background()),
                tree.selection_foreground(),
            ),
            (true, false) => (
                Some(tree.selection_inactive_background()),
                tree.selection_inactive_foreground(),
            ),
            _ => (None, tree.foreground()),
        };
        let secondary_color = if selected && focused {
            foreground
        } else {
            text.info_foreground()
        };
        let chevron = IconSize::Small.base_size() as i32;
        let expanded = !self.collapsed.contains(node.list());
        let click_node = node.clone();
        let press_node = node.clone();
        let toggle_list = node.list().to_owned();
        div()
            .id(node.element_id())
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tree.row_height(), cx))
            .mx(ij_px(tree.content_insets().left, cx))
            .pl(ij_px(depth * vcs.change_tree_indent(), cx))
            .rounded(ij_radius(tree.selection_arc(), cx))
            .when_some(background, |this, bg| this.bg(bg))
            .when(background.is_none(), |this| {
                this.hover(|this| this.bg(tree.hover_background()))
            })
            .whitespace_nowrap()
            .overflow_hidden()
            .text_color(foreground)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(press_node.clone(), cx);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select(click_node.clone(), cx);
                if event.click_count() == 2 {
                    match &click_node {
                        ShelfNode::List(list) => this.toggle(list, cx),
                        ShelfNode::File(..) => this.show_diff(cx),
                    }
                }
            }))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "shelf-chevron-{toggle_list}-{depth}"
                    )))
                    .flex_none()
                    .w(ij_px(chevron, cx))
                    .when(expandable, |el| {
                        el.child(IjIcon::new(if expanded {
                            icons::general::CHEVRON_DOWN
                        } else {
                            icons::general::CHEVRON_RIGHT
                        }))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle(&toggle_list, cx)
                            },
                        ))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .ml(ij_px(vcs.check_box_gap(), cx))
                    .mr(ij_px(vcs.change_icon_text_gap(), cx))
                    .child(IjIcon::new(icon)),
            )
            .child(div().child(label))
            .when_some(secondary, |this, secondary| {
                this.child(
                    div()
                        .ml(ij_px(vcs.secondary_text_gap(), cx))
                        .text_color(secondary_color)
                        .child(secondary),
                )
            })
            .into_any_element()
    }
}

fn shelf_menu(menu: PopupMenu, view: WeakEntity<ShelfView>) -> PopupMenu {
    let item = |label: &'static str, run: fn(&mut ShelfView, &mut Context<ShelfView>)| {
        let view = view.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = view.update(cx, run);
        })
    };
    menu.item(item("Unshelve", ShelfView::unshelve))
        .item(item("Show Diff", ShelfView::show_diff))
        .separator()
        .item(item("Delete", ShelfView::delete))
}

impl Focusable for ShelfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShelfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let toolbar = self.render_toolbar(cx);
        let mut rows = Vec::new();
        for list in self.lists.clone() {
            let name = list.name().to_owned();
            let seconds = list.date() / 1000;
            let date = crate::format_date(seconds, crate::log_view::local_offset(seconds));
            let row = ShelfRow {
                node: ShelfNode::List(name.clone()),
                depth: 0,
                label: list.description().to_owned().into(),
                secondary: Some(date.into()),
                icon: icons::vcs::SHELVE,
                expandable: true,
            };
            rows.push(self.render_row(row, focused, cx));
            if self.collapsed.contains(&name) {
                continue;
            }
            for path in list.files() {
                let change = FileChange::new(path.clone(), ChangeKind::Modified);
                let dir = change.dir().to_owned();
                let row = ShelfRow {
                    node: ShelfNode::File(name.clone(), path.clone()),
                    depth: 1,
                    label: change.file_name().to_owned().into(),
                    secondary: (!dir.is_empty()).then(|| dir.into()),
                    icon: crate::commit_view::file_icon(&change),
                    expandable: false,
                };
                rows.push(self.render_row(row, focused, cx));
            }
        }
        let view = cx.entity().downgrade();
        let tree_top = cx.ij_tokens().vcs().commit_tree_top();
        div()
            .id("shelf-view")
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .id("shelf-tree")
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .pt(ij_px(tree_top, cx))
                    .children(rows)
                    .context_menu(move |menu, _, _| shelf_menu(menu, view.clone())),
            )
    }
}

/// The Shelve Changes dialog: a name for the change list.
pub struct ShelveDialog {
    repository: Entity<Repository>,
    changes: Vec<FileChange>,
    name: Entity<InputState>,
    error: Option<SharedString>,
    _subscription: Subscription,
}

impl ShelveDialog {
    pub fn new(
        repository: Entity<Repository>,
        changes: Vec<FileChange>,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(initial, window, cx);
            state
        });
        let subscription =
            cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.confirm(window, cx),
                InputEvent::Change => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            });
        Self {
            repository,
            changes,
            name,
            error: None,
            _subscription: subscription,
        }
    }

    pub fn name_input(&self) -> &Entity<InputState> {
        &self.name
    }

    /// Shelves the changes under the name and closes the dialog.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.error = Some("Enter a name".into());
            cx.notify();
            return;
        }
        shelve_now(&self.repository, &self.changes, name, cx);
        window.close_dialog(cx);
    }
}

/// Shelves `changes` as `name`, then rolls them back.
pub(crate) fn shelve_now(
    repository: &Entity<Repository>,
    changes: &[FileChange],
    name: String,
    cx: &mut App,
) {
    let mut tracked = Vec::new();
    let mut added = Vec::new();
    let mut unversioned = Vec::new();
    for change in changes {
        match change.kind() {
            ChangeKind::Unversioned => unversioned.push(change.path().to_owned()),
            ChangeKind::Added => {
                added.push(change.path().to_owned());
                tracked.push(change.path().to_owned());
            }
            ChangeKind::Renamed => {
                added.push(change.path().to_owned());
                tracked.push(change.path().to_owned());
                if let Some(old) = change.old_path() {
                    tracked.push(old.to_owned());
                }
            }
            _ => tracked.push(change.path().to_owned()),
        }
    }
    repository.update(cx, |repository, cx| {
        repository.run(
            SHELVED,
            move |git| async move {
                shelf::shelve(&git, &name, &tracked, &added, &unversioned).await?;
                Ok(GitOutput::default())
            },
            cx,
        );
    });
}

impl Focusable for ShelveDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.read(cx).focus_handle(cx)
    }
}

impl Render for ShelveDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let vcs = *tokens.vcs();
        let text = *tokens.text();
        let confirm = cx.entity().downgrade();
        let count = self.changes.len();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(vcs.dialog_gap(), cx))
            .text_color(text.foreground())
            .child(div().text_color(text.info_foreground()).child(match count {
                1 => "1 file".to_owned(),
                n => format!("{n} files"),
            }))
            .child(div().child("Name:"))
            .child(
                div()
                    .w(ij_px(vcs.new_branch_field_width(), cx))
                    .child(Input::new(&self.name)),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_color(text.error_foreground()).child(error))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(ij_px(vcs.commit_button_gap(), cx))
                    .pt(ij_px(vcs.dialog_gap(), cx))
                    .child(
                        PushButton::new("shelve-dialog-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        PushButton::new("shelve-dialog-confirm", "Shelve Changes")
                            .default_button(true)
                            .on_click(move |_, window, cx| {
                                let _ = confirm.update(cx, |this, cx| this.confirm(window, cx));
                            }),
                    ),
            )
    }
}

/// Opens Shelve Changes for `changes` over the window.
pub fn open_shelve_dialog(
    repository: Entity<Repository>,
    changes: Vec<FileChange>,
    initial: String,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ShelveDialog> {
    let view = cx.new(|cx| ShelveDialog::new(repository, changes, initial, window, cx));
    let popup = *cx.ij_tokens().popup();
    let content = view.clone();
    let focus = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus.replace(false) {
            let input = content.read(cx).name_input().clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        // Enter shelves, as the dialog's default button does.
        let confirm = content.downgrade();
        dialog
            .title("Shelve Changes")
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |this, cx| this.confirm(window, cx)).ok();
                false
            })
            .centered()
            .entrance(DialogEntrance::None)
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
    view
}
