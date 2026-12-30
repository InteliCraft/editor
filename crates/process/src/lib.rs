//! Child processes for Intelicraft: language servers, run configurations,
//! git, and shells in a pty.
//!
//! - [`Spec`] describes what to start (program, arguments, environment,
//!   working directory).
//! - [`spawn_piped`] starts it with piped stdio, killed when dropped.
//! - [`stream`] starts it and reports its output as [`Output`] events, for
//!   consoles.
//! - [`Pty`] starts it on a pseudo-terminal, for the terminal.
//! - [`LineLog`] keeps the last lines of a stream, and [`wait_or_kill`]
//!   reaps a child that should be exiting.
//! - [`Spec::std_command`] builds a blocking `std::process::Command` for
//!   short helpers (`curl`, `gsettings`, a plugin's process).
//!
//! Every child gets the login shell's toolchain variables ([`host_env`],
//! after [`start_login_env_capture`]); inside a Flatpak it runs on the host
//! (see [`sandbox`]).

mod host;
mod pty;
#[cfg(unix)]
mod shell_env;

use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    fmt,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context as _, Result};
use futures::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, StreamExt as _, future::BoxFuture,
};
pub use host::{Sandbox, sandbox};
pub use pty::{Pty, PtyEvent, PtySize};
pub use smol::channel::{Receiver, Sender};

/// What to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Variables set on top of the inherited environment.
    pub env: Vec<(OsString, OsString)>,
    /// Variables removed from the inherited environment.
    pub env_remove: Vec<OsString>,
    pub cwd: Option<PathBuf>,
}

impl Spec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    pub fn env_remove(mut self, key: impl AsRef<OsStr>) -> Self {
        self.env_remove.push(key.as_ref().to_owned());
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// The command line as one string, for logs and console headers.
    pub fn display(&self) -> String {
        std::iter::once(self.program.as_os_str())
            .chain(self.args.iter().map(OsString::as_os_str))
            .map(|part| {
                let part = part.to_string_lossy();
                if part.is_empty() || part.contains(char::is_whitespace) {
                    format!("\"{part}\"")
                } else {
                    part.into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn invocation(&self, kind: host::Kind) -> host::Invocation {
        let in_appimage = std::env::var_os("APPIMAGE").is_some();
        let strip: &[&str] = if in_appimage {
            &host::APPIMAGE_VARS
        } else {
            &[]
        };
        host::invocation(self, kind, sandbox(), host_env(), strip)
    }

    fn command(&self) -> smol::process::Command {
        let run = self.invocation(host::Kind::Piped);
        let mut command = smol::process::Command::new(&run.program);
        command.args(&run.args);
        for key in &run.env_remove {
            command.env_remove(key);
        }
        command.envs(run.env.iter().map(|(k, v)| (k, v)));
        if let Some(cwd) = &run.cwd {
            command.current_dir(cwd);
        }
        command
    }

    /// A blocking command for `self`, started the same way as the others
    /// (login variables added, on the host inside a Flatpak). Stdio is the
    /// caller's to set.
    pub fn std_command(&self) -> std::process::Command {
        let run = self.invocation(host::Kind::Piped);
        let mut command = std::process::Command::new(&run.program);
        command.args(&run.args);
        for key in &run.env_remove {
            command.env_remove(key);
        }
        command.envs(run.env.iter().map(|(k, v)| (k, v)));
        if let Some(cwd) = &run.cwd {
            command.current_dir(cwd);
        }
        command
    }
}

/// Whether to read the login shell's environment at startup: always inside
/// a Flatpak, and natively unless started from a terminal.
pub fn login_env_wanted(started_from_terminal: bool) -> bool {
    #[cfg(unix)]
    return shell_env::wanted(started_from_terminal);
    #[cfg(not(unix))]
    return {
        let _ = started_from_terminal;
        false
    };
}

/// Starts reading the login shell's environment in the background; see
/// [`host_env`].
pub fn start_login_env_capture() {
    #[cfg(unix)]
    shell_env::start_capture();
}

/// The login shell's toolchain variables (PATH, CARGO_HOME, ...) that
/// children get. Waits for the capture when one was started; empty when
/// none was.
pub fn host_env() -> &'static [(OsString, OsString)] {
    #[cfg(unix)]
    return shell_env::host_env();
    #[cfg(not(unix))]
    return &[];
}

/// A child with piped stdio. Dropping it kills the process.
pub struct Piped {
    pub child: smol::process::Child,
    pub stdin: smol::process::ChildStdin,
    pub stdout: smol::process::ChildStdout,
    pub stderr: smol::process::ChildStderr,
}

impl fmt::Debug for Piped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Piped")
            .field("pid", &self.child.id())
            .finish_non_exhaustive()
    }
}

/// Start `spec` with all three stdio streams piped.
pub fn spawn_piped(spec: &Spec) -> Result<Piped> {
    let mut child = spec
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("failed to start {}", spec.program.display()))?;
    Ok(Piped {
        stdin: child.stdin.take().context("no stdin")?,
        stdout: child.stdout.take().context("no stdout")?,
        stderr: child.stderr.take().context("no stderr")?,
        child,
    })
}

/// Wait up to `grace` for `child` to exit, then kill it and reap it.
/// `None` when the status could not be read.
pub async fn wait_or_kill(child: &mut smol::process::Child, grace: Duration) -> Option<ExitStatus> {
    let exited = smol::future::or(async { Some(child.status().await.ok()) }, async {
        smol::Timer::after(grace).await;
        None
    })
    .await;
    match exited {
        Some(status) => status,
        None => {
            let _ = child.kill();
            child.status().await.ok()
        }
    }
}

/// Call `on_line` for every line `reader` produces (without the newline),
/// until it ends or fails.
pub async fn for_each_line(reader: impl AsyncRead + Unpin, mut on_line: impl FnMut(String)) {
    let mut lines = futures::io::BufReader::new(reader).lines();
    while let Some(Ok(line)) = lines.next().await {
        on_line(line);
    }
}

/// The last lines of a stream (a server's stderr, say). Clones share them.
#[derive(Clone)]
pub struct LineLog {
    lines: Arc<Mutex<VecDeque<String>>>,
    capacity: usize,
}

impl LineLog {
    pub fn new(capacity: usize) -> Self {
        Self {
            lines: Arc::default(),
            capacity: capacity.max(1),
        }
    }

    pub fn push(&self, line: String) {
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        if lines.len() == self.capacity {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    /// The kept lines, oldest first.
    pub fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}

impl Default for LineLog {
    fn default() -> Self {
        Self::new(500)
    }
}

impl fmt::Debug for LineLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineLog")
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}

/// What a [`stream`]ed process reports, in order. `Exited` comes last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    /// The exit code; `None` when killed by a signal or unknown.
    Exited(Option<i32>),
}

/// A process started by [`stream`].
pub struct Streaming {
    /// The output, then `Exited`.
    pub output: Receiver<Output>,
    /// Drives the process; spawn it on a background executor. It ends after
    /// sending `Exited`.
    pub io: BoxFuture<'static, ()>,
    pid: u32,
    kill: Sender<()>,
    stdin: Option<smol::process::ChildStdin>,
}

impl Streaming {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Ask the process to stop: it is killed and `Exited` follows.
    pub fn kill(&self) {
        let _ = self.kill.try_send(());
    }

    /// A handle that can kill the process from elsewhere.
    pub fn killer(&self) -> Killer {
        Killer(self.kill.clone())
    }

    /// The process's stdin, once.
    pub fn take_stdin(&mut self) -> Option<smol::process::ChildStdin> {
        self.stdin.take()
    }
}

impl fmt::Debug for Streaming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Streaming")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// Kills a [`Streaming`] process; clones share it.
#[derive(Clone, Debug)]
pub struct Killer(Sender<()>);

impl Killer {
    pub fn kill(&self) {
        let _ = self.0.try_send(());
    }
}

/// Start `spec` with piped stdio and report its output as it arrives.
pub fn stream(spec: &Spec) -> Result<Streaming> {
    let Piped {
        mut child,
        stdin,
        stdout,
        stderr,
    } = spawn_piped(spec)?;
    let pid = child.id();
    let (tx, output) = smol::channel::unbounded();
    let (kill, killed) = smol::channel::bounded::<()>(1);
    let io = Box::pin(async move {
        let pumps = futures::future::join(
            pump(stdout, tx.clone(), Output::Stdout),
            pump(stderr, tx.clone(), Output::Stderr),
        );
        // Run until the output ends or a kill is asked for, then until the
        // process exits or a kill is asked for.
        let mut kill_now = smol::future::or(
            async {
                pumps.await;
                false
            },
            async {
                let _ = killed.recv().await;
                true
            },
        )
        .await;
        let mut status = None;
        if !kill_now {
            match smol::future::or(async { Some(child.status().await.ok()) }, async {
                let _ = killed.recv().await;
                None
            })
            .await
            {
                Some(exited) => status = exited,
                None => kill_now = true,
            }
        }
        if kill_now {
            let _ = child.kill();
            status = child.status().await.ok();
        }
        let _ = tx.send(Output::Exited(status.and_then(|s| s.code()))).await;
    });
    Ok(Streaming {
        output,
        io,
        pid,
        kill,
        stdin: Some(stdin),
    })
}

async fn pump(mut reader: impl AsyncRead + Unpin, tx: Sender<Output>, wrap: fn(Vec<u8>) -> Output) {
    let mut buffer = vec![0; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if tx.send(wrap(buffer[..read].to_vec())).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// `program` resolved through `PATH`, like a shell would: the login
/// shell's `PATH` when it was read, and inside a Flatpak the host's
/// files. The result is the path to start it by.
pub fn which(program: impl AsRef<Path>) -> Option<PathBuf> {
    which_in(program.as_ref(), search_path().as_deref(), sandbox())
}

/// The `PATH` children search: the login shell's when it was read, else
/// this process's.
pub fn search_path() -> Option<OsString> {
    host_env()
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var_os("PATH"))
}

/// Whether `path`, a path on the machine children run on, is a file. Inside
/// a Flatpak, host system directories are looked up under `/run/host`.
pub fn is_host_file(path: &Path) -> bool {
    host::visible_path(path, sandbox()).is_file()
}

fn which_in(program: &Path, path: Option<&OsStr>, sandbox: Sandbox) -> Option<PathBuf> {
    let exists = |candidate: &Path| host::visible_path(candidate, sandbox).is_file();
    if program.components().count() > 1 {
        return exists(program).then(|| program.to_owned());
    }
    std::env::split_paths(path?)
        .map(|dir| dir.join(program))
        .find(|candidate| exists(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_searches_the_given_path() {
        let dir = std::env::temp_dir().join(format!("process-which-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tool"), "").unwrap();
        let path = std::env::join_paths(["/nonexistent", dir.to_str().unwrap()]).unwrap();
        assert_eq!(
            which_in(Path::new("tool"), Some(&path), Sandbox::None),
            Some(dir.join("tool"))
        );
        assert_eq!(
            which_in(Path::new("missing"), Some(&path), Sandbox::None),
            None
        );
        assert_eq!(
            which_in(&dir.join("tool"), None, Sandbox::None),
            Some(dir.join("tool"))
        );
        // In a Flatpak a host /usr path is looked up under /run/host, which
        // does not exist here; a home path is shared.
        assert_eq!(
            which_in(Path::new("/usr/bin/env"), None, Sandbox::Flatpak),
            None
        );
        assert_eq!(
            which_in(&dir.join("tool"), None, Sandbox::Flatpak),
            Some(dir.join("tool"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
