//! Where installed tools are found.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::pinned::Tool;

/// The marker file an install writes last; a directory without it is a
/// partial install.
pub(crate) const INSTALLED_MARKER: &str = ".installed";

/// A found tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// An install directory (`.cache/tools/<name>/current` or the user's
    /// `tools/<name>/<version>`).
    Installed(PathBuf),
    /// An executable on `PATH`.
    OnPath(PathBuf),
}

impl Resolved {
    /// The install directory or the executable.
    pub fn path(&self) -> &Path {
        match self {
            Self::Installed(path) | Self::OnPath(path) => path,
        }
    }
}

/// The places tools are looked up, in order:
///
/// 1. `<repo>/.cache/tools/<name>/current` (development builds only, where
///    `cargo xtask setup-tools` installs);
/// 2. `<data dir>/intelicraft/tools/<name>/<version>` (where the
///    application installs on request);
/// 3. `PATH`, for tools with a usable `PATH` executable.
#[derive(Clone, Debug, Default)]
pub struct ToolDirs {
    dev: Option<PathBuf>,
    user: Option<PathBuf>,
    path: Option<OsString>,
}

impl ToolDirs {
    /// Explicit roots, for tests and embedders.
    pub fn new(dev: Option<PathBuf>, user: Option<PathBuf>, path: Option<OsString>) -> Self {
        Self { dev, user, path }
    }

    /// The roots of this build and machine.
    pub fn detect() -> Self {
        let dev = cfg!(debug_assertions)
            .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tools"))
            .and_then(|dir| dir.canonicalize().ok());
        let user = dirs::data_dir().map(|dir| dir.join("intelicraft").join("tools"));
        Self::new(dev, user, process::search_path())
    }

    /// The development tools root, when there is one.
    pub fn dev_root(&self) -> Option<&Path> {
        self.dev.as_deref()
    }

    /// The root the application installs into.
    pub fn user_root(&self) -> Option<&Path> {
        self.user.as_deref()
    }

    /// Where `tool` is, by the order above. Blocking (file checks).
    pub fn resolve(&self, tool: &Tool) -> Option<Resolved> {
        self.installed(tool).map(Resolved::Installed).or_else(|| {
            tool.path_executable
                .and_then(|exe| self.find_on_path(exe))
                .map(Resolved::OnPath)
        })
    }

    /// The install directory of `tool`, without the `PATH` fallback.
    pub fn installed(&self, tool: &Tool) -> Option<PathBuf> {
        let dev = self
            .dev
            .as_ref()
            .map(|root| root.join(tool.name).join("current"));
        let user = self
            .user
            .as_ref()
            .map(|root| root.join(tool.name).join(tool.version));
        dev.into_iter()
            .chain(user)
            .find(|dir| dir.join(INSTALLED_MARKER).is_file())
    }

    /// `name` on this `PATH`.
    pub fn find_on_path(&self, name: &str) -> Option<PathBuf> {
        find_in(self.path.as_ref()?, name)
    }
}

/// `name` on the `PATH` children search (the login shell's when read).
/// Blocking.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    find_in(&process::search_path()?, name)
}

fn find_in(path: &OsString, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|dir| {
        let candidate = dir.join(name);
        if process::is_host_file(&candidate) {
            return Some(candidate);
        }
        let exe = candidate.with_extension("exe");
        (cfg!(windows) && exe.is_file()).then_some(exe)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pinned::{Source, tool};

    fn installed(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(INSTALLED_MARKER), "x").unwrap();
    }

    #[test]
    fn resolution_order_is_dev_then_user_then_path() {
        let temp = tempfile::tempdir().unwrap();
        let dev = temp.path().join("dev");
        let user = temp.path().join("user");
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("thing"), "").unwrap();
        let path = std::env::join_paths([&bin]).unwrap();
        let tool = Tool {
            name: "thing",
            display_name: "Thing",
            version: "1.0",
            source: Source::Npm {
                package_json: "{}",
                package_lock: "{}",
            },
            path_executable: Some("thing"),
            executables: &[],
        };
        let dirs = ToolDirs::new(Some(dev.clone()), Some(user.clone()), Some(path));

        assert_eq!(
            dirs.resolve(&tool),
            Some(Resolved::OnPath(bin.join("thing")))
        );

        // A partial install (no marker) is skipped.
        std::fs::create_dir_all(user.join("thing/1.0")).unwrap();
        assert!(matches!(dirs.resolve(&tool), Some(Resolved::OnPath(_))));

        installed(&user.join("thing/1.0"));
        assert_eq!(
            dirs.resolve(&tool),
            Some(Resolved::Installed(user.join("thing/1.0")))
        );
        // Another version in the user root does not count.
        installed(&user.join("thing/0.9"));

        installed(&dev.join("thing/current"));
        assert_eq!(
            dirs.resolve(&tool),
            Some(Resolved::Installed(dev.join("thing/current")))
        );

        let none = ToolDirs::new(None, None, None);
        assert_eq!(none.resolve(&tool), None);
        // Without a PATH executable, nothing is found on PATH.
        assert_eq!(
            ToolDirs::new(None, None, std::env::var_os("PATH")).resolve(tool_named("js-debug")),
            None
        );
    }

    fn tool_named(name: &str) -> &'static Tool {
        tool(name).unwrap()
    }
}
