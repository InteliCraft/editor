//! Runs external processes. Needs the `process` capability.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::process as host;
pub use crate::bindings::intelicraft::plugin::types::{ProcessOutput, ProcessSpec};

/// Runs `command` with `args` in the project root and returns its output.
pub fn run(command: &str, args: &[&str]) -> HostResult<ProcessOutput> {
    spawn(&ProcessSpec {
        command: command.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        stdin: None,
    })
}

/// Runs a process to completion and returns its output.
pub fn spawn(spec: &ProcessSpec) -> HostResult<ProcessOutput> {
    host::spawn(spec)
}
