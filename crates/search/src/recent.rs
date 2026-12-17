//! The Recent Files popup (`Ctrl+E`), a simplified IntelliJ `Switcher`.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, KeyBinding, ScrollHandle,
    SharedString, TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::JbPopup;

use crate::contributors::{FileEntry, FileProvider};

/// The key context of the popup.
pub const KEY_CONTEXT: &str = "RecentFiles";

gpui_kit::actions!(
    recent_files,
    [
        /// Selects the next file.
        SelectNext,
        /// Selects the previous file.
        SelectPrevious,
        /// Opens the selected file.
        Confirm,
        /// Closes the popup.
        Close,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Close, context),
    ]);
}

/// The list of recently opened files, most recent first. Up and Down move,
/// Enter opens, Escape closes.
pub struct RecentFilesPopup {
    focus: FocusHandle,
    provider: Rc<dyn FileProvider>,
    files: Vec<FileEntry>,
    selected: usize,
    scroll: ScrollHandle,
}

impl Focusable for RecentFilesPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RecentFilesPopup {
    /// The popup over `provider`'s recent files. As in IntelliJ, the second
    /// file is selected: the first is the one already open.
    pub fn new(provider: Rc<dyn FileProvider>, cx: &mut Context<Self>) -> Self {
        let files = provider.recent_files(cx);
        let selected = usize::from(files.len() > 1);
        Self {
            focus: cx.focus_handle(),
            provider,
            files,
            selected,
            scroll: ScrollHandle::new(),
        }
    }

    /// The files listed.
    pub fn files(&self) -> &[FileEntry] {
        &self.files
    }

    /// The index of the selected file.
    pub fn selected(&self) -> usize {
        self.selected
    }

    fn select(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.files.is_empty() {
            return;
        }
        let count = self.files.len();
        self.selected = if forward {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        };
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        let path = file.path().to_path_buf();
        let provider = self.provider.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| provider.open(&path, window, cx));
    }

    fn render_row(&self, index: usize, file: &FileEntry, cx: &mut Context<Self>) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let text = *cx.ij_tokens().text();
        let inner = popup.selection_inner_insets();
        let selected = index == self.selected;
        let id = SharedString::from(format!("recent-{}", file.path().display()));
        div()
            .id(id)
            .test_support()
            .px(ij_px(popup.selection_inset(), cx))
            .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx)))
            .child(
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
                    .overflow_hidden()
                    .text_color(if selected {
                        list.selection_foreground()
                    } else {
                        list.foreground()
                    })
                    .when(selected, |this| this.bg(list.selection_background()))
                    .when(!selected, |this| {
                        this.hover(|style| style.bg(list.hover_background()))
                    })
                    .child(IjIcon::new(file.icon().unwrap_or(icons::file_types::TEXT)))
                    .child(div().flex_none().child(file.name().clone()))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(text.info_foreground())
                            .child(file.directory().clone()),
                    ),
            )
            .into_any_element()
    }
}

impl Render for RecentFilesPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popup = *cx.ij_tokens().popup();
        let text = *cx.ij_tokens().text();
        let rows: Vec<AnyElement> = self
            .files
            .clone()
            .iter()
            .enumerate()
            .map(|(index, file)| self.render_row(index, file, cx))
            .collect();
        let empty = rows.is_empty();
        let max_height = ij_px(cx.ij_tokens().search_everywhere().max_list_height(), cx);
        div()
            .id("recent-files")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select(true, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.select(false, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                let index = this.selected;
                this.open(index, window, cx);
            }))
            .on_action(cx.listener(|_, _: &Close, window, cx| window.close_dialog(cx)))
            .w_full()
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .child(
                JbPopup::new().title("Recent Files").w_full().child(
                    div()
                        .id("recent-files-list")
                        .max_h(max_height)
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .pt(ij_px(popup.body_top_inset(), cx))
                        .pb(ij_px(popup.body_bottom_inset(), cx))
                        .when(empty, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .justify_center()
                                    .text_color(text.info_foreground())
                                    .child("No recent files"),
                            )
                        })
                        .children(rows),
                ),
            )
    }
}
