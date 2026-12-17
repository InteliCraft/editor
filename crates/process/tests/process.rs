use std::time::Duration;

use process::{LineLog, Output, Pty, PtyEvent, PtySize, Spec, stream, wait_or_kill};

fn collect(streaming: process::Streaming) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    smol::block_on(async move {
        let receiver = streaming.output.clone();
        let io = smol::spawn(streaming.io);
        let (mut out, mut err, mut code) = (Vec::new(), Vec::new(), None);
        while let Ok(event) = receiver.recv().await {
            match event {
                Output::Stdout(bytes) => out.extend(bytes),
                Output::Stderr(bytes) => err.extend(bytes),
                Output::Exited(exit) => {
                    code = exit;
                    break;
                }
            }
        }
        io.await;
        (out, err, code)
    })
}

#[test]
fn stream_reports_stdout_stderr_and_exit_code() {
    let spec = Spec::new("/bin/sh")
        .arg("-c")
        .arg("echo out; echo err >&2; exit 3");
    let (out, err, code) = collect(stream(&spec).unwrap());
    assert_eq!(out, b"out\n");
    assert_eq!(err, b"err\n");
    assert_eq!(code, Some(3));
}

#[test]
fn stream_applies_env_and_cwd() {
    let dir = std::env::temp_dir();
    let spec = Spec::new("/bin/sh")
        .args(["-c", "printf '%s %s' \"$GREETING\" \"$PWD\""])
        .env("GREETING", "hi")
        .cwd(&dir);
    let (out, _, code) = collect(stream(&spec).unwrap());
    let canonical = dir.canonicalize().unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.starts_with("hi "), "{out}");
    assert_eq!(
        std::path::Path::new(&out[3..]).canonicalize().unwrap(),
        canonical
    );
    assert_eq!(code, Some(0));
}

#[test]
fn kill_stops_a_streaming_process() {
    let streaming = stream(&Spec::new("/bin/sh").args(["-c", "sleep 30"])).unwrap();
    let killer = streaming.killer();
    killer.kill();
    let (_, _, code) = collect(streaming);
    assert_eq!(code, None, "killed by a signal");
}

#[test]
fn missing_program_is_an_error() {
    let error = stream(&Spec::new("/no/such/program")).unwrap_err();
    assert!(error.to_string().contains("/no/such/program"));
}

#[test]
fn wait_or_kill_kills_after_the_grace_period() {
    let mut piped = process::spawn_piped(&Spec::new("/bin/sh").args(["-c", "sleep 30"])).unwrap();
    let status = smol::block_on(wait_or_kill(&mut piped.child, Duration::from_millis(50)));
    assert!(status.is_some_and(|s| !s.success()));
}

#[test]
fn line_log_keeps_the_last_lines() {
    let log = LineLog::new(2);
    for line in ["a", "b", "c"] {
        log.push(line.into());
    }
    assert_eq!(log.lines(), ["b", "c"]);
}

#[test]
fn spec_display_quotes_spaces() {
    let spec = Spec::new("cargo").args(["run", "--bin", "my app"]);
    assert_eq!(spec.display(), "cargo run --bin \"my app\"");
}

#[test]
fn pty_runs_a_command_on_a_terminal() {
    let mut pty = Pty::spawn(
        &Spec::new("/bin/sh").env("PS1", "$ ").env("TERM", "dumb"),
        PtySize::cells(40, 5),
    )
    .unwrap();
    pty.write(b"stty size; [ -t 1 ] && echo tty; exit 7\n")
        .unwrap();
    let (output, code) = smol::block_on(async {
        let mut output = Vec::new();
        loop {
            match pty.events().recv().await.unwrap() {
                PtyEvent::Output(bytes) => output.extend(bytes),
                PtyEvent::Exited(code) => break (output, code),
            }
        }
    });
    let output = String::from_utf8_lossy(&output);
    assert!(output.contains("5 40"), "{output}");
    assert!(output.contains("tty"), "{output}");
    assert_eq!(code, Some(7));
}
