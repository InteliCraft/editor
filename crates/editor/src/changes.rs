//! VCS change markers: the line status bars IntelliJ draws in the gutter
//! and on the error stripe for lines that differ from the VCS base.

use std::ops::Range;

use gpui_kit::Hsla;

/// How a range differs from the VCS base (IntelliJ's `Range.INSERTED`,
/// `MODIFIED`, `DELETED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Added,
    Modified,
    /// Lines removed here; the marker's range is empty.
    Deleted,
}

/// One changed range of the current text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeMarker {
    /// Byte range of the current text; empty for a deletion, at the start
    /// of the line after the removed lines.
    pub range: Range<usize>,
    pub kind: ChangeKind,
}

impl ChangeMarker {
    pub fn new(range: Range<usize>, kind: ChangeKind) -> Self {
        Self { range, kind }
    }
}

/// The scheme's `ADDED_LINES_COLOR`, `MODIFIED_LINES_COLOR` and
/// `DELETED_LINES_COLOR`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChangeColors {
    pub added: Hsla,
    pub modified: Hsla,
    pub deleted: Hsla,
}

impl ChangeColors {
    pub fn of(&self, kind: ChangeKind) -> Hsla {
        match kind {
            ChangeKind::Added => self.added,
            ChangeKind::Modified => self.modified,
            ChangeKind::Deleted => self.deleted,
        }
    }
}
