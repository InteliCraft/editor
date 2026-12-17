//! [`SearchEverywhere`]: the popup view.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, HighlightStyle,
    IntoElement, KeyBinding, ScrollHandle, SharedString, StyledText, Subscription, Task,
    TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

use crate::contributor::{SearchContributor, SearchContributors};
use crate::item::{CancelFlag, SearchItem, SearchQuery, SearchTab, SearchTarget};
use crate::matcher::byte_ranges;
use crate::state;

/// The key context of the popup.
pub const KEY_CONTEXT: &str = "SearchEverywhere";

/// `SearchEverywhereUI.REBUILD_LIST_DELAY`: results are rebuilt 100 ms after
/// the last keystroke (immediately for an empty pattern).
pub const REBUILD_DELAY: Duration = Duration::from_millis(100);

gpui_kit::actions!(
    search_everywhere,
    [
        /// Selects the next row.
        SelectNext,
        /// Selects the previous row.
        SelectPrevious,
        /// Opens the selected row, or loads more for a "more" row.
        Confirm,
        /// Switches to the next tab (`Tab`).
        NextTab,
        /// Switches to the previous tab (`Shift+Tab`).
        PreviousTab,
        /// Closes the popup (`Escape`).
        Close,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("tab", NextTab, context),
        KeyBinding::new("shift-tab", PreviousTab, context),
        KeyBinding::new("escape", Close, context),
    ]);
}

/// The results of one contributor.
struct ResultGroup {
    contributor: Rc<dyn SearchContributor>,
    items: Vec<SearchItem>,
    has_more: bool,
}

/// A row of the result list, by its stable identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Header(SharedString),
    Item(SharedString, SharedString),
    More(SharedString),
}

impl RowKey {
    fn is_selectable(&self) -> bool {
        !matches!(self, RowKey::Header(_))
    }

    fn element_id(&self) -> ElementId {
        match self {
            RowKey::Header(group) => {
                ElementId::from(SharedString::from(format!("se-group-{group}")))
            }
            RowKey::Item(group, item) => {
                ElementId::from(SharedString::from(format!("se-item-{group}-{item}")))
            }
            RowKey::More(group) => ElementId::from(SharedString::from(format!("se-more-{group}"))),
        }
    }
}

/// The Search Everywhere popup: a tab header, the search field and the
/// grouped results.
///
/// Open it with [`crate::open_search_everywhere`] or
/// [`crate::open_search_tab`]; the popup is the content of a gpui-kit
/// dialog, so Escape and a click outside close it.
pub struct SearchEverywhere {
    focus: FocusHandle,
    query: Entity<InputState>,
    tab: SearchTab,
    everywhere: bool,
    groups: Vec<ResultGroup>,
    rows: Vec<RowKey>,
    selected: Option<RowKey>,
    /// Extra rows a "more" click asked for, by contributor.
    extra: HashMap<SharedString, usize>,
    searched: Option<SharedString>,
    generation: u64,
    cancel: CancelFlag,
    search: Option<Task<()>>,
    scroll: ScrollHandle,
    dialog: Option<DialogId>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SearchEverywhere {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.read(cx).focus_handle(cx)
    }
}

impl SearchEverywhere {
    /// A popup on `tab` whose field starts with `query`, all selected, and
    /// whose first search runs at once.
    pub fn new(
        tab: SearchTab,
        query: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text: SharedString = query.into();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(placeholder(tab));
            input.set_value(text.clone(), window, cx);
            input.select_all(window, cx);
            input
        });
        let subscriptions = vec![cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.query_changed(cx);
            }
        })];
        state::remember_query(text, cx);
        state::remember_tab(tab, cx);
        let mut this = Self {
            focus: cx.focus_handle(),
            query: input,
            tab,
            everywhere: false,
            groups: Vec::new(),
            rows: Vec::new(),
            selected: None,
            extra: HashMap::new(),
            searched: None,
            generation: 0,
            cancel: CancelFlag::new(),
            search: None,
            scroll: ScrollHandle::new(),
            dialog: None,
            _subscriptions: subscriptions,
        };
        this.start_search(false, true, cx);
        this
    }

    /// The tab shown.
    pub fn tab(&self) -> SearchTab {
        self.tab
    }

    /// The tabs in the header: All, then every tab a contributor fills.
    pub fn tabs(&self, cx: &App) -> Vec<SearchTab> {
        let contributors = SearchContributors::get(cx);
        SearchTab::ALL
            .into_iter()
            .filter(|tab| *tab == SearchTab::All || contributors.iter().any(|c| c.tab() == *tab))
            .collect()
    }

    /// The pattern in the field.
    pub fn query_text(&self, cx: &App) -> SharedString {
        self.query.read(cx).value()
    }

    /// The pattern of the results shown, once a search finished.
    pub fn searched_text(&self) -> Option<&SharedString> {
        self.searched.as_ref()
    }

    /// The search field's state.
    pub fn query_input(&self) -> &Entity<InputState> {
        &self.query
    }

    /// Whether "Include non-project items" is checked.
    pub fn is_everywhere(&self) -> bool {
        self.everywhere
    }

    /// The items shown, by group: `(contributor id, item names)`.
    pub fn results(&self) -> Vec<(SharedString, Vec<SharedString>)> {
        self.groups
            .iter()
            .map(|group| {
                (
                    group.contributor.id(),
                    group.items.iter().map(|item| item.name().clone()).collect(),
                )
            })
            .collect()
    }

    /// The name of the selected item, if an item is selected.
    pub fn selected_name(&self) -> Option<SharedString> {
        let RowKey::Item(group, item) = self.selected.as_ref()? else {
            return None;
        };
        self.find_item(group, item)
            .map(|(_, item)| item.name().clone())
    }

    pub(crate) fn set_dialog(&mut self, dialog: DialogId) {
        self.dialog = Some(dialog);
    }

    /// Switches to `tab` and searches again.
    pub fn set_tab(&mut self, tab: SearchTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.extra.clear();
        self.query.update(cx, |input, cx| {
            input.set_placeholder(placeholder(tab), window, cx)
        });
        state::remember_tab(tab, cx);
        self.start_search(false, true, cx);
        cx.notify();
    }

    /// Checks or clears "Include non-project items" and searches again.
    pub fn set_everywhere(&mut self, everywhere: bool, cx: &mut Context<Self>) {
        if self.everywhere != everywhere {
            self.everywhere = everywhere;
            self.start_search(false, false, cx);
            cx.notify();
        }
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        self.extra.clear();
        let text = self.query.read(cx).value();
        state::remember_query(text, cx);
        self.start_search(true, true, cx);
    }

    fn limit_for(&self, contributor: &dyn SearchContributor, cx: &App) -> usize {
        let tokens = cx.ij_tokens().search_everywhere();
        let base = if self.tab == SearchTab::All {
            tokens.multiple_contributors_limit()
        } else {
            tokens.single_contributor_limit()
        };
        base.max(1) as usize + self.extra.get(&contributor.id()).copied().unwrap_or(0)
    }

    /// Cancels the running search and starts one for the current pattern,
    /// after [`REBUILD_DELAY`] when `debounce` is set and the pattern is
    /// not empty.
    fn start_search(&mut self, debounce: bool, select_first: bool, cx: &mut Context<Self>) {
        self.cancel.cancel();
        let cancel = CancelFlag::new();
        self.cancel = cancel.clone();
        self.generation += 1;
        let generation = self.generation;
        let text = self.query.read(cx).value();
        let delay = debounce && !text.trim().is_empty();
        self.search = Some(cx.spawn(async move |this, cx| {
            if delay {
                cx.background_executor().timer(REBUILD_DELAY).await;
            }
            let Ok((contributors, searches)) = this.update(cx, |this, cx| {
                let contributors = SearchContributors::for_tab(this.tab, cx);
                let searches: Vec<_> = contributors
                    .iter()
                    .map(|contributor| {
                        // One more than shown, to know whether to offer "more".
                        let limit = this.limit_for(contributor.as_ref(), cx) + 1;
                        let query = SearchQuery::new(text.clone(), limit)
                            .with_everywhere(this.everywhere)
                            .with_cancel_flag(cancel.clone());
                        contributor.search(&query, cx)
                    })
                    .collect();
                (contributors, searches)
            }) else {
                return;
            };
            let results = cx
                .background_executor()
                .spawn(futures::future::join_all(searches))
                .await;
            this.update(cx, |this, cx| {
                this.apply_results(generation, text, contributors, results, select_first, cx)
            })
            .ok();
        }));
    }

    fn apply_results(
        &mut self,
        generation: u64,
        text: SharedString,
        contributors: Vec<Rc<dyn SearchContributor>>,
        results: Vec<Vec<SearchItem>>,
        select_first: bool,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        // The All tab shows an item once, in the first group that found it
        // (a struct is both a class and a symbol).
        let mut seen: Vec<SearchTarget> = Vec::new();
        let dedupe = self.tab == SearchTab::All;
        let groups: Vec<ResultGroup> = contributors
            .into_iter()
            .zip(results)
            .map(|(contributor, items)| {
                let items: Vec<SearchItem> = if dedupe {
                    items
                        .into_iter()
                        .filter(|item| {
                            let fresh = !seen.contains(item.target());
                            if fresh {
                                seen.push(item.target().clone());
                            }
                            fresh
                        })
                        .collect()
                } else {
                    items
                };
                (contributor, items)
            })
            .filter(|(_, items)| !items.is_empty())
            .map(|(contributor, mut items)| {
                let limit = self.limit_for(contributor.as_ref(), cx);
                let has_more = items.len() > limit;
                items.truncate(limit);
                ResultGroup {
                    contributor,
                    items,
                    has_more,
                }
            })
            .collect();
        let show_headers = self.tab == SearchTab::All;
        let mut rows = Vec::new();
        for group in &groups {
            let id = group.contributor.id();
            if show_headers {
                rows.push(RowKey::Header(id.clone()));
            }
            rows.extend(
                group
                    .items
                    .iter()
                    .map(|item| RowKey::Item(id.clone(), item.id().clone())),
            );
            if group.has_more {
                rows.push(RowKey::More(id));
            }
        }
        let previous = self.selected.take();
        self.selected = if select_first {
            rows.iter().find(|row| row.is_selectable()).cloned()
        } else {
            previous
                .filter(|row| rows.contains(row))
                .or_else(|| rows.iter().find(|row| row.is_selectable()).cloned())
        };
        self.groups = groups;
        self.rows = rows;
        self.searched = Some(text);
        self.search = None;
        if let Some(index) = self.selected_index() {
            self.scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| row == selected)
    }

    fn find_item(
        &self,
        group: &SharedString,
        item: &SharedString,
    ) -> Option<(&Rc<dyn SearchContributor>, &SearchItem)> {
        let group = self
            .groups
            .iter()
            .find(|candidate| candidate.contributor.id() == *group)?;
        let item = group
            .items
            .iter()
            .find(|candidate| candidate.id() == item)?;
        Some((&group.contributor, item))
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let selectable: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_selectable())
            .map(|(index, _)| index)
            .collect();
        if selectable.is_empty() {
            return;
        }
        let current = self
            .selected_index()
            .and_then(|index| selectable.iter().position(|i| *i == index));
        // The list wraps around, as IntelliJ's does.
        let next = match current {
            None => 0,
            Some(at) if forward => (at + 1) % selectable.len(),
            Some(at) => (at + selectable.len() - 1) % selectable.len(),
        };
        let index = selectable[next];
        self.selected = Some(self.rows[index].clone());
        self.scroll.scroll_to_item(index);
        cx.notify();
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    fn on_select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, window, cx);
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, window, cx);
    }

    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tabs(cx);
        let at = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        let next = if forward {
            (at + 1) % tabs.len()
        } else {
            (at + tabs.len() - 1) % tabs.len()
        };
        self.set_tab(tabs[next], window, cx);
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected.clone() {
            self.activate(&row, window, cx);
        }
    }

    fn on_close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.search = None;
        match self.dialog {
            Some(dialog) => window.close_dialog_by_id(dialog, cx),
            None => window.close_dialog(cx),
        }
    }

    /// Opens an item, or loads more items for a "more" row.
    fn activate(&mut self, row: &RowKey, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            RowKey::Header(_) => {}
            RowKey::More(group) => {
                let found = self
                    .groups
                    .iter()
                    .any(|candidate| candidate.contributor.id() == *group);
                if found {
                    // Keep the selection on the row that replaces "more".
                    if let Some(last) = self
                        .groups
                        .iter()
                        .find(|candidate| candidate.contributor.id() == *group)
                        .and_then(|group| group.items.last())
                    {
                        self.selected = Some(RowKey::Item(group.clone(), last.id().clone()));
                    }
                    let base = cx
                        .ij_tokens()
                        .search_everywhere()
                        .single_contributor_limit();
                    *self.extra.entry(group.clone()).or_default() += base.max(1) as usize;
                    self.start_search(false, false, cx);
                }
            }
            RowKey::Item(group, item) => {
                let Some((contributor, item)) = self.find_item(group, item) else {
                    return;
                };
                let (contributor, item) = (contributor.clone(), item.clone());
                self.close(window, cx);
                // Run after the popup is gone, outside this view's update: the
                // item may open another popup or run any action.
                window.defer(cx, move |window, cx| {
                    contributor.activate(&item, window, cx)
                });
            }
        }
    }
}

fn placeholder(tab: SearchTab) -> &'static str {
    match tab {
        SearchTab::Actions => "Type action name",
        SearchTab::Files => "Type file name",
        SearchTab::Classes => "Type class name",
        SearchTab::Symbols => "Type symbol name",
        _ => "",
    }
}

fn ui_font(offset: i32, cx: &App) -> gpui_kit::Pixels {
    ij_px(UI_FONT_SIZE + offset, cx)
}

impl SearchEverywhere {
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let insets = tokens.header_insets();
        let toolbar = tokens.toolbar_insets();
        let tabs = self.tabs(cx);
        let label = if self.tab == SearchTab::Actions {
            "Include disabled actions"
        } else {
            "Include non-project items"
        };
        div()
            .id("se-header")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .bg(tokens.header_background())
            .border_b(ij_px(1, cx))
            .border_color(tokens.separator_color())
            .children(tabs.into_iter().map(|tab| self.render_tab(tab, cx)))
            .child(div().flex_1())
            .when(self.tab != SearchTab::Text, |this| {
                this.child(
                    div()
                        .pt(ij_px(toolbar.top, cx))
                        .pb(ij_px(toolbar.bottom, cx))
                        .pl(ij_px(toolbar.left, cx))
                        .pr(ij_px(toolbar.right, cx))
                        .text_size(ui_font(0, cx))
                        .child(
                            Checkbox::new("se-everywhere")
                                .checked(self.everywhere)
                                .label(label)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_everywhere(*checked, cx);
                                })),
                        ),
                )
            })
    }

    fn render_tab(&self, tab: SearchTab, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let insets = tokens.tab_insets();
        let selected = tab == self.tab;
        div()
            .id(SharedString::from(format!("se-tab-{}", tab.id())))
            .test_support()
            .relative()
            .flex()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.tab_height(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .text_size(ui_font(0, cx))
            .text_color(tokens.tab_foreground())
            .whitespace_nowrap()
            .when(!selected, |this| {
                this.hover(|style| style.bg(tokens.tab_hover_color()))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.set_tab(tab, window, cx)))
            .child(tab.title())
            .when(selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(ij_px(tokens.tab_selection_height(), cx))
                        .rounded_t(ij_radius(tokens.tab_selection_arc(), cx))
                        .bg(tokens.tab_underline_color()),
                )
            })
            .into_any_element()
    }

    fn render_field(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let border = tokens.text_field_border_insets();
        let input = tokens.text_field_input_insets();
        div()
            .flex_none()
            .pl(ij_px(border.left, cx))
            .pr(ij_px(border.right, cx))
            .pt(ij_px(border.top, cx))
            .pb(ij_px(border.bottom, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .min_h(ij_px(tokens.text_field_min_height(), cx))
                    .pt(ij_px(input.top, cx))
                    .pb(ij_px(input.bottom, cx))
                    .pl(ij_px(input.left, cx))
                    .pr(ij_px(input.right, cx))
                    .gap(ij_px(tokens.text_field_icon_gap(), cx))
                    .border_b(ij_px(1, cx))
                    .border_color(tokens.separator_color())
                    .child(IjIcon::new(icons::general::SEARCH))
                    .child(
                        Input::new(&self.query)
                            .id("se-query")
                            .appearance(false)
                            .flex_1()
                            .text_size(ui_font(0, cx)),
                    ),
            )
    }

    fn render_rows(&self, list_height: gpui_kit::Pixels, cx: &mut Context<Self>) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let text = *cx.ij_tokens().text();
        if self.rows.is_empty() {
            return div()
                .id("se-results")
                .h(list_height)
                .flex()
                .justify_center()
                .pt(ij_px(popup.body_top_inset() * 2, cx))
                .text_size(ui_font(0, cx))
                .text_color(text.info_foreground())
                .child(if self.searched.is_some() {
                    "Nothing found."
                } else {
                    ""
                })
                .into_any_element();
        }
        let mut first_group = true;
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .map(|row| match row {
                RowKey::Header(group) => {
                    let element = self.render_group_header(group, first_group, cx);
                    first_group = false;
                    element
                }
                RowKey::Item(group, item) => self.render_item(row, group, item, cx),
                RowKey::More(_) => self.render_more(row, cx),
            })
            .collect();
        div()
            .id("se-results")
            .test_support()
            .h(list_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pt(ij_px(popup.body_top_inset(), cx))
            .pb(ij_px(popup.body_bottom_inset(), cx))
            .text_size(ui_font(0, cx))
            .children(rows)
            .into_any_element()
    }

    fn render_group_header(
        &self,
        group: &SharedString,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let tokens = *cx.ij_tokens().search_everywhere();
        let insets = popup.separator_insets();
        let title = self
            .groups
            .iter()
            .find(|candidate| candidate.contributor.id() == *group)
            .map(|group| group.contributor.title())
            .unwrap_or_default();
        div()
            .id(RowKey::Header(group.clone()).element_id())
            .flex()
            .flex_col()
            .px(ij_px(popup.selection_inset(), cx))
            .when(!first, |this| {
                this.child(
                    div()
                        .mt(ij_px(insets.top, cx))
                        .h(ij_px_f(1., cx))
                        .bg(tokens.list_separator_color()),
                )
            })
            .child(
                div()
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pl(ij_px(popup.selection_inner_insets().left, cx))
                    .text_size(ui_font(tokens.list_title_font_size_offset(), cx))
                    .text_color(tokens.list_title_foreground())
                    .child(title),
            )
            .into_any_element()
    }

    /// A selectable row: inset by `Popup.Selection.leftRightInset`, with
    /// the rounded selection and `Popup.Selection.innerInsets` inside.
    fn row(&self, row: &RowKey, content: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let selected = self.selected.as_ref() == Some(row);
        let inner = popup.selection_inner_insets();
        let key = row.clone();
        div()
            .id(row.element_id())
            .test_support()
            .flex_none()
            .px(ij_px(popup.selection_inset(), cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected = Some(key.clone());
                let key = key.clone();
                this.activate(&key, window, cx);
            }))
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
                    .children(content),
            )
            .into_any_element()
    }

    fn render_item(
        &self,
        row: &RowKey,
        group: &SharedString,
        item: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((_, item)) = self.find_item(group, item) else {
            return div().into_any_element();
        };
        let text = *cx.ij_tokens().text();
        let match_style = HighlightStyle {
            background_color: Some(text.search_match_background().into()),
            color: Some(text.search_match_foreground().into()),
            ..HighlightStyle::default()
        };
        let highlights: Vec<_> = byte_ranges(item.name(), item.name_matches())
            .into_iter()
            .map(|range| (range, match_style))
            .collect();
        let mut content = Vec::new();
        // An item without an icon keeps the icon's space, so names align.
        content.push(IjIcon::new(item.icon().unwrap_or(icons::EMPTY)).into_any_element());
        content.push(
            div()
                .flex_none()
                .child(StyledText::new(item.name().clone()).with_highlights(highlights))
                .into_any_element(),
        );
        content.push(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(text.info_foreground())
                .children(item.location().cloned())
                .into_any_element(),
        );
        if let Some(trailing) = item.trailing().cloned() {
            content.push(
                div()
                    .flex_none()
                    .text_color(text.info_foreground())
                    .child(trailing)
                    .into_any_element(),
            );
        }
        self.row(row, content, cx)
    }

    fn render_more(&self, row: &RowKey, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let insets = tokens.more_insets();
        let content = vec![
            div()
                .pl(ij_px(insets.left, cx))
                .text_size(ui_font(tokens.list_title_font_size_offset(), cx))
                .text_color(tokens.list_title_foreground())
                .child("... more")
                .into_any_element(),
        ];
        self.row(row, content, cx)
    }
}

impl Render for SearchEverywhere {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popup = *cx.ij_tokens().popup();
        let list_height = list_height(window, cx);
        let compact = self.rows.is_empty() && self.query.read(cx).value().trim().is_empty();
        div()
            .id("search-everywhere")
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_previous))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_previous_tab))
            .on_action(cx.listener(Self::on_close))
            .flex()
            .flex_col()
            .w_full()
            .bg(popup.background())
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_color(cx.ij_tokens().text().foreground())
            .child(self.render_header(cx))
            .child(self.render_field(cx))
            .when(!compact, |this| {
                this.child(self.render_rows(list_height, cx))
            })
    }
}

/// The popup's vertical layout in `window`: its top, as IntelliJ places a
/// compact popup (`parent.height / 4 - popup.height / 2`), and the list
/// height that fits under it.
pub(crate) fn popup_top(window: &Window, cx: &App) -> gpui_kit::Pixels {
    let height = window.viewport_size().height;
    let compact = compact_height(cx);
    (height / 4. - compact / 2.).max(ij_px(cx.ij_tokens().popup().body_top_inset(), cx))
}

fn compact_height(cx: &App) -> gpui_kit::Pixels {
    let tokens = cx.ij_tokens().search_everywhere();
    let header = tokens.header_insets();
    let field = tokens.text_field_border_insets();
    ij_px(
        header.top
            + header.bottom
            + tokens.tab_height()
            + 1
            + field.top
            + field.bottom
            + tokens.text_field_min_height(),
        cx,
    )
}

fn list_height(window: &Window, cx: &App) -> gpui_kit::Pixels {
    let tokens = cx.ij_tokens().search_everywhere();
    let margin = ij_px(cx.ij_tokens().popup().body_bottom_inset() * 2, cx);
    let available =
        window.viewport_size().height - popup_top(window, cx) - compact_height(cx) - margin;
    ij_px(tokens.max_list_height(), cx)
        .min(available.max(ij_px(cx.ij_tokens().list().row_height() * 4, cx)))
}
