//! What the Project view hides, excludes, and marks as ignored, and how a
//! directory listing is classified.
//!
//! IntelliJ distinguishes three things, and so does Intelicraft:
//!
//! - **Hidden** names never appear: `FileTypeManager`'s default "Ignored
//!   files and folders" list (`.git`, `.hg`, `.DS_Store`, …).
//! - **Excluded** folders are shown with the orange `excludeRoot` icon and
//!   are not indexed: Cargo's `target/` (the Rust plugin excludes it) and
//!   `node_modules/`, plus any folder the project excludes explicitly.
//! - **Ignored** entries match a `.gitignore`; VCS paints them in the
//!   ignored file-status color.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::SharedString;
use ignore::Match;
use ignore::gitignore::Gitignore;

use crate::sort::natural_cmp;

/// `FileTypeManagerImpl.DEFAULT_IGNORED`: names the IDE never shows.
const HIDDEN_NAMES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "CVS",
    "_svn",
    ".DS_Store",
    "__pycache__",
    "vssver.scc",
    "vssver2.scc",
];
/// Suffixes of `FileTypeManagerImpl.DEFAULT_IGNORED` (`*.pyc;*.pyo;*.rbc;*.yarb;*~`).
const HIDDEN_SUFFIXES: &[&str] = &[".pyc", ".pyo", ".rbc", ".yarb", "~"];

/// The manifest that makes a folder a Cargo package (a module root).
const CARGO_MANIFEST: &str = "Cargo.toml";

/// What a folder is to the project, which picks its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FolderRole {
    /// An ordinary folder.
    Plain,
    /// A Cargo package root: a module content root.
    Module,
    /// `src`, `benches` or `examples` of a Cargo package: a source root.
    Sources,
    /// `tests` of a Cargo package: a test source root.
    Tests,
    /// An excluded folder such as `target`.
    Excluded,
}

/// One child of a listed directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    path: Arc<Path>,
    name: SharedString,
    folder: Option<FolderRole>,
    in_excluded: bool,
    ignored: bool,
}

impl DirEntry {
    /// The absolute path.
    pub fn path(&self) -> &Arc<Path> {
        &self.path
    }

    /// The file name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Whether this is a directory.
    pub fn is_dir(&self) -> bool {
        self.folder.is_some()
    }

    /// The folder role, `None` for files.
    pub fn folder_role(&self) -> Option<FolderRole> {
        self.folder
    }

    /// Whether this is an excluded folder itself.
    pub fn is_excluded(&self) -> bool {
        self.folder == Some(FolderRole::Excluded)
    }

    /// Whether this entry lies inside an excluded folder.
    pub fn is_in_excluded(&self) -> bool {
        self.in_excluded
    }

    /// Whether a `.gitignore` ignores this entry.
    pub fn is_ignored(&self) -> bool {
        self.ignored
    }
}

/// Whether the IDE never shows `name`.
pub fn is_hidden_name(name: &str) -> bool {
    HIDDEN_NAMES.contains(&name) || HIDDEN_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

/// The project's exclusion and ignore rules. Shared with background
/// listing tasks; `.gitignore` files are parsed once and cached.
#[derive(Debug, Default)]
pub struct ExcludeRules {
    roots: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
    gitignores: Mutex<HashMap<PathBuf, Option<Arc<Gitignore>>>>,
}

impl ExcludeRules {
    /// Rules for a project with `roots`, excluding `excluded` explicitly on
    /// top of the defaults.
    pub fn new(roots: Vec<PathBuf>, excluded: Vec<PathBuf>) -> Self {
        Self {
            roots,
            excluded,
            gitignores: Mutex::default(),
        }
    }

    /// The project roots.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Forgets the cached `.gitignore` of `dir`, after it changed.
    pub fn invalidate(&self, dir: &Path) {
        if let Ok(mut cache) = self.gitignores.lock() {
            cache.remove(dir);
        }
    }

    fn root_of(&self, path: &Path) -> Option<&Path> {
        self.roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
            .map(PathBuf::as_path)
    }

    /// Whether `dir` is an excluded folder itself. Blocking: may stat the
    /// parent's manifest.
    pub fn is_excluded_dir(&self, dir: &Path) -> bool {
        if self.excluded.iter().any(|excluded| excluded == dir) {
            return true;
        }
        let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        match name {
            "node_modules" => true,
            "target" => dir
                .parent()
                .is_some_and(|parent| parent.join(CARGO_MANIFEST).is_file()),
            _ => false,
        }
    }

    /// Whether `path` lies inside an excluded folder of its project root.
    pub fn is_inside_excluded(&self, path: &Path) -> bool {
        let Some(root) = self.root_of(path) else {
            return false;
        };
        path.ancestors()
            .skip(1)
            .take_while(|ancestor| ancestor.starts_with(root) && *ancestor != root)
            .any(|ancestor| self.is_excluded_dir(ancestor))
    }

    /// Whether `path` is excluded or inside an excluded folder.
    pub fn is_excluded(&self, path: &Path) -> bool {
        self.is_excluded_dir(path) || self.is_inside_excluded(path)
    }

    /// Whether a `.gitignore` between `path` and its project root ignores
    /// it. The deepest `.gitignore` with a matching rule decides. Blocking.
    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let Some(root) = self.root_of(path) else {
            return false;
        };
        for dir in path
            .ancestors()
            .skip(1)
            .take_while(|ancestor| ancestor.starts_with(root))
        {
            let Some(gitignore) = self.gitignore(dir) else {
                continue;
            };
            match gitignore.matched_path_or_any_parents(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }

    fn gitignore(&self, dir: &Path) -> Option<Arc<Gitignore>> {
        let mut cache = self.gitignores.lock().ok()?;
        cache
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let file = dir.join(".gitignore");
                file.is_file().then(|| Arc::new(Gitignore::new(&file).0))
            })
            .clone()
    }

    /// Lists `dir`: hidden names dropped, entries classified, folders
    /// first, then natural order. Blocking; run it on a background thread.
    pub fn list(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        let dir_excluded = self.is_excluded_dir(dir);
        let in_excluded = dir_excluded || self.is_inside_excluded(dir);
        let is_module = dir.join(CARGO_MANIFEST).is_file();
        let mut entries = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            if is_hidden_name(&name) {
                continue;
            }
            let path = item.path();
            // Follow symlinks: a link to a folder lists as a folder.
            let is_dir = fs::metadata(&path)
                .map(|meta| meta.is_dir())
                .unwrap_or(false);
            let folder = is_dir.then(|| self.folder_role(&path, &name, is_module));
            let ignored = self.is_ignored(&path, is_dir);
            entries.push(DirEntry {
                path: path.into(),
                name: name.into(),
                folder,
                in_excluded,
                ignored,
            });
        }
        entries.sort_by(compare_entries);
        Ok(entries)
    }

    fn folder_role(&self, path: &Path, name: &str, parent_is_module: bool) -> FolderRole {
        if self.is_excluded_dir(path) {
            FolderRole::Excluded
        } else if path.join(CARGO_MANIFEST).is_file() {
            FolderRole::Module
        } else if parent_is_module && matches!(name, "src" | "benches" | "examples") {
            FolderRole::Sources
        } else if parent_is_module && name == "tests" {
            FolderRole::Tests
        } else {
            FolderRole::Plain
        }
    }
}

/// Folders first, then [`natural_cmp`] by name.
pub fn compare_entries(a: &DirEntry, b: &DirEntry) -> Ordering {
    b.is_dir()
        .cmp(&a.is_dir())
        .then_with(|| natural_cmp(&a.name, &b.name))
}
