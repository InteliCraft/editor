//! The Recent Files popup (`Ctrl+E`), IntelliJ's `Switcher`: a header with
//! "Show edited only", the tool windows on the left, the recent files on
//! the right, and the selected file's folder in the footer.

use std::rc::Rc;

use actions::RunAction;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding,
    ScrollHandle, SharedString, TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, CheckBox, shortcut_text};

use crate::contributors::{FileEntry, FileProvider, ToolWindowEntry};

/// The key context of the popup.
pub const KEY_CONTEXT: &str = "RecentFiles";

/// The action "Recent Locations" runs from the tool window column.
const RECENT_LOCATIONS: &str = "RecentLocations";

gpui_kit::actions!(
    recent_files,
    [
        /// Selects the next row of the focused column.
        SelectNext,
        /// Selects the previous row of the focused column.
        SelectPrevious,
        /// Moves to the tool window column.
        SelectLeft,
        /// Moves to the file column.
        SelectRight,
        /// Opens the selected file, or activates the selected tool window.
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
        KeyBinding::new("left", SelectLeft, context),
        KeyBinding::new("right", SelectRight, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Close, context),
    ]);
}

/// Which list has the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    ToolWindows,
    Files,
}

/// The recently opened files beside the tool windows, most recent first.
/// Up and Down move, Left and Right switch lists, Enter opens, Escape
/// closes.
pub struct RecentFilesPopup {
    focus: FocusHandle,
    provider: Rc<dyn FileProvider>,
    files: Vec<FileEntry>,
    tool_windows: Vec<ToolWindowEntry>,
    edited_only: bool,
    column: Column,
    selected: usize,
    selected_tool_window: usize,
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
        let tool_windows = provider.tool_windows(cx);
        let selected = usize::from(files.len() > 1);
        Self {
            focus: cx.focus_handle(),
            provider,
            files,
            tool_windows,
            edited_only: false,
            column: Column::Files,
            selected,
            selected_tool_window: 0,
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

    /// Lists only the recent files with unsaved changes ("Show edited
    /// only"), or all of them.
    pub fn set_edited_only(&mut self, edited_only: bool, cx: &mut Context<Self>) {
        self.edited_only = edited_only;
        self.files = if edited_only {
            self.provider.edited_files(cx)
        } else {
            self.provider.recent_files(cx)
        };
        self.selected = usize::from(self.files.len() > 1 && !edited_only);
        cx.notify();
    }

    fn select(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (count, selected) = match self.column {
            Column::Files => (self.files.len(), &mut self.selected),
            Column::ToolWindows => (self.tool_windows.len(), &mut self.selected_tool_window),
        };
        if count == 0 {
            return;
        }
        *selected = if forward {
            (*selected + 1) % count
        } else {
            (*selected + count - 1) % count
        };
        if self.column == Column::Files {
            self.scroll.scroll_to_item(self.selected);
        }
        cx.notify();
    }

    fn set_column(&mut self, column: Column, cx: &mut Context<Self>) {
        let empty = match column {
            Column::Files => self.files.is_empty(),
            Column::ToolWindows => self.tool_windows.is_empty(),
        };
        if !empty {
            self.column = column;
            cx.notify();
        }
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

    /// Opens the file, then splits the editor to the right with it, as the
    /// row's "Open in Right Split" button does.
    fn open_in_split(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(index) else {
            return;
        };
        let path = file.path().to_path_buf();
        let provider = self.provider.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            provider.open(&path, window, cx);
            window.dispatch_action(Box::new(RunAction::new("SplitVertically")), cx);
        });
    }

    fn run(&mut self, action: actions::ActionId, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            window.dispatch_action(Box::new(RunAction::new(action)), cx);
        });
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.column {
            Column::Files => {
                let index = self.selected;
                self.open(index, window, cx);
            }
            Column::ToolWindows => {
                if let Some(entry) = self.tool_windows.get(self.selected_tool_window) {
                    let action = entry.action().clone();
                    self.run(action, window, cx);
                }
            }
        }
    }

    /// A row of either list: icon, text, then a shortcut or trailing
    /// element, the selection filling the column's width (`Switcher`'s
    /// lists have no selection inset).
    fn row(
        id: SharedString,
        selected: bool,
        icon: Option<ij_assets::IconKey>,
        text: AnyElement,
        trailing: Option<AnyElement>,
        on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let list = *cx.ij_tokens().list();
        let popup = *cx.ij_tokens().popup();
        let switcher = *cx.ij_tokens().switcher();
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(list.row_height(), cx))
            .px(ij_px(switcher.row_inset(), cx))
            .gap(ij_px(popup.icon_gap(), cx))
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
            .on_click(on_click)
            .children(icon.map(IjIcon::new))
            .child(div().flex_1().min_w_0().overflow_hidden().child(text))
            .children(trailing)
            .into_any_element()
    }

    fn render_file(&self, index: usize, file: &FileEntry, cx: &mut Context<Self>) -> AnyElement {
        let text = *cx.ij_tokens().text();
        let list = *cx.ij_tokens().list();
        let selected = self.column == Column::Files && index == self.selected;
        let id = SharedString::from(format!("recent-{}", file.path().display()));
        let name = div()
            .flex()
            .flex_row()
            .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
            .child(div().flex_none().child(file.name().clone()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(if selected {
                        list.selection_foreground()
                    } else {
                        text.info_foreground()
                    })
                    .child(file.directory().clone()),
            )
            .into_any_element();
        let split = selected.then(|| {
            ActionButton::new("recent-open-in-split", icons::general::SPLIT_VERTICALLY)
                .tooltip("Open in Right Split")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_in_split(index, window, cx)
                }))
                .into_any_element()
        });
        Self::row(
            id,
            selected,
            Some(file.icon().unwrap_or(icons::file_types::TEXT)),
            name,
            split,
            cx.listener(move |this, _, window, cx| this.open(index, window, cx)),
            cx,
        )
    }

    fn render_tool_window(
        &self,
        index: usize,
        entry: &ToolWindowEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = *cx.ij_tokens().text();
        let list = *cx.ij_tokens().list();
        let selected = self.column == Column::ToolWindows && index == self.selected_tool_window;
        let action = entry.action().clone();
        let shortcut = shortcut_text(action.as_str(), cx).map(|shortcut| {
            div()
                .flex_none()
                .text_color(if selected {
                    list.selection_foreground()
                } else {
                    text.info_foreground()
                })
                .child(SharedString::from(shortcut))
                .into_any_element()
        });
        Self::row(
            SharedString::from(format!("recent-tool-window-{}", entry.title())),
            selected,
            Some(entry.icon()),
            entry.title().clone().into_any_element(),
            shortcut,
            cx.listener(move |this, _, window, cx| this.run(action.clone(), window, cx)),
            cx,
        )
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let switcher = *cx.ij_tokens().switcher();
        let text = *cx.ij_tokens().text();
        let popup = *cx.ij_tokens().popup();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(switcher.header_height(), cx))
            .pl(ij_px(switcher.header_left_inset(), cx))
            .pr(ij_px(switcher.header_right_inset(), cx))
            .gap(ij_px(popup.icon_gap(), cx))
            .border_b(ij_px_f(1., cx))
            .border_color(popup.border_color())
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Recent Files"),
            )
            .child(
                CheckBox::new("recent-files-edited-only")
                    .label("Show edited only")
                    .checked(self.edited_only)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_edited_only(*checked, cx)
                    })),
            )
            .children(shortcut_text("RecentFiles", cx).map(|shortcut| {
                div()
                    .text_color(text.info_foreground())
                    .child(SharedString::from(shortcut))
            }))
    }

    /// The tool window column: the tool windows, then Recent Locations
    /// under a line.
    fn render_tool_windows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let switcher = *cx.ij_tokens().switcher();
        let popup = *cx.ij_tokens().popup();
        let text = *cx.ij_tokens().text();
        let rows: Vec<AnyElement> = self
            .tool_windows
            .clone()
            .iter()
            .enumerate()
            .map(|(index, entry)| self.render_tool_window(index, entry, cx))
            .collect();
        let has_locations = cx
            .try_global::<actions::ActionRegistry>()
            .is_some_and(|registry| registry.has_handler(RECENT_LOCATIONS));
        let locations = shortcut_text(RECENT_LOCATIONS, cx).map(|shortcut| {
            div()
                .flex_none()
                .text_color(text.info_foreground())
                .child(SharedString::from(shortcut))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(ij_px(switcher.tool_windows_width(), cx))
            .pt(ij_px(switcher.list_top_inset(), cx))
            .border_r(ij_px_f(1., cx))
            .border_color(popup.border_color())
            .children(rows)
            // Recent Locations, under a line, once something runs it.
            .when(has_locations, |this| {
                this.child(
                    div()
                        .mt(ij_px(switcher.list_top_inset(), cx))
                        .mx(ij_px(switcher.row_inset(), cx))
                        .h(ij_px_f(1., cx))
                        .bg(popup.border_color()),
                )
                .child(Self::row(
                    "recent-locations".into(),
                    false,
                    None,
                    "Recent Locations".into_any_element(),
                    locations,
                    cx.listener(|this, _, window, cx| {
                        this.run(RECENT_LOCATIONS.into(), window, cx)
                    }),
                    cx,
                ))
            })
    }
}

/// `path`'s folder as the footer shows it, the home folder written `~`.
fn display_folder(path: &std::path::Path) -> String {
    let folder = path.parent().unwrap_or(path);
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home
        .as_deref()
        .and_then(|home| folder.strip_prefix(home).ok())
    {
        Some(relative) => format!("~/{}", relative.display()),
        None => folder.display().to_string(),
    }
}

impl Render for RecentFilesPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let switcher = *cx.ij_tokens().switcher();
        let popup = *cx.ij_tokens().popup();
        let text = *cx.ij_tokens().text();
        let files: Vec<AnyElement> = self
            .files
            .clone()
            .iter()
            .enumerate()
            .map(|(index, file)| self.render_file(index, file, cx))
            .collect();
        let empty = files.is_empty();
        let footer = self
            .files
            .get(self.selected)
            .map(|file| display_folder(file.path()))
            .unwrap_or_default();
        let tool_windows = (!self.tool_windows.is_empty()).then(|| self.render_tool_windows(cx));
        div()
            .id("recent-files")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select(true, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.select(false, cx)))
            .on_action(
                cx.listener(|this, _: &SelectLeft, _, cx| this.set_column(Column::ToolWindows, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectRight, _, cx| this.set_column(Column::Files, cx)),
            )
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|_, _: &Close, window, cx| window.close_dialog(cx)))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .text_color(cx.ij_tokens().list().foreground())
            .child(self.render_header(cx))
            .child(
                div().flex().flex_row().children(tool_windows).child(
                    div()
                        .id("recent-files-list")
                        .flex_1()
                        .min_w_0()
                        .max_h(ij_px(
                            cx.ij_tokens().search_everywhere().max_list_height(),
                            cx,
                        ))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .pt(ij_px(switcher.list_top_inset(), cx))
                        .when(empty, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .justify_center()
                                    .text_color(text.info_foreground())
                                    .child(if self.edited_only {
                                        "No edited files"
                                    } else {
                                        "No recent files"
                                    }),
                            )
                        })
                        .children(files),
                ),
            )
            .child(
                div()
                    .id("recent-files-footer")
                    .test_support()
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(ij_px(switcher.footer_height(), cx))
                    .px(ij_px(switcher.footer_inset(), cx))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(ij_px(UI_FONT_SIZE + switcher.footer_font_delta(), cx))
                    .text_color(text.info_foreground())
                    .child(SharedString::from(footer)),
            )
    }
}
