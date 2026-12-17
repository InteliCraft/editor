//! [`Vfs`]: the project's view of the file system.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{AppContext as _, Context, EventEmitter, SharedString, Task};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::rules::{DirEntry, ExcludeRules};
use crate::watch::{RawChange, VfsEvent, WATCH_DEBOUNCE, coalesce, raw_changes};

/// The state of one directory's listing.
#[derive(Debug, Default)]
struct DirState {
    entries: Option<Arc<[DirEntry]>>,
    /// The revision of the listing in flight, if any. A result whose
    /// revision is no longer current is stale and dropped.
    loading: Option<u64>,
    error: Option<SharedString>,
}

/// The project's virtual file system: lazily loaded directory listings,
/// file watching, and file I/O, all off the main thread.
///
/// Like IntelliJ's VFS, only directories somebody listed are kept and
/// watched: [`Self::load`] lists a directory on the background executor,
/// stores its classified, sorted [`DirEntry`]s, starts watching it, and
/// emits [`VfsEvent::Listed`]. Watcher events are debounced by
/// [`WATCH_DEBOUNCE`], coalesced, applied to the affected listings, and
/// then emitted as [`VfsEvent`]s. Operations started here (create, rename,
/// delete) update the listings without waiting for the watcher, so an
/// event may arrive twice; subscribers treat events as idempotent.
pub struct Vfs {
    rules: Arc<ExcludeRules>,
    dirs: HashMap<PathBuf, DirState>,
    next_revision: u64,
    watcher: Option<RecommendedWatcher>,
    _watch_task: Option<Task<()>>,
}

impl EventEmitter<VfsEvent> for Vfs {}

impl Vfs {
    /// A file system over `roots`, excluding `excluded` on top of the
    /// default excluded folders. Nothing is listed until [`Self::load`].
    pub fn new(roots: Vec<PathBuf>, excluded: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let (sender, mut receiver) = mpsc::unbounded::<notify::Event>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                sender.unbounded_send(event).ok();
            }
        })
        .ok();
        let watch_task = watcher.is_some().then(|| {
            cx.spawn(async move |this, cx| {
                while let Some(first) = receiver.next().await {
                    let mut changes: Vec<RawChange> = raw_changes(first);
                    cx.background_executor().timer(WATCH_DEBOUNCE).await;
                    while let Ok(event) = receiver.try_recv() {
                        changes.extend(raw_changes(event));
                    }
                    let events = coalesce(changes);
                    if events.is_empty() {
                        continue;
                    }
                    if this
                        .update(cx, |vfs, cx| vfs.apply_changes(events, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        Self {
            rules: Arc::new(ExcludeRules::new(roots, excluded)),
            dirs: HashMap::new(),
            next_revision: 0,
            watcher,
            _watch_task: watch_task,
        }
    }

    /// The project roots.
    pub fn roots(&self) -> &[PathBuf] {
        self.rules.roots()
    }

    /// The exclusion and ignore rules.
    pub fn rules(&self) -> &Arc<ExcludeRules> {
        &self.rules
    }

    /// Replaces the explicitly excluded folders and lists every loaded
    /// directory again.
    pub fn set_excluded(&mut self, excluded: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.rules = Arc::new(ExcludeRules::new(self.rules.roots().to_vec(), excluded));
        let dirs: Vec<PathBuf> = self.dirs.keys().cloned().collect();
        if !dirs.is_empty() {
            self.reload(dirs, Vec::new(), cx);
        }
    }

    /// The children of `dir`, once listed.
    pub fn entries(&self, dir: &Path) -> Option<&Arc<[DirEntry]>> {
        self.dirs.get(dir).and_then(|state| state.entries.as_ref())
    }

    /// The listed entry for `path`, found in its parent's listing.
    pub fn entry(&self, path: &Path) -> Option<&DirEntry> {
        self.entries(path.parent()?)?
            .iter()
            .find(|entry| entry.path().as_ref() == path)
    }

    /// Whether a listing of `dir` is in flight.
    pub fn is_loading(&self, dir: &Path) -> bool {
        self.dirs
            .get(dir)
            .is_some_and(|state| state.loading.is_some())
    }

    /// Why the last listing of `dir` failed.
    pub fn error(&self, dir: &Path) -> Option<&SharedString> {
        self.dirs.get(dir).and_then(|state| state.error.as_ref())
    }

    /// Lists `dir` unless it is listed or being listed.
    pub fn load(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let listed = self
            .dirs
            .get(dir)
            .is_some_and(|state| state.entries.is_some() || state.loading.is_some());
        if !listed {
            self.reload(vec![dir.to_path_buf()], Vec::new(), cx);
        }
    }

    /// Lists `dirs` again, then emits [`VfsEvent::Listed`] for each and
    /// `then` after them.
    fn reload(&mut self, dirs: Vec<PathBuf>, then: Vec<VfsEvent>, cx: &mut Context<Self>) {
        let mut jobs = Vec::with_capacity(dirs.len());
        for dir in dirs {
            self.next_revision += 1;
            let revision = self.next_revision;
            self.dirs.entry(dir.clone()).or_default().loading = Some(revision);
            jobs.push((dir, revision));
        }
        let rules = self.rules.clone();
        cx.spawn(async move |this, cx| {
            let listings = cx
                .background_spawn(async move {
                    jobs.into_iter()
                        .map(|(dir, revision)| {
                            let listing = rules.list(&dir);
                            (dir, revision, listing)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |vfs, cx| vfs.apply_listings(listings, then, cx))
                .ok();
        })
        .detach();
    }

    fn apply_listings(
        &mut self,
        listings: Vec<(PathBuf, u64, std::io::Result<Vec<DirEntry>>)>,
        then: Vec<VfsEvent>,
        cx: &mut Context<Self>,
    ) {
        let mut listed = Vec::new();
        for (dir, revision, listing) in listings {
            let Some(state) = self.dirs.get_mut(&dir) else {
                continue;
            };
            if state.loading != Some(revision) {
                continue;
            }
            state.loading = None;
            match listing {
                Ok(entries) => {
                    state.entries = Some(entries.into());
                    state.error = None;
                    if let Some(watcher) = self.watcher.as_mut() {
                        watcher.watch(&dir, RecursiveMode::NonRecursive).ok();
                    }
                }
                Err(error) => {
                    state.entries = None;
                    state.error = Some(error.to_string().into());
                }
            }
            listed.push(dir);
        }
        for dir in listed {
            cx.emit(VfsEvent::Listed(dir));
        }
        for event in then {
            cx.emit(event);
        }
        cx.notify();
    }

    /// Applies coalesced changes: forgets removed subtrees, lists the
    /// affected directories again, then emits `events`.
    ///
    /// The watcher calls this; tests and callers that change files behind
    /// the watcher's back may call it too.
    pub fn apply_changes(&mut self, events: Vec<VfsEvent>, cx: &mut Context<Self>) {
        let mut dirs = BTreeSet::new();
        for event in &events {
            let (gone, touched): (Vec<&PathBuf>, Vec<&PathBuf>) = match event {
                VfsEvent::Removed(path) => (vec![path], vec![path]),
                VfsEvent::Renamed { from, to } => (vec![from], vec![from, to]),
                VfsEvent::Created(path) => (Vec::new(), vec![path]),
                VfsEvent::Changed(path) => {
                    let gitignore = path.file_name().is_some_and(|name| name == ".gitignore");
                    (Vec::new(), if gitignore { vec![path] } else { Vec::new() })
                }
                VfsEvent::Listed(_) => (Vec::new(), Vec::new()),
            };
            for path in gone {
                self.forget(path);
            }
            for path in touched {
                let Some(parent) = path.parent() else {
                    continue;
                };
                if path.file_name().is_some_and(|name| name == ".gitignore") {
                    // Ignore rules below `parent` changed: re-list them all.
                    self.rules.invalidate(parent);
                    dirs.extend(
                        self.dirs
                            .keys()
                            .filter(|dir| dir.starts_with(parent))
                            .cloned(),
                    );
                }
                if self.dirs.contains_key(parent) {
                    dirs.insert(parent.to_path_buf());
                }
            }
        }
        if dirs.is_empty() {
            for event in events {
                cx.emit(event);
            }
        } else {
            self.reload(dirs.into_iter().collect(), events, cx);
        }
    }

    /// Drops the listings of `path` and everything below it.
    fn forget(&mut self, path: &Path) {
        let gone: Vec<PathBuf> = self
            .dirs
            .keys()
            .filter(|dir| dir.starts_with(path))
            .cloned()
            .collect();
        for dir in gone {
            self.dirs.remove(&dir);
            if let Some(watcher) = self.watcher.as_mut() {
                watcher.unwatch(&dir).ok();
            }
        }
    }

    /// Reads a text file on the background executor.
    pub fn read_text(&self, path: &Path, cx: &mut Context<Self>) -> Task<Result<String>> {
        let path = path.to_path_buf();
        cx.background_spawn(async move {
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
        })
    }

    /// Writes a text file on the background executor.
    pub fn write_text(
        &self,
        path: &Path,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let path = path.to_path_buf();
        let text = text.into();
        cx.background_spawn(async move {
            fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
        })
    }

    /// Creates an empty file, failing if it exists.
    pub fn create_file(&mut self, path: &Path, cx: &mut Context<Self>) -> Task<Result<()>> {
        let target = path.to_path_buf();
        self.run(
            move || {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .with_context(|| format!("creating {}", target.display()))?;
                Ok(vec![VfsEvent::Created(target)])
            },
            cx,
        )
    }

    /// Creates a directory and any missing parents.
    pub fn create_dir(&mut self, path: &Path, cx: &mut Context<Self>) -> Task<Result<()>> {
        let target = path.to_path_buf();
        self.run(
            move || {
                if target.exists() {
                    anyhow::bail!("{} already exists", target.display());
                }
                fs::create_dir_all(&target)
                    .with_context(|| format!("creating {}", target.display()))?;
                Ok(vec![VfsEvent::Created(target)])
            },
            cx,
        )
    }

    /// Renames or moves `from` to `to`, failing if `to` exists.
    pub fn rename(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) -> Task<Result<()>> {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        self.run(
            move || {
                if to.exists() {
                    anyhow::bail!("{} already exists", to.display());
                }
                fs::rename(&from, &to).with_context(|| format!("renaming {}", from.display()))?;
                Ok(vec![VfsEvent::Renamed { from, to }])
            },
            cx,
        )
    }

    /// Deletes files and directories, directories recursively.
    pub fn remove(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Task<Result<()>> {
        self.run(
            move || {
                let mut events = Vec::new();
                for path in paths {
                    let meta = fs::symlink_metadata(&path)
                        .with_context(|| format!("deleting {}", path.display()))?;
                    if meta.is_dir() {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    }
                    .with_context(|| format!("deleting {}", path.display()))?;
                    events.push(VfsEvent::Removed(path));
                }
                Ok(events)
            },
            cx,
        )
    }

    /// Runs a file operation on the background executor, then applies the
    /// changes it reports without waiting for the watcher.
    fn run(
        &mut self,
        operation: impl FnOnce() -> Result<Vec<VfsEvent>> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        cx.spawn(async move |this, cx| {
            let events = cx.background_spawn(async move { operation() }).await?;
            this.update(cx, |vfs, cx| vfs.apply_changes(events, cx))?;
            Ok(())
        })
    }
}
