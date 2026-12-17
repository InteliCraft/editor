//! Access to open documents. Needs the `editor` capability.

use crate::bindings::intelicraft::plugin::editor as host;
use crate::{HostResult, Position, Range, TextEdit};

/// The document in the focused editor tab, if any.
pub fn active_document() -> HostResult<Option<String>> {
    host::active_document()
}

/// The whole text of an open document.
pub fn read_text(document: &str) -> HostResult<String> {
    host::read_text(document)
}

/// The text inside `range` of an open document.
pub fn read_range(document: &str, range: Range) -> HostResult<String> {
    host::read_range(document, range)
}

/// The selections of the editor showing `document`.
pub fn selections(document: &str) -> HostResult<Vec<Range>> {
    host::selections(document)
}

/// Applies edits as one undoable change. Needs `editor = "write"`.
pub fn apply_edits(document: &str, edits: &[TextEdit]) -> HostResult<()> {
    host::apply_edits(document, edits)
}

/// Opens a file and optionally moves the caret. Needs `editor = "write"`.
pub fn open_file(document: &str, position: Option<Position>) -> HostResult<()> {
    host::open_file(document, position)
}

/// A position from a zero-based line and UTF-16 column.
pub fn position(line: u32, column: u32) -> Position {
    Position { line, column }
}

/// A range between two positions.
pub fn range(start: Position, end: Position) -> Range {
    Range { start, end }
}
