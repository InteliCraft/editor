//! [`TerminalView`]: one terminal grid, its engine, and its input.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use actions::{ActiveKeymap, Shortcut};
use futures::channel::oneshot;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, Global, IntoElement, Keystroke, Modifiers, Pixels, Point, Render, SharedString,
    Subscription, Task, TestSupportExt as _, UTF16Selection, WeakEntity, Window, div,
};
use ij_theme::ActiveIjTheme as _;

use crate::core::{
    Colors, KeyInput, Kind, MouseAction, MouseButton, MouseInput, Rgb, SelectOp, Snapshot,
};
use crate::element::TerminalElement;
use crate::engine::{Command, Engine, EngineEvent, Launch};
use crate::shell::TerminalOptions;

/// The key context of a focused terminal or console.
pub const TERMINAL_CONTEXT: &str = "Terminal";

/// What a [`TerminalView`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalEvent {
    /// The application title or the command state changed: the tab title
    /// may differ.
    TitleChanged,
    /// The process ended, with its exit code when it has one.
    Exited(Option<u32>),
    /// The terminal rang the bell.
    Bell,
    /// The New Tab shortcut was pressed in the terminal.
    NewTabRequested,
    /// The Close Tab shortcut was pressed in the terminal.
    CloseRequested,
}

/// The actions IntelliJ lets through to the IDE while the terminal has
/// focus (`TerminalEventDispatcher.ALLOWED_ACTION_IDS`, without `NextTab`
/// and `PreviousTab`, as on Linux and Windows); every other key goes to the
/// shell.
const ALLOWED_ACTION_IDS: &[&str] = &[
    "ActivateTerminalToolWindow",
    "ActivateProjectToolWindow",
    "ActivateFavoritesToolWindow",
    "ActivateBookmarksToolWindow",
    "ActivateFindToolWindow",
    "ActivateRunToolWindow",
    "ActivateDebugToolWindow",
    "ActivateProblemsViewToolWindow",
    "ActivateTODOToolWindow",
    "ActivateStructureToolWindow",
    "ActivateHierarchyToolWindow",
    "ActivateServicesToolWindow",
    "ActivateCommitToolWindow",
    "ActivateVersionControlToolWindow",
    "HideActiveWindow",
    "HideAllWindows",
    "NextWindow",
    "PreviousWindow",
    "NextProjectWindow",
    "PreviousProjectWindow",
    "ShowBookmarks",
    "ShowTypeBookmarks",
    "FindInPath",
    "GotoAction",
    "GotoFile",
    "GotoClass",
    "GotoSymbol",
    "Vcs.Push",
    "ShowSettings",
    "RecentFiles",
    "Switcher",
    "ResizeToolWindowLeft",
    "ResizeToolWindowRight",
    "ResizeToolWindowUp",
    "ResizeToolWindowDown",
    "MaximizeToolWindow",
    "ShowContent",
    "SearchEverywhere",
    "JumpToLastWindow",
    "QuickChangeLookAndFeel",
];

/// Whether `keystroke` is a single-stroke shortcut of `action` in the
/// active keymap.
fn is_shortcut_of(keystroke: &Keystroke, action: &str, cx: &App) -> bool {
    let Some(keymap) = ActiveKeymap::get(cx) else {
        return false;
    };
    keymap.shortcuts(action).iter().any(|shortcut| {
        let Shortcut::Keyboard(keyboard) = shortcut else {
            return false;
        };
        if keyboard.second().is_some() {
            return false;
        }
        keyboard.first().to_gpui().is_ok_and(|source| {
            Keystroke::parse_with_os(&source, gpui_kit::OperatingSystem::Linux).is_ok_and(|bound| {
                bound.key == keystroke.key && bound.modifiers == keystroke.modifiers
            })
        })
    })
}

/// The terminals of the application, for the keystroke interceptor.
#[derive(Default)]
struct Registry {
    views: Vec<WeakEntity<TerminalView>>,
    _interceptor: Option<Subscription>,
}

impl Global for Registry {}

/// Installs the keystroke interceptor that gives a focused terminal its
/// keys before the IDE keymap sees them. Idempotent; the views call it.
pub fn init(cx: &mut App) {
    if cx.has_global::<Registry>() {
        return;
    }
    let interceptor = cx.intercept_keystrokes(|event, window, cx| {
        let focused = cx
            .global::<Registry>()
            .views
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|view| view.read(cx).focus.is_focused(window));
        if let Some(view) = focused
            && view.update(cx, |view, cx| view.keystroke(&event.keystroke, window, cx))
        {
            cx.stop_propagation();
        }
    });
    cx.set_global(Registry {
        views: Vec::new(),
        _interceptor: Some(interceptor),
    });
}

/// The grid size the engine starts with, until the first layout.
const INITIAL_SIZE: (u16, u16) = (80, 24);

/// How long a layout waits for the engine of a process-less grid.
const SYNC_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

/// A [`TerminalView::when_screen_contains`] call: its test and its answer.
type Waiter = (Box<dyn Fn(&Snapshot) -> bool>, oneshot::Sender<()>);

/// The typed input of a console.
type InputHandler = Box<dyn Fn(&[u8], &mut App)>;

/// A terminal grid: an engine thread running libghostty-vt (and, for a
/// terminal, a shell on a pty), painted by a custom element.
///
/// ```no_run
/// use gpui_kit::{AppContext as _, Context, Entity, Window};
/// use terminal::{TerminalOptions, TerminalView};
///
/// fn open<T>(window: &mut Window, cx: &mut Context<T>) -> Entity<TerminalView> {
///     cx.new(|cx| TerminalView::new(TerminalOptions::new("/tmp"), window, cx))
/// }
/// ```
pub struct TerminalView {
    engine: Engine,
    kind: Kind,
    /// Whether a process runs on a pty; otherwise the grid shows what it
    /// is fed.
    has_process: bool,
    snapshot: Option<Arc<Snapshot>>,
    focus: FocusHandle,
    /// The grid size last sent to the engine.
    size: (u16, u16),
    cell: (u32, u32),
    colors: Option<Colors>,
    soft_wrap: bool,
    /// The IME's composition, drawn at the cursor.
    marked_text: Option<String>,
    selecting: bool,
    /// The button an application tracking the mouse saw pressed.
    reported_button: Option<MouseButton>,
    last_mouse_cell: Option<(u16, u16)>,
    scroll_remainder: f32,
    /// The shell marked a prompt at least once (OSC 133).
    seen_prompt: bool,
    exited: Option<Option<u32>>,
    input_handler: Option<InputHandler>,
    /// A console whose process is on a pty: typing goes to it as typed,
    /// and the pty echoes it; otherwise the console echoes and sends lines.
    raw_input: bool,
    /// A console's typed line, sent on Enter.
    line: String,
    waiters: Vec<Waiter>,
    _pump: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn rgb(color: ij_theme::IjColor) -> Rgb {
    let rgba = gpui_kit::Rgba::from(color);
    let channel = |value: f32| (value * 255.).round().clamp(0., 255.) as u8;
    Rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

/// The colors of a grid of `kind` in the active theme: a terminal has the
/// reworked terminal's ANSI palette, a console the console's.
pub(crate) fn theme_colors(kind: Kind, cx: &App) -> Colors {
    let tokens = cx.ij_tokens().terminal();
    let ansi = match kind {
        Kind::Terminal => tokens.block_ansi(),
        Kind::Console => tokens.ansi(),
    };
    Colors {
        foreground: rgb(tokens.foreground()),
        background: rgb(tokens.background()),
        cursor: rgb(tokens.cursor()),
        ansi: ansi.map(rgb),
    }
}

impl TerminalView {
    /// A terminal running the shell of `options` on a pty.
    pub fn new(options: TerminalOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spec = options.spec(cx);
        Self::with_kind(Kind::Terminal, Some(spec), window, cx)
    }

    /// A terminal without a process: it shows what [`Self::feed`] gives it.
    /// For fixtures and previews.
    pub fn detached(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_kind(Kind::Terminal, None, window, cx)
    }

    /// The grid of a [`ConsoleView`](crate::ConsoleView).
    pub(crate) fn console(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_kind(Kind::Console, None, window, cx)
    }

    fn with_kind(
        kind: Kind,
        spec: Option<process::Spec>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        init(cx);
        let has_process = spec.is_some();
        let colors = theme_colors(kind, cx);
        let engine = Engine::spawn(Launch {
            spec,
            kind,
            cols: INITIAL_SIZE.0,
            rows: INITIAL_SIZE.1,
            colors,
        });
        let events = engine.events();
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| this.on_engine_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus, window, |this, _, cx| {
                this.engine.send(Command::Focus(true));
                cx.notify();
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.engine.send(Command::Focus(false));
                this.marked_text = None;
                cx.notify();
            }),
        ];
        let weak = cx.weak_entity();
        let registry = cx.global_mut::<Registry>();
        registry.views.retain(|view| view.upgrade().is_some());
        registry.views.push(weak);
        Self {
            engine,
            kind,
            has_process,
            snapshot: None,
            focus,
            size: INITIAL_SIZE,
            cell: (0, 0),
            colors: Some(colors),
            soft_wrap: true,
            marked_text: None,
            selecting: false,
            reported_button: None,
            last_mouse_cell: None,
            scroll_remainder: 0.,
            seen_prompt: false,
            exited: None,
            input_handler: None,
            raw_input: false,
            line: String::new(),
            waiters: Vec::new(),
            _pump: pump,
            _subscriptions: subscriptions,
        }
    }

    /// Answers the [`Self::when_screen_contains`] calls `frame` satisfies.
    fn resolve_waiters(&mut self, frame: &Snapshot) {
        let (met, waiting) = std::mem::take(&mut self.waiters)
            .into_iter()
            .partition(|(done, _)| done(frame));
        self.waiters = waiting;
        for (_, found) in met {
            let _ = found.send(());
        }
    }

    fn on_engine_event(&mut self, event: EngineEvent, cx: &mut Context<Self>) {
        match event {
            EngineEvent::Frame => {
                let Some(frame) = self.engine.take_frame() else {
                    return;
                };
                let was_running = self.is_command_running();
                let old_title = self.snapshot.as_ref().map(|old| old.title.clone());
                self.seen_prompt |= frame.at_prompt;
                self.resolve_waiters(&frame);
                let title_changed = old_title.as_deref() != Some(&*frame.title);
                self.snapshot = Some(frame);
                if title_changed || was_running != self.is_command_running() {
                    cx.emit(TerminalEvent::TitleChanged);
                }
                cx.notify();
            }
            EngineEvent::Bell => cx.emit(TerminalEvent::Bell),
            EngineEvent::Exited(code) => {
                self.exited = Some(code);
                cx.emit(TerminalEvent::Exited(code));
                cx.notify();
            }
            EngineEvent::Copied(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    // State.

    /// The visible grid as text: a line per row, trailing blanks trimmed.
    pub fn screen_text(&self) -> String {
        self.snapshot
            .as_ref()
            .map(|snapshot| snapshot.text())
            .unwrap_or_default()
    }

    /// The title the application set (OSC 0/2), if any.
    pub fn application_title(&self) -> Option<SharedString> {
        self.snapshot
            .as_ref()
            .filter(|snapshot| !snapshot.title.is_empty())
            .map(|snapshot| SharedString::from(snapshot.title.to_string()))
    }

    /// The directory the shell reported (OSC 7), if any.
    pub fn working_directory(&self) -> Option<PathBuf> {
        self.snapshot
            .as_ref()
            .filter(|snapshot| !snapshot.pwd.is_empty())
            .map(|snapshot| PathBuf::from(&*snapshot.pwd))
    }

    /// Whether a command is running rather than the shell waiting at its
    /// prompt. A shell that never marks its prompt (no shell integration)
    /// counts as always running a command.
    pub fn is_command_running(&self) -> bool {
        match &self.snapshot {
            Some(snapshot) if self.seen_prompt => !snapshot.at_prompt,
            _ => true,
        }
    }

    /// The exit code, once the process ended: `Some(None)` when it has no
    /// code.
    pub fn exit_status(&self) -> Option<Option<u32>> {
        self.exited
    }

    /// Whether text is selected.
    pub fn has_selection(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.has_selection)
    }

    /// The grid size in cells: columns, rows.
    pub fn grid_size(&self) -> (u16, u16) {
        self.size
    }

    /// Resolves when the visible grid contains `needle`. For tests, which
    /// wait on it with a timeout.
    pub fn when_screen_contains(&mut self, needle: impl Into<String>) -> oneshot::Receiver<()> {
        let needle = needle.into();
        let (tx, rx) = oneshot::channel();
        let done = move |snapshot: &Snapshot| snapshot.text().contains(&needle);
        match &self.snapshot {
            Some(snapshot) if done(snapshot) => {
                let _ = tx.send(());
            }
            _ => self.waiters.push((Box::new(done), tx)),
        }
        rx
    }

    pub(crate) fn kind(&self) -> Kind {
        self.kind
    }

    pub(crate) fn snapshot(&self) -> Option<&Arc<Snapshot>> {
        self.snapshot.as_ref()
    }

    pub(crate) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn marked_text(&self) -> Option<&str> {
        self.marked_text.as_deref()
    }

    pub(crate) fn soft_wrap(&self) -> bool {
        self.soft_wrap
    }

    // Commands.

    /// Parses `bytes` as output, as if the process printed them.
    pub fn feed(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.engine.send(Command::Feed(bytes.to_vec()));
        }
    }

    /// Sends `bytes` to the process as typed input.
    pub fn write(&self, bytes: &[u8]) {
        self.engine.send(Command::Write(bytes.to_vec()));
    }

    /// Erases the screen and the scrollback.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.line.clear();
        self.engine.send(Command::Clear);
        cx.notify();
    }

    /// Shows the end of the output, and follows it again.
    pub fn scroll_to_end(&self) {
        self.engine.send(Command::ScrollToEnd);
    }

    /// Whether the last rows are in view: nothing is below the viewport.
    pub fn is_at_end(&self) -> bool {
        self.snapshot.as_ref().is_none_or(|snapshot| {
            snapshot.scroll_offset + u64::from(snapshot.rows) >= snapshot.total_rows
        })
    }

    /// Copies the selection to the clipboard.
    pub fn copy(&self) {
        self.engine.send(Command::Copy);
    }

    /// Pastes the clipboard, bracketed when the application asked for it.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        match self.kind {
            Kind::Terminal => self.engine.send(Command::Paste(text)),
            Kind::Console => self.console_type(&text, cx),
        }
    }

    /// Selects everything, scrollback included.
    pub fn select_all(&self) {
        self.engine.send(Command::Select(SelectOp::All));
    }

    pub(crate) fn set_soft_wrap(&mut self, soft_wrap: bool, cx: &mut Context<Self>) {
        if self.soft_wrap != soft_wrap {
            self.soft_wrap = soft_wrap;
            cx.notify();
        }
    }

    pub(crate) fn set_cursor_visible(&self, visible: bool) {
        self.engine.send(Command::CursorVisible(visible));
    }

    /// Where a console's typing goes. `raw`: as typed, for a process on a
    /// pty, which echoes it; otherwise echoed here and sent a line at a time.
    pub(crate) fn set_input_handler(&mut self, handler: Option<InputHandler>, raw: bool) {
        self.set_cursor_visible(handler.is_some());
        self.input_handler = handler;
        self.raw_input = raw;
        self.line.clear();
    }

    /// Called by the element each frame: the grid that fits and the theme's
    /// colors. Tells the engine what changed.
    pub(crate) fn layout(&mut self, cols: u16, rows: u16, cell: (u32, u32), colors: Colors) {
        let resized = self.size != (cols, rows) || self.cell != cell;
        if resized {
            self.size = (cols, rows);
            self.cell = cell;
            self.engine.send(Command::Resize {
                cols,
                rows,
                cell_width: cell.0,
                cell_height: cell.1,
            });
        }
        if self.colors != Some(colors) {
            self.colors = Some(colors);
            self.engine.send(Command::Colors(colors));
        }
        // Without a process the grid is a function of what was fed: wait
        // for the reflowed frame, so the frame being painted shows it. A
        // shell redraws on its own time; its frame arrives when it does.
        if resized && !self.has_process {
            self.sync_frame();
        }
    }

    /// Waits, briefly, until the engine has rendered everything sent so
    /// far, and takes that frame.
    fn sync_frame(&mut self) {
        let (done, wait) = std::sync::mpsc::channel();
        self.engine.send(Command::Flush(done));
        if wait.recv_timeout(SYNC_FRAME_TIMEOUT).is_ok()
            && let Some(frame) = self.engine.take_frame()
        {
            self.seen_prompt |= frame.at_prompt;
            self.resolve_waiters(&frame);
            self.snapshot = Some(frame);
        }
    }

    // Keys.

    /// A key press while focused. Returns whether the terminal took it;
    /// otherwise the IDE keymap handles it.
    fn keystroke(
        &mut self,
        keystroke: &Keystroke,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = keystroke.key.as_str();
        if matches!(
            key,
            "shift" | "control" | "alt" | "platform" | "function" | ""
        ) {
            return false;
        }
        let mods = keystroke.modifiers;
        let only = |control: bool, shift: bool| {
            mods.control == control && mods.shift == shift && !mods.alt && !mods.platform
        };
        // Copy: Ctrl+Shift+C always, and Ctrl+C / Ctrl+Insert over a
        // selection (`Terminal.CopySelectedText` in the XWin keymap).
        if only(true, true) && key == "c" {
            self.copy();
            return true;
        }
        if only(true, false) && matches!(key, "c" | "insert") && self.has_selection() {
            self.copy();
            self.engine.send(Command::Select(SelectOp::Clear));
            return true;
        }
        if self.kind == Kind::Console {
            return self.console_keystroke(keystroke, cx);
        }
        if (only(true, true) && key == "v") || (only(false, true) && key == "insert") {
            self.paste(cx);
            return true;
        }
        // `Terminal.NewTab`: Ctrl+Shift+T in `intellij.terminal.frontend.xml`.
        if only(true, true) && key == "t" {
            cx.emit(TerminalEvent::NewTabRequested);
            return true;
        }
        // `Terminal.CloseTab` uses the shortcut of `CloseContent`.
        if is_shortcut_of(keystroke, "CloseContent", cx) {
            cx.emit(TerminalEvent::CloseRequested);
            return true;
        }
        if only(false, true) && matches!(key, "pageup" | "pagedown") {
            let page = self.size.1.max(2) as isize - 1;
            self.engine
                .send(Command::Wheel(if key == "pageup" { -page } else { page }));
            return true;
        }
        if ALLOWED_ACTION_IDS
            .iter()
            .any(|action| is_shortcut_of(keystroke, action, cx))
        {
            return false;
        }
        if self.has_selection() {
            self.engine.send(Command::Select(SelectOp::Clear));
        }
        self.engine.send(Command::Key(key_input(keystroke)));
        true
    }

    /// A console takes plain typing when the process reads input; every
    /// shortcut stays the IDE's.
    fn console_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let mods = keystroke.modifiers;
        if self.input_handler.is_none() || mods.control || mods.alt || mods.platform {
            return false;
        }
        match keystroke.key.as_str() {
            "enter" => {
                self.console_type("\n", cx);
                true
            }
            // The pty's line discipline erases.
            "backspace" if self.raw_input => {
                if let Some(handler) = &self.input_handler {
                    handler(b"\x7f", cx);
                }
                true
            }
            "backspace" => {
                if self.line.pop().is_some() {
                    self.engine.send(Command::Feed(b"\x08 \x08".to_vec()));
                }
                true
            }
            _ => match typed_text(keystroke) {
                Some(text) => {
                    self.console_type(&text, cx);
                    true
                }
                None => false,
            },
        }
    }

    /// Echoes typed text in the user-input color and sends each completed
    /// line to the input handler, as `ConsoleViewImpl` does.
    fn console_type(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.input_handler.is_none() {
            return;
        }
        self.scroll_to_end();
        if self.raw_input {
            // Enter is a carriage return on a terminal.
            let bytes = text.replace('\n', "\r");
            if let Some(handler) = &self.input_handler {
                handler(bytes.as_bytes(), cx);
            }
            return;
        }
        let Rgb(r, g, b) = rgb(cx.ij_tokens().terminal().user_input());
        for piece in text.split_inclusive('\n') {
            let (typed, newline) = match piece.strip_suffix('\n') {
                Some(typed) => (typed.trim_end_matches('\r'), true),
                None => (piece, false),
            };
            if !typed.is_empty() {
                self.line.push_str(typed);
                let echo = format!("\x1b[3;38;2;{r};{g};{b}m{typed}\x1b[23;39m");
                self.engine.send(Command::Feed(echo.into_bytes()));
            }
            if newline {
                self.engine.send(Command::Feed(b"\n".to_vec()));
                let mut line = std::mem::take(&mut self.line);
                line.push('\n');
                if let Some(handler) = &self.input_handler {
                    handler(line.as_bytes(), cx);
                }
            }
        }
    }

    /// Committed text: from the IME, or typed where no key event carries it.
    fn commit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.marked_text = None;
        if text.is_empty() {
            return;
        }
        match self.kind {
            Kind::Terminal => self.engine.send(Command::Write(text.as_bytes().to_vec())),
            Kind::Console => self.console_type(text, cx),
        }
        cx.notify();
    }

    // Mouse. Cells are viewport cells; `at` is pixels from the grid's
    // top-left corner.

    fn reports_mouse(&self, modifiers: Modifiers) -> bool {
        // Shift keeps selection working in applications that track the
        // mouse, as in xterm.
        self.kind == Kind::Terminal
            && !modifiers.shift
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.mouse_tracking)
    }

    fn mouse_input(
        action: MouseAction,
        button: Option<MouseButton>,
        at: Point<Pixels>,
        modifiers: Modifiers,
    ) -> MouseInput {
        MouseInput {
            action,
            button,
            x: at.x.as_f32().max(0.),
            y: at.y.as_f32().max(0.),
            control: modifiers.control,
            alt: modifiers.alt,
            shift: modifiers.shift,
        }
    }

    pub(crate) fn mouse_down(
        &mut self,
        event: &gpui_kit::MouseDownEvent,
        cell: (u16, u16),
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (modifiers, clicks) = (event.modifiers, event.click_count);
        window.focus(&self.focus, cx);
        let button = match event.button {
            gpui_kit::MouseButton::Left => MouseButton::Left,
            gpui_kit::MouseButton::Middle => MouseButton::Middle,
            gpui_kit::MouseButton::Right => MouseButton::Right,
            _ => return,
        };
        if self.reports_mouse(modifiers) {
            self.reported_button = Some(button);
            self.last_mouse_cell = Some(cell);
            self.engine.send(Command::Mouse(Self::mouse_input(
                MouseAction::Press,
                Some(button),
                at,
                modifiers,
            )));
        } else if button == MouseButton::Left {
            self.selecting = true;
            self.engine.send(Command::Select(SelectOp::Press {
                x: cell.0,
                y: cell.1,
                clicks,
            }));
        }
    }

    pub(crate) fn mouse_move(&mut self, cell: (u16, u16), at: Point<Pixels>, modifiers: Modifiers) {
        if self.selecting {
            if self.last_mouse_cell != Some(cell) {
                self.last_mouse_cell = Some(cell);
                self.engine.send(Command::Select(SelectOp::Drag {
                    x: cell.0,
                    y: cell.1,
                }));
            }
        } else if self.reports_mouse(modifiers) && self.last_mouse_cell != Some(cell) {
            self.last_mouse_cell = Some(cell);
            self.engine.send(Command::Mouse(Self::mouse_input(
                MouseAction::Motion,
                self.reported_button,
                at,
                modifiers,
            )));
        }
    }

    pub(crate) fn mouse_up(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.selecting = false;
        self.last_mouse_cell = None;
        if let Some(button) = self.reported_button.take() {
            self.engine.send(Command::Mouse(Self::mouse_input(
                MouseAction::Release,
                Some(button),
                at,
                modifiers,
            )));
        }
    }

    /// The wheel: `lines` down (negative up), fractional for touchpads.
    pub(crate) fn scroll_wheel(&mut self, lines: f32, at: Point<Pixels>, modifiers: Modifiers) {
        self.scroll_remainder += lines;
        let whole = self.scroll_remainder.trunc();
        self.scroll_remainder -= whole;
        let whole = whole as isize;
        if whole == 0 {
            return;
        }
        if self.reports_mouse(modifiers) {
            let button = if whole < 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            for _ in 0..whole.unsigned_abs() {
                self.engine.send(Command::Mouse(Self::mouse_input(
                    MouseAction::Press,
                    Some(button),
                    at,
                    modifiers,
                )));
            }
        } else {
            self.engine.send(Command::Wheel(whole));
        }
    }
}

/// The text a key press types, when it types any.
fn typed_text(keystroke: &Keystroke) -> Option<String> {
    keystroke
        .key_char
        .clone()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

fn key_input(keystroke: &Keystroke) -> KeyInput {
    let mods = keystroke.modifiers;
    KeyInput {
        key: keystroke.key.clone(),
        // With Control held the key is a control code, not its text.
        text: typed_text(keystroke).filter(|_| !mods.control && !mods.platform),
        control: mods.control,
        alt: mods.alt,
        shift: mods.shift,
        platform: mods.platform,
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // An empty document with the caret at its start: the terminal owns
        // the text, the IME only composes into it.
        (self.kind == Kind::Terminal || self.input_handler.is_some()).then_some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_text
            .as_ref()
            .map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked_text.take().is_some() {
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = (!new_text.is_empty()).then(|| new_text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Where the IME's candidate window goes: the cursor cell.
        let metrics = crate::element::Metrics::resolve(self.kind, window, cx);
        let cursor = self.snapshot.as_ref()?.cursor?;
        Some(metrics.cell_bounds(element_bounds, cursor.x, cursor.y, 1))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("terminal")
            .test_support()
            .key_context(TERMINAL_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .child(TerminalElement::new(cx.entity()))
    }
}

/// A terminal view of any kind, for the tool window's tabs.
pub(crate) type TerminalHandle = Entity<TerminalView>;
