//! Project-wide symbol and file index for Search Everywhere, Go to Class and
//! Go to Symbol.

use std::collections::HashMap;
use std::sync::RwLock;

use gpui_kit::SharedString;
use lsp_types::{DocumentSymbol, DocumentSymbolResponse, Location, SymbolKind};

use crate::DocumentId;

/// One symbol in the index.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedSymbol {
    name: SharedString,
    kind: SymbolKind,
    location: Location,
    container: Option<SharedString>,
}

impl IndexedSymbol {
    pub fn new(name: impl Into<SharedString>, kind: SymbolKind, location: Location) -> Self {
        Self {
            name: name.into(),
            kind,
            location,
            container: None,
        }
    }

    /// The enclosing symbol or module, shown greyed after the name.
    pub fn with_container(mut self, container: impl Into<SharedString>) -> Self {
        self.container = Some(container.into());
        self
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn kind(&self) -> SymbolKind {
        self.kind
    }

    pub fn location(&self) -> &Location {
        &self.location
    }

    pub fn container(&self) -> Option<&SharedString> {
        self.container.as_ref()
    }
}

/// What to search for.
#[derive(Debug, Clone)]
pub struct SymbolQuery {
    text: String,
    kinds: Option<Vec<SymbolKind>>,
    limit: usize,
}

impl SymbolQuery {
    /// Symbols of any kind (Go to Symbol).
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kinds: None,
            limit: 100,
        }
    }

    /// Classes, interfaces, structs and enums (Go to Class).
    pub fn classes(text: impl Into<String>) -> Self {
        Self::new(text).kinds([
            SymbolKind::CLASS,
            SymbolKind::INTERFACE,
            SymbolKind::STRUCT,
            SymbolKind::ENUM,
        ])
    }

    /// Restrict the result to these kinds.
    pub fn kinds(mut self, kinds: impl IntoIterator<Item = SymbolKind>) -> Self {
        self.kinds = Some(kinds.into_iter().collect());
        self
    }

    /// The most results to return. Defaults to 100.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn max_results(&self) -> usize {
        self.limit
    }

    fn accepts(&self, kind: SymbolKind) -> bool {
        self.kinds
            .as_ref()
            .is_none_or(|kinds| kinds.contains(&kind))
    }
}

/// A search result with its rank and the matched character indices of the
/// name (for highlighting).
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolMatch<T> {
    item: T,
    score: i32,
    positions: Vec<usize>,
}

impl<T> SymbolMatch<T> {
    pub fn item(&self) -> &T {
        &self.item
    }

    pub fn into_item(self) -> T {
        self.item
    }

    /// Higher is better.
    pub fn score(&self) -> i32 {
        self.score
    }

    /// Indices of matched characters (not bytes).
    pub fn positions(&self) -> &[usize] {
        &self.positions
    }
}

/// A project-wide index of symbols and files. Implementations must be cheap
/// to query from a background thread; callers run searches off the UI thread.
pub trait SymbolIndex: Send + Sync {
    /// Replace everything known about `document` (registering the file).
    fn update_file(&self, document: &DocumentId, symbols: Vec<IndexedSymbol>);

    /// Forget `document` and its symbols.
    fn remove_file(&self, document: &DocumentId);

    /// Ranked symbols matching `query`, best first.
    fn search_symbols(&self, query: &SymbolQuery) -> Vec<SymbolMatch<IndexedSymbol>>;

    /// Ranked files whose name matches `query`, best first.
    fn search_files(&self, query: &str, limit: usize) -> Vec<SymbolMatch<DocumentId>>;
}

/// A simple thread-safe [`SymbolIndex`] held in memory.
#[derive(Debug, Default)]
pub struct InMemorySymbolIndex {
    files: RwLock<HashMap<DocumentId, Vec<IndexedSymbol>>>,
}

impl InMemorySymbolIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file_count(&self) -> usize {
        self.files.read().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl SymbolIndex for InMemorySymbolIndex {
    fn update_file(&self, document: &DocumentId, symbols: Vec<IndexedSymbol>) {
        self.files
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(document.clone(), symbols);
    }

    fn remove_file(&self, document: &DocumentId) {
        self.files
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(document);
    }

    fn search_symbols(&self, query: &SymbolQuery) -> Vec<SymbolMatch<IndexedSymbol>> {
        let files = self.files.read().unwrap_or_else(|e| e.into_inner());
        let mut matches: Vec<_> = files
            .values()
            .flatten()
            .filter(|symbol| query.accepts(symbol.kind))
            .filter_map(|symbol| {
                fuzzy_match(query.text(), symbol.name.as_ref()).map(|(score, positions)| {
                    SymbolMatch {
                        item: symbol.clone(),
                        score,
                        positions,
                    }
                })
            })
            .collect();
        matches.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.item.name.len().cmp(&b.item.name.len()))
                .then_with(|| a.item.name.cmp(&b.item.name))
        });
        matches.truncate(query.limit);
        matches
    }

    fn search_files(&self, query: &str, limit: usize) -> Vec<SymbolMatch<DocumentId>> {
        let files = self.files.read().unwrap_or_else(|e| e.into_inner());
        let mut matches: Vec<_> = files
            .keys()
            .filter_map(|document| {
                let path = document.uri().path().as_str();
                let name = path.rsplit('/').next().unwrap_or(path);
                fuzzy_match(query, name).map(|(score, positions)| SymbolMatch {
                    item: document.clone(),
                    score,
                    positions,
                })
            })
            .collect();
        matches.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.item.cmp(&b.item)));
        matches.truncate(limit);
        matches
    }
}

/// Flatten an LSP `textDocument/documentSymbol` answer into index entries.
pub fn symbols_from_document_symbols(
    document: &DocumentId,
    response: DocumentSymbolResponse,
) -> Vec<IndexedSymbol> {
    match response {
        DocumentSymbolResponse::Flat(symbols) => symbols
            .into_iter()
            .map(|symbol| {
                let indexed = IndexedSymbol::new(symbol.name, symbol.kind, symbol.location);
                match symbol.container_name {
                    Some(container) => indexed.with_container(container),
                    None => indexed,
                }
            })
            .collect(),
        DocumentSymbolResponse::Nested(symbols) => {
            fn walk(
                document: &DocumentId,
                symbols: Vec<DocumentSymbol>,
                container: Option<&str>,
                out: &mut Vec<IndexedSymbol>,
            ) {
                for symbol in symbols {
                    let location = Location::new(document.uri().clone(), symbol.selection_range);
                    let mut indexed =
                        IndexedSymbol::new(symbol.name.clone(), symbol.kind, location);
                    if let Some(container) = container {
                        indexed = indexed.with_container(container.to_owned());
                    }
                    out.push(indexed);
                    if let Some(children) = symbol.children {
                        walk(document, children, Some(&symbol.name), out);
                    }
                }
            }
            let mut out = Vec::new();
            walk(document, symbols, None, &mut out);
            out
        }
    }
}

/// Case-insensitive subsequence match in the style of IntelliJ's name
/// matcher. Rewards a match at the start, at word boundaries (camel humps,
/// after `_`, `-`, `.`, `:`), consecutive runs and exact case. Returns the
/// score and matched character indices, or `None` when `query` is not a
/// subsequence of `candidate`. An empty query matches everything with score 0.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<(i32, Vec<usize>)> {
    let query: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = candidate.chars().collect();
    let is_boundary = |index: usize| -> bool {
        if index == 0 {
            return true;
        }
        let (prev, current) = (chars[index - 1], chars[index]);
        matches!(prev, '_' | '-' | '.' | ':' | '/' | ' ')
            || (prev.is_lowercase() && current.is_uppercase())
            || (!prev.is_ascii_digit() && current.is_ascii_digit())
    };

    let mut positions = Vec::with_capacity(query.len());
    let mut score = 0i32;
    let mut cursor = 0usize;
    for &wanted in &query {
        // Prefer the next word boundary that matches over the next plain
        // character: "nPE" should hit NullPointerException's humps.
        let found = (cursor..chars.len())
            .filter(|&i| chars_eq(chars[i], wanted))
            .find(|&i| {
                is_boundary(i) || positions.last().is_some_and(|&last: &usize| last + 1 == i)
            })
            .or_else(|| (cursor..chars.len()).find(|&i| chars_eq(chars[i], wanted)))?;
        score += 1;
        if is_boundary(found) {
            score += 8;
        }
        if positions.last().is_some_and(|&last| last + 1 == found) {
            score += 5;
        }
        if chars[found] == wanted {
            score += 1;
        }
        positions.push(found);
        cursor = found + 1;
    }
    if positions.first() == Some(&0) {
        score += 10;
    }
    if positions.len() == chars.len() {
        score += 20;
    }
    score -= (chars.len() as i32 - positions.len() as i32) / 4;
    Some((score, positions))
}

fn chars_eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{Position, Range, SymbolInformation, Uri};
    use std::str::FromStr;

    fn doc(path: &str) -> DocumentId {
        DocumentId::from_uri(Uri::from_str(&format!("file://{path}")).unwrap())
    }

    fn sym(document: &DocumentId, name: &str, kind: SymbolKind) -> IndexedSymbol {
        IndexedSymbol::new(
            name,
            kind,
            Location::new(document.uri().clone(), Range::default()),
        )
    }

    #[test]
    fn fuzzy_prefers_humps_and_prefixes() {
        let (score, positions) = fuzzy_match("NPE", "NullPointerException").unwrap();
        assert_eq!(positions, [0, 4, 11]);
        assert!(score > fuzzy_match("NPE", "UnPlannedEvent").unwrap().0);
        assert!(fuzzy_match("xyz", "NullPointerException").is_none());
        assert!(fuzzy_match("map", "map").unwrap().0 > fuzzy_match("map", "HashMap").unwrap().0);
        assert_eq!(fuzzy_match("", "anything").unwrap().0, 0);
        assert_eq!(fuzzy_match("äö", "ÄÖl").unwrap().1, [0, 1]);
    }

    #[test]
    fn searches_symbols_and_files() {
        let index = InMemorySymbolIndex::new();
        let main = doc("/p/src/main.rs");
        let lib = doc("/p/src/hash_map.rs");
        index.update_file(
            &main,
            vec![
                sym(&main, "main", SymbolKind::FUNCTION),
                sym(&main, "Config", SymbolKind::STRUCT),
            ],
        );
        index.update_file(
            &lib,
            vec![
                sym(&lib, "HashMap", SymbolKind::STRUCT),
                sym(&lib, "hash_map_insert", SymbolKind::FUNCTION),
            ],
        );
        assert_eq!(index.file_count(), 2);

        let names = |query: SymbolQuery| {
            index
                .search_symbols(&query)
                .into_iter()
                .map(|m| m.into_item().name().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(SymbolQuery::new("hm")),
            ["HashMap", "hash_map_insert"]
        );
        assert_eq!(names(SymbolQuery::classes("")), ["Config", "HashMap"]);
        assert_eq!(names(SymbolQuery::new("").limit(1)).len(), 1);

        let files = index.search_files("hm", 10);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].item(), &lib);

        index.remove_file(&lib);
        assert!(names(SymbolQuery::new("HashMap")).is_empty());
    }

    #[test]
    #[allow(deprecated)]
    fn flattens_lsp_symbols() {
        let main = doc("/p/main.rs");
        let range = Range::new(Position::new(1, 0), Position::new(1, 4));
        let nested = DocumentSymbolResponse::Nested(vec![DocumentSymbol {
            name: "Outer".into(),
            detail: None,
            kind: SymbolKind::STRUCT,
            tags: None,
            deprecated: None,
            range,
            selection_range: range,
            children: Some(vec![DocumentSymbol {
                name: "inner".into(),
                detail: None,
                kind: SymbolKind::METHOD,
                tags: None,
                deprecated: None,
                range,
                selection_range: range,
                children: None,
            }]),
        }]);
        let symbols = symbols_from_document_symbols(&main, nested);
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[1].container().unwrap().as_ref(), "Outer");

        let flat = DocumentSymbolResponse::Flat(vec![SymbolInformation {
            name: "f".into(),
            kind: SymbolKind::FUNCTION,
            tags: None,
            deprecated: None,
            location: Location::new(main.uri().clone(), range),
            container_name: Some("m".into()),
        }]);
        assert_eq!(
            symbols_from_document_symbols(&main, flat)[0]
                .container()
                .unwrap()
                .as_ref(),
            "m"
        );
    }
}
