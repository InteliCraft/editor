//! A scripted debug adapter for tests and previews (feature
//! `test-support`).
//!
//! It speaks real framed DAP over any byte stream: in-process over
//! [`pipe`](crate::client::pipe::pipe) ([`fake_connector`],
//! [`fake_descriptor`]) or over TCP ([`serve_tcp`]). It "debugs" a
//! [`FakeDebuggee`]: a source file whose lines run from the first
//! breakpoint to `last_line`, in one thread `main` with three frames and
//! these locals:
//!
//! | Name | Type | Value |
//! | --- | --- | --- |
//! | `items` | `alloc::vec::Vec<i32, alloc::alloc::Global>` | `(3) vec![1, 2, 3]`, children `[0]`, `[1]`, `[2]` |
//! | `count` | `i32` | the number of steps taken so far |
//! | `name` | `&str` | `"intelicraft"` |
//!
//! Behaviour:
//!
//! - `launch` is answered and followed by `initialized`. `setBreakpoints`
//!   verifies every breakpoint up to `last_line`.
//! - `configurationDone` and `continue` run to the next breakpoint, or to
//!   the end: the remaining output, `exited`, `terminated`.
//! - `next` and `stepIn` move one line; `stepOut` runs like `continue`.
//! - `evaluate` knows the locals and sums of integers (`1 + 2`);
//!   `setVariable` changes `count` and `name`.
//! - With [`FakeDebuggee::child_sessions`], the first session behaves like
//!   js-debug's: it debugs nothing and asks for a child session with
//!   `startDebugging`; the child is the debuggee. The first session
//!   terminates when the child does.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use futures::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use serde_json::{Value, json};
use smol::channel::{self, Receiver, Sender};

use crate::adapter::AdapterDescriptor;
use crate::client::pipe::pipe;
use crate::framing::{FrameDecoder, encode_frame};
use crate::session::{BoxReader, BoxWriter, Connector, Spawner, Transport};

/// The registry id of [`fake_descriptor`].
pub const FAKE_ADAPTER: &str = "fake";

/// The variables reference of the locals scope.
const LOCALS: i64 = 100;
/// The variables reference of `items`.
const ITEMS: i64 = 101;
/// The marker js-debug puts in a child session's configuration.
const PENDING_TARGET: &str = "__pendingTargetId";

/// The program the fake adapter pretends to debug.
#[derive(Clone, Debug)]
pub struct FakeDebuggee {
    source: PathBuf,
    function: String,
    last_line: u32,
    output: Vec<(u32, String)>,
    exit_code: i64,
    child_sessions: bool,
    child_done: (Sender<()>, Receiver<()>),
}

impl FakeDebuggee {
    /// A debuggee whose function `demo::main` in `source` ends on the
    /// one-based line `last_line`.
    pub fn new(source: impl Into<PathBuf>, last_line: u32) -> Self {
        Self {
            source: source.into(),
            function: "demo::main".into(),
            last_line,
            output: Vec::new(),
            exit_code: 0,
            child_sessions: false,
            child_done: channel::unbounded(),
        }
    }

    /// The name of the top frame.
    pub fn function(mut self, function: impl Into<String>) -> Self {
        self.function = function.into();
        self
    }

    /// Text the debuggee writes to stdout when `line` has run.
    pub fn output(mut self, line: u32, text: impl Into<String>) -> Self {
        self.output.push((line, text.into()));
        self
    }

    /// The exit code reported at the end.
    pub fn exit_code(mut self, code: i64) -> Self {
        self.exit_code = code;
        self
    }

    /// Debug in a child session started with `startDebugging`, as js-debug
    /// does.
    pub fn child_sessions(mut self, child_sessions: bool) -> Self {
        self.child_sessions = child_sessions;
        self
    }

    /// The source file.
    pub fn source(&self) -> &Path {
        &self.source
    }
}

/// An in-process adapter per connection, run on `spawner`.
pub fn fake_connector(debuggee: FakeDebuggee, spawner: Spawner) -> Connector {
    Arc::new(move || {
        let (to_adapter, adapter_in) = pipe();
        let (adapter_out, from_adapter) = pipe();
        let debuggee = debuggee.clone();
        spawner(Box::pin(async move {
            if let Err(error) = run_fake_adapter(adapter_in, adapter_out, debuggee).await {
                log::debug!("the fake adapter stopped: {error:#}");
            }
        }));
        Box::pin(async move {
            let streams: (BoxReader, BoxWriter) = (Box::new(from_adapter), Box::new(to_adapter));
            Ok(streams)
        })
    })
}

/// The descriptor of an in-process fake adapter, registered as
/// [`FAKE_ADAPTER`]. It needs no installed tool.
pub fn fake_descriptor(debuggee: FakeDebuggee, spawner: Spawner) -> AdapterDescriptor {
    let connector = fake_connector(debuggee, spawner);
    AdapterDescriptor::new(FAKE_ADAPTER, "Fake Debugger", FAKE_ADAPTER)
        .on_start(move |_| Ok(Transport::Custom(connector.clone())))
}

/// Serves `debuggee` to every connection `listener` accepts, until the
/// listener fails. Spawn it.
pub async fn serve_tcp(listener: smol::net::TcpListener, debuggee: FakeDebuggee) {
    while let Ok((stream, _)) = listener.accept().await {
        let debuggee = debuggee.clone();
        smol::spawn(async move {
            let _ = run_fake_adapter(stream.clone(), stream, debuggee).await;
        })
        .detach();
    }
}

struct State {
    debuggee: FakeDebuggee,
    seq: i64,
    breakpoints: BTreeSet<u32>,
    /// The line the debuggee is stopped on; 0 before it starts.
    line: u32,
    steps: u32,
    name: String,
    count_override: Option<String>,
    /// This connection only hosts child sessions.
    parent: bool,
    /// This connection is a child session.
    child: bool,
    finished: bool,
    out: Vec<Value>,
}

impl State {
    fn event(&mut self, event: &str, body: Value) {
        self.seq += 1;
        self.out
            .push(json!({ "seq": self.seq, "type": "event", "event": event, "body": body }));
    }

    fn respond(&mut self, request: &Value, result: Result<Value, String>) {
        self.seq += 1;
        let mut response = json!({
            "seq": self.seq,
            "type": "response",
            "request_seq": request["seq"],
            "command": request["command"],
            "success": result.is_ok(),
        });
        match result {
            Ok(body) => response["body"] = body,
            Err(message) => response["message"] = Value::String(message),
        }
        self.out.push(response);
    }

    fn count(&self) -> String {
        self.count_override
            .clone()
            .unwrap_or_else(|| self.steps.to_string())
    }

    /// Prints what the lines in `from..=to` write.
    fn print(&mut self, from: u32, to: u32) {
        let texts: Vec<String> = self
            .debuggee
            .output
            .iter()
            .filter(|(line, _)| (from..=to).contains(line))
            .map(|(_, text)| text.clone())
            .collect();
        for text in texts {
            self.event("output", json!({ "category": "stdout", "output": text }));
        }
    }

    fn stop(&mut self, line: u32, reason: &str) {
        // The lines before `line` have run.
        self.print(self.line.max(1), line.saturating_sub(1));
        self.line = line;
        self.event(
            "stopped",
            json!({ "reason": reason, "threadId": 1, "allThreadsStopped": true }),
        );
    }

    fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.print(self.line.max(1), self.debuggee.last_line);
        self.event("exited", json!({ "exitCode": self.debuggee.exit_code }));
        self.event("terminated", Value::Null);
        if self.child {
            let _ = self.debuggee.child_done.0.try_send(());
        }
    }

    /// Runs to the next breakpoint after the current line, or to the end.
    fn resume(&mut self) {
        let next = self
            .breakpoints
            .iter()
            .copied()
            .find(|line| *line > self.line && *line <= self.debuggee.last_line);
        match next {
            Some(line) => self.stop(line, "breakpoint"),
            None => self.finish(),
        }
    }

    fn step(&mut self) {
        self.steps += 1;
        if self.line >= self.debuggee.last_line {
            self.finish();
        } else {
            self.stop(self.line + 1, "step");
        }
    }

    fn evaluate(&self, expression: &str) -> Result<Value, String> {
        let expression = expression.trim();
        let (result, type_name, reference) = match expression {
            "items" => ("(3) vec![1, 2, 3]".to_owned(), ITEMS_TYPE, ITEMS),
            "count" => (self.count(), "i32", 0),
            "name" => (format!("{:?}", self.name), "&str", 0),
            "items.len()" => ("3".to_owned(), "usize", 0),
            _ => {
                let sum: Option<i64> = expression
                    .split('+')
                    .map(|term| term.trim().parse::<i64>().ok())
                    .sum();
                match sum {
                    Some(sum) => (sum.to_string(), "i32", 0),
                    None => {
                        return Err(format!("use of undeclared identifier '{expression}'"));
                    }
                }
            }
        };
        Ok(json!({ "result": result, "type": type_name, "variablesReference": reference }))
    }

    fn handle(&mut self, request: &Value) -> bool {
        let arguments = &request["arguments"];
        match request["command"].as_str().unwrap_or_default() {
            "initialize" => self.respond(
                request,
                Ok(json!({
                    "supportsConfigurationDoneRequest": true,
                    "supportsConditionalBreakpoints": true,
                    "supportsLogPoints": true,
                    "supportsSetVariable": true,
                    "supportsTerminateRequest": true,
                    "supportsFunctionBreakpoints": true,
                })),
            ),
            "launch" | "attach" => {
                self.child = arguments.get(PENDING_TARGET).is_some();
                self.parent = self.debuggee.child_sessions && !self.child;
                self.respond(request, Ok(Value::Null));
                self.event("initialized", Value::Null);
            }
            "setBreakpoints" => {
                let ours = arguments["source"]["path"].as_str().map(Path::new)
                    == Some(self.debuggee.source.as_path());
                let lines: Vec<u32> = arguments["breakpoints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|breakpoint| breakpoint["line"].as_u64())
                    .map(|line| line as u32)
                    .collect();
                if ours {
                    self.breakpoints = lines.iter().copied().collect();
                }
                let last = self.debuggee.last_line;
                let breakpoints: Vec<Value> = lines
                    .iter()
                    .enumerate()
                    .map(|(ix, line)| {
                        json!({ "id": ix + 1, "verified": ours && *line <= last, "line": line })
                    })
                    .collect();
                self.respond(request, Ok(json!({ "breakpoints": breakpoints })));
            }
            "setFunctionBreakpoints" => {
                self.respond(request, Ok(json!({ "breakpoints": [] })));
            }
            "setExceptionBreakpoints" => self.respond(request, Ok(Value::Null)),
            "configurationDone" => {
                self.respond(request, Ok(Value::Null));
                if self.parent {
                    self.seq += 1;
                    self.out.push(json!({
                        "seq": self.seq,
                        "type": "request",
                        "command": "startDebugging",
                        "arguments": {
                            "request": "launch",
                            "configuration": {
                                "type": FAKE_ADAPTER,
                                "name": "child",
                                PENDING_TARGET: "1",
                            },
                        },
                    }));
                } else {
                    self.event("process", json!({ "name": self.debuggee.function }));
                    self.resume();
                }
            }
            "threads" => {
                let threads = if self.parent {
                    json!([])
                } else {
                    json!([{ "id": 1, "name": "main" }])
                };
                self.respond(request, Ok(json!({ "threads": threads })));
            }
            "stackTrace" => {
                let source = self.debuggee.source.clone();
                let name = source.file_name().map(|n| n.to_string_lossy().into_owned());
                self.respond(
                    request,
                    Ok(json!({
                        "stackFrames": [
                            {
                                "id": 1, "name": self.debuggee.function, "line": self.line, "column": 5,
                                "source": { "name": name, "path": source },
                            },
                            {
                                "id": 2, "name": "core::ops::function::FnOnce::call_once",
                                "line": 250, "column": 5, "presentationHint": "subtle",
                                "source": { "name": "function.rs", "path": "/rustc/library/core/src/ops/function.rs" },
                            },
                            {
                                "id": 3, "name": "std::rt::lang_start", "line": 199, "column": 5,
                                "presentationHint": "subtle",
                                "source": { "name": "rt.rs", "path": "/rustc/library/std/src/rt.rs" },
                            },
                        ],
                        "totalFrames": 3,
                    })),
                );
            }
            "scopes" => {
                let scopes = if arguments["frameId"] == 1 {
                    json!([
                        { "name": "Local", "variablesReference": LOCALS, "expensive": false },
                        { "name": "Static", "variablesReference": 0, "expensive": false },
                    ])
                } else {
                    json!([{ "name": "Local", "variablesReference": 0, "expensive": false }])
                };
                self.respond(request, Ok(json!({ "scopes": scopes })));
            }
            "variables" => {
                let variables = match arguments["variablesReference"].as_i64() {
                    Some(LOCALS) => json!([
                        {
                            "name": "items", "value": "(3) vec![1, 2, 3]", "type": ITEMS_TYPE,
                            "variablesReference": ITEMS, "evaluateName": "items",
                        },
                        {
                            "name": "count", "value": self.count(), "type": "i32",
                            "variablesReference": 0, "evaluateName": "count",
                        },
                        {
                            "name": "name", "value": format!("{:?}", self.name), "type": "&str",
                            "variablesReference": 0, "evaluateName": "name",
                        },
                    ]),
                    Some(ITEMS) => json!([
                        { "name": "[0]", "value": "1", "type": "i32", "variablesReference": 0 },
                        { "name": "[1]", "value": "2", "type": "i32", "variablesReference": 0 },
                        { "name": "[2]", "value": "3", "type": "i32", "variablesReference": 0 },
                    ]),
                    _ => json!([]),
                };
                self.respond(request, Ok(json!({ "variables": variables })));
            }
            "evaluate" => {
                let result = self.evaluate(arguments["expression"].as_str().unwrap_or_default());
                self.respond(request, result);
            }
            "setVariable" => {
                let value = arguments["value"].as_str().unwrap_or_default().to_owned();
                let result = match arguments["name"].as_str() {
                    Some("count") if value.parse::<i32>().is_ok() => {
                        self.count_override = Some(value.clone());
                        Ok(json!({ "value": value, "type": "i32", "variablesReference": 0 }))
                    }
                    Some("count") => Err(format!("'{value}' is not an i32")),
                    Some("name") => {
                        self.name = value.trim_matches('"').to_owned();
                        Ok(json!({
                            "value": format!("{:?}", self.name), "type": "&str", "variablesReference": 0,
                        }))
                    }
                    _ => Err("this variable cannot be changed".to_owned()),
                };
                self.respond(request, result);
            }
            "continue" | "stepOut" => {
                let body = if request["command"] == "continue" {
                    json!({ "allThreadsContinued": true })
                } else {
                    Value::Null
                };
                self.respond(request, Ok(body));
                self.event(
                    "continued",
                    json!({ "threadId": 1, "allThreadsContinued": true }),
                );
                self.resume();
            }
            "next" | "stepIn" => {
                self.respond(request, Ok(Value::Null));
                self.event(
                    "continued",
                    json!({ "threadId": 1, "allThreadsContinued": true }),
                );
                self.step();
            }
            "pause" => {
                self.respond(request, Ok(Value::Null));
                let line = self.line.max(1);
                self.stop(line, "pause");
            }
            "terminate" => {
                self.respond(request, Ok(Value::Null));
                self.finish();
            }
            "disconnect" => {
                self.respond(request, Ok(Value::Null));
                if !self.finished {
                    self.finished = true;
                    self.event("terminated", Value::Null);
                    if self.child {
                        let _ = self.debuggee.child_done.0.try_send(());
                    }
                }
                return true;
            }
            other => self.respond(request, Err(format!("unknown command {other}"))),
        }
        false
    }
}

const ITEMS_TYPE: &str = "alloc::vec::Vec<i32, alloc::alloc::Global>";

/// Run the fake adapter on one connection until `disconnect` or the end of
/// input.
pub async fn run_fake_adapter<R, W>(
    mut reader: R,
    mut writer: W,
    debuggee: FakeDebuggee,
) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let child_done = debuggee.child_done.1.clone();
    let mut state = State {
        debuggee,
        seq: 0,
        breakpoints: BTreeSet::new(),
        line: 0,
        steps: 0,
        name: "intelicraft".into(),
        count_override: None,
        parent: false,
        child: false,
        finished: false,
        out: Vec::new(),
    };
    let mut decoder = FrameDecoder::new();
    let mut buffer = vec![0u8; 8192];
    loop {
        while let Some(frame) = decoder.next_frame()? {
            let message: Value = serde_json::from_slice(&frame)?;
            // Responses to `startDebugging` need no handling.
            let done = message["type"] == "request" && state.handle(&message);
            for reply in std::mem::take(&mut state.out) {
                writer
                    .write_all(&encode_frame(&serde_json::to_vec(&reply)?))
                    .await?;
            }
            writer.flush().await?;
            if done {
                let _ = writer.close().await;
                return Ok(());
            }
        }
        enum Wake {
            Read(std::io::Result<usize>),
            ChildDone,
        }
        let wake = if state.parent && !state.finished {
            smol::future::or(
                async { Wake::Read(reader.read(&mut buffer).await) },
                async {
                    match child_done.recv().await {
                        Ok(()) => Wake::ChildDone,
                        Err(_) => std::future::pending().await,
                    }
                },
            )
            .await
        } else {
            Wake::Read(reader.read(&mut buffer).await)
        };
        match wake {
            Wake::Read(read) => {
                let read = read?;
                if read == 0 {
                    return Ok(());
                }
                decoder.push(&buffer[..read]);
            }
            Wake::ChildDone => {
                state.finished = true;
                state.event("terminated", Value::Null);
                for reply in std::mem::take(&mut state.out) {
                    writer
                        .write_all(&encode_frame(&serde_json::to_vec(&reply)?))
                        .await?;
                }
                writer.flush().await?;
            }
        }
    }
}
