//! The terminal: Ghostty's libghostty-vt emulator behind Intelicraft views.
//!
//! - [`TerminalView`]: a shell on a pty, painted as a grid.
//! - [`ConsoleView`]: the same grid without a pty, fed a process's output;
//!   the Run tool window's console.
//! - [`TerminalToolWindow`]: the Terminal tool window's content, with tabs.
//!
//! libghostty-vt handles are `!Send`: each view has an engine thread that
//! owns the emulator (and the pty), takes commands over a channel and
//! publishes render snapshots. See `docs/terminal.md`.

mod console;
mod core;
mod element;
mod engine;
mod links;
mod shell;
mod tool_window;
mod view;

pub use console::ConsoleView;
pub use shell::{TerminalOptions, default_shell, set_default_shell};
pub use tool_window::{
    CloseTab, DEFAULT_TAB_NAME, NewTab, TerminalToolWindow, TerminalToolWindowEvent, tab_title,
    unique_tab_name,
};
pub use view::{
    ClearBuffer, CopySelectedText, LineDown, LineUp, PageDown, PageUp, Paste, SelectAll,
    TERMINAL_CONTEXT, TerminalEvent, TerminalView, init,
};
