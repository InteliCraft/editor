//! The engine thread of one terminal: it owns the [`Core`] (libghostty
//! handles are `!Send`) and the pty, takes [`Command`]s from the UI, and
//! publishes [`Snapshot`]s and [`EngineEvent`]s back.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use ghostty_vt::terminal::ScrollViewport;
use process::{Pty, PtyEvent, PtySize, Spec};
use smol::channel::{Receiver, Sender};

use crate::core::{Colors, Core, Effect, KeyInput, Kind, MouseInput, SelectOp, Snapshot};

/// What the UI asks of the engine.
#[derive(Debug)]
pub(crate) enum Command {
    /// Output to parse: a console's process output, or a fixture.
    Feed(Vec<u8>),
    /// Bytes for the process, already encoded.
    Write(Vec<u8>),
    Key(KeyInput),
    Paste(String),
    Mouse(MouseInput),
    /// The wheel outside mouse tracking: lines, negative up.
    Wheel(isize),
    Resize {
        cols: u16,
        rows: u16,
        cell_width: u32,
        cell_height: u32,
    },
    ScrollToEnd,
    /// Scrolls the viewport by lines (negative up), whatever the
    /// application tracks: the scroll bar and drag selection.
    ScrollLines(isize),
    /// Shows the scrollback from this row, counted from its top.
    ScrollToRow(usize),
    Select(SelectOp),
    /// Replies with [`EngineEvent::Copied`].
    Copy,
    /// Replies with [`EngineEvent::CopiedPrimary`].
    CopyPrimary,
    Focus(bool),
    Colors(Colors),
    CursorVisible(bool),
    Clear,
    /// Publishes a snapshot of everything sent so far, then answers.
    Flush(std::sync::mpsc::Sender<()>),
}

/// What the engine tells the UI.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EngineEvent {
    /// A new snapshot is in the frame slot.
    Frame,
    Bell,
    /// The process ended.
    Exited(Option<u32>),
    /// The selection's text, after [`Command::Copy`].
    Copied(String),
    /// The selection's text, after [`Command::CopyPrimary`].
    CopiedPrimary(String),
}

/// What to run on the pty.
pub(crate) struct Launch {
    pub(crate) spec: Option<Spec>,
    pub(crate) kind: Kind,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) colors: Colors,
}

/// The UI's end of an engine. Dropping it stops the thread and kills the
/// process.
pub(crate) struct Engine {
    commands: Sender<Command>,
    events: Receiver<EngineEvent>,
    frame: Arc<Mutex<Option<Arc<Snapshot>>>>,
    frame_queued: Arc<AtomicBool>,
}

impl Engine {
    pub(crate) fn spawn(launch: Launch) -> Self {
        let (commands, command_rx) = smol::channel::unbounded();
        let (event_tx, events) = smol::channel::unbounded();
        let frame = Arc::new(Mutex::new(None));
        let frame_queued = Arc::new(AtomicBool::new(false));
        let publisher = Publisher {
            events: event_tx,
            frame: frame.clone(),
            frame_queued: frame_queued.clone(),
        };
        let spawned = thread::Builder::new()
            .name("terminal-engine".into())
            .spawn(move || run(launch, command_rx, publisher));
        if let Err(error) = spawned {
            log::error!("failed to start a terminal engine thread: {error}");
        }
        Self {
            commands,
            events,
            frame,
            frame_queued,
        }
    }

    pub(crate) fn send(&self, command: Command) {
        let _ = self.commands.try_send(command);
    }

    pub(crate) fn events(&self) -> Receiver<EngineEvent> {
        self.events.clone()
    }

    /// The latest snapshot. Call on [`EngineEvent::Frame`].
    pub(crate) fn take_frame(&self) -> Option<Arc<Snapshot>> {
        self.frame_queued.store(false, Ordering::Release);
        self.frame
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

struct Publisher {
    events: Sender<EngineEvent>,
    frame: Arc<Mutex<Option<Arc<Snapshot>>>>,
    frame_queued: Arc<AtomicBool>,
}

impl Publisher {
    fn event(&self, event: EngineEvent) {
        let _ = self.events.try_send(event);
    }

    fn frame(&self, snapshot: Snapshot) {
        *self
            .frame
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::new(snapshot));
        // One wake-up per frame the UI has not taken yet.
        if !self.frame_queued.swap(true, Ordering::AcqRel) {
            self.event(EngineEvent::Frame);
        }
    }
}

enum Message {
    Command(Command),
    Pty(PtyEvent),
    /// The UI dropped the engine.
    Closed,
    PtyClosed,
}

/// Output parsed between two snapshots while more is waiting, so a flood
/// still shows progress.
const FEED_BUDGET: usize = 512 * 1024;

struct State {
    core: Core,
    pty: Option<Pty>,
    publisher: Publisher,
    dirty: bool,
    flushes: Vec<std::sync::mpsc::Sender<()>>,
}

fn run(launch: Launch, commands: Receiver<Command>, publisher: Publisher) {
    let core = match Core::new(launch.cols, launch.rows, &launch.colors, launch.kind) {
        Ok(core) => core,
        Err(error) => {
            log::error!("failed to create a terminal: {error:#}");
            return;
        }
    };
    let mut state = State {
        core,
        pty: None,
        publisher,
        dirty: true,
        flushes: Vec::new(),
    };
    let mut pty_events = None;
    if let Some(spec) = &launch.spec {
        match Pty::spawn(spec, PtySize::cells(launch.cols, launch.rows)) {
            Ok(pty) => {
                pty_events = Some(pty.events().clone());
                state.pty = Some(pty);
            }
            Err(error) => {
                let message = format!("{error:#}\r\n");
                state.core.feed(message.as_bytes());
            }
        }
    }
    state.publish();

    smol::block_on(async {
        loop {
            let next_command = async {
                match commands.recv().await {
                    Ok(command) => Message::Command(command),
                    Err(_) => Message::Closed,
                }
            };
            let next_output = async {
                match &pty_events {
                    Some(events) => match events.recv().await {
                        Ok(event) => Message::Pty(event),
                        Err(_) => Message::PtyClosed,
                    },
                    None => std::future::pending().await,
                }
            };
            let mut message = smol::future::or(next_command, next_output).await;
            let mut fed = 0;
            loop {
                match message {
                    Message::Closed => return,
                    Message::PtyClosed => pty_events = None,
                    Message::Command(command) => state.command(command),
                    Message::Pty(PtyEvent::Output(bytes)) => {
                        fed += bytes.len();
                        state.feed(&bytes);
                    }
                    Message::Pty(PtyEvent::Exited(code)) => {
                        pty_events = None;
                        state.pty = None;
                        state.publisher.event(EngineEvent::Exited(code));
                    }
                }
                if fed > FEED_BUDGET {
                    break;
                }
                // Take what is already waiting before rendering.
                message = if let Ok(command) = commands.try_recv() {
                    Message::Command(command)
                } else if let Some(Ok(event)) = pty_events.as_ref().map(|events| events.try_recv())
                {
                    Message::Pty(event)
                } else {
                    break;
                };
            }
            state.publish();
        }
    });
}

impl State {
    fn publish(&mut self) {
        if self.dirty {
            self.dirty = false;
            match self.core.snapshot() {
                Ok(snapshot) => self.publisher.frame(snapshot),
                Err(error) => log::warn!("terminal snapshot failed: {error:#}"),
            }
        }
        for flush in self.flushes.drain(..) {
            let _ = flush.send(());
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(pty) = &mut self.pty
            && let Err(error) = pty.write(bytes)
        {
            log::debug!("pty write failed: {error:#}");
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.dirty = true;
        for effect in self.core.feed(bytes) {
            match effect {
                Effect::Write(reply) => self.write(&reply),
                Effect::Bell => self.publisher.event(EngineEvent::Bell),
            }
        }
    }

    /// Input goes to the live screen, as in every terminal.
    fn input(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if !self.core.is_at_bottom() {
            self.core.scroll(ScrollViewport::Bottom);
            self.dirty = true;
        }
        self.write(bytes);
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Feed(bytes) => self.feed(&bytes),
            Command::Write(bytes) => self.input(&bytes),
            Command::Key(key) => {
                let bytes = self.core.encode_key(&key);
                self.input(&bytes);
            }
            Command::Paste(text) => {
                let bytes = self.core.encode_paste(&text);
                self.input(&bytes);
            }
            Command::Mouse(mouse) => {
                let bytes = self.core.encode_mouse(&mouse);
                self.write(&bytes);
            }
            Command::Wheel(lines) => {
                let bytes = self.core.wheel(lines);
                self.write(&bytes);
                self.dirty = true;
            }
            Command::Resize {
                cols,
                rows,
                cell_width,
                cell_height,
            } => {
                self.core.resize(cols, rows, cell_width, cell_height);
                if let Some(pty) = &self.pty {
                    let clamp = |value: u32| u16::try_from(value).unwrap_or(u16::MAX);
                    let _ = pty.resize(PtySize {
                        cols,
                        rows,
                        pixel_width: clamp(u32::from(cols) * cell_width),
                        pixel_height: clamp(u32::from(rows) * cell_height),
                    });
                }
                self.dirty = true;
            }
            Command::ScrollToEnd => {
                self.core.scroll(ScrollViewport::Bottom);
                self.dirty = true;
            }
            Command::ScrollLines(lines) => {
                self.core.scroll(ScrollViewport::Delta(lines));
                self.dirty = true;
            }
            Command::ScrollToRow(row) => {
                self.core.scroll(ScrollViewport::Row(row));
                self.dirty = true;
            }
            Command::Select(op) => {
                self.core.select(op);
                self.dirty = true;
            }
            Command::Copy => {
                if let Some(text) = self.core.selection_text() {
                    self.publisher.event(EngineEvent::Copied(text));
                }
            }
            Command::CopyPrimary => {
                if let Some(text) = self.core.selection_text() {
                    self.publisher.event(EngineEvent::CopiedPrimary(text));
                }
            }
            Command::Focus(gained) => {
                let bytes = self.core.encode_focus(gained);
                self.write(&bytes);
            }
            Command::Colors(colors) => {
                self.core.set_colors(&colors);
                self.dirty = true;
            }
            Command::CursorVisible(visible) => {
                self.core.set_cursor_visible(visible);
                self.dirty = true;
            }
            Command::Clear => {
                self.core.clear();
                self.dirty = true;
            }
            Command::Flush(done) => {
                self.dirty = true;
                self.flushes.push(done);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// The next event, or a panic after ten seconds.
    fn next(events: &Receiver<EngineEvent>) -> EngineEvent {
        smol::block_on(smol::future::or(
            async { events.recv().await.expect("the engine is alive") },
            async {
                smol::Timer::after(Duration::from_secs(10)).await;
                panic!("no engine event within ten seconds");
            },
        ))
    }

    /// Waits for a frame whose text satisfies `done`.
    fn frame_where(engine: &Engine, done: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let events = engine.events();
        let mut last = String::new();
        loop {
            if let Some(frame) = engine.take_frame() {
                if done(&frame) {
                    return frame;
                }
                last = frame.text();
            }
            let event = smol::block_on(smol::future::or(
                async { events.recv().await.ok() },
                async {
                    smol::Timer::after(Duration::from_secs(10)).await;
                    None
                },
            ));
            match event {
                None => panic!("no matching frame within ten seconds; last frame:\n{last}"),
                Some(EngineEvent::Exited(_)) => {
                    panic!("the process exited first; last frame:\n{last}")
                }
                Some(_) => {}
            }
        }
    }

    #[test]
    fn a_shell_on_a_pty_echoes_and_exits() {
        let engine = Engine::spawn(Launch {
            spec: Some(
                // Bash on every host: CI's /bin/sh is dash.
                Spec::new("bash")
                    .args(["--norc", "--noprofile"])
                    .env("PS1", "$ ")
                    .env("TERM", "xterm-256color"),
            ),
            kind: Kind::Terminal,
            cols: 40,
            rows: 5,
            colors: Colors::test(),
        });
        engine.send(Command::Write(b"echo h''i\r".to_vec()));
        let frame = frame_where(&engine, |frame| frame.text().contains("\nhi\n"));
        assert_eq!((frame.cols, frame.rows), (40, 5));

        // The pty follows a resize: the shell reports the new size.
        engine.send(Command::Resize {
            cols: 50,
            rows: 6,
            cell_width: 8,
            cell_height: 16,
        });
        engine.send(Command::Write(b"stty size\r".to_vec()));
        frame_where(&engine, |frame| frame.text().contains("\n6 50\n"));

        engine.send(Command::Write(b"exit 3\r".to_vec()));
        let events = engine.events();
        loop {
            if let EngineEvent::Exited(code) = next(&events) {
                assert_eq!(code, Some(3));
                break;
            }
        }
    }

    #[test]
    fn a_console_engine_renders_what_it_is_fed() {
        let engine = Engine::spawn(Launch {
            spec: None,
            kind: Kind::Console,
            cols: 20,
            rows: 3,
            colors: Colors::test(),
        });
        engine.send(Command::Feed(b"\x1b[32mok\x1b[0m\n".to_vec()));
        let frame = frame_where(&engine, |frame| frame.text().starts_with("ok\n"));
        assert_eq!(frame.lines[0][0].fg, Colors::test().ansi[2]);
        engine.send(Command::Clear);
        frame_where(&engine, |frame| frame.text().trim().is_empty());
    }
}
