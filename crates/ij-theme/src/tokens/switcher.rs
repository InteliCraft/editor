//! The switcher token group: Recent Files (`Ctrl+E`), IntelliJ's
//! `Switcher` ([`SwitcherTokens`]).
//!
//! `Switcher` lays its lists out from their content; the values here are
//! measured on IDEA 2026.3.1 at 100% scale (marked "measured").

use super::Source;

token_group! {
    /// The Recent Files popup (`platform/platform-impl/src/com/intellij/ide/
    /// actions/Switcher.kt`): a header with "Show edited only", the tool
    /// windows on the left, the files on the right, and the selected
    /// file's folder in the footer.
    SwitcherTokens {
        /// The popup's width (measured 532).
        width: i32,
        /// The header's height, its line included (measured 41).
        header_height: i32,
        /// The header's horizontal insets (measured 20 before the title, 16
        /// after the shortcut hint).
        header_left_inset: i32,
        /// See [`header_left_inset`](Self::header_left_inset).
        header_right_inset: i32,
        /// The tool window column's width, its line included (measured 217).
        tool_windows_width: i32,
        /// Above the first row (measured 5).
        list_top_inset: i32,
        /// Before a row's icon and after its shortcut (measured 11).
        row_inset: i32,
        /// The footer with the selected file's folder (measured 32).
        footer_height: i32,
        /// The footer's text inset (measured 12).
        footer_inset: i32,
        /// The footer text's font size offset (`JBFont.small()`, measured
        /// 12).
        footer_font_delta: i32,
    }
}

impl Source<'_> {
    pub(super) fn switcher(&self) -> SwitcherTokens {
        SwitcherTokens {
            width: 532,
            header_height: 41,
            header_left_inset: 20,
            header_right_inset: 16,
            tool_windows_width: 217,
            list_top_inset: 5,
            row_inset: 11,
            footer_height: 32,
            footer_inset: 12,
            footer_font_delta: -1,
        }
    }
}
