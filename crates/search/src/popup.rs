//! [`SearchEverywhere`]: the popup view.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::Icon;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, FontFeatures,
    HighlightStyle, IntoElement, KeyBinding, KeyContext, ScrollHandle, SharedString, StyledText,
    Subscription, Task, TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, OnOffButton, label_baseline_padding};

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
    Item(SharedString, SharedString),
    More(SharedString),
}

impl RowKey {
    fn element_id(&self) -> ElementId {
        match self {
            RowKey::Item(group, item) => {
                ElementId::from(SharedString::from(format!("se-item-{group}-{item}")))
            }
            RowKey::More(group) => ElementId::from(SharedString::from(format!("se-more-{group}"))),
        }
    }
}

/// The Search Everywhere popup: a tab header, the search field, one mixed
/// list of results (each contributor's items in turn, without group
/// headers, as the 2026.3 popup shows them) and a footer with the selected
/// item's path.
///
/// Open it with [`crate::open_search_everywhere`] or
/// [`crate::open_search_tab`]; the popup is the content of a gpui-kit
/// dialog, so Escape and a click outside close it.
pub struct SearchEverywhere {
    focus: FocusHandle,
    /// What had focus when the popup opened, and its key contexts: Find
    /// Action lists the actions enabled there and runs the chosen one
    /// there.
    origin: Option<FocusHandle>,
    origin_contexts: Arc<[KeyContext]>,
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
            origin: window.focused(cx),
            origin_contexts: window.context_stack().into(),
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

    /// The rows in list order: each item's name, and "... more" for a
    /// "more" row. A toggle action's name has its group path before it, as
    /// the row shows it.
    pub fn rows(&self) -> Vec<SharedString> {
        self.rows
            .iter()
            .map(|row| match row {
                RowKey::Item(group, item) => self
                    .find_item(group, item)
                    .map(|(_, item)| match (item.switch(), item.location()) {
                        (Some(_), Some(group)) => format!("{group}: {}", item.name()).into(),
                        _ => item.name().clone(),
                    })
                    .unwrap_or_default(),
                RowKey::More(_) => "... more".into(),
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
                            .with_contexts(this.origin_contexts.clone())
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
        let rows = if self.tab == SearchTab::All {
            mixed_rows(&groups)
        } else {
            let mut rows = Vec::new();
            for group in &groups {
                let id = group.contributor.id();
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
            rows
        };
        let previous = self.selected.take();
        self.selected = if select_first {
            rows.first().cloned()
        } else {
            previous
                .filter(|row| rows.contains(row))
                .or_else(|| rows.first().cloned())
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
        let count = self.rows.len();
        if count == 0 {
            return;
        }
        // The list wraps around, as IntelliJ's does.
        let index = match self.selected_index() {
            None => 0,
            Some(at) if forward => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
        };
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
            RowKey::More(group) if group == MIXED_MORE => {
                // The All tab's one "more" row asks every contributor that
                // has more for more.
                if let Some(last) = self.rows.iter().rev().find_map(|row| match row {
                    RowKey::Item(..) => Some(row.clone()),
                    RowKey::More(_) => None,
                }) {
                    self.selected = Some(last);
                }
                let base = cx
                    .ij_tokens()
                    .search_everywhere()
                    .multiple_contributors_limit();
                let more: Vec<SharedString> = self
                    .groups
                    .iter()
                    .filter(|group| group.has_more)
                    .map(|group| group.contributor.id())
                    .collect();
                for group in more {
                    *self.extra.entry(group).or_default() += base.max(1) as usize;
                }
                self.start_search(false, false, cx);
            }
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
                if item.switch().is_some() {
                    // A toggle action changes in place and the popup stays
                    // (`SeActionsProvider.processSelectedItem`).
                    self.toggle(row, window, cx);
                    return;
                }
                let (contributor, item) = (contributor.clone(), item.clone());
                let origin = self.origin.clone();
                self.close(window, cx);
                // Run after the popup is gone, outside this view's update: the
                // item may open another popup or run any action. It runs in
                // the view the popup opened over.
                window.defer(cx, move |window, cx| {
                    if let Some(origin) = origin {
                        origin.focus(window, cx);
                    }
                    contributor.activate(&item, window, cx)
                });
            }
        }
    }
}

/// The group id of the All tab's single "more" row.
const MIXED_MORE: &str = "all";

/// The All tab's rows: every contributor's items in one list, by weight
/// (IntelliJ's `SeResultListModel` inserts each result before the first
/// one it outweighs; equal weights go by the providers' priorities,
/// `platformProviderPriority`: recent files, classes, files, symbols,
/// actions, then text, which is the contributors' order), then one "more"
/// row when any contributor has more.
fn mixed_rows(groups: &[ResultGroup]) -> Vec<RowKey> {
    let mut items: Vec<(i32, RowKey)> = groups
        .iter()
        .flat_map(|group| {
            let id = group.contributor.id();
            group
                .items
                .iter()
                .map(move |item| (item.weight(), RowKey::Item(id.clone(), item.id().clone())))
        })
        .collect();
    // A stable sort: ties keep the contributors' order.
    items.sort_by_key(|item| std::cmp::Reverse(item.0));
    let mut rows: Vec<RowKey> = items.into_iter().map(|(_, row)| row).collect();
    if groups.iter().any(|group| group.has_more) {
        rows.push(RowKey::More(MIXED_MORE.into()));
    }
    rows
}

impl SearchEverywhere {
    /// Runs the toggle action of `row` and searches again, so its switch
    /// shows the new state.
    fn toggle(&mut self, row: &RowKey, window: &mut Window, cx: &mut Context<Self>) {
        let RowKey::Item(group, item) = row else {
            return;
        };
        let Some((contributor, item)) = self.find_item(group, item) else {
            return;
        };
        let (contributor, item) = (contributor.clone(), item.clone());
        self.selected = Some(row.clone());
        contributor.activate(&item, window, cx);
        self.start_search(false, false, cx);
        cx.notify();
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

/// `text` cut to `max` characters with "..." at the end
/// (`StringUtil.shortenTextWithEllipsis(text, max, 0)`).
fn shorten(text: &str, max: usize) -> SharedString {
    if text.chars().count() <= max {
        return SharedString::from(text.to_owned());
    }
    let kept: String = text.chars().take(max.saturating_sub(3)).collect();
    format!("{kept}...").into()
}

/// `path` with the home folder shown as `~`, as IntelliJ's footer shows it.
fn display_path(path: &std::path::Path) -> SharedString {
    let text = path.to_string_lossy();
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from)
        && let Ok(relative) = path.strip_prefix(&home)
    {
        return format!("~/{}", relative.to_string_lossy()).into();
    }
    text.into_owned().into()
}

impl SearchEverywhere {
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().search_everywhere();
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
            // The header row, then its 1px line.
            .h(ij_px(tokens.header_height() + 1, cx))
            .pl(ij_px(tokens.header_left_inset(), cx))
            .pt(ij_px(tokens.header_top_inset(), cx))
            .pr(ij_px(tokens.header_right_inset(), cx))
            .gap(ij_px(tokens.tab_pill_gap(), cx))
            .bg(tokens.header_background())
            .border_b(ij_px_f(1., cx))
            .border_color(tokens.separator_color())
            .children(tabs.into_iter().map(|tab| self.render_tab(tab, cx)))
            .child(div().flex_1())
            .when(self.tab != SearchTab::Text, |this| {
                this.child(check_box(
                    "se-everywhere",
                    label,
                    self.everywhere,
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.set_everywhere(*checked, cx);
                    }),
                    cx,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .ml(ij_px(tokens.toolbar_gap() * 3, cx))
                    .gap(ij_px(tokens.toolbar_gap(), cx))
                    .child(
                        ActionButton::new("se-preview", icons::general::PREVIEW_HORIZONTALLY)
                            .tooltip("Show Preview")
                            .action("SearchEverywhere.PreviewAction"),
                    )
                    .child(
                        ActionButton::new("se-filter", icons::general::FILTER)
                            .tooltip("Filter")
                            .action("SearchEverywhere.FiltersAction"),
                    )
                    .child(
                        ActionButton::new("se-open-in-find", icons::general::OPEN_IN_TOOL_WINDOW)
                            .tooltip("Open in Find Tool Window")
                            .action("SearchEverywhere.ShowInFindToolWindowAction"),
                    ),
            )
    }

    fn render_tab(&self, tab: SearchTab, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let selected = tab == self.tab;
        div()
            .id(SharedString::from(format!("se-tab-{}", tab.id())))
            .test_support()
            .flex()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.tab_pill_height(), cx))
            .px(ij_px(tokens.tab_pill_padding(), cx))
            .rounded(ij_radius(tokens.tab_pill_arc(), cx))
            .border(ij_px_f(1., cx))
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .map(|this| {
                if selected {
                    this.bg(tokens.tab_selected_background())
                        .border_color(tokens.tab_selected_border())
                        .text_color(tokens.tab_foreground())
                } else {
                    this.border_color(gpui_kit::transparent_black())
                        .text_color(tokens.tab_foreground())
                        .hover(|style| style.bg(tokens.tab_hover_color()))
                }
            })
            .on_click(cx.listener(move |this, _, window, cx| this.set_tab(tab, window, cx)))
            .child(
                div()
                    .pt(label_baseline_padding(tokens.tab_pill_height(), cx))
                    .child(tab.title()),
            )
            .into_any_element()
    }

    fn render_field(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let insets = tokens.field_insets();
        let width = tokens.field_focus_width();
        div()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(tokens.field_height(), cx))
                    .pl(ij_px(tokens.field_padding() - width, cx))
                    .pr(ij_px(tokens.field_padding() - width, cx))
                    .gap(ij_px(tokens.text_field_icon_gap(), cx))
                    .rounded(ij_radius(tokens.field_arc(), cx))
                    .border(ij_px(width, cx))
                    .border_color(tokens.field_focus_color())
                    .bg(tokens.field_background())
                    .child(IjIcon::new(icons::inline::SEARCH_HISTORY))
                    .child(
                        Input::new(&self.query)
                            .id("se-query")
                            .appearance(false)
                            .flex_1()
                            .px_0()
                            .text_size(ui_font(0, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(ui_font(0, cx))
                            .text_color(tokens.text_field_info_foreground())
                            .child("Type / to see commands"),
                    ),
            )
    }

    fn render_rows(&self, list_height: gpui_kit::Pixels, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let text = *cx.ij_tokens().text();
        let popup = *cx.ij_tokens().popup();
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
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .map(|row| match row {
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
            .pt(ij_px(tokens.list_top_gap(), cx))
            .bg(tokens.list_background())
            .text_size(ui_font(0, cx))
            // Swing draws "->" and "!=" as typed.
            .font_features(FontFeatures::disable_ligatures())
            .children(rows)
            .into_any_element()
    }

    /// A selectable row: inset by `Popup.Selection.leftRightInset`, with
    /// the rounded selection and `Popup.Selection.innerInsets` inside.
    fn row(
        &self,
        row: &RowKey,
        content: Vec<AnyElement>,
        gap: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let popup = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let selected = self.selected.as_ref() == Some(row);
        let inner = popup.selection_inner_insets();
        let key = row.clone();
        div()
            .id(row.element_id())
            .test_support()
            .flex_none()
            // `Popup.Selection.leftRightInset` counts from the popup's
            // outer edge, its border included.
            .px(ij_px(popup.selection_inset(), cx) - ij_px_f(popup.border_width(), cx))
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
                    .gap(gap)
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
        let tokens = *cx.ij_tokens().search_everywhere();
        let text = *cx.ij_tokens().text();
        let match_style = HighlightStyle {
            background_color: Some(text.search_match_background().into()),
            color: Some(text.search_match_foreground().into()),
            ..HighlightStyle::default()
        };
        // The 2026.3 list marks the matched characters in the selected row
        // only.
        let selected = self.selected.as_ref() == Some(row);
        let highlights: Vec<_> = if selected {
            byte_ranges(item.name(), item.name_matches())
                .into_iter()
                .map(|range| (range, match_style))
                .collect()
        } else {
            Vec::new()
        };
        // An action shows its shortcut after its name and its group path at
        // the right, or a switch when it is a toggle, with the group path
        // before its name (`SeActionItemPresentationRenderer.getName`). Any
        // other item shows its location after the name and its module, file
        // or project at the right.
        let is_action = matches!(item.target(), SearchTarget::Action(_));
        let is_line = matches!(item.target(), SearchTarget::Line(..));
        let switch = item.switch();
        let (prefix, after_name, right) = if is_action {
            match switch {
                Some(_) => (
                    item.location()
                        .map(|group| SharedString::from(format!("{group}: "))),
                    item.trailing().cloned(),
                    None,
                ),
                None => (None, item.trailing().cloned(), item.location().cloned()),
            }
        } else {
            (None, item.location().cloned(), item.trailing().cloned())
        };
        let popup = *cx.ij_tokens().popup();
        // The selected row draws its secondary texts in the selection's
        // foreground too.
        let secondary_color = if selected {
            cx.ij_tokens().list().selection_foreground()
        } else {
            text.info_foreground()
        };
        let gap = if is_line {
            ij_px(tokens.text_icon_gap(), cx)
        } else {
            ij_px(popup.icon_gap(), cx)
        };
        // Swing's baseline in the row (`SimpleColoredComponent`).
        let baseline = label_baseline_padding(cx.ij_tokens().list().row_height(), cx);
        let mut content = Vec::new();
        // An item without an icon keeps the icon's space, so names align.
        content.push(IjIcon::new(item.icon().unwrap_or(icons::EMPTY)).into_any_element());
        content.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(ij_px(popup.icon_gap(), cx))
                .pt(baseline)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .children(prefix)
                        .child(StyledText::new(item.name().clone()).with_highlights(highlights)),
                )
                .when_some(after_name, |this, secondary| {
                    this.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(secondary_color)
                            .when(is_action, |this| {
                                this.text_size(ui_font(tokens.shortcut_font_size_offset(), cx))
                            })
                            .child(secondary),
                    )
                })
                .into_any_element(),
        );
        if let Some(on) = switch {
            content.push(
                div()
                    .flex_none()
                    .mr(ij_px(tokens.switch_right_inset(), cx))
                    .child(
                        OnOffButton::new(
                            SharedString::from(format!("se-switch-{}", item.id())),
                            on,
                        )
                        .on_click({
                            let row = row.clone();
                            let view = cx.entity().downgrade();
                            move |_, window, cx| {
                                view.update(cx, |this, cx| this.toggle(&row, window, cx))
                                    .ok();
                            }
                        }),
                    )
                    .into_any_element(),
            );
        } else if right.is_some() || item.trailing_icon().is_some() {
            content.push(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .gap(ij_px(popup.icon_gap(), cx))
                    .when(is_line, |this| {
                        this.mr(ij_px(tokens.text_trailing_inset(), cx))
                    })
                    .text_color(secondary_color)
                    .children(right.map(|right| div().pt(baseline).child(right)))
                    .children(item.trailing_icon().map(IjIcon::new))
                    .into_any_element(),
            );
        }
        self.row(row, content, gap, cx)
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
        let gap = ij_px(cx.ij_tokens().popup().icon_gap(), cx);
        self.row(row, content, gap, cx)
    }

    /// The selected item's file, if it has one.
    fn selected_path(&self) -> Option<std::path::PathBuf> {
        let RowKey::Item(group, item) = self.selected.as_ref()? else {
            return None;
        };
        self.find_item(group, item)?.1.path()
    }

    /// Opens the selected item, then splits the editor to the right, as
    /// the footer's "Open In Right Split" does.
    fn open_in_right_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected.clone() else {
            return;
        };
        self.activate(&row, window, cx);
        window.defer(cx, |window, cx| {
            actions::run_action("SplitVertically", window, cx);
        });
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().search_everywhere();
        let text = *cx.ij_tokens().text();
        let path = self.selected_path();
        let has_path = path.is_some();
        div()
            .id("se-footer")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.footer_height(), cx))
            .pl(ij_px(tokens.footer_padding(), cx))
            .pr(ij_px(tokens.footer_right_padding(), cx))
            .gap(ij_px(tokens.footer_padding(), cx))
            .bg(tokens.footer_background())
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(ui_font(tokens.footer_font_size_offset(), cx))
                    .pt(label_baseline_padding(tokens.footer_height(), cx))
                    .text_color(tokens.footer_foreground())
                    .children(path.as_deref().map(|path| {
                        shorten(
                            &display_path(path),
                            tokens.footer_text_max_length().max(4) as usize,
                        )
                    })),
            )
            .when(has_path, |this| {
                this.child(
                    div()
                        .id("se-open-in-right-split")
                        .test_support()
                        .flex_none()
                        .cursor_pointer()
                        .text_color(text.link_foreground())
                        .hover(|style| style.text_color(text.link_hover_foreground()))
                        .pt(label_baseline_padding(tokens.footer_height(), cx))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_in_right_split(window, cx)),
                        )
                        .child("Open In Right Split"),
                )
            })
    }
}

/// An IntelliJ check box (`DarculaCheckBoxUI`) with its label.
fn check_box(
    id: &'static str,
    label: &'static str,
    checked: bool,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let tokens = *cx.ij_tokens().settings();
    let (background, border) = if checked {
        (
            tokens.check_box_selected_background(),
            tokens.check_box_selected_background(),
        )
    } else {
        (
            tokens.check_box_background(),
            tokens.check_box_border_color(),
        )
    };
    let mark = tokens.check_box_selected_foreground();
    BaseButton::new(id)
        .accessibility_label(label)
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(ij_px(
            tokens.check_box_indent() - tokens.check_box_size(),
            cx,
        ))
        .text_size(ui_font(0, cx))
        .whitespace_nowrap()
        .on_click(move |_, window, cx| on_click(&!checked, window, cx))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(ij_px(tokens.check_box_size(), cx))
                .rounded(ij_radius(tokens.check_box_arc(), cx))
                .border(ij_px_f(1., cx))
                .border_color(border)
                .bg(background)
                .when(checked, |this| {
                    this.child(
                        Icon::new(icons::actions::CHECKED)
                            .size(ij_px(tokens.check_box_size(), cx))
                            .text_color(mark),
                    )
                }),
        )
        .child(
            div()
                // Centered on the header's line, as the pills' text.
                .pt(label_baseline_padding(
                    cx.ij_tokens().search_everywhere().tab_pill_height(),
                    cx,
                ))
                .child(label),
        )
        .into_any_element()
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
            .when(compact, |this| {
                this.child(div().h(ij_px(
                    cx.ij_tokens().search_everywhere().field_insets().top,
                    cx,
                )))
            })
            .when(!compact, |this| {
                this.child(self.render_rows(list_height, cx))
                    .child(self.render_footer(cx))
            })
    }
}

/// The popup's vertical layout in `window`: its top, as IntelliJ places a
/// compact popup (`parent.height / 4 - popup.height / 2`), and the list
/// height that fits under it.
pub(crate) fn popup_top(window: &Window, cx: &App) -> gpui_kit::Pixels {
    let height = window.viewport_size().height;
    let compact = compact_height(cx);
    (height / 4. - compact / 2.)
        .floor()
        .max(ij_px(cx.ij_tokens().popup().body_top_inset(), cx))
}

/// The header, its line, and the field with the gap under it.
fn compact_height(cx: &App) -> gpui_kit::Pixels {
    let tokens = cx.ij_tokens().search_everywhere();
    let field = tokens.field_insets();
    ij_px(
        tokens.header_height() + 1 + field.top * 2 + tokens.field_height(),
        cx,
    )
}

/// The list's height: the popup's height less the header, field, footer
/// and border, or what fits in the window.
fn list_height(window: &Window, cx: &App) -> gpui_kit::Pixels {
    let tokens = cx.ij_tokens().search_everywhere();
    let popup = cx.ij_tokens().popup();
    let field = tokens.field_insets();
    let chrome = ij_px(
        tokens.header_height() + 1 + field.top + tokens.field_height() + tokens.footer_height(),
        cx,
    ) + ij_px_f(popup.border_width() * 2., cx);
    let margin = ij_px(popup.body_bottom_inset() * 2, cx);
    let available = window.viewport_size().height - popup_top(window, cx) - chrome - margin;
    (ij_px(tokens.popup_height(), cx) - chrome)
        .min(available.max(ij_px(cx.ij_tokens().list().row_height() * 4, cx)))
}
