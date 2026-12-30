//! The `process` host interface: run a child to completion with a time limit.

use std::{
    io::{Read, Write},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use crate::model::HostError;

pub(crate) struct ProcessOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `command` and collects its output. The child is killed when it runs
/// longer than `timeout`.
pub(crate) fn run(
    command: &str,
    args: &[String],
    cwd: Option<&Path>,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<ProcessOutput, HostError> {
    // Started like every other child: login variables, and on the host
    // inside a Flatpak.
    let mut spec = ::process::Spec::new(command).args(args);
    if let Some(cwd) = cwd {
        spec = spec.cwd(cwd);
    }
    let mut builder = spec.std_command();
    builder
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = builder.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => HostError::NotFound(command.to_owned()),
        _ => HostError::Failed(format!("cannot start `{command}`: {error}")),
    })?;

    // Pipes are drained on their own threads so a chatty child cannot block
    // on a full pipe while this thread waits for it.
    let writer = child.stdin.take().zip(stdin).map(|(mut pipe, bytes)| {
        std::thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        })
    });
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let stderr = drain(child.stderr.take().map(|pipe| Box::new(pipe) as _));

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(HostError::Failed(format!(
                    "`{command}` was killed after {}s",
                    timeout.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => return Err(HostError::Failed(format!("`{command}`: {error}"))),
        }
    };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    Ok(ProcessOutput {
        exit_code: status.code(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_exit_code() {
        let output = run(
            "sh",
            &["-c".into(), "cat; echo err >&2; exit 3".into()],
            None,
            Some(b"in".to_vec()),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(output.exit_code, Some(3));
        assert_eq!(output.stdout, b"in");
        assert_eq!(output.stderr, b"err\n");
    }

    #[test]
    fn kills_a_child_that_overruns() {
        let result = run(
            "sleep",
            &["30".into()],
            None,
            None,
            Duration::from_millis(50),
        );
        assert!(matches!(result, Err(HostError::Failed(message)) if message.contains("killed")));
    }

    #[test]
    fn reports_a_missing_command() {
        let result = run(
            "intelicraft-no-such-command",
            &[],
            None,
            None,
            Duration::from_secs(1),
        );
        assert_eq!(
            result.err(),
            Some(HostError::NotFound("intelicraft-no-such-command".into()))
        );
    }
}
