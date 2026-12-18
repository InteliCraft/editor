//! Debugging TypeScript on Node.js, Deno and Bun through the real adapters:
//! each run stops at a breakpoint in `main.ts` and shows the local `total`.
//!
//! Run with `cargo test -p toolchain --features dap --test js_debug`. Each
//! test is skipped, with a message, when its runtime or adapter is missing
//! (`cargo xtask setup-tools js-debug bun-vscode`).

use std::{path::Path, sync::Arc, time::Duration};

use dap::types::{
    ConfigurationDone, Event, Scopes, ScopesArguments, SetBreakpoints, SetBreakpointsArguments,
    Source, SourceBreakpoint, StackTrace, StackTraceArguments, Variables, VariablesArguments,
};
use dap::{Session, SessionEvent, Spawner, StartError, ToolLocator};
use smol::channel::{Receiver, Sender};
use toolchain::ToolDirs;
use toolchain::debug::{JsLaunch, bun_adapter, js_debug_adapter, launch_target};
use toolchain::js::Runtime;

const SOURCE: &str = "function add(a: number, b: number): number {\n  const total = a + b;\n  return total;\n}\n\nconsole.log(\"sum\", add(2, 3));\n";
/// `return total;`
const BREAKPOINT_LINE: u32 = 3;

async fn deadline<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(60)).await;
        None
    })
    .await
    .unwrap_or_else(|| panic!("timed out waiting for {what}"))
}

/// Forwards `events` of `session` into one channel, so child sessions
/// (`startDebugging`) are handled with their parent.
fn forward(session: Session, events: Receiver<SessionEvent>, all: Sender<(Session, SessionEvent)>) {
    smol::spawn(async move {
        while let Ok(event) = events.recv().await {
            let closed = matches!(event, SessionEvent::Closed);
            if all.send((session.clone(), event)).await.is_err() || closed {
                break;
            }
        }
    })
    .detach();
}

fn debug_stops_at_breakpoint(runtime: Runtime, project_files: &[(&str, &str)]) {
    if runtime.find(&ToolDirs::detect()).is_none() {
        eprintln!("skipped: {} is not installed", runtime.display_name());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (name, text) in project_files {
        std::fs::write(root.join(name), text).unwrap();
    }
    let program = root.join("main.ts");
    std::fs::write(&program, SOURCE).unwrap();

    let mut launch = JsLaunch::new(&program);
    launch.cwd = Some(root.clone());
    let (adapter_id, spec) = launch_target(runtime, &launch);
    let adapter = if adapter_id == toolchain::debug::BUN_DEBUG {
        bun_adapter()
    } else {
        js_debug_adapter()
    };
    let locator = ToolLocator::standard(ToolDirs::detect().user_root().map(Path::to_path_buf));

    smol::block_on(async {
        let spawner: Spawner = Arc::new(|future| smol::spawn(future).detach());
        let (session, events) = match adapter.start(&locator, spawner).await {
            Ok(started) => started,
            Err(StartError::NotInstalled { tool, .. }) => {
                eprintln!("skipped: {tool} is not installed; run `cargo xtask setup-tools {tool}`");
                return;
            }
            Err(error) => panic!("{} does not start: {error:#}", adapter.name()),
        };
        let launched = session.launch(spec.request, adapter.launch_arguments(&spec));
        let (all_tx, all) = smol::channel::unbounded();
        forward(session.clone(), events, all_tx.clone());
        let mut sessions = vec![session.clone()];

        let total = deadline("a stop with `total`", async {
            loop {
                let (from, event) = all.recv().await.expect("sessions end");
                match event {
                    SessionEvent::Event(Event::Initialized) => {
                        from.request::<SetBreakpoints>(SetBreakpointsArguments {
                            source: Source::path(&program),
                            breakpoints: vec![SourceBreakpoint::line(BREAKPOINT_LINE)],
                            source_modified: false,
                        })
                        .await
                        .unwrap();
                        from.request::<ConfigurationDone>(None).await.unwrap();
                    }
                    SessionEvent::Child {
                        session: child,
                        events,
                        configuration,
                    } => {
                        eprintln!("child session: {:?}", configuration.get("name"));
                        sessions.push(child.clone());
                        forward(child, events, all_tx.clone());
                    }
                    SessionEvent::Event(Event::Stopped(stopped)) => {
                        eprintln!("stopped: {}", stopped.reason);
                        let frames = from
                            .request::<StackTrace>(StackTraceArguments {
                                thread_id: stopped.thread_id.unwrap_or(1),
                                ..Default::default()
                            })
                            .await
                            .unwrap()
                            .stack_frames;
                        let frame = &frames[0];
                        eprintln!("frame: {} line {}", frame.name, frame.line);
                        assert_eq!(frame.line, BREAKPOINT_LINE);
                        let scopes = from
                            .request::<Scopes>(ScopesArguments { frame_id: frame.id })
                            .await
                            .unwrap()
                            .scopes;
                        let variables = from
                            .request::<Variables>(VariablesArguments {
                                variables_reference: scopes[0].variables_reference,
                                ..Default::default()
                            })
                            .await
                            .unwrap()
                            .variables;
                        let found: Vec<_> = variables
                            .iter()
                            .map(|v| format!("{} = {}", v.name, v.value))
                            .collect();
                        eprintln!("locals: {found:?}");
                        if let Some(total) = variables.iter().find(|v| v.name == "total") {
                            return total.value.clone();
                        }
                    }
                    SessionEvent::Event(Event::Output(output)) => {
                        eprint!("output: {}", output.output);
                    }
                    SessionEvent::Closed if sessions.iter().all(Session::is_closed) => {
                        panic!("every session closed before the breakpoint was hit");
                    }
                    _ => {}
                }
            }
        })
        .await;
        assert_eq!(total, "5");
        for session in sessions.iter().rev() {
            deadline("shutdown", session.shutdown()).await;
        }
        drop(launched);
    });
}

#[test]
fn node_stops_at_a_breakpoint_in_typescript() {
    debug_stops_at_breakpoint(
        Runtime::Node,
        &[("package.json", "{ \"type\": \"module\" }")],
    );
}

#[test]
fn deno_stops_at_a_breakpoint_in_typescript() {
    debug_stops_at_breakpoint(Runtime::Deno, &[("deno.json", "{}")]);
}

#[test]
fn bun_stops_at_a_breakpoint_in_typescript() {
    debug_stops_at_breakpoint(Runtime::Bun, &[("package.json", "{}")]);
}
