//! Scratch directories a scene makes for one run only. A scene whose
//! fixture is the same every time writes it to a fixed path under the
//! temporary directory and overwrites it; one that needs a directory of its
//! own per process (the plugin scenes: the plugin manager writes its state
//! there) registers it here, and it is removed when the process ends.

use std::path::PathBuf;
use std::sync::Mutex;

static SCRATCH: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Removes `path` and what is in it when the [`Cleanup`] guard drops.
pub fn remove_at_exit(path: PathBuf) {
    if let Ok(mut paths) = SCRATCH.lock() {
        paths.push(path);
    }
}

/// Removes the registered directories when dropped: hold it for the whole
/// of `main`, declared first so that it drops last.
pub struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let paths = SCRATCH
            .lock()
            .map(|mut paths| std::mem::take(&mut *paths))
            .unwrap_or_default();
        for path in paths {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}
