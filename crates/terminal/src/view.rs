//! [`TerminalView`]: one terminal grid, its engine, and its input.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use actions::{ActiveKeymap, Shortcut};
use futures::channel::oneshot;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, App, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Global, IntoElement, KeyBinding, Keystroke, Modifiers, Pixels, Point,
    Render, SharedString, Subscription, Task, TestSupportExt as _, UTF16Selection, WeakEntity,
    Window, div,
};
use ij_theme::ActiveIjTheme as _;

use crate::core::{
    Colors, KeyInput, Kind, MouseAction, MouseButton, MouseInput, Rgb, SelectOp, Snapshot,
};
use crate::element::TerminalElement;
use crate::engine::{Command, Engine, EngineEvent, Launch};
use crate::links::{Link, LinkTarget, link_at};
use crate::shell::TerminalOptions;
use crate::tool_window::{CloseTab, NewTab};

gpui_kit::actions!(
    terminal,
    [
        /// Copies the selection (`Terminal.CopySelectedText`).
        CopySelectedText,
        /// Pastes the clipboard (`Terminal.Paste`).
        Paste,
        /// Selects the whole buffer (`Terminal.SelectAll`).
        SelectAll,
        /// Erases the screen and the scrollback (`Terminal.ClearBuffer`).
        ClearBuffer,
        /// Scrolls a page up (`Terminal.PageUp`).
        PageUp,
        /// Scrolls a page down (`Terminal.PageDown`).
        PageDown,
        /// Scrolls a line up (`Terminal.LineUp`).
        LineUp,
        /// Scrolls a line down (`Terminal.LineDown`).
        LineDown,
    ]
);

/// An entry of the terminal's context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuEntry {
    Item {
        /// The IntelliJ action id.
        id: &'static str,
        label: &'static str,
        enabled: bool,
    },
    Separator,
}

/// The context menu of a terminal, `Terminal.ReworkedTerminalContextMenu`
/// in `intellij.terminal.frontend.xml`, in its order, without the actions
/// Intelicraft does not have (the hyperlink group, Find, Paste from
/// History). Copy needs a selection, as `TerminalCopyTextAction.update`.
pub(crate) fn context_menu_entries(has_selection: bool) -> Vec<MenuEntry> {
    let item = |id, label, enabled| MenuEntry::Item { id, label, enabled };
    vec![
        item("Terminal.NewTab", "New Tab", true),
        item("Terminal.CloseTab", "Close Tab", true),
        MenuEntry::Separator,
        item("Terminal.CopySelectedText", "Copy", has_selection),
        item("Terminal.Paste", "Paste", true),
        item("Terminal.SelectAll", "Select All", true),
        MenuEntry::Separator,
        item("Terminal.ClearBuffer", "Clear Terminal", true),
        item("Terminal.PageUp", "Page Up", true),
        item("Terminal.PageDown", "Page Down", true),
        MenuEntry::Separator,
        item("Terminal.LineUp", "Line Up", true),
        item("Terminal.LineDown", "Line Down", true),
    ]
}

/// The GPUI action of a context menu entry.
fn menu_action(id: &str) -> Option<Box<dyn Action>> {
    Some(match id {
        "Terminal.NewTab" => Box::new(NewTab),
        "Terminal.CloseTab" => Box::new(CloseTab),
        "Terminal.CopySelectedText" => Box::new(CopySelectedText),
        "Terminal.Paste" => Box::new(Paste),
        "Terminal.SelectAll" => Box::new(SelectAll),
        "Terminal.ClearBuffer" => Box::new(ClearBuffer),
        "Terminal.PageUp" => Box::new(PageUp),
        "Terminal.PageDown" => Box::new(PageDown),
        "Terminal.LineUp" => Box::new(LineUp),
        "Terminal.LineDown" => Box::new(LineDown),
        _ => return None,
    })
}

/// How often drag selection scrolls while the pointer is past an edge.
const AUTOSCROLL_PERIOD: Duration = Duration::from_millis(50);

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
    /// A file link was Ctrl+clicked: open the file, at a 1-based line and
    /// column when the link has them.
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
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
    // The shortcuts the context menu shows (`Default for XWin`). The
    // keystroke interceptor handles the keys themselves.
    let context = Some(TERMINAL_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-c", CopySelectedText, context),
        KeyBinding::new("ctrl-shift-v", Paste, context),
        KeyBinding::new("ctrl-shift-t", NewTab, context),
        KeyBinding::new("shift-pageup", PageUp, context),
        KeyBinding::new("shift-pagedown", PageDown, context),
        KeyBinding::new("ctrl-up", LineUp, context),
        KeyBinding::new("ctrl-down", LineDown, context),
    ]);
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
    /// Where relative paths in the output are resolved, until the shell
    /// reports its directory.
    cwd: Option<PathBuf>,
    /// The viewport cell under the pointer.
    pointer_cell: Option<(u16, u16)>,
    /// The link under the pointer while Ctrl is held.
    hovered_link: Option<Link>,
    /// The cursor's blink phase: shown, or hidden.
    blink_visible: bool,
    blink_epoch: u64,
    blink_task: Task<()>,
    /// The scroll bar thumb is dragged, grabbed this far below its top.
    thumb_grab: Option<f32>,
    /// Drag selection scrolls by this many lines per tick: the pointer is
    /// past an edge.
    autoscroll: Option<isize>,
    autoscroll_task: Task<()>,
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
        let cwd = spec.as_ref().and_then(|spec| spec.cwd.clone());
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
                this.restart_blink(cx);
                cx.notify();
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.engine.send(Command::Focus(false));
                this.marked_text = None;
                this.stop_blink();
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
            cwd,
            pointer_cell: None,
            hovered_link: None,
            blink_visible: true,
            blink_epoch: 0,
            blink_task: Task::ready(()),
            thumb_grab: None,
            autoscroll: None,
            autoscroll_task: Task::ready(()),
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
            EngineEvent::CopiedPrimary(text) => {
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                cx.write_to_primary(ClipboardItem::new_string(text));
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                let _ = text;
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

    /// Whether the cursor is in the shown phase of its blink.
    pub(crate) fn cursor_blink_visible(&self) -> bool {
        self.blink_visible
    }

    /// The link under the pointer while Ctrl is held: underlined.
    pub(crate) fn hovered_link(&self) -> Option<&Link> {
        self.hovered_link.as_ref()
    }

    /// Where the grid's relative paths resolve: the directory the shell
    /// reported, else the one it started in.
    fn link_base(&self) -> Option<PathBuf> {
        self.working_directory().or_else(|| self.cwd.clone())
    }

    /// The link at a viewport cell.
    pub(crate) fn link_at(&self, cell: (u16, u16)) -> Option<Link> {
        let snapshot = self.snapshot.as_ref()?;
        link_at(snapshot, cell.0, cell.1, self.link_base().as_deref())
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
        self.paste_text(text, cx);
    }

    /// Selects everything, scrollback included.
    pub fn select_all(&self) {
        self.engine.send(Command::Select(SelectOp::All));
    }

    /// Pastes the primary selection, as a middle click does on Linux
    /// (`Terminal.PasteSelection`).
    pub fn paste_primary(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.paste_text(text, cx);
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let _ = cx;
    }

    fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.restart_blink(cx);
        match self.kind {
            Kind::Terminal => self.engine.send(Command::Paste(text)),
            Kind::Console => self.console_type(&text, cx),
        }
    }

    /// Scrolls the viewport by `lines`, negative up.
    pub fn scroll_lines(&self, lines: isize) {
        if lines != 0 {
            self.engine.send(Command::ScrollLines(lines));
        }
    }

    /// Shows the buffer from `row`, counted from the top of the scrollback.
    pub(crate) fn scroll_to_row(&self, row: usize) {
        self.engine.send(Command::ScrollToRow(row));
    }

    /// A page: the rows on screen but one.
    fn page(&self) -> isize {
        self.size.1.max(2) as isize - 1
    }

    // The cursor's blink: `TerminalCursorPainter.paintBlinkingCursor`, at
    // the editor's caret blink period. Input restarts it shown.

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        if !self.blink_visible {
            self.blink_visible = true;
            cx.notify();
        }
        let period = cx.ij_tokens().code_editor().caret_blink_period_ms();
        if period <= 0 || self.kind != Kind::Terminal {
            self.blink_task = Task::ready(());
            return;
        }
        let period = Duration::from_millis(period as u64);
        let epoch = self.blink_epoch;
        self.blink_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(period).await;
                let toggled = this.update(cx, |this, cx| {
                    if this.blink_epoch != epoch {
                        return false;
                    }
                    this.blink_visible = !this.blink_visible;
                    cx.notify();
                    true
                });
                if !matches!(toggled, Ok(true)) {
                    break;
                }
            }
        });
    }

    fn stop_blink(&mut self) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self.blink_visible = true;
        self.blink_task = Task::ready(());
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
        self.restart_blink(cx);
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
            let page = self.page();
            self.engine
                .send(Command::Wheel(if key == "pageup" { -page } else { page }));
            return true;
        }
        // `Terminal.LineUp` and `Terminal.LineDown`: Ctrl+Up and Ctrl+Down.
        if only(true, false) && matches!(key, "up" | "down") {
            self.scroll_lines(if key == "up" { -1 } else { 1 });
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
        // Ctrl+click follows a link, whatever the application tracks.
        if button == MouseButton::Left
            && modifiers.control
            && !modifiers.shift
            && let Some(link) = self.link_at(cell)
        {
            self.open_link(link.target, cx);
            return;
        }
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
            self.last_mouse_cell = Some(cell);
            self.engine.send(Command::Select(SelectOp::Press {
                x: cell.0,
                y: cell.1,
                clicks,
            }));
        } else if button == MouseButton::Middle {
            self.paste_primary(cx);
        }
    }

    /// Opens a link's target: a URL in the browser, a file in the editor
    /// (through [`TerminalEvent::OpenFile`]).
    pub(crate) fn open_link(&mut self, target: LinkTarget, cx: &mut Context<Self>) {
        match target {
            LinkTarget::Url(url) => cx.open_url(&url),
            LinkTarget::File { path, line, column } => {
                cx.emit(TerminalEvent::OpenFile { path, line, column });
            }
        }
    }

    /// Underlines the link under the pointer while Ctrl is held.
    fn update_hovered_link(&mut self, control: bool, cx: &mut Context<Self>) {
        let link = self
            .pointer_cell
            .filter(|_| control && !self.selecting)
            .and_then(|cell| self.link_at(cell));
        if link != self.hovered_link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    /// Ctrl went down or up with the pointer still.
    pub(crate) fn modifiers_changed(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        self.update_hovered_link(modifiers.control, cx);
    }

    /// The pointer left the grid.
    pub(crate) fn pointer_left(&mut self, cx: &mut Context<Self>) {
        self.pointer_cell = None;
        self.update_hovered_link(false, cx);
    }

    pub(crate) fn mouse_move(
        &mut self,
        cell: (u16, u16),
        at: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        self.pointer_cell = Some(cell);
        self.update_hovered_link(modifiers.control, cx);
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
        if self.selecting {
            // X11's selection: what is selected can be middle-click pasted.
            self.engine.send(Command::CopyPrimary);
        }
        self.selecting = false;
        self.autoscroll = None;
        self.autoscroll_task = Task::ready(());
        self.thumb_grab = None;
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

    /// Whether a drag selection is in progress.
    pub(crate) fn is_selecting(&self) -> bool {
        self.selecting
    }

    /// While drag selecting with the pointer past the top (`lines` < 0) or
    /// bottom edge, scrolls that way and extends the selection to the edge
    /// row, as `JBTerminalPanel`'s selection autoscroll does; `None` stops.
    pub(crate) fn set_autoscroll(&mut self, lines: Option<isize>, cx: &mut Context<Self>) {
        if self.autoscroll == lines {
            return;
        }
        let running = self.autoscroll.is_some();
        self.autoscroll = lines;
        if lines.is_none() {
            self.autoscroll_task = Task::ready(());
            return;
        }
        if running {
            // The timer reads the new direction on its next tick.
            return;
        }
        self.autoscroll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL_PERIOD).await;
                let going = this.update(cx, |this, _| {
                    let (Some(lines), true) = (this.autoscroll, this.selecting) else {
                        return false;
                    };
                    this.engine.send(Command::ScrollLines(lines));
                    let x = this.last_mouse_cell.map_or(0, |cell| cell.0);
                    let y = if lines < 0 {
                        0
                    } else {
                        this.size.1.saturating_sub(1)
                    };
                    this.engine.send(Command::Select(SelectOp::Drag { x, y }));
                    true
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        });
    }

    /// The scroll bar thumb was grabbed `grab` pixels below its top.
    pub(crate) fn grab_thumb(&mut self, grab: f32) {
        self.thumb_grab = Some(grab);
    }

    /// Where the thumb was grabbed, while it is dragged.
    pub(crate) fn thumb_grab(&self) -> Option<f32> {
        self.thumb_grab
    }

    /// A click on the scroll bar's track: a page toward the click.
    pub(crate) fn page_toward(&self, down: bool) {
        let page = self.page();
        self.scroll_lines(if down { page } else { -page });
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

impl TerminalView {
    /// The context menu, built when it opens.
    fn context_menu(
        menu: PopupMenu,
        view: &WeakEntity<Self>,
        focus: FocusHandle,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let has_selection = view
            .upgrade()
            .is_some_and(|view| view.read(cx).has_selection());
        let mut menu = menu.action_context(focus);
        for entry in context_menu_entries(has_selection) {
            menu = match entry {
                MenuEntry::Separator => menu.separator(),
                MenuEntry::Item { id, label, enabled } => match menu_action(id) {
                    Some(action) => menu.menu_with_disabled(label, action, !enabled),
                    None => menu,
                },
            };
        }
        menu
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let terminal = self.kind == Kind::Terminal;
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        let grid = div()
            .id("terminal")
            .test_support()
            .key_context(TERMINAL_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|this, _: &CopySelectedText, _, _| this.copy()))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, _| this.select_all()))
            .on_action(cx.listener(|this, _: &ClearBuffer, _, cx| this.clear(cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, _| this.page_toward(false)))
            .on_action(cx.listener(|this, _: &PageDown, _, _| this.page_toward(true)))
            .on_action(cx.listener(|this, _: &LineUp, _, _| this.scroll_lines(-1)))
            .on_action(cx.listener(|this, _: &LineDown, _, _| this.scroll_lines(1)))
            .child(TerminalElement::new(cx.entity()));
        // A console's menu is its owner's.
        if terminal {
            grid.context_menu(move |menu, _, cx| Self::context_menu(menu, &view, focus.clone(), cx))
                .into_any_element()
        } else {
            grid.into_any_element()
        }
    }
}

/// A terminal view of any kind, for the tool window's tabs.
pub(crate) type TerminalHandle = Entity<TerminalView>;

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(entries: &[MenuEntry]) -> Vec<&'static str> {
        entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item { label, .. } => *label,
                MenuEntry::Separator => "-",
            })
            .collect()
    }

    #[test]
    fn the_context_menu_follows_the_reworked_terminal_group() {
        let entries = context_menu_entries(true);
        assert_eq!(
            labels(&entries),
            [
                "New Tab",
                "Close Tab",
                "-",
                "Copy",
                "Paste",
                "Select All",
                "-",
                "Clear Terminal",
                "Page Up",
                "Page Down",
                "-",
                "Line Up",
                "Line Down",
            ]
        );
        // Every item is an IntelliJ id with an action behind it.
        for entry in &entries {
            if let MenuEntry::Item { id, .. } = entry {
                assert!(id.starts_with("Terminal."), "{id}");
                assert!(menu_action(id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn copy_needs_a_selection() {
        let enabled = |has_selection| {
            context_menu_entries(has_selection)
                .into_iter()
                .find_map(|entry| match entry {
                    MenuEntry::Item {
                        id: "Terminal.CopySelectedText",
                        enabled,
                        ..
                    } => Some(enabled),
                    _ => None,
                })
        };
        assert_eq!(enabled(true), Some(true));
        assert_eq!(enabled(false), Some(false));
    }
}
