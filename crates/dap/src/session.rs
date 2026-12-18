//! [`Session`]: one initialized connection to a debug adapter.
//!
//! [`Session::start`] connects over a [`Transport`], sends `initialize` and
//! returns the session with a receiver of [`SessionEvent`]s. The session
//! answers the adapter's reverse requests itself:
//!
//! - `startDebugging` opens another connection to the same adapter (a TCP
//!   server such as js-debug), initializes it, sends the `launch` or
//!   `attach` the adapter asked for, and reports the new session as
//!   [`SessionEvent::Child`].
//! - `runInTerminal` starts the command through `crates/process`, answers
//!   with its pid, and reports its output as `output` events.

use std::{
    fmt,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use futures::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, StreamExt as _, future::BoxFuture};
use process::{Killer, LineLog, Output, Spec};
use serde_json::{Map, Value};
use smol::channel::{self, Receiver, Sender};

use crate::client::{Client, DapError, Incoming};
use crate::types::{
    Capabilities, Disconnect, DisconnectArguments, Event, Initialize, InitializeArguments,
    OutputEvent, Request, RunInTerminalArguments, RunInTerminalResponse, StartDebuggingArguments,
};

/// The read half of an adapter connection.
pub type BoxReader = Box<dyn AsyncRead + Unpin + Send>;
/// The write half of an adapter connection.
pub type BoxWriter = Box<dyn AsyncWrite + Unpin + Send>;

/// Opens one more connection to an adapter. Each call is a new session's
/// stream.
pub type Connector =
    Arc<dyn Fn() -> BoxFuture<'static, Result<(BoxReader, BoxWriter)>> + Send + Sync>;

/// Runs a future to completion in the background: GPUI's background
/// executor in the app (`|future| executor.spawn(future).detach()`),
/// `smol::spawn(future).detach()` in tests.
pub type Spawner = Arc<dyn Fn(BoxFuture<'static, ()>) + Send + Sync>;

/// How long a TCP adapter gets to start listening.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The pause between connection attempts while it starts.
const CONNECT_RETRY: Duration = Duration::from_millis(50);
/// How long `initialize` may take.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `disconnect` may take in [`Session::shutdown`].
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Which port a TCP adapter listens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TcpPort {
    /// A known port.
    Fixed(u16),
    /// A free port this client picks. Every `${port}` in the adapter's
    /// arguments is replaced with it.
    Choose,
    /// The adapter picks, and prints the port at the end of a line of its
    /// stdout (`… listening at 127.0.0.1:41233`).
    Printed,
}

/// How to reach an adapter.
#[derive(Clone)]
pub enum Transport {
    /// Start `Spec` and speak DAP over its stdin and stdout (CodeLLDB).
    Stdio(Spec),
    /// Speak DAP over TCP, after starting `spec` when there is one
    /// (js-debug's `dapDebugServer.js`). Child sessions connect to the
    /// same address.
    Tcp {
        spec: Option<Spec>,
        host: String,
        port: TcpPort,
    },
    /// Streams from elsewhere: an adapter in this process.
    Custom(Connector),
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stdio(spec) => f.debug_tuple("Stdio").field(&spec.display()).finish(),
            Self::Tcp { spec, host, port } => f
                .debug_struct("Tcp")
                .field("spec", &spec.as_ref().map(Spec::display))
                .field("host", host)
                .field("port", port)
                .finish(),
            Self::Custom(_) => f.write_str("Custom"),
        }
    }
}

/// The adapter's process: killed when the last session using it is dropped.
struct AdapterProcess {
    _child: Mutex<smol::process::Child>,
    stderr: LineLog,
}

/// What a [`Session`] reports, in order. `Closed` comes last.
#[derive(Debug)]
#[non_exhaustive]
pub enum SessionEvent {
    /// An event from the adapter (or the output of a `runInTerminal`
    /// process).
    Event(Event),
    /// The adapter started a child session with `startDebugging`. It is
    /// initialized and its `launch`/`attach` is sent; the receiver sends its
    /// breakpoints and `configurationDone` when its `initialized` event
    /// arrives, exactly as for the first session.
    Child {
        session: Session,
        events: Receiver<SessionEvent>,
        /// The configuration the adapter asked to start; `name` is the
        /// target's title when present.
        configuration: Map<String, Value>,
    },
    /// The connection ended.
    Closed,
}

struct Inner {
    client: Client,
    adapter_id: String,
    capabilities: Mutex<Capabilities>,
    reconnect: Option<Connector>,
    spawner: Spawner,
    process: Option<Arc<AdapterProcess>>,
    terminals: Mutex<Vec<Killer>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.client.close();
        for terminal in self
            .terminals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            terminal.kill();
        }
    }
}

/// One initialized connection to a debug adapter. Clones share it; the
/// connection closes and the adapter process is killed when the last clone
/// (of this session and of its children) is dropped.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("adapter_id", &self.inner.adapter_id)
            .field("closed", &self.inner.client.is_closed())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Connects over `transport` and initializes the adapter as
    /// `adapter_id` (the `adapterID` of `initialize`). I/O runs on
    /// `spawner`.
    pub async fn start(
        transport: Transport,
        adapter_id: impl Into<String>,
        spawner: Spawner,
    ) -> Result<(Self, Receiver<SessionEvent>)> {
        let adapter_id = adapter_id.into();
        let connected = connect(transport, &spawner).await?;
        Self::open(
            connected.reader,
            connected.writer,
            adapter_id,
            connected.reconnect,
            connected.process,
            spawner,
        )
        .await
    }

    /// Boxed, with an explicit `Send` bound: a child session's `open` runs
    /// inside its parent's dispatch task, which `open` itself spawns.
    fn open(
        reader: BoxReader,
        writer: BoxWriter,
        adapter_id: String,
        reconnect: Option<Connector>,
        process: Option<Arc<AdapterProcess>>,
        spawner: Spawner,
    ) -> BoxFuture<'static, Result<(Self, Receiver<SessionEvent>)>> {
        Box::pin(async move {
            let (client, incoming, io) = Client::new(reader, writer);
            spawner(Box::pin(async move {
                if let Err(error) = io.await {
                    log::debug!("debug adapter connection ended: {error:#}");
                }
            }));
            let session = Self {
                inner: Arc::new(Inner {
                    client,
                    adapter_id: adapter_id.clone(),
                    capabilities: Mutex::default(),
                    reconnect,
                    spawner: spawner.clone(),
                    process,
                    terminals: Mutex::default(),
                }),
            };
            let (events_tx, events) = channel::unbounded();
            spawner(Box::pin(dispatch(
                Arc::downgrade(&session.inner),
                incoming,
                events_tx,
            )));
            let capabilities = session
                .inner
                .client
                .request_with_timeout::<Initialize>(
                    InitializeArguments::new(adapter_id),
                    Some(INITIALIZE_TIMEOUT),
                )
                .await
                .map_err(|error| session.explain(error))?;
            *session.lock_capabilities() = capabilities;
            Ok((session, events))
        })
    }

    /// An error with the adapter's last stderr lines attached.
    fn explain(&self, error: DapError) -> anyhow::Error {
        let stderr = self.stderr().join("\n");
        if stderr.is_empty() {
            anyhow!(error)
        } else {
            anyhow!("{error}\n{stderr}")
        }
    }

    fn lock_capabilities(&self) -> std::sync::MutexGuard<'_, Capabilities> {
        self.inner
            .capabilities
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// What the adapter supports, as of `initialize` and later
    /// `capabilities` events.
    pub fn capabilities(&self) -> Capabilities {
        self.lock_capabilities().clone()
    }

    /// The `adapterID` this session initialized with.
    pub fn adapter_id(&self) -> &str {
        &self.inner.adapter_id
    }

    /// The last lines the adapter process wrote to stderr.
    pub fn stderr(&self) -> Vec<String> {
        self.inner
            .process
            .as_ref()
            .map(|process| process.stderr.lines())
            .unwrap_or_default()
    }

    /// The message layer, for raw requests.
    pub fn client(&self) -> &Client {
        &self.inner.client
    }

    /// Whether the connection has ended.
    pub fn is_closed(&self) -> bool {
        self.inner.client.is_closed()
    }

    /// Sends a typed request. It is queued before this returns, so requests
    /// reach the adapter in call order.
    ///
    /// ```no_run
    /// # async fn demo(session: dap::Session) -> Result<(), dap::DapError> {
    /// use dap::types::{StackTrace, StackTraceArguments};
    /// let frames = session
    ///     .request::<StackTrace>(StackTraceArguments { thread_id: 1, ..Default::default() })
    ///     .await?
    ///     .stack_frames;
    /// # Ok(()) }
    /// ```
    pub fn request<R: Request>(
        &self,
        arguments: R::Arguments,
    ) -> impl Future<Output = Result<R::Response, DapError>> + Send + 'static {
        self.inner.client.request::<R>(arguments)
    }

    /// Sends `launch` or `attach` (`request`) with the adapter's own
    /// arguments. Adapters answer only after `configurationDone`, so do not
    /// await the future before the `initialized` event is handled.
    pub fn launch(
        &self,
        request: RequestKind,
        arguments: Value,
    ) -> impl Future<Output = Result<(), DapError>> + Send + 'static {
        let response = self
            .inner
            .client
            .request_raw(request.command(), arguments, None);
        async move { response.await.map(|_| ()) }
    }

    /// Ends the debuggee and the connection: `disconnect` (terminating the
    /// debuggee), then the stream is closed whether or not the adapter
    /// answered.
    pub async fn shutdown(&self) {
        if !self.inner.client.is_closed() {
            let _ = self
                .inner
                .client
                .request_with_timeout::<Disconnect>(
                    DisconnectArguments {
                        restart: false,
                        terminate_debuggee: Some(true),
                    },
                    Some(DISCONNECT_TIMEOUT),
                )
                .await;
        }
        self.inner.client.close();
        for terminal in self
            .inner
            .terminals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            terminal.kill();
        }
    }
}

/// Whether a debuggee is started or joined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RequestKind {
    #[default]
    Launch,
    Attach,
}

impl RequestKind {
    /// The DAP command.
    pub fn command(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Attach => "attach",
        }
    }
}

struct Connected {
    reader: BoxReader,
    writer: BoxWriter,
    reconnect: Option<Connector>,
    process: Option<Arc<AdapterProcess>>,
}

async fn connect(transport: Transport, spawner: &Spawner) -> Result<Connected> {
    match transport {
        Transport::Stdio(spec) => {
            let piped = process::spawn_piped(&spec)?;
            let stderr = LineLog::default();
            pump_stderr(piped.stderr, stderr.clone(), spawner);
            Ok(Connected {
                reader: Box::new(piped.stdout),
                writer: Box::new(piped.stdin),
                reconnect: None,
                process: Some(Arc::new(AdapterProcess {
                    _child: Mutex::new(piped.child),
                    stderr,
                })),
            })
        }
        Transport::Tcp { spec, host, port } => {
            let chosen = match port {
                TcpPort::Fixed(port) => Some(port),
                TcpPort::Choose => Some(free_port(&host)?),
                TcpPort::Printed => None,
            };
            let mut process = None;
            let mut printed = None;
            if let Some(mut spec) = spec {
                if let Some(port) = chosen {
                    for arg in &mut spec.args {
                        if let Some(text) = arg.to_str()
                            && text.contains("${port}")
                        {
                            *arg = text.replace("${port}", &port.to_string()).into();
                        }
                    }
                }
                let piped = process::spawn_piped(&spec)?;
                let stderr = LineLog::default();
                pump_stderr(piped.stderr, stderr.clone(), spawner);
                let (port_tx, port_rx) = channel::bounded(1);
                pump_stdout(piped.stdout, stderr.clone(), port_tx, spawner);
                printed = Some(port_rx);
                process = Some(Arc::new(AdapterProcess {
                    _child: Mutex::new(piped.child),
                    stderr,
                }));
            }
            let port = match chosen {
                Some(port) => port,
                None => {
                    let printed = printed.context("no adapter process to print its port")?;
                    smol::future::or(async { printed.recv().await.ok() }, async {
                        smol::Timer::after(CONNECT_TIMEOUT).await;
                        None
                    })
                    .await
                    .with_context(|| {
                        let lines = process.as_ref().map(|p| p.stderr.lines().join("\n"));
                        format!(
                            "the debug adapter did not print its port\n{}",
                            lines.unwrap_or_default()
                        )
                    })?
                }
            };
            let address = format!("{host}:{port}");
            let connector: Connector = Arc::new(move || {
                let address = address.clone();
                Box::pin(async move {
                    let stream = connect_tcp(&address).await?;
                    let (reader, writer): (BoxReader, BoxWriter) =
                        (Box::new(stream.clone()), Box::new(stream));
                    Ok((reader, writer))
                })
            });
            let (reader, writer) = connector().await.with_context(|| {
                let lines = process.as_ref().map(|p| p.stderr.lines().join("\n"));
                format!(
                    "cannot connect to the debug adapter\n{}",
                    lines.unwrap_or_default()
                )
            })?;
            Ok(Connected {
                reader,
                writer,
                reconnect: Some(connector),
                process,
            })
        }
        Transport::Custom(connector) => {
            let (reader, writer) = connector().await?;
            Ok(Connected {
                reader,
                writer,
                reconnect: Some(connector),
                process: None,
            })
        }
    }
}

/// Connects to `address`, retrying while the adapter starts listening.
async fn connect_tcp(address: &str) -> Result<smol::net::TcpStream> {
    let started = std::time::Instant::now();
    loop {
        match smol::net::TcpStream::connect(address).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) if started.elapsed() >= CONNECT_TIMEOUT => {
                return Err(error).with_context(|| format!("cannot connect to {address}"));
            }
            Err(_) => {
                smol::Timer::after(CONNECT_RETRY).await;
            }
        }
    }
}

/// A port nothing listens on right now.
fn free_port(host: &str) -> Result<u16> {
    let listener = std::net::TcpListener::bind((host, 0))
        .with_context(|| format!("cannot find a free port on {host}"))?;
    Ok(listener.local_addr()?.port())
}

fn pump_stderr(stderr: smol::process::ChildStderr, log: LineLog, spawner: &Spawner) {
    spawner(Box::pin(process::for_each_line(stderr, move |line| {
        log::debug!("debug adapter: {line}");
        log.push(line);
    })));
}

/// Reads a TCP adapter's stdout: the first port printed at the end of a
/// line is sent to `port`, and every line is kept with stderr.
fn pump_stdout(
    stdout: smol::process::ChildStdout,
    log: LineLog,
    port: Sender<u16>,
    spawner: &Spawner,
) {
    spawner(Box::pin(async move {
        let mut lines = futures::io::BufReader::new(stdout).lines();
        while let Some(Ok(line)) = lines.next().await {
            if let Some(found) = printed_port(&line) {
                let _ = port.try_send(found);
            }
            log::debug!("debug adapter: {line}");
            log.push(line);
        }
    }));
}

/// The port a line such as `Debug server listening at 127.0.0.1:8123` ends
/// with.
fn printed_port(line: &str) -> Option<u16> {
    let line = line.trim_end();
    let digits = line.len() - line.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let (before, port) = line.split_at(line.len() - digits);
    (before.ends_with(':') || before.ends_with(' '))
        .then(|| port.parse().ok())
        .flatten()
}

/// Forwards events and answers reverse requests until the connection ends.
/// It holds the session weakly, so dropping every [`Session`] closes the
/// connection.
async fn dispatch(inner: Weak<Inner>, incoming: Receiver<Incoming>, events: Sender<SessionEvent>) {
    while let Ok(message) = incoming.recv().await {
        let Some(inner) = inner.upgrade() else {
            break;
        };
        match message {
            Incoming::Event(event) => {
                if let Event::Capabilities(update) = &event {
                    inner
                        .capabilities
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .merge(&update.capabilities);
                }
                if events.send(SessionEvent::Event(event)).await.is_err() {
                    break;
                }
            }
            Incoming::Request {
                seq,
                command,
                arguments,
            } => {
                let result = match command.as_str() {
                    "startDebugging" => start_debugging(&inner, arguments, &events).await,
                    "runInTerminal" => run_in_terminal(&inner, arguments, &events),
                    other => Err(anyhow!("Intelicraft does not handle {other}")),
                };
                if let Err(error) = &result {
                    log::warn!("{command} failed: {error:#}");
                }
                let _ = inner
                    .client
                    .respond(seq, &command, result.map_err(|e| format!("{e:#}")));
            }
        }
    }
    let _ = events.send(SessionEvent::Closed).await;
}

/// `startDebugging`: a child session on the same adapter.
async fn start_debugging(
    inner: &Arc<Inner>,
    arguments: Value,
    events: &Sender<SessionEvent>,
) -> Result<Value> {
    let arguments: StartDebuggingArguments =
        serde_json::from_value(arguments).context("malformed startDebugging arguments")?;
    let request = match arguments.request.as_str() {
        "attach" => RequestKind::Attach,
        _ => RequestKind::Launch,
    };
    let connector = inner
        .reconnect
        .clone()
        .context("this adapter's transport cannot host child sessions")?;
    let (reader, writer) = connector().await?;
    let (child, child_events) = Session::open(
        reader,
        writer,
        inner.adapter_id.clone(),
        Some(connector),
        inner.process.clone(),
        inner.spawner.clone(),
    )
    .await?;
    let launched = child.launch(request, Value::Object(arguments.configuration.clone()));
    (inner.spawner)(Box::pin(async move {
        if let Err(error) = launched.await
            && error != DapError::ConnectionClosed
        {
            log::warn!("the child debug session did not start: {error}");
        }
    }));
    events
        .send(SessionEvent::Child {
            session: child,
            events: child_events,
            configuration: arguments.configuration,
        })
        .await
        .map_err(|_| anyhow!("nobody listens to this session"))?;
    Ok(Value::Object(Map::new()))
}

/// `runInTerminal`: the command runs as a child process of Intelicraft, its
/// output shown as `output` events.
fn run_in_terminal(
    inner: &Arc<Inner>,
    arguments: Value,
    events: &Sender<SessionEvent>,
) -> Result<Value> {
    let arguments: RunInTerminalArguments =
        serde_json::from_value(arguments).context("malformed runInTerminal arguments")?;
    let Some((program, args)) = arguments.args.split_first() else {
        bail!("runInTerminal without a command");
    };
    let mut spec = Spec::new(PathBuf::from(program)).args(args);
    if !arguments.cwd.is_empty() {
        spec = spec.cwd(&arguments.cwd);
    }
    for (name, value) in &arguments.env {
        spec = match value.as_str() {
            Some(value) => spec.env(name, value),
            None => spec.env_remove(name),
        };
    }
    let mut streaming = process::stream(&spec)?;
    let pid = streaming.pid();
    inner
        .terminals
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(streaming.killer());
    let io = std::mem::replace(&mut streaming.io, Box::pin(async {}));
    (inner.spawner)(io);
    let events = events.clone();
    (inner.spawner)(Box::pin(async move {
        // The process's stdin stays open until it exits.
        let _stdin = streaming.take_stdin();
        while let Ok(output) = streaming.output.recv().await {
            let (category, bytes) = match output {
                Output::Stdout(bytes) => ("stdout", bytes),
                Output::Stderr(bytes) => ("stderr", bytes),
                Output::Exited(_) => break,
            };
            let event = Event::Output(OutputEvent {
                category: Some(category.to_owned()),
                output: String::from_utf8_lossy(&bytes).into_owned(),
                ..OutputEvent::default()
            });
            if events.send(SessionEvent::Event(event)).await.is_err() {
                break;
            }
        }
    }));
    Ok(serde_json::to_value(RunInTerminalResponse {
        process_id: Some(pid),
        shell_process_id: None,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_read_from_the_end_of_a_line() {
        assert_eq!(
            printed_port("Debug server listening at 127.0.0.1:8123"),
            Some(8123)
        );
        assert_eq!(printed_port("Listening on port 4711\r"), Some(4711));
        assert_eq!(printed_port("js-debug v1.151.0"), None);
        assert_eq!(printed_port("ready"), None);
    }
}
