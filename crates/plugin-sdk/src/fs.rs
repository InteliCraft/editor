//! Reads files inside the granted roots. Paths are absolute host paths; see
//! `PluginContext::capabilities.fs_roots` for the roots.
//!
//! `std::fs` also works: each root is mounted at its `guest_path`.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::fs as host;
pub use crate::bindings::intelicraft::plugin::types::{DirEntry, FileKind};

/// Reads a file's bytes.
pub fn read(path: &str) -> HostResult<Vec<u8>> {
    host::read(path)
}

/// Reads a UTF-8 file.
pub fn read_text(path: &str) -> HostResult<String> {
    host::read_text(path)
}

/// Lists a directory, sorted by name.
pub fn list(path: &str) -> HostResult<Vec<DirEntry>> {
    host::list(path)
}
