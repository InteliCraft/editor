//! Indent guides, painted as IntelliJ paints them.
//!
//! The engine's own guides start at column 0 and sit on the column boundary.
//! IntelliJ (`IndentsPass`, `EditorPainter.paintIndentGuides`) draws a guide
//! only for an indent deeper than column 0, half a tab gap before the column
//! (`EditorPainter.getIndentGuideShift`), and highlights the one guide the
//! caret stands on (`IndentsModelImpl.getCaretIndentGuide`). The editor turns
//! the engine's guides off and paints these over the text area.

use gpui_kit::base::input::{EditorState, Rope, RopeExt as _};
use gpui_kit::{
    App, Bounds, ContentMask, Hsla, IntoElement, Pixels, Styled as _, WeakEntity, canvas, fill,
    point, size,
};

use crate::style::EditorMetrics;

/// How far around the viewport a blank line looks for the lines that give
/// it its guides.
const CONTEXT_SCAN_LINES: usize = 200;

/// What the guides are drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct IndentGuideLook {
    /// The scheme's `INDENT_GUIDE`.
    pub(crate) color: Hsla,
    /// The scheme's `SELECTED_INDENT_GUIDE`.
    pub(crate) selected_color: Hsla,
    /// Columns per indent level.
    pub(crate) tab_size: usize,
    /// How far before its column a guide is drawn.
    pub(crate) shift: Pixels,
    /// The guide's width.
    pub(crate) width: Pixels,
}

/// The indent of `line` in columns, `None` for a blank line.
fn indent_columns(line: &str, tab_size: usize) -> Option<usize> {
    let mut columns = 0;
    for ch in line.chars() {
        match ch {
            ' ' => columns += 1,
            '\t' => columns = (columns / tab_size + 1) * tab_size,
            '\r' | '\n' => {}
            _ => return Some(columns),
        }
    }
    None
}

/// The column of the byte offset `byte_column` in `line`, with tabs
/// expanded.
fn visual_column(line: &str, byte_column: usize, tab_size: usize) -> usize {
    line.char_indices()
        .take_while(|(ix, _)| *ix < byte_column)
        .fold(0, |column, (_, ch)| match ch {
            '\t' => (column / tab_size + 1) * tab_size,
            _ => column + 1,
        })
}

/// The indent that decides a row's guides: its own, or for a blank row the
/// deeper of the nearest lines with text above and below, so a guide runs
/// unbroken from the line after its block's opening line to the line before
/// the closing one, as an `IndentGuideDescriptor` spans them.
fn guide_indent(text: &Rope, row: usize, tab_size: usize) -> usize {
    let indent_of = |row: usize| indent_columns(&text.slice_line(row).to_string(), tab_size);
    if let Some(indent) = indent_of(row) {
        return indent;
    }
    let above = (row.saturating_sub(CONTEXT_SCAN_LINES)..row)
        .rev()
        .find_map(indent_of);
    let below = (row + 1..text.lines_len().min(row + 1 + CONTEXT_SCAN_LINES)).find_map(indent_of);
    match (above, below) {
        (Some(above), Some(below)) => above.max(below),
        _ => 0,
    }
}

/// The columns of the guides crossing a row indented `indent` columns: every
/// indent level deeper than column 0 and shallower than the row's text.
fn guide_columns(indent: usize, tab_size: usize) -> impl Iterator<Item = usize> {
    (1..)
        .map(move |level| level * tab_size)
        .take_while(move |column| *column < indent)
}

/// Whether the guide at `column` on `row` is the caret's: the caret stands
/// in that column (`column == indent.indentLevel`), on the line that opens
/// the block or on a line the same guide runs through without a break.
fn is_caret_guide(
    text: &Rope,
    row: usize,
    column: usize,
    caret: (usize, usize),
    tab_size: usize,
) -> bool {
    let (caret_row, caret_column) = caret;
    if caret_column == 0 || caret_column != column {
        return false;
    }
    let has_guide = |row: usize| guide_indent(text, row, tab_size) > column;
    let (from, to) = if caret_row <= row {
        // The caret line may be the block's opening line, which has no
        // guide of its own.
        (caret_row + 1, row)
    } else {
        (row, caret_row)
    };
    to.saturating_sub(from) <= CONTEXT_SCAN_LINES && (from..=to).all(has_guide)
}

/// Paints the indent guides of the visible rows. Place it after the editor
/// element.
pub(crate) fn indent_guides_overlay(
    state: WeakEntity<EditorState>,
    look: IndentGuideLook,
    metrics: EditorMetrics,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx: &mut App| {
            let Some(state) = state.upgrade() else {
                return;
            };
            let state = state.read(cx);
            let (Some(rows), Some(text_bounds)) = (state.visible_row_range(), state.text_bounds())
            else {
                return;
            };
            let tab_size = look.tab_size.max(1);
            let text = state.text();
            let caret = text.offset_to_point(state.cursor());
            let caret_line = text.slice_line(caret.row).to_string();
            let caret_column = visual_column(&caret_line, caret.column, tab_size);
            let gutter = state.line_number_width();
            let input = state.input_bounds();
            let text_system = window.text_system();
            let font_id = text_system.resolve_font(&EditorMetrics::font());
            let advance = text_system.layout_width(font_id, metrics.font_size(), 'm');
            let origin_x = text_bounds.origin.x + gutter;
            // The gutter covers what is scrolled under it.
            let text_area = Bounds::from_corners(
                point(input.origin.x + gutter, input.top()),
                input.bottom_right(),
            );
            let mut quads = Vec::new();
            for row in rows.start..rows.end.min(text.lines_len()) {
                let Some(bounds) = state.row_bounds(row) else {
                    continue;
                };
                let indent = guide_indent(text, row, tab_size);
                for column in guide_columns(indent, tab_size) {
                    let color =
                        if is_caret_guide(text, row, column, (caret.row, caret_column), tab_size) {
                            look.selected_color
                        } else {
                            look.color
                        };
                    let x = origin_x + advance * column - look.shift;
                    quads.push(fill(
                        Bounds::new(point(x, bounds.top()), size(look.width, bounds.size.height)),
                        color,
                    ));
                }
            }
            window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
                for quad in quads {
                    window.paint_quad(quad);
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
    use super::*;

    const SOURCE: &str = "\
impl Store {
    fn new() -> Self {
        Self {

            name,
        }
    }
}
";

    #[test]
    fn indent_counts_columns_and_skips_blank_lines() {
        assert_eq!(indent_columns("    fn new()", 4), Some(4));
        assert_eq!(indent_columns("\tx", 4), Some(4));
        assert_eq!(indent_columns("  \tx", 4), Some(4));
        assert_eq!(indent_columns("   ", 4), None);
        assert_eq!(indent_columns("", 4), None);
    }

    #[test]
    fn visual_column_expands_tabs() {
        assert_eq!(visual_column("    x", 4, 4), 4);
        assert_eq!(visual_column("\tx", 1, 4), 4);
        assert_eq!(visual_column("ab\tx", 3, 4), 4);
    }

    #[test]
    fn guides_skip_column_zero_and_the_rows_own_indent() {
        assert_eq!(guide_columns(0, 4).count(), 0);
        assert_eq!(guide_columns(4, 4).count(), 0);
        assert_eq!(guide_columns(8, 4).collect::<Vec<_>>(), vec![4]);
        assert_eq!(guide_columns(12, 4).collect::<Vec<_>>(), vec![4, 8]);
        // Text indented between two levels is crossed by the level before it.
        assert_eq!(guide_columns(6, 4).collect::<Vec<_>>(), vec![4]);
    }

    #[test]
    fn a_blank_line_takes_the_guides_of_its_block() {
        let text = Rope::from(SOURCE);
        // Row 3 is blank, between the opening line (8) and the body (12):
        // it is inside the block, so the guides at 4 and 8 cross it.
        assert_eq!(guide_indent(&text, 2, 4), 8);
        assert_eq!(guide_indent(&text, 3, 4), 12);
        assert_eq!(guide_indent(&text, 4, 4), 12);
        assert_eq!(
            guide_columns(guide_indent(&text, 3, 4), 4).collect::<Vec<_>>(),
            vec![4, 8]
        );
        // A blank line between two top-level items has none.
        let items = Rope::from("fn a() {\n}\n\nfn b() {\n}\n");
        assert_eq!(guide_indent(&items, 2, 4), 0);
    }

    #[test]
    fn the_caret_guide_is_the_one_in_the_carets_column() {
        let text = Rope::from(SOURCE);
        // The caret before `fn` on row 1, column 4: the guide at column 4
        // through the body (rows 2 to 5) is the caret's.
        for row in 2..=5 {
            assert!(is_caret_guide(&text, row, 4, (1, 4), 4), "row {row}");
        }
        // The guide at column 8 is not, and nothing is at column 0.
        assert!(!is_caret_guide(&text, 4, 8, (1, 4), 4));
        assert!(!is_caret_guide(&text, 4, 4, (1, 0), 4));
        // A caret inside the text of a body line highlights nothing.
        assert!(!is_caret_guide(&text, 4, 4, (4, 14), 4));
        // The caret in column 4 of a body line does.
        assert!(is_caret_guide(&text, 2, 4, (4, 4), 4));
    }
}
