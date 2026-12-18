//! The Show Usages popup (Ctrl+Alt+F7, `ShowUsagesAction`): a table of the
//! usages of the symbol at the caret under a header with the symbol, the
//! count and the scope, and an "Open in Find Window" button.
//!
//! Up and Down move the selection, Enter or a click opens the usage,
//! Escape closes the popup. One usage opens at once.

use actions::RunAction;
use editor::UsageQuery;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontFeatures,
    FontWeight, HighlightStyle, Render, ScrollHandle, SharedString, StyledText, Task, WeakEntity,
    Window, div,
};
use ij_assets::{EDITOR_FONT_FAMILY, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::ActionButton;

use crate::popup::{Confirm, SelectNext, SelectPrevious};
use crate::usage::{Usage, usages_from_locations};

/// The key context of the popup.
pub(crate) const KEY_CONTEXT: &str = "ShowUsages";

/// The Show Usages popup's state.
pub struct ShowUsagesPopup {
    symbol: SharedString,
    query: Option<UsageQuery>,
    usages: Vec<Usage>,
    searching: bool,
    selected: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _search: Task<()>,
}

impl EventEmitter<gpui_kit::DismissEvent> for ShowUsagesPopup {}

struct OpenPopup(WeakEntity<ShowUsagesPopup>);

impl gpui_kit::Global for OpenPopup {}

/// The Show Usages popup open now, if any.
pub fn open_show_usages(cx: &App) -> Option<Entity<ShowUsagesPopup>> {
    cx.try_global::<OpenPopup>()?.0.upgrade()
}

/// Shows the usages of `query` in the popup at the caret.
pub fn show_usages_popup(query: UsageQuery, window: &mut Window, cx: &mut App) {
    let position = query.anchor().unwrap_or_default();
    let popup = cx.new(|cx| ShowUsagesPopup::new(query, window, cx));
    open(popup, position, window, cx);
}

/// Shows `usages` of `symbol`, found already, in the popup with its
/// top-left corner at `position` (window coordinates).
pub fn show_usages_list_popup(
    symbol: impl Into<SharedString>,
    usages: Vec<Usage>,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let symbol = symbol.into();
    let popup = cx.new(|cx| ShowUsagesPopup {
        symbol,
        query: None,
        usages,
        searching: false,
        selected: 0,
        focus: cx.focus_handle(),
        scroll: ScrollHandle::new(),
        _search: Task::ready(()),
    });
    open(popup, position, window, cx);
}

fn open(
    popup: Entity<ShowUsagesPopup>,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    cx.set_global(OpenPopup(popup.downgrade()));
    let focus = popup.read(cx).focus.clone();
    ij_ui::open_anchored_popup(position, popup.into(), focus, window, cx);
}

impl ShowUsagesPopup {
    fn new(query: UsageQuery, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let request = query
            .service()
            .references(query.document(), query.position(), false);
        let search = cx.spawn_in(window, async move |this, cx| {
            let locations = request.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.usages = usages_from_locations(locations, cx);
                this.searching = false;
                // One usage: go there at once (`ShowUsagesAction`'s
                // "only one usage" shortcut).
                if let [usage] = this.usages.as_slice() {
                    let usage = usage.clone();
                    this.open(&usage, window, cx);
                }
                cx.notify();
            });
        });
        Self {
            symbol: query.symbol().clone(),
            query: Some(query),
            usages: Vec::new(),
            searching: true,
            selected: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _search: search,
        }
    }

    /// The usages found.
    pub fn usages(&self) -> &[Usage] {
        &self.usages
    }

    /// Whether the search still runs.
    pub fn is_searching(&self) -> bool {
        self.searching
    }

    /// The selected row.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The header text: "3 usages", or "No usages" once the search found
    /// none.
    pub fn count_text(&self) -> SharedString {
        match (self.searching, self.usages.len()) {
            (true, _) => "Searching…".into(),
            (false, 0) => "No usages".into(),
            (false, 1) => "1 usage".into(),
            (false, n) => format!("{n} usages").into(),
        }
    }

    fn open(&mut self, usage: &Usage, window: &mut Window, cx: &mut Context<Self>) {
        let to = usage.place();
        let from = self
            .query
            .as_ref()
            .and_then(UsageQuery::editor)
            .and_then(|editor| editor.read(cx).place(cx));
        window.close_dialog(cx);
        cx.emit(gpui_kit::DismissEvent);
        window.defer(cx, move |window, cx| {
            editor::navigate(from, &to, window, cx);
        });
    }

    /// Open in Find Window: the same usages in a new Find tool window tab.
    pub fn open_in_find_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let symbol = self.symbol.clone();
        let query = self.query.clone();
        let usages = self.usages.clone();
        window.close_dialog(cx);
        cx.emit(gpui_kit::DismissEvent);
        window.defer(cx, move |window, cx| {
            crate::windows::show_usages_in_find_window(symbol, query, usages, window, cx);
        });
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.usages.len() as isize;
        if count == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(count) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }

    fn on_select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(usage) = self.usages.get(self.selected).cloned() {
            self.open(&usage, window, cx);
        }
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        // Alt+F7 in the popup opens the Find window, as its button's
        // shortcut says.
        if action.id().as_str() == "FindUsages" {
            self.open_in_find_window(window, cx);
        } else {
            cx.propagate();
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let popup = *cx.ij_tokens().popup();
        let insets = popup.header_insets();
        let gray = cx.ij_tokens().find().count_foreground();
        let entity = cx.weak_entity();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .py(ij_px(insets.top / 2, cx))
            .bg(popup.header_background())
            .text_color(popup.header_foreground())
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.symbol.clone()),
            )
            .child(div().text_color(gray).child(self.count_text()))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .text_color(gray)
                    .child("Project Files")
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
            )
            .child(
                ActionButton::new(
                    "show-usages-open-in-find",
                    icons::general::OPEN_IN_TOOL_WINDOW,
                )
                .tooltip("Open in Find Window")
                .shortcut(shortcut_text("FindUsages", cx))
                .disabled(self.usages.is_empty())
                .on_click(move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| this.open_in_find_window(window, cx));
                }),
            )
    }

    fn row(&self, index: usize, usage: &Usage, cx: &mut Context<Self>) -> AnyElement {
        let list = *cx.ij_tokens().list();
        let popup = *cx.ij_tokens().popup();
        let find = *cx.ij_tokens().find();
        let selected = index == self.selected;
        let foreground = if selected {
            list.selection_foreground()
        } else {
            list.foreground()
        };
        let gray = if selected {
            list.selection_foreground()
        } else {
            find.count_foreground()
        };
        let code = StyledText::new(usage.code().clone()).with_highlights([(
            usage.highlight(),
            HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..HighlightStyle::default()
            },
        )]);
        let name = usage.file_name();
        div()
            .id(SharedString::from(format!("usage-{}", usage.key())))
            .px(ij_px(popup.selection_inset(), cx))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.selected = index;
                    if let Some(usage) = this.usages.get(index).cloned()
                        && event.click_count() >= 1
                    {
                        this.open(&usage, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(list.row_height(), cx))
                    .px(ij_px(popup.selection_inner_insets().left, cx))
                    .gap(ij_px(find.show_usages_column_gap(), cx))
                    .rounded(ij_radius(popup.selection_arc(), cx))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(foreground)
                    .when(selected, |this| this.bg(list.selection_background()))
                    .when(!selected, |this| {
                        this.hover(|style| style.bg(list.hover_background()))
                    })
                    .child(IjIcon::new(project::file_icon(&name)))
                    .child(
                        div()
                            .flex_none()
                            .w(ij_px(find.show_usages_location_width(), cx))
                            .overflow_hidden()
                            .text_color(gray)
                            .child(usage.location()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .font_family(EDITOR_FONT_FAMILY)
                            .font_features(FontFeatures::disable_ligatures())
                            .child(code),
                    ),
            )
            .into_any_element()
    }
}

/// The first shortcut of `action` in the active keymap, as IntelliJ
/// prints it ("Alt+F7").
pub(crate) fn shortcut_text(action: &str, cx: &App) -> SharedString {
    actions::ActiveKeymap::get(cx)
        .and_then(|keymap| keymap.shortcuts(action).first())
        .map(actions::display_shortcut)
        .unwrap_or_default()
        .into()
}

impl Focusable for ShowUsagesPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShowUsagesPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let find = *cx.ij_tokens().find();
        let visible = (self.usages.len().max(1) as i32).min(find.show_usages_visible_rows());
        let body_height = ij_px(
            list.row_height() * visible + popup.body_top_inset() + popup.body_bottom_inset(),
            cx,
        );
        let rows: Vec<AnyElement> = self
            .usages
            .clone()
            .iter()
            .enumerate()
            .map(|(index, usage)| self.row(index, usage, cx))
            .collect();
        let empty = (!self.searching && self.usages.is_empty()).then(|| {
            div()
                .px(ij_px(popup.header_insets().left, cx))
                .text_color(cx.ij_tokens().text().info_foreground())
                .child("No usages found in Project Files")
        });
        div()
            .id("show-usages")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_previous))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_run_action))
            .flex()
            .flex_col()
            .min_w(ij_px(find.show_usages_min_width(), cx))
            .overflow_hidden()
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .shadow_lg()
            .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx))
            .child(self.header(cx))
            .child(
                div()
                    .id("show-usages-rows")
                    .h(body_height)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pt(ij_px(popup.body_top_inset(), cx))
                    .pb(ij_px(popup.body_bottom_inset(), cx))
                    .children(rows)
                    .children(empty),
            )
    }
}
