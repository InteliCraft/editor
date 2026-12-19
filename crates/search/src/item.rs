//! What a search returns: [`SearchItem`], and what it is asked:
//! [`SearchQuery`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use actions::ActionId;
use gpui_kit::{KeyContext, SharedString};
use ij_assets::IconKey;
use lang_api::lsp_types::Location;

/// A tab of the Search Everywhere popup.
///
/// The order of [`SearchTab::ALL`] is the order of the header, as in
/// IntelliJ: All, Classes, Files, Symbols, Actions, Text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SearchTab {
    /// Every contributor, grouped.
    #[default]
    All,
    /// Classes, structs, interfaces and enums (Go to Class).
    Classes,
    /// Files (Go to File).
    Files,
    /// Every kind of symbol (Go to Symbol).
    Symbols,
    /// Actions (Find Action).
    Actions,
    /// Text in files (Find in Files): [`crate::TextContributor`].
    Text,
}

impl SearchTab {
    /// Every tab, in header order.
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Classes,
        Self::Files,
        Self::Symbols,
        Self::Actions,
        Self::Text,
    ];

    /// The tab title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Classes => "Classes",
            Self::Files => "Files",
            Self::Symbols => "Symbols",
            Self::Actions => "Actions",
            Self::Text => "Text",
        }
    }

    /// A stable id for element ids and persistence.
    pub const fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Classes => "classes",
            Self::Files => "files",
            Self::Symbols => "symbols",
            Self::Actions => "actions",
            Self::Text => "text",
        }
    }

    /// The tab after this one, wrapping around.
    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// The tab before this one, wrapping around.
    pub fn previous(self) -> Self {
        let index = Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Whether a search was superseded by a newer one.
///
/// The popup cancels the previous query on every keystroke. Contributors
/// that loop over many candidates check [`SearchQuery::is_cancelled`] and
/// return early; their task is also dropped, so their results are never
/// shown.
#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    /// A flag that is not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the search cancelled.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the search was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// One search request to a contributor.
#[derive(Clone, Debug)]
pub struct SearchQuery {
    text: SharedString,
    limit: usize,
    everywhere: bool,
    contexts: Arc<[KeyContext]>,
    cancel: CancelFlag,
}

impl SearchQuery {
    /// A query for `text` returning at most `limit` items.
    pub fn new(text: impl Into<SharedString>, limit: usize) -> Self {
        Self {
            text: text.into(),
            limit,
            everywhere: false,
            contexts: Arc::new([]),
            cancel: CancelFlag::new(),
        }
    }

    /// Searches for the view whose focus path has the key contexts
    /// `contexts` (outermost first, as `Window::context_stack` gives them):
    /// the view that had focus when the popup opened. Find Action lists
    /// the actions enabled there.
    pub fn with_contexts(mut self, contexts: Arc<[KeyContext]>) -> Self {
        self.contexts = contexts;
        self
    }

    /// The key contexts of the view the search is for; see
    /// [`with_contexts`](Self::with_contexts).
    pub fn contexts(&self) -> &[KeyContext] {
        &self.contexts
    }

    /// Also search outside the project ("Include non-project items"), or
    /// include disabled actions on the Actions tab.
    pub fn with_everywhere(mut self, everywhere: bool) -> Self {
        self.everywhere = everywhere;
        self
    }

    /// Uses `cancel` as the query's cancellation flag.
    pub fn with_cancel_flag(mut self, cancel: CancelFlag) -> Self {
        self.cancel = cancel;
        self
    }

    /// The pattern, trimmed.
    pub fn text(&self) -> &str {
        self.text.trim()
    }

    /// The most items to return. The popup asks for one more than it shows
    /// to know whether to offer "more".
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Whether "Include non-project items" is checked.
    pub fn is_everywhere(&self) -> bool {
        self.everywhere
    }

    /// Whether a newer query replaced this one.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// The query's cancellation flag.
    pub fn cancel_flag(&self) -> &CancelFlag {
        &self.cancel
    }
}

/// What activating an item opens or runs.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SearchTarget {
    /// Run the action.
    Action(ActionId),
    /// Open the file.
    File(PathBuf),
    /// Navigate to a symbol.
    Symbol(Location),
    /// Open the file at a 0-based line: a text search result.
    Line(PathBuf, u32),
    /// A contributor-defined target, interpreted by the contributor.
    Custom(SharedString),
}

/// One row of results.
///
/// Items are built on a background thread, so they hold only `Send` data.
/// The `name_matches` are character indices of `name` to highlight.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchItem {
    id: SharedString,
    name: SharedString,
    name_matches: Vec<usize>,
    icon: Option<IconKey>,
    location: Option<SharedString>,
    trailing: Option<SharedString>,
    trailing_icon: Option<IconKey>,
    switch: Option<bool>,
    score: i32,
    weight: i32,
    target: SearchTarget,
}

impl SearchItem {
    /// An item with a stable `id` (unique within its contributor), the
    /// `name` shown, and what activating it does.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        target: SearchTarget,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            name_matches: Vec::new(),
            icon: None,
            location: None,
            trailing: None,
            trailing_icon: None,
            switch: None,
            score: 0,
            weight: 0,
            target,
        }
    }

    /// The icon before the name.
    pub fn with_icon(mut self, icon: Option<IconKey>) -> Self {
        self.icon = icon;
        self
    }

    /// Character indices of the name that the pattern matched.
    pub fn with_name_matches(mut self, matches: Vec<usize>) -> Self {
        self.name_matches = matches;
        self
    }

    /// Dim text after the name: a file's directory, a symbol's container.
    pub fn with_location(mut self, location: impl Into<SharedString>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// Dim text at the right edge: a shortcut or a module.
    pub fn with_trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    /// An icon after the trailing text, such as the project icon after a
    /// file's project name.
    pub fn with_trailing_icon(mut self, icon: IconKey) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    /// The rank; higher is better.
    pub fn with_score(mut self, score: i32) -> Self {
        self.score = score;
        self
    }

    /// The weight the All tab mixes results by, higher first: IntelliJ's
    /// matching degree for names (see [`crate::matcher::matching_degree`]),
    /// 0 for text. Items of equal weight keep their contributors' order.
    pub fn with_weight(mut self, weight: i32) -> Self {
        self.weight = weight;
        self
    }

    /// Shows a switch in the given state at the right edge, as for a
    /// toggle action.
    pub fn with_switch(mut self, on: bool) -> Self {
        self.switch = Some(on);
        self
    }

    /// The stable id.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The name shown.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Matched character indices of the name.
    pub fn name_matches(&self) -> &[usize] {
        &self.name_matches
    }

    /// The icon, if any.
    pub fn icon(&self) -> Option<IconKey> {
        self.icon
    }

    /// The dim text after the name.
    pub fn location(&self) -> Option<&SharedString> {
        self.location.as_ref()
    }

    /// The dim text at the right edge.
    pub fn trailing(&self) -> Option<&SharedString> {
        self.trailing.as_ref()
    }

    /// The icon after the trailing text, if any.
    pub fn trailing_icon(&self) -> Option<IconKey> {
        self.trailing_icon
    }

    /// The file the item is in, if it is in one: what the popup's footer
    /// shows.
    pub fn path(&self) -> Option<PathBuf> {
        match &self.target {
            SearchTarget::File(path) | SearchTarget::Line(path, _) => Some(path.clone()),
            SearchTarget::Symbol(location) => lang_api::uri_to_path(&location.uri),
            _ => None,
        }
    }

    /// The rank.
    pub fn score(&self) -> i32 {
        self.score
    }

    /// The weight the All tab mixes results by.
    pub fn weight(&self) -> i32 {
        self.weight
    }

    /// The switch state of a toggle action, if the item shows one.
    pub fn switch(&self) -> Option<bool> {
        self.switch
    }

    /// What activating the item does.
    pub fn target(&self) -> &SearchTarget {
        &self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_cycle_in_header_order() {
        assert_eq!(SearchTab::All.next(), SearchTab::Classes);
        assert_eq!(SearchTab::Text.next(), SearchTab::All);
        assert_eq!(SearchTab::All.previous(), SearchTab::Text);
        assert_eq!(SearchTab::Actions.previous(), SearchTab::Symbols);
    }

    #[test]
    fn cancel_flag_is_shared_between_clones() {
        let query = SearchQuery::new("work", 10);
        let flag = query.cancel_flag().clone();
        assert!(!query.is_cancelled());
        flag.cancel();
        assert!(query.is_cancelled());
    }
}
