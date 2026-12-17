//! Captures a plugin's standard output and error into the IDE log.

use std::sync::{Arc, Mutex};

use wasmtime_wasi::{
    async_trait,
    cli::{IsTerminal, StdoutStream},
    p2::{OutputStream, Pollable, StreamResult},
};
use wasmtime_wasi_io::bytes::Bytes;

use super::{Effect, HostLink};
use crate::model::LogLevel;

/// Longest line forwarded in one piece.
const MAX_LINE_BYTES: usize = 8 << 10;

/// A WASI output stream that forwards complete lines as log effects.
#[derive(Clone)]
pub(crate) struct LogStream {
    link: HostLink,
    level: LogLevel,
    pending: Arc<Mutex<Vec<u8>>>,
}

impl LogStream {
    pub fn new(link: HostLink, level: LogLevel) -> Self {
        Self {
            link,
            level,
            pending: Arc::default(),
        }
    }

    fn emit(&self, line: &[u8]) {
        let message = String::from_utf8_lossy(line).trim_end().to_owned();
        if !message.is_empty() {
            self.link.effect(Effect::Log(self.level, message));
        }
    }
}

impl IsTerminal for LogStream {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdoutStream for LogStream {
    fn async_stream(&self) -> Box<dyn tokio::io::AsyncWrite + Send + Sync> {
        // Only WASIp3 asks for this form, and the linker has no p3 interfaces.
        Box::new(wasmtime_wasi::p2::pipe::MemoryOutputPipe::new(0))
    }

    fn p2_stream(&self) -> Box<dyn OutputStream> {
        Box::new(self.clone())
    }
}

#[async_trait]
impl OutputStream for LogStream {
    fn write(&mut self, bytes: Bytes) -> StreamResult<()> {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.extend_from_slice(&bytes);
        while let Some(newline) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=newline).collect();
            self.emit(&line);
        }
        if pending.len() >= MAX_LINE_BYTES {
            let line = std::mem::take(&mut *pending);
            self.emit(&line);
        }
        Ok(())
    }

    fn flush(&mut self) -> StreamResult<()> {
        Ok(())
    }

    fn check_write(&mut self) -> StreamResult<usize> {
        Ok(MAX_LINE_BYTES)
    }
}

#[async_trait]
impl Pollable for LogStream {
    async fn ready(&mut self) {}
}
