//! The Edit and Code menu actions the editor runs on its text: the
//! clipboard and undo through the engine, and Duplicate Line or Selection,
//! Join Lines and the comment toggles as text edits.
//!
//! The text edits are pure functions of the text and the selection
//! ([`TextEdit`]), so they are tested without a window.

use std::ops::Range;

use gpui_kit::base::input as engine;
use gpui_kit::{Action, Context, Focusable as _, Window};
use lang_lsp::bridge::{apply_text_edits, offset_to_lsp_position};

use super::FileEditor;

/// The action ids handled here.
pub(super) const ACTIONS: &[&str] = &[
    "$Undo",
    "$Redo",
    "$Cut",
    "$Copy",
    "$Paste",
    "$Delete",
    "$SelectAll",
    "EditorCloneCaretAbove",
    "EditorCloneCaretBelow",
    "SelectNextOccurrence",
    "SelectAllOccurrences",
    "UnselectPreviousOccurrence",
    "FindNext",
    "FindPrevious",
    "FindWordAtCaret",
    "FindPrevWordAtCaret",
    "MoveStatementUp",
    "MoveStatementDown",
    "Find",
    "Replace",
    "EditorDuplicate",
    "EditorJoinLines",
    "CommentByLineComment",
    "CommentByBlockComment",
];

/// Whether `id` is one of the actions of this module.
pub(super) fn handles(id: &str) -> bool {
    ACTIONS.contains(&id)
}

/// One replacement and the selection after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    /// The byte range replaced, in the text before the edit.
    pub range: Range<usize>,
    /// What replaces it.
    pub text: String,
    /// The selection afterwards, in bytes of the text after the edit.
    pub selection: Range<usize>,
}

/// The byte range of the lines `selection` touches, without the final line
/// break. A selection that ends at the start of a line does not touch it,
/// as in IntelliJ.
fn line_span(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = text[..selection.start].rfind('\n').map_or(0, |ix| ix + 1);
    let mut end = selection.end;
    if selection.end > selection.start && end > start && text[..end].ends_with('\n') {
        end -= 1;
    }
    let end = text[end..].find('\n').map_or(text.len(), |ix| end + ix);
    start..end
}

/// The column (in bytes) of `offset` in its line.
fn column_of(text: &str, offset: usize) -> usize {
    offset - text[..offset].rfind('\n').map_or(0, |ix| ix + 1)
}

/// `offset` moved down one line at the same column, clamped to that line;
/// the end of the text when there is no next line.
fn next_line_offset(text: &str, offset: usize) -> usize {
    let column = column_of(text, offset);
    let Some(next) = text[offset..].find('\n').map(|ix| offset + ix + 1) else {
        return text.len();
    };
    let next_end = text[next..].find('\n').map_or(text.len(), |ix| next + ix);
    let mut target = (next + column).min(next_end);
    while !text.is_char_boundary(target) {
        target -= 1;
    }
    target
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// Comment with Line Comment (`CommentByLineComment`): comments the lines
/// of the selection with `token` and a space at their smallest indent, or
/// uncomments them when every non-blank line is commented already. With no
/// selection the caret then moves to the next line, as IntelliJ does.
pub fn toggle_line_comment(text: &str, selection: Range<usize>, token: &str) -> TextEdit {
    let span = line_span(text, &selection);
    let lines: Vec<&str> = text[span.clone()].split('\n').collect();
    let non_blank = || lines.iter().filter(|line| !line.trim().is_empty());
    let commented = non_blank().count() > 0
        && non_blank().all(|line| line.trim_start_matches([' ', '\t']).starts_with(token));
    let min_indent = non_blank().map(|line| indent_len(line)).min().unwrap_or(0);

    let mut out = Vec::with_capacity(lines.len());
    // Bytes added (or removed) before the selection start and end.
    let (mut start_shift, mut end_shift) = (0isize, 0isize);
    let mut line_start = span.start;
    for line in &lines {
        let (new_line, at, delta) =
            if line.trim().is_empty() && !lines.is_empty() && lines.len() > 1 {
                (line.to_string(), 0, 0isize)
            } else if commented {
                let indent = indent_len(line);
                let rest = &line[indent + token.len()..];
                let removed = token.len() + usize::from(rest.starts_with(' '));
                let new_line = format!("{}{}", &line[..indent], &line[indent + removed..]);
                (new_line, indent, -(removed as isize))
            } else {
                let at = min_indent.min(line.len());
                let new_line = format!("{}{} {}", &line[..at], token, &line[at..]);
                (new_line, at, (token.len() + 1) as isize)
            };
        let insert_at = line_start + at;
        if selection.start > insert_at || (selection.start == insert_at && delta > 0 && at > 0) {
            start_shift += delta;
        }
        if selection.end > insert_at || (selection.end == insert_at && delta > 0 && at > 0) {
            end_shift += delta;
        }
        out.push(new_line);
        line_start += line.len() + 1;
    }
    let new_text = out.join("\n");
    let shift = |offset: usize, by: isize| (offset as isize + by).max(span.start as isize) as usize;
    let mut new_selection = shift(selection.start, start_shift)..shift(selection.end, end_shift);
    if selection.is_empty() {
        let after = format!("{}{}{}", &text[..span.start], new_text, &text[span.end..]);
        let caret = next_line_offset(&after, new_selection.start);
        new_selection = caret..caret;
    }
    TextEdit {
        range: span,
        text: new_text,
        selection: new_selection,
    }
}

/// Comment with Block Comment (`CommentByBlockComment`): wraps the
/// selection in `open` and `close`, or unwraps it when it is a block
/// comment already. With no selection it inserts an empty comment with the
/// caret inside, or removes the empty comment around the caret.
pub fn toggle_block_comment(
    text: &str,
    selection: Range<usize>,
    open: &str,
    close: &str,
) -> TextEdit {
    let selected = &text[selection.clone()];
    if selected.len() >= open.len() + close.len()
        && selected.starts_with(open)
        && selected.ends_with(close)
    {
        let inner = &selected[open.len()..selected.len() - close.len()];
        return TextEdit {
            range: selection.clone(),
            text: inner.to_string(),
            selection: selection.start..selection.start + inner.len(),
        };
    }
    if selection.is_empty()
        && text[..selection.start].ends_with(open)
        && text[selection.start..].starts_with(close)
    {
        let start = selection.start - open.len();
        return TextEdit {
            range: start..selection.start + close.len(),
            text: String::new(),
            selection: start..start,
        };
    }
    let wrapped = format!("{open}{selected}{close}");
    let new_selection = if selection.is_empty() {
        let caret = selection.start + open.len();
        caret..caret
    } else {
        selection.start..selection.start + wrapped.len()
    };
    TextEdit {
        range: selection,
        text: wrapped,
        selection: new_selection,
    }
}

/// Duplicate Line or Selection (`EditorDuplicate`): a copy of the selection
/// after it, selected; with no selection, a copy of the caret's line below
/// it, with the caret at the same column in the copy.
pub fn duplicate(text: &str, selection: Range<usize>) -> TextEdit {
    if selection.is_empty() {
        let span = line_span(text, &selection);
        let line = &text[span.clone()];
        let caret = selection.start + line.len() + 1;
        return TextEdit {
            range: span.end..span.end,
            text: format!("\n{line}"),
            selection: caret..caret,
        };
    }
    let selected = &text[selection.clone()];
    TextEdit {
        range: selection.end..selection.end,
        text: selected.to_string(),
        selection: selection.end..selection.end + selected.len(),
    }
}

/// Join Lines (`EditorJoinLines`): joins the caret's line with the next,
/// or the selected lines into one, replacing each line break and the next
/// line's indent with one space. The caret goes before the last join's
/// space.
pub fn join_lines(text: &str, selection: Range<usize>) -> Option<TextEdit> {
    let mut span = line_span(text, &selection);
    let lines_selected = text[span.clone()].contains('\n');
    if !lines_selected {
        // One line: join it with the next.
        let next_end = text[span.end..]
            .strip_prefix('\n')
            .map(|rest| span.end + 1 + rest.find('\n').unwrap_or(rest.len()))?;
        span.end = next_end;
    }
    let lines: Vec<&str> = text[span.clone()].split('\n').collect();
    let mut joined = lines[0].trim_end().to_string();
    let mut caret = joined.len();
    for line in &lines[1..] {
        let rest = line.trim_start_matches([' ', '\t']);
        caret = joined.len();
        if !joined.is_empty() && !rest.is_empty() {
            joined.push(' ');
        }
        joined.push_str(rest.trim_end());
    }
    let caret = span.start + caret;
    Some(TextEdit {
        range: span,
        text: joined,
        selection: caret..caret,
    })
}

/// Keep the newest match active, including when a search wraps.
fn occurrences(
    text: &str,
    mut selected: Vec<(Range<usize>, bool)>,
    range: Range<usize>,
    id: &str,
) -> Vec<(Range<usize>, bool)> {
    let empty = selected[0].0.is_empty();
    if id == "UnselectPreviousOccurrence" {
        if selected.len() == 1 {
            return vec![(range.end..range.end, false)];
        }
        selected.remove(0);
        let previous = selected
            .iter()
            .rposition(|(r, _)| r.start < range.start)
            .unwrap_or(selected.len() - 1);
        selected.rotate_left(previous);
        return selected;
    }
    if empty && id == "SelectNextOccurrence" {
        return vec![(range, false)];
    }
    let needle = &text[range.clone()];
    let matches = text
        .match_indices(needle)
        .map(|(start, _)| start..start + needle.len());
    if id == "SelectAllOccurrences" {
        return std::iter::once((range.clone(), false))
            .chain(
                matches
                    .filter(|r| r.end <= range.start || r.start >= range.end)
                    .map(|r| (r, false)),
            )
            .collect();
    }
    let add = id == "SelectNextOccurrence";
    let mut available = matches.filter(|r| {
        !add || selected
            .iter()
            .all(|(s, _)| s.end <= r.start || s.start >= r.end)
    });
    let found = if matches!(id, "FindPrevious" | "FindPrevWordAtCaret") {
        available
            .clone()
            .take_while(|r| r.end <= range.start)
            .last()
            .or_else(|| available.last())
    } else {
        available
            .clone()
            .find(|r| r.start >= range.end)
            .or_else(|| available.next())
    };
    if let Some(next) = found {
        if !add {
            selected.clear();
        }
        selected.insert(0, (next, false));
    }
    selected
}

fn move_lines(text: &str, selection: Range<usize>, up: bool) -> Option<TextEdit> {
    let span = line_span(text, &selection);
    let lines = &text[span.clone()];
    let (range, replacement, shift) = if up {
        let end = span.start.checked_sub(1)?;
        let start = text[..end].rfind('\n').map_or(0, |i| i + 1);
        (
            start..span.end,
            format!("{lines}\n{}", &text[start..end]),
            -((span.start - start) as isize),
        )
    } else {
        let start = span.end + 1;
        let after = text.get(start..)?.split('\n').next()?;
        (
            span.start..start + after.len(),
            format!("{after}\n{lines}"),
            (after.len() + 1) as isize,
        )
    };
    Some(TextEdit {
        range,
        text: replacement,
        selection: selection.start.saturating_add_signed(shift)
            ..selection.end.saturating_add_signed(shift).min(text.len()),
    })
}

impl FileEditor {
    /// Runs one of [`ACTIONS`].
    pub(super) fn run_edit_action(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine: Option<Box<dyn Action>> = match id {
            "$Undo" => Some(Box::new(engine::Undo)),
            "$Redo" => Some(Box::new(engine::Redo)),
            "$Cut" => Some(Box::new(engine::Cut)),
            "$Copy" => Some(Box::new(engine::Copy)),
            "$Paste" => Some(Box::new(engine::Paste)),
            "$Delete" => Some(Box::new(engine::Delete)),
            "$SelectAll" => Some(Box::new(engine::SelectAll)),
            "EditorCloneCaretAbove" => Some(Box::new(engine::AddCursorAbove)),
            "EditorCloneCaretBelow" => Some(Box::new(engine::AddCursorBelow)),
            "Find" => Some(Box::new(engine::Search)),
            "Replace" => Some(Box::new(engine::Replace)),
            _ => None,
        };
        if let Some(action) = engine {
            // The engine's own bindings handle these keys; from a menu the
            // action goes to the engine, which has focus inside the editor.
            let focus = self.state.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            window.dispatch_action(action, cx);
            return;
        }
        match id {
            "FindNext" | "FindPrevious" if self.find_bar.is_some() => {
                self.step_match(id == "FindPrevious", cx);
                return;
            }
            "SelectNextOccurrence"
            | "SelectAllOccurrences"
            | "UnselectPreviousOccurrence"
            | "FindNext"
            | "FindPrevious"
            | "FindWordAtCaret"
            | "FindPrevWordAtCaret" => {
                self.state.update(cx, |state, cx| {
                    let selections = state.selections();
                    let primary = &selections[0].0;
                    let range = if primary.is_empty() {
                        super::insight::word_at(state.text(), state.cursor())
                    } else {
                        Some(primary.clone())
                    };
                    if let Some(range) = range {
                        let next = occurrences(&state.text().to_string(), selections, range, id);
                        state.set_selections(next, cx);
                    }
                });
                return;
            }
            _ => {}
        }
        let (text, selection) = {
            let state = self.state.read(cx);
            (state.text().to_string(), state.selected_range())
        };
        let language = self.language.as_ref();
        let edit = match id {
            "MoveStatementUp" | "MoveStatementDown" => {
                move_lines(&text, selection, id == "MoveStatementUp")
            }
            "EditorDuplicate" => Some(duplicate(&text, selection)),
            "EditorJoinLines" => join_lines(&text, selection),
            "CommentByLineComment" => language
                .and_then(|language| language.line_comment_token())
                .map(|token| toggle_line_comment(&text, selection.clone(), token))
                .or_else(|| {
                    // Languages with only block comments comment lines
                    // with them, as IntelliJ does for HTML.
                    let (open, close) = language?.block_comment_tokens()?;
                    let span = line_span(&text, &selection);
                    Some(toggle_block_comment(&text, span, open, close))
                }),
            "CommentByBlockComment" => language
                .and_then(|language| language.block_comment_tokens())
                .map(|(open, close)| toggle_block_comment(&text, selection, open, close)),
            _ => None,
        };
        if let Some(edit) = edit {
            self.apply_text_edit(edit, window, cx);
        }
    }

    /// Applies `edit` as one undoable step and sets its selection.
    ///
    /// The edit goes in at its range without touching the selection first,
    /// so Undo restores the caret and selection from before the edit, as
    /// IntelliJ does, rather than selecting the replaced lines.
    pub(super) fn apply_text_edit(
        &mut self,
        edit: TextEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            let rope = state.text().clone();
            let lsp_edit = lsp_types::TextEdit::new(
                lsp_types::Range::new(
                    offset_to_lsp_position(&rope, edit.range.start),
                    offset_to_lsp_position(&rope, edit.range.end),
                ),
                edit.text,
            );
            apply_text_edits(state, vec![lsp_edit], window, cx);
            state.set_selected_range(edit.selection, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies `edit` to `text`, returning the text and the selected text
    /// marked with `|` for an empty selection or `[...]`.
    fn apply(text: &str, edit: &TextEdit) -> String {
        let mut out = String::new();
        out.push_str(&text[..edit.range.start]);
        out.push_str(&edit.text);
        out.push_str(&text[edit.range.end..]);
        let sel = &edit.selection;
        if sel.is_empty() {
            out.insert(sel.start, '|');
        } else {
            out.insert(sel.end, ']');
            out.insert(sel.start, '[');
        }
        out
    }

    /// `text` with `|` for the caret or `[` `]` around the selection.
    fn parse(marked: &str) -> (String, Range<usize>) {
        if let Some(caret) = marked.find('|') {
            return (marked.replace('|', ""), caret..caret);
        }
        let start = marked.find('[').unwrap();
        let end = marked.find(']').unwrap() - 1;
        (marked.replace(['[', ']'], ""), start..end)
    }

    fn run(marked: &str, f: impl Fn(&str, Range<usize>) -> TextEdit) -> String {
        let (text, selection) = parse(marked);
        apply(&text, &f(&text, selection))
    }

    #[test]
    fn line_comment_toggles_the_caret_line_and_moves_down() {
        let line = |text: &str, sel| toggle_line_comment(text, sel, "//");
        assert_eq!(
            run("fn a() {\n    l|et x = 1;\n}\n", line),
            "fn a() {\n    // let x = 1;\n}|\n"
        );
        assert_eq!(
            run("fn a() {\n    // l|et x = 1;\n}\n", line),
            "fn a() {\n    let x = 1;\n}|\n"
        );
        assert_eq!(run("a|\nb", line), "// a\nb|");
    }

    #[test]
    fn line_comment_comments_every_selected_line_at_the_smallest_indent() {
        let line = |text: &str, sel| toggle_line_comment(text, sel, "#");
        assert_eq!(
            run("[  a\n    b\n\n  c]\n", line),
            "[  # a\n  #   b\n\n  # c]\n"
        );
        assert_eq!(run("[  # a\n  #   b\n]x\n", line), "[  a\n    b\n]x\n");
    }

    #[test]
    fn block_comment_wraps_and_unwraps() {
        let block = |text: &str, sel| toggle_block_comment(text, sel, "/*", "*/");
        assert_eq!(run("a [b] c", block), "a [/*b*/] c");
        assert_eq!(run("a [/*b*/] c", block), "a [b] c");
        assert_eq!(run("a | c", block), "a /*|*/ c");
        assert_eq!(run("a /*|*/ c", block), "a | c");
    }

    #[test]
    fn duplicate_copies_the_line_or_the_selection() {
        assert_eq!(run("ab|c\nd", duplicate), "abc\nab|c\nd");
        assert_eq!(run("a[bc]d", duplicate), "abc[bc]d");
    }

    #[test]
    fn join_lines_trims_the_next_indent() {
        let join = |text: &str, sel| join_lines(text, sel).unwrap();
        assert_eq!(run("let x =|\n    1;\n", join), "let x =| 1;\n");
        assert_eq!(run("[a\n  b\n  c]\nd", join), "a b| c\nd");
        assert!(join_lines("last line", 2..2).is_none());
    }
}
