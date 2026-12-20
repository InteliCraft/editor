//! Plugin packages on disk: unpacking a `<id>-<version>.zip` into a staging
//! directory, checking it, and switching it into the plugins directory in
//! one rename.
//!
//! Staging happens in `<plugins dir>/.staging/`, on the same file system as
//! the packages, so the switch is a `rename` and discovery never sees a
//! half-written package (it only looks one level deep for `plugin.toml`).

use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest as _, Sha256};

use crate::manifest::{MANIFEST_FILE_NAME, ManifestError, PluginManifest};

/// The staging directory's name inside the plugins directory.
pub const STAGING_DIR_NAME: &str = ".staging";

/// The largest package accepted, unpacked.
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
/// The most entries a package may have.
const MAX_ENTRIES: usize = 4096;

/// Why a package could not be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstallError {
    /// Reading or writing files failed.
    Io(String),
    /// The archive is not a valid zip.
    Archive(String),
    /// An entry would land outside the package (`..`, an absolute path, a
    /// link).
    UnsafePath(String),
    /// The archive is larger than the host accepts unpacked.
    TooLarge,
    /// The download's size differs from the index.
    SizeMismatch {
        /// What the index promised.
        expected: u64,
        /// What arrived.
        actual: u64,
    },
    /// The download's SHA-256 differs from the index.
    DigestMismatch {
        /// What the index promised, lowercase hex.
        expected: String,
        /// What arrived, lowercase hex.
        actual: String,
    },
    /// The package's manifest is missing or invalid.
    Manifest(ManifestError),
    /// The package is not the plugin that was asked for.
    WrongPlugin {
        /// The id that was expected.
        expected: String,
        /// The id the manifest has.
        actual: String,
    },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(f, "{message}"),
            Self::Archive(message) => write!(f, "the plugin archive is damaged: {message}"),
            Self::UnsafePath(path) => {
                write!(f, "the plugin archive has an unsafe path: {path}")
            }
            Self::TooLarge => write!(f, "the plugin archive is too large"),
            Self::SizeMismatch { expected, actual } => write!(
                f,
                "the download has {actual} bytes, but the plugin repository lists {expected}"
            ),
            Self::DigestMismatch { .. } => write!(
                f,
                "the download's SHA-256 does not match the plugin repository"
            ),
            Self::Manifest(error) => write!(f, "{error}"),
            Self::WrongPlugin { expected, actual } => {
                write!(f, "the package is the plugin `{actual}`, not `{expected}`")
            }
        }
    }
}

impl std::error::Error for InstallError {}

impl From<ManifestError> for InstallError {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

fn io_error(context: &str, path: &Path, error: io::Error) -> InstallError {
    InstallError::Io(format!("cannot {context} {}: {error}", path.display()))
}

/// The size and SHA-256 a download must have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedDigest {
    size: u64,
    sha256: String,
}

impl ExpectedDigest {
    /// `sha256` is hex, either case.
    pub fn new(size: u64, sha256: impl Into<String>) -> Self {
        Self {
            size,
            sha256: sha256.into().to_ascii_lowercase(),
        }
    }

    /// The size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The SHA-256, lowercase hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Checks `size` and `digest` (lowercase hex) against this.
    pub fn check(&self, size: u64, digest: &str) -> Result<(), InstallError> {
        if size != self.size {
            return Err(InstallError::SizeMismatch {
                expected: self.size,
                actual: size,
            });
        }
        if digest != self.sha256 {
            return Err(InstallError::DigestMismatch {
                expected: self.sha256.clone(),
                actual: digest.to_owned(),
            });
        }
        Ok(())
    }
}

/// SHA-256 of a file and its size.
pub fn file_digest(path: &Path) -> Result<(u64, String), InstallError> {
    let mut file = File::open(path).map_err(|error| io_error("open", path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| io_error("read", path, error))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((size, to_hex(&hasher.finalize())))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A staging directory that is removed when dropped, unless kept.
#[derive(Debug)]
struct StagingDir {
    path: PathBuf,
    keep: bool,
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// A checked package in the staging directory, ready to be switched in
/// with [`crate::PluginManager::install`]. Dropping it removes the staged
/// files.
#[derive(Debug)]
pub struct StagedPackage {
    dir: StagingDir,
    manifest: PluginManifest,
}

impl StagedPackage {
    /// The validated manifest.
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Where the files are now.
    pub fn dir(&self) -> &Path {
        &self.dir.path
    }

    /// Moves the package to `<plugins_dir>/<id>/`, replacing what is there
    /// with one rename. The previous package is moved aside first and
    /// deleted afterwards; if the switch fails it is put back.
    pub(crate) fn commit(mut self, plugins_dir: &Path) -> Result<PathBuf, InstallError> {
        let target = plugins_dir.join(self.manifest.id());
        let aside =
            staging_dir(plugins_dir).join(unique_name(&format!("{}.old", self.manifest.id())));
        let had_previous = target.exists();
        if had_previous {
            std::fs::rename(&target, &aside)
                .map_err(|error| io_error("move aside", &target, error))?;
        }
        if let Err(error) = std::fs::rename(&self.dir.path, &target) {
            if had_previous {
                let _ = std::fs::rename(&aside, &target);
            }
            return Err(io_error("install", &target, error));
        }
        self.dir.keep = true;
        if had_previous {
            let _ = std::fs::remove_dir_all(&aside);
        }
        Ok(target)
    }
}

/// `<plugins_dir>/.staging`.
pub(crate) fn staging_dir(plugins_dir: &Path) -> PathBuf {
    plugins_dir.join(STAGING_DIR_NAME)
}

/// A name no other staging operation of this process uses.
pub(crate) fn unique_name(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Creates a fresh directory under the staging directory, removed on drop.
fn new_staging_dir(plugins_dir: &Path, prefix: &str) -> Result<StagingDir, InstallError> {
    let path = staging_dir(plugins_dir).join(unique_name(prefix));
    std::fs::create_dir_all(&path).map_err(|error| io_error("create", &path, error))?;
    Ok(StagingDir { path, keep: false })
}

/// Unpacks `archive` into a new staging directory under `plugins_dir`,
/// after checking it against `expected` when given, and validates the
/// manifest. `expected_id` rejects a package of another plugin.
pub fn stage_zip(
    archive: &Path,
    plugins_dir: &Path,
    expected: Option<&ExpectedDigest>,
    expected_id: Option<&str>,
) -> Result<StagedPackage, InstallError> {
    if let Some(expected) = expected {
        let (size, digest) = file_digest(archive)?;
        expected.check(size, &digest)?;
    }
    // From here on, the guard removes the directory on any error.
    let dir = new_staging_dir(plugins_dir, "package")?;
    unpack(archive, &dir.path)?;
    let manifest = PluginManifest::load(&dir.path)?;
    check_id(&manifest, expected_id)?;
    Ok(StagedPackage { dir, manifest })
}

/// Copies a package directory (a dev build) into a new staging directory
/// and validates its manifest.
pub fn stage_dir(source: &Path, plugins_dir: &Path) -> Result<StagedPackage, InstallError> {
    PluginManifest::load(source)?;
    let dir = new_staging_dir(plugins_dir, "package")?;
    copy_tree(source, &dir.path, 0)?;
    let manifest = PluginManifest::load(&dir.path)?;
    Ok(StagedPackage { dir, manifest })
}

fn check_id(manifest: &PluginManifest, expected_id: Option<&str>) -> Result<(), InstallError> {
    match expected_id {
        Some(expected) if expected != manifest.id() => Err(InstallError::WrongPlugin {
            expected: expected.to_owned(),
            actual: manifest.id().to_owned(),
        }),
        _ => Ok(()),
    }
}

fn copy_tree(source: &Path, target: &Path, depth: usize) -> Result<(), InstallError> {
    if depth > 16 {
        return Err(InstallError::UnsafePath(source.display().to_string()));
    }
    let entries = std::fs::read_dir(source).map_err(|error| io_error("read", source, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| io_error("read", source, error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| io_error("read", &entry.path(), error))?;
        let to = target.join(entry.file_name());
        if file_type.is_dir() {
            std::fs::create_dir_all(&to).map_err(|error| io_error("create", &to, error))?;
            copy_tree(&entry.path(), &to, depth + 1)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &to).map_err(|error| io_error("copy", &to, error))?;
        }
        // Links are skipped: a package is plain files.
    }
    Ok(())
}

/// The path an archive entry may be written to, relative to the package:
/// only normal components, no root, no `..`, no drive prefix.
pub(crate) fn safe_relative_path(name: &str) -> Option<PathBuf> {
    if name.contains('\\') || name.contains('\0') {
        return None;
    }
    let path = Path::new(name);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

fn entry_name(
    name: Result<std::borrow::Cow<'_, str>, zip::result::ZipError>,
) -> Result<String, InstallError> {
    name.map(std::borrow::Cow::into_owned)
        .map_err(|error| InstallError::Archive(error.to_string()))
}

fn unpack(archive: &Path, target: &Path) -> Result<(), InstallError> {
    let file = File::open(archive).map_err(|error| io_error("open", archive, error))?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|error| InstallError::Archive(error.to_string()))?;
    if zip.len() > MAX_ENTRIES {
        return Err(InstallError::TooLarge);
    }
    // Check every name before writing anything.
    let mut total = 0u64;
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|error| InstallError::Archive(error.to_string()))?;
        let name = entry_name(entry.name())?;
        if safe_relative_path(&name).is_none() || entry.is_symlink() {
            return Err(InstallError::UnsafePath(name));
        }
        total = total.saturating_add(entry.size());
    }
    if total > MAX_UNPACKED_BYTES {
        return Err(InstallError::TooLarge);
    }

    let mut written = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| InstallError::Archive(error.to_string()))?;
        let name = entry_name(entry.name())?;
        let relative =
            safe_relative_path(&name).ok_or_else(|| InstallError::UnsafePath(name.clone()))?;
        let path = target.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|error| io_error("create", &path, error))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| io_error("create", parent, error))?;
        }
        let mut out = File::create(&path).map_err(|error| io_error("create", &path, error))?;
        // The declared sizes can lie; count what is actually inflated.
        let mut limited = (&mut entry).take(MAX_UNPACKED_BYTES - written + 1);
        let copied = io::copy(&mut limited, &mut out)
            .map_err(|error| InstallError::Archive(error.to_string()))?;
        written += copied;
        if written > MAX_UNPACKED_BYTES {
            return Err(InstallError::TooLarge);
        }
        out.flush()
            .map_err(|error| io_error("write", &path, error))?;
    }
    if !target.join(MANIFEST_FILE_NAME).is_file() {
        return Err(InstallError::Manifest(ManifestError::Io(format!(
            "the archive has no {MANIFEST_FILE_NAME} at its root"
        ))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_relative_paths_are_safe() {
        assert_eq!(
            safe_relative_path("plugin.toml"),
            Some("plugin.toml".into())
        );
        assert_eq!(
            safe_relative_path("./queries/a.scm"),
            Some("queries/a.scm".into())
        );
        for unsafe_name in ["../x", "a/../../x", "/etc/passwd", "a\\..\\x", "", "."] {
            assert_eq!(safe_relative_path(unsafe_name), None, "{unsafe_name}");
        }
    }

    #[test]
    fn digest_checks_size_then_hash() {
        let expected = ExpectedDigest::new(3, "ABC");
        assert_eq!(expected.sha256(), "abc");
        assert!(matches!(
            expected.check(4, "abc"),
            Err(InstallError::SizeMismatch { .. })
        ));
        assert!(matches!(
            expected.check(3, "abd"),
            Err(InstallError::DigestMismatch { .. })
        ));
        assert_eq!(expected.check(3, "abc"), Ok(()));
    }
}
