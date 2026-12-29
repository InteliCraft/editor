//! Files the host downloads for a plugin (`downloads.start`, API 0.3).
//!
//! The plugin never touches the network. The host fetches the URL over
//! `https`, checks it and every redirect against the download rules the
//! user granted, verifies the SHA-256 when one is given, unpacks into a
//! temporary directory and moves the result into the plugin's data
//! directory in one rename.
//!
//! Everything here blocks and knows nothing of GPUI or Wasmtime: a download
//! runs on its own thread.

use std::{
    fs::File,
    io::{self, Read, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sha2::{Digest as _, Sha256};
use ureq::http::Uri;

use crate::{
    marketplace::{ProxySetting, agent_for, is_loopback, resolve_location},
    package::{safe_relative_path, to_hex, unique_name},
};

/// Redirects followed per download.
const MAX_REDIRECTS: usize = 8;
/// The deadline of one download, body included.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How many times larger than the download cap an unpacked archive may be.
const UNPACKED_FACTOR: u64 = 8;
/// The most entries an archive may hold.
const MAX_ENTRIES: usize = 100_000;

/// How a download is unpacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveKind {
    /// Kept as downloaded.
    None,
    /// One gzip-compressed file.
    Gzip,
    /// A gzip-compressed tar archive.
    TarGzip,
    /// A zip archive.
    Zip,
}

/// Why a URL is refused before anything is fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UrlError {
    /// Not an absolute `https` URL.
    Malformed(String),
    /// No granted rule covers it.
    NotAllowed(String),
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(url) => write!(f, "`{url}` is not an https URL"),
            Self::NotAllowed(url) => {
                write!(f, "no download rule the plugin was granted allows `{url}`")
            }
        }
    }
}

/// Decides whether `https://<host><path>` may be fetched: the plugin's
/// granted download rules, read anew for every request.
pub(crate) type UrlPolicy = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Checks that `url` is `https` (plain `http` only for the local machine,
/// on the standard port unless it is the local machine) and that `policy`
/// allows its host and path.
pub(crate) fn check_url(url: &str, policy: &UrlPolicy) -> Result<Uri, UrlError> {
    let malformed = || UrlError::Malformed(url.to_owned());
    let uri: Uri = url.parse().map_err(|_| malformed())?;
    let authority = uri.authority().ok_or_else(malformed)?;
    if authority.as_str().contains('@') {
        return Err(malformed());
    }
    let host = authority
        .host()
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let local = is_loopback(&host);
    match uri.scheme_str() {
        Some("https") => {}
        Some("http") if local => {}
        _ => return Err(malformed()),
    }
    if !local && authority.port_u16().is_some_and(|port| port != 443) {
        return Err(malformed());
    }
    if !policy(&host, uri.path()) {
        return Err(UrlError::NotAllowed(url.to_owned()));
    }
    Ok(uri)
}

/// A destination relative to the data directory: plain components only.
pub(crate) fn check_dest(dest: &str) -> Option<PathBuf> {
    safe_relative_path(dest)
}

/// A lowercase SHA-256 from 64 hex digits of either case.
pub(crate) fn check_sha256(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// The directory next to the plugins' data directories where downloads are
/// assembled. No plugin can reach it, and no plugin id can be spelled so.
pub(crate) const TEMP_DIR_NAME: &str = "~downloads";

/// One download, checked by [`check_url`], [`check_dest`] and
/// [`check_sha256`].
#[derive(Clone, Debug)]
pub(crate) struct Download {
    pub url: String,
    pub sha256: Option<String>,
    pub dest: PathBuf,
    pub unpack: ArchiveKind,
}

/// Where and under which limits a plugin's downloads run.
#[derive(Clone)]
pub(crate) struct DownloadScope {
    /// The plugin's data directory; it exists.
    pub data_dir: PathBuf,
    /// A directory on the same file system that the plugin cannot write.
    pub temp_root: PathBuf,
    /// The largest download accepted.
    pub max_bytes: u64,
    /// `None` asks Settings › HTTP Proxy.
    pub proxy: Option<ProxySetting>,
    pub policy: UrlPolicy,
}

/// Fetches, verifies, unpacks and moves into place. Returns the absolute
/// path of the result: the file, or the directory an archive was unpacked
/// into. `progress` hears the bytes received and the total when the server
/// names one.
pub(crate) fn run(
    download: &Download,
    scope: &DownloadScope,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let temp = TempDir::create(&scope.temp_root)?;
    let fetched = temp.path.join("download");
    fetch(download, scope, cancelled, &fetched, progress)?;
    check_cancelled(cancelled)?;

    let limit = scope.max_bytes.saturating_mul(UNPACKED_FACTOR);
    let result = temp.path.join("result");
    match download.unpack {
        ArchiveKind::None => {
            std::fs::rename(&fetched, &result).map_err(|error| error.to_string())?;
            mark_executable(&result)?;
        }
        ArchiveKind::Gzip => {
            let source = File::open(&fetched).map_err(|error| error.to_string())?;
            let mut out = File::create(&result).map_err(|error| error.to_string())?;
            copy_limited(
                &mut flate2::read::GzDecoder::new(source),
                &mut out,
                &mut 0,
                limit,
                cancelled,
            )?;
            drop(out);
            mark_executable(&result)?;
        }
        ArchiveKind::TarGzip => unpack_tar_gz(&fetched, &result, limit, cancelled)?,
        ArchiveKind::Zip => unpack_zip(&fetched, &result, limit, cancelled)?,
    }
    check_cancelled(cancelled)?;
    move_into_place(&result, &scope.data_dir, &download.dest)
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::SeqCst) {
        Err("the download was cancelled".to_owned())
    } else {
        Ok(())
    }
}

/// GETs the URL into `path`, checking every redirect against the policy,
/// the size against the cap and the bytes against the hash.
fn fetch(
    download: &Download,
    scope: &DownloadScope,
    cancelled: &AtomicBool,
    path: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let mut current = check_url(&download.url, &scope.policy).map_err(|error| error.to_string())?;
    let mut response = None;
    for _ in 0..=MAX_REDIRECTS {
        check_cancelled(cancelled)?;
        let agent = agent_for(&current, scope.proxy.clone(), DOWNLOAD_TIMEOUT)?;
        let answer = agent
            .get(current.clone())
            .call()
            .map_err(|error| format!("cannot download {current}: {error}"))?;
        if !answer.status().is_redirection() {
            response = Some(answer);
            break;
        }
        let location = answer
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| format!("{current} redirects nowhere"))?;
        let next = resolve_location(&current, location)
            .ok_or_else(|| format!("{current} redirects to a malformed URL"))?;
        current = check_url(&next, &scope.policy)
            .map_err(|error| format!("the download was redirected: {error}"))?;
    }
    let mut response = response.ok_or_else(|| "too many redirects".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "{current} answered HTTP {}",
            response.status().as_u16()
        ));
    }
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let too_large = || {
        format!(
            "the download is larger than the {} MB allowed",
            scope.max_bytes / (1024 * 1024)
        )
    };
    if total.is_some_and(|total| total > scope.max_bytes) {
        return Err(too_large());
    }

    let mut reader = response.body_mut().as_reader();
    let mut file = File::create(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut received = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    progress(0, total);
    loop {
        check_cancelled(cancelled)?;
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("cannot download {current}: {error}"))?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > scope.max_bytes {
            return Err(too_large());
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
        progress(received, total);
    }
    file.flush().map_err(|error| error.to_string())?;
    if let Some(expected) = &download.sha256 {
        let actual = to_hex(&hasher.finalize());
        if actual != *expected {
            return Err(format!(
                "the download's SHA-256 is {actual}, not the expected {expected}"
            ));
        }
    }
    Ok(())
}

/// Copies up to the unpacked-size limit, counting into `written`.
fn copy_limited(
    reader: &mut dyn Read,
    out: &mut File,
    written: &mut u64,
    limit: u64,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        check_cancelled(cancelled)?;
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("cannot unpack the download: {error}")),
        };
        *written += read as u64;
        if *written > limit {
            return Err("the unpacked download is too large".to_owned());
        }
        out.write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
    }
    out.flush().map_err(|error| error.to_string())
}

/// Where an archive entry goes: inside `target`, through directories this
/// unpacking created itself.
fn entry_path(target: &Path, name: &str) -> Result<PathBuf, String> {
    let relative = safe_relative_path(name)
        .ok_or_else(|| format!("the archive entry `{name}` would leave the destination"))?;
    Ok(target.join(relative))
}

fn create_parent(path: &Path) -> Result<(), String> {
    match path.parent() {
        Some(parent) => std::fs::create_dir_all(parent).map_err(|error| error.to_string()),
        None => Ok(()),
    }
}

fn unpack_tar_gz(
    archive: &Path,
    target: &Path,
    limit: u64,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let broken = |error: io::Error| format!("cannot unpack the download: {error}");
    std::fs::create_dir_all(target).map_err(|error| error.to_string())?;
    let file = File::open(archive).map_err(|error| error.to_string())?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut written = 0u64;
    for (count, entry) in tar.entries().map_err(broken)?.enumerate() {
        check_cancelled(cancelled)?;
        if count >= MAX_ENTRIES {
            return Err("the archive has too many entries".to_owned());
        }
        let mut entry = entry.map_err(broken)?;
        let name = entry
            .path()
            .map_err(broken)?
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| "an archive entry's name is not UTF-8".to_owned())?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            // `./` is the archive's own root.
            if !matches!(name.trim_end_matches('/'), "" | ".") {
                std::fs::create_dir_all(entry_path(target, &name)?)
                    .map_err(|error| error.to_string())?;
            }
            continue;
        }
        if !kind.is_file() {
            // Links could point anywhere; devices and pipes have no place
            // in a download.
            return Err(format!(
                "the archive entry `{name}` is a link or a special file"
            ));
        }
        let path = entry_path(target, &name)?;
        create_parent(&path)?;
        let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
        let mut out = File::create(&path).map_err(|error| error.to_string())?;
        copy_limited(&mut entry, &mut out, &mut written, limit, cancelled)?;
        drop(out);
        set_executable(&path, executable)?;
    }
    Ok(())
}

fn unpack_zip(
    archive: &Path,
    target: &Path,
    limit: u64,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let broken = |error: zip::result::ZipError| format!("cannot unpack the download: {error}");
    std::fs::create_dir_all(target).map_err(|error| error.to_string())?;
    let file = File::open(archive).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(broken)?;
    if zip.len() > MAX_ENTRIES {
        return Err("the archive has too many entries".to_owned());
    }
    // Check every name before writing anything.
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(broken)?;
        let name = entry.name().map_err(broken)?.into_owned();
        entry_path(target, &name)?;
        if entry.is_symlink() {
            return Err(format!("the archive entry `{name}` is a link"));
        }
    }
    let mut written = 0u64;
    for index in 0..zip.len() {
        check_cancelled(cancelled)?;
        let mut entry = zip.by_index(index).map_err(broken)?;
        let name = entry.name().map_err(broken)?.into_owned();
        let path = entry_path(target, &name)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            continue;
        }
        create_parent(&path)?;
        let executable = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
        let mut out = File::create(&path).map_err(|error| error.to_string())?;
        copy_limited(&mut entry, &mut out, &mut written, limit, cancelled)?;
        drop(out);
        set_executable(&path, executable)?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn set_executable(_: &Path, _: bool) -> Result<(), String> {
    Ok(())
}

/// A single downloaded file has no mode of its own: one that starts like a
/// program (ELF, Mach-O or a `#!` script) is made executable, so a language
/// server fetched as `server.gz` can be started.
fn mark_executable(path: &Path) -> Result<(), String> {
    let mut magic = [0u8; 4];
    let read = File::open(path)
        .and_then(|mut file| file.read(&mut magic))
        .map_err(|error| error.to_string())?;
    let magic = &magic[..read];
    let program = magic.starts_with(b"\x7fELF")
        || magic.starts_with(b"#!")
        || [
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xce, 0xfa, 0xed, 0xfe],
            [0xcf, 0xfa, 0xed, 0xfe],
            [0xca, 0xfe, 0xba, 0xbe],
        ]
        .iter()
        .any(|mach_o| magic == mach_o);
    set_executable(path, program)
}

/// The directory `relative`'s last component goes in, under `root`,
/// creating what is missing. The plugin can write its data directory, so
/// every existing component is checked: a link is followed only while it
/// stays inside `root`.
fn secure_parent(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let outside = || {
        format!(
            "the destination `{}` leaves the plugin's data directory",
            relative.display()
        )
    };
    let mut current = root.to_path_buf();
    let Some(parent) = relative.parent() else {
        return Ok(current);
    };
    for part in parent.components() {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let real = current.canonicalize().map_err(|_| outside())?;
                if !real.starts_with(root) || !real.is_dir() {
                    return Err(outside());
                }
                current = real;
            }
            Ok(_) => {
                return Err(format!(
                    "`{}` in the destination is a file",
                    part.as_os_str().to_string_lossy()
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&current).map_err(|error| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(current)
}

/// Moves the finished `result` to `dest` under the data directory,
/// replacing what is there, and returns where it is.
fn move_into_place(result: &Path, data_dir: &Path, dest: &Path) -> Result<PathBuf, String> {
    let root = data_dir
        .canonicalize()
        .map_err(|error| format!("cannot open {}: {error}", data_dir.display()))?;
    let parent = secure_parent(&root, dest)?;
    let name = dest
        .file_name()
        .ok_or_else(|| "the destination has no name".to_owned())?;
    let target = parent.join(name);
    match std::fs::symlink_metadata(&target) {
        // A file or a link is replaced by the rename itself, a directory
        // has to make way first.
        Ok(metadata) if metadata.is_dir() => {
            let old = result.with_file_name("replaced");
            std::fs::rename(&target, &old).map_err(|error| error.to_string())?;
        }
        Ok(_) if result.is_dir() => {
            std::fs::remove_file(&target).map_err(|error| error.to_string())?;
        }
        _ => {}
    }
    std::fs::rename(result, &target)
        .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
    Ok(target)
}

/// A fresh directory for one download, removed when dropped.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create(root: &Path) -> Result<Self, String> {
        let path = root.join(unique_name("download"));
        std::fs::create_dir_all(&path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::{
        manifest::DownloadRule,
        rules::DownloadRuleMatch as _,
        testing::{FixtureServer, Route, sha256_hex, zip_bytes},
    };

    struct Fixture {
        tmp: tempfile::TempDir,
        server: FixtureServer,
        scope: DownloadScope,
    }

    impl Fixture {
        /// A data directory and a server; the rules allow `/ok/**` on it.
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let data_dir = tmp.path().join("data").join("probe");
            std::fs::create_dir_all(&data_dir).unwrap();
            let rules = [DownloadRule::new("127.0.0.1", "/ok/**")];
            let scope = DownloadScope {
                data_dir,
                temp_root: tmp.path().join("data").join(TEMP_DIR_NAME),
                max_bytes: 1024 * 1024,
                proxy: Some(ProxySetting::Direct),
                policy: Arc::new(move |host, path| {
                    rules.iter().any(|rule| rule.matches(host, path))
                }),
            };
            Self {
                tmp,
                server: FixtureServer::start(),
                scope,
            }
        }

        fn download(&self, path: &str, dest: &str, unpack: ArchiveKind) -> Download {
            Download {
                url: self.server.url(path),
                sha256: None,
                dest: check_dest(dest).unwrap(),
                unpack,
            }
        }

        fn run(&self, download: &Download) -> Result<PathBuf, String> {
            run(
                download,
                &self.scope,
                &AtomicBool::new(false),
                &mut |_, _| {},
            )
        }

        fn data(&self) -> PathBuf {
            self.scope.data_dir.canonicalize().unwrap()
        }

        /// Nothing half-done is left behind.
        fn assert_clean(&self) {
            let leftovers: Vec<_> = std::fs::read_dir(&self.scope.temp_root)
                .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
                .unwrap_or_default();
            assert!(leftovers.is_empty(), "{leftovers:?}");
        }
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    /// A tar of `(name, bytes, mode)` files; a name ending in `/` is a
    /// directory.
    fn tar_bytes(files: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, bytes, mode) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(*mode);
            header.set_entry_type(if name.ends_with('/') {
                tar::EntryType::Directory
            } else {
                tar::EntryType::Regular
            });
            // `append_data` refuses `..`; write the name as it is.
            let field = &mut header.as_old_mut().name;
            field[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, *bytes).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn urls_need_https_and_a_granted_rule() {
        let rules = [DownloadRule::new("github.com", "/owner/repo/releases/**")];
        let policy: UrlPolicy =
            Arc::new(move |host, path| rules.iter().any(|rule| rule.matches(host, path)));
        let check = |url: &str| check_url(url, &policy);
        assert!(check("https://github.com/owner/repo/releases/download/v1/a.gz").is_ok());
        assert!(check("https://GitHub.com/owner/repo/releases/x?token=1").is_ok());
        assert!(check("https://github.com:443/owner/repo/releases/x").is_ok());
        for refused in [
            "https://github.com/owner/other/releases/x",
            "https://evil.example/owner/repo/releases/x",
            "https://objects.githubusercontent.com/owner/repo/releases/x",
        ] {
            assert!(
                matches!(check(refused), Err(UrlError::NotAllowed(_))),
                "{refused}"
            );
        }
        for malformed in [
            "http://github.com/owner/repo/releases/x",
            "https://github.com:8443/owner/repo/releases/x",
            "https://user@github.com/owner/repo/releases/x",
            "ftp://github.com/owner/repo/releases/x",
            "/owner/repo/releases/x",
            "not a url",
        ] {
            assert!(
                matches!(check(malformed), Err(UrlError::Malformed(_))),
                "{malformed}"
            );
        }
    }

    #[test]
    fn destinations_and_hashes_are_checked() {
        assert_eq!(check_dest("bin/tool"), Some("bin/tool".into()));
        for bad in ["", "../x", "/abs", "a/../../x", "a\\b"] {
            assert_eq!(check_dest(bad), None, "{bad}");
        }
        let hash = "AB".repeat(32);
        assert_eq!(check_sha256(&hash), Some("ab".repeat(32)));
        assert_eq!(check_sha256("abc"), None);
        assert_eq!(check_sha256(&"zz".repeat(32)), None);
    }

    #[test]
    fn a_plain_file_lands_at_its_destination() {
        let fixture = Fixture::new();
        fixture.server.serve("/ok/file.txt", "payload", None);
        let mut seen = Vec::new();
        let path = run(
            &fixture.download("/ok/file.txt", "nested/dir/file.txt", ArchiveKind::None),
            &fixture.scope,
            &AtomicBool::new(false),
            &mut |received, total| seen.push((received, total)),
        )
        .unwrap();
        assert_eq!(path, fixture.data().join("nested/dir/file.txt"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "payload");
        assert_eq!(seen.first(), Some(&(0, Some(7))));
        assert_eq!(seen.last(), Some(&(7, Some(7))));
        fixture.assert_clean();

        // A second download replaces the first.
        fixture.server.serve("/ok/file.txt", "newer", None);
        let path = fixture
            .run(&fixture.download("/ok/file.txt", "nested/dir/file.txt", ArchiveKind::None))
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "newer");
    }

    #[test]
    fn a_disallowed_host_or_path_is_refused_before_any_request() {
        let fixture = Fixture::new();
        fixture.server.serve("/other/file", "payload", None);
        let error = fixture
            .run(&fixture.download("/other/file", "file", ArchiveKind::None))
            .unwrap_err();
        assert!(error.contains("no download rule"), "{error}");
        // `localhost` is another host than the rule's 127.0.0.1.
        let mut download = fixture.download("/ok/file", "file", ArchiveKind::None);
        download.url = format!("http://localhost:{}/ok/file", fixture.server.port());
        let error = fixture.run(&download).unwrap_err();
        assert!(error.contains("no download rule"), "{error}");
        assert!(fixture.server.requests().is_empty());
        assert!(!fixture.data().join("file").exists());
    }

    #[test]
    fn redirects_are_followed_only_where_a_rule_allows() {
        let fixture = Fixture::new();
        fixture.server.serve("/ok/real", "payload", None);
        fixture
            .server
            .route("/ok/moved", Route::Redirect("/ok/real".into()));
        let path = fixture
            .run(&fixture.download("/ok/moved", "file", ArchiveKind::None))
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "payload");

        // To a host no rule names.
        fixture.server.serve("/ok/elsewhere", "stolen", None);
        fixture.server.route(
            "/ok/to-host",
            Route::Redirect(format!(
                "http://localhost:{}/ok/elsewhere",
                fixture.server.port()
            )),
        );
        let error = fixture
            .run(&fixture.download("/ok/to-host", "other", ArchiveKind::None))
            .unwrap_err();
        assert!(
            error.contains("redirected") && error.contains("localhost"),
            "{error}"
        );
        // To a path no rule covers.
        fixture.server.serve("/secret", "stolen", None);
        fixture
            .server
            .route("/ok/to-path", Route::Redirect("/secret".into()));
        let error = fixture
            .run(&fixture.download("/ok/to-path", "other", ArchiveKind::None))
            .unwrap_err();
        assert!(error.contains("redirected"), "{error}");
        assert!(!fixture.data().join("other").exists());
        let fetched: Vec<String> = fixture
            .server
            .requests()
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        assert!(!fetched.contains(&"/secret".to_owned()), "{fetched:?}");
        assert!(
            !fetched.contains(&"/ok/elsewhere".to_owned()),
            "{fetched:?}"
        );
        fixture.assert_clean();
    }

    #[test]
    fn the_hash_must_match() {
        let fixture = Fixture::new();
        fixture.server.serve("/ok/file", "payload", None);
        let mut download = fixture.download("/ok/file", "file", ArchiveKind::None);
        download.sha256 = Some(sha256_hex(b"something else"));
        let error = fixture.run(&download).unwrap_err();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!fixture.data().join("file").exists());
        fixture.assert_clean();

        download.sha256 = Some(sha256_hex(b"payload"));
        assert!(fixture.run(&download).is_ok());
    }

    #[test]
    fn downloads_over_the_cap_are_refused() {
        let mut fixture = Fixture::new();
        fixture.scope.max_bytes = 1000;
        fixture.server.serve("/ok/big", vec![7u8; 1001], None);
        fixture.server.serve("/ok/fits", vec![7u8; 1000], None);
        let error = fixture
            .run(&fixture.download("/ok/big", "big", ArchiveKind::None))
            .unwrap_err();
        assert!(error.contains("larger than"), "{error}");
        assert!(!fixture.data().join("big").exists());
        assert!(
            fixture
                .run(&fixture.download("/ok/fits", "fits", ArchiveKind::None))
                .is_ok()
        );

        // What a small download unpacks to is capped as well.
        fixture
            .server
            .serve("/ok/bomb.gz", gzip(&vec![0u8; 1000 * 8 + 1]), None);
        let error = fixture
            .run(&fixture.download("/ok/bomb.gz", "bomb", ArchiveKind::Gzip))
            .unwrap_err();
        assert!(error.contains("too large"), "{error}");
        assert!(!fixture.data().join("bomb").exists());
        fixture.assert_clean();
    }

    #[test]
    fn gzip_unpacks_to_one_file_and_programs_become_executable() {
        let fixture = Fixture::new();
        fixture
            .server
            .serve("/ok/tool.gz", gzip(b"#!/bin/sh\necho hi\n"), None);
        fixture.server.serve("/ok/notes.gz", gzip(b"notes"), None);
        let tool = fixture
            .run(&fixture.download("/ok/tool.gz", "bin/tool", ArchiveKind::Gzip))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&tool).unwrap(),
            "#!/bin/sh\necho hi\n"
        );
        let notes = fixture
            .run(&fixture.download("/ok/notes.gz", "notes.txt", ArchiveKind::Gzip))
            .unwrap();
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "notes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&tool), 0o755);
            assert_eq!(mode(&notes), 0o644);
        }

        fixture.server.serve("/ok/broken.gz", "not gzip", None);
        let error = fixture
            .run(&fixture.download("/ok/broken.gz", "broken", ArchiveKind::Gzip))
            .unwrap_err();
        assert!(error.contains("cannot unpack"), "{error}");
        fixture.assert_clean();
    }

    #[test]
    fn tar_gzip_unpacks_into_a_directory() {
        let fixture = Fixture::new();
        let archive = gzip(&tar_bytes(&[
            ("./", b"", 0o755),
            ("pkg/", b"", 0o755),
            ("pkg/bin/tool", b"run", 0o755),
            ("pkg/README", b"read me", 0o644),
        ]));
        fixture.server.serve("/ok/pkg.tar.gz", archive, None);
        let dir = fixture
            .run(&fixture.download("/ok/pkg.tar.gz", "tools/pkg", ArchiveKind::TarGzip))
            .unwrap();
        assert_eq!(dir, fixture.data().join("tools/pkg"));
        assert_eq!(
            std::fs::read_to_string(dir.join("pkg/bin/tool")).unwrap(),
            "run"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("pkg/README")).unwrap(),
            "read me"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.join("pkg/bin/tool"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }

        // Unpacking again replaces the directory whole.
        let archive = gzip(&tar_bytes(&[("only", b"new", 0o644)]));
        fixture.server.serve("/ok/pkg.tar.gz", archive, None);
        let dir = fixture
            .run(&fixture.download("/ok/pkg.tar.gz", "tools/pkg", ArchiveKind::TarGzip))
            .unwrap();
        assert!(dir.join("only").is_file());
        assert!(!dir.join("pkg").exists());
        fixture.assert_clean();
    }

    #[test]
    fn zip_unpacks_into_a_directory() {
        let fixture = Fixture::new();
        let archive = zip_bytes(&[("a.txt", b"a"), ("sub/b.txt", b"b")]);
        fixture.server.serve("/ok/pkg.zip", archive, None);
        let dir = fixture
            .run(&fixture.download("/ok/pkg.zip", "pkg", ArchiveKind::Zip))
            .unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(dir.join("sub/b.txt")).unwrap(), "b");
        fixture.assert_clean();
    }

    #[test]
    fn archive_entries_cannot_leave_the_destination() {
        let fixture = Fixture::new();
        let outside = fixture.tmp.path().join("data").join("evil.txt");
        for (name, archive, kind) in [
            (
                "slip.zip",
                zip_bytes(&[("ok.txt", b"ok"), ("../../evil.txt", b"evil")]),
                ArchiveKind::Zip,
            ),
            (
                "abs.zip",
                zip_bytes(&[("/tmp/intelicraft-evil.txt", b"evil")]),
                ArchiveKind::Zip,
            ),
            (
                "slip.tar.gz",
                gzip(&tar_bytes(&[
                    ("ok.txt", b"ok", 0o644),
                    ("../../evil.txt", b"evil", 0o644),
                ])),
                ArchiveKind::TarGzip,
            ),
        ] {
            fixture.server.serve(&format!("/ok/{name}"), archive, None);
            let error = fixture
                .run(&fixture.download(&format!("/ok/{name}"), "pkg", kind))
                .unwrap_err();
            assert!(
                error.contains("would leave the destination"),
                "{name}: {error}"
            );
            assert!(!fixture.data().join("pkg").exists(), "{name}");
            assert!(!outside.exists(), "{name}");
        }
        fixture.assert_clean();
    }

    #[cfg(unix)]
    #[test]
    fn links_in_archives_and_in_the_destination_are_refused() {
        let fixture = Fixture::new();
        // A tar with a link to a file outside.
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        builder
            .append_link(&mut header, "passwd", "/etc/passwd")
            .unwrap();
        let archive = gzip(&builder.into_inner().unwrap());
        fixture.server.serve("/ok/link.tar.gz", archive, None);
        let error = fixture
            .run(&fixture.download("/ok/link.tar.gz", "pkg", ArchiveKind::TarGzip))
            .unwrap_err();
        assert!(error.contains("is a link"), "{error}");
        assert!(!fixture.data().join("pkg").exists());

        // The plugin planted a link out of its data directory.
        let outside = fixture.tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, fixture.scope.data_dir.join("escape")).unwrap();
        fixture.server.serve("/ok/file", "payload", None);
        let error = fixture
            .run(&fixture.download("/ok/file", "escape/file", ArchiveKind::None))
            .unwrap_err();
        assert!(
            error.contains("leaves the plugin's data directory"),
            "{error}"
        );
        assert!(!outside.join("file").exists());

        // A link standing where the file goes is replaced, not followed.
        std::fs::write(outside.join("victim"), "untouched").unwrap();
        std::os::unix::fs::symlink(outside.join("victim"), fixture.scope.data_dir.join("file"))
            .unwrap();
        let path = fixture
            .run(&fixture.download("/ok/file", "file", ArchiveKind::None))
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "payload");
        assert_eq!(
            std::fs::read_to_string(outside.join("victim")).unwrap(),
            "untouched"
        );
        fixture.assert_clean();
    }

    #[test]
    fn a_cancelled_download_leaves_nothing() {
        let fixture = Fixture::new();
        fixture.server.serve("/ok/file", vec![1u8; 300_000], None);
        let cancelled = AtomicBool::new(false);
        // Cancel as soon as the first bytes arrive.
        let error = run(
            &fixture.download("/ok/file", "file", ArchiveKind::None),
            &fixture.scope,
            &cancelled,
            &mut |received, _| {
                if received > 0 {
                    cancelled.store(true, Ordering::SeqCst);
                }
            },
        )
        .unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
        assert!(!fixture.data().join("file").exists());
        fixture.assert_clean();

        // Cancelled before it starts: no request is made.
        let before = fixture.server.requests().len();
        let error = run(
            &fixture.download("/ok/file", "file", ArchiveKind::None),
            &fixture.scope,
            &AtomicBool::new(true),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
        assert_eq!(fixture.server.requests().len(), before);
    }

    #[test]
    fn server_errors_are_reported() {
        let fixture = Fixture::new();
        let error = fixture
            .run(&fixture.download("/ok/missing", "file", ArchiveKind::None))
            .unwrap_err();
        assert!(error.contains("HTTP 404"), "{error}");
        fixture.assert_clean();
    }
}
