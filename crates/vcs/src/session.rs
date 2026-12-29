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

/// The title of a cherry-pick (`cherry.pick.action.text`).
const CHERRY_PICK: &str = "Cherry-Pick";

/// The actions this crate registers, with IntelliJ's ids, texts and icons.
const ACTIONS: &[(&str, &str, &str)] = &[
    ("Vcs.Branches", "Branches…", ""),
    // Git's own id for the same popup: VCS › Branches… and its shortcut.
    ("Git.Branches", "Branches…", ""),
    ("CheckinProject", "Commit…", "vcs/commit"),
    ("Vcs.Push", "Push…", "vcs/push"),
    ("Vcs.UpdateProject", "Update Project…", "vcs/update"),
    ("Git.Fetch", "Fetch", "vcs/fetch"),
    ("Git.Pull", "Pull…", ""),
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
    ("ChangesView.Rollback", "Rollback…", "vcs/revert"),
    (
        "Vcs.ShowTabbedFileHistory",
        "Show History",
        "general/history",
    ),
    ("ChangesView.Revert", "Rollback…", "vcs/revert"),
    ("ChangesView.Shelve", "Shelve Changes…", "vcs/shelve"),
    (
        "ChangesView.ShelveSilently",
        "Shelve Silently",
        "vcs/shelve",
    ),
    // `AnnotateToggleAction`, shown for Git as "Annotate with Git Blame".
    (editor::ANNOTATE_ACTION, "Annotate with Git Blame", ""),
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
    for id in ["Vcs.Branches", "Git.Branches"] {
        on(registry, id, |this, window, cx| {
            this.open_branches(window, cx);
        });
    }
    on(registry, "CheckinProject", |this, window, cx| {
        this.activate_commit(window, cx)
    });
    on(registry, "ChangesView.Rollback", VcsSession::rollback_here);
    on(
        registry,
        "Vcs.ShowTabbedFileHistory",
        VcsSession::show_history,
    );
    on(registry, "Vcs.Push", |this, _, cx| this.push(cx));
    on(registry, "Vcs.UpdateProject", |this, _, cx| {
        this.update_project(cx)
    });
    on(registry, "Git.Fetch", |this, _, cx| this.fetch(cx));
    on(registry, "Git.Pull", |this, _, cx| this.pull(cx));
    for id in ["Git.Branch", "Git.CreateNewBranch"] {
        on(registry, id, |this, window, cx| {
            this.new_branch(None, window, cx)
        });
    }
    on(registry, "Git.CheckoutRevision", |this, window, cx| {
        this.checkout_revision(window, cx)
    });
    on(registry, editor::ANNOTATE_ACTION, |this, window, cx| {
        this.toggle_annotate(window, cx)
    });
    on(registry, "ChangesView.Shelve", |this, window, cx| {
        this.commit.update(cx, |commit, cx| {
            commit.shelve(window, cx);
        });
    });
    on(registry, "ChangesView.ShelveSilently", |this, _, cx| {
        this.commit.update(cx, |commit, cx| {
            commit.shelve_silently(cx);
        });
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
    /// The annotated editors, by editor entity.
    annotations: HashMap<gpui_kit::EntityId, EditorAnnotation>,
    annotation_columns: crate::annotate::AnnotationColumns,
    annotate_tasks: HashMap<gpui_kit::EntityId, gpui_kit::Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// The blame shown in one editor.
struct EditorAnnotation {
    editor: WeakEntity<FileEditor>,
    blame: crate::git::blame::Blame,
    _subscription: Subscription,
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
                cx.subscribe_in(
                    &commit.read(cx).shelf_view().clone(),
                    window,
                    Self::on_shelf_event,
                ),
            ];
            Self {
                workspace: workspace.downgrade(),
                repository,
                tracker,
                commit,
                log,
                change_popup: None,
                annotations: HashMap::new(),
                annotation_columns: Default::default(),
                annotate_tasks: HashMap::new(),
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
                let title: SharedString = match (error, title.as_ref()) {
                    (true, CHERRY_PICK) if text.contains("CONFLICT") => {
                        "Cherry-pick conflict".into()
                    }
                    (true, deleted) if deleted.starts_with("Deleted remote branch ") => format!(
                        "Failed to delete remote branch {}",
                        &deleted["Deleted remote branch ".len()..]
                    )
                    .into(),
                    (true, _) => format!("{title} failed").into(),
                    (false, _) => title.clone(),
                };
                let key = SharedString::from(format!("vcs-{title}"));
                let message = (!text.is_empty()).then(|| SharedString::from(last_lines(&text)));
                let group = if error {
                    workspace::notification_group_ids::VCS_IMPORTANT
                } else {
                    workspace::notification_group_ids::VCS_NOTIFICATIONS
                };
                let record = if error {
                    workspace::Notification::error(
                        title.clone(),
                        message.clone().unwrap_or_default(),
                    )
                } else {
                    workspace::Notification::info(
                        title.clone(),
                        message.clone().unwrap_or_default(),
                    )
                }
                .with_group(group);
                let balloon = crate::widgets::balloon(key, title, message, error, cx);
                workspace::notify_with_balloon(window, record, balloon, cx);
            }
            _ => {}
        }
    }

    /// Annotate (the `Annotate` action, the gutter menu): blames the active
    /// editor's file, or closes its annotations.
    pub fn toggle_annotate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.tracker.read(cx).editor() else {
            return;
        };
        if self.annotations.contains_key(&editor.entity_id()) {
            self.close_annotations(editor.entity_id(), cx);
        } else {
            self.annotate(editor, window, cx);
        }
    }

    /// Whether `editor` shows annotations.
    pub fn is_annotated(&self, editor: &Entity<FileEditor>) -> bool {
        self.annotations.contains_key(&editor.entity_id())
    }

    /// Runs `git blame` on `editor`'s text and shows it in its gutter.
    pub fn annotate(
        &mut self,
        editor: Entity<FileEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repository = self.repository.read(cx);
        let Some(relative) = editor
            .read(cx)
            .path()
            .and_then(|path| repository.relative(path))
        else {
            return;
        };
        let git = repository.git().clone();
        let text = editor.read(cx).editor_state().read(cx).text().to_string();
        let id = editor.entity_id();
        let weak = editor.downgrade();
        let task = cx.spawn_in(window, async move |this, cx| {
            let blame = cx
                .background_spawn(async move { git.blame(&relative, Some(text)).await })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.annotate_tasks.remove(&id);
                let Some(editor) = weak.upgrade() else {
                    return;
                };
                match blame {
                    Ok(blame) => this.show_blame(editor, blame, window, cx),
                    Err(error) => {
                        let message = format!("{error:#}");
                        workspace::notify(
                            window,
                            workspace::Notification::error("Annotate failed", message)
                                .with_group(workspace::notification_group_ids::VCS_IMPORTANT),
                            cx,
                        );
                    }
                }
            });
        });
        self.annotate_tasks.insert(id, task);
    }

    /// Shows `blame` in `editor`'s gutter (what [`Self::annotate`] does
    /// once `git blame` answers).
    pub fn show_blame(
        &mut self,
        editor: Entity<FileEditor>,
        blame: crate::git::blame::Blame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = editor.entity_id();
        let subscription = match self.annotations.remove(&id) {
            Some(existing) => existing._subscription,
            None => cx.subscribe_in(&editor, window, move |this, editor, event, window, cx| {
                match event {
                    editor::FileEditorEvent::AnnotationClicked { row } => {
                        this.show_annotated_commit(editor.entity_id(), *row, window, cx)
                    }
                    // Saved text is annotated again, as the line status
                    // tracker moves IntelliJ's annotations.
                    editor::FileEditorEvent::Saved
                        if this.annotations.contains_key(&editor.entity_id()) =>
                    {
                        this.annotate(editor.clone(), window, cx)
                    }
                    _ => {}
                }
            }),
        };
        self.annotations.insert(
            id,
            EditorAnnotation {
                editor: editor.downgrade(),
                blame,
                _subscription: subscription,
            },
        );
        self.apply_annotations(id, cx);
    }

    fn apply_annotations(&self, id: gpui_kit::EntityId, cx: &mut Context<Self>) {
        let Some(annotation) = self.annotations.get(&id) else {
            return;
        };
        let Some(editor) = annotation.editor.upgrade() else {
            return;
        };
        let vcs = *ij_theme::ActiveIjTheme::ij_tokens(&**cx).vcs();
        let now = jiff::Timestamp::now().as_second();
        let columns = self.annotation_columns;
        let session = cx.entity().downgrade();
        let annotations =
            crate::annotate::gutter_annotations(&annotation.blame, columns, &vcs, now).with_menu(
                move |menu, _, window, cx| {
                    let view = session.clone();
                    let close = session.clone();
                    menu.submenu("View", window, cx, move |menu, _, _| {
                        menu.item(column_toggle(
                            view.clone(),
                            "Date",
                            columns.date,
                            |columns| columns.date = !columns.date,
                        ))
                        .item(column_toggle(
                            view.clone(),
                            "Author",
                            columns.author,
                            |columns| columns.author = !columns.author,
                        ))
                    })
                    .separator()
                    .item(
                        gpui_kit::component::menu::PopupMenuItem::new("Close Annotations")
                            .on_click(move |_, _, cx| {
                                let _ = close.update(cx, |this, cx| this.close_annotations(id, cx));
                            }),
                    )
                },
            );
        editor.update(cx, |editor, cx| {
            editor.set_annotations(Some(annotations), cx)
        });
    }

    /// Close Annotations.
    pub fn close_annotations(&mut self, id: gpui_kit::EntityId, cx: &mut Context<Self>) {
        self.annotate_tasks.remove(&id);
        if let Some(annotation) = self.annotations.remove(&id)
            && let Some(editor) = annotation.editor.upgrade()
        {
            editor.update(cx, |editor, cx| editor.set_annotations(None, cx));
        }
    }

    /// A click on an annotation selects its commit in the Git Log
    /// (`AnnotateToggleAction`'s `ShowCommitInLog`).
    fn show_annotated_commit(
        &mut self,
        id: gpui_kit::EntityId,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(commit) = self
            .annotations
            .get(&id)
            .and_then(|annotation| annotation.blame.commit_of(row))
            .filter(|commit| !commit.is_uncommitted())
            .map(|commit| commit.id().clone())
        else {
            return;
        };
        if let Some(workspace) = self.workspace.upgrade() {
            let manager = workspace.read(cx).tool_windows().clone();
            manager.update(cx, |manager, cx| {
                manager.activate(VCS_TOOL_WINDOW, window, cx)
            });
        }
        self.log.update(cx, |log, cx| {
            log.set_tab(crate::log_view::GitTab::Log, cx);
            log.reveal(commit, cx);
        });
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
            crate::log_view::LogViewEvent::CherryPick(commit) => self.cherry_pick(commit, cx),
            crate::log_view::LogViewEvent::CheckoutRevision(commit) => {
                let commit = commit.to_string();
                self.repository.update(cx, |repository, cx| {
                    repository.run(
                        "Checkout",
                        move |git| async move { git.checkout(&commit).await },
                        cx,
                    );
                });
            }
            crate::log_view::LogViewEvent::NewBranchFrom(commit) => {
                self.new_branch(Some(commit.short().to_owned()), window, cx)
            }
            crate::log_view::LogViewEvent::DeleteRemoteBranch(name) => {
                self.delete_remote_branch(name.clone(), window, cx)
            }
        }
    }

    fn on_shelf_event(
        &mut self,
        _: &Entity<crate::ShelfView>,
        event: &crate::ShelfViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::ShelfViewEvent::ShowDiff { list, path } = event;
        let git = self.repository.read(cx).git().clone();
        let root = git.root().to_path_buf();
        let list = list.clone();
        let file = path.clone();
        let request = DiffRequest::new(path.clone(), "HEAD", "Shelved Version", move || {
            let patch = list.patch()?;
            let base = text_of(read::head_blob(&root, &file).ok().flatten());
            let shelved = futures::executor::block_on(git.patched_text(&patch, &file))?;
            Ok((base, shelved.unwrap_or_default()))
        });
        self.open_diff(request, window, cx);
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
        if change.kind() == ChangeKind::Conflict {
            crate::merge_dialog::open(self.repository.clone(), path, window, cx);
            return;
        }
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

    fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self
            .active_file(cx)
            .and_then(|path| self.repository.read(cx).relative(&path));
        if let Some(workspace) = self.workspace.upgrade() {
            let manager = workspace.read(cx).tool_windows().clone();
            manager.update(cx, |manager, cx| {
                manager.activate(VCS_TOOL_WINDOW, window, cx)
            });
        }
        self.log
            .update(cx, |log, cx| log.show_history(path, window, cx));
    }

    fn rollback_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .commit
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            self.commit.update(cx, |view, cx| view.rollback(window, cx));
            return;
        }
        let change = self
            .active_file(cx)
            .and_then(|path| self.repository.read(cx).change_of(&path).cloned());
        if let Some(change) = change
            .filter(|change| change.kind().is_tracked() && change.kind() != ChangeKind::Conflict)
        {
            self.commit.update(cx, |view, cx| {
                view.confirm_rollback(vec![change], window, cx)
            });
        } else {
            self.activate_commit(window, cx);
        }
    }

    /// Show Diff (Ctrl+D): the Commit tool window's selected changes when it
    /// has focus, else the active editor's file.
    fn show_diff_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.commit.read(cx).focus_handle(cx);
        if focus.contains_focused(window, cx) {
            self.commit.update(cx, |view, cx| view.show_diffs(cx));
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

    /// Git › Pull: `git pull` of the current branch's upstream. IntelliJ
    /// asks for the remote and branch first; with no Pull dialog yet this
    /// pulls what the upstream tracks.
    pub fn pull(&mut self, cx: &mut Context<Self>) {
        self.repository.update(cx, |repository, cx| {
            repository.run("Pull", |git| async move { git.pull().await }, cx);
        });
    }

    /// Cherry-Pick from the Log: `git cherry-pick <hash>`. A conflict is
    /// reported in an error notification with git's message.
    pub fn cherry_pick(&mut self, commit: &CommitId, cx: &mut Context<Self>) {
        let hash = commit.to_string();
        self.repository.update(cx, |repository, cx| {
            repository.run(
                CHERRY_PICK,
                move |git| async move { git.cherry_pick(&hash).await },
                cx,
            );
        });
    }

    /// Delete on a remote branch (`origin/feature`): IntelliJ's
    /// confirmation, then `git push <remote> --delete <branch>`.
    pub fn delete_remote_branch(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remote = self
            .repository
            .read(cx)
            .branches()
            .iter()
            .find(|branch| branch.name() == name)
            .and_then(|branch| branch.remote().map(str::to_owned))
            .or_else(|| name.split_once('/').map(|(remote, _)| remote.to_owned()));
        let Some(remote) = remote else {
            return;
        };
        let branch = name
            .strip_prefix(&format!("{remote}/"))
            .unwrap_or(&name)
            .to_owned();
        let repository = self.repository.clone();
        let question: SharedString = format!("Delete remote branch {name}?").into();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let repository = repository.clone();
            let remote = remote.clone();
            let branch = branch.clone();
            let name = name.clone();
            alert
                .title("Delete Remote Branch")
                .description(question.clone())
                .ok_text("Delete")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let remote = remote.clone();
                    let branch = branch.clone();
                    repository.update(cx, |repository, cx| {
                        repository.run(
                            format!("Deleted remote branch {name}"),
                            move |git| async move {
                                git.delete_remote_branch(&remote, &branch).await
                            },
                            cx,
                        );
                    });
                    true
                })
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

/// A "View" toggle of the annotation menu (`ShowHideAspectAction`).
fn column_toggle(
    session: WeakEntity<VcsSession>,
    label: &'static str,
    checked: bool,
    flip: fn(&mut crate::annotate::AnnotationColumns),
) -> gpui_kit::component::menu::PopupMenuItem {
    gpui_kit::component::menu::PopupMenuItem::new(label)
        .checked(checked)
        .on_click(move |_, _, cx| {
            let _ = session.update(cx, |this, cx| {
                flip(&mut this.annotation_columns);
                let ids: Vec<_> = this.annotations.keys().copied().collect();
                for id in ids {
                    this.apply_annotations(id, cx);
                }
            });
        })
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
