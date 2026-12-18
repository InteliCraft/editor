//! The line breakpoints of a project ([`BreakpointStore`]) and what of them
//! a debug adapter has been told ([`BreakpointSync`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use dap::types::SourceBreakpoint;
use serde::{Deserialize, Serialize};

/// One line breakpoint. Lines are one-based, as the adapters count them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineBreakpoint {
    line: u32,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    log_message: Option<String>,
}

fn enabled_by_default() -> bool {
    true
}

impl LineBreakpoint {
    fn new(line: u32) -> Self {
        Self {
            line,
            enabled: true,
            condition: None,
            log_message: None,
        }
    }

    /// The one-based line.
    pub fn line(&self) -> u32 {
        self.line
    }

    /// Whether the debugger stops (or logs) here.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The expression that must hold for the breakpoint to hit.
    pub fn condition(&self) -> Option<&str> {
        self.condition.as_deref()
    }

    /// The message logged instead of stopping (`{expression}` is
    /// evaluated).
    pub fn log_message(&self) -> Option<&str> {
        self.log_message.as_deref()
    }

    fn to_source(&self) -> SourceBreakpoint {
        SourceBreakpoint {
            line: self.line,
            condition: self.condition.clone(),
            log_message: self.log_message.clone(),
            ..SourceBreakpoint::default()
        }
    }
}

/// The breakpoints by file, and whether they are muted.
///
/// Every change method returns whether anything changed, so the owner
/// notifies only then.
///
/// It is saved per project ([`Self::save`], [`Self::load`]) with paths
/// relative to the project root, as IntelliJ keeps breakpoints in the
/// workspace file with `$PROJECT_DIR$` URLs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointStore {
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    files: BTreeMap<PathBuf, Vec<LineBreakpoint>>,
}

impl BreakpointStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the breakpoints saved in `file`, resolving their paths against
    /// `root`. A missing file has none.
    pub fn load(file: &Path, root: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::new());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", file.display()));
            }
        };
        let stored: Self =
            toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
        Ok(stored.with_paths(|path| root.join(path)))
    }

    /// Writes the breakpoints to `file`, with paths under `root` relative
    /// to it.
    pub fn save(&self, file: &Path, root: &Path) -> Result<()> {
        let stored = self.clone().with_paths(|path| {
            path.strip_prefix(root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| path.to_path_buf())
        });
        let text = toml::to_string(&stored).context("serializing breakpoints")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        std::fs::write(file, text).with_context(|| format!("writing {}", file.display()))
    }

    fn with_paths(mut self, map: impl Fn(&Path) -> PathBuf) -> Self {
        self.files = std::mem::take(&mut self.files)
            .into_iter()
            .map(|(path, breakpoints)| (map(&path), breakpoints))
            .collect();
        self
    }

    /// Replaces the breakpoint lines of `path`, as the editor reports them
    /// after a gutter click or an edit. A breakpoint that stays keeps its
    /// state and condition; when the number of breakpoints is unchanged
    /// they are the same breakpoints moved by an edit, and keep them too.
    pub fn set_lines(&mut self, path: &Path, lines: impl IntoIterator<Item = u32>) -> bool {
        let mut lines: Vec<u32> = lines.into_iter().collect();
        lines.sort_unstable();
        lines.dedup();
        let old = self.files.get(path).cloned().unwrap_or_default();
        if old
            .iter()
            .map(LineBreakpoint::line)
            .eq(lines.iter().copied())
        {
            return false;
        }
        let moved = old.len() == lines.len();
        let new: Vec<LineBreakpoint> = lines
            .iter()
            .enumerate()
            .map(|(ix, &line)| {
                let kept = if moved {
                    old.get(ix)
                } else {
                    old.iter().find(|breakpoint| breakpoint.line == line)
                };
                match kept {
                    Some(kept) => LineBreakpoint {
                        line,
                        ..kept.clone()
                    },
                    None => LineBreakpoint::new(line),
                }
            })
            .collect();
        if new.is_empty() {
            self.files.remove(path);
        } else {
            self.files.insert(path.to_path_buf(), new);
        }
        true
    }

    /// Removes one breakpoint.
    pub fn remove(&mut self, path: &Path, line: u32) -> bool {
        let Some(breakpoints) = self.files.get_mut(path) else {
            return false;
        };
        let before = breakpoints.len();
        breakpoints.retain(|breakpoint| breakpoint.line != line);
        let changed = breakpoints.len() != before;
        if breakpoints.is_empty() {
            self.files.remove(path);
        }
        changed
    }

    fn edit(&mut self, path: &Path, line: u32, edit: impl FnOnce(&mut LineBreakpoint)) -> bool {
        let Some(breakpoint) = self
            .files
            .get_mut(path)
            .and_then(|breakpoints| breakpoints.iter_mut().find(|b| b.line == line))
        else {
            return false;
        };
        let before = breakpoint.clone();
        edit(breakpoint);
        *breakpoint != before
    }

    /// Turns one breakpoint on or off.
    pub fn set_enabled(&mut self, path: &Path, line: u32, enabled: bool) -> bool {
        self.edit(path, line, |breakpoint| breakpoint.enabled = enabled)
    }

    /// Sets or clears (empty text) a breakpoint's condition.
    pub fn set_condition(&mut self, path: &Path, line: u32, condition: &str) -> bool {
        let condition = Some(condition.trim().to_owned()).filter(|text| !text.is_empty());
        self.edit(path, line, |breakpoint| breakpoint.condition = condition)
    }

    /// Sets or clears (empty text) a breakpoint's log message.
    pub fn set_log_message(&mut self, path: &Path, line: u32, message: &str) -> bool {
        let message = Some(message.trim().to_owned()).filter(|text| !text.is_empty());
        self.edit(path, line, |breakpoint| breakpoint.log_message = message)
    }

    /// Mutes or unmutes every breakpoint (Mute Breakpoints).
    pub fn set_muted(&mut self, muted: bool) -> bool {
        let changed = self.muted != muted;
        self.muted = muted;
        changed
    }

    /// Whether breakpoints are muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// The breakpoints of `path`, by line.
    pub fn in_file(&self, path: &Path) -> &[LineBreakpoint] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// One breakpoint.
    pub fn get(&self, path: &Path, line: u32) -> Option<&LineBreakpoint> {
        self.in_file(path).iter().find(|b| b.line == line)
    }

    /// Every breakpoint, by file then line.
    pub fn all(&self) -> impl Iterator<Item = (&Path, &LineBreakpoint)> {
        self.files
            .iter()
            .flat_map(|(path, breakpoints)| breakpoints.iter().map(move |b| (path.as_path(), b)))
    }

    /// How many breakpoints there are.
    pub fn len(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    /// Whether there are no breakpoints.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// What an adapter should have: the enabled breakpoints by file, none
    /// while muted. `extra` adds a temporary breakpoint (Run to Cursor).
    pub fn wanted(&self, extra: Option<(&Path, u32)>) -> BTreeMap<PathBuf, Vec<SourceBreakpoint>> {
        let mut wanted: BTreeMap<PathBuf, Vec<SourceBreakpoint>> = BTreeMap::new();
        if !self.muted {
            for (path, breakpoint) in self.all().filter(|(_, b)| b.enabled) {
                wanted
                    .entry(path.to_path_buf())
                    .or_default()
                    .push(breakpoint.to_source());
            }
        }
        if let Some((path, line)) = extra {
            let breakpoints = wanted.entry(path.to_path_buf()).or_default();
            if !breakpoints.iter().any(|b| b.line == line) {
                breakpoints.push(SourceBreakpoint::line(line));
                breakpoints.sort_by_key(|b| b.line);
            }
        }
        wanted
    }
}

/// What one adapter connection was last sent, per file.
///
/// `setBreakpoints` replaces all breakpoints of one source, so a change is
/// sent as the whole new list of each file that differs, including an
/// empty list for a file that lost its last breakpoint.
#[derive(Clone, Debug, Default)]
pub struct BreakpointSync {
    sent: BTreeMap<PathBuf, Vec<SourceBreakpoint>>,
}

impl BreakpointSync {
    /// Nothing sent yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The files whose breakpoints differ from what was sent, with their
    /// new lists. They are recorded as sent.
    pub fn diff(
        &mut self,
        wanted: &BTreeMap<PathBuf, Vec<SourceBreakpoint>>,
    ) -> Vec<(PathBuf, Vec<SourceBreakpoint>)> {
        let mut changes = Vec::new();
        for (path, breakpoints) in wanted {
            if self.sent.get(path) != Some(breakpoints) {
                changes.push((path.clone(), breakpoints.clone()));
            }
        }
        for path in self.sent.keys() {
            if !wanted.contains_key(path) {
                changes.push((path.clone(), Vec::new()));
            }
        }
        for (path, breakpoints) in &changes {
            if breakpoints.is_empty() {
                self.sent.remove(path);
            } else {
                self.sent.insert(path.clone(), breakpoints.clone());
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(changes: &[(PathBuf, Vec<SourceBreakpoint>)]) -> Vec<(String, Vec<u32>)> {
        changes
            .iter()
            .map(|(path, breakpoints)| {
                (
                    path.to_string_lossy().into_owned(),
                    breakpoints.iter().map(|b| b.line).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn only_changed_files_are_sent() {
        let (a, b) = (Path::new("/p/a.rs"), Path::new("/p/b.rs"));
        let mut store = BreakpointStore::new();
        let mut sync = BreakpointSync::new();
        assert!(sync.diff(&store.wanted(None)).is_empty());

        assert!(store.set_lines(a, [4, 9]));
        assert!(store.set_lines(b, [2]));
        assert!(!store.set_lines(b, [2]));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![4, 9]), ("/p/b.rs".into(), vec![2])]
        );
        // Nothing changed: nothing is sent.
        assert!(sync.diff(&store.wanted(None)).is_empty());

        // One file changes; the other is left alone.
        assert!(store.set_lines(a, [4]));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![4])]
        );

        // A file that lost its last breakpoint is sent an empty list, once.
        assert!(store.remove(b, 2));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/b.rs".into(), vec![])]
        );
        assert!(sync.diff(&store.wanted(None)).is_empty());
    }

    #[test]
    fn disabled_and_muted_breakpoints_are_not_sent_and_conditions_are() {
        let a = Path::new("/p/a.rs");
        let mut store = BreakpointStore::new();
        let mut sync = BreakpointSync::new();
        store.set_lines(a, [4, 9]);
        sync.diff(&store.wanted(None));

        assert!(store.set_enabled(a, 9, false));
        assert!(!store.set_enabled(a, 9, false));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![4])]
        );

        assert!(store.set_condition(a, 4, " count > 2 "));
        assert!(store.set_log_message(a, 4, "count is {count}"));
        let changes = sync.diff(&store.wanted(None));
        assert_eq!(changes[0].1[0].condition.as_deref(), Some("count > 2"));
        assert_eq!(
            changes[0].1[0].log_message.as_deref(),
            Some("count is {count}")
        );
        assert!(store.set_condition(a, 4, ""));
        assert_eq!(store.get(a, 4).unwrap().condition(), None);

        assert!(store.set_muted(true));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![])]
        );
        assert!(store.set_muted(false));
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![4])]
        );
    }

    #[test]
    fn run_to_cursor_adds_a_temporary_breakpoint() {
        let a = Path::new("/p/a.rs");
        let mut store = BreakpointStore::new();
        let mut sync = BreakpointSync::new();
        store.set_lines(a, [4]);
        sync.diff(&store.wanted(None));
        assert_eq!(
            lines(&sync.diff(&store.wanted(Some((a, 2))))),
            [("/p/a.rs".into(), vec![2, 4])]
        );
        // On the next stop it is removed again.
        assert_eq!(
            lines(&sync.diff(&store.wanted(None))),
            [("/p/a.rs".into(), vec![4])]
        );
        // Muted breakpoints do not stop Run to Cursor.
        store.set_muted(true);
        assert_eq!(
            lines(&sync.diff(&store.wanted(Some((a, 2))))),
            [("/p/a.rs".into(), vec![2])]
        );
    }

    #[test]
    fn breakpoints_round_trip_through_a_file_relative_to_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let file = dir.path().join("state").join("abc.breakpoints.toml");
        let main = root.join("src/main.rs");
        let outside = Path::new("/elsewhere/lib.rs");
        let mut store = BreakpointStore::new();
        store.set_lines(&main, [3, 8]);
        store.set_condition(&main, 8, "n > 1");
        store.set_log_message(&main, 3, "at {n}");
        store.set_enabled(&main, 3, false);
        store.set_lines(outside, [1]);
        store.set_muted(true);
        store.save(&file, &root).unwrap();

        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"src/main.rs\""), "{text}");
        assert!(!text.contains(root.to_str().unwrap()), "{text}");

        let loaded = BreakpointStore::load(&file, &root).unwrap();
        assert_eq!(loaded, store);
        assert_eq!(
            BreakpointStore::load(&dir.path().join("none.toml"), &root).unwrap(),
            BreakpointStore::new()
        );
    }

    #[test]
    fn breakpoints_keep_their_settings_when_lines_move() {
        let a = Path::new("/p/a.rs");
        let mut store = BreakpointStore::new();
        store.set_lines(a, [4, 9]);
        store.set_condition(a, 9, "x");
        store.set_enabled(a, 4, false);
        // An edit above moved both down a line.
        assert!(store.set_lines(a, [5, 10]));
        assert_eq!(store.get(a, 10).unwrap().condition(), Some("x"));
        assert!(!store.get(a, 5).unwrap().is_enabled());
        // A new breakpoint between them leaves the others as they are.
        assert!(store.set_lines(a, [5, 7, 10]));
        assert_eq!(store.get(a, 10).unwrap().condition(), Some("x"));
        assert!(store.get(a, 7).unwrap().is_enabled());
        assert_eq!(store.len(), 3);
        assert_eq!(store.all().count(), 3);
    }
}
