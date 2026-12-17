//! Gutter state: line breakpoints and their icons.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{
    InputEdit, LineDecoration, LineDecorationProvider, Rope, RopeExt as _,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{App, Hsla, SharedString};
use ij_assets::{IconSize, icons};
use ij_theme::ActiveIjTheme as _;

/// Line breakpoints, anchored to line-start byte offsets so they follow
/// edits as IntelliJ's range markers do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breakpoints {
    offsets: Vec<usize>,
}

impl Breakpoints {
    /// The zero-based rows with a breakpoint, in order.
    pub fn rows(&self, text: &Rope) -> Vec<usize> {
        let mut rows: Vec<usize> = self
            .offsets
            .iter()
            .map(|&offset| text.offset_to_point(offset.min(text.len())).row)
            .collect();
        rows.dedup();
        rows
    }

    /// Whether `row` has a breakpoint.
    pub fn contains(&self, row: usize, text: &Rope) -> bool {
        self.rows(text).contains(&row)
    }

    /// Adds or removes the breakpoint on `row`. Returns whether the row now
    /// has one.
    pub fn toggle(&mut self, row: usize, text: &Rope) -> bool {
        let row = row.min(text.lines_len().saturating_sub(1));
        let before = self.offsets.len();
        self.offsets
            .retain(|&offset| text.offset_to_point(offset.min(text.len())).row != row);
        if self.offsets.len() != before {
            return false;
        }
        let offset = text.line_start_offset(row);
        let ix = self.offsets.partition_point(|&other| other < offset);
        self.offsets.insert(ix, offset);
        true
    }

    /// Moves the anchors through one edit, then drops duplicates (a deleted
    /// line's breakpoint merges into the line that took its place).
    pub fn apply_edit(&mut self, edit: &InputEdit, text: &Rope) {
        let deleted = edit.start_byte..edit.old_end_byte;
        let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
        for offset in &mut self.offsets {
            if *offset >= deleted.end && *offset > deleted.start {
                *offset = offset.saturating_add_signed(delta);
            } else if deleted.contains(offset) && *offset > deleted.start {
                *offset = edit.start_byte;
            }
        }
        // Re-anchor at line starts: an edit that joined lines leaves an
        // anchor mid-line.
        for offset in &mut self.offsets {
            let row = text.offset_to_point((*offset).min(text.len())).row;
            *offset = text.line_start_offset(row);
        }
        self.offsets.sort_unstable();
        self.offsets.dedup();
    }

    /// Whether there are no breakpoints.
    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }
}

/// The rows the breakpoint provider paints, shared with the view that owns
/// the breakpoints.
#[derive(Clone, Default)]
pub(crate) struct BreakpointRows(Rc<RefCell<Vec<usize>>>);

impl BreakpointRows {
    pub(crate) fn set(&self, rows: Vec<usize>) {
        *self.0.borrow_mut() = rows;
    }
}

/// Paints the breakpoint icon in the gutter's icon column.
pub(crate) struct BreakpointProvider {
    rows: BreakpointRows,
}

impl BreakpointProvider {
    pub(crate) fn new(rows: BreakpointRows) -> Self {
        Self { rows }
    }
}

fn breakpoint_icon(cx: &App) -> (SharedString, Hsla) {
    let mode = if cx.ij_theme().is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let path = icons::breakpoints::BREAKPOINT.asset_path(IconSize::Small, mode);
    let color = Hsla::from(cx.ij_tokens().code_editor().breakpoint_color());
    (path.into(), color)
}

impl LineDecorationProvider for BreakpointProvider {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let (icon, color) = breakpoint_icon(cx);
        self.rows
            .0
            .borrow()
            .iter()
            .filter(|row| rows.contains(row))
            .map(|&row| LineDecoration::new(row).with_gutter_icon(icon.clone(), color))
            .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        // The icon column stays reserved, as IntelliJ's line marker area.
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text_before: &Rope, range: Range<usize>, new: &str) -> (InputEdit, Rope) {
        let mut after = text_before.clone();
        after.remove(range.clone());
        after.insert(range.start, new);
        let edit = InputEdit {
            start_byte: range.start,
            old_end_byte: range.end,
            new_end_byte: range.start + new.len(),
            start_position: text_before.offset_to_point(range.start),
            old_end_position: text_before.offset_to_point(range.end),
            new_end_position: after.offset_to_point(range.start + new.len()),
        };
        (edit, after)
    }

    #[test]
    fn breakpoints_toggle_and_follow_edits() {
        let text = Rope::from("a\nb\nc\nd\n");
        let mut breakpoints = Breakpoints::default();
        assert!(breakpoints.toggle(2, &text));
        assert_eq!(breakpoints.rows(&text), vec![2]);

        // A line inserted above moves the breakpoint down.
        let (insert, text) = edit(&text, 0..0, "new\n");
        breakpoints.apply_edit(&insert, &text);
        assert_eq!(breakpoints.rows(&text), vec![3]);

        // Deleting the line above moves it back up.
        let (delete, text) = edit(&text, 0..4, "");
        breakpoints.apply_edit(&delete, &text);
        assert_eq!(breakpoints.rows(&text), vec![2]);

        assert!(!breakpoints.toggle(2, &text));
        assert!(breakpoints.is_empty());
    }
}
