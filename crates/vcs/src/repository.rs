//! [`Repository`]: the live state of one Git working tree, refreshed when
//! `.git` or the working tree changes on disk.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{App, AppContext as _, Context, EventEmitter, SharedString, Subscription, Task};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use project::{ExcludeRules, FileStatus, FileStatuses};

use crate::git::cli::{Git, GitOutput};
use crate::git::model::{Branch, ChangeKind, FileChange, HeadState};
use crate::git::read;

/// How long a burst of file events settles before the status is read
/// again.
pub const REFRESH_DEBOUNCE: Duration = Duration::from_millis(300);

/// What a [`Repository`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RepositoryEvent {
    /// `HEAD` moved to another branch or commit.
    HeadChanged,
    /// Branches were created, removed or moved.
    BranchesChanged,
    /// The changed files differ from the last read.
    StatusChanged,
    /// A git command started by [`Repository::run`] finished: its title and
    /// either git's output or the error.
    OperationFinished {
        title: SharedString,
        result: std::result::Result<String, String>,
    },
}

/// Everything one refresh reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Snapshot {
    head: Option<HeadState>,
    branches: Vec<Branch>,
    changes: Vec<FileChange>,
    recent: Vec<String>,
    merging: bool,
}

/// One Git working tree: `HEAD`, the branches and the changed files, read
/// with gix off the UI thread whenever the repository changes on disk, and
/// the git commands that change it.
///
/// The state is owned here; views read it and subscribe to
/// [`RepositoryEvent`]s. The repository also keeps
/// [`project::FileStatuses`] up to date for its root.
pub struct Repository {
    root: PathBuf,
    git: Git,
    snapshot: Snapshot,
    loaded: bool,
    refresh: Option<Task<()>>,
    refresh_again: bool,
    running: Option<SharedString>,
    operation: Option<Task<()>>,
    _watcher: Option<RecommendedWatcher>,
    _watch_task: Option<Task<()>>,
    _release: Subscription,
}

impl EventEmitter<RepositoryEvent> for Repository {}

impl Repository {
    /// The repository whose working tree is `root`, read at once and
    /// watched from then on.
    pub fn new(root: impl Into<PathBuf>, cx: &mut Context<Self>) -> Self {
        Self::with_git(Git::new(root.into()), cx)
    }

    /// [`Self::new`] running git as `git` is set up (tests pass a clean
    /// environment).
    pub fn with_git(git: Git, cx: &mut Context<Self>) -> Self {
        let root = git.root().to_path_buf();
        let (watcher, watch_task) = match watch(&root, cx) {
            Some((watcher, task)) => (Some(watcher), Some(task)),
            None => (None, None),
        };
        // The statuses are a global: they must not outlive the repository.
        let release = cx.on_release(|this: &mut Self, cx| FileStatuses::clear_root(&this.root, cx));
        let mut this = Self {
            root,
            git,
            snapshot: Snapshot::default(),
            loaded: false,
            refresh: None,
            refresh_again: false,
            running: None,
            operation: None,
            _watcher: watcher,
            _watch_task: watch_task,
            _release: release,
        };
        this.refresh(cx);
        this
    }

    /// The working tree root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The git CLI for this working tree.
    pub fn git(&self) -> &Git {
        &self.git
    }

    /// Whether the first read finished.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// What `HEAD` points at, once read.
    pub fn head(&self) -> Option<&HeadState> {
        self.snapshot.head.as_ref()
    }

    /// The local, then remote branches.
    pub fn branches(&self) -> &[Branch] {
        &self.snapshot.branches
    }

    /// Branches checked out recently, newest first, without the current
    /// one (from `HEAD`'s reflog).
    pub fn recent_branches(&self) -> &[String] {
        &self.snapshot.recent
    }

    /// The changed files, sorted by path.
    pub fn changes(&self) -> &[FileChange] {
        &self.snapshot.changes
    }

    /// True until the merge is committed or aborted, even after staging
    /// the last resolution leaves no unmerged index entries.
    pub(crate) fn is_merging(&self) -> bool {
        self.snapshot.merging
    }

    /// The change of the file at `path` (absolute), if it has one.
    pub fn change_of(&self, path: &Path) -> Option<&FileChange> {
        let relative = self.relative(path)?;
        self.snapshot
            .changes
            .iter()
            .find(|change| change.path() == relative)
    }

    /// `path` relative to the root, `/`-separated.
    pub fn relative(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(&self.root).ok()?;
        Some(
            relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// The absolute path of `relative`.
    pub fn absolute(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// The title of the git command running now.
    pub fn running_operation(&self) -> Option<&SharedString> {
        self.running.as_ref()
    }

    /// Reads the repository again now. A read already running is followed
    /// by one more.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refresh.is_some() {
            self.refresh_again = true;
            return;
        }
        let root = self.root.clone();
        self.refresh = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_spawn(async move { read_snapshot(&root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh = None;
                match snapshot {
                    Ok(snapshot) => this.apply(snapshot, cx),
                    Err(error) => log::warn!("cannot read the repository: {error:#}"),
                }
                if std::mem::take(&mut this.refresh_again) {
                    this.refresh(cx);
                }
            });
        }));
    }

    fn apply(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let first = !self.loaded;
        self.loaded = true;
        let old = std::mem::replace(&mut self.snapshot, snapshot);
        if first || old.changes != self.snapshot.changes {
            self.publish_file_statuses(cx);
        }
        if first || old.head != self.snapshot.head {
            cx.emit(RepositoryEvent::HeadChanged);
        }
        if first || old.branches != self.snapshot.branches || old.recent != self.snapshot.recent {
            cx.emit(RepositoryEvent::BranchesChanged);
        }
        if first || old.changes != self.snapshot.changes || old.merging != self.snapshot.merging {
            cx.emit(RepositoryEvent::StatusChanged);
        }
        cx.notify();
    }

    fn publish_file_statuses(&self, cx: &mut App) {
        let statuses = self.snapshot.changes.iter().map(|change| {
            let status = match change.kind() {
                ChangeKind::Added => FileStatus::Added,
                ChangeKind::Conflict | ChangeKind::Modified | ChangeKind::Renamed => {
                    FileStatus::Modified
                }
                ChangeKind::Deleted => FileStatus::Deleted,
                ChangeKind::Unversioned => FileStatus::Unversioned,
            };
            (self.absolute(change.path()), status)
        });
        FileStatuses::set_root(self.root.clone(), statuses, cx);
    }

    /// Runs a git command `title`d for the user, then reads the repository
    /// again and reports [`RepositoryEvent::OperationFinished`]. One command
    /// runs at a time; another request while one runs is refused.
    pub fn run<F, Fut>(
        &mut self,
        title: impl Into<SharedString>,
        command: F,
        cx: &mut Context<Self>,
    ) -> bool
    where
        F: FnOnce(Git) -> Fut + 'static,
        Fut: std::future::Future<Output = Result<GitOutput>> + Send + 'static,
    {
        if self.running.is_some() {
            return false;
        }
        let title = title.into();
        self.running = Some(title.clone());
        let future = command(self.git.clone());
        self.operation = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(future).await;
            let _ = this.update(cx, |this, cx| {
                this.running = None;
                this.refresh(cx);
                let result = result
                    .map(|output| output.stdout().trim().to_owned())
                    .map_err(|error| format!("{error:#}"));
                cx.emit(RepositoryEvent::OperationFinished { title, result });
                cx.notify();
            });
        }));
        cx.notify();
        true
    }
}

fn read_snapshot(root: &Path) -> Result<Snapshot> {
    let head = read::head(root).ok();
    let branches = read::branches(root)?;
    let changes = read::status(root)?;
    let current = head.as_ref().and_then(HeadState::branch).map(str::to_owned);
    let recent = recent_branches(root, current.as_deref(), &branches);
    let merging = read::git_dir(root)?.join("MERGE_HEAD").is_file();
    Ok(Snapshot {
        merging,
        head,
        branches,
        changes,
        recent,
    })
}

/// The branches `HEAD`'s reflog shows were checked out, newest first, that
/// still exist locally, without `current`; at most five
/// (`GitRecentCheckoutBranches`).
fn recent_branches(root: &Path, current: Option<&str>, branches: &[Branch]) -> Vec<String> {
    let Ok(git_dir) = read::git_dir(root) else {
        return Vec::new();
    };
    let Ok(log) = std::fs::read_to_string(git_dir.join("logs").join("HEAD")) else {
        return Vec::new();
    };
    let local: HashSet<&str> = branches
        .iter()
        .filter(|branch| branch.kind() == crate::git::model::BranchKind::Local)
        .map(Branch::name)
        .collect();
    let mut out: Vec<String> = Vec::new();
    for line in log.lines().rev() {
        let Some((_, message)) = line.split_once('\t') else {
            continue;
        };
        let Some(moves) = message.strip_prefix("checkout: moving from ") else {
            continue;
        };
        for name in moves.split(" to ") {
            let name = name.trim();
            if Some(name) != current && local.contains(name) && !out.iter().any(|n| n == name) {
                out.push(name.to_owned());
            }
        }
        if out.len() >= 5 {
            break;
        }
    }
    out.truncate(5);
    out
}

/// Whether an event at `path` can change what a refresh reads.
fn is_relevant(path: &Path, root: &Path, git_dir: &Path, rules: &ExcludeRules) -> bool {
    if let Ok(inside) = path.strip_prefix(git_dir) {
        let first = inside.components().next();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        return !name.ends_with(".lock")
            && !matches!(
                first.and_then(|part| part.as_os_str().to_str()),
                Some("objects" | "lost-found" | "hooks" | "info")
            );
    }
    path.starts_with(root)
        && !rules.is_inside_excluded(path)
        && !rules.is_ignored(path, path.is_dir())
}

fn watch(root: &Path, cx: &mut Context<Repository>) -> Option<(RecommendedWatcher, Task<()>)> {
    let git_dir = read::git_dir(root).ok()?;
    let (sender, mut receiver) = mpsc::unbounded::<PathBuf>();
    let filter_root = root.to_path_buf();
    let filter_git_dir = git_dir.clone();
    let rules = ExcludeRules::new(vec![root.to_path_buf()], Vec::new());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if matches!(event.kind, notify::EventKind::Access(_)) {
            return;
        }
        for path in event.paths {
            if is_relevant(&path, &filter_root, &filter_git_dir, &rules) {
                sender.unbounded_send(path).ok();
            }
        }
    })
    .ok()?;
    watcher.watch(root, RecursiveMode::Recursive).ok()?;
    if !git_dir.starts_with(root) {
        // A linked worktree keeps its `.git` elsewhere.
        watcher.watch(&git_dir, RecursiveMode::Recursive).ok()?;
    }
    let task = cx.spawn(async move |this, cx| {
        while receiver.next().await.is_some() {
            cx.background_executor().timer(REFRESH_DEBOUNCE).await;
            while receiver.try_recv().is_ok() {}
            if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                break;
            }
        }
    });
    Some((watcher, task))
}
