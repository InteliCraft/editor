//! Accept a lookup item. LSP ranges are UTF-16 and refer to the document
//! *before* inserting the completion, even for imports resolved later.

use std::{ops::Range, rc::Rc};

use gpui_kit::{
    Context, Window,
    base::input::{EditorState, Rope},
};
use lang_api::{Capability, SharedLanguageService};
use lang_lsp::bridge::{apply_text_edits, lsp_position_to_offset, offset_to_lsp_position};
use lsp_types::{CompletionItem, CompletionTextEdit, InsertTextFormat, TextEdit};

use super::lookup::identifier_end;

pub(super) fn accept(
    state: &mut EditorState,
    service: Option<SharedLanguageService>,
    mut item: CompletionItem,
    start: usize,
    replace: bool,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if !state.is_editable() {
        return;
    }
    let before = state.text().clone();
    let cursor = state.cursor();
    let (range, value) = match item.text_edit.as_ref() {
        Some(CompletionTextEdit::Edit(edit)) => (Some(edit.range), &edit.new_text),
        Some(CompletionTextEdit::InsertAndReplace(edit)) => (
            Some(if replace { edit.replace } else { edit.insert }),
            &edit.new_text,
        ),
        None => (None, item.insert_text.as_ref().unwrap_or(&item.label)),
    };
    let mut replaced = range
        .map(|r| lsp_position_to_offset(&before, r.start)..lsp_position_to_offset(&before, r.end))
        .unwrap_or(start.min(cursor)..cursor);
    if replaced.start > cursor || replaced.end < cursor {
        return;
    }
    if replace {
        replaced.end = replaced.end.max(identifier_end(&before, cursor));
    }
    // Send resolve against the same snapshot the item describes. Do not
    // stall typing or drop the accepted text if the server is slow or fails.
    let resolve = service
        .filter(|s| {
            item.additional_text_edits.is_none() && s.supports(Capability::CompletionResolve)
        })
        .map(|s| s.resolve_completion(item.clone()));
    let (label, selection) = if item.insert_text_format == Some(InsertTextFormat::SNIPPET) {
        expand_snippet(value)
    } else {
        (value.clone(), None)
    };
    // Hand the engine one explicit byte range. Its insertText shortcut would
    // append to the typed prefix and its textEdit uses character columns.
    item.label = label;
    item.insert_text = None;
    item.text_edit = None;
    state.insert_completion(&item, replaced.clone(), window, cx);
    if let Some(range) = selection {
        state.set_selected_range(replaced.start + range.start..replaced.start + range.end, cx);
    }
    let change = Insertion {
        before,
        replaced,
        after: state.text().clone(),
    };
    if let Some(edits) = item.additional_text_edits {
        change.apply(state, edits, window, cx);
    } else if let Some(resolve) = resolve {
        let Some(provider) = state.lsp().completion_provider.clone() else {
            return;
        };
        cx.spawn_in(window, async move |editor, cx| {
            let Ok(resolved) = resolve.await else { return };
            let Some(edits) = resolved.additional_text_edits else {
                return;
            };
            let _ = editor.update_in(cx, |state, window, cx| {
                if state
                    .lsp()
                    .completion_provider
                    .as_ref()
                    .is_some_and(|p| Rc::ptr_eq(p, &provider))
                    && state.is_editable()
                    && state.text() == &change.after
                {
                    change.apply(state, edits, window, cx);
                }
            });
        })
        .detach();
    }
}

struct Insertion {
    before: Rope,
    replaced: Range<usize>,
    after: Rope,
}

impl Insertion {
    fn apply(
        self,
        state: &mut EditorState,
        mut edits: Vec<TextEdit>,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        if edits.is_empty() {
            return;
        }
        let delta = self.after.len() as isize - self.before.len() as isize;
        let mut shifts = Vec::new();
        for edit in &mut edits {
            let mut start = lsp_position_to_offset(&self.before, edit.range.start);
            let mut end = lsp_position_to_offset(&self.before, edit.range.end);
            if start > end
                || offset_to_lsp_position(&self.before, start) != edit.range.start
                || offset_to_lsp_position(&self.before, end) != edit.range.end
            {
                return;
            }
            if end > self.replaced.start {
                if start < self.replaced.end {
                    return; // Invalid overlapping edit.
                }
                start = start.saturating_add_signed(delta);
                end = end.saturating_add_signed(delta);
            }
            edit.range = lsp_types::Range::new(
                offset_to_lsp_position(&self.after, start),
                offset_to_lsp_position(&self.after, end),
            );
            shifts.push((start..end, edit.new_text.len()));
        }
        shifts.sort_by_key(|(range, _)| range.start);
        if shifts
            .windows(2)
            .any(|pair| pair[0].0.end > pair[1].0.start)
        {
            return;
        }
        // Applying an edit normally puts the caret at that edit. Keep the
        // user's current selection (including a selected snippet argument).
        let shift = |at: usize| {
            let mut result = at;
            for (range, len) in &shifts {
                if at < range.start || (at == range.start && !range.is_empty()) {
                    break;
                }
                result = result - (at.min(range.end) - range.start) + len;
            }
            result
        };
        let mut selections = state.selections();
        for (range, _) in &mut selections {
            *range = shift(range.start)..shift(range.end);
        }
        apply_text_edits(state, edits, window, cx);
        state.set_selections(selections, cx);
    }
}

/// Expand the numbered tab stops used by language servers, select the
/// first argument, and fall back to the final $0 insertion point.
fn expand_snippet(mut input: &str) -> (String, Option<Range<usize>>) {
    let mut output = String::new();
    let mut first: Option<(u32, Range<usize>)> = None;
    while let Some(ch) = input.chars().next() {
        input = &input[ch.len_utf8()..];
        if ch == '\\'
            && let Some(next @ ('\\' | '$' | '}')) = input.chars().next()
        {
            output.push(next);
            input = &input[1..];
            continue;
        }
        if ch != '$' {
            output.push(ch);
            continue;
        }
        let braced = input.starts_with('{');
        let rest = input.strip_prefix('{').unwrap_or(input);
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Ok(index) = rest[..digits].parse::<u32>() else {
            output.push('$');
            continue;
        };
        let start = output.len();
        let tail = &rest[digits..];
        if braced {
            let Some((placeholder, remaining)) = tail.split_once('}') else {
                output.push('$');
                continue;
            };
            if let Some(default) = placeholder.strip_prefix(':') {
                output.push_str(default);
            } else if let Some(choices) = placeholder
                .strip_prefix('|')
                .and_then(|s| s.strip_suffix('|'))
            {
                output.push_str(choices.split(',').next().unwrap_or_default());
            }
            input = remaining;
        } else {
            input = tail;
        }
        let priority = if index == 0 { u32::MAX } else { index };
        if first.as_ref().is_none_or(|(best, _)| priority < *best) {
            first = Some((priority, start..output.len()));
        }
    }
    (output, first.map(|(_, range)| range))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_placeholder_precedes_final_caret() {
        assert_eq!(
            expand_snippet(r"call(${1:name}, ${2|x,y|})$0"),
            ("call(name, x)".to_owned(), Some(5..9))
        );
        assert_eq!(
            expand_snippet(r"\$foo($0)"),
            ("$foo()".to_owned(), Some(5..5))
        );
    }
}
