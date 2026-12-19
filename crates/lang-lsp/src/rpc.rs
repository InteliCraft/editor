//! JSON-RPC 2.0 over a framed byte stream.
//!
//! [`Connection::new`] returns three things: a cheap-to-clone [`Connection`]
//! handle for sending requests, notifications and responses; a receiver of
//! [`IncomingMessage`]s (server→client requests and notifications); and the
//! I/O future that reads and writes the stream. The caller spawns the I/O
//! future on any executor (GPUI's background executor in the app, smol in
//! tests), which keeps this module independent of GPUI.
//!
//! Sends are synchronous: a message is queued the moment the method is
//! called, so a notification sent before a request is always written first.
//! Dropping a pending request future sends `$/cancelRequest`.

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
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use smol::channel;

use crate::framing::{FrameDecoder, encode_frame};

/// JSON-RPC error codes used by this client.
pub mod error_codes {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
    pub const REQUEST_CANCELLED: i64 = -32800;
    pub const CONTENT_MODIFIED: i64 = -32801;
    pub const SERVER_CANCELLED: i64 = -32802;
}

/// A JSON-RPC request id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(id) => write!(f, "{id}"),
            Self::String(id) => f.write_str(id),
        }
    }
}

/// The `error` member of a JSON-RPC response.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ResponseError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// Why a request produced no result.
#[derive(Debug, Clone, PartialEq)]
pub enum RpcError {
    /// The server answered with an error.
    Response(ResponseError),
    /// No answer within the timeout; `$/cancelRequest` was sent.
    Timeout(Duration),
    /// The connection closed before the answer arrived.
    ConnectionClosed,
    /// The parameters or result did not (de)serialise.
    Serde(String),
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Response(error) => write!(f, "server error {}: {}", error.code, error.message),
            Self::Timeout(after) => write!(f, "request timed out after {after:?}"),
            Self::ConnectionClosed => f.write_str("language server connection closed"),
            Self::Serde(error) => write!(f, "malformed message: {error}"),
        }
    }
}

impl std::error::Error for RpcError {}

/// A message the server sent on its own initiative.
#[derive(Debug, Clone, PartialEq)]
pub enum IncomingMessage {
    /// A server→client request. Answer it with [`Connection::respond`].
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(default)]
    id: Option<RequestId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<ResponseError>,
}

type ResponseSender = oneshot::Sender<Result<Value, RpcError>>;

struct Inner {
    next_id: AtomicI64,
    outgoing: channel::Sender<Vec<u8>>,
    pending: Mutex<HashMap<i64, ResponseSender>>,
    closed: AtomicBool,
}

impl Inner {
    fn send(&self, message: &Value) -> Result<(), RpcError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(RpcError::ConnectionClosed);
        }
        let body = serde_json::to_vec(message).map_err(|e| RpcError::Serde(e.to_string()))?;
        self.outgoing
            .try_send(body)
            .map_err(|_| RpcError::ConnectionClosed)
    }

    fn take_pending(&self, id: i64) -> Option<ResponseSender> {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id)
    }

    fn fail_all(&self) {
        self.closed.store(true, Ordering::Release);
        self.outgoing.close();
        let pending = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, sender) in pending {
            let _ = sender.send(Err(RpcError::ConnectionClosed));
        }
    }
}

/// The client end of a JSON-RPC connection. Clones share the connection.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

/// The future that drives a connection's I/O. Spawn it; it completes when
/// the stream ends, a framing error occurs, or [`Connection::close`] is called.
pub type ConnectionIo = BoxFuture<'static, anyhow::Result<()>>;

impl Connection {
    /// Wrap a byte stream pair. See the module docs for the returned parts.
    pub fn new<R, W>(
        reader: R,
        writer: W,
    ) -> (Self, channel::Receiver<IncomingMessage>, ConnectionIo)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (outgoing_tx, outgoing_rx) = channel::unbounded::<Vec<u8>>();
        let (incoming_tx, incoming_rx) = channel::unbounded();
        let inner = Arc::new(Inner {
            next_id: AtomicI64::new(1),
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
    /// [`RpcError::ConnectionClosed`].
    pub fn close(&self) {
        self.inner.outgoing.close();
    }

    /// Send a request and return a future of its raw result. The request is
    /// queued before this returns. Dropping the future, or a timeout, sends
    /// `$/cancelRequest`.
    pub fn request_raw(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + 'static {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let sent = self.inner.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        let guard = CancelGuard {
            inner: self.inner.clone(),
            id,
            armed: sent.is_ok(),
        };
        if sent.is_err() {
            self.inner.take_pending(id);
        }
        async move {
            // Move the whole guard in (closures capture fields precisely).
            let mut guard = guard;
            sent?;
            let response = async { rx.await.unwrap_or(Err(RpcError::ConnectionClosed)) };
            let result = match timeout {
                Some(after) => {
                    smol::future::or(response, async move {
                        smol::Timer::after(after).await;
                        Err(RpcError::Timeout(after))
                    })
                    .await
                }
                None => response.await,
            };
            if !matches!(result, Err(RpcError::Timeout(_))) {
                guard.armed = false;
            }
            result
        }
    }

    /// Send a typed LSP request.
    pub fn request<R>(
        &self,
        params: R::Params,
        timeout: Option<Duration>,
    ) -> impl Future<Output = Result<R::Result, RpcError>> + Send + 'static
    where
        R: lsp_types::request::Request,
        R::Result: Send + 'static,
    {
        let response = serde_json::to_value(params)
            .map_err(|e| RpcError::Serde(e.to_string()))
            .map(|params| self.request_raw(R::METHOD, params, timeout));
        async move {
            let value = response?.await?;
            serde_json::from_value(value)
                .map_err(|e| RpcError::Serde(format!("{}: {e}", R::METHOD)))
        }
    }

    /// Send a raw notification.
    pub fn notify_raw(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.inner.send(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    /// Send a typed LSP notification.
    pub fn notify<N>(&self, params: N::Params) -> Result<(), RpcError>
    where
        N: lsp_types::notification::Notification,
    {
        let params = serde_json::to_value(params).map_err(|e| RpcError::Serde(e.to_string()))?;
        self.notify_raw(N::METHOD, params)
    }

    /// Answer a server→client request.
    pub fn respond(
        &self,
        id: RequestId,
        result: Result<Value, ResponseError>,
    ) -> Result<(), RpcError> {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        };
        self.inner.send(&message)
    }

    /// Number of requests awaiting an answer.
    pub fn pending_requests(&self) -> usize {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

struct CancelGuard {
    inner: Arc<Inner>,
    id: i64,
    armed: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed && self.inner.take_pending(self.id).is_some() {
            let _ = self.inner.send(&json!({
                "jsonrpc": "2.0",
                "method": "$/cancelRequest",
                "params": { "id": self.id },
            }));
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    mut reader: R,
    inner: &Inner,
    incoming: channel::Sender<IncomingMessage>,
) -> anyhow::Result<()> {
    let mut decoder = FrameDecoder::new();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        decoder.push(&buffer[..read]);
        while let Some(body) = decoder.next_frame()? {
            dispatch(&body, inner, &incoming);
        }
    }
}

fn dispatch(body: &[u8], inner: &Inner, incoming: &channel::Sender<IncomingMessage>) {
    let message: RawMessage = match serde_json::from_slice(body) {
        Ok(message) => message,
        Err(error) => {
            log::warn!("dropping malformed JSON-RPC message: {error}");
            return;
        }
    };
    match (message.method, message.id) {
        (Some(method), Some(id)) => {
            let _ = incoming.try_send(IncomingMessage::Request {
                id,
                method,
                params: message.params.unwrap_or(Value::Null),
            });
        }
        (Some(method), None) => {
            let _ = incoming.try_send(IncomingMessage::Notification {
                method,
                params: message.params.unwrap_or(Value::Null),
            });
        }
        (None, Some(RequestId::Number(id))) => {
            let Some(sender) = inner.take_pending(id) else {
                // Late answer to a cancelled or timed-out request.
                return;
            };
            let result = match message.error {
                Some(error) => Err(RpcError::Response(error)),
                None => Ok(message.result.unwrap_or(Value::Null)),
            };
            let _ = sender.send(result);
        }
        (None, id) => log::warn!("dropping JSON-RPC response with unknown id {id:?}"),
    }
}

/// An in-memory byte pipe for tests and in-process servers.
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

    impl PipeWriter {
        /// Queue raw bytes, bypassing `AsyncWrite`.
        pub fn send_bytes(&self, bytes: &[u8]) -> io::Result<()> {
            self.chunks
                .unbounded_send(bytes.to_vec())
                .map_err(|_| io::ErrorKind::BrokenPipe.into())
        }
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
            Poll::Ready(self.send_bytes(buf).map(|()| buf.len()))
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
    use super::pipe::pipe;
    use super::*;
    use crate::framing::encode_frame;
    use futures::StreamExt as _;

    /// A connection whose peer is driven by the test: returns the client
    /// connection, its incoming receiver, a writer that injects server bytes,
    /// and a decoder over what the client wrote.
    struct Harness {
        connection: Connection,
        incoming: channel::Receiver<IncomingMessage>,
        server_out: pipe::PipeWriter,
        client_out: pipe::PipeReader,
        decoder: FrameDecoder,
        _io: smol::Task<anyhow::Result<()>>,
    }

    impl Harness {
        fn new() -> Self {
            let (server_out, client_in) = pipe();
            let (client_writer, client_out) = pipe();
            let (connection, incoming, io) = Connection::new(client_in, client_writer);
            Self {
                connection,
                incoming,
                server_out,
                client_out,
                decoder: FrameDecoder::new(),
                _io: smol::spawn(io),
            }
        }

        /// The next message the client wrote.
        async fn next_sent(&mut self) -> Value {
            loop {
                if let Some(frame) = self.decoder.next_frame().unwrap() {
                    return serde_json::from_slice(&frame).unwrap();
                }
                let mut buf = [0u8; 1024];
                let n = self.client_out.read(&mut buf).await.unwrap();
                assert!(n > 0, "client stream closed");
                self.decoder.push(&buf[..n]);
            }
        }

        fn reply(&self, message: Value) {
            let body = serde_json::to_vec(&message).unwrap();
            self.server_out.send_bytes(&encode_frame(&body)).unwrap();
        }
    }

    #[test]
    fn correlates_out_of_order_responses() {
        smol::block_on(async {
            let mut h = Harness::new();
            let first = h.connection.request_raw("a", json!({}), None);
            let second = h.connection.request_raw("b", json!([1]), None);
            let sent_a = h.next_sent().await;
            let sent_b = h.next_sent().await;
            assert_eq!(sent_a["method"], "a");
            assert_eq!(sent_b["params"], json!([1]));
            // Answer in reverse order, the second in a split frame.
            h.reply(json!({"jsonrpc":"2.0","id":sent_b["id"],"result":"B"}));
            let body =
                serde_json::to_vec(&json!({"jsonrpc":"2.0","id":sent_a["id"],"result":{"ü":"🦀"}}))
                    .unwrap();
            let frame = encode_frame(&body);
            let (head, tail) = frame.split_at(frame.len() - 3);
            h.server_out.send_bytes(head).unwrap();
            h.server_out.send_bytes(tail).unwrap();
            assert_eq!(second.await.unwrap(), json!("B"));
            assert_eq!(first.await.unwrap(), json!({"ü":"🦀"}));
            assert_eq!(h.connection.pending_requests(), 0);
        });
    }

    #[test]
    fn surfaces_errors_null_results_and_incoming_messages() {
        smol::block_on(async {
            let mut h = Harness::new();
            let failing = h.connection.request_raw("x", Value::Null, None);
            let nothing = h.connection.request_raw("y", Value::Null, None);
            let x = h.next_sent().await;
            let y = h.next_sent().await;
            h.reply(json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"type":3,"message":"hi"}}));
            h.reply(json!({"jsonrpc":"2.0","id":"s1","method":"workspace/configuration","params":{"items":[]}}));
            h.reply(json!({"jsonrpc":"2.0","id":x["id"],"error":{"code":-32601,"message":"nope"}}));
            h.reply(json!({"jsonrpc":"2.0","id":y["id"],"result":null}));

            assert_eq!(
                failing.await,
                Err(RpcError::Response(ResponseError::new(
                    error_codes::METHOD_NOT_FOUND,
                    "nope"
                )))
            );
            assert_eq!(nothing.await, Ok(Value::Null));
            assert!(matches!(
                h.incoming.recv().await.unwrap(),
                IncomingMessage::Notification { method, .. } if method == "window/logMessage"
            ));
            let IncomingMessage::Request { id, method, .. } = h.incoming.recv().await.unwrap()
            else {
                panic!("expected a request");
            };
            assert_eq!(method, "workspace/configuration");
            assert_eq!(id, RequestId::String("s1".into()));

            h.connection.respond(id, Ok(json!([]))).unwrap();
            let response = h.next_sent().await;
            assert_eq!(response, json!({"jsonrpc":"2.0","id":"s1","result":[]}));
        });
    }

    #[test]
    fn dropping_a_request_sends_cancel() {
        smol::block_on(async {
            let mut h = Harness::new();
            let request = h.connection.request_raw("slow", Value::Null, None);
            let sent = h.next_sent().await;
            drop(request);
            let cancel = h.next_sent().await;
            assert_eq!(cancel["method"], "$/cancelRequest");
            assert_eq!(cancel["params"]["id"], sent["id"]);
            assert_eq!(h.connection.pending_requests(), 0);
            // A late answer is ignored.
            h.reply(json!({"jsonrpc":"2.0","id":sent["id"],"result":1}));
            let ok = h.connection.request_raw("next", Value::Null, None);
            let next = h.next_sent().await;
            h.reply(json!({"jsonrpc":"2.0","id":next["id"],"result":2}));
            assert_eq!(ok.await, Ok(json!(2)));
        });
    }

    #[test]
    fn timeouts_cancel_the_request() {
        smol::block_on(async {
            let mut h = Harness::new();
            let after = Duration::from_millis(20);
            let request = h.connection.request_raw("slow", Value::Null, Some(after));
            let sent = h.next_sent().await;
            assert_eq!(request.await, Err(RpcError::Timeout(after)));
            let cancel = h.next_sent().await;
            assert_eq!(cancel["method"], "$/cancelRequest");
            assert_eq!(cancel["params"]["id"], sent["id"]);
        });
    }

    #[test]
    fn eof_fails_pending_requests_and_closes_incoming() {
        smol::block_on(async {
            let mut h = Harness::new();
            let request = h.connection.request_raw("x", Value::Null, None);
            h.next_sent().await;
            drop(h.server_out);
            assert_eq!(request.await, Err(RpcError::ConnectionClosed));
            assert!(h.incoming.recv().await.is_err());
            assert!(h.connection.is_closed());
            assert_eq!(
                h.connection.notify_raw("late", Value::Null),
                Err(RpcError::ConnectionClosed)
            );
        });
    }

    #[test]
    fn typed_requests_and_notifications() {
        use lsp_types::{notification::Initialized, request::Shutdown};
        smol::block_on(async {
            let mut h = Harness::new();
            h.connection
                .notify::<Initialized>(lsp_types::InitializedParams {})
                .unwrap();
            let shutdown = h.connection.request::<Shutdown>((), None);
            assert_eq!(h.next_sent().await["method"], "initialized");
            let sent = h.next_sent().await;
            assert_eq!(sent["method"], "shutdown");
            h.reply(json!({"jsonrpc":"2.0","id":sent["id"],"result":null}));
            shutdown.await.unwrap();
        });
    }

    #[test]
    fn malformed_bodies_are_skipped() {
        smol::block_on(async {
            let h = Harness::new();
            h.server_out
                .send_bytes(&encode_frame(b"{not json"))
                .unwrap();
            h.reply(json!({"jsonrpc":"2.0","method":"ok","params":null}));
            let incoming: Vec<_> = h.incoming.clone().take(1).collect().await;
            assert!(matches!(
                &incoming[0],
                IncomingMessage::Notification { method, .. } if method == "ok"
            ));
        });
    }
}
