//! Tree-sitter queries beyond highlighting, per grammar: `brackets.scm`,
//! `indents.scm`, `outline.scm`, `injections.scm` and `folds.scm`, as
//! plugins declare or register them (API 0.3).
//!
//! The sources are kept by grammar name and compiled against the grammar
//! when first used, so they may arrive before a plugin's WebAssembly
//! grammar finishes loading. `injections.scm` goes into the grammar's
//! highlighter configuration, which gpui-component's highlighter parses
//! injection layers from; the others are run by the editor on its own tree
//! (`syntax.rs`).
//!
//! Capture names follow Zed and nvim-treesitter:
//!
//! | Query | Captures |
//! | --- | --- |
//! | `brackets.scm` | `@open`, `@close` in one pattern |
//! | `indents.scm` | `@indent` (or `@indent.begin`) on a node whose inner lines indent; `@end` (or `@outdent`, `@indent.end`, `@indent.branch`) on its closing token |
//! | `outline.scm` | `@item` on the symbol's node, `@name` on its label; `@context` text is put before the name |
//! | `folds.scm` | `@fold` |

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use anyhow::{Context as _, Result};
use gpui_kit::base::input::{Rope, RopeExt as _};
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry as GrammarRegistry};
use tree_sitter::{Node, Query, QueryCursor, StreamingIterator as _, Tree};

/// The extra query sources of one grammar. Each is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LanguageQuerySources {
    brackets: Option<String>,
    indents: Option<String>,
    outline: Option<String>,
    injections: Option<String>,
    folds: Option<String>,
}

impl LanguageQuerySources {
    /// No queries.
    pub fn new() -> Self {
        Self::default()
    }

    /// `brackets.scm`.
    pub fn brackets(mut self, source: impl Into<String>) -> Self {
        self.brackets = Some(source.into());
        self
    }

    /// `indents.scm`.
    pub fn indents(mut self, source: impl Into<String>) -> Self {
        self.indents = Some(source.into());
        self
    }

    /// `outline.scm`.
    pub fn outline(mut self, source: impl Into<String>) -> Self {
        self.outline = Some(source.into());
        self
    }

    /// `injections.scm`.
    pub fn injections(mut self, source: impl Into<String>) -> Self {
        self.injections = Some(source.into());
        self
    }

    /// `folds.scm`.
    pub fn folds(mut self, source: impl Into<String>) -> Self {
        self.folds = Some(source.into());
        self
    }

    /// Whether no query is set.
    pub fn is_empty(&self) -> bool {
        self.brackets.is_none()
            && self.indents.is_none()
            && self.outline.is_none()
            && self.injections.is_none()
            && self.folds.is_none()
    }

    /// `other`'s queries over these.
    fn merge(&mut self, other: Self) {
        let pairs = [
            (&mut self.brackets, other.brackets),
            (&mut self.indents, other.indents),
            (&mut self.outline, other.outline),
            (&mut self.injections, other.injections),
            (&mut self.folds, other.folds),
        ];
        for (slot, source) in pairs {
            if source.is_some() {
                *slot = source;
            }
        }
    }
}

/// The queries of one grammar, compiled.
#[derive(Default)]
pub(crate) struct CompiledQueries {
    brackets: Option<Query>,
    indents: Option<Query>,
    outline: Option<Query>,
    folds: Option<Query>,
}

impl CompiledQueries {
    pub(crate) fn has_indents(&self) -> bool {
        self.indents.is_some()
    }

    pub(crate) fn has_outline(&self) -> bool {
        self.outline.is_some()
    }

    pub(crate) fn has_folds(&self) -> bool {
        self.folds.is_some()
    }
}

#[derive(Default)]
struct Store {
    sources: HashMap<String, LanguageQuerySources>,
    compiled: HashMap<String, Arc<CompiledQueries>>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Adds queries to the grammar `grammar`, over the ones it has. When the
/// grammar is loaded they are checked now and a query that does not
/// compile is refused; otherwise they are checked once it loads. Open
/// editors pick them up on their next parse.
pub fn register_language_queries(grammar: &str, sources: LanguageQuerySources) -> Result<()> {
    if let Some(language) = grammar_language(grammar) {
        for (name, source) in [
            ("brackets.scm", &sources.brackets),
            ("indents.scm", &sources.indents),
            ("outline.scm", &sources.outline),
            ("injections.scm", &sources.injections),
            ("folds.scm", &sources.folds),
        ] {
            if let Some(source) = source {
                Query::new(&language, source)
                    .with_context(|| format!("the {name} of `{grammar}` does not compile"))?;
            }
        }
    }
    let injections = sources.injections.is_some();
    {
        let mut store = store();
        store
            .sources
            .entry(grammar.to_owned())
            .or_default()
            .merge(sources);
        store.compiled.remove(grammar);
    }
    if injections {
        apply_injections(grammar);
    }
    Ok(())
}

/// Takes the extra queries of `grammar` away. Returns whether it had any.
pub fn unregister_language_queries(grammar: &str) -> bool {
    let removed = {
        let mut store = store();
        store.compiled.remove(grammar);
        store.sources.remove(grammar)
    };
    let Some(removed) = removed else {
        return false;
    };
    if removed.injections.is_some()
        && let Some(config) = GrammarRegistry::singleton().language(grammar)
        && config.has_grammar()
    {
        GrammarRegistry::singleton().register(
            grammar,
            &GrammarConfig {
                injections: Default::default(),
                ..config
            },
        );
    }
    true
}

/// The `injections.scm` registered for `grammar`, for a grammar being
/// (re)loaded.
pub(crate) fn injections_source(grammar: &str) -> Option<String> {
    store()
        .sources
        .get(grammar)
        .and_then(|sources| sources.injections.clone())
}

/// Forgets the compiled queries of `grammar`, after the grammar changed.
pub(crate) fn invalidate(grammar: &str) {
    store().compiled.remove(grammar);
}

/// Puts the registered injections into the grammar's highlighter
/// configuration, when the grammar is loaded and the query compiles.
fn apply_injections(grammar: &str) {
    let Some(source) = injections_source(grammar) else {
        return;
    };
    let registry = GrammarRegistry::singleton();
    let Some(config) = registry.language(grammar) else {
        return;
    };
    let Some(language) = config.language.clone() else {
        return;
    };
    if Query::new(&language, &source).is_err() || config.injections.as_ref() == source {
        return;
    }
    registry.register(
        grammar,
        &GrammarConfig {
            injections: source.into(),
            ..config
        },
    );
}

fn grammar_language(grammar: &str) -> Option<tree_sitter::Language> {
    GrammarRegistry::singleton()
        .language(grammar)
        .and_then(|config| config.language)
}

/// The compiled queries of `grammar`, if it has any and is loaded.
pub(crate) fn queries_for(grammar: &str) -> Option<Arc<CompiledQueries>> {
    let mut store = store();
    if let Some(compiled) = store.compiled.get(grammar) {
        return Some(compiled.clone());
    }
    let sources = store.sources.get(grammar)?.clone();
    let language = grammar_language(grammar)?;
    let compile = |name: &str, source: &Option<String>| {
        let source = source.as_ref()?;
        match Query::new(&language, source) {
            Ok(query) => Some(query),
            Err(error) => {
                log::warn!("the {name} of `{grammar}` does not compile: {error}");
                None
            }
        }
    };
    let compiled = Arc::new(CompiledQueries {
        brackets: compile("brackets.scm", &sources.brackets),
        indents: compile("indents.scm", &sources.indents),
        outline: compile("outline.scm", &sources.outline),
        folds: compile("folds.scm", &sources.folds),
    });
    store.compiled.insert(grammar.to_owned(), compiled.clone());
    drop(store);
    // A grammar that loaded after its queries gets its injections now.
    apply_injections(grammar);
    Some(compiled)
}

/// A text provider over the rope, for queries with text predicates.
fn node_text(text: &Rope) -> impl FnMut(Node) -> std::iter::Once<String> + '_ {
    move |node: Node| std::iter::once(text.slice(node.byte_range()).to_string())
}

fn capture(query: &Query, names: &[&str]) -> Vec<u32> {
    names
        .iter()
        .filter_map(|name| query.capture_index_for_name(name))
        .collect()
}

/// The bracket pair at `offset` from `brackets.scm`: the `@open` or
/// `@close` token starting right after the caret, else the one ending right
/// before it, and its partner in the same match.
pub(crate) fn bracket_pair(
    queries: &CompiledQueries,
    tree: &Tree,
    text: &Rope,
    offset: usize,
) -> Option<Option<(Range<usize>, Range<usize>)>> {
    let query = queries.brackets.as_ref()?;
    let (Some(open), Some(close)) = (
        query.capture_index_for_name("open"),
        query.capture_index_for_name("close"),
    ) else {
        return Some(None);
    };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(offset.saturating_sub(1)..offset + 1);
    let mut matches = cursor.matches(query, tree.root_node(), node_text(text));
    let mut before = None;
    while let Some(found) = matches.next() {
        let node = |index| {
            found
                .captures()
                .iter()
                .find(|capture| capture.index == index)
                .map(|capture| capture.node.byte_range())
        };
        let (Some(open), Some(close)) = (node(open), node(close)) else {
            continue;
        };
        for (at, other) in [(&open, &close), (&close, &open)] {
            if at.start == offset {
                return Some(Some((at.clone(), other.clone())));
            }
            if at.end == offset && before.is_none() {
                before = Some((at.clone(), other.clone()));
            }
        }
    }
    Some(before)
}

/// The `@fold` nodes of `folds.scm` meeting `rows`.
pub(crate) fn fold_nodes<'tree>(
    queries: &CompiledQueries,
    tree: &'tree Tree,
    text: &Rope,
    rows: std::ops::RangeInclusive<usize>,
) -> Vec<Node<'tree>> {
    let Some(query) = queries.folds.as_ref() else {
        return Vec::new();
    };
    let folds = capture(query, &["fold"]);
    let mut cursor = QueryCursor::new();
    let start = text.line_start_offset(*rows.start().min(&text.lines_len()));
    cursor.set_byte_range(start..usize::MAX);
    let mut nodes = Vec::new();
    let mut captures = cursor.captures(query, tree.root_node(), node_text(text));
    while let Some((found, index)) = captures.next() {
        let capture = found.captures()[*index];
        if !folds.contains(&capture.index) {
            continue;
        }
        let node = capture.node;
        if node.start_position().row > *rows.end() {
            break;
        }
        if node.end_position().row + 1 >= *rows.start() {
            nodes.push(node);
        }
    }
    nodes
}

/// One symbol of `outline.scm`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutlineItem {
    /// The label: context text, then the name.
    pub label: String,
    /// The item node's byte range.
    pub range: Range<usize>,
    /// The name's byte range: where navigating puts the caret.
    pub name_range: Range<usize>,
    /// How many items enclose it.
    pub depth: usize,
}

/// The symbols of `outline.scm`, in source order, with their nesting.
pub(crate) fn outline_items(
    queries: &CompiledQueries,
    tree: &Tree,
    text: &Rope,
) -> Option<Vec<OutlineItem>> {
    let query = queries.outline.as_ref()?;
    let item = query.capture_index_for_name("item")?;
    let names = capture(query, &["name"]);
    let contexts = capture(query, &["context"]);
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), node_text(text));
    let mut items: Vec<OutlineItem> = Vec::new();
    while let Some(found) = matches.next() {
        let Some(node) = found
            .captures()
            .iter()
            .find(|capture| capture.index == item)
            .map(|capture| capture.node)
        else {
            continue;
        };
        let mut words = Vec::new();
        let mut name_range = None;
        for capture in found.captures() {
            let range = capture.node.byte_range();
            if contexts.contains(&capture.index) {
                words.push(text.slice(range).to_string());
            } else if names.contains(&capture.index) {
                words.push(text.slice(range.clone()).to_string());
                name_range.get_or_insert(range);
            }
        }
        let Some(name_range) = name_range else {
            continue;
        };
        let range = node.byte_range();
        if items.iter().any(|seen| seen.range == range) {
            continue;
        }
        items.push(OutlineItem {
            label: words.join(" "),
            range,
            name_range,
            depth: 0,
        });
    }
    items.sort_by_key(|item| (item.range.start, std::cmp::Reverse(item.range.end)));
    let mut open: Vec<Range<usize>> = Vec::new();
    for item in &mut items {
        while open
            .last()
            .is_some_and(|parent| parent.end <= item.range.start)
        {
            open.pop();
        }
        item.depth = open.len();
        open.push(item.range.clone());
    }
    Some(items)
}

/// What Enter inserts at `offset` by `indents.scm`: a newline and the new
/// line's indent, plus, when the caret sits right before the closing token
/// of an indenting node opened on its line, another newline back at the
/// line's indent. Returns the text and where the caret goes in it.
pub(crate) fn newline_with_indent(
    queries: &CompiledQueries,
    tree: &Tree,
    text: &Rope,
    offset: usize,
    unit: &str,
) -> Option<(String, usize)> {
    let query = queries.indents.as_ref()?;
    let indents = capture(query, &["indent", "indent.begin"]);
    let ends = capture(query, &["end", "outdent", "indent.end", "indent.branch"]);
    let row = text.offset_to_point(offset).row;
    let line_start = text.line_start_offset(row);
    let line = text.slice_line(row).to_string();
    let base: String = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let after = &line[(offset - line_start).min(line.len())..];
    let closer_at = offset + (after.len() - after.trim_start().len());

    let mut opens = false;
    let mut closes = false;
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(line_start..closer_at + 1);
    let mut captures = cursor.captures(query, tree.root_node(), node_text(text));
    while let Some((found, index)) = captures.next() {
        let capture = found.captures()[*index];
        let node = capture.node;
        if indents.contains(&capture.index)
            && node.start_position().row == row
            && node.start_byte() < offset
            && node.end_byte() > offset
            && node.end_position().row >= row
        {
            opens = true;
        }
        if ends.contains(&capture.index) && node.start_byte() == closer_at && closer_at >= offset {
            closes = true;
        }
    }
    let inner = if opens {
        format!("{base}{unit}")
    } else {
        base.clone()
    };
    let mut inserted = format!("\n{inner}");
    let caret = inserted.len();
    if opens && closes {
        inserted.push('\n');
        inserted.push_str(&base);
    }
    Some((inserted, caret))
}
