//! File operations that never leave half a file, and asking an AppImage
//! for its version.

use std::fs;
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use crate::NO_LAUNCHER;
use crate::settle::NO_SETTLE;

/// Marks every descriptor above stderr close-on-exec. The AppImage runtime
/// hands its child a keep-alive pipe and its own file without that flag, and
/// keeps its mount (and the replaced file) until every holder exits; an
/// AppImage started from here would otherwise hold them for its whole life.
/// Called just before this process starts or becomes another AppImage.
pub(crate) fn close_inherited_on_exec() {
    let Ok(entries) = fs::read_dir("/proc/self/fd") else {
        return;
    };
    let fds: Vec<std::os::fd::RawFd> = entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2)
        .collect();
    for fd in fds {
        // SAFETY: borrowed for two fcntl calls only. The number came from
        // /proc/self/fd; if it was closed since (read_dir's own one is), the
        // calls fail with EBADF, and if it was reused, marking it
        // close-on-exec is what every descriptor here should be anyway.
        let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
        if let Ok(flags) = rustix::io::fcntl_getfd(fd) {
            let _ = rustix::io::fcntl_setfd(fd, flags | rustix::io::FdFlags::CLOEXEC);
        }
    }
}

/// What `--version` prints before the version.
const VERSION_PREFIX: &str = "intelicraft ";

/// A sibling of `path` to write to before renaming over it.
fn temporary(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
}

/// Copies `from` to `to` as an executable through a temporary sibling and
/// a rename, so `to` is a whole file at every moment. A process running
/// the old `to` keeps its file.
pub(crate) fn copy_executable(from: &Path, to: &Path) -> io::Result<()> {
    let part = temporary(to);
    let copied = (|| {
        fs::copy(from, &part)?;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755))?;
        fs::File::open(&part)?.sync_all()?;
        fs::rename(&part, to)
    })();
    if copied.is_err() {
        fs::remove_file(&part).ok();
    }
    copied
}

/// Writes `bytes` to `path` through a temporary sibling, creating the
/// folder. Does not touch a file that already holds them; returns whether
/// it wrote.
pub(crate) fn write_if_changed(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    if fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(false);
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = temporary(path);
    let written = fs::write(&part, bytes).and_then(|()| fs::rename(&part, path));
    if written.is_err() {
        fs::remove_file(&part).ok();
    }
    written.map(|()| true)
}

/// Whether the two files hold the same bytes.
pub(crate) fn same_content(one: &Path, other: &Path) -> io::Result<bool> {
    if fs::metadata(one)?.len() != fs::metadata(other)?.len() {
        return Ok(false);
    }
    let (mut one, mut other) = (fs::File::open(one)?, fs::File::open(other)?);
    let (mut left, mut right) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let read = one.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        other.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// The version `file --version` prints (`intelicraft <version>`), waiting
/// at most `limit` for it. The file neither settles nor meets
/// AppImageLauncher while it answers.
pub(crate) fn version_of(file: &Path, limit: Duration) -> Result<String> {
    let mut command = Command::new(file);
    command
        .arg("--version")
        .env(NO_SETTLE, "1")
        .env(NO_LAUNCHER.0, NO_LAUNCHER.1)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let deadline = Instant::now() + limit;
    let mut child = loop {
        match command.spawn() {
            // Another thread's child still holds the descriptor the file
            // was written through; it closes it when it execs.
            Err(error)
                if error.kind() == io::ErrorKind::ExecutableFileBusy
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => break result.with_context(|| format!("starting {}", file.display()))?,
        }
    };
    let mut stdout = child.stdout.take().context("no standard output")?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut said = String::new();
        // Cut short at a size no version line reaches.
        let _ = (&mut stdout).take(4096).read_to_string(&mut said);
        let _ = sender.send(said);
    });
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            bail!("it does not answer");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let said = receiver
        .recv_timeout(Duration::from_secs(1))
        .unwrap_or_default();
    let line = said.lines().next().unwrap_or_default().trim();
    match line.strip_prefix(VERSION_PREFIX) {
        Some(version) if status.success() && !version.trim().is_empty() => {
            Ok(version.trim().to_owned())
        }
        _ => bail!("it says {line:?} ({status})"),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// An executable shell script at `path`.
    pub(crate) fn script(path: &Path, text: &str) {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// What a fake AppImage of `version` holds.
    pub(crate) fn says(version: &str) -> String {
        format!("#!/bin/sh\necho intelicraft {version}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn a_version_is_read_and_a_silent_or_failing_file_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app");
        let limit = Duration::from_secs(10);
        script(&file, &says("1.2.3-rc.1"));
        assert_eq!(version_of(&file, limit).unwrap(), "1.2.3-rc.1");
        script(&file, "#!/bin/sh\necho intelicraft 1.2.3\nexit 1\n");
        assert!(version_of(&file, limit).is_err());
        script(&file, "#!/bin/sh\necho something 1.2.3\n");
        assert!(version_of(&file, limit).is_err());
        script(&file, "#!/bin/sh\nexec sleep 30\n");
        let started = Instant::now();
        let error = version_of(&file, Duration::from_millis(200)).unwrap_err();
        assert_eq!(error.to_string(), "it does not answer");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(version_of(&dir.path().join("missing"), limit).is_err());
    }

    #[test]
    fn copies_are_executable_and_unchanged_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        assert!(!same_content(&from, &to).unwrap());
        copy_executable(&from, &to).unwrap();
        assert!(same_content(&from, &to).unwrap());
        assert_eq!(
            fs::metadata(&to).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no leftovers");

        let text = dir.path().join("sub/text");
        assert!(write_if_changed(&text, b"a").unwrap());
        assert!(!write_if_changed(&text, b"a").unwrap());
        assert!(write_if_changed(&text, b"b").unwrap());
        assert_eq!(fs::read(&text).unwrap(), b"b");
    }

    #[test]
    fn inherited_descriptors_are_closed_on_exec() {
        use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
        let file = tempfile::tempfile().unwrap();
        fcntl_setfd(&file, FdFlags::empty()).unwrap();
        assert!(!fcntl_getfd(&file).unwrap().contains(FdFlags::CLOEXEC));
        close_inherited_on_exec();
        assert!(fcntl_getfd(&file).unwrap().contains(FdFlags::CLOEXEC));
    }
}
