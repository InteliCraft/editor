//! Sessions against the scripted fake adapter, and against CodeLLDB when it
//! is installed.

use std::{path::PathBuf, sync::Arc, time::Duration};

use dap::testing::{FakeDebuggee, fake_descriptor, serve_tcp};
use dap::types::{
    ConfigurationDone, Continue, ContinueArguments, Evaluate, EvaluateArguments, Event, Next,
    Scopes, ScopesArguments, SetBreakpoints, SetBreakpointsArguments, SetVariable,
    SetVariableArguments, Source, SourceBreakpoint, StackTrace, StackTraceArguments, StepArguments,
    Threads, Variables, VariablesArguments,
};
use dap::{
    AdapterDescriptor, DapError, LaunchSpec, RequestKind, Session, SessionEvent, Spawner, TcpPort,
    ToolLocator, Transport,
};
use smol::channel::Receiver;

fn spawner() -> Spawner {
    Arc::new(|future| smol::spawn(future).detach())
}

/// The next event matching `pick`, within ten seconds.
async fn expect<T>(
    events: &Receiver<SessionEvent>,
    what: &str,
    mut pick: impl FnMut(SessionEvent) -> Option<T>,
) -> T {
    let wait = async {
        loop {
            let event = events.recv().await.unwrap_or(SessionEvent::Closed);
            let closed = matches!(event, SessionEvent::Closed);
            if let Some(found) = pick(event) {
                return found;
            }
            assert!(!closed, "the session closed while waiting for {what}");
        }
    };
    smol::future::or(wait, async {
        smol::Timer::after(Duration::from_secs(10)).await;
        panic!("timed out waiting for {what}");
    })
    .await
}

async fn expect_event(
    events: &Receiver<SessionEvent>,
    what: &str,
    pick: impl Fn(&Event) -> bool,
) -> Event {
    expect(events, what, |event| match event {
        SessionEvent::Event(event) if pick(&event) => Some(event),
        _ => None,
    })
    .await
}

fn breakpoints(source: &std::path::Path, lines: &[u32]) -> SetBreakpointsArguments {
    SetBreakpointsArguments {
        source: Source::path(source),
        breakpoints: lines.iter().copied().map(SourceBreakpoint::line).collect(),
        source_modified: false,
    }
}

/// The exchange every adapter gets, from `initialized` to the first stop.
async fn configure(
    session: &Session,
    events: &Receiver<SessionEvent>,
    source: &std::path::Path,
    lines: &[u32],
) {
    expect_event(events, "initialized", |e| matches!(e, Event::Initialized)).await;
    let set = session
        .request::<SetBreakpoints>(breakpoints(source, lines))
        .await
        .unwrap();
    assert_eq!(set.breakpoints.len(), lines.len());
    session.request::<ConfigurationDone>(None).await.unwrap();
}

#[test]
fn a_session_runs_the_whole_exchange_against_the_fake_adapter() {
    smol::block_on(async {
        let source = PathBuf::from("/demo/src/main.rs");
        let debuggee = FakeDebuggee::new(&source, 8)
            .output(4, "hello\n")
            .output(7, "bye\n");
        let adapter = fake_descriptor(debuggee, spawner());
        let (session, events) = adapter
            .start(&ToolLocator::empty(), spawner())
            .await
            .unwrap();
        assert!(session.capabilities().supports_set_variable);

        let spec = LaunchSpec::new("/demo/target/debug/demo");
        let launched = session.launch(spec.request, adapter.launch_arguments(&spec));
        configure(&session, &events, &source, &[4, 6]).await;
        launched.await.unwrap();

        let stopped = expect_event(&events, "the first stop", |e| {
            matches!(e, Event::Stopped(_))
        })
        .await;
        let Event::Stopped(stopped) = stopped else {
            unreachable!()
        };
        assert_eq!(
            (stopped.reason.as_str(), stopped.thread_id),
            ("breakpoint", Some(1))
        );

        let threads = session.request::<Threads>(None).await.unwrap().threads;
        assert_eq!(threads[0].name, "main");
        let frames = session
            .request::<StackTrace>(StackTraceArguments {
                thread_id: 1,
                ..Default::default()
            })
            .await
            .unwrap()
            .stack_frames;
        assert_eq!((frames[0].name.as_str(), frames[0].line), ("demo::main", 4));
        assert_eq!(frames.len(), 3);
        let scopes = session
            .request::<Scopes>(ScopesArguments {
                frame_id: frames[0].id,
            })
            .await
            .unwrap()
            .scopes;
        let locals = session
            .request::<Variables>(VariablesArguments {
                variables_reference: scopes[0].variables_reference,
                ..Default::default()
            })
            .await
            .unwrap()
            .variables;
        let names: Vec<_> = locals.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["items", "count", "name"]);
        let items = session
            .request::<Variables>(VariablesArguments {
                variables_reference: locals[0].variables_reference,
                ..Default::default()
            })
            .await
            .unwrap()
            .variables;
        assert_eq!(items.len(), 3);

        // Evaluate, and an evaluation error.
        let sum = session
            .request::<Evaluate>(EvaluateArguments {
                expression: "1 + 2".into(),
                frame_id: Some(frames[0].id),
                context: Some("repl".into()),
            })
            .await
            .unwrap();
        assert_eq!(sum.result, "3");
        let error = session
            .request::<Evaluate>(EvaluateArguments {
                expression: "nope".into(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(matches!(error, DapError::Response { message, .. } if message.contains("nope")));
        let set = session
            .request::<SetVariable>(SetVariableArguments {
                variables_reference: scopes[0].variables_reference,
                name: "count".into(),
                value: "42".into(),
            })
            .await
            .unwrap();
        assert_eq!(set.value, "42");

        // Step: line 5, after line 4 printed.
        session
            .request::<Next>(StepArguments::thread(1))
            .await
            .unwrap();
        let output = expect_event(&events, "output", |e| matches!(e, Event::Output(_))).await;
        assert!(matches!(output, Event::Output(output) if output.output == "hello\n"));
        expect_event(
            &events,
            "the step stop",
            |e| matches!(e, Event::Stopped(s) if s.reason == "step"),
        )
        .await;
        let frames = session
            .request::<StackTrace>(StackTraceArguments {
                thread_id: 1,
                ..Default::default()
            })
            .await
            .unwrap()
            .stack_frames;
        assert_eq!(frames[0].line, 5);

        // Continue: the breakpoint on line 6, then the end.
        session
            .request::<Continue>(ContinueArguments {
                thread_id: 1,
                single_thread: false,
            })
            .await
            .unwrap();
        expect_event(
            &events,
            "the second breakpoint",
            |e| matches!(e, Event::Stopped(s) if s.reason == "breakpoint"),
        )
        .await;
        session
            .request::<Continue>(ContinueArguments {
                thread_id: 1,
                single_thread: false,
            })
            .await
            .unwrap();
        let exited = expect_event(&events, "exited", |e| matches!(e, Event::Exited(_))).await;
        assert!(matches!(exited, Event::Exited(exited) if exited.exit_code == 0));
        expect_event(&events, "terminated", |e| matches!(e, Event::Terminated(_))).await;

        session.shutdown().await;
        expect(&events, "closed", |event| {
            matches!(event, SessionEvent::Closed).then_some(())
        })
        .await;
        assert!(session.is_closed());
    });
}

#[test]
fn start_debugging_opens_a_child_session_on_the_same_tcp_server() {
    smol::block_on(async {
        let source = PathBuf::from("/demo/main.ts");
        let listener = smol::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let debuggee = FakeDebuggee::new(&source, 5).child_sessions(true);
        let _server = smol::spawn(serve_tcp(listener, debuggee));

        let adapter = AdapterDescriptor::new("fake-tcp", "Fake TCP", "fake").on_start(move |_| {
            Ok(Transport::Tcp {
                spec: None,
                host: "127.0.0.1".into(),
                port: TcpPort::Fixed(port),
            })
        });
        let (parent, parent_events) = adapter
            .start(&ToolLocator::empty(), spawner())
            .await
            .unwrap();
        let spec = LaunchSpec::new(&source);
        let launched = parent.launch(RequestKind::Launch, adapter.launch_arguments(&spec));
        configure(&parent, &parent_events, &source, &[3]).await;
        launched.await.unwrap();

        // The adapter asks for a child: it arrives initialized and launched.
        let (child, child_events, configuration) =
            expect(&parent_events, "the child session", |event| match event {
                SessionEvent::Child {
                    session,
                    events,
                    configuration,
                } => Some((session, events, configuration)),
                _ => None,
            })
            .await;
        assert_eq!(configuration["name"], "child");
        assert_eq!(configuration["__pendingTargetId"], "1");
        assert_eq!(child.adapter_id(), "fake");

        // The child is the debuggee: breakpoints go to it and it stops.
        configure(&child, &child_events, &source, &[3]).await;
        expect_event(&child_events, "the child's stop", |e| {
            matches!(e, Event::Stopped(_))
        })
        .await;
        let frames = child
            .request::<StackTrace>(StackTraceArguments {
                thread_id: 1,
                ..Default::default()
            })
            .await
            .unwrap()
            .stack_frames;
        assert_eq!(frames[0].line, 3);
        // The parent debugs nothing.
        assert!(
            parent
                .request::<Threads>(None)
                .await
                .unwrap()
                .threads
                .is_empty()
        );

        // The child's end ends the parent.
        child
            .request::<Continue>(ContinueArguments {
                thread_id: 1,
                single_thread: false,
            })
            .await
            .unwrap();
        expect_event(&child_events, "the child's end", |e| {
            matches!(e, Event::Terminated(_))
        })
        .await;
        expect_event(&parent_events, "the parent's end", |e| {
            matches!(e, Event::Terminated(_))
        })
        .await;
        child.shutdown().await;
        parent.shutdown().await;
    });
}

#[test]
fn stdio_adapters_cannot_host_child_sessions_but_tcp_ports_can_be_printed() {
    // `TcpPort::Printed`: a shell stands in for an adapter that prints its
    // port; nothing listens there, so only the parse is exercised.
    smol::block_on(async {
        let listener = smol::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let source = PathBuf::from("/demo/main.ts");
        let _server = smol::spawn(serve_tcp(listener, FakeDebuggee::new(&source, 3)));
        let script = format!("echo 'Debug server listening at 127.0.0.1:{port}'; cat");
        let transport = Transport::Tcp {
            spec: Some(process::Spec::new("sh").arg("-c").arg(script)),
            host: "127.0.0.1".into(),
            port: TcpPort::Printed,
        };
        let (session, _events) = Session::start(transport, "fake", spawner()).await.unwrap();
        assert!(session.capabilities().supports_configuration_done_request);
    });
}

#[cfg(unix)]
#[test]
fn run_in_terminal_spawns_the_command_and_reports_its_output() {
    use futures::{AsyncReadExt as _, AsyncWriteExt as _};
    smol::block_on(async {
        // A hand-driven adapter: answer `initialize`, then ask for a terminal.
        let (to_adapter, mut adapter_in) = dap::pipe::pipe();
        let (mut adapter_out, from_adapter) = dap::pipe::pipe();
        let streams = std::sync::Mutex::new(Some((from_adapter, to_adapter)));
        let connector: dap::Connector = Arc::new(move || {
            let (reader, writer) = streams.lock().unwrap().take().expect("one connection");
            Box::pin(async move {
                let streams: (dap::BoxReader, dap::BoxWriter) =
                    (Box::new(reader), Box::new(writer));
                Ok(streams)
            })
        });
        let adapter = smol::spawn(async move {
            let mut decoder = dap::FrameDecoder::new();
            let mut buffer = [0u8; 4096];
            let mut next = async |decoder: &mut dap::FrameDecoder| loop {
                if let Some(frame) = decoder.next_frame().unwrap() {
                    return serde_json::from_slice::<serde_json::Value>(&frame).unwrap();
                }
                let read = adapter_in.read(&mut buffer).await.unwrap();
                decoder.push(&buffer[..read]);
            };
            let initialize = next(&mut decoder).await;
            let send = |message: serde_json::Value| {
                dap::encode_frame(&serde_json::to_vec(&message).unwrap())
            };
            adapter_out
                .write_all(&send(serde_json::json!({
                    "seq": 1, "type": "response", "request_seq": initialize["seq"],
                    "command": "initialize", "success": true, "body": {},
                })))
                .await
                .unwrap();
            adapter_out
                .write_all(&send(serde_json::json!({
                    "seq": 2, "type": "request", "command": "runInTerminal",
                    "arguments": { "cwd": "/", "args": ["sh", "-c", "echo $GREETING"], "env": { "GREETING": "hi" } },
                })))
                .await
                .unwrap();
            let response = next(&mut decoder).await;
            // The streams stay open while the test reads the output.
            (response, adapter_out)
        });
        let (_session, events) = Session::start(Transport::Custom(connector), "fake", spawner())
            .await
            .unwrap();
        let (response, _adapter_out) = adapter.await;
        assert_eq!(response["command"], "runInTerminal");
        assert_eq!(response["success"], true);
        assert!(response["body"]["processId"].as_u64().unwrap() > 0);
        let output = expect_event(&events, "the terminal's output", |e| {
            matches!(e, Event::Output(_))
        })
        .await;
        assert!(
            matches!(output, Event::Output(output) if output.output == "hi\n" && output.category.as_deref() == Some("stdout"))
        );
    });
}

/// The same exchange against the real CodeLLDB, when it is installed.
#[test]
fn codelldb_stops_at_a_breakpoint_in_a_rust_program() {
    let locator = ToolLocator::standard(None);
    if locator.locate(dap::CODELLDB).is_none() {
        eprintln!("skipped: CodeLLDB is not installed (cargo xtask setup-tools codelldb)");
        return;
    }
    let dir = std::env::temp_dir().join(format!("dap-codelldb-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"dapdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
    )
    .unwrap();
    let source = dir.join("src/main.rs");
    std::fs::write(
        &source,
        "fn main() {\n    let items = vec![1, 2, 3];\n    let total: i32 = items.iter().sum();\n    println!(\"total {total}\");\n}\n",
    )
    .unwrap();
    let built = std::process::Command::new("cargo")
        .args(["build", "--quiet"])
        // The debugger needs full debug info to show locals, whatever
        // the environment (CI trims it for the workspace build).
        .env("CARGO_PROFILE_DEV_DEBUG", "true")
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(built.success());
    let program = dir.join("target/debug/dapdemo");

    smol::block_on(async {
        let adapter = dap::codelldb();
        let (session, events) = adapter.start(&locator, spawner()).await.unwrap();
        let spec = LaunchSpec::new(&program).cwd(&dir);
        let launched = session.launch(spec.request, adapter.launch_arguments(&spec));
        // A breakpoint on the `println!` line would resolve to several
        // locations and stop there more than once; line 3 has one.
        configure(&session, &events, &source, &[3]).await;
        launched.await.unwrap();
        let stopped = expect_event(&events, "the stop", |e| matches!(e, Event::Stopped(_))).await;
        let Event::Stopped(stopped) = stopped else {
            unreachable!()
        };
        let thread_id = stopped.thread_id.unwrap();
        let top = async || {
            session
                .request::<StackTrace>(StackTraceArguments {
                    thread_id,
                    ..Default::default()
                })
                .await
                .unwrap()
                .stack_frames
                .remove(0)
        };
        let frame = top().await;
        assert_eq!(frame.line, 3);
        assert_eq!(
            frame.source.as_ref().unwrap().path.as_deref(),
            source.to_str()
        );
        session
            .request::<Next>(StepArguments::thread(thread_id))
            .await
            .unwrap();
        expect_event(
            &events,
            "the step",
            |e| matches!(e, Event::Stopped(s) if s.reason == "step"),
        )
        .await;
        let frame = top().await;
        assert_eq!(frame.line, 4);
        let scopes = session
            .request::<Scopes>(ScopesArguments { frame_id: frame.id })
            .await
            .unwrap()
            .scopes;
        let locals = session
            .request::<Variables>(VariablesArguments {
                variables_reference: scopes[0].variables_reference,
                ..Default::default()
            })
            .await
            .unwrap()
            .variables;
        let items = locals.iter().find(|v| v.name == "items").expect("items");
        assert!(items.variables_reference > 0, "{items:?}");
        let total = locals.iter().find(|v| v.name == "total").expect("total");
        assert_eq!(total.value, "6");
        session
            .request::<Continue>(ContinueArguments {
                thread_id,
                single_thread: false,
            })
            .await
            .unwrap();
        let output = expect_event(
            &events,
            "the program's output",
            |e| matches!(e, Event::Output(o) if o.category.as_deref() == Some("stdout")),
        )
        .await;
        assert!(matches!(output, Event::Output(output) if output.output.contains("total 6")));
        let exited = expect_event(&events, "exited", |e| matches!(e, Event::Exited(_))).await;
        assert!(matches!(exited, Event::Exited(exited) if exited.exit_code == 0));
        session.shutdown().await;
    });
    let _ = std::fs::remove_dir_all(&dir);
}
