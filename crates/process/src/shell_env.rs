//! The user's login-shell environment. An IDE started from the desktop
//! menu (or inside a Flatpak) does not see what shell rc files add to
//! `PATH`, such as `~/.cargo/bin` or nvm's node, so language servers and
//! toolchains go missing. [`start_capture`] asks the login shell once, in
//! the background; children then get its toolchain variables
//! ([`host_env`]) and [`crate::which`] searches its `PATH`.

use std::{
    ffi::OsString,
    io::Read as _,
    os::unix::ffi::OsStringExt as _,
    process::{Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::host::{Sandbox, sandbox};

/// Printed before the environment, so whatever rc files print is skipped.
const MARKER: &str = "__INTELICRAFT_LOGIN_ENV__";
const TIMEOUT: Duration = Duration::from_secs(5);

/// The variables taken from the login shell: where toolchains live.
const ADOPTED: &[&str] = &[
    "PATH",
    // The user's shell, for the terminal: inside a Flatpak `$SHELL` is the
    // sandbox's `/bin/sh`.
    "SHELL",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "GOPATH",
    "GOROOT",
    "GOBIN",
    "NVM_DIR",
    "NVM_BIN",
    "VOLTA_HOME",
    "PNPM_HOME",
    "BUN_INSTALL",
    "DENO_INSTALL",
    "PYENV_ROOT",
    "JAVA_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "SDKMAN_DIR",
    "GEM_HOME",
    "GEM_PATH",
    "PKG_CONFIG_PATH",
    "SSH_AUTH_SOCK",
];

static STARTED: AtomicBool = AtomicBool::new(false);
static CAPTURED: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Whether this launch should ask the login shell: always inside a Flatpak
/// (the host's environment is not ours), and natively when not started from
/// a terminal, which already passed its environment on.
pub fn wanted(started_from_terminal: bool) -> bool {
    if std::env::var_os("INTELICRAFT_NO_LOGIN_ENV").is_some() {
        return false;
    }
    sandbox() == Sandbox::Flatpak || !started_from_terminal
}

/// Asks the login shell for its environment on a background thread. Call it
/// once at startup; children started afterwards wait for it (at most a few
/// seconds) before they start.
pub fn start_capture() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("login-env".into())
        .spawn(|| {
            let captured = capture(sandbox(), None).unwrap_or_else(|error| {
                log::warn!("cannot read the login shell's environment: {error}");
                Vec::new()
            });
            let _ = CAPTURED.set(captured);
        });
    if spawned.is_err() {
        let _ = CAPTURED.set(Vec::new());
    }
}

/// The login shell's toolchain variables that differ from this process's
/// own (all of them inside a Flatpak). Empty when no capture was started.
pub fn host_env() -> &'static [(OsString, OsString)] {
    if !STARTED.load(Ordering::SeqCst) {
        return &[];
    }
    CAPTURED.wait()
}

/// Runs the login shell (`$SHELL`, else the passwd entry, else `/bin/sh`)
/// with `-l -i` and reads its environment. `shell` overrides `$SHELL`.
fn capture(sandbox: Sandbox, shell: Option<&str>) -> Result<Vec<(OsString, OsString)>, String> {
    let script = format!(
        "s=\"${{SHELL:-$(getent passwd \"$(id -un)\" 2>/dev/null | cut -d: -f7)}}\"; \
         s=\"${{s:-/bin/sh}}\"; export SHELL=\"$s\"; \
         exec \"$s\" -l -i -c 'printf %s {MARKER}; env -0'"
    );
    let mut command = match sandbox {
        Sandbox::None => Command::new("sh"),
        Sandbox::Flatpak => {
            let mut command = Command::new(crate::host::FLATPAK_SPAWN);
            command.args(["--host", "--watch-bus", "sh"]);
            if let Some(shell) = shell {
                command.arg(format!("--env=SHELL={shell}"));
            }
            command
        }
    };
    command
        .args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(shell) = shell {
        command.env("SHELL", shell);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() >= TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("the login shell did not answer within {TIMEOUT:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(error.to_string()),
        }
    }
    let output = reader.join().map_err(|_| "reader thread failed")?;
    let all = parse(&output).ok_or("the login shell printed no environment")?;
    Ok(adopted(all, sandbox))
}

/// The `NAME=value` pairs after the marker, NUL-separated as `env -0`
/// prints them.
fn parse(output: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let marker = MARKER.as_bytes();
    let start = output
        .windows(marker.len())
        .rposition(|window| window == marker)?
        + marker.len();
    Some(
        output[start..]
            .split(|&byte| byte == 0)
            .filter_map(|entry| {
                let equals = entry.iter().position(|&byte| byte == b'=')?;
                (equals > 0).then(|| {
                    (
                        OsString::from_vec(entry[..equals].to_vec()),
                        OsString::from_vec(entry[equals + 1..].to_vec()),
                    )
                })
            })
            .collect(),
    )
}

/// The adopted variables, minus those this process already has with the
/// same value (natively; inside a Flatpak our environment is the sandbox's).
fn adopted(all: Vec<(OsString, OsString)>, sandbox: Sandbox) -> Vec<(OsString, OsString)> {
    all.into_iter()
        .filter(|(key, value)| {
            ADOPTED.iter().any(|name| key == name)
                && (sandbox == Sandbox::Flatpak || std::env::var_os(key).as_ref() != Some(value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn parses_what_follows_the_marker() {
        let mut output = b"Welcome to the shell!\nPATH=noise\n".to_vec();
        output.extend_from_slice(MARKER.as_bytes());
        output.extend_from_slice(b"PATH=/a:/b\0EMPTY=\0WEIRD=x=y\0=nokey\0junk\0");
        let parsed = parse(&output).unwrap();
        assert_eq!(
            parsed,
            [
                (OsString::from("PATH"), OsString::from("/a:/b")),
                (OsString::from("EMPTY"), OsString::new()),
                (OsString::from("WEIRD"), OsString::from("x=y")),
            ]
        );
        assert!(parse(b"no marker here").is_none());
    }

    #[test]
    fn keeps_only_toolchain_variables_that_differ() {
        let same = std::env::var_os("HOME").map(|home| (OsString::from("CARGO_HOME"), home));
        let mut all = vec![
            (
                OsString::from("PATH"),
                OsString::from("/opt/login-only/bin"),
            ),
            (OsString::from("PS1"), OsString::from("$ ")),
            (OsString::from("JAVA_HOME"), OsString::from("/opt/jdk")),
        ];
        all.extend(same.clone());
        let kept = adopted(all.clone(), Sandbox::None);
        let names: Vec<_> = kept.iter().map(|(key, _)| key.clone()).collect();
        assert!(names.contains(&"PATH".into()) && names.contains(&"JAVA_HOME".into()));
        assert!(!names.contains(&"PS1".into()));
        // Inside a Flatpak everything adopted is kept, even when equal.
        assert_eq!(
            adopted(all, Sandbox::Flatpak).len(),
            if same.is_some() { 3 } else { 2 }
        );
    }

    #[test]
    fn captures_from_a_login_shell() {
        // A fake shell that ignores its rc noise flags and runs the command.
        let dir = std::env::temp_dir().join(format!("process-login-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shell = dir.join("fakesh");
        std::fs::write(
            &shell,
            "#!/bin/sh\necho 'motd: hello'\nexport PATH=/opt/fake/bin:$PATH GOPATH=/opt/go\n\
             while [ \"$1\" != -c ]; do shift; done\nshift\nexec /bin/sh -c \"$1\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = capture(Sandbox::None, Some(shell.to_str().unwrap())).unwrap();
        let get = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        assert!(get("PATH").unwrap().starts_with("/opt/fake/bin:"));
        assert_eq!(get("GOPATH").as_deref(), Some("/opt/go"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
