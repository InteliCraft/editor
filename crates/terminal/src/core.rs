//! [`Core`]: one libghostty-vt terminal with its render state and input
//! encoders, and the [`Snapshot`] it renders to.
//!
//! Every libghostty handle is `!Send`, so a `Core` lives on the thread that
//! made it: the engine thread of a view, or a test.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use ghostty_vt::render::{CellIterator, CursorVisualStyle, RenderState, RowIterator};
use ghostty_vt::screen::{CellWide, Screen, TrackedGridRef};
use ghostty_vt::selection::{FormatOptions, SelectLineOptions, SelectWordOptions, Selection};
use ghostty_vt::style::{Palette, RgbColor, Underline};
use ghostty_vt::terminal::{
    ClipboardWritePolicy, Event, Mode, Options, Point, PointCoordinate, ScrollViewport, Terminal,
};
use ghostty_vt::{focus, key, mouse, paste};

/// An opaque color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Rgb(pub(crate) u8, pub(crate) u8, pub(crate) u8);

impl From<RgbColor> for Rgb {
    fn from(color: RgbColor) -> Self {
        Self(color.r, color.g, color.b)
    }
}

impl From<Rgb> for RgbColor {
    fn from(color: Rgb) -> Self {
        Self {
            r: color.0,
            g: color.1,
            b: color.2,
        }
    }
}

/// The colors a terminal resolves cells against: the defaults and ANSI 0-15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Colors {
    pub(crate) foreground: Rgb,
    pub(crate) background: Rgb,
    pub(crate) cursor: Rgb,
    pub(crate) ansi: [Rgb; 16],
}

impl Colors {
    /// xterm-like colors, for tests.
    #[cfg(test)]
    pub(crate) fn test() -> Self {
        let mut ansi = [Rgb(0, 0, 0); 16];
        for (ix, color) in ansi.iter_mut().enumerate() {
            let level = if ix >= 8 { 255 } else { 128 };
            *color = Rgb(
                if ix & 1 != 0 { level } else { 0 },
                if ix & 2 != 0 { level } else { 0 },
                if ix & 4 != 0 { level } else { 0 },
            );
        }
        Self {
            foreground: Rgb(200, 200, 200),
            background: Rgb(10, 10, 10),
            cursor: Rgb(255, 255, 255),
            ansi,
        }
    }
}

/// Style bits of a [`Cell`].
pub(crate) mod flags {
    pub(crate) const BOLD: u16 = 1 << 0;
    pub(crate) const ITALIC: u16 = 1 << 1;
    pub(crate) const FAINT: u16 = 1 << 2;
    pub(crate) const UNDERLINE: u16 = 1 << 3;
    pub(crate) const STRIKE: u16 = 1 << 4;
    /// The colors are already swapped.
    pub(crate) const INVERSE: u16 = 1 << 5;
    /// A double-width character; the next cell is its spacer.
    pub(crate) const WIDE: u16 = 1 << 6;
    /// The second half of a wide character: nothing is drawn.
    pub(crate) const SPACER: u16 = 1 << 7;
    pub(crate) const SELECTED: u16 = 1 << 8;
    /// The cell is part of an OSC 8 hyperlink.
    pub(crate) const HYPERLINK: u16 = 1 << 9;
}

/// An OSC 8 hyperlink on the screen: a run of cells of one row with one URI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hyperlink {
    pub(crate) row: u16,
    pub(crate) columns: std::ops::Range<u16>,
    pub(crate) uri: Arc<str>,
}

/// One grid cell, colors resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    /// The grapheme cluster; empty for a blank cell.
    pub(crate) text: CellText,
    pub(crate) fg: Rgb,
    /// `None`: the terminal background.
    pub(crate) bg: Option<Rgb>,
    pub(crate) flags: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CellText {
    Empty,
    Char(char),
    Cluster(Box<str>),
}

impl Cell {
    pub(crate) fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    pub(crate) fn push_text(&self, out: &mut String) {
        match &self.text {
            CellText::Empty => out.push(' '),
            CellText::Char(c) => out.push(*c),
            CellText::Cluster(text) => out.push_str(text),
        }
    }

    pub(crate) fn is_blank(&self) -> bool {
        matches!(self.text, CellText::Empty | CellText::Char(' '))
    }
}

/// The cursor's look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorShape {
    Block,
    Bar,
    Underline,
}

/// The cursor, when it is on screen and visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorState {
    pub(crate) x: u16,
    pub(crate) y: u16,
    pub(crate) shape: CursorShape,
}

/// What the view paints: the viewport's cells and the terminal state the UI
/// follows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) lines: Vec<Vec<Cell>>,
    pub(crate) cursor: Option<CursorState>,
    pub(crate) foreground: Rgb,
    pub(crate) background: Rgb,
    pub(crate) cursor_color: Rgb,
    /// Rows of scrollback plus screen.
    pub(crate) total_rows: u64,
    /// The first viewport row, counted from the top of the scrollback.
    pub(crate) scroll_offset: u64,
    pub(crate) title: Arc<str>,
    /// The working directory the shell reported (OSC 7), as a path.
    pub(crate) pwd: Arc<str>,
    /// An application asked for mouse events.
    pub(crate) mouse_tracking: bool,
    pub(crate) alternate_screen: bool,
    /// The shell marks prompts (OSC 133) and the cursor is at one.
    pub(crate) at_prompt: bool,
    pub(crate) has_selection: bool,
    /// The OSC 8 hyperlinks of the viewport.
    pub(crate) hyperlinks: Vec<Hyperlink>,
}

impl Snapshot {
    /// The viewport as text, a line per row, trailing blanks trimmed.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            let mut row = String::new();
            for cell in line {
                if !cell.has(flags::SPACER) {
                    cell.push_text(&mut row);
                }
            }
            out.push_str(row.trim_end());
            out.push('\n');
        }
        out
    }
}

/// A key press, as the UI saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyInput {
    /// GPUI's key name: `a`, `enter`, `up`, `f5`, …
    pub(crate) key: String,
    /// The text the key types, if any.
    pub(crate) text: Option<String>,
    pub(crate) control: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
    pub(crate) platform: bool,
}

impl KeyInput {
    #[cfg(test)]
    pub(crate) fn named(key: &str) -> Self {
        Self {
            key: key.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MouseAction {
    Press,
    Release,
    Motion,
}

/// A mouse event for an application that tracks the mouse. Positions are
/// pixels from the grid's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MouseInput {
    pub(crate) action: MouseAction,
    pub(crate) button: Option<MouseButton>,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) control: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
}

/// A selection gesture, in viewport cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectOp {
    /// A press: 1 anchors a drag, 2 selects the word, 3 the line.
    Press {
        x: u16,
        y: u16,
        clicks: usize,
    },
    /// The pointer moved with the button down.
    Drag {
        x: u16,
        y: u16,
    },
    All,
    Clear,
}

/// What feeding bytes asks the owner to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// The terminal's reply to a query: write it to the pty.
    Write(Vec<u8>),
    Bell,
}

/// How a [`Core`] treats its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A pty's terminal.
    Terminal,
    /// A process console: a line feed returns the carriage, and there is no
    /// cursor.
    Console,
}

/// Scrollback kept per terminal (`Options::max_scrollback`, in bytes).
const MAX_SCROLLBACK_BYTES: usize = 32 * 1024 * 1024;

pub(crate) struct Core {
    // Dropped before the terminal it points into.
    anchor: Option<TrackedGridRef>,
    render: RenderState,
    row_iter: RowIterator,
    cell_iter: CellIterator,
    key_encoder: key::Encoder,
    mouse_encoder: mouse::Encoder,
    terminal: Terminal,
    kind: Kind,
    cursor_visible: bool,
    cell_size: (u32, u32),
    title: Arc<str>,
    pwd: Arc<str>,
}

impl Core {
    pub(crate) fn new(cols: u16, rows: u16, colors: &Colors, kind: Kind) -> Result<Self> {
        let terminal = Terminal::new(Options {
            cols: cols.max(1),
            rows: rows.max(1),
            max_scrollback: MAX_SCROLLBACK_BYTES,
        })
        .context("creating the terminal")?;
        let mut core = Self {
            anchor: None,
            render: RenderState::new()?,
            row_iter: RowIterator::new()?,
            cell_iter: CellIterator::new()?,
            key_encoder: key::Encoder::new()?,
            mouse_encoder: mouse::Encoder::new()?,
            terminal,
            kind,
            cursor_visible: kind == Kind::Terminal,
            cell_size: (8, 16),
            title: Arc::from(""),
            pwd: Arc::from(""),
        };
        core.terminal
            .set_clipboard_write_policy(ClipboardWritePolicy::Deny);
        core.set_colors(colors);
        core.apply_kind();
        Ok(core)
    }

    fn apply_kind(&mut self) {
        if self.kind == Kind::Console {
            let _ = self.terminal.set_mode(Mode::LINEFEED, true);
        }
    }

    /// Shows or hides the cursor of a console.
    pub(crate) fn set_cursor_visible(&mut self, visible: bool) {
        self.cursor_visible = visible;
    }

    pub(crate) fn set_colors(&mut self, colors: &Colors) {
        let mut palette = Palette::default();
        for (ix, color) in colors.ansi.iter().enumerate() {
            palette.0[ix] = (*color).into();
        }
        let _ = self.terminal.set_default_color_palette(Some(palette));
        let _ = self
            .terminal
            .set_default_fg_color(Some(colors.foreground.into()));
        let _ = self
            .terminal
            .set_default_bg_color(Some(colors.background.into()));
        let _ = self
            .terminal
            .set_default_cursor_color(Some(colors.cursor.into()));
    }

    /// Parses output. Returns the terminal's replies and bells.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<Effect> {
        self.terminal.vt_write(bytes);
        let mut effects = Vec::new();
        let mut title = None;
        let mut pwd = None;
        for event in self.terminal.events() {
            match event {
                Event::PtyWrite(bytes) => effects.push(Effect::Write(bytes)),
                Event::Bell => effects.push(Effect::Bell),
                Event::TitleChanged(text) => title = Some(text),
                Event::PwdChanged(url) => pwd = Some(url),
                _ => {}
            }
        }
        if let Some(title) = title {
            self.title = Arc::from(title);
        }
        if let Some(url) = pwd {
            self.pwd = Arc::from(pwd_path(&url));
        }
        effects
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16, cell_width: u32, cell_height: u32) {
        self.cell_size = (cell_width.max(1), cell_height.max(1));
        if let Err(error) =
            self.terminal
                .resize(cols.max(1), rows.max(1), self.cell_size.0, self.cell_size.1)
        {
            log::warn!("terminal resize failed: {error}");
        }
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        (
            self.terminal.cols().unwrap_or(1),
            self.terminal.rows().unwrap_or(1),
        )
    }

    /// Erases the screen and the scrollback.
    pub(crate) fn clear(&mut self) {
        self.anchor = None;
        self.terminal.reset();
        self.apply_kind();
    }

    pub(crate) fn scroll(&mut self, scroll: ScrollViewport) {
        self.terminal.scroll_viewport(scroll);
    }

    /// Whether the viewport shows the live screen (the bottom).
    pub(crate) fn is_at_bottom(&self) -> bool {
        self.terminal.scrollbar().map_or(true, |scrollbar| {
            scrollbar.offset + scrollbar.len >= scrollbar.total
        })
    }

    fn mode(&self, mode: Mode) -> bool {
        self.terminal.mode(mode).unwrap_or(false)
    }

    /// The bytes a key press sends; empty when it sends nothing.
    pub(crate) fn encode_key(&mut self, input: &KeyInput) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        let Ok(mut event) = key::Event::new() else {
            return out;
        };
        let mut mods = key::Mods::empty();
        mods.set(key::Mods::CTRL, input.control);
        mods.set(key::Mods::ALT, input.alt);
        mods.set(key::Mods::SHIFT, input.shift);
        mods.set(key::Mods::SUPER, input.platform);
        let key = key_from_name(&input.key);
        event
            .set_action(key::Action::Press)
            .set_key(key)
            .set_mods(mods);
        let mut chars = input.key.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ if input.key == "space" => Some(' '),
            _ => None,
        };
        if let Some(c) = single {
            event.set_unshifted_codepoint(c);
        }
        // The text the key types. Control characters are the encoder's job.
        let text = input
            .text
            .clone()
            .filter(|text| !text.chars().any(char::is_control))
            .or_else(|| {
                // With Alt held the platform reports no text; the encoder
                // prefixes the key's own character with ESC.
                (input.alt && !input.control)
                    .then_some(single)
                    .flatten()
                    .map(|c| {
                        if input.shift {
                            c.to_uppercase().collect()
                        } else {
                            c.to_string()
                        }
                    })
            });
        if let Some(text) = text {
            let shifted = single.is_some_and(|c| !text.starts_with(c));
            if input.shift && shifted {
                event.set_consumed_mods(key::Mods::SHIFT);
            }
            event.set_utf8(Some(text));
        }
        self.key_encoder.set_options_from_terminal(&self.terminal);
        if let Err(error) = self.key_encoder.encode_to_vec(&event, &mut out) {
            log::debug!("key encoding failed: {error}");
        }
        out
    }

    /// The bytes of a paste, bracketed when the application asked for it.
    pub(crate) fn encode_paste(&self, text: &str) -> Vec<u8> {
        let bracketed = self.mode(Mode::BRACKETED_PASTE);
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 16];
        match paste::encode(&mut data, bracketed, &mut out) {
            Ok(len) => out.truncate(len),
            Err(ghostty_vt::Error::OutOfSpace { required }) => {
                out = vec![0u8; required];
                let mut data = text.as_bytes().to_vec();
                let len = paste::encode(&mut data, bracketed, &mut out).unwrap_or(0);
                out.truncate(len);
            }
            Err(_) => out.clear(),
        }
        out
    }

    /// The focus report, when the application asked for them (mode 1004).
    pub(crate) fn encode_focus(&self, gained: bool) -> Vec<u8> {
        if !self.mode(Mode::FOCUS_EVENT) {
            return Vec::new();
        }
        let event = if gained {
            focus::Event::Gained
        } else {
            focus::Event::Lost
        };
        let mut buf = [0u8; 8];
        event
            .encode(&mut buf)
            .map(|len| buf[..len].to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn is_mouse_tracking(&self) -> bool {
        self.terminal.is_mouse_tracking().unwrap_or(false)
    }

    fn is_alternate_screen(&self) -> bool {
        matches!(self.terminal.active_screen(), Ok(Screen::Alternate))
    }

    /// The report of a mouse event; empty when the tracking mode does not
    /// report it.
    pub(crate) fn encode_mouse(&mut self, input: &MouseInput) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        let Ok(mut event) = mouse::Event::new() else {
            return out;
        };
        let mut mods = key::Mods::empty();
        mods.set(key::Mods::CTRL, input.control);
        mods.set(key::Mods::ALT, input.alt);
        mods.set(key::Mods::SHIFT, input.shift);
        event
            .set_action(match input.action {
                MouseAction::Press => mouse::Action::Press,
                MouseAction::Release => mouse::Action::Release,
                MouseAction::Motion => mouse::Action::Motion,
            })
            .set_button(input.button.map(|button| match button {
                MouseButton::Left => mouse::Button::Left,
                MouseButton::Middle => mouse::Button::Middle,
                MouseButton::Right => mouse::Button::Right,
                MouseButton::WheelUp => mouse::Button::Four,
                MouseButton::WheelDown => mouse::Button::Five,
            }))
            .set_mods(mods)
            .set_position(mouse::Position {
                x: input.x,
                y: input.y,
            });
        let (cols, rows) = self.size();
        self.mouse_encoder
            .set_options_from_terminal(&self.terminal)
            .set_size(mouse::EncoderSize {
                screen_width: u32::from(cols) * self.cell_size.0,
                screen_height: u32::from(rows) * self.cell_size.1,
                cell_width: self.cell_size.0,
                cell_height: self.cell_size.1,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            });
        if let Err(error) = self.mouse_encoder.encode_to_vec(&event, &mut out) {
            log::debug!("mouse encoding failed: {error}");
        }
        out
    }

    /// What the wheel does outside mouse tracking: on the alternate screen
    /// it sends arrow keys (xterm's alternate scroll), elsewhere it scrolls
    /// the scrollback. Returns the bytes to send.
    pub(crate) fn wheel(&mut self, lines: isize) -> Vec<u8> {
        if lines == 0 {
            return Vec::new();
        }
        if self.is_alternate_screen() {
            let key = if lines < 0 { "up" } else { "down" };
            let one = self.encode_key(&KeyInput {
                key: key.into(),
                ..KeyInput::default()
            });
            return one.repeat(lines.unsigned_abs());
        }
        self.scroll(ScrollViewport::Delta(lines));
        Vec::new()
    }

    pub(crate) fn select(&mut self, op: SelectOp) {
        if let Err(error) = self.try_select(op) {
            log::debug!("selection failed: {error}");
        }
    }

    fn try_select(&mut self, op: SelectOp) -> Result<()> {
        let (cols, rows) = self.size();
        let point = |x: u16, y: u16| {
            Point::Viewport(PointCoordinate {
                x: x.min(cols.saturating_sub(1)),
                y: u32::from(y.min(rows.saturating_sub(1))),
            })
        };
        match op {
            SelectOp::Clear => {
                self.anchor = None;
                self.terminal.set_selection(None)?;
            }
            SelectOp::All => {
                self.anchor = None;
                let selection = self.terminal.select_all()?;
                self.terminal.set_selection(selection.as_ref())?;
            }
            SelectOp::Press { x, y, clicks } => {
                let at = point(x, y);
                self.anchor = None;
                match clicks {
                    0 | 1 => {
                        self.terminal.set_selection(None)?;
                        self.anchor = Some(self.terminal.track_grid_ref(at)?);
                    }
                    2 => {
                        let grid_ref = self.terminal.grid_ref(at)?;
                        let selection = self
                            .terminal
                            .select_word(SelectWordOptions::new(grid_ref))?;
                        self.terminal.set_selection(selection.as_ref())?;
                    }
                    _ => {
                        let grid_ref = self.terminal.grid_ref(at)?;
                        let selection = self
                            .terminal
                            .select_line(SelectLineOptions::new(grid_ref))?;
                        self.terminal.set_selection(selection.as_ref())?;
                    }
                }
            }
            SelectOp::Drag { x, y } => {
                let Some(anchor) = &self.anchor else {
                    return Ok(());
                };
                let Some(start) = anchor.snapshot(&self.terminal)? else {
                    return Ok(());
                };
                let end = self.terminal.grid_ref(point(x, y))?;
                let selection = Selection::new(start, end, false);
                self.terminal.set_selection(Some(&selection))?;
            }
        }
        Ok(())
    }

    /// The selected text, soft wraps joined and trailing blanks trimmed.
    pub(crate) fn selection_text(&self) -> Option<String> {
        let bytes = self
            .terminal
            .format_selection_alloc(FormatOptions::new().with_unwrap(true).with_trim(true))
            .ok()??;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (!text.is_empty()).then_some(text)
    }

    /// Renders the viewport.
    pub(crate) fn snapshot(&mut self) -> Result<Snapshot> {
        let has_selection = self.terminal.selection().is_ok_and(|s| s.is_some());
        let scrollbar = self.terminal.scrollbar().ok();
        let mouse_tracking = self.is_mouse_tracking();
        let alternate_screen = self.is_alternate_screen();
        let at_prompt = self.terminal.is_cursor_at_prompt().unwrap_or(false);

        let snapshot = self.render.update(&self.terminal)?;
        let colors = snapshot.colors()?;
        let cursor = snapshot.cursor()?;
        let cols = snapshot.cols()?;
        let rows = snapshot.rows()?;
        let foreground = Rgb::from(colors.foreground);
        let background = Rgb::from(colors.background);
        let mut lines = Vec::with_capacity(usize::from(rows));
        let mut text = String::new();
        let mut linked: Vec<(u16, u16)> = Vec::new();
        {
            let mut row_iteration = self.row_iter.update(&snapshot)?;
            while let Some(row) = row_iteration.next() {
                let mut line = Vec::with_capacity(usize::from(cols));
                let mut cells = self.cell_iter.update(row)?;
                while let Some(cell) = cells.next() {
                    let raw = cell.raw_cell()?;
                    let wide = raw.wide().unwrap_or(CellWide::Narrow);
                    let mut bits = 0;
                    let mut fg = foreground;
                    let mut bg = None;
                    if cell.has_styling()? || raw.has_styling().unwrap_or(false) {
                        let style = cell.style()?;
                        fg = cell.fg_color()?.map_or(foreground, Rgb::from);
                        bg = cell.bg_color()?.map(Rgb::from);
                        let set = |bits: &mut u16, on: bool, flag: u16| {
                            if on {
                                *bits |= flag;
                            }
                        };
                        set(&mut bits, style.bold, flags::BOLD);
                        set(&mut bits, style.italic, flags::ITALIC);
                        set(&mut bits, style.faint, flags::FAINT);
                        set(
                            &mut bits,
                            style.underline != Underline::None,
                            flags::UNDERLINE,
                        );
                        set(&mut bits, style.strikethrough, flags::STRIKE);
                        if style.inverse {
                            bits |= flags::INVERSE;
                            let old_fg = fg;
                            fg = bg.unwrap_or(background);
                            bg = Some(old_fg);
                        }
                        if style.invisible {
                            fg = bg.unwrap_or(background);
                        }
                    }
                    match wide {
                        CellWide::Wide => bits |= flags::WIDE,
                        CellWide::SpacerTail | CellWide::SpacerHead => bits |= flags::SPACER,
                        _ => {}
                    }
                    if cell.is_selected()? {
                        bits |= flags::SELECTED;
                    }
                    if raw.has_hyperlink().unwrap_or(false) {
                        bits |= flags::HYPERLINK;
                        linked.push((line.len() as u16, lines.len() as u16));
                    }
                    text.clear();
                    if raw.has_text().unwrap_or(false) {
                        cell.graphemes_utf8(&mut text)?;
                    }
                    let mut chars = text.chars();
                    let cell_text = match (chars.next(), chars.next()) {
                        (None, _) => CellText::Empty,
                        (Some(c), None) => CellText::Char(c),
                        _ => CellText::Cluster(text.as_str().into()),
                    };
                    line.push(Cell {
                        text: cell_text,
                        fg,
                        bg,
                        flags: bits,
                    });
                }
                lines.push(line);
            }
        }
        let hyperlinks = self.hyperlinks(&linked);
        let cursor_state = cursor
            .viewport
            .filter(|_| cursor.visible && self.cursor_visible)
            .map(|at| CursorState {
                x: at.x,
                y: at.y,
                shape: match cursor.visual_style {
                    CursorVisualStyle::Bar => CursorShape::Bar,
                    CursorVisualStyle::Underline => CursorShape::Underline,
                    _ => CursorShape::Block,
                },
            });
        Ok(Snapshot {
            cols,
            rows,
            lines,
            cursor: cursor_state,
            foreground,
            background,
            cursor_color: colors.cursor.map_or(foreground, Rgb::from),
            total_rows: scrollbar.map_or(u64::from(rows), |s| s.total),
            scroll_offset: scrollbar.map_or(0, |s| s.offset),
            title: self.title.clone(),
            pwd: self.pwd.clone(),
            mouse_tracking,
            alternate_screen,
            at_prompt,
            has_selection,
            hyperlinks,
        })
    }

    /// The URIs of the hyperlinked viewport cells `cells` (column, row, in
    /// order), joined into runs.
    fn hyperlinks(&self, cells: &[(u16, u16)]) -> Vec<Hyperlink> {
        let mut links: Vec<Hyperlink> = Vec::new();
        let mut buffer = vec![0u8; 256];
        for &(x, y) in cells {
            let point = Point::Viewport(PointCoordinate { x, y: u32::from(y) });
            let Ok(grid_ref) = self.terminal.grid_ref(point) else {
                continue;
            };
            let len = match grid_ref.hyperlink_uri(&mut buffer) {
                Ok(len) => len,
                Err(ghostty_vt::Error::OutOfSpace { required }) => {
                    buffer.resize(required, 0);
                    grid_ref.hyperlink_uri(&mut buffer).unwrap_or(0)
                }
                Err(_) => 0,
            };
            if len == 0 {
                continue;
            }
            let uri = String::from_utf8_lossy(&buffer[..len]);
            match links.last_mut() {
                Some(last) if last.row == y && last.columns.end == x && *last.uri == *uri => {
                    last.columns.end = x + 1;
                }
                _ => links.push(Hyperlink {
                    row: y,
                    columns: x..x + 1,
                    uri: uri.into(),
                }),
            }
        }
        links
    }
}

/// The path of an OSC 7 `file://host/path` URL, percent-decoded.
fn pwd_path(url: &str) -> String {
    let rest = url
        .strip_prefix("file://")
        .or_else(|| url.strip_prefix("kitty-shell-cwd://"))
        .unwrap_or(url);
    let path = match rest.find('/') {
        Some(slash) if !rest.starts_with('/') => &rest[slash..],
        _ => rest,
    };
    percent_decode(path)
}

/// `text` with its `%XX` escapes decoded.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        if bytes[ix] == b'%'
            && let Some(byte) = text
                .get(ix + 1..ix + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            ix += 3;
        } else {
            out.push(bytes[ix]);
            ix += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The libghostty key of a GPUI key name.
fn key_from_name(name: &str) -> key::Key {
    use key::Key;
    match name {
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "space" | " " => Key::Space,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "-" => Key::Minus,
        "=" => Key::Equal,
        "[" => Key::BracketLeft,
        "]" => Key::BracketRight,
        "\\" => Key::Backslash,
        ";" => Key::Semicolon,
        "'" => Key::Quote,
        "," => Key::Comma,
        "." => Key::Period,
        "/" => Key::Slash,
        "`" => Key::Backquote,
        _ => {
            if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<i32>().ok())
                && (1..=25).contains(&number)
            {
                return Key::try_from(Key::F1 as i32 + number - 1).unwrap_or(Key::Unidentified);
            }
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => {
                    let offset = c.to_ascii_lowercase() as i32 - 'a' as i32;
                    Key::try_from(Key::A as i32 + offset).unwrap_or(Key::Unidentified)
                }
                (Some(c), None) if c.is_ascii_digit() => {
                    let offset = c as i32 - '0' as i32;
                    Key::try_from(Key::Digit0 as i32 + offset).unwrap_or(Key::Unidentified)
                }
                _ => Key::Unidentified,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(cols: u16, rows: u16) -> Core {
        Core::new(cols, rows, &Colors::test(), Kind::Terminal).unwrap()
    }

    #[test]
    fn output_becomes_styled_cells() {
        let mut core = core(20, 3);
        core.feed(b"hi \x1b[1;31mred\x1b[0m \x1b[4;3mul\x1b[0m \x1b[7mrv\x1b[0m\r\nnext");
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.text(), "hi red ul rv\nnext\n\n");
        let line = &snapshot.lines[0];
        let colors = Colors::test();
        assert_eq!(line[0].text, CellText::Char('h'));
        assert_eq!(line[0].fg, colors.foreground);
        assert_eq!(line[0].bg, None);
        // SGR 31 resolves through the palette the theme supplied.
        assert_eq!(line[3].fg, colors.ansi[1]);
        assert!(line[3].has(flags::BOLD));
        assert!(line[7].has(flags::UNDERLINE) && line[7].has(flags::ITALIC));
        // Inverse swaps the colors.
        assert!(line[10].has(flags::INVERSE));
        assert_eq!(line[10].fg, colors.background);
        assert_eq!(line[10].bg, Some(colors.foreground));
        assert_eq!(
            snapshot.cursor,
            Some(CursorState {
                x: 4,
                y: 1,
                shape: CursorShape::Block
            })
        );
    }

    #[test]
    fn truecolor_and_wide_characters() {
        let mut core = core(10, 2);
        core.feed("\x1b[38;2;1;2;3;48;2;4;5;6mx\x1b[0m你".as_bytes());
        let snapshot = core.snapshot().unwrap();
        let line = &snapshot.lines[0];
        assert_eq!(line[0].fg, Rgb(1, 2, 3));
        assert_eq!(line[0].bg, Some(Rgb(4, 5, 6)));
        assert!(line[1].has(flags::WIDE));
        assert!(line[2].has(flags::SPACER));
        assert_eq!(snapshot.text(), "x你\n\n");
    }

    #[test]
    fn keys_encode_as_a_terminal_expects() {
        let mut core = core(20, 3);
        assert_eq!(core.encode_key(&KeyInput::named("enter")), b"\r");
        assert_eq!(
            core.encode_key(&KeyInput {
                control: true,
                ..KeyInput::named("c")
            }),
            b"\x03"
        );
        assert_eq!(core.encode_key(&KeyInput::named("up")), b"\x1b[A");
        assert_eq!(core.encode_key(&KeyInput::named("left")), b"\x1b[D");
        assert_eq!(
            core.encode_key(&KeyInput {
                alt: true,
                ..KeyInput::named("f")
            }),
            b"\x1bf"
        );
        assert_eq!(
            core.encode_key(&KeyInput {
                text: Some("a".into()),
                ..KeyInput::named("a")
            }),
            b"a"
        );
        assert_eq!(
            core.encode_key(&KeyInput {
                shift: true,
                text: Some("A".into()),
                ..KeyInput::named("a")
            }),
            b"A"
        );
        assert_eq!(core.encode_key(&KeyInput::named("backspace")), b"\x7f");
        assert_eq!(core.encode_key(&KeyInput::named("escape")), b"\x1b");
        assert_eq!(core.encode_key(&KeyInput::named("tab")), b"\t");
        // Application cursor keys (DECCKM) change the arrows.
        core.feed(b"\x1b[?1h");
        assert_eq!(core.encode_key(&KeyInput::named("up")), b"\x1bOA");
    }

    #[test]
    fn kitty_keyboard_protocol_is_honored() {
        let mut core = core(20, 3);
        // Push "disambiguate escape codes".
        core.feed(b"\x1b[>1u");
        assert_eq!(core.encode_key(&KeyInput::named("escape")), b"\x1b[27u");
        assert_eq!(
            core.encode_key(&KeyInput {
                control: true,
                ..KeyInput::named("c")
            }),
            b"\x1b[99;5u"
        );
    }

    #[test]
    fn resize_reflows_wrapped_lines() {
        let mut core = core(10, 4);
        core.feed(b"0123456789abcdef");
        assert_eq!(core.snapshot().unwrap().text(), "0123456789\nabcdef\n\n\n");
        core.resize(20, 4, 8, 16);
        let snapshot = core.snapshot().unwrap();
        assert_eq!((snapshot.cols, snapshot.rows), (20, 4));
        assert_eq!(snapshot.text(), "0123456789abcdef\n\n\n\n");
        core.resize(8, 4, 8, 16);
        assert_eq!(core.snapshot().unwrap().text(), "01234567\n89abcdef\n\n\n");
    }

    #[test]
    fn selection_text_and_marks() {
        let mut core = core(10, 4);
        core.feed(b"hello world, wrapped\r\nsecond");
        // Drag from the "w" of "world" to the end of "wrapped" on row 1.
        core.select(SelectOp::Press {
            x: 6,
            y: 0,
            clicks: 1,
        });
        assert_eq!(core.selection_text(), None);
        core.select(SelectOp::Drag { x: 9, y: 1 });
        // The soft wrap is joined.
        assert_eq!(core.selection_text().as_deref(), Some("world, wrapped"));
        let snapshot = core.snapshot().unwrap();
        assert!(snapshot.has_selection);
        assert!(!snapshot.lines[0][5].has(flags::SELECTED));
        assert!(snapshot.lines[0][6].has(flags::SELECTED));
        assert!(snapshot.lines[1][9].has(flags::SELECTED));

        // A double click selects the word, a triple click the line.
        core.select(SelectOp::Press {
            x: 1,
            y: 0,
            clicks: 2,
        });
        assert_eq!(core.selection_text().as_deref(), Some("hello"));
        core.select(SelectOp::Press {
            x: 1,
            y: 2,
            clicks: 3,
        });
        assert_eq!(core.selection_text().as_deref(), Some("second"));
        core.select(SelectOp::Clear);
        assert_eq!(core.selection_text(), None);
        assert!(!core.snapshot().unwrap().has_selection);
    }

    #[test]
    fn title_pwd_bell_and_replies() {
        let mut core = core(20, 3);
        let effects = core.feed(b"\x1b]0;vim main.rs\x07\x1b]7;file://host/home/a%20b\x07\x07");
        assert_eq!(effects, [Effect::Bell]);
        let snapshot = core.snapshot().unwrap();
        assert_eq!(&*snapshot.title, "vim main.rs");
        assert_eq!(&*snapshot.pwd, "/home/a b");
        // A device status report is answered through the pty.
        let effects = core.feed(b"\x1b[6n");
        assert_eq!(effects, [Effect::Write(b"\x1b[1;1R".to_vec())]);
    }

    #[test]
    fn paste_focus_and_mouse_follow_the_modes() {
        let mut core = core(20, 3);
        assert_eq!(core.encode_paste("a\nb"), b"a\rb");
        assert!(core.encode_focus(true).is_empty());
        assert!(!core.is_mouse_tracking());
        core.feed(b"\x1b[?2004h\x1b[?1004h\x1b[?1000h\x1b[?1006h");
        assert_eq!(core.encode_paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
        assert_eq!(core.encode_focus(true), b"\x1b[I");
        assert_eq!(core.encode_focus(false), b"\x1b[O");
        assert!(core.is_mouse_tracking());
        core.resize(20, 3, 8, 16);
        let press = core.encode_mouse(&MouseInput {
            action: MouseAction::Press,
            button: Some(MouseButton::Left),
            x: 17.,
            y: 33.,
            control: false,
            alt: false,
            shift: false,
        });
        assert_eq!(press, b"\x1b[<0;3;3M");
    }

    #[test]
    fn scrollback_and_the_wheel() {
        let mut core = core(10, 3);
        for line in 0..10 {
            core.feed(format!("line{line}\r\n").as_bytes());
        }
        let bottom = core.snapshot().unwrap();
        assert_eq!(bottom.text(), "line8\nline9\n\n");
        assert_eq!(bottom.total_rows, 11);
        assert_eq!(bottom.scroll_offset, 8);
        assert!(core.is_at_bottom());
        assert!(core.wheel(-3).is_empty());
        let up = core.snapshot().unwrap();
        assert_eq!(up.text(), "line5\nline6\nline7\n");
        assert_eq!(up.cursor, None, "the cursor is below the viewport");
        assert!(!core.is_at_bottom());
        core.scroll(ScrollViewport::Bottom);
        assert!(core.is_at_bottom());
        // On the alternate screen the wheel sends arrows.
        core.feed(b"\x1b[?1049h");
        assert_eq!(core.wheel(2), b"\x1b[B\x1b[B");
    }

    #[test]
    fn console_line_feeds_return_the_carriage() {
        let mut core = Core::new(20, 3, &Colors::test(), Kind::Console).unwrap();
        core.feed(b"one\ntwo\n");
        let snapshot = core.snapshot().unwrap();
        assert_eq!(snapshot.text(), "one\ntwo\n\n");
        assert_eq!(snapshot.cursor, None);
        core.clear();
        core.feed(b"three\nfour");
        assert_eq!(core.snapshot().unwrap().text(), "three\nfour\n\n");
    }
}
