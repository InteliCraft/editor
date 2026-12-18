//! What a debugger shows in the editor: the execution point, inline values
//! after line ends, and the state of each breakpoint.
//!
//! The editor owns none of the debugger's logic. A debugger sets these
//! through [`FileEditor`](crate::FileEditor)'s `set_execution_point`,
//! `set_inline_values` and `set_breakpoint_states`, and the editor draws
//! them as IntelliJ does:
//!
//! - the execution line in `EXECUTIONPOINT_ATTRIBUTES` (or
//!   `NOT_TOP_FRAME_ATTRIBUTES` for a frame below the top), with the
//!   execution arrow in the gutter;
//! - breakpoint lines in `BREAKPOINT_ATTRIBUTES`, their gutter icon by
//!   state;
//! - `name: value` texts after the line end in `DEBUGGER_INLINED_VALUES`
//!   (`InlineDebugRenderer`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{EditorState, LineDecoration, RopeExt as _};
use gpui_kit::{
    App, Bounds, ContentMask, FontStyle, Hsla, IntoElement, Pixels, SharedString, Styled as _,
    TextRun, WeakEntity, Window, canvas, point,
};
use ij_assets::{IconKey, icons};
use ij_theme::ActiveIjTheme as _;

use crate::style::EditorMetrics;

/// How a line breakpoint is drawn in the gutter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BreakpointState {
    /// Set, with no debug session to confirm it: the plain red circle.
    #[default]
    Set,
    /// The debugger resolved it: the circle with a check mark.
    Verified,
    /// The debugger could not place it on this line.
    Unverified,
    /// Turned off by the user.
    Disabled,
    /// Breakpoints are muted.
    Muted,
    /// Turned off while breakpoints are muted.
    MutedDisabled,
}

impl BreakpointState {
    /// The gutter icon (`expui/breakpoints`).
    pub fn icon(self) -> IconKey {
        match self {
            Self::Set => icons::breakpoints::BREAKPOINT,
            Self::Verified => icons::breakpoints::BREAKPOINT_VALID,
            Self::Unverified => icons::breakpoints::BREAKPOINT_INVALID,
            Self::Disabled => icons::breakpoints::BREAKPOINT_DISABLED,
            Self::Muted => icons::breakpoints::BREAKPOINT_MUTED,
            Self::MutedDisabled => icons::breakpoints::BREAKPOINT_MUTED_DISABLED,
        }
    }

    /// Whether the line gets the breakpoint background: IntelliJ highlights
    /// the lines of enabled breakpoints only.
    fn highlights_line(self) -> bool {
        !matches!(self, Self::Disabled | Self::Muted | Self::MutedDisabled)
    }
}

/// Where a debugger is stopped in this file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionPoint {
    row: usize,
    top_frame: bool,
}

impl ExecutionPoint {
    /// The top frame's line: where execution continues.
    pub fn new(row: usize) -> Self {
        Self {
            row,
            top_frame: true,
        }
    }

    /// The line of a selected frame below the top one.
    pub fn not_top_frame(row: usize) -> Self {
        Self {
            row,
            top_frame: false,
        }
    }

    /// The zero-based row.
    pub fn row(&self) -> usize {
        self.row
    }

    /// Whether this is the top frame's line.
    pub fn is_top_frame(&self) -> bool {
        self.top_frame
    }

    /// The gutter icon: `AllIcons.Debugger.NextStatement`.
    pub(crate) fn icon(&self) -> IconKey {
        icons::debugger::NEXT_STATEMENT
    }
}

/// A variable's value shown after the end of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineValue {
    row: usize,
    name: SharedString,
    value: SharedString,
    modified: bool,
}

impl InlineValue {
    /// `name: value` after the end of the zero-based `row`.
    pub fn new(row: usize, name: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            row,
            name: name.into(),
            value: value.into(),
            modified: false,
        }
    }

    /// Marks a value that changed since the last stop
    /// (`DEBUGGER_INLINED_VALUES_MODIFIED`).
    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    /// The zero-based row.
    pub fn row(&self) -> usize {
        self.row
    }

    /// The text drawn: `name: value` (`NAME_VALUE_SEPARATION`).
    pub fn text(&self) -> String {
        format!("{}: {}", self.name, self.value)
    }

    /// Whether the value changed since the last stop.
    pub fn is_modified(&self) -> bool {
        self.modified
    }
}

#[derive(Default)]
struct Marks {
    execution: Option<ExecutionPoint>,
    states: HashMap<usize, BreakpointState>,
    breakpoint_rows: Vec<usize>,
    inline: Vec<InlineValue>,
}

/// The debugger's marks of one editor, shared between the view, the line
/// decoration provider (line backgrounds) and the overlays.
#[derive(Clone, Default)]
pub(crate) struct DebugMarks(Rc<RefCell<Marks>>);

impl DebugMarks {
    pub(crate) fn execution(&self) -> Option<ExecutionPoint> {
        self.0.borrow().execution
    }

    pub(crate) fn set_execution(&self, execution: Option<ExecutionPoint>) -> bool {
        let mut marks = self.0.borrow_mut();
        let changed = marks.execution != execution;
        marks.execution = execution;
        changed
    }

    pub(crate) fn state(&self, row: usize) -> BreakpointState {
        self.0
            .borrow()
            .states
            .get(&row)
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn set_states(&self, states: HashMap<usize, BreakpointState>) -> bool {
        let mut marks = self.0.borrow_mut();
        let changed = marks.states != states;
        marks.states = states;
        changed
    }

    /// The rows with a breakpoint, as the view keeps them.
    pub(crate) fn set_breakpoint_rows(&self, rows: Vec<usize>) {
        self.0.borrow_mut().breakpoint_rows = rows;
    }

    pub(crate) fn inline(&self) -> Vec<InlineValue> {
        self.0.borrow().inline.clone()
    }

    pub(crate) fn set_inline(&self, inline: Vec<InlineValue>) -> bool {
        let mut marks = self.0.borrow_mut();
        let changed = marks.inline != inline;
        marks.inline = inline;
        changed
    }

    /// Whether the debugger paints the background of `row`: the execution
    /// line, or the line of an enabled breakpoint. IntelliJ draws both
    /// over the caret row's highlight.
    pub(crate) fn highlights_row(&self, row: usize) -> bool {
        let marks = self.0.borrow();
        marks
            .execution
            .is_some_and(|execution| execution.row == row)
            || (marks.breakpoint_rows.contains(&row)
                && marks
                    .states
                    .get(&row)
                    .copied()
                    .unwrap_or_default()
                    .highlights_line())
    }

    /// The row whose line number the execution arrow replaces: a row
    /// without a breakpoint, whose icon would be there instead.
    pub(crate) fn execution_arrow_row(&self) -> Option<usize> {
        let marks = self.0.borrow();
        let execution = marks.execution?;
        (!marks.breakpoint_rows.contains(&execution.row)).then_some(execution.row)
    }

    /// The line backgrounds within `rows`: breakpoint lines, then the
    /// execution line over them.
    pub(crate) fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let marks = self.0.borrow();
        if marks.execution.is_none() && marks.breakpoint_rows.is_empty() {
            return Vec::new();
        }
        let scheme = cx.ij_theme().scheme();
        let background = |key: &str| {
            scheme
                .attributes(key)
                .and_then(|attributes| attributes.background())
                .map(Hsla::from)
        };
        let execution_row = marks.execution.map(|execution| execution.row);
        let mut decorations = Vec::new();
        if let Some(color) = background("BREAKPOINT_ATTRIBUTES") {
            decorations.extend(
                marks
                    .breakpoint_rows
                    .iter()
                    .copied()
                    .filter(|row| rows.contains(row) && Some(*row) != execution_row)
                    .filter(|row| {
                        marks
                            .states
                            .get(row)
                            .copied()
                            .unwrap_or_default()
                            .highlights_line()
                    })
                    .map(|row| LineDecoration::new(row).with_background(color)),
            );
        }
        if let Some(execution) = marks.execution.filter(|e| rows.contains(&e.row)) {
            let key = if execution.top_frame {
                "EXECUTIONPOINT_ATTRIBUTES"
            } else {
                "NOT_TOP_FRAME_ATTRIBUTES"
            };
            if let Some(color) = background(key).or_else(|| background("EXECUTIONPOINT_ATTRIBUTES"))
            {
                decorations.push(LineDecoration::new(execution.row).with_background(color));
            }
        }
        decorations
    }
}

/// The colors of inline values, from the scheme.
#[derive(Clone, Copy, Debug)]
struct InlineLook {
    normal: Hsla,
    modified: Hsla,
    execution_line: Hsla,
    italic: bool,
}

impl InlineLook {
    fn resolve(fallback: Hsla, cx: &App) -> Self {
        let scheme = cx.ij_theme().scheme();
        let attributes = |key: &str| scheme.attributes(key);
        let foreground = |key: &str| {
            attributes(key)
                .and_then(|attributes| attributes.foreground())
                .map(Hsla::from)
        };
        let normal = foreground("DEBUGGER_INLINED_VALUES").unwrap_or(fallback);
        Self {
            normal,
            modified: foreground("DEBUGGER_INLINED_VALUES_MODIFIED").unwrap_or(normal),
            execution_line: foreground("DEBUGGER_INLINED_VALUES_EXECUTION_LINE").unwrap_or(normal),
            // The bundled schemes all set FONT_TYPE 2 (italic).
            italic: attributes("DEBUGGER_INLINED_VALUES")
                .or_else(|| attributes("DEBUGGER_INLINED_VALUES_EXECUTION_LINE"))
                .is_none_or(|attributes| attributes.is_italic()),
        }
    }
}

/// Paints the inline values after their line ends, from the engine's
/// current-frame layout. Place it after the editor element.
pub(crate) fn inline_values_overlay(
    state: WeakEntity<EditorState>,
    marks: DebugMarks,
    metrics: EditorMetrics,
    fallback: Hsla,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let Some(state) = state.upgrade() else {
                return;
            };
            let lines = layout_inline_values(state.read(cx), &marks, metrics, fallback, window, cx);
            for (line, origin, line_height, clip) in lines {
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    let _ = line.paint(
                        origin,
                        line_height,
                        gpui_kit::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                });
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Shapes the inline values and places them after their line ends.
fn layout_inline_values(
    state: &EditorState,
    marks: &DebugMarks,
    metrics: EditorMetrics,
    fallback: Hsla,
    window: &mut Window,
    cx: &App,
) -> Vec<(
    gpui_kit::ShapedLine,
    gpui_kit::Point<Pixels>,
    Pixels,
    Bounds<Pixels>,
)> {
    let values = marks.inline();
    if values.is_empty() {
        return Vec::new();
    }
    let look = InlineLook::resolve(fallback, cx);
    let execution_row = marks.execution().map(|execution| execution.row());
    let input = state.input_bounds();
    let text_left = input.origin.x + state.line_number_width();
    if text_left >= input.right() {
        return Vec::new();
    }
    let clip = Bounds::from_corners(point(text_left, input.top()), input.bottom_right());
    let mut font = EditorMetrics::font();
    if look.italic {
        font.style = FontStyle::Italic;
    }
    let font_size = metrics.font_size();
    let text_system = window.text_system().clone();
    let space = {
        let font_id = text_system.resolve_font(&font);
        text_system.layout_width(font_id, font_size, ' ')
    };
    // `InlineDebugRendererBase.paint`: one space, then twice a quarter
    // space of margin, before each value.
    let lead = space + (space / 4.).floor() * 2.;
    let text = state.text();
    let line_count = text.lines_len();
    // Where the next value of a row starts.
    let mut cursors: HashMap<usize, Pixels> = HashMap::new();
    let mut lines = Vec::with_capacity(values.len());
    for value in &values {
        if value.row() >= line_count {
            continue;
        }
        let end = text.line_end_offset(value.row());
        let Some(line) = state.range_to_bounds(&(end..end)) else {
            continue;
        };
        let x = cursors.get(&value.row()).copied().unwrap_or(line.left()) + lead;
        let color = if value.is_modified() {
            look.modified
        } else if Some(value.row()) == execution_row {
            look.execution_line
        } else {
            look.normal
        };
        let label: SharedString = value.text().into();
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = text_system.shape_line(label, font_size, &[run], None);
        cursors.insert(value.row(), x + shaped.width);
        lines.push((shaped, point(x, line.top()), line.size.height, clip));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoint_states_have_their_own_icons() {
        let states = [
            BreakpointState::Set,
            BreakpointState::Verified,
            BreakpointState::Unverified,
            BreakpointState::Disabled,
            BreakpointState::Muted,
            BreakpointState::MutedDisabled,
        ];
        let icons: std::collections::HashSet<_> = states.iter().map(|state| state.icon()).collect();
        assert_eq!(icons.len(), states.len());
        assert_eq!(
            BreakpointState::default().icon(),
            icons::breakpoints::BREAKPOINT
        );
        assert!(BreakpointState::Verified.highlights_line());
        assert!(!BreakpointState::Disabled.highlights_line());
    }

    #[test]
    fn the_execution_arrow_yields_to_a_breakpoint_on_its_row() {
        let marks = DebugMarks::default();
        assert_eq!(marks.execution_arrow_row(), None);
        assert!(marks.set_execution(Some(ExecutionPoint::new(3))));
        assert!(!marks.set_execution(Some(ExecutionPoint::new(3))));
        assert_eq!(marks.execution_arrow_row(), Some(3));
        marks.set_breakpoint_rows(vec![3, 5]);
        assert_eq!(marks.execution_arrow_row(), None);
        assert!(marks.set_execution(Some(ExecutionPoint::not_top_frame(4))));
        assert_eq!(marks.execution_arrow_row(), Some(4));
    }

    #[test]
    fn inline_values_read_name_colon_value() {
        let value = InlineValue::new(2, "total", "6").modified(true);
        assert_eq!(value.text(), "total: 6");
        assert!(value.is_modified());
        let marks = DebugMarks::default();
        assert!(marks.set_inline(vec![value.clone()]));
        assert!(!marks.set_inline(vec![value]));
    }
}
