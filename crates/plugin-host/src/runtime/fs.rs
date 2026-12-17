//! The capability check behind the `fs` host interface.

use std::path::{Component, Path, PathBuf};

use crate::{
    manifest::{FsAccess, FsRootKind},
    model::HostError,
};

/// Largest file `fs.read` returns.
const MAX_READ_BYTES: u64 = 64 << 20;

/// A directory tree granted to a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantedRoot {
    pub kind: FsRootKind,
    pub access: FsAccess,
    /// Canonical host path.
    pub host_path: PathBuf,
    /// Where WASI mounts it.
    pub guest_path: &'static str,
}

impl GrantedRoot {
    /// Canonicalizes `host_path`; fails when the directory does not exist.
    pub fn new(kind: FsRootKind, access: FsAccess, host_path: &Path) -> std::io::Result<Self> {
        let guest_path = match kind {
            FsRootKind::Project => "/project",
            FsRootKind::Plugin => "/plugin",
            FsRootKind::Data => "/data",
        };
        Ok(Self {
            kind,
            access,
            host_path: host_path.canonicalize()?,
            guest_path,
        })
    }
}

/// The roots a plugin may read through the `fs` interface.
#[derive(Clone, Debug, Default)]
pub(crate) struct FsScope {
    roots: Vec<GrantedRoot>,
}

impl FsScope {
    pub fn new(roots: Vec<GrantedRoot>) -> Self {
        Self { roots }
    }

    /// Maps a plugin-supplied path to a real path inside a granted root.
    ///
    /// The path is checked twice: lexically (so a path outside every root is
    /// denied without touching the disk, revealing nothing about what exists
    /// there), then again after resolving symlinks.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, HostError> {
        let denied =
            || HostError::CapabilityDenied(format!("`{path}` is outside the granted roots"));
        let lexical = normalize(Path::new(path)).ok_or_else(denied)?;
        if !self.contains(&lexical) {
            return Err(denied());
        }
        let real = lexical.canonicalize().map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => HostError::NotFound(path.to_owned()),
            _ => HostError::Failed(format!("{path}: {error}")),
        })?;
        if !self.contains(&real) {
            return Err(denied());
        }
        Ok(real)
    }

    fn contains(&self, path: &Path) -> bool {
        self.roots
            .iter()
            .any(|root| path.starts_with(&root.host_path))
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, HostError> {
        let real = self.resolve(path)?;
        let failed = |error: std::io::Error| HostError::Failed(format!("{path}: {error}"));
        let metadata = std::fs::metadata(&real).map_err(failed)?;
        if !metadata.is_file() {
            return Err(HostError::InvalidArgument(format!(
                "`{path}` is not a file"
            )));
        }
        if metadata.len() > MAX_READ_BYTES {
            return Err(HostError::Failed(format!(
                "`{path}` is larger than {} MiB",
                MAX_READ_BYTES >> 20
            )));
        }
        std::fs::read(&real).map_err(failed)
    }

    pub fn read_text(&self, path: &str) -> Result<String, HostError> {
        String::from_utf8(self.read(path)?)
            .map_err(|_| HostError::Failed(format!("`{path}` is not UTF-8")))
    }

    /// Entries of a directory as `(name, kind)`, sorted by name.
    pub fn list(&self, path: &str) -> Result<Vec<(String, EntryKind)>, HostError> {
        let real = self.resolve(path)?;
        let failed = |error: std::io::Error| HostError::Failed(format!("{path}: {error}"));
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&real).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let kind = match entry.file_type() {
                Ok(kind) if kind.is_file() => EntryKind::File,
                Ok(kind) if kind.is_dir() => EntryKind::Directory,
                _ => EntryKind::Other,
            };
            entries.push((entry.file_name().to_string_lossy().into_owned(), kind));
        }
        entries.sort();
        Ok(entries)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum EntryKind {
    File,
    Directory,
    Other,
}

/// Resolves `.` and `..` without touching the disk. `None` when the path is
/// relative or climbs above the filesystem root.
fn normalize(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
        }
    }
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        scope: FsScope,
    }

    /// `<tmp>/project/{hello.txt, sub/inner.txt}` is granted;
    /// `<tmp>/secret.txt` is not.
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("hello.txt"), "hello").unwrap();
        std::fs::write(root.join("sub/inner.txt"), "inner").unwrap();
        std::fs::write(base.join("secret.txt"), "secret").unwrap();
        let scope = FsScope::new(vec![
            GrantedRoot::new(FsRootKind::Project, FsAccess::Read, &root).unwrap(),
        ]);
        Fixture {
            _dir: dir,
            root,
            scope,
        }
    }

    fn path(root: &Path, relative: &str) -> String {
        format!("{}/{relative}", root.display())
    }

    #[test]
    fn reads_and_lists_inside_the_root() {
        let f = fixture();
        assert_eq!(
            f.scope.read_text(&path(&f.root, "hello.txt")).unwrap(),
            "hello"
        );
        assert_eq!(
            f.scope
                .read(&path(&f.root, "sub/../sub/inner.txt"))
                .unwrap(),
            b"inner"
        );
        assert_eq!(
            f.scope.list(&f.root.display().to_string()).unwrap(),
            [
                ("hello.txt".to_owned(), EntryKind::File),
                ("sub".to_owned(), EntryKind::Directory)
            ]
        );
        assert_eq!(
            f.scope.read(&path(&f.root, "missing.txt")),
            Err(HostError::NotFound(path(&f.root, "missing.txt")))
        );
        assert!(matches!(
            f.scope.read(&path(&f.root, "sub")),
            Err(HostError::InvalidArgument(_))
        ));
    }

    #[test]
    fn denies_paths_outside_the_root() {
        let f = fixture();
        let denied = |p: &str| matches!(f.scope.read(p), Err(HostError::CapabilityDenied(_)));
        assert!(denied(&path(&f.root, "../secret.txt")));
        assert!(denied(&path(&f.root, "sub/../../secret.txt")));
        assert!(denied("/etc/hostname"));
        // Missing files outside the root are denied, not "not found".
        assert!(denied("/definitely/not/here"));
        assert!(denied("hello.txt"));
        assert!(denied(""));
        assert!(denied("/../.."));
        // A sibling whose name merely starts with the root's name.
        assert!(denied(&format!("{}-other/x", f.root.display())));
        assert!(matches!(
            f.scope.list(f.root.parent().unwrap().to_str().unwrap()),
            Err(HostError::CapabilityDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn denies_symlinks_that_leave_the_root() {
        let f = fixture();
        let secret = f.root.parent().unwrap().join("secret.txt");
        std::os::unix::fs::symlink(&secret, f.root.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(f.root.join("hello.txt"), f.root.join("ok.txt")).unwrap();
        assert!(matches!(
            f.scope.read(&path(&f.root, "link.txt")),
            Err(HostError::CapabilityDenied(_))
        ));
        assert_eq!(
            f.scope.read_text(&path(&f.root, "ok.txt")).unwrap(),
            "hello"
        );
    }

    #[test]
    fn an_empty_scope_denies_everything() {
        let f = fixture();
        assert!(matches!(
            FsScope::default().read(&path(&f.root, "hello.txt")),
            Err(HostError::CapabilityDenied(_))
        ));
    }
}
