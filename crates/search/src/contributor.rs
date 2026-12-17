//! [`SearchContributor`]: a source of Search Everywhere results.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui_kit::{App, Global, SharedString, Window};

use crate::item::{SearchItem, SearchQuery, SearchTab};

/// The work of one search: runs on the background executor and returns the
/// best items first.
pub type SearchFuture = Pin<Box<dyn Future<Output = Vec<SearchItem>> + Send>>;

/// A source of results: actions, files, classes, symbols, or anything a
/// feature or plugin adds.
///
/// [`search`](Self::search) runs on the UI thread and only snapshots what
/// the search needs; the returned future does the matching on a
/// background thread. A newer keystroke cancels it: the future is dropped
/// and [`SearchQuery::is_cancelled`] turns true, so long loops should check
/// it.
pub trait SearchContributor: 'static {
    /// A stable id, for example `"actions"`.
    fn id(&self) -> SharedString;

    /// The group title in the All tab, for example `"Actions"`.
    fn title(&self) -> SharedString;

    /// The tab whose results this contributor provides. Every contributor
    /// also appears in [`SearchTab::All`].
    fn tab(&self) -> SearchTab;

    /// The group order in the All tab; lower comes first. IntelliJ shows
    /// classes, files, symbols, then actions.
    fn order(&self) -> i32 {
        0
    }

    /// Whether the contributor shows results in the All tab.
    fn in_all_tab(&self) -> bool {
        true
    }

    /// Starts a search for `query`.
    fn search(&self, query: &SearchQuery, cx: &App) -> SearchFuture;

    /// Opens or runs `item`, after the popup has closed.
    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App);
}

/// The registered contributors, a GPUI global.
#[derive(Default)]
pub struct SearchContributors {
    contributors: Vec<Rc<dyn SearchContributor>>,
}

impl Global for SearchContributors {}

impl SearchContributors {
    /// The registered contributors, ordered by [`SearchContributor::order`].
    pub fn get(cx: &App) -> Vec<Rc<dyn SearchContributor>> {
        cx.try_global::<Self>()
            .map(|this| this.contributors.clone())
            .unwrap_or_default()
    }

    /// The contributors shown in `tab`.
    pub fn for_tab(tab: SearchTab, cx: &App) -> Vec<Rc<dyn SearchContributor>> {
        Self::get(cx)
            .into_iter()
            .filter(|contributor| match tab {
                SearchTab::All => contributor.in_all_tab(),
                tab => contributor.tab() == tab,
            })
            .collect()
    }
}

/// Adds `contributor`, replacing one with the same id.
pub fn register_contributor(contributor: Rc<dyn SearchContributor>, cx: &mut App) {
    let registry = cx.default_global::<SearchContributors>();
    let id = contributor.id();
    registry.contributors.retain(|existing| existing.id() != id);
    registry.contributors.push(contributor);
    registry
        .contributors
        .sort_by_key(|contributor| contributor.order());
}

/// Removes the contributor with `id`.
pub fn unregister_contributor(id: &str, cx: &mut App) {
    if let Some(registry) = cx.try_global::<SearchContributors>()
        && registry.contributors.iter().any(|c| c.id() == id)
    {
        cx.global_mut::<SearchContributors>()
            .contributors
            .retain(|existing| existing.id() != id);
    }
}
