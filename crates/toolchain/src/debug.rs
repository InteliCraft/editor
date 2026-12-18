//! The JavaScript debug adapters (feature `dap`):
//!
//! - **Node.js** and **Deno**: vscode-js-debug's DAP server
//!   (`node js-debug/src/dapDebugServer.js <port>`), launch type
//!   `pwa-node`. Each target is a child session the server opens with
//!   `startDebugging`. TypeScript runs through Node's type stripping; Deno
//!   is started by js-debug as the runtime (`deno run --inspect-wait`) and
//!   attached on its inspector port, as Deno documents for VS Code.
//! - **Bun**: Bun speaks the WebKit inspector protocol, which js-debug
//!   cannot drive. Its own adapter is bundled in the bun-vscode extension;
//!   `tools/bun-debug-host/host.js`, run with `bun`, hosts it on stdio.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use dap::{AdapterDescriptor, LaunchSpec, TcpPort, Transport};
use serde_json::{Value, json};

use crate::js::Runtime;
use crate::resolve::ToolDirs;

/// The registry id of js-debug (Node.js and Deno).
pub const JS_DEBUG: &str = "js-debug";
/// The registry id of Bun's adapter.
pub const BUN_DEBUG: &str = "bun";

/// The host script for Bun's adapter, written next to the installed
/// extension when the adapter starts.
const BUN_HOST: &str = include_str!("../../../tools/bun-debug-host/host.js");
const BUN_HOST_FILE: &str = "intelicraft-bun-debug-host.js";

fn runtime(runtime: Runtime) -> PathBuf {
    runtime
        .find(&ToolDirs::detect())
        .unwrap_or_else(|| PathBuf::from(runtime.executable()))
}

/// vscode-js-debug, for Node.js and Deno.
pub fn js_debug_adapter() -> AdapterDescriptor {
    AdapterDescriptor::new(JS_DEBUG, "JavaScript Debugger", "pwa-node")
        .tool("js-debug")
        .on_start(|tool| {
            let tool = tool.context("js-debug is not installed")?;
            let server = tool.join("js-debug/src/dapDebugServer.js");
            Ok(Transport::Tcp {
                spec: Some(
                    process::Spec::new(runtime(Runtime::Node))
                        .arg(server)
                        .arg("${port}")
                        .arg("127.0.0.1"),
                ),
                host: "127.0.0.1".into(),
                port: TcpPort::Choose,
            })
        })
        .on_launch(|spec| {
            let mut arguments = json!({
                "type": "pwa-node",
                "request": "launch",
                "name": spec.program.file_name().map(|n| n.to_string_lossy().into_owned()),
                "program": spec.program,
                "args": spec.args,
                "stopOnEntry": spec.stop_on_entry,
                "console": "internalConsole",
                "sourceMaps": true,
                "skipFiles": ["<node_internals>/**"],
            });
            if let Some(cwd) = &spec.cwd {
                arguments["cwd"] = json!(cwd);
            }
            if !spec.env.is_empty() {
                arguments["env"] = spec.env_object();
            }
            arguments
        })
}

/// Bun's adapter, hosted on stdio by `bun`.
pub fn bun_adapter() -> AdapterDescriptor {
    AdapterDescriptor::new(BUN_DEBUG, "Bun Debugger", "bun")
        .tool("bun-vscode")
        .on_start(|tool| {
            let tool = tool.context("the Bun debugger is not installed")?;
            let extension = tool.join("extension/dist/extension.js");
            let host = write_bun_host(tool)?;
            Ok(Transport::Stdio(
                process::Spec::new(runtime(Runtime::Bun))
                    .arg(host)
                    .arg(extension),
            ))
        })
        .on_launch(|spec| {
            let mut arguments = json!({
                "type": "bun",
                "request": "launch",
                "program": spec.program,
                "args": spec.args,
                "runtime": runtime(Runtime::Bun),
                "stopOnEntry": spec.stop_on_entry,
                "watchMode": false,
            });
            if let Some(cwd) = &spec.cwd {
                arguments["cwd"] = json!(cwd);
            }
            if !spec.env.is_empty() {
                arguments["env"] = spec.env_object();
            }
            arguments
        })
}

/// Writes the Bun host script into the extension's directory (unless it is
/// already there, unchanged) and returns its path.
fn write_bun_host(tool: &Path) -> Result<PathBuf> {
    let path = tool.join(BUN_HOST_FILE);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(BUN_HOST) {
        std::fs::write(&path, BUN_HOST).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// What to debug with a JavaScript runtime.
#[derive(Clone, Debug, Default)]
pub struct JsLaunch {
    /// The script, absolute.
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Options to the runtime (`--experimental-…`, `-A`).
    pub runtime_args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// The interpreter; the runtime on `PATH` when unset.
    pub interpreter: Option<PathBuf>,
    /// Deno's subcommand, `run` (the default) or `test`.
    pub command: Option<String>,
}

impl JsLaunch {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    fn spec(&self) -> LaunchSpec {
        let mut spec = LaunchSpec::new(&self.program).args(self.args.iter().cloned());
        if let Some(cwd) = &self.cwd {
            spec = spec.cwd(cwd);
        }
        self.env
            .iter()
            .fold(spec, |spec, (name, value)| spec.env(name, value))
    }
}

/// The adapter id and launch of `launch` with `runtime`.
pub fn launch_target(runtime: Runtime, launch: &JsLaunch) -> (&'static str, LaunchSpec) {
    match runtime {
        Runtime::Node => {
            let mut spec = launch.spec();
            if let Some(node) = &launch.interpreter {
                spec = spec.extra("runtimeExecutable", json!(node));
            }
            if !launch.runtime_args.is_empty() {
                spec = spec.extra("runtimeArgs", json!(launch.runtime_args));
            }
            (JS_DEBUG, spec)
        }
        Runtime::Deno => {
            // Deno's documented VS Code setup, on a free inspector port so
            // sessions do not collide on 9229.
            let port = free_port().unwrap_or(9229);
            let mut runtime_args: Vec<Value> = vec![
                json!(launch.command.as_deref().unwrap_or("run")),
                json!(format!("--inspect-wait=127.0.0.1:{port}")),
            ];
            if !launch.runtime_args.iter().any(|a| is_deno_permission(a)) {
                runtime_args.push(json!("--allow-all"));
            }
            runtime_args.extend(launch.runtime_args.iter().map(|a| json!(a)));
            let deno = launch
                .interpreter
                .clone()
                .unwrap_or_else(|| runtime_path(Runtime::Deno));
            let spec = launch
                .spec()
                .extra("runtimeExecutable", json!(deno))
                .extra("runtimeArgs", Value::Array(runtime_args))
                .extra("attachSimplePort", json!(port));
            (JS_DEBUG, spec)
        }
        Runtime::Bun => {
            let mut spec = launch.spec();
            if let Some(bun) = &launch.interpreter {
                spec = spec.extra("runtime", json!(bun));
            }
            if !launch.runtime_args.is_empty() {
                spec = spec.extra("runtimeArgs", json!(launch.runtime_args));
            }
            (BUN_DEBUG, spec)
        }
    }
}

fn runtime_path(kind: Runtime) -> PathBuf {
    runtime(kind)
}

fn is_deno_permission(arg: &str) -> bool {
    arg == "-A" || arg.starts_with("--allow-") || arg.starts_with("--deny-")
}

fn free_port() -> Option<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    Some(listener.local_addr().ok()?.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_arguments_per_runtime() {
        let launch = JsLaunch {
            program: "/p/main.ts".into(),
            args: vec!["x".into()],
            runtime_args: vec!["-A".into()],
            cwd: Some("/p".into()),
            ..JsLaunch::default()
        };
        let (id, spec) = launch_target(Runtime::Deno, &launch);
        assert_eq!(id, JS_DEBUG);
        let arguments = js_debug_adapter().launch_arguments(&spec);
        assert_eq!(arguments["type"], "pwa-node");
        assert_eq!(arguments["program"], "/p/main.ts");
        let runtime_args = arguments["runtimeArgs"].as_array().unwrap();
        assert_eq!(runtime_args[0], "run");
        assert!(
            runtime_args[1]
                .as_str()
                .unwrap()
                .starts_with("--inspect-wait=")
        );
        // `-A` given: no second permission flag.
        assert_eq!(runtime_args.len(), 3);
        assert!(arguments["attachSimplePort"].is_u64());

        let (id, spec) = launch_target(Runtime::Bun, &launch);
        assert_eq!(id, BUN_DEBUG);
        let arguments = bun_adapter().launch_arguments(&spec);
        assert_eq!(arguments["type"], "bun");
        assert_eq!(arguments["cwd"], "/p");
        assert_eq!(arguments["runtimeArgs"], json!(["-A"]));

        let (id, spec) = launch_target(Runtime::Node, &JsLaunch::new("/p/a.js"));
        assert_eq!(id, JS_DEBUG);
        assert!(js_debug_adapter().launch_arguments(&spec)["runtimeArgs"].is_null());
    }
}
