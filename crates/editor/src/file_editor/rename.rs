//! Rename (`RenameElement`, Shift+F6), IntelliJ's way:
//!
//! - **In place** first (`VariableInplaceRenamer`): `prepareRename` gives the
//!   identifier, `documentHighlight` its other occurrences in the file. Like
//!   IntelliJ's template (`TemplateState`), the occurrence at the caret is
//!   the one segment that is edited: it alone has the caret and the
//!   selection, in `WRITE_SEARCH_RESULT_ATTRIBUTES` inside the
//!   `LIVE_TEMPLATE_ATTRIBUTES` box. The others, in
//!   `SEARCH_RESULT_ATTRIBUTES` (`InplaceRefactoring.variableHighlights`),
//!   are dependent segments that copy it after every change. Deleting, word
//!   moves, Home and End stay inside the segment
//!   (`TemplateLineStartEndHandler`), Select All selects it, and Undo steps
//!   back through the names typed. Enter, or moving the caret out of the
//!   name, renames through the server's `rename` as one "Rename" undo group
//!   in every file; Escape puts the old name back.
//! - **The Rename dialog**: Shift+F6 again while renaming in place
//!   (`RenameDialog`): "Rename x and its usages to:", the name, then
//!   Refactor, Preview (when a refactoring preview host is set) and Cancel.
//! - A symbol the server will not rename shows "Cannot perform
//!   refactoring." in an error hint.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{
    Backspace, CompletionProvider, Delete, DeleteToBeginningOfLine, DeleteToEndOfLine,
    DeleteToNextWordEnd, DeleteToPreviousWordStart, InputEditsEvent, MoveEnd, MoveHome,
    MoveToEndOfLine, MoveToNextWord, MoveToPreviousWord, MoveToStartOfLine, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Redo, SelectAll, SelectToEndOfLine,
    SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStartOfLine, TextDecoration,
    TextDecorationCollection, Undo,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable as _, HighlightStyle, SharedString, Stateful, Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::PushButton;
use lang_api::Capability;
use lang_lsp::bridge::{lsp_position_to_offset, offset_to_lsp_position};
use lsp_types::{DocumentHighlight, Position, PrepareRenameResponse};

use super::FileEditor;
use super::insight::{RefactoringPreviewHost, cannot_refactor, word_at};

/// Submits the Rename dialog: `true` for Preview.
type Submit = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The command name, the undo group's label (`RenameProcessor.getCommandName`).
pub(super) const RENAME: &str = "Rename";

/// How many engine undo steps restoring the old name may replay: every
/// change to the name is a step, and so is each copy of it.
const MAX_RESTORE_STEPS: usize = 4096;

/// An in-place rename in progress.
pub(super) struct InplaceRename {
    old_name: String,
    /// The text when the rename started: what Escape restores, and what the
    /// server renames in.
    original: String,
    /// The identifier's start in `original`, where `rename` is asked.
    position: Position,
    /// Every occurrence in the file, as they are now; the first is the one
    /// the caret is in, the segment that is edited.
    ranges: Vec<Range<usize>>,
    /// The text `ranges` are positions in: after the last change seen.
    seen: gpui_kit::base::input::Rope,
    /// The name in the edited segment after the last change seen.
    typed: String,
    /// The names before each change, for Undo within the rename, and the
    /// names Undo stepped back from, for Redo.
    undo: Vec<String>,
    redo: Vec<String>,
    /// The name Undo or Redo is putting in: its change is not a new step.
    replaying: Option<String>,
    highlights: TextDecorationCollection,
    frame: RangeDecorationCollection,
    /// The completion provider, put back when the rename ends: in-place
    /// typing must not open the completion list.
    completion: Option<Rc<dyn CompletionProvider>>,
}

impl InplaceRename {
    pub(super) fn clear_decorations(&self, cx: &mut App) {
        self.highlights.set(Vec::new(), cx);
        self.frame.set(Vec::new(), cx);
    }

    /// The name as typed so far.
    fn name(&self, text: &str) -> String {
        let range = &self.ranges[0];
        text.get(range.clone()).unwrap_or_default().to_owned()
    }
}

/// A move or deletion boundary inside the edited segment.
#[derive(Clone, Copy)]
pub(super) enum Boundary {
    /// The previous or next character (Backspace, Delete).
    Char,
    /// The previous word start or the next word end.
    Word,
    /// The segment's start or end (Home, End).
    Line,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The boundary of kind `boundary` from `offset`, backwards or `forward`,
/// inside `segment` of `text`.
fn boundary_in(
    text: &str,
    segment: &Range<usize>,
    offset: usize,
    boundary: Boundary,
    forward: bool,
) -> usize {
    let Some(before) = text.get(segment.start..offset) else {
        return offset;
    };
    let Some(after) = text.get(offset..segment.end) else {
        return offset;
    };
    match (boundary, forward) {
        (Boundary::Line, false) => segment.start,
        (Boundary::Line, true) => segment.end,
        (Boundary::Char, false) => before
            .char_indices()
            .next_back()
            .map_or(offset, |(ix, _)| segment.start + ix),
        (Boundary::Char, true) => after
            .chars()
            .next()
            .map_or(offset, |ch| offset + ch.len_utf8()),
        (Boundary::Word, false) => {
            let trimmed = before.trim_end_matches(|ch| !is_word_char(ch));
            segment.start + trimmed.trim_end_matches(is_word_char).len()
        }
        (Boundary::Word, true) => {
            let rest = after.trim_start_matches(|ch| !is_word_char(ch));
            let rest = rest.trim_start_matches(is_word_char);
            segment.end - rest.len()
        }
    }
}

/// Moves `range` across an edit of `edited` (byte range before the edit)
/// that inserted `inserted` bytes. Like a template segment, the range grows
/// to take text typed at either end. Returns whether the edit touched it.
fn adjust(range: &mut Range<usize>, edited: &Range<usize>, inserted: usize) -> bool {
    let delta = inserted as isize - edited.len() as isize;
    let shift = |offset: usize| (offset as isize + delta).max(0) as usize;
    if edited.end < range.start {
        *range = shift(range.start)..shift(range.end);
        return false;
    }
    if edited.start > range.end {
        return false;
    }
    let start = range.start.min(edited.start);
    let end = if edited.end > range.end {
        edited.start + inserted
    } else {
        shift(range.end)
    };
    *range = start..end.max(start);
    true
}

/// The occurrences to edit together: the highlights that spell the same
/// name, the one at `primary` first.
fn occurrences(
    text: &str,
    primary: Range<usize>,
    highlights: &[DocumentHighlight],
) -> Vec<Range<usize>> {
    let rope = gpui_kit::base::input::Rope::from(text);
    let name = &text[primary.clone()];
    let mut others: Vec<Range<usize>> = highlights
        .iter()
        .map(|highlight| {
            let start = lsp_position_to_offset(&rope, highlight.range.start);
            start..lsp_position_to_offset(&rope, highlight.range.end).max(start)
        })
        .filter(|range| *range != primary && text.get(range.clone()) == Some(name))
        .collect();
    others.sort_by_key(|range| range.start);
    others.dedup();
    let mut ranges = vec![primary];
    ranges.extend(others);
    ranges
}

impl FileEditor {
    /// Whether an in-place rename is in progress.
    pub fn is_renaming_in_place(&self) -> bool {
        self.insight.rename.is_some()
    }

    /// The byte ranges the in-place rename edits, the caret's first.
    pub fn inplace_rename_ranges(&self) -> Vec<Range<usize>> {
        self.insight
            .rename
            .as_ref()
            .map(|rename| rename.ranges.clone())
            .unwrap_or_default()
    }

    /// Shift+F6: in place, or the dialog when already renaming in place.
    pub(super) fn rename_element(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.insight.rename {
            let text = self.state.read(cx).text().to_string();
            let name = rename.name(&text);
            let old_name = rename.old_name.clone();
            let position = rename.position;
            self.end_rename(window, cx);
            self.defer_in_window(cx, move |this, window, cx| {
                this.open_rename_dialog(old_name, name, position, window, cx);
            });
            return;
        }
        let Some(request) = self.request(cx) else {
            self.show_error_hint(cannot_refactor("Operation is not supported"), cx);
            return;
        };
        let service = request.service.clone();
        if !service.supports(Capability::Rename) {
            self.show_error_hint(cannot_refactor("Operation is not supported"), cx);
            return;
        }
        let prepare = service
            .supports(Capability::PrepareRename)
            .then(|| service.prepare_rename(&request.document, request.position));
        let highlights = service
            .supports(Capability::DocumentHighlight)
            .then(|| service.document_highlight(&request.document, request.position));
        let text = request.text.to_string();
        let offset = request.offset;
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            // `None`: the server refused; `Some(None)`: the word at the caret.
            let prepared = match prepare {
                Some(request) => match request.await {
                    Ok(Some(PrepareRenameResponse::DefaultBehavior { .. })) => Some(None),
                    Ok(Some(response)) => Some(Some(response)),
                    Ok(None) | Err(_) => None,
                },
                None => Some(None),
            };
            let highlights = match highlights {
                Some(request) => request.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.start_rename(text, offset, prepared, highlights, window, cx);
            });
        }));
    }

    fn start_rename(
        &mut self,
        text: String,
        offset: usize,
        prepared: Option<Option<PrepareRenameResponse>>,
        highlights: Vec<DocumentHighlight>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *self.state.read(cx).text() != *text.as_str() || self.insight.rename.is_some() {
            return; // edited meanwhile
        }
        let rope = gpui_kit::base::input::Rope::from(text.as_str());
        let primary = match prepared {
            None => None,
            Some(Some(
                PrepareRenameResponse::Range(range)
                | PrepareRenameResponse::RangeWithPlaceholder { range, .. },
            )) => {
                let start = lsp_position_to_offset(&rope, range.start);
                let end = lsp_position_to_offset(&rope, range.end);
                (start < end).then_some(start..end)
            }
            Some(_) => word_at(&rope, offset),
        };
        let Some(primary) = primary else {
            self.show_error_hint(
                cannot_refactor("Caret should be positioned at symbol to be renamed"),
                cx,
            );
            return;
        };
        let ranges = occurrences(&text, primary.clone(), &highlights);
        let completion = self
            .state
            .update(cx, |state, _| state.lsp_mut().completion_provider.take());
        let (highlights, frame) = self.state.update(cx, |state, cx| {
            (
                state.create_decorations_collection(Vec::new(), cx),
                state.create_range_decorations_collection(Vec::new(), cx),
            )
        });
        let old_name = text[primary.clone()].to_owned();
        self.insight.rename = Some(InplaceRename {
            seen: rope.clone(),
            typed: old_name.clone(),
            old_name,
            position: offset_to_lsp_position(&rope, primary.start),
            original: text,
            ranges,
            undo: Vec::new(),
            redo: Vec::new(),
            replaying: None,
            highlights,
            frame,
            completion,
        });
        // The name selected in the caret's occurrence only; the others
        // follow it.
        self.state.update(cx, |state, cx| {
            state.set_selections(vec![(primary, false)], cx)
        });
        self.sync_rename_decorations(cx);
        cx.notify();
    }

    /// Repaints the occurrences after their ranges moved.
    fn sync_rename_decorations(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = &self.insight.rename else {
            return;
        };
        let scheme = cx.ij_theme().scheme();
        let background = |key: &str| {
            scheme
                .attributes(key)
                .and_then(|attributes| attributes.background())
        };
        let style = |key: &str| HighlightStyle {
            background_color: background(key).map(Into::into),
            ..HighlightStyle::default()
        };
        let primary = style("WRITE_SEARCH_RESULT_ATTRIBUTES");
        let other = style("SEARCH_RESULT_ATTRIBUTES");
        let decorations = rename
            .ranges
            .iter()
            .enumerate()
            .filter(|(_, range)| !range.is_empty())
            .map(|(ix, range)| {
                TextDecoration::new(range.clone(), if ix == 0 { primary } else { other })
            })
            .collect();
        let frame_color = scheme
            .attributes("LIVE_TEMPLATE_ATTRIBUTES")
            .and_then(|attributes| attributes.effect_color());
        let frames = frame_color
            .map(|color| {
                vec![
                    RangeDecoration::new(rename.ranges[0].clone())
                        .with_style(RangeDecorationStyle::Frame)
                        .with_color(color.into()),
                ]
            })
            .unwrap_or_default();
        let (highlights, frame) = (rename.highlights.clone(), rename.frame.clone());
        highlights.set(decorations, cx);
        frame.set(frames, cx);
    }

    /// A change to the edited segment is copied to the other occurrences
    /// once the engine has delivered it; an edit elsewhere finishes the
    /// rename.
    pub(super) fn rename_on_edits(&mut self, event: &InputEditsEvent, cx: &mut Context<Self>) {
        let Some(rename) = self.insight.rename.as_mut() else {
            return;
        };
        let Some((_, after)) = event.edits().last() else {
            return;
        };
        let mut outside = false;
        for (edit, _) in event.edits() {
            let edited = edit.start_byte..edit.old_end_byte;
            let inserted = edit.new_end_byte - edit.start_byte;
            let mut touched = false;
            for range in &mut rename.ranges {
                touched |= adjust(range, &edited, inserted);
            }
            outside |= !touched;
        }
        rename.seen = after.clone();
        let after = after.to_string();
        let name = after
            .get(rename.ranges[0].clone())
            .unwrap_or_default()
            .to_owned();
        if name != rename.typed {
            if rename.replaying.as_ref() == Some(&name) {
                rename.replaying = None;
            } else {
                rename.undo.push(rename.typed.clone());
                rename.redo.clear();
            }
            rename.typed = name;
        }
        self.sync_rename_decorations(cx);
        if outside {
            self.defer_in_window(cx, |this, window, cx| this.finish_rename(true, window, cx));
        } else {
            self.defer_in_window(cx, |this, window, cx| this.copy_rename_segment(window, cx));
        }
    }

    /// Copies the edited segment's name into the occurrences that differ
    /// (`TemplateState`'s dependent segments), keeping the caret and the
    /// selection where they are in the edited one.
    fn copy_rename_segment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = &self.insight.rename else {
            return;
        };
        let state = self.state.read(cx);
        if *state.text() != rename.seen {
            return; // changes are still on their way; the last one copies
        }
        let text = state.text().to_string();
        let Some(name) = text.get(rename.ranges[0].clone()) else {
            return;
        };
        let copies: Vec<Range<usize>> = rename.ranges[1..]
            .iter()
            .filter(|range| text.get((*range).clone()).is_some_and(|it| it != name))
            .cloned()
            .collect();
        if copies.is_empty() {
            return;
        }
        // Where an offset of the edited segment ends up once the copies
        // before it changed length.
        let moved = |offset: usize| {
            copies
                .iter()
                .filter(|range| range.end <= offset)
                .fold(offset as isize, |offset, range| {
                    offset + name.len() as isize - range.len() as isize
                })
                .max(0) as usize
        };
        let selections: Vec<(Range<usize>, bool)> = state
            .selections()
            .into_iter()
            .map(|(range, reversed)| (moved(range.start)..moved(range.end), reversed))
            .collect();
        let rope = state.text().clone();
        let edits = copies
            .iter()
            .map(|range| {
                lsp_types::TextEdit::new(
                    lsp_types::Range::new(
                        offset_to_lsp_position(&rope, range.start),
                        offset_to_lsp_position(&rope, range.end),
                    ),
                    name.to_owned(),
                )
            })
            .collect();
        self.state.update(cx, |state, cx| {
            lang_lsp::bridge::apply_text_edits(state, edits, window, cx);
            state.set_selections(selections, cx);
        });
    }

    /// The edited segment and the single selection in it, as (anchor,
    /// head), when renaming in place.
    fn rename_selection(&self, cx: &App) -> Option<(Range<usize>, usize, usize)> {
        let segment = self.insight.rename.as_ref()?.ranges[0].clone();
        let selections = self.state.read(cx).selections();
        let [(range, reversed)] = selections.as_slice() else {
            return None;
        };
        let (anchor, head) = if *reversed {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        let inside = |offset: usize| segment.start <= offset && offset <= segment.end;
        (inside(anchor) && inside(head)).then_some((segment, anchor, head))
    }

    /// Home, End and the word moves inside the edited segment
    /// (`TemplateLineStartEndHandler`): to its boundary, unless the caret
    /// is there already, when the engine moves it out and the rename
    /// finishes. Returns whether the move was made here.
    pub(super) fn rename_move(
        &mut self,
        boundary: Boundary,
        forward: bool,
        select: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((segment, anchor, head)) = self.rename_selection(cx) else {
            return false;
        };
        let text = self.state.read(cx).text().to_string();
        let target = boundary_in(&text, &segment, head, boundary, forward);
        if target == head {
            return false;
        }
        let selection = if select {
            (anchor.min(target)..anchor.max(target), target < anchor)
        } else {
            (target..target, false)
        };
        self.state
            .update(cx, |state, cx| state.set_selections(vec![selection], cx));
        true
    }

    /// Backspace, Delete and the word and line deletions inside the edited
    /// segment: at its boundary they do nothing, and they never delete past
    /// it. Returns whether the deletion was handled here.
    pub(super) fn rename_delete(
        &mut self,
        boundary: Boundary,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((segment, anchor, head)) = self.rename_selection(cx) else {
            return false;
        };
        if anchor != head {
            return false; // the engine deletes the selection, inside the segment
        }
        let text = self.state.read(cx).text().to_string();
        let target = boundary_in(&text, &segment, head, boundary, forward);
        if target == head {
            return true;
        }
        if matches!(boundary, Boundary::Char) {
            return false; // the engine's own deletion stays inside
        }
        let range = head.min(target)..head.max(target);
        self.state.update(cx, |state, cx| {
            state.set_selections(vec![(range, false)], cx);
            state.replace("", window, cx);
        });
        true
    }

    /// Select All selects the edited segment (`SelectAllHandler`).
    pub(super) fn rename_select_all(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((segment, _, _)) = self.rename_selection(cx) else {
            return false;
        };
        self.state.update(cx, |state, cx| {
            state.set_selections(vec![(segment, false)], cx)
        });
        true
    }

    /// Undo (or Redo) while renaming in place steps through the names typed,
    /// in every occurrence at once. Returns whether there was a step.
    pub(super) fn rename_undo(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(rename) = self.insight.rename.as_mut() else {
            return false;
        };
        let (from, to) = if redo {
            (&mut rename.redo, &mut rename.undo)
        } else {
            (&mut rename.undo, &mut rename.redo)
        };
        let Some(name) = from.pop() else {
            return true; // nothing typed yet: the text before stays
        };
        to.push(rename.typed.clone());
        rename.replaying = Some(name.clone());
        let segment = rename.ranges[0].clone();
        self.state.update(cx, |state, cx| {
            state.set_selections(vec![(segment, false)], cx);
            state.replace(name, window, cx);
        });
        true
    }

    /// Moving the caret out of the name finishes the rename
    /// (`TemplateState` ends when the caret leaves the segment).
    pub(super) fn rename_on_caret(&mut self, cursor: usize, cx: &mut Context<Self>) {
        let Some(rename) = &self.insight.rename else {
            return;
        };
        let range = &rename.ranges[0];
        if cursor < range.start || cursor > range.end {
            // The ranges may not have followed this change's edits yet:
            // decide once they have.
            self.defer_in_window(cx, |this, window, cx| {
                let cursor = this.state.read(cx).cursor();
                let outside = this.insight.rename.as_ref().is_some_and(|rename| {
                    let range = &rename.ranges[0];
                    cursor < range.start || cursor > range.end
                });
                if outside {
                    this.finish_rename(true, window, cx);
                }
            });
        }
    }

    /// Ends the in-place rename: with `commit`, renames to the typed name
    /// everywhere; otherwise only puts the old name back.
    pub(super) fn finish_rename(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = &self.insight.rename else {
            return;
        };
        let text = self.state.read(cx).text().to_string();
        let name = rename.name(&text);
        let old_name = rename.old_name.clone();
        let position = rename.position;
        let caret = self
            .state
            .read(cx)
            .cursor()
            .saturating_sub(rename.ranges[0].start);
        let start = rename.ranges[0].start;
        self.end_rename(window, cx);
        let rename = commit && name != old_name && !name.is_empty();
        self.defer_in_window(cx, move |this, window, cx| {
            if rename {
                this.perform_rename(position, name, caret, window, cx);
            } else {
                let offset =
                    (start + caret.min(old_name.len())).min(this.state.read(cx).text().len());
                this.select(offset..offset, cx);
            }
        });
    }

    /// Stops renaming in place and puts the old text back, undoing the
    /// typing so that the engine's history is as before the rename.
    fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.insight.rename.take() else {
            return;
        };
        rename.clear_decorations(cx);
        let completion = rename.completion;
        self.state.update(cx, |state, _| {
            if state.lsp().completion_provider.is_none() {
                state.lsp_mut().completion_provider = completion;
            }
        });
        let original = rename.original;
        let editor = cx.entity();
        let start = rename.ranges[0].start;
        // The editor is being updated; Undo is dispatched once it is not.
        window.defer(cx, move |window, cx| {
            restore_text(&editor, &original, window, cx);
            editor.update(cx, |editor, cx| {
                let offset = start.min(editor.state.read(cx).text().len());
                editor.select(offset..offset, cx);
            });
        });
        cx.notify();
    }

    /// Asks the server to rename the symbol at `position` (in the current
    /// text) to `name` and applies the edit as one undo group. The caret
    /// goes `caret` bytes into the new name.
    fn perform_rename(
        &mut self,
        position: Position,
        name: String,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.request(cx) else {
            return;
        };
        let rename = request
            .service
            .rename(&request.document, position, name.clone());
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let edit = match rename.await {
                Ok(Some(edit)) => edit,
                Ok(None) => {
                    let _ = this.update(cx, |this, cx| {
                        this.show_error_hint(cannot_refactor("Operation is not supported"), cx)
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.show_error_hint(cannot_refactor(&format!("{error:#}")), cx)
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| this.ensure_tracked(cx));
            let Ok(apply) =
                cx.update(|window, cx| crate::apply_workspace_edit(edit, RENAME, window, cx))
            else {
                return;
            };
            let applied = apply.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = applied {
                    this.show_error_hint(cannot_refactor(&format!("{error:#}")), cx);
                    return;
                }
                let text = this.state.read(cx).text().clone();
                let start = lsp_position_to_offset(&text, position);
                let offset = (start + caret.min(name.len())).min(text.len());
                this.select(offset..offset, cx);
            });
        }));
    }

    /// Registers this editor as the one its file is open in, so that a
    /// workspace edit changes its text rather than the file on disk.
    pub(super) fn ensure_tracked(&self, cx: &mut Context<Self>) {
        if self.path.is_some() && !crate::workspace_edit::is_tracked(cx.entity_id(), cx) {
            crate::track_open_editor(&cx.entity(), cx);
        }
    }

    /// The Rename dialog (`RenameDialog`).
    fn open_rename_dialog(
        &mut self,
        old_name: String,
        name: String,
        position: Position,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name.clone(), window, cx);
            state.set_selections(vec![(0..name.len(), false)], cx);
            state
        });
        let editor = cx.entity().downgrade();
        let submitted = Rc::new(Cell::new(false));
        let submit: Submit = {
            let input = input.clone();
            let editor = editor.clone();
            Rc::new(move |preview, window, cx| {
                let name = input.read(cx).value().trim().to_owned();
                if name.is_empty() || submitted.replace(true) {
                    return;
                }
                window.close_dialog(cx);
                let _ = editor.update(cx, |editor, cx| {
                    let focus = editor.focus_handle(cx);
                    window.focus(&focus, cx);
                    if preview {
                        editor.preview_rename(position, name, window, cx);
                    } else {
                        editor.perform_rename(position, name, 0, window, cx);
                    }
                });
            })
        };
        let preview = cx.has_global::<RefactoringPreviewHost>();
        let label: SharedString = format!("Rename {old_name} and its usages to:").into();
        let focus_input = Cell::new(true);
        let popup = *cx.ij_tokens().popup();
        let gap = ij_px(cx.ij_tokens().vcs().dialog_gap(), cx);
        let button_gap = ij_px(cx.ij_tokens().vcs().commit_button_gap(), cx);
        let field_width = ij_px(cx.ij_tokens().vcs().new_branch_field_width(), cx);
        let foreground = cx.ij_tokens().text().foreground();
        window.open_dialog(cx, move |dialog, window, cx| {
            if focus_input.replace(false) {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            let ok = submit.clone();
            let refactor = submit.clone();
            let preview_submit = submit.clone();
            dialog
                .title(RENAME)
                // Enter is the default button, Refactor.
                .on_ok(move |_, window, cx| {
                    ok(false, window, cx);
                    false
                })
                .centered()
                .entrance(DialogEntrance::None)
                .bg(popup.background())
                .border(ij_px_f(popup.border_width(), cx))
                .border_color(popup.border_color())
                .rounded(ij_px(popup.corner_radius(), cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .text_color(foreground)
                        .child(div().child(label.clone()))
                        .child(div().w(field_width).child(Input::new(&input)))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_end()
                                .gap(button_gap)
                                .pt(gap)
                                .child(
                                    PushButton::new("rename-dialog-refactor", "Refactor")
                                        .default_button(true)
                                        .on_click(move |_, window, cx| refactor(false, window, cx)),
                                )
                                .when(preview, |this| {
                                    this.child(
                                        PushButton::new("rename-dialog-preview", "Preview")
                                            .on_click(move |_, window, cx| {
                                                preview_submit(true, window, cx)
                                            }),
                                    )
                                })
                                .child(
                                    PushButton::new("rename-dialog-cancel", "Cancel")
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                ),
                        ),
                )
        });
    }

    /// The dialog's Preview: the edit goes to the refactoring preview host.
    fn preview_rename(
        &mut self,
        position: Position,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.request(cx) else {
            return;
        };
        let rename = request.service.rename(&request.document, position, name);
        self.insight.task = Some(
            cx.spawn_in(window, async move |this, cx| match rename.await {
                Ok(Some(edit)) => {
                    let _ = cx.update(|window, cx| {
                        if let Some(host) = cx.try_global::<RefactoringPreviewHost>().cloned() {
                            (host.0)(edit, RENAME.into(), window, cx);
                        }
                    });
                }
                Ok(None) | Err(_) => {
                    let _ = this.update(cx, |this, cx| {
                        this.show_error_hint(cannot_refactor("Operation is not supported"), cx)
                    });
                }
            }),
        );
    }
}

/// The in-place rename's keys: moves and deletions stay inside the edited
/// segment, Select All selects it, Redo steps through the names typed
/// (Undo is `FileEditor::on_undo`'s).
pub(super) fn rename_key_handlers(
    this: Stateful<gpui_kit::Div>,
    cx: &mut Context<FileEditor>,
) -> Stateful<gpui_kit::Div> {
    use Boundary::{Char, Line, Word};
    macro_rules! moves {
        ($this:expr, $($action:ty => ($boundary:expr, $forward:expr, $select:expr)),* $(,)?) => {
            $this$(.capture_action(cx.listener(|this, _: &$action, _, cx| {
                if this.rename_move($boundary, $forward, $select, cx) {
                    cx.stop_propagation();
                }
            })))*
        };
    }
    macro_rules! deletions {
        ($this:expr, $($action:ty => ($boundary:expr, $forward:expr)),* $(,)?) => {
            $this$(.capture_action(cx.listener(|this, _: &$action, window, cx| {
                if this.rename_delete($boundary, $forward, window, cx) {
                    cx.stop_propagation();
                }
            })))*
        };
    }
    let this = moves!(this,
        MoveHome => (Line, false, false),
        MoveToStartOfLine => (Line, false, false),
        MoveEnd => (Line, true, false),
        MoveToEndOfLine => (Line, true, false),
        SelectToStartOfLine => (Line, false, true),
        SelectToEndOfLine => (Line, true, true),
        MoveToPreviousWord => (Word, false, false),
        MoveToNextWord => (Word, true, false),
        SelectToPreviousWordStart => (Word, false, true),
        SelectToNextWordEnd => (Word, true, true),
    );
    let this = deletions!(this,
        Backspace => (Char, false),
        Delete => (Char, true),
        DeleteToPreviousWordStart => (Word, false),
        DeleteToNextWordEnd => (Word, true),
        DeleteToBeginningOfLine => (Line, false),
        DeleteToEndOfLine => (Line, true),
    );
    this.capture_action(cx.listener(|this, _: &SelectAll, _, cx| {
        if this.rename_select_all(cx) {
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(|this, _: &Redo, window, cx| {
        if this.rename_undo(true, window, cx) {
            cx.stop_propagation();
        }
    }))
}

/// Puts `original` back in `editor` by undoing the engine steps since
/// (the typed name), falling back to an edit when the history does not
/// reach it.
fn restore_text(editor: &Entity<FileEditor>, original: &str, window: &mut Window, cx: &mut App) {
    let state = editor.read(cx).state.clone();
    let focus = state.focus_handle(cx);
    let text = |cx: &App| state.read(cx).text().to_string();
    let mut current = text(cx);
    for _ in 0..MAX_RESTORE_STEPS {
        if current == original {
            break;
        }
        editor.update(cx, |editor, _| editor.replaying_undos += 1);
        focus.dispatch_action(&Undo, window, cx);
        let next = text(cx);
        if next == current {
            break; // nothing left to undo
        }
        current = next;
    }
    editor.update(cx, |editor, _| editor.replaying_undos = 0);
    if current != original {
        // Undo went past or not far enough: one replacement of what
        // differs.
        let prefix = current
            .bytes()
            .zip(original.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let prefix = (0..=prefix)
            .rev()
            .find(|ix| current.is_char_boundary(*ix) && original.is_char_boundary(*ix))
            .unwrap_or(0);
        let suffix = current[prefix..]
            .bytes()
            .rev()
            .zip(original[prefix..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = (0..=suffix)
            .rev()
            .find(|len| {
                current.is_char_boundary(current.len() - len)
                    && original.is_char_boundary(original.len() - len)
            })
            .unwrap_or(0);
        let rope = gpui_kit::base::input::Rope::from(current.as_str());
        let edit = lsp_types::TextEdit::new(
            lsp_types::Range::new(
                offset_to_lsp_position(&rope, prefix),
                offset_to_lsp_position(&rope, current.len() - suffix),
            ),
            original[prefix..original.len() - suffix].to_owned(),
        );
        state.update(cx, |state, cx| {
            lang_lsp::bridge::apply_text_edits(state, vec![edit], window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_grow_with_typing_at_either_end() {
        let mut range = 4..7;
        // Replace the whole name.
        assert!(adjust(&mut range, &(4..7), 1));
        assert_eq!(range, 4..5);
        // Type after it, then before it.
        assert!(adjust(&mut range, &(5..5), 2));
        assert_eq!(range, 4..7);
        assert!(adjust(&mut range, &(4..4), 1));
        assert_eq!(range, 4..8);
        // An edit before shifts; one after leaves it.
        assert!(!adjust(&mut range, &(0..1), 3));
        assert_eq!(range, 6..10);
        assert!(!adjust(&mut range, &(12..13), 0));
        assert_eq!(range, 6..10);
        // Deleting it all leaves an empty range that still grows.
        assert!(adjust(&mut range, &(6..10), 0));
        assert_eq!(range, 6..6);
        assert!(adjust(&mut range, &(6..6), 2));
        assert_eq!(range, 6..8);
    }

    #[test]
    fn boundaries_stay_in_the_segment() {
        let text = "x foo_bar y";
        let segment = 2..9;
        let at = |offset, boundary, forward| boundary_in(text, &segment, offset, boundary, forward);
        assert_eq!(at(2, Boundary::Char, false), 2);
        assert_eq!(at(9, Boundary::Char, true), 9);
        assert_eq!(at(5, Boundary::Char, false), 4);
        assert_eq!(at(5, Boundary::Word, false), 2);
        assert_eq!(at(5, Boundary::Word, true), 9);
        assert_eq!(at(5, Boundary::Line, false), 2);
        assert_eq!(at(5, Boundary::Line, true), 9);
        let text = "x ab cd y";
        let segment = 2..7;
        assert_eq!(boundary_in(text, &segment, 7, Boundary::Word, false), 5);
        assert_eq!(boundary_in(text, &segment, 4, Boundary::Word, true), 7);
    }

    #[test]
    fn occurrences_keep_the_same_name_and_put_the_caret_first() {
        use lsp_types::Range as LspRange;
        let text = "fn old() {}\nold(); older();\n";
        let highlight = |line, character, end| DocumentHighlight {
            range: LspRange::new(Position::new(line, character), Position::new(line, end)),
            kind: None,
        };
        let ranges = occurrences(
            text,
            12..15,
            &[highlight(0, 3, 6), highlight(1, 0, 3), highlight(1, 7, 12)],
        );
        assert_eq!(ranges, [12..15, 3..6]);
    }
}
