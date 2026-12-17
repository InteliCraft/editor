//! The console a run prints into.
//!
//! # The console seam
//!
//! The Run tool window talks to its console only through the [`Console`]
//! trait, whose shape is the one of `terminal::ConsoleView` (an
//! ANSI-capable console on libghostty-vt): `new(window, cx)`,
//! `feed_stdout`, `feed_stderr`, `print_system`, `clear` and
//! `set_input_handler`, plus three Run-window extras with defaults
//! (soft wrap, scroll to end) and `text` for tests.
//!
//! [`ActiveConsole`] picks the implementation: `terminal::ConsoleView`.
//! [`PlainConsole`], a plain-text console that strips escape sequences,
//! stays as a stand-in. Nothing else in this crate names the concrete
//! console.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, FollowMode, HighlightStyle, IntoElement, ListAlignment, ListState, Render,
    SharedString, StyledText, Window, div, list, relative,
};
use ij_theme::{ActiveIjTheme as _, ij_px};

/// What a console does with typed input: the bytes to write to the
/// process's stdin.
pub type InputHandler = Rc<dyn Fn(&[u8], &mut App)>;

/// A console view. See the module documentation for the seam.
pub trait Console: Render + Sized + 'static {
    /// An empty console.
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self;
    /// Appends process stdout; may contain escape sequences and partial
    /// UTF-8.
    fn feed_stdout(&mut self, bytes: &[u8], cx: &mut Context<Self>);
    /// Appends process stderr.
    fn feed_stderr(&mut self, bytes: &[u8], cx: &mut Context<Self>);
    /// Appends a line of the IDE's own (the command line, the exit code),
    /// in the system output color.
    fn print_system(&mut self, text: &str, cx: &mut Context<Self>);
    /// Removes everything.
    fn clear(&mut self, cx: &mut Context<Self>);
    /// Where typed input goes.
    fn set_input_handler(&mut self, handler: InputHandler, cx: &mut Context<Self>);
    /// Where typed input goes for a process on a pty: as typed, without an
    /// echo, since the pty echoes. Default: [`Self::set_input_handler`].
    fn set_pty_input_handler(&mut self, handler: InputHandler, cx: &mut Context<Self>) {
        self.set_input_handler(handler, cx);
    }
    /// Stops taking input, once the process has ended: the console then
    /// shows no cursor, as IntelliJ's does. Default: nothing to do.
    fn clear_input_handler(&mut self, _cx: &mut Context<Self>) {}
    /// Soft-wraps long lines. Default: not supported.
    fn set_soft_wrap(&mut self, _on: bool, _cx: &mut Context<Self>) {}
    /// Keeps the end in view as output arrives. Default: not supported.
    fn set_scroll_to_end(&mut self, _on: bool, _cx: &mut Context<Self>) {}
    /// The visible text, one line per line, without colors.
    fn text(&self) -> String;
}

/// The console the Run tool window uses: the terminal's ANSI console on
/// libghostty-vt. [`PlainConsole`] remains as a dependency-free stand-in.
pub type ActiveConsole = terminal::ConsoleView;

impl Console for terminal::ConsoleView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        terminal::ConsoleView::new(window, cx)
    }

    fn feed_stdout(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        terminal::ConsoleView::feed_stdout(self, bytes, cx);
    }

    fn feed_stderr(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        terminal::ConsoleView::feed_stderr(self, bytes, cx);
    }

    fn print_system(&mut self, text: &str, cx: &mut Context<Self>) {
        terminal::ConsoleView::print_system(self, text, cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        terminal::ConsoleView::clear(self, cx);
    }

    fn set_input_handler(&mut self, handler: InputHandler, cx: &mut Context<Self>) {
        terminal::ConsoleView::set_input_handler(
            self,
            move |bytes: &[u8], cx: &mut App| handler(bytes, cx),
            cx,
        );
    }

    fn set_pty_input_handler(&mut self, handler: InputHandler, cx: &mut Context<Self>) {
        terminal::ConsoleView::set_pty_input_handler(
            self,
            move |bytes: &[u8], cx: &mut App| handler(bytes, cx),
            cx,
        );
    }

    fn clear_input_handler(&mut self, cx: &mut Context<Self>) {
        terminal::ConsoleView::clear_input_handler(self, cx);
    }

    fn set_soft_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        terminal::ConsoleView::set_soft_wrap(self, on, cx);
    }

    fn set_scroll_to_end(&mut self, on: bool, cx: &mut Context<Self>) {
        terminal::ConsoleView::set_scroll_to_end(self, on, cx);
    }

    fn text(&self) -> String {
        terminal::ConsoleView::text(self)
    }
}

/// What produced a piece of console text (`ConsoleViewContentType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContentType {
    /// Process stdout: `CONSOLE_NORMAL_OUTPUT`.
    Normal,
    /// Process stderr: `CONSOLE_ERROR_OUTPUT`.
    Error,
    /// The IDE's own lines: `CONSOLE_SYSTEM_OUTPUT`.
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    /// After ESC.
    Start,
    /// In a CSI sequence, until its final byte.
    Csi,
    /// In an OSC string, until BEL or ESC `\`.
    Osc,
    /// ESC inside an OSC string.
    OscEnd,
}

/// One input stream's decoder state: an incomplete UTF-8 tail and an
/// unfinished escape sequence carry over to the next chunk.
#[derive(Clone, Debug, Default)]
struct Decoder {
    utf8: Vec<u8>,
    escape: Escape,
}

/// A console line and the content type of each of its byte ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleLine {
    text: String,
    spans: Vec<(Range<usize>, ContentType)>,
}

impl ConsoleLine {
    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The content type of each part.
    pub fn spans(&self) -> &[(Range<usize>, ContentType)] {
        &self.spans
    }

    fn push(&mut self, ch: char, kind: ContentType) {
        let start = self.text.len();
        self.text.push(ch);
        let end = self.text.len();
        match self.spans.last_mut() {
            Some((range, last)) if *last == kind && range.end == start => range.end = end,
            _ => self.spans.push((start..end, kind)),
        }
    }
}

/// How many columns a tab advances to (the next multiple).
const TAB_WIDTH: usize = 4;

/// The text of a plain console: lines of colored spans, built from raw
/// process output with escape sequences removed.
///
/// - `\n` ends a line; `\r\n` too; a lone `\r` makes the next text replace
///   the line, as cargo's progress lines do;
/// - tabs are expanded; other control characters are dropped;
/// - stdout, stderr and system text keep separate decoders, so a split
///   UTF-8 sequence or escape sequence in one stream does not leak into
///   another.
#[derive(Clone, Debug)]
pub struct ConsoleBuffer {
    /// Never empty: the last line is the one being written.
    lines: Vec<ConsoleLine>,
    decoders: [Decoder; 3],
    pending_cr: bool,
}

impl Default for ConsoleBuffer {
    fn default() -> Self {
        Self {
            lines: vec![ConsoleLine::default()],
            decoders: Default::default(),
            pending_cr: false,
        }
    }
}

impl ConsoleBuffer {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The lines shown: every line, without a trailing empty one.
    pub fn lines(&self) -> &[ConsoleLine] {
        match self.lines.last() {
            Some(last) if last.text.is_empty() => &self.lines[..self.lines.len() - 1],
            _ => &self.lines,
        }
    }

    /// The shown text, lines joined with `\n`.
    pub fn text(&self) -> String {
        self.lines()
            .iter()
            .map(ConsoleLine::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Appends `bytes` of `kind`. Returns the index of the first line that
    /// changed.
    pub fn feed(&mut self, kind: ContentType, bytes: &[u8]) -> usize {
        let first = self.lines.len() - 1;
        let slot = match kind {
            ContentType::Normal => 0,
            ContentType::Error => 1,
            ContentType::System => 2,
        };
        let mut data = std::mem::take(&mut self.decoders[slot].utf8);
        data.extend_from_slice(bytes);
        let mut rest = data.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    self.push_str(slot, kind, text);
                    break;
                }
                Err(error) => {
                    let (valid, after) = rest.split_at(error.valid_up_to());
                    // SAFETY-free: `valid_up_to` bytes are valid UTF-8.
                    self.push_str(slot, kind, std::str::from_utf8(valid).unwrap_or_default());
                    match error.error_len() {
                        Some(len) => {
                            self.push_str(slot, kind, "\u{FFFD}");
                            rest = &after[len..];
                        }
                        None => {
                            self.decoders[slot].utf8 = after.to_vec();
                            break;
                        }
                    }
                }
            }
        }
        first
    }

    fn push_str(&mut self, slot: usize, kind: ContentType, text: &str) {
        for ch in text.chars() {
            let escape = &mut self.decoders[slot].escape;
            match *escape {
                Escape::Start => {
                    *escape = match ch {
                        '[' => Escape::Csi,
                        ']' => Escape::Osc,
                        _ => Escape::None,
                    };
                    continue;
                }
                Escape::Csi => {
                    if ('\u{40}'..='\u{7e}').contains(&ch) {
                        *escape = Escape::None;
                    }
                    continue;
                }
                Escape::Osc => {
                    match ch {
                        '\u{7}' => *escape = Escape::None,
                        '\u{1b}' => *escape = Escape::OscEnd,
                        _ => {}
                    }
                    continue;
                }
                Escape::OscEnd => {
                    *escape = if ch == '\\' {
                        Escape::None
                    } else {
                        Escape::Osc
                    };
                    continue;
                }
                Escape::None => {}
            }
            match ch {
                '\u{1b}' => *escape = Escape::Start,
                '\n' => {
                    self.pending_cr = false;
                    self.lines.push(ConsoleLine::default());
                }
                '\r' => self.pending_cr = true,
                '\t' => {
                    self.take_pending_cr();
                    let line = self.lines.last_mut().expect("a current line");
                    let column = line.text.chars().count();
                    for _ in 0..TAB_WIDTH - column % TAB_WIDTH {
                        line.push(' ', kind);
                    }
                }
                ch if ch.is_control() => {}
                ch => {
                    self.take_pending_cr();
                    self.lines
                        .last_mut()
                        .expect("a current line")
                        .push(ch, kind);
                }
            }
        }
    }

    fn take_pending_cr(&mut self) {
        if std::mem::take(&mut self.pending_cr) {
            *self.lines.last_mut().expect("a current line") = ConsoleLine::default();
        }
    }

    /// Ends the current line if it has text.
    pub fn ensure_line_start(&mut self) {
        if self.lines.last().is_some_and(|line| !line.text.is_empty()) {
            self.lines.push(ConsoleLine::default());
        }
        self.pending_cr = false;
    }
}

/// Strips escape sequences from `text`, as the console does.
pub fn strip_ansi(text: &str) -> String {
    let mut buffer = ConsoleBuffer::new();
    buffer.feed(ContentType::Normal, text.as_bytes());
    buffer
        .lines
        .iter()
        .map(ConsoleLine::text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The plain-text stand-in console: colored lines in the editor font, in a
/// virtualized list that follows the end while "Scroll to End" is on.
/// Typed input is not supported; the handler is kept for the real console.
pub struct PlainConsole {
    buffer: ConsoleBuffer,
    list: ListState,
    soft_wrap: bool,
    scroll_to_end: bool,
    input: Option<InputHandler>,
}

impl PlainConsole {
    /// The console's text model.
    pub fn buffer(&self) -> &ConsoleBuffer {
        &self.buffer
    }

    /// Whether typed input has somewhere to go.
    pub fn has_input_handler(&self) -> bool {
        self.input.is_some()
    }

    fn append(&mut self, kind: ContentType, bytes: &[u8], cx: &mut Context<Self>) {
        let old = self.list.item_count();
        let first = self.buffer.feed(kind, bytes).min(old);
        let new = self.buffer.lines().len();
        self.list.splice(first..old, new.saturating_sub(first));
        if self.scroll_to_end {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    fn render_line(&self, ix: usize, cx: &App) -> gpui_kit::AnyElement {
        let Some(line) = self.buffer.lines().get(ix) else {
            return div().into_any_element();
        };
        let tokens = cx.ij_tokens().run();
        let color = |kind: ContentType| match kind {
            ContentType::Normal => tokens.console_normal_output(),
            ContentType::Error => tokens.console_error_output(),
            ContentType::System => tokens.console_system_output(),
        };
        let highlights = line.spans().iter().map(|(range, kind)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(color(*kind).into()),
                    ..HighlightStyle::default()
                },
            )
        });
        let text: SharedString = if line.text().is_empty() {
            " ".into()
        } else {
            line.text().to_owned().into()
        };
        div()
            .w_full()
            .when(!self.soft_wrap, |this| {
                this.whitespace_nowrap().overflow_hidden()
            })
            .child(StyledText::new(text).with_highlights(highlights))
            .into_any_element()
    }
}

impl Console for PlainConsole {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Top, gpui_kit::Pixels::ZERO).measure_all();
        list.set_follow_mode(FollowMode::Tail);
        let _ = cx;
        Self {
            buffer: ConsoleBuffer::new(),
            list,
            soft_wrap: false,
            scroll_to_end: true,
            input: None,
        }
    }

    fn feed_stdout(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.append(ContentType::Normal, bytes, cx);
    }

    fn feed_stderr(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.append(ContentType::Error, bytes, cx);
    }

    fn print_system(&mut self, text: &str, cx: &mut Context<Self>) {
        self.append(ContentType::System, text.as_bytes(), cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer = ConsoleBuffer::new();
        self.list.reset(0);
        cx.notify();
    }

    fn set_input_handler(&mut self, handler: InputHandler, _: &mut Context<Self>) {
        self.input = Some(handler);
    }

    fn set_soft_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.soft_wrap != on {
            self.soft_wrap = on;
            self.list.remeasure();
            cx.notify();
        }
    }

    fn set_scroll_to_end(&mut self, on: bool, cx: &mut Context<Self>) {
        self.scroll_to_end = on;
        if on {
            self.list.set_follow_mode(FollowMode::Tail);
            self.list.scroll_to_end();
        } else {
            self.list.set_follow_mode(FollowMode::Normal);
        }
        cx.notify();
    }

    fn text(&self) -> String {
        self.buffer.text()
    }
}

impl Render for PlainConsole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().run();
        let editor = *cx.ij_tokens().code_editor();
        let inset = tokens.console_insets();
        let render = cx.processor(|this: &mut Self, ix, _, cx| this.render_line(ix, cx));
        div()
            .id("run-console")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(tokens.console_background())
            .font_family(ij_assets::EDITOR_FONT_FAMILY)
            .text_size(ij_px(editor.font_size(), cx))
            .line_height(relative(editor.line_spacing()))
            .text_color(tokens.console_normal_output())
            .pl(ij_px(inset.left, cx))
            .pt(ij_px(inset.top, cx))
            .child(list(self.list.clone(), render).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_escapes_and_splits_lines() {
        let mut buffer = ConsoleBuffer::new();
        buffer.feed(
            ContentType::Normal,
            b"\x1b[1m\x1b[32m   Compiling\x1b[0m demo\r\n\x1b]8;;http://x\x07link\x1b]8;;\x1b\\\n",
        );
        assert_eq!(buffer.text(), "   Compiling demo\nlink");
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
    }

    #[test]
    fn carries_split_sequences_between_chunks() {
        let mut buffer = ConsoleBuffer::new();
        let text = "é\x1b[1mx";
        for byte in text.as_bytes() {
            buffer.feed(ContentType::Normal, &[*byte]);
        }
        assert_eq!(buffer.text(), "éx");
    }

    #[test]
    fn carriage_return_rewrites_the_line_and_kinds_are_kept() {
        let mut buffer = ConsoleBuffer::new();
        buffer.feed(ContentType::Normal, b"Building 1/3\rBuilding 3/3\n");
        buffer.feed(ContentType::Normal, b"out ");
        buffer.feed(ContentType::Error, b"err\n");
        buffer.ensure_line_start();
        let changed = buffer.feed(
            ContentType::System,
            b"\nProcess finished with exit code 3\n",
        );
        assert_eq!(changed, 2);
        assert_eq!(
            buffer.text(),
            "Building 3/3\nout err\n\nProcess finished with exit code 3"
        );
        assert_eq!(
            buffer.lines()[1].spans(),
            [(0..4, ContentType::Normal), (4..7, ContentType::Error)]
        );
        assert_eq!(buffer.lines()[3].spans()[0].1, ContentType::System);
        let mut tabs = ConsoleBuffer::new();
        tabs.feed(ContentType::Normal, b"a\tb");
        assert_eq!(tabs.text(), "a   b");
    }
}
