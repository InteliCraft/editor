//! What Search Everywhere remembers between openings.

use gpui_kit::{AnyWindowHandle, App, Global, SharedString, WeakEntity};

use crate::item::SearchTab;
use crate::popup::SearchEverywhere;

/// The last pattern and tab, and the popup open in each window.
#[derive(Default)]
pub(crate) struct SearchState {
    last_query: SharedString,
    last_tab: SearchTab,
    open: Vec<(AnyWindowHandle, WeakEntity<SearchEverywhere>)>,
}

impl Global for SearchState {}

pub(crate) fn remember_query(query: SharedString, cx: &mut App) {
    cx.default_global::<SearchState>().last_query = query;
}

pub(crate) fn remember_tab(tab: SearchTab, cx: &mut App) {
    cx.default_global::<SearchState>().last_tab = tab;
}

/// The pattern of the last search, which a reopened popup starts with.
pub fn last_query(cx: &App) -> SharedString {
    cx.try_global::<SearchState>()
        .map(|state| state.last_query.clone())
        .unwrap_or_default()
}

/// The tab the popup showed last.
pub fn last_tab(cx: &App) -> SearchTab {
    cx.try_global::<SearchState>()
        .map(|state| state.last_tab)
        .unwrap_or_default()
}

/// The popup open in `window`, if any.
pub(crate) fn open_popup(
    window: AnyWindowHandle,
    cx: &App,
) -> Option<gpui_kit::Entity<SearchEverywhere>> {
    cx.try_global::<SearchState>()?
        .open
        .iter()
        .find(|(handle, _)| *handle == window)
        .and_then(|(_, view)| view.upgrade())
}

pub(crate) fn set_open_popup(
    window: AnyWindowHandle,
    view: WeakEntity<SearchEverywhere>,
    cx: &mut App,
) {
    let state = cx.default_global::<SearchState>();
    state
        .open
        .retain(|(handle, view)| *handle != window && view.upgrade().is_some());
    state.open.push((window, view));
}
