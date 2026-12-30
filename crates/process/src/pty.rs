//! Processes on a pseudo-terminal, for the terminal.

use std::{
    fmt,
    io::{Read as _, Write},
    sync::{Arc, Mutex},
    thread,
};

use anyhow::{Context as _, Result};
use portable_pty::{CommandBuilder, MasterPty, PtySize as RawSize, native_pty_system};
use smol::channel::{Receiver, Sender};

use crate::Spec;

/// A pty's size in cells and pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

impl PtySize {
    pub fn cells(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    fn raw(self) -> RawSize {
        RawSize {
            cols: self.cols.max(1),
            rows: self.rows.max(1),
            pixel_width: self.pixel_width,
            pixel_height: self.pixel_height,
        }
    }
}

/// What a [`Pty`] reports, in order. `Exited` comes last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PtyEvent {
    Output(Vec<u8>),
    /// The exit code; `None` when killed by a signal or unknown.
    Exited(Option<u32>),
}

/// A process on a pseudo-terminal. A reader thread forwards its output
/// to [`Pty::events`]; dropping the `Pty` kills the process.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
    events: Receiver<PtyEvent>,
    pid: Option<u32>,
}

impl fmt::Debug for Pty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pty")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

impl Pty {
    /// Start `spec` on a new pty of `size`. `TERM` and friends are up to
    /// the caller (`spec.env`).
    pub fn spawn(spec: &Spec, size: PtySize) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(size.raw())
            .context("failed to open a pty")?;
        let run = spec.invocation(crate::host::Kind::Pty);
        let mut command = CommandBuilder::new(&run.program);
        command.args(&run.args);
        for key in &run.env_remove {
            command.env_remove(key);
        }
        for (key, value) in &run.env {
            command.env(key, value);
        }
        if let Some(cwd) = &run.cwd {
            command.cwd(cwd);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .with_context(|| format!("failed to start {}", spec.program.display()))?;
        // The slave end belongs to the child now; holding it would keep the
        // pty open after the child exits.
        drop(pair.slave);
        let pid = child.process_id();
        let killer = Arc::new(Mutex::new(child.clone_killer()));
        let mut reader = pair.master.try_clone_reader().context("pty reader")?;
        let writer = pair.master.take_writer().context("pty writer")?;

        let (tx, events) = smol::channel::unbounded();
        thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                forward(&mut reader, &tx);
                // portable-pty reports a signal as code 1.
                let code = child
                    .wait()
                    .ok()
                    .filter(|status| status.signal().is_none())
                    .map(|status| status.exit_code());
                let _ = tx.send_blocking(PtyEvent::Exited(code));
            })
            .context("pty reader thread")?;
        Ok(Self {
            master: pair.master,
            writer,
            killer,
            events,
            pid,
        })
    }

    /// Output, then `Exited`.
    pub fn events(&self) -> &Receiver<PtyEvent> {
        &self.events
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Send input (keys, pastes, terminal replies) to the process.
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, size: PtySize) -> Result<()> {
        self.master.resize(size.raw()).context("resizing the pty")
    }

    pub fn kill(&self) {
        let _ = self.killer.lock().unwrap_or_else(|e| e.into_inner()).kill();
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.kill();
    }
}

fn forward(reader: &mut Box<dyn std::io::Read + Send>, tx: &Sender<PtyEvent>) {
    let mut buffer = vec![0; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                if tx
                    .send_blocking(PtyEvent::Output(buffer[..read].to_vec()))
                    .is_err()
                {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            // EIO: the child closed the pty.
            Err(_) => break,
        }
    }
}
