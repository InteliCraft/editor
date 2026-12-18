//! The gutter: line breakpoints and the full-color icons drawn over the
//! engine's gutter.
//!
//! The engine paints gutter icons as one-color masks in a column of their
//! own. IntelliJ's New UI draws breakpoints over the line numbers and run
//! markers in their own colors, so the editor reserves the engine's icon
//! column ([`LineMarkerArea`]) and paints every icon itself
//! ([`gutter_overlay`]).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{
    EditorState, InputEdit, LineDecoration, LineDecorationProvider, Rope, RopeExt as _,
};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Hsla, IntoElement, Pixels, Styled as _,
    WeakEntity, canvas, point,
};
use ij_assets::{IconKey, IjIcon};

use crate::debug::DebugMarks;
use crate::style::LineNumberLane;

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

/// The rows with a breakpoint, shared between the view that owns the
/// breakpoints, the line number renderer (which hides their numbers) and the
/// gutter overlay (which draws the breakpoints).
#[derive(Clone, Default)]
pub(crate) struct BreakpointRows(Rc<RefCell<Vec<usize>>>);

impl BreakpointRows {
    pub(crate) fn set(&self, rows: Vec<usize>) {
        *self.0.borrow_mut() = rows;
    }

    pub(crate) fn contains(&self, row: usize) -> bool {
        self.0.borrow().binary_search(&row).is_ok()
    }

    fn rows(&self) -> Vec<usize> {
        self.0.borrow().clone()
    }
}

/// Keeps the engine's gutter icon column, IntelliJ's line marker area,
/// reserved. The engine would paint icons there as one-color masks, so it
/// gets none: the [`gutter_overlay`] draws every gutter icon in full color.
/// Its line backgrounds are the debugger's: the execution line and the
/// breakpoint lines.
pub(crate) struct LineMarkerArea(pub(crate) DebugMarks);

impl LineDecorationProvider for LineMarkerArea {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        self.0.line_decorations(rows, cx)
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

/// Where a gutter icon sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GutterLane {
    /// Over the line number, right-aligned in its lane: the New UI's
    /// breakpoints (`UISettingsState.showBreakpointsOverLineNumbers`,
    /// `GutterIconRenderer.Alignment.LINE_NUMBERS`).
    LineNumbers,
    /// The line marker area after the numbers: run markers and the like.
    Markers,
}

/// One full-color icon in the gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GutterMark {
    row: usize,
    icon: IconKey,
    lane: GutterLane,
}

#[cfg(test)]
impl GutterMark {
    pub(crate) fn icon(&self) -> IconKey {
        self.icon
    }

    pub(crate) fn lane(&self) -> GutterLane {
        self.lane
    }
}

/// The gutter icons of the breakpoints (by their debugger state), the
/// execution point and the line markers, in paint order.
pub(crate) fn gutter_marks(
    breakpoints: &BreakpointRows,
    line_markers: &[(usize, IconKey)],
    debug: &DebugMarks,
) -> Vec<GutterMark> {
    let mut marks: Vec<GutterMark> = breakpoints
        .rows()
        .into_iter()
        .map(|row| GutterMark {
            row,
            icon: debug.state(row).icon(),
            lane: GutterLane::LineNumbers,
        })
        .collect();
    // The execution arrow takes the line number's place on a row without
    // a breakpoint.
    if let (Some(row), Some(execution)) = (debug.execution_arrow_row(), debug.execution()) {
        marks.push(GutterMark {
            row,
            icon: execution.icon(),
            lane: GutterLane::LineNumbers,
        });
    }
    marks.extend(line_markers.iter().map(|&(row, icon)| GutterMark {
        row,
        icon,
        lane: GutterLane::Markers,
    }));
    marks
}

/// Paints the gutter icons over the engine's gutter, from the engine's
/// current-frame layout: [`EditorState::row_bounds`] for the row, the input
/// bounds' left edge and the line-number lane for the column. Place it after
/// the editor element.
/// What the gutter overlay paints under its icons: the gutter's own
/// background on the rows the debugger bands, as IntelliJ paints those
/// bands across the text only (`LINES_IN_RANGE` highlighters do not reach
/// the gutter), with the caret row's band on the caret's row.
#[derive(Clone)]
pub(crate) struct GutterBackground {
    pub(crate) debug: DebugMarks,
    pub(crate) background: Hsla,
    pub(crate) caret_row: Option<Hsla>,
    /// Between the line numbers and the line marker icons
    /// (`Editor.Gutter.gapAfterLineNumbersWidth`).
    pub(crate) icon_gap: Pixels,
    /// Where the gutter ends, back from the text: the whitespace
    /// separator's inset.
    pub(crate) end_inset: Pixels,
}

/// The overlay's prepaint: the input bounds, the gutter covers and the
/// laid-out icons.
type OverlayLayout = (Bounds<Pixels>, Vec<(Bounds<Pixels>, Hsla)>, Vec<AnyElement>);

pub(crate) fn gutter_overlay(
    state: WeakEntity<EditorState>,
    marks: Vec<GutterMark>,
    lane: LineNumberLane,
    under: GutterBackground,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let Some(state) = state.upgrade() else {
                return (Bounds::default(), Vec::new(), Vec::new());
            };
            let editor = state.read(cx);
            let input = editor.input_bounds();
            let caret_row = editor.cursor_position().line as usize;
            let gutter_end = editor
                .text_origin_offset()
                .map(|offset| input.origin.x + offset - under.end_inset);
            let mut covers = Vec::new();
            if let Some(gutter_end) = gutter_end {
                for decoration in under.debug.line_decorations(0..usize::MAX, cx) {
                    if decoration.background().is_none() {
                        continue;
                    }
                    let Some(row) = editor.row_bounds(decoration.row()) else {
                        continue;
                    };
                    // From the editor's own left edge: the band starts
                    // there, before the input's padding.
                    let bounds = Bounds::new(
                        point(bounds.left(), row.top()),
                        gpui_kit::size(gutter_end - bounds.left(), row.size.height),
                    );
                    covers.push((bounds, under.background));
                    if decoration.row() == caret_row
                        && let Some(color) = under.caret_row
                    {
                        covers.push((bounds, color));
                    }
                }
            }
            let rows: Vec<_> = marks
                .iter()
                .filter_map(|mark| Some((*mark, editor.row_bounds(mark.row)?)))
                .collect();
            let numbers_right = input.origin.x + lane.width();
            let mut icons = Vec::with_capacity(rows.len());
            for (mark, row) in rows {
                let mut icon = IjIcon::new(mark.icon).into_any_element();
                let icon_size = icon.layout_as_root(AvailableSpace::min_size(), window, cx);
                let x = match mark.lane {
                    // `iconX = lineNumberAreaOffset + lineNumberAreaWidth - iconWidth`.
                    GutterLane::LineNumbers => numbers_right - icon_size.width,
                    // The icons area follows the gap after the line numbers
                    // (`EditorGutterLayout.createNewUILayout`).
                    GutterLane::Markers => numbers_right + under.icon_gap,
                };
                let y = row.top() + (row.size.height - icon_size.height) / 2.;
                icon.prepaint_at(point(x, y), window, cx);
                icons.push(icon);
            }
            (input, covers, icons)
        },
        |bounds, (input, covers, mut icons): OverlayLayout, window, cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (cover, color) in covers {
                    window.paint_quad(gpui_kit::fill(cover, color));
                }
            });
            window.with_content_mask(Some(ContentMask { bounds: input }), |window| {
                for icon in &mut icons {
                    icon.paint(window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use ij_assets::icons;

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

    #[test]
    fn breakpoints_are_full_color_icons_over_the_line_numbers() {
        let rows = BreakpointRows::default();
        rows.set(vec![4]);
        let debug = DebugMarks::default();
        let marks = gutter_marks(&rows, &[(1, icons::gutter::RUN)], &debug);
        assert_eq!(marks.len(), 2);
        let breakpoint = marks[0];
        assert_eq!(breakpoint.lane(), GutterLane::LineNumbers);
        // The ij-assets SVG itself, drawn by `IjIcon` with its own fills, not
        // a mask tinted with a token color.
        assert_eq!(breakpoint.icon(), icons::breakpoints::BREAKPOINT);
        assert_eq!(
            breakpoint.icon().asset_path(
                ij_assets::IconSize::Small,
                gpui_kit::component::ThemeMode::Dark
            ),
            "ij/icons/breakpoints/breakpoint_dark.svg"
        );
        assert_eq!(marks[1].lane(), GutterLane::Markers);
        assert!(rows.contains(4) && !rows.contains(1));

        // A debugger's view of the breakpoint picks the icon, and the
        // execution arrow sits over the line number of its row.
        debug.set_breakpoint_rows(vec![4]);
        debug.set_states(
            [(4, crate::BreakpointState::Verified)]
                .into_iter()
                .collect(),
        );
        debug.set_execution(Some(crate::ExecutionPoint::new(2)));
        let marks = gutter_marks(&rows, &[], &debug);
        assert_eq!(marks[0].icon(), icons::breakpoints::BREAKPOINT_VALID);
        assert_eq!(marks[1].icon(), icons::debugger::NEXT_STATEMENT);
        assert_eq!(marks[1].lane(), GutterLane::LineNumbers);
    }
}
