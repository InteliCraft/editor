//! The DAP message layer over a framed byte stream.
//!
//! [`Client::new`] returns three things: a cheap-to-clone [`Client`] handle
//! for sending requests and answering reverse requests; a receiver of
//! [`Incoming`] messages (events and reverse requests); and the I/O future
//! that reads and writes the stream. The caller spawns the I/O future on
//! any executor, which keeps this module independent of GPUI.
//!
//! Sends are synchronous: a request is queued the moment the method is
//! called, so requests reach the adapter in call order whether or not their
//! futures are awaited.

use std::{
    collections::HashMap,
    fmt,
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};

use futures::{
    AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, channel::oneshot,
    future::BoxFuture,
};
use serde::Deserialize;
use serde_json::{Value, json};
use smol::channel;

use crate::framing::{FrameDecoder, encode_frame};
use crate::types::{Event, Request};

/// Why a request produced no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DapError {
    /// The adapter answered `success: false`.
    Response { command: String, message: String },
    /// No answer within the timeout.
    Timeout(Duration),
    /// The connection closed before the answer arrived.
    ConnectionClosed,
    /// The arguments or the response body did not (de)serialise.
    Serde(String),
}

impl fmt::Display for DapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Response { command, message } => write!(f, "{command} failed: {message}"),
            Self::Timeout(after) => write!(f, "request timed out after {after:?}"),
            Self::ConnectionClosed => f.write_str("debug adapter connection closed"),
            Self::Serde(error) => write!(f, "malformed message: {error}"),
        }
    }
}

impl std::error::Error for DapError {}

/// A message the adapter sent on its own initiative.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Event(Event),
    /// A reverse request. Answer it with [`Client::respond`].
    Request {
        seq: i64,
        command: String,
        arguments: Value,
    },
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(default)]
    seq: i64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    body: Option<Value>,
    #[serde(default)]
    request_seq: Option<i64>,
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    message: Option<String>,
}

type ResponseSender = oneshot::Sender<Result<Value, DapError>>;

struct Inner {
    next_seq: AtomicI64,
    outgoing: channel::Sender<Vec<u8>>,
    pending: Mutex<HashMap<i64, (String, ResponseSender)>>,
    closed: AtomicBool,
}

impl Inner {
    fn next_seq(&self) -> i64 {
        self.next_seq.fetch_add(1, Ordering::Relaxed)
    }

    fn send(&self, message: &Value) -> Result<(), DapError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(DapError::ConnectionClosed);
        }
        let body = serde_json::to_vec(message).map_err(|e| DapError::Serde(e.to_string()))?;
        self.outgoing
            .try_send(body)
            .map_err(|_| DapError::ConnectionClosed)
    }

    fn take_pending(&self, seq: i64) -> Option<(String, ResponseSender)> {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&seq)
    }

    fn fail_all(&self) {
        self.closed.store(true, Ordering::Release);
        self.outgoing.close();
        let pending = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, (_, sender)) in pending {
            let _ = sender.send(Err(DapError::ConnectionClosed));
        }
    }
}

/// The client end of a DAP connection. Clones share the connection.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

/// The future that drives a connection's I/O. Spawn it; it completes when
/// the stream ends, a framing error occurs, or [`Client::close`] is called.
pub type ClientIo = BoxFuture<'static, anyhow::Result<()>>;

impl Client {
    /// Wrap a byte stream pair. See the module docs for the returned parts.
    pub fn new<R, W>(reader: R, writer: W) -> (Self, channel::Receiver<Incoming>, ClientIo)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (outgoing_tx, outgoing_rx) = channel::unbounded::<Vec<u8>>();
        let (incoming_tx, incoming_rx) = channel::unbounded();
        let inner = Arc::new(Inner {
            next_seq: AtomicI64::new(1),
            outgoing: outgoing_tx,
            pending: Mutex::default(),
            closed: AtomicBool::new(false),
        });

        let read_inner = inner.clone();
        let read = async move { read_loop(reader, &read_inner, incoming_tx).await };
        let write = async move {
            let mut writer = writer;
            while let Ok(body) = outgoing_rx.recv().await {
                writer.write_all(&encode_frame(&body)).await?;
                writer.flush().await?;
            }
            let _ = writer.close().await;
            anyhow::Ok(())
        };
        let io_inner = inner.clone();
        let io = Box::pin(async move {
            let result = smol::future::or(read, write).await;
            io_inner.fail_all();
            result
        });
        (Self { inner }, incoming_rx, io)
    }

    /// Whether the connection has stopped. Sends fail once it has.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    /// Flush queued messages and stop. Pending requests fail with
    /// [`DapError::ConnectionClosed`].
    pub fn close(&self) {
        self.inner.outgoing.close();
    }

    /// Send a request and return a future of its response body. The request
    /// is queued before this returns.
    pub fn request_raw(
        &self,
        command: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> impl Future<Output = Result<Value, DapError>> + Send + 'static {
        let seq = self.inner.next_seq();
        let (tx, rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(seq, (command.to_owned(), tx));
        let mut message = json!({ "seq": seq, "type": "request", "command": command });
        if !arguments.is_null() {
            message["arguments"] = arguments;
        }
        let sent = self.inner.send(&message);
        if sent.is_err() {
            self.inner.take_pending(seq);
        }
        let inner = self.inner.clone();
        async move {
            sent?;
            let response = async { rx.await.unwrap_or(Err(DapError::ConnectionClosed)) };
            match timeout {
                Some(after) => {
                    let result = smol::future::or(response, async move {
                        smol::Timer::after(after).await;
                        Err(DapError::Timeout(after))
                    })
                    .await;
                    if matches!(result, Err(DapError::Timeout(_))) {
                        inner.take_pending(seq);
                    }
                    result
                }
                None => response.await,
            }
        }
    }

    /// Send a typed request.
    pub fn request<R: Request>(
        &self,
        arguments: R::Arguments,
    ) -> impl Future<Output = Result<R::Response, DapError>> + Send + 'static {
        self.request_with_timeout::<R>(arguments, None)
    }

    /// Send a typed request that fails with [`DapError::Timeout`] when the
    /// adapter does not answer in time.
    pub fn request_with_timeout<R: Request>(
        &self,
        arguments: R::Arguments,
        timeout: Option<Duration>,
    ) -> impl Future<Output = Result<R::Response, DapError>> + Send + 'static {
        let response = serde_json::to_value(arguments)
            .map_err(|e| DapError::Serde(e.to_string()))
            .map(|arguments| self.request_raw(R::COMMAND, arguments, timeout));
        async move {
            let value = response?.await?;
            serde_json::from_value(value)
                .map_err(|e| DapError::Serde(format!("{}: {e}", R::COMMAND)))
        }
    }

    /// Answer the reverse request `request_seq`: a body, or an error message.
    pub fn respond(
        &self,
        request_seq: i64,
        command: &str,
        result: Result<Value, String>,
    ) -> Result<(), DapError> {
        let mut message = json!({
            "seq": self.inner.next_seq(),
            "type": "response",
            "request_seq": request_seq,
            "command": command,
            "success": result.is_ok(),
        });
        match result {
            Ok(body) => message["body"] = body,
            Err(error) => message["message"] = Value::String(error),
        }
        self.inner.send(&message)
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    mut reader: R,
    inner: &Inner,
    incoming: channel::Sender<Incoming>,
) -> anyhow::Result<()> {
    let mut decoder = FrameDecoder::new();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        while let Some(frame) = decoder.next_frame()? {
            let message: RawMessage = match serde_json::from_slice(&frame) {
                Ok(message) => message,
                Err(error) => {
                    log::warn!("dropping a malformed DAP message: {error}");
                    continue;
                }
            };
            match message.kind.as_str() {
                "response" => {
                    let Some((command, sender)) =
                        message.request_seq.and_then(|seq| inner.take_pending(seq))
                    else {
                        continue;
                    };
                    let result = if message.success.unwrap_or(false) {
                        Ok(message.body.unwrap_or(Value::Null))
                    } else {
                        Err(DapError::Response {
                            command,
                            message: error_message(message.message, message.body.as_ref()),
                        })
                    };
                    let _ = sender.send(result);
                }
                "event" => {
                    let event = Event::parse(
                        message.event.as_deref().unwrap_or_default(),
                        message.body.unwrap_or(Value::Null),
                    );
                    if incoming.send(Incoming::Event(event)).await.is_err() {
                        return Ok(());
                    }
                }
                "request" => {
                    let request = Incoming::Request {
                        seq: message.seq,
                        command: message.command.unwrap_or_default(),
                        arguments: message.arguments.unwrap_or(Value::Null),
                    };
                    if incoming.send(request).await.is_err() {
                        return Ok(());
                    }
                }
                other => log::debug!("ignoring a DAP message of type {other:?}"),
            }
        }
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        decoder.push(&buffer[..read]);
    }
}

/// The readable error of a failed response: `body.error.format` with its
/// variables filled in when present, else `message`.
fn error_message(message: Option<String>, body: Option<&Value>) -> String {
    let detailed = body.and_then(|body| body.get("error")).and_then(|error| {
        let mut text = error.get("format")?.as_str()?.to_owned();
        if let Some(variables) = error.get("variables").and_then(Value::as_object) {
            for (name, value) in variables {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                text = text.replace(&format!("{{{name}}}"), &value);
            }
        }
        Some(text)
    });
    detailed
        .or(message)
        .unwrap_or_else(|| "the adapter gave no reason".to_owned())
}

/// In-memory byte pipes, for running an adapter in the same process.
pub mod pipe {
    use std::{
        io,
        pin::Pin,
        task::{Context, Poll},
    };

    use futures::{AsyncRead, AsyncWrite, Stream, channel::mpsc};

    /// The read end of a [`pipe`].
    pub struct PipeReader {
        chunks: mpsc::UnboundedReceiver<Vec<u8>>,
        current: Vec<u8>,
        offset: usize,
    }

    /// The write end of a [`pipe`]. Each write arrives as one chunk.
    #[derive(Clone)]
    pub struct PipeWriter {
        chunks: mpsc::UnboundedSender<Vec<u8>>,
    }

    /// A unidirectional in-memory pipe.
    pub fn pipe() -> (PipeWriter, PipeReader) {
        let (tx, rx) = mpsc::unbounded();
        (
            PipeWriter { chunks: tx },
            PipeReader {
                chunks: rx,
                current: Vec::new(),
                offset: 0,
            },
        )
    }

    impl AsyncRead for PipeReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            loop {
                if self.offset < self.current.len() {
                    let n = buf.len().min(self.current.len() - self.offset);
                    let start = self.offset;
                    buf[..n].copy_from_slice(&self.current[start..start + n]);
                    self.offset += n;
                    return Poll::Ready(Ok(n));
                }
                match Pin::new(&mut self.chunks).poll_next(cx) {
                    Poll::Ready(Some(chunk)) => {
                        self.current = chunk;
                        self.offset = 0;
                    }
                    Poll::Ready(None) => return Poll::Ready(Ok(0)),
                    Poll::Pending => return Poll::Pending,
                }
            }
        }
    }

    impl AsyncWrite for PipeWriter {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(
                self.chunks
                    .unbounded_send(buf.to_vec())
                    .map(|()| buf.len())
                    .map_err(|_| io::ErrorKind::BrokenPipe.into()),
            )
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            self.chunks.close_channel();
            Poll::Ready(Ok(()))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::types::{Continue, ContinueArguments, StoppedEvent};

    /// A client wired to hand-driven adapter ends.
    fn wired() -> (
        Client,
        channel::Receiver<Incoming>,
        pipe::PipeWriter,
        pipe::PipeReader,
        smol::Task<anyhow::Result<()>>,
    ) {
        let (to_adapter, adapter_in) = pipe::pipe();
        let (adapter_out, from_adapter) = pipe::pipe();
        let (client, incoming, io) = Client::new(from_adapter, to_adapter);
        (client, incoming, adapter_out, adapter_in, smol::spawn(io))
    }

    async fn read_message(reader: &mut pipe::PipeReader, decoder: &mut FrameDecoder) -> Value {
        let mut buffer = [0u8; 1024];
        loop {
            if let Some(frame) = decoder.next_frame().unwrap() {
                return serde_json::from_slice(&frame).unwrap();
            }
            let read = reader.read(&mut buffer).await.unwrap();
            assert_ne!(read, 0, "the client closed the stream");
            decoder.push(&buffer[..read]);
        }
    }

    async fn write_message(writer: &mut pipe::PipeWriter, message: Value) {
        writer
            .write_all(&encode_frame(&serde_json::to_vec(&message).unwrap()))
            .await
            .unwrap();
    }

    #[test]
    fn requests_events_and_reverse_requests() {
        smol::block_on(async {
            let (client, incoming, mut adapter_out, mut adapter_in, _io) = wired();
            let mut decoder = FrameDecoder::new();

            let response = client.request::<Continue>(ContinueArguments {
                thread_id: 4,
                single_thread: false,
            });
            let request = read_message(&mut adapter_in, &mut decoder).await;
            assert_eq!(request["type"], "request");
            assert_eq!(request["command"], "continue");
            assert_eq!(request["arguments"], json!({ "threadId": 4 }));

            // An event and a reverse request arrive before the response.
            write_message(
                &mut adapter_out,
                json!({ "seq": 1, "type": "event", "event": "stopped", "body": { "reason": "pause" } }),
            )
            .await;
            write_message(
                &mut adapter_out,
                json!({ "seq": 2, "type": "request", "command": "runInTerminal", "arguments": { "args": ["a"] } }),
            )
            .await;
            write_message(
                &mut adapter_out,
                json!({
                    "seq": 3, "type": "response", "request_seq": request["seq"], "success": true,
                    "command": "continue", "body": { "allThreadsContinued": true },
                }),
            )
            .await;
            assert_eq!(response.await.unwrap().all_threads_continued, Some(true));
            assert_eq!(
                incoming.recv().await.unwrap(),
                Incoming::Event(Event::Stopped(StoppedEvent {
                    reason: "pause".into(),
                    ..StoppedEvent::default()
                }))
            );
            let Incoming::Request { seq, command, .. } = incoming.recv().await.unwrap() else {
                panic!("expected the reverse request");
            };
            assert_eq!((seq, command.as_str()), (2, "runInTerminal"));
            client
                .respond(seq, &command, Ok(json!({ "processId": 5 })))
                .unwrap();
            let answer = read_message(&mut adapter_in, &mut decoder).await;
            assert_eq!(answer["type"], "response");
            assert_eq!(answer["request_seq"], 2);
            assert_eq!(answer["success"], true);
            assert_eq!(answer["body"]["processId"], 5);
        });
    }

    #[test]
    fn failures_carry_the_adapters_message() {
        smol::block_on(async {
            let (client, _incoming, mut adapter_out, mut adapter_in, _io) = wired();
            let mut decoder = FrameDecoder::new();
            let response = client.request_raw("launch", json!({}), None);
            let request = read_message(&mut adapter_in, &mut decoder).await;
            write_message(
                &mut adapter_out,
                json!({
                    "seq": 1, "type": "response", "request_seq": request["seq"], "success": false,
                    "command": "launch", "message": "short",
                    "body": { "error": { "id": 1, "format": "no such file {path}", "variables": { "path": "/x" } } },
                }),
            )
            .await;
            assert_eq!(
                response.await,
                Err(DapError::Response {
                    command: "launch".into(),
                    message: "no such file /x".into(),
                })
            );
        });
    }

    #[test]
    fn a_closed_stream_fails_pending_and_later_requests() {
        smol::block_on(async {
            let (client, incoming, adapter_out, _adapter_in, io) = wired();
            let pending = client.request_raw("threads", Value::Null, None);
            drop(adapter_out);
            assert_eq!(pending.await, Err(DapError::ConnectionClosed));
            io.await.unwrap();
            assert!(client.is_closed());
            assert!(incoming.recv().await.is_err());
            assert_eq!(
                client.request_raw("threads", Value::Null, None).await,
                Err(DapError::ConnectionClosed)
            );
        });
    }

    #[test]
    fn a_request_can_time_out() {
        smol::block_on(async {
            let (client, _incoming, _adapter_out, _adapter_in, _io) = wired();
            let after = Duration::from_millis(20);
            assert_eq!(
                client
                    .request_raw("threads", Value::Null, Some(after))
                    .await,
                Err(DapError::Timeout(after))
            );
        });
    }
}
