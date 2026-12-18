# Debugger and external tools

Intelicraft debugs through the Debug Adapter Protocol (DAP). It does not
ship the adapters: `cargo xtask setup-tools` installs pinned,
sha256-checked releases into `.cache/tools/<name>/<version>` (with a
`current` link), and release builds install the same versions into the
user's data directory on request.

| Tool | Version | Licence | Debugs |
|---|---|---|---|
| CodeLLDB (`codelldb`) | 1.12.3 | MIT (bundles LLVM lldb, Apache-2.0 WITH LLVM-exception) | Rust (and C/C++) |
| vscode-js-debug (`js-debug`) | 1.151.0 | MIT | Node.js, Deno |
| Bun for VS Code (`bun-vscode`) | 0.0.32 | MIT | Bun |

```sh
cargo xtask setup-tools            # all of them
cargo xtask setup-tools codelldb   # one
```

## Notes

- CodeLLDB runs as `extension/adapter/codelldb` over stdio and loads
  rustc's LLDB formatters from the active toolchain's sysroot by itself,
  so `Vec`, `String` and `HashMap` show their contents.
- js-debug runs as `node js-debug/src/dapDebugServer.js <port>`: a TCP
  DAP server that starts child sessions with the `startDebugging` reverse
  request. Deno is debugged through it with `runtimeExecutable: "deno"`
  and `--inspect-wait`.
- Bun speaks the WebKit inspector protocol, which js-debug cannot drive.
  Its adapter is bundled inside the extension's `dist/extension.js`, so
  Intelicraft runs it through a small host script under `bun`.

## dap API

`crates/dap` is the protocol client. It has no GPUI dependency: background
futures run on a `Spawner` the caller passes. `crates/debugger` (the
session entity, the Debug tool window, the editor integration) sits on
top of it and owns the adapter registry of the running app.

### Describing an adapter

```rust
use dap::{AdapterDescriptor, LaunchSpec, RequestKind, TcpPort, Transport};

// id (registry key), display name, DAP `adapterID`.
AdapterDescriptor::new("js-debug", "JavaScript Debugger", "pwa-node")
    // Directory under the tools dirs (`.cache/tools/<tool>/current`).
    // Without `.tool(..)` the start closure gets `None` (adapter on PATH).
    .tool("js-debug")
    // How to reach it, given the located tool dir.
    .on_start(|tool: Option<&std::path::Path>| -> anyhow::Result<Transport> {
        let server = tool.unwrap().join("js-debug/src/dapDebugServer.js");
        Ok(Transport::Tcp {
            spec: Some(process::Spec::new("node").arg(server).arg("${port}")),
            host: "127.0.0.1".into(),
            port: TcpPort::Choose, // free port, substituted for `${port}`
        })
    })
    // The adapter's own launch/attach arguments. `spec.extra` is merged
    // over the result afterwards.
    .on_launch(|spec: &LaunchSpec| serde_json::json!({
        "type": "pwa-node", "program": spec.program, "args": spec.args,
        "cwd": spec.cwd, "env": spec.env_object(),
    }));
```

- `Transport::Stdio(Spec)`: spawn and speak over stdin/stdout (CodeLLDB,
  Bun's host script).
- `Transport::Tcp { spec: Option<Spec>, host, port }` with
  `TcpPort::Fixed(u16)`, `TcpPort::Choose` (we pick a free port and
  replace `${port}` in the spec's arguments) or `TcpPort::Printed` (the
  adapter prints `…:<port>` at the end of a stdout line). The connection
  is retried for 15 s while the server starts.
- `Transport::Custom(Connector)`: streams from this process (tests).
- `LaunchSpec { request: RequestKind::{Launch, Attach}, program, args,
  cwd, env, stop_on_entry, extra }` with builders `LaunchSpec::new(program)
  .args(..).cwd(..).env(k, v).stop_on_entry(b).extra(name, json)`.
  `dap::default_launch(&spec)` builds the common `program/args/cwd/env/
  stopOnEntry` object.
- `AdapterRegistry::{new, builtin, register, get, iter}`; `builtin()`
  holds `dap::codelldb()` (id `dap::CODELLDB`).
- `ToolLocator::standard(user_tools_dir)` finds `<tool>/current`: the
  Settings override (`set_override(tool, Some(path))`), then a dev
  checkout's `.cache/tools`, then the user data dir.

### A session

```rust
let (session, events) = descriptor.start(&locator, spawner).await?; // spawn/connect + `initialize`
//   Err(StartError::NotInstalled { adapter, tool }) → "Debugger is not configured"
let launched = session.launch(spec.request, descriptor.launch_arguments(&spec)); // queued now
// events: smol Receiver<SessionEvent>
//   SessionEvent::Event(dap::types::Event::{Initialized, Stopped, Continued, Exited,
//       Terminated, Output, Breakpoint, Thread, Module, Process, Capabilities, Other})
//   SessionEvent::Child { session, events, configuration }   // `startDebugging`
//   SessionEvent::Closed
session.request::<dap::types::SetBreakpoints>(args).await?;   // any typed request
session.request::<dap::types::ConfigurationDone>(None).await?;
session.capabilities(); session.stderr(); session.shutdown().await;
```

- Requests are marker types in `dap::types` implementing `Request`
  (`COMMAND`, `Arguments`, `Response`): `Initialize, Launch, Attach,
  ConfigurationDone, Disconnect, Terminate, SetBreakpoints,
  SetFunctionBreakpoints, SetExceptionBreakpoints, Continue, Next, StepIn,
  StepOut, Pause, Threads, StackTrace, Scopes, Variables, Evaluate,
  SetVariable`. Anything else: `session.client().request_raw(command,
  json, timeout)`.
- Reverse requests are answered inside `Session`. `startDebugging` opens
  another connection to the same TCP server, sends `initialize` and the
  requested `launch`/`attach` with the adapter's configuration, and
  reports `SessionEvent::Child`; the receiver configures the child
  (breakpoints, `configurationDone`) on its `initialized` event like any
  session. `runInTerminal` spawns the command through `crates/process`,
  answers with its pid and forwards its output as `output` events.
- `dap::testing` (feature `test-support`): `FakeDebuggee`,
  `fake_descriptor`, `fake_connector`, `serve_tcp`: a scripted adapter
  with one thread, three frames and the locals `items`, `count`, `name`;
  `FakeDebuggee::child_sessions(true)` makes it behave like js-debug.

### Plugging a run configuration kind into the debugger

`crates/debugger` owns the app's registry and maps run configurations to
adapters through launchers:

```rust
// Once at startup, after `debugger::init(cx)`:
debugger::adapters(cx).register(my_descriptor);      // &mut dap::AdapterRegistry
debugger::register_launcher(cx, |config: &run::RunConfiguration, root: &Path, cx: &mut App|
    -> Option<Task<anyhow::Result<debugger::DebugTarget>>> {
    // Return None when the configuration is not yours. The task may
    // build first (the Cargo launcher runs `cargo build` in it).
    let settings = config.kind.js_settings()?;
    let spec = dap::LaunchSpec::new(root.join(&settings.script)).cwd(root);
    Some(Task::ready(Ok(debugger::DebugTarget::new("js-debug", spec))))
});
```

- `DebugTarget::new(adapter_id, LaunchSpec)`; launchers are asked newest
  first, and the Cargo launcher (bin and test configurations, CodeLLDB)
  is built in.
- A configuration is debuggable (the widget's Debug button, the gutter
  popup's "Debug 'X'") when `RunController::set_debuggable(predicate)`
  says so; `debugger` installs a predicate that asks the launchers'
  companions registered with `debugger::register_debuggable(cx, |config|
  bool)`. Register one next to each launcher.
- Child sessions need nothing from the adapter's author: the debugger's
  `DebugSession` adopts every `SessionEvent::Child`, sends it the
  breakpoints and shows its threads.
- Tests and previews without an installed adapter: with the `debugger`
  feature `test-support`, `debugger::testing::fake_target(FakeDebuggee, cx)`
  registers the scripted adapter and returns the `DebugTarget` to pass to
  `DebuggerController::start_session`. The `debug` snapshot scene and
  `crates/app/tests/debug.rs` use it.
- The protocol session is `dap::Session`; `debugger::DebugSession` is the
  GPUI entity (state machine, per-stop caches) a Debug tab shows.
