//! [`ConsoleView`]: the output console of a process without a pty, for Run.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Window};
use ij_theme::ActiveIjTheme as _;

use crate::core::Rgb;
use crate::view::TerminalView;

/// A read-only console: process output goes through libghostty-vt, so ANSI
/// colors and cursor movement work as in the terminal, on the same grid
/// element.
///
/// - stdout is drawn in the console's normal color, stderr in
///   `CONSOLE_ERROR_OUTPUT`, system lines in `CONSOLE_SYSTEM_OUTPUT`.
/// - The view follows the output until the user scrolls up;
///   [`Self::scroll_to_end`] follows it again.
/// - Typing is forwarded, a line at a time, to the input handler (the
///   process's stdin), echoed in `CONSOLE_USER_INPUT`. Without a handler the
///   console takes no keys.
///
/// ```no_run
/// use gpui_kit::{AppContext as _, Context, Entity, Window};
/// use terminal::ConsoleView;
///
/// fn console<T>(window: &mut Window, cx: &mut Context<T>) -> Entity<ConsoleView> {
///     let console = cx.new(|cx| ConsoleView::new(window, cx));
///     console.update(cx, |console, cx| {
///         console.feed_stdout(b"\x1b[32mok\x1b[0m\n", cx);
///         console.feed_stderr(b"warning: unused\n", cx);
///         console.print_system("\nProcess finished with exit code 0\n", cx);
///         console.set_input_handler(|bytes, _| drop(bytes.to_vec()), cx);
///     });
///     console
/// }
/// ```
pub struct ConsoleView {
    grid: Entity<TerminalView>,
    error: Rgb,
    system: Rgb,
    /// An escape sequence cut off at the end of the last stderr chunk.
    stderr_carry: Vec<u8>,
    /// Everything printed, without escape sequences.
    transcript: Transcript,
}

fn rgb(color: ij_theme::IjColor) -> Rgb {
    let rgba = gpui_kit::Rgba::from(color);
    let channel = |value: f32| (value * 255.).round().clamp(0., 255.) as u8;
    Rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

fn foreground(color: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", color.0, color.1, color.2)
}

impl ConsoleView {
    /// An empty console.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = cx.new(|cx| TerminalView::console(window, cx));
        let mut this = Self {
            grid,
            error: Rgb::default(),
            system: Rgb::default(),
            stderr_carry: Vec::new(),
            transcript: Transcript::default(),
        };
        this.read_colors(cx);
        this
    }

    fn read_colors(&mut self, cx: &App) {
        let tokens = cx.ij_tokens().terminal();
        self.error = rgb(tokens.error_output());
        self.system = rgb(tokens.system_output());
    }

    /// Appends process output. ANSI escape sequences are interpreted; a
    /// line feed starts a new line.
    pub fn feed_stdout(&mut self, bytes: &[u8], cx: &App) {
        self.transcript.push(bytes);
        self.grid.read(cx).feed(bytes);
    }

    /// Appends error output, in the `CONSOLE_ERROR_OUTPUT` color wherever
    /// the output does not color itself.
    pub fn feed_stderr(&mut self, bytes: &[u8], cx: &App) {
        self.transcript.push(bytes);
        let painted = paint_default_foreground(&mut self.stderr_carry, bytes, self.error);
        self.grid.read(cx).feed(&painted);
    }

    /// Appends a line of the IDE's own, such as "Process finished with exit
    /// code 0", in the `CONSOLE_SYSTEM_OUTPUT` color.
    pub fn print_system(&mut self, text: &str, cx: &App) {
        self.transcript.push(text.as_bytes());
        let mut out = foreground(self.system).into_bytes();
        // Whatever the process left set must not style the IDE's line.
        out.splice(0..0, *b"\x1b[0m");
        out.extend_from_slice(text.as_bytes());
        out.extend_from_slice(b"\x1b[0m");
        self.grid.read(cx).feed(&out);
    }

    /// Erases the output and the scrollback.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.stderr_carry.clear();
        self.transcript = Transcript::default();
        self.grid.update(cx, |grid, cx| grid.clear(cx));
    }

    /// Forwards typed input to `handler`: a completed line with its `\n`,
    /// as bytes for the process's stdin. Typing is echoed.
    pub fn set_input_handler(
        &mut self,
        handler: impl Fn(&[u8], &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.grid.update(cx, |grid, _| {
            grid.set_input_handler(Some(Box::new(handler)), false);
        });
    }

    /// Forwards typing to `handler` as typed, Enter as a carriage return,
    /// without echoing it: for a process on a pty, whose line discipline
    /// echoes and edits the line.
    pub fn set_pty_input_handler(
        &mut self,
        handler: impl Fn(&[u8], &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.grid.update(cx, |grid, _| {
            grid.set_input_handler(Some(Box::new(handler)), true);
        });
    }

    /// Stops taking typed input, as when the process has ended.
    pub fn clear_input_handler(&mut self, cx: &mut Context<Self>) {
        self.grid
            .update(cx, |grid, _| grid.set_input_handler(None, false));
    }

    /// Whether long lines wrap at the view's width (the default) or run on,
    /// clipped at the right edge.
    pub fn set_soft_wrap(&mut self, soft_wrap: bool, cx: &mut Context<Self>) {
        self.grid
            .update(cx, |grid, cx| grid.set_soft_wrap(soft_wrap, cx));
    }

    /// Whether long lines wrap.
    pub fn soft_wrap(&self, cx: &App) -> bool {
        self.grid.read(cx).soft_wrap()
    }

    /// Shows the end of the output and follows it again.
    pub fn scroll_to_end(&self, cx: &App) {
        self.grid.read(cx).scroll_to_end();
    }

    /// Whether the end of the output is in view, so Scroll to the End has
    /// nothing to do.
    pub fn is_at_end(&self, cx: &App) -> bool {
        self.grid.read(cx).is_at_end()
    }

    /// Follows the output (`true`: shows its end now and keeps it in view).
    /// The console always follows the output until the user scrolls up, so
    /// `false` changes nothing.
    pub fn set_scroll_to_end(&mut self, follow: bool, cx: &App) {
        if follow {
            self.scroll_to_end(cx);
        }
    }

    /// Everything printed since the last [`Self::clear`], scrollback
    /// included, as plain text: escape sequences and carriage returns are
    /// dropped. Capped at the last mebibyte.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.transcript.bytes).into_owned()
    }

    /// Copies the selection to the clipboard.
    pub fn copy(&self, cx: &App) {
        self.grid.read(cx).copy();
    }

    /// The visible rows as text, trailing blanks trimmed.
    pub fn screen_text(&self, cx: &App) -> String {
        self.grid.read(cx).screen_text()
    }

    /// The grid view, for tests that wait on its content
    /// ([`TerminalView::when_screen_contains`]).
    pub fn grid(&self) -> &Entity<TerminalView> {
        &self.grid
    }
}

impl Focusable for ConsoleView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.grid.read(cx).focus_handle(cx)
    }
}

impl Render for ConsoleView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Follow a theme switch for the output still to come.
        self.read_colors(cx);
        self.grid.clone()
    }
}

/// The printed bytes without escape sequences.
#[derive(Default)]
struct Transcript {
    bytes: Vec<u8>,
    state: Escape,
}

/// Where an escape-sequence scan stands between chunks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Escape {
    #[default]
    Text,
    /// After ESC.
    Start,
    /// In a CSI sequence, until its final byte.
    Csi,
    /// In an OSC/DCS string, until BEL or ST.
    String,
    /// After ESC inside a string: `\\` ends it.
    Terminator,
}

impl Transcript {
    const LIMIT: usize = 1024 * 1024;

    fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.state = match (self.state, byte) {
                (Escape::Text, 0x1b) => Escape::Start,
                (Escape::Text, b'\r') => Escape::Text,
                (Escape::Text, _) => {
                    self.bytes.push(byte);
                    Escape::Text
                }
                (Escape::Start, b'[') => Escape::Csi,
                (Escape::Start, b']' | b'P' | b'_' | b'^') => Escape::String,
                (Escape::Start, _) => Escape::Text,
                (Escape::Csi, 0x40..=0x7e) => Escape::Text,
                (Escape::Csi, _) => Escape::Csi,
                (Escape::String, 0x07) => Escape::Text,
                (Escape::String, 0x1b) => Escape::Terminator,
                (Escape::String, _) => Escape::String,
                (Escape::Terminator, _) => Escape::Text,
            };
        }
        if self.bytes.len() > Self::LIMIT {
            let cut = self.bytes.len() - Self::LIMIT / 2;
            // Cut at a line start.
            let cut = self.bytes[cut..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(cut, |newline| cut + newline + 1);
            self.bytes.drain(..cut);
        }
    }
}

/// Wraps `bytes` so that text in the default foreground is drawn in
/// `color`: the color is set first, set again after every SGR sequence that
/// resets the foreground, and reset at the end. An escape sequence cut off
/// at the end of `bytes` waits in `carry` for the next call.
pub(crate) fn paint_default_foreground(carry: &mut Vec<u8>, bytes: &[u8], color: Rgb) -> Vec<u8> {
    let mut input = std::mem::take(carry);
    input.extend_from_slice(bytes);
    let set = foreground(color);
    let mut out = Vec::with_capacity(input.len() + 2 * set.len());
    out.extend_from_slice(set.as_bytes());
    let mut ix = 0;
    while ix < input.len() {
        if input[ix] != 0x1b {
            out.push(input[ix]);
            ix += 1;
            continue;
        }
        // An escape: copy the whole sequence, or keep an unfinished one.
        let Some(&kind) = input.get(ix + 1) else {
            carry.extend_from_slice(&input[ix..]);
            break;
        };
        if kind != b'[' {
            out.extend_from_slice(&input[ix..ix + 2]);
            ix += 2;
            continue;
        }
        let Some(length) = input[ix + 2..]
            .iter()
            .position(|byte| (0x40..=0x7e).contains(byte))
        else {
            carry.extend_from_slice(&input[ix..]);
            break;
        };
        let end = ix + 2 + length;
        out.extend_from_slice(&input[ix..=end]);
        if input[end] == b'm' && sgr_resets_foreground(&input[ix + 2..end]) {
            out.extend_from_slice(set.as_bytes());
        }
        ix = end + 1;
    }
    out.extend_from_slice(b"\x1b[39m");
    out
}

/// Whether an SGR parameter string leaves the foreground at its default.
fn sgr_resets_foreground(params: &[u8]) -> bool {
    let text = String::from_utf8_lossy(params);
    let mut default = false;
    let mut params = text.split(';');
    while let Some(param) = params.next() {
        match param.parse::<u16>().unwrap_or(0) {
            0 | 39 => default = true,
            30..=37 | 90..=97 => default = false,
            code @ (38 | 48 | 58) => {
                // `5;n` or `2;r;g;b` follow.
                let skip = match params.next().and_then(|mode| mode.parse::<u16>().ok()) {
                    Some(5) => 1,
                    Some(2) => 3,
                    _ => 0,
                };
                for _ in 0..skip {
                    params.next();
                }
                if code == 38 {
                    default = false;
                }
            }
            _ => {}
        }
    }
    default
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Colors, Core, Kind};

    const ERROR: Rgb = Rgb(247, 84, 100);

    fn feed_stderr(core: &mut Core, carry: &mut Vec<u8>, bytes: &[u8]) {
        let painted = paint_default_foreground(carry, bytes, ERROR);
        core.feed(&painted);
    }

    #[test]
    fn stderr_is_drawn_in_the_error_color() {
        let colors = Colors::test();
        let mut core = Core::new(40, 4, &colors, Kind::Console).unwrap();
        let mut carry = Vec::new();
        core.feed(b"out\n");
        // Its own colors win; after a reset the error color is back.
        feed_stderr(
            &mut core,
            &mut carry,
            b"err \x1b[32mgreen\x1b[0m again \x1b[1;38;5;0mx\x1b[m.\n",
        );
        core.feed(b"more\n");
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.text(), "out\nerr green again x.\nmore\n\n");
        let fg = |row: usize, col: usize| snapshot.lines[row][col].fg;
        assert_eq!(fg(0, 0), colors.foreground);
        assert_eq!(fg(1, 0), ERROR);
        assert_eq!(fg(1, 4), colors.ansi[2]);
        assert_eq!(fg(1, 10), ERROR);
        assert_eq!(fg(1, 16), colors.ansi[0]);
        assert_eq!(fg(1, 17), ERROR);
        // stdout after stderr is back to the normal color.
        assert_eq!(fg(2, 0), colors.foreground);
    }

    #[test]
    fn a_sequence_split_between_chunks_is_kept_whole() {
        let colors = Colors::test();
        let mut core = Core::new(40, 3, &colors, Kind::Console).unwrap();
        let mut carry = Vec::new();
        feed_stderr(&mut core, &mut carry, b"a\x1b[3");
        assert_eq!(carry, b"\x1b[3");
        feed_stderr(&mut core, &mut carry, b"4mb\x1b");
        feed_stderr(&mut core, &mut carry, b"[0mc");
        assert!(carry.is_empty());
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.text(), "abc\n\n\n");
        assert_eq!(snapshot.lines[0][0].fg, ERROR);
        assert_eq!(snapshot.lines[0][1].fg, colors.ansi[4]);
        assert_eq!(snapshot.lines[0][2].fg, ERROR);
    }

    #[test]
    fn the_transcript_drops_escape_sequences() {
        let mut transcript = Transcript::default();
        transcript.push(b"a\x1b[1;31mred\x1b[0m\r\n\x1b]0;title\x07b\x1b");
        transcript.push(b"[32mc\n");
        assert_eq!(transcript.bytes, b"ared\nbc\n");
    }

    #[test]
    fn sgr_parameters() {
        assert!(sgr_resets_foreground(b""));
        assert!(sgr_resets_foreground(b"0"));
        assert!(sgr_resets_foreground(b"1;39"));
        assert!(!sgr_resets_foreground(b"0;31"));
        assert!(!sgr_resets_foreground(b"1"));
        assert!(!sgr_resets_foreground(b"38;5;0"));
        assert!(sgr_resets_foreground(b"0;48;2;0;0;0"));
    }
}
