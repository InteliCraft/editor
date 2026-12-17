//! The `terminal` scene: the IDE frame as the reference shows it, on the
//! commit scene's repository with README.md open, the Project view on the
//! left and the Terminal tool window below, after `ls --color`.
//!
//! No shell runs: the tab is fed what `/bin/sh` printed in the reference,
//! the colored listing and the prompt. The "hello" Shell Script
//! configuration of the reference is selected in the header's Run widget.

use gpui_kit::{AnyView, App, Focusable as _, Window};

use crate::run_console_scene::reference_frame;

/// What the terminal shows: IntelliJ's reworked terminal hides the command
/// it ran, so the listing comes first, then the next prompt. The cursor is
/// hidden (DECTCEM): the reference caught its blink in the off phase.
const SCREEN: &str = concat!(
    "\x1b[?25l",
    "Cargo.lock  Cargo.toml  CHANGELOG.md  notes.md  README.md  ",
    "\x1b[1;34msrc\x1b[0m  \x1b[1;34mtests\x1b[0m\r\n",
    "inventory $ ",
);

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let frame = reference_frame(window, cx);
    let terminal = frame.session.read(cx).terminal().clone();
    let tab = terminal.update(cx, |terminal, cx| terminal.new_detached_tab(window, cx));
    tab.read(cx).feed(SCREEN.as_bytes());
    let tool_windows = frame.workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.show(intelicraft::TERMINAL_TOOL_WINDOW, window, cx);
    });
    // The reference has the Terminal tool window active.
    let focus = tab.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    frame.workspace.into()
}
