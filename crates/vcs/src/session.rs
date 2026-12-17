//! [`VcsSession`]: Git in one project window. It owns the repository
//! model, keeps the header's branch widget and the active editor's change
//! markers live, provides the Commit and Git tool windows, and runs the VCS
//! actions of that window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use editor::FileEditor;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, Global, SharedString,
    Subscription, WeakEntity, Window,
};
use ij_assets::icons;
use workspace::{EditorItem, ToolWindowAnchor, ToolWindowDescriptor, Workspace};

use crate::branch_popup;
use crate::change_popup::ChangePopup;
use crate::commit_view::CommitView;
use crate::diff_view::{DiffRequest, DiffView};
use crate::git::model::{ChangeKind, CommitId, FileChange};
use crate::git::read;
use crate::line_status::{LineStatusEvent, LineStatusTracker};
use crate::log_view::LogView;
use crate::{Repository, RepositoryEvent, YOUR_VERSION};

/// The id of the Commit tool window (`ToolWindowId.COMMIT`).
pub const COMMIT_TOOL_WINDOW: &str = "Commit";
/// The id of the Git tool window (`ToolWindowId.VCS`), titled "Git".
pub const VCS_TOOL_WINDOW: &str = "Version Control";

/// The actions this crate registers, with IntelliJ's ids, texts and icons.
const ACTIONS: &[(&str, &str, &str)] = &[
    ("Vcs.Branches", "Branches…", ""),
    ("CheckinProject", "Commit…", "vcs/commit"),
    ("Vcs.Push", "Push…", "vcs/push"),
    ("Vcs.UpdateProject", "Update Project…", "vcs/update"),
    ("Git.Fetch", "Fetch", "vcs/fetch"),
    ("Git.Branch", "New Branch…", "general/add"),
    ("Git.CreateNewBranch", "New Branch…", "general/add"),
    ("Git.CheckoutRevision", "Checkout Tag or Revision…", ""),
    ("Diff.ShowDiff", "Show Diff", "vcs/diff"),
    (
        "Compare.SameVersion",
        "Compare with the Same Repository Version",
        "vcs/diff",
    ),
    ("ChangesView.Refresh", "Refresh", "general/refresh"),
    ("ChangesView.Revert", "Rollback…", "vcs/revert"),
];

#[derive(Default)]
struct Sessions(HashMap<AnyWindowHandle, WeakEntity<VcsSession>>);

impl Global for Sessions {}

/// Registers the VCS action specs and handlers. Call once after
/// `workspace::init`.
pub fn init(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    for (id, text, icon) in ACTIONS {
        let mut spec = ActionSpec::new(*id, *text);
        if !icon.is_empty() {
            spec = spec.with_icon(*icon);
        }
        registry.register(spec);
    }
    let on = |registry: &mut ActionRegistry,
              id: &'static str,
              run: fn(&mut VcsSession, &mut Window, &mut Context<VcsSession>)| {
        registry.on_run(id, move |window, cx| {
            if let Some(session) = VcsSession::for_window(window, cx) {
                session.update(cx, |session, cx| run(session, window, cx));
            }
        });
    };
    on(registry, "Vcs.Branches", |this, window, cx| {
        this.open_branches(window, cx);
    });
    on(registry, "CheckinProject", |this, window, cx| {
        this.activate_commit(window, cx)
    });
    on(registry, "Vcs.Push", |this, _, cx| this.push(cx));
    on(registry, "Vcs.UpdateProject", |this, _, cx| {
        this.update_project(cx)
    });
    on(registry, "Git.Fetch", |this, _, cx| this.fetch(cx));
    for id in ["Git.Branch", "Git.CreateNewBranch"] {
        on(registry, id, |this, window, cx| {
            this.new_branch(None, window, cx)
        });
    }
    on(registry, "Git.CheckoutRevision", |this, window, cx| {
        this.checkout_revision(window, cx)
    });
    for id in ["Diff.ShowDiff", "Compare.SameVersion"] {
        on(registry, id, |this, window, cx| {
            this.show_diff_here(window, cx)
        });
    }
}

/// Git in one project window.
pub struct VcsSession {
    workspace: WeakEntity<Workspace>,
    repository: Entity<Repository>,
    tracker: Entity<LineStatusTracker>,
    commit: Entity<CommitView>,
    log: Entity<LogView>,
    change_popup: Option<WeakEntity<ChangePopup>>,
    _subscriptions: Vec<Subscription>,
}

impl VcsSession {
    /// Git for the project at `root` in `workspace`'s window, when `root`
    /// is inside a Git working tree.
    pub fn open(
        workspace: &Entity<Workspace>,
        root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let repo_root = read::discover_root(root)?;
        let repository = cx.new(|cx| Repository::new(repo_root, cx));
        Some(Self::with_repository(workspace, repository, window, cx))
    }

    /// Git for `repository` in `workspace`'s window.
    pub fn with_repository(
        workspace: &Entity<Workspace>,
        repository: Entity<Repository>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let session = cx.new(|cx| {
            let tracker = cx.new(|cx| LineStatusTracker::new(repository.clone(), cx));
            let commit = cx.new(|cx| CommitView::new(repository.clone(), window, cx));
            let log = cx.new(|cx| LogView::new(repository.clone(), window, cx));
            let subscriptions = vec![
                cx.subscribe_in(&repository, window, Self::on_repository_event),
                cx.subscribe_in(&tracker, window, Self::on_line_status_event),
                cx.subscribe_in(&commit, window, Self::on_commit_event),
                cx.subscribe_in(&log, window, Self::on_log_event),
            ];
            Self {
                workspace: workspace.downgrade(),
                repository,
                tracker,
                commit,
                log,
                change_popup: None,
                _subscriptions: subscriptions,
            }
        });
        cx.default_global::<Sessions>()
            .0
            .insert(window.window_handle(), session.downgrade());
        session
    }

    /// The session of `window`.
    pub fn for_window(window: &Window, cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Sessions>()?
            .0
            .get(&window.window_handle())?
            .upgrade()
    }

    pub fn repository(&self) -> &Entity<Repository> {
        &self.repository
    }

    pub fn tracker(&self) -> &Entity<LineStatusTracker> {
        &self.tracker
    }

    pub fn commit_view(&self) -> &Entity<CommitView> {
        &self.commit
    }

    pub fn log_view(&self) -> &Entity<LogView> {
        &self.log
    }

    /// The Commit (left) and Git (bottom) tool windows.
    pub fn tool_windows(&self, cx: &App) -> Vec<ToolWindowDescriptor> {
        let commit = self.commit.clone();
        let log = self.log.clone();
        let commit_focus = commit.read(cx).focus_handle(cx);
        let log_focus = log.read(cx).focus_handle(cx);
        vec![
            ToolWindowDescriptor::new(
                COMMIT_TOOL_WINDOW,
                "Commit",
                icons::toolwindows::COMMIT,
                ToolWindowAnchor::Left,
                move |_, _| commit.clone().into(),
            )
            .own_header(true)
            .focus_target(commit_focus),
            ToolWindowDescriptor::new(
                VCS_TOOL_WINDOW,
                "Git",
                icons::toolwindows::VCS,
                ToolWindowAnchor::Bottom,
                move |_, _| log.clone().into(),
            )
            .own_header(true)
            .focus_target(log_focus),
        ]
    }

    /// Follows the active editor: its change markers come from here.
    pub fn set_active_editor(
        &mut self,
        editor: Option<Entity<FileEditor>>,
        cx: &mut Context<Self>,
    ) {
        self.tracker
            .update(cx, |tracker, cx| tracker.set_editor(editor, cx));
    }

    fn on_repository_event(
        &mut self,
        _: &Entity<Repository>,
        event: &RepositoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RepositoryEvent::HeadChanged => self.sync_branch(cx),
            RepositoryEvent::OperationFinished { title, result } => {
                let (text, error) = match result {
                    Ok(output) => (output.clone(), false),
                    Err(error) => (error.clone(), true),
                };
                let title: SharedString = if error {
                    format!("{title} failed").into()
                } else {
                    title.clone()
                };
                let key = SharedString::from(format!("vcs-{title}"));
                let message = (!text.is_empty()).then(|| SharedString::from(last_lines(&text)));
                let balloon = crate::widgets::balloon(key, title, message, error, cx);
                window.push_notification(balloon, cx);
            }
            _ => {}
        }
    }

    fn sync_branch(&mut self, cx: &mut Context<Self>) {
        let text = self
            .repository
            .read(cx)
            .head()
            .map(|head| SharedString::from(head.display_text()));
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| workspace.set_branch(text, cx));
        }
    }

    fn on_commit_event(
        &mut self,
        _: &Entity<CommitView>,
        event: &crate::commit_view::CommitViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            crate::commit_view::CommitViewEvent::ShowDiff(change) => {
                self.show_change_diff(change, window, cx)
            }
            crate::commit_view::CommitViewEvent::LocateActiveFile => {
                let root = self.repository.read(cx).root().to_path_buf();
                let path = self.active_file(cx).and_then(|file| {
                    file.strip_prefix(&root)
                        .ok()
                        .map(|path| path.to_string_lossy().replace('\\', "/"))
                });
                if let Some(path) = path {
                    self.commit
                        .update(cx, |commit, cx| commit.select_path(&path, cx));
                }
            }
        }
    }

    fn on_line_status_event(
        &mut self,
        _: &Entity<LineStatusTracker>,
        event: &LineStatusEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let LineStatusEvent::MarkerClicked { range_ix, position } = event;
        self.open_change_popup(*range_ix, *position, window, cx);
    }

    /// Opens the change popup of range `range_ix` of the active editor at
    /// `position` (`LineStatusMarkerPopupPanel`), and returns its content.
    pub fn open_change_popup(
        &mut self,
        range_ix: usize,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChangePopup> {
        let session = cx.entity().downgrade();
        let tracker = self.tracker.clone();
        let popup = cx.new(|cx| ChangePopup::new(tracker, session, range_ix, cx));
        let focus = popup.read(cx).focus_handle(cx);
        crate::overlay::open_anchored(position, popup.clone().into(), focus, window, cx);
        self.change_popup = Some(popup.downgrade());
        popup
    }

    /// The change popup opened last, while it exists.
    pub fn change_popup(&self) -> Option<Entity<ChangePopup>> {
        self.change_popup.as_ref()?.upgrade()
    }

    /// Show Diff from the change popup: the active editor's text against
    /// `HEAD`, scrolled to change `range_ix`.
    pub fn show_editor_diff(
        &mut self,
        range_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tracker = self.tracker.read(cx);
        let (Some(path), Some(current)) = (tracker.tracked_path(), tracker.current_text(cx)) else {
            return;
        };
        let base = tracker.base().unwrap_or_default().to_owned();
        let Some(relative) = self.repository.read(cx).relative(path) else {
            return;
        };
        let request = DiffRequest::new(relative, "HEAD", YOUR_VERSION, move || Ok((base, current)))
            .with_change(range_ix);
        self.open_diff(request, window, cx);
    }

    fn on_log_event(
        &mut self,
        _: &Entity<LogView>,
        event: &crate::log_view::LogViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            crate::log_view::LogViewEvent::ShowCommitDiff { commit, change } => {
                self.show_commit_diff(commit, change, window, cx)
            }
        }
    }

    /// Opens the diff of a working tree change: `HEAD` against the file on
    /// disk.
    pub fn show_change_diff(
        &mut self,
        change: &FileChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.repository.read(cx).root().to_path_buf();
        let path = change.path().to_owned();
        let base_path = change.old_path().unwrap_or(change.path()).to_owned();
        let kind = change.kind();
        let request = DiffRequest::new(path.clone(), "HEAD", YOUR_VERSION, move || {
            let base = match kind {
                ChangeKind::Added | ChangeKind::Unversioned => String::new(),
                _ => text_of(read::head_blob(&root, &base_path)?),
            };
            let current = match kind {
                ChangeKind::Deleted => String::new(),
                _ => std::fs::read(root.join(&path))
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default(),
            };
            Ok((base, current))
        });
        self.open_diff(request, window, cx);
    }

    /// Opens what `commit` changed in `change`: its first parent against it.
    pub fn show_commit_diff(
        &mut self,
        commit: &CommitId,
        change: &FileChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.repository.read(cx).root().to_path_buf();
        let path = change.path().to_owned();
        let old_path = change.old_path().unwrap_or(change.path()).to_owned();
        let commit = commit.clone();
        let short = commit.short().to_owned();
        let request = DiffRequest::new(path.clone(), format!("{short}^"), short, move || {
            let parent = read::log_parent(&root, &commit)?;
            let base = match parent {
                Some(parent) => text_of(read::blob_at_commit(&root, &parent, &old_path)?),
                None => String::new(),
            };
            let current = text_of(read::blob_at_commit(&root, &commit, &path)?);
            Ok((base, current))
        });
        self.open_diff(request, window, cx);
    }

    fn open_diff(&mut self, request: DiffRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let view = cx.new(|cx| DiffView::new(request, cx));
        let item: Rc<dyn EditorItem> = Rc::new(view.clone());
        workspace.update(cx, |workspace, cx| workspace.open_item(item, window, cx));
    }

    /// Show Diff (Ctrl+D): the Commit tool window's selected changes when it
    /// has focus, else the active editor's file.
    fn show_diff_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.commit.read(cx).focus_handle(cx);
        if focus.contains_focused(window, cx) {
            let selected = self.commit.read(cx).selected_changes(cx);
            for change in selected {
                self.show_change_diff(&change, window, cx);
            }
            return;
        }
        let path = self.active_file(cx);
        let Some(path) = path else {
            return;
        };
        let repository = self.repository.read(cx);
        let change = repository.change_of(&path).cloned().or_else(|| {
            repository
                .relative(&path)
                .map(|relative| FileChange::new(relative, ChangeKind::Modified))
        });
        if let Some(change) = change {
            self.show_change_diff(&change, window, cx);
        }
    }

    /// The file of the active editor, as the tracker follows it.
    fn active_file(&self, cx: &App) -> Option<PathBuf> {
        self.tracker.read(cx).tracked_path().map(Path::to_path_buf)
    }

    fn activate_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let manager = workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.activate(COMMIT_TOOL_WINDOW, window, cx)
        });
        self.commit
            .update(cx, |commit, cx| commit.focus_message(window, cx));
    }

    /// Opens the branches popup (`Vcs.Branches`, the header's VCS widget).
    pub fn open_branches(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<branch_popup::BranchPopup> {
        let session = cx.entity().downgrade();
        let anchor = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).vcs_widget_bounds());
        branch_popup::open(session, self.repository.clone(), anchor, window, cx)
    }

    /// Push (Ctrl+Shift+K): the current branch to its upstream.
    pub fn push(&mut self, cx: &mut Context<Self>) {
        self.repository.update(cx, |repository, cx| {
            repository.run("Push", |git| async move { git.push().await }, cx);
        });
    }

    /// Update Project (Ctrl+T): `git pull`.
    pub fn update_project(&mut self, cx: &mut Context<Self>) {
        self.repository.update(cx, |repository, cx| {
            repository.run("Update Project", |git| async move { git.pull().await }, cx);
        });
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        self.repository.update(cx, |repository, cx| {
            repository.run("Fetch", |git| async move { git.fetch().await }, cx);
        });
    }

    /// New Branch…: the dialog, starting from `start` (or `HEAD`).
    pub fn new_branch(
        &mut self,
        start: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repository = self.repository.clone();
        let title = match &start {
            Some(start) => format!("Create Branch from {start}"),
            None => "Create New Branch".to_owned(),
        };
        crate::branch_dialog::open(
            crate::branch_dialog::BranchDialogKind::Create { start },
            title,
            repository,
            window,
            cx,
        );
    }

    fn checkout_revision(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::branch_dialog::open(
            crate::branch_dialog::BranchDialogKind::CheckoutRevision,
            "Checkout Tag or Revision".to_owned(),
            self.repository.clone(),
            window,
            cx,
        );
    }
}

fn text_of(bytes: Option<Vec<u8>>) -> String {
    bytes
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// The end of git's output, short enough for a balloon.
fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(4);
    lines[start..].join("\n")
}
