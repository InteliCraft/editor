//! Tree-sitter parsing for the editor: the highlighter adapter the engine
//! drives, fold candidates, breadcrumbs, and bracket matching.
//!
//! gpui-component's own adapter is crate-private, so this one wraps its
//! public [`SyntaxHighlighter`]. It parses synchronously on every edit (an
//! incremental reparse costs microseconds) and keeps the parser behind a
//! shared handle, so the editor can read the tree for breadcrumbs and
//! matched braces. The fold logic follows gpui-component's
//! `highlighter/input_adapter.rs` (Apache-2.0).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope, RopeExt as _,
};
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::{Context, HighlightStyle, SharedString, Window};

use crate::grammar;

/// A shared handle on the parser of one editor.
#[derive(Clone, Default)]
pub struct SyntaxTree {
    slot: Rc<RefCell<Option<Rc<RefCell<SyntaxHighlighter>>>>>,
    closers: FoldClosers,
}

impl SyntaxTree {
    /// The highlighter factory to install on the editor state. Each
    /// highlighter it creates replaces the one this handle reads.
    pub fn factory(&self) -> InputHighlighterFactory {
        let slot = self.slot.clone();
        let closers = self.closers.clone();
        Rc::new(move |language: &str| {
            if !grammar::has_grammar(language) {
                *slot.borrow_mut() = None;
                return None;
            }
            let inner = Rc::new(RefCell::new(SyntaxHighlighter::new(language)));
            *slot.borrow_mut() = Some(inner.clone());
            Some(Box::new(TreeSitterHighlighter {
                inner,
                closers: closers.clone(),
            }) as Box<dyn InputHighlighter>)
        })
    }

    /// The closing text of folded bracket blocks, by fold start row.
    pub fn fold_closers(&self) -> FoldClosers {
        self.closers.clone()
    }

    /// Runs `f` with the current tree and the text it was parsed from.
    fn with_tree<R>(&self, f: impl FnOnce(&tree_sitter::Tree, &Rope) -> R) -> Option<R> {
        let slot = self.slot.borrow();
        let highlighter = slot.as_ref()?.borrow();
        let tree = highlighter.tree()?;
        Some(f(tree, highlighter.text()))
    }

    /// The scopes around `offset`, outermost first.
    pub fn breadcrumbs(&self, offset: usize) -> Vec<Breadcrumb> {
        self.with_tree(|tree, text| breadcrumbs(tree, text, offset))
            .unwrap_or_default()
    }

    /// The highlight capture names the syntax highlighter gives the whole
    /// text (`tag`, `property`, `string`…), by byte range: what the editor
    /// colors through the scheme. Empty without a grammar.
    pub fn highlight_captures(&self) -> Vec<(Range<usize>, SharedString)> {
        let slot = self.slot.borrow();
        let Some(highlighter) = slot.as_ref() else {
            return Vec::new();
        };
        let highlighter = highlighter.borrow();
        let names = CaptureNames::default();
        let styles = highlighter.styles(&(0..highlighter.text().len()), &names);
        let names = names
            .0
            .into_inner()
            .unwrap_or_else(|poison| poison.into_inner());
        styles
            .into_iter()
            .filter_map(|(range, style)| {
                let name = names.get(style.fade_out? as usize)?;
                Some((range, name.clone()))
            })
            .collect()
    }

    /// The bracket at or just before `offset` and its partner.
    pub fn matching_brackets(&self, offset: usize) -> Option<(Range<usize>, Range<usize>)> {
        self.with_tree(|tree, _| matching_brackets(tree, offset))
            .flatten()
    }
}

/// Resolves each capture name to a style that encodes the name's index,
/// so the highlighter's ranges map back to the names.
#[derive(Default)]
struct CaptureNames(std::sync::Mutex<Vec<SharedString>>);

impl HighlightStyleResolver for CaptureNames {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        let mut names = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let ix = match names.iter().position(|known| known == name) {
            Some(ix) => ix,
            None => {
                names.push(SharedString::from(name.to_owned()));
                names.len() - 1
            }
        };
        Some(HighlightStyle {
            fade_out: Some(ix as f32),
            ..HighlightStyle::default()
        })
    }
}

struct TreeSitterHighlighter {
    inner: Rc<RefCell<SyntaxHighlighter>>,
    closers: FoldClosers,
}

fn to_tree_sitter_edit(edit: InputEdit) -> tree_sitter::InputEdit {
    let point =
        |point: gpui_kit::base::input::Point| tree_sitter::Point::new(point.row, point.column);
    tree_sitter::InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: point(edit.start_position),
        old_end_position: point(edit.old_end_position),
        new_end_position: point(edit.new_end_position),
    }
}

impl InputHighlighter for TreeSitterHighlighter {
    fn language(&self) -> SharedString {
        self.inner.borrow().language().clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.inner
            .borrow_mut()
            .update(edit.map(to_tree_sitter_edit), text, None);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.inner.borrow().styles(range, resolver)
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(|tree| fold_ranges(tree, text, 0..=usize::MAX, Some(&self.closers)))
            .unwrap_or_default()
    }

    fn fold_ranges_for_edit(&self, range: Range<usize>, text: &Rope) -> Vec<FoldRange> {
        let start_row = text.offset_to_point(range.start).row;
        let end_row = text.offset_to_point(range.end.min(text.len())).row;
        self.inner
            .borrow()
            .tree()
            .map(|tree| fold_ranges(tree, text, start_row..=end_row, Some(&self.closers)))
            .unwrap_or_default()
    }
}

/// Closing text of folded bracket blocks by fold start row: IntelliJ folds
/// `fn f() {` … `}` into one line, `fn f() {...}`, so the fold hides the
/// closing row and the placeholder shows its text.
pub type FoldClosers = Rc<RefCell<std::collections::HashMap<usize, SharedString>>>;

/// Fold candidates: every multi-row named node whose rows meet `rows`. The
/// closing text of bracket blocks goes to `closers`.
fn fold_ranges(
    tree: &tree_sitter::Tree,
    text: &Rope,
    rows: std::ops::RangeInclusive<usize>,
    closers: Option<&FoldClosers>,
) -> Vec<FoldRange> {
    fn collect(
        node: tree_sitter::Node,
        text: &Rope,
        rows: &std::ops::RangeInclusive<usize>,
        ranges: &mut Vec<(FoldRange, Option<String>)>,
    ) {
        let start = node.start_position().row;
        let end = node.end_position().row;
        if end == start || end + 1 < *rows.start() || start > *rows.end() {
            return;
        }
        if let Some(range) = fold_range(node, text) {
            ranges.push(range);
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            collect(child, text, rows, ranges);
        }
    }

    let root = tree.root_node();
    let mut ranges = Vec::new();
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        collect(child, text, &rows, &mut ranges);
    }
    ranges.sort_by_key(|(range, _)| range.start_line);
    ranges.dedup_by_key(|(range, _)| range.start_line);
    if let Some(closers) = closers {
        let mut closers = closers.borrow_mut();
        for (range, closer) in &ranges {
            match closer {
                Some(closer) => closers.insert(range.start_line, closer.clone().into()),
                None => closers.remove(&range.start_line),
            };
        }
    }
    ranges.into_iter().map(|(range, _)| range).collect()
}

/// The fold of a multi-row node, and the closing text the placeholder shows
/// when the fold hides a bracket block's closing row.
fn fold_range(node: tree_sitter::Node, text: &Rope) -> Option<(FoldRange, Option<String>)> {
    let start = node.start_position().row;
    let end = node.end_position().row;
    if node.end_position().column == 0 {
        return (end - start >= 2).then(|| (FoldRange::new(start, end), None));
    }
    let start_line = text.slice_line(start).to_string();
    let end_line = text.slice_line(end).to_string();
    let line_start = text.line_start_offset(end);
    let rest = end_line.get(node.end_byte().checked_sub(line_start)?..)?;
    if closes_opened_bracket(&start_line, &end_line) && !has_code_after(rest) {
        let closer = end_line.trim();
        return Some((FoldRange::new(start, end + 1), Some(closer.to_owned())));
    }
    if closes_opened_bracket(&start_line, &end_line) || has_code_after(rest) {
        (end - start >= 2).then(|| (FoldRange::new(start, end), None))
    } else {
        Some((FoldRange::new(start, end + 1), None))
    }
}

fn closes_opened_bracket(first_row: &str, last_row: &str) -> bool {
    let close = match first_row.trim_end().chars().last() {
        Some('(') => ')',
        Some('[') => ']',
        Some('{') => '}',
        _ => return false,
    };
    last_row.trim_start().starts_with(close)
}

fn has_code_after(rest: &str) -> bool {
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';' || c == ',');
    !(rest.is_empty() || rest.starts_with("//") || rest.starts_with('#') || rest.starts_with("--"))
}

/// What a breadcrumb names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BreadcrumbKind {
    /// A module or namespace.
    Module,
    /// A class, struct, enum, trait, or interface.
    Type,
    /// An `impl` block.
    Impl,
    /// A function or method.
    Function,
}

/// One scope of the breadcrumbs bar: `impl Editor` › `fn render()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breadcrumb {
    kind: BreadcrumbKind,
    label: SharedString,
    offset: usize,
}

impl Breadcrumb {
    /// What the scope is.
    pub fn kind(&self) -> BreadcrumbKind {
        self.kind
    }

    /// The text shown for the scope.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The byte offset where the scope starts; navigating to the
    /// breadcrumb moves the caret there.
    pub fn offset(&self) -> usize {
        self.offset
    }
}

/// The scope kind of a tree-sitter node kind, across the bundled grammars.
fn scope_kind(kind: &str) -> Option<BreadcrumbKind> {
    Some(match kind {
        "mod_item" | "namespace_definition" | "module" | "package_declaration" => {
            BreadcrumbKind::Module
        }
        "impl_item" => BreadcrumbKind::Impl,
        "struct_item"
        | "enum_item"
        | "trait_item"
        | "union_item"
        | "class_definition"
        | "class_declaration"
        | "interface_declaration"
        | "enum_declaration"
        | "record_declaration"
        | "class_specifier"
        | "struct_specifier"
        | "object_declaration"
        | "type_declaration"
        | "class" => BreadcrumbKind::Type,
        "function_item"
        | "function_signature_item"
        | "function_definition"
        | "function_declaration"
        | "method_declaration"
        | "method_definition"
        | "constructor_declaration"
        | "arrow_function"
        | "generator_function_declaration" => BreadcrumbKind::Function,
        _ => return None,
    })
}

fn node_text(node: tree_sitter::Node, text: &Rope) -> String {
    text.slice(node.start_byte()..node.end_byte()).to_string()
}

fn scope_label(node: tree_sitter::Node, kind: BreadcrumbKind, text: &Rope) -> Option<String> {
    if kind == BreadcrumbKind::Impl {
        let ty = node
            .child_by_field_name("type")
            .map(|ty| node_text(ty, text))?;
        return Some(match node.child_by_field_name("trait") {
            Some(tr) => format!("impl {} for {ty}", node_text(tr, text)),
            None => format!("impl {ty}"),
        });
    }
    let name = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("declarator"))
        .map(|name| {
            // C declarators nest the name: `foo(int a)` → `foo`.
            let mut name = name;
            while let Some(inner) = name.child_by_field_name("declarator") {
                name = inner;
            }
            node_text(name, text)
        })?;
    Some(match kind {
        BreadcrumbKind::Function => format!("{name}()"),
        _ => name,
    })
}

fn breadcrumbs(tree: &tree_sitter::Tree, text: &Rope, offset: usize) -> Vec<Breadcrumb> {
    let mut crumbs = Vec::new();
    let Some(mut node) = tree.root_node().descendant_for_byte_range(offset, offset) else {
        return crumbs;
    };
    loop {
        if let Some(kind) = scope_kind(node.kind())
            && let Some(label) = scope_label(node, kind, text)
        {
            crumbs.push(Breadcrumb {
                kind,
                label: label.into(),
                offset: node.start_byte(),
            });
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => break,
        }
    }
    crumbs.reverse();
    crumbs
}

const BRACKETS: [(&str, &str); 3] = [("(", ")"), ("[", "]"), ("{", "}")];

fn partner(kind: &str) -> Option<(&'static str, bool)> {
    BRACKETS.iter().find_map(|(open, close)| {
        if kind == *open {
            Some((*close, true))
        } else if kind == *close {
            Some((*open, false))
        } else {
            None
        }
    })
}

/// The bracket right after or right before `offset`, and its partner among
/// its siblings: IntelliJ's `BraceHighlightingHandler` checks both sides of
/// the caret, the right side first.
fn matching_brackets(
    tree: &tree_sitter::Tree,
    offset: usize,
) -> Option<(Range<usize>, Range<usize>)> {
    let candidates = [Some(offset), offset.checked_sub(1)];
    for at in candidates.into_iter().flatten() {
        let Some(node) = tree.root_node().descendant_for_byte_range(at, at + 1) else {
            continue;
        };
        if node.child_count() > 0 || node.start_byte() != at {
            continue;
        }
        let Some((other, forward)) = partner(node.kind()) else {
            continue;
        };
        let parent = node.parent()?;
        let mut cursor = parent.walk();
        let children: Vec<_> = parent.children(&mut cursor).collect();
        let found = if forward {
            children.iter().rev().find(|child| child.kind() == other)
        } else {
            children.iter().find(|child| child.kind() == other)
        };
        if let Some(found) = found
            && found.id() != node.id()
        {
            return Some((node.byte_range(), found.byte_range()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::grammar;

    /// Records the highlight name the highlighter resolves for each range.
    #[derive(Default)]
    struct Names(Mutex<Vec<String>>);

    impl HighlightStyleResolver for Names {
        fn style(&self, name: &str) -> Option<HighlightStyle> {
            let mut names = self.0.lock().unwrap();
            let ix = names
                .iter()
                .position(|known| known == name)
                .unwrap_or_else(|| {
                    names.push(name.to_owned());
                    names.len() - 1
                });
            // Encode the name's index in the weight so ranges can be mapped
            // back to names.
            Some(HighlightStyle {
                fade_out: Some(ix as f32),
                ..HighlightStyle::default()
            })
        }
    }

    fn captures(language: &str, source: &str) -> Vec<(String, String)> {
        grammar::register_refinements();
        let text = Rope::from(source);
        let mut highlighter = SyntaxHighlighter::new(language);
        assert_eq!(highlighter.language().as_ref(), language, "query compiles");
        highlighter.update(None, &text, None);
        let names = Names::default();
        let styles = highlighter.styles(&(0..text.len()), &names);
        let names = names.0.lock().unwrap();
        styles
            .into_iter()
            .filter_map(|(range, style)| {
                let name = names.get(style.fade_out? as usize)?.clone();
                Some((source[range].to_owned(), name))
            })
            .collect()
    }

    fn name_of<'a>(captures: &'a [(String, String)], text: &str) -> Option<&'a str> {
        captures
            .iter()
            .find(|(range, _)| range == text)
            .map(|(_, name)| name.as_str())
    }

    #[test]
    fn rust_refinements_split_declarations_and_literals() {
        let captures = captures("rust", "fn answer() -> u32 { let done = true; helper(42) }");
        assert_eq!(name_of(&captures, "answer"), Some("function.definition"));
        assert_eq!(name_of(&captures, "helper"), Some("function"));
        assert_eq!(name_of(&captures, "42"), Some("number"));
        assert_eq!(name_of(&captures, "true"), Some("boolean"));
        assert_eq!(name_of(&captures, "fn"), Some("keyword"));
    }

    #[test]
    fn every_refined_query_compiles() {
        for language in grammar::refined_languages() {
            grammar::register_refinements();
            let highlighter = SyntaxHighlighter::new(language);
            assert_eq!(highlighter.language().as_ref(), language);
        }
    }

    #[test]
    fn folds_breadcrumbs_and_brackets_come_from_the_tree() {
        grammar::register_refinements();
        let source = "impl Store {\n    fn put(&self) {\n        work();\n    }\n}\n";
        let text = Rope::from(source);
        let mut highlighter = SyntaxHighlighter::new("rust");
        highlighter.update(None, &text, None);
        let tree = highlighter.tree().unwrap();

        let folds = fold_ranges(tree, &text, 0..=usize::MAX, None);
        assert!(folds.iter().any(|fold| fold.start_line == 0));
        assert!(folds.iter().any(|fold| fold.start_line == 1));

        let offset = source.find("work").unwrap();
        let labels: Vec<_> = breadcrumbs(tree, &text, offset)
            .into_iter()
            .map(|crumb| crumb.label.to_string())
            .collect();
        assert_eq!(labels, ["impl Store", "put()"]);

        let open = source.find("{\n        work").unwrap();
        let (first, second) = matching_brackets(tree, open).unwrap();
        assert_eq!(first, open..open + 1);
        assert_eq!(&source[second.clone()], "}");
        assert_eq!(second.start, source.find("}\n}").unwrap());
    }
}
