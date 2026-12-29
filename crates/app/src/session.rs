//! [`ProjectSession`]: what one project window has besides its
//! [`Workspace`]: the project, the Project tool window, and the glue between
//! the editors, the status bar and the language servers.

use std::path::{Path, PathBuf};
use std::time::Duration;

use code_views::{
    HIERARCHY_TOOL_WINDOW, HierarchyView, PROBLEMS_TOOL_WINDOW, ProblemsView,
    STRUCTURE_TOOL_WINDOW, StructureView,
};
use debugger::DebuggerController;
use editor::{FileEditor, FileEditorEvent, LineSeparator};
use gpui_kit::{
    AppContext as _, Context, Entity, EntityId, Focusable as _, SharedString, Subscription, Task,
    WeakEntity, Window,
};
use ij_assets::icons;
use ij_theme::ActiveIjTheme as _;
use lang_api::{Capability, ServiceRegistry, SharedLanguageService};
use lang_lsp::{LspManagerEvent, LspServerManager, ServerKey};
use plugin_host::{Notification, NotificationKind, PluginDownload, PluginEvent};
use project::{Project, ProjectView, ProjectViewEvent, VfsEvent};
use run::RunController;
use terminal::{TerminalOptions, TerminalToolWindow, TerminalToolWindowEvent};
use vcs::VcsSession;
use workspace::{
    PlaceholderToolWindow, StatusWidgetScope, ToolWindowAnchor, ToolWindowDescriptor, Workspace,
    widget_ids,
};

use crate::Intelicraft;
use crate::file_tab::FileTab;
use crate::language_servers::{LanguageServers, LanguageServersEvent};
use crate::progress_widget::{CancellableDownload, ProgressWidget};
use crate::window_placement::WindowPlacement;

/// The id of the Project tool window, as in IntelliJ (`ToolWindowId.PROJECT_VIEW`).
pub const PROJECT_TOOL_WINDOW: &str = "Project";

/// The status bar order of the progress widget: left of every other widget.
const PROGRESS_ORDER: i32 = -100;

/// How long window bounds settle before they are written.
const PLACEMENT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// What the status bar shows for the active editor.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditorStatus {
    caret: (usize, usize),
    separator: LineSeparator,
    read_only: bool,
    tab_size: i32,
}

/// The editor whose state the status bar follows.
struct ActiveEditor {
    id: EntityId,
    editor: WeakEntity<FileEditor>,
    read_only: bool,
    _subscription: Subscription,
}

/// One open project: its model, its Project view, and the wiring of its
/// window.
///
/// - Project view events open files, reveal the active editor's file and
///   hide the tool window.
/// - The stock status bar widgets follow the active [`FileEditor`]; the
///   progress slot shows what the language servers of this project are
///   doing.
/// - A language server that cannot be used is announced with one balloon.
/// - Dirty editors are saved when the window loses focus, as IntelliJ saves
///   on frame deactivation, and the window bounds are remembered.
pub struct ProjectSession {
    workspace: WeakEntity<Workspace>,
    project: Entity<Project>,
    view: Entity<ProjectView>,
    structure: Entity<StructureView>,
    problems: Entity<ProblemsView>,
    hierarchy: Entity<HierarchyView>,
    runs: Entity<RunController>,
    debugger: Entity<DebuggerController>,
    terminal: Entity<TerminalToolWindow>,
    vcs: Option<Entity<VcsSession>>,
    root: PathBuf,
    active: Option<ActiveEditor>,
    status: Option<EditorStatus>,
    progress: Entity<ProgressWidget>,
    servers: Option<Entity<LspServerManager>>,
    placement_file: Option<PathBuf>,
    placement_save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ProjectSession {
    /// Sets up `workspace`, the root view of `window`, for the project at
    /// `root`.
    pub(crate) fn new(
        workspace: &Entity<Workspace>,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let storage = Intelicraft::storage(cx);
        let metadata_dir = storage.project_metadata_dir();
        let project_root = root.clone();
        let project = cx.new(|cx| Project::with_metadata_dir(project_root, metadata_dir, cx));
        let view = cx.new(|cx| ProjectView::new(project.clone(), window, cx));
        let progress = cx.new(|_| ProgressWidget::new(widget_ids::PROGRESS));
        let structure = cx.new(|cx| StructureView::new(window, cx));
        let problems = cx.new(|cx| ProblemsView::new(window, cx));
        let hierarchy = cx.new(|cx| HierarchyView::new(window, cx));
        let terminal =
            cx.new(|cx| TerminalToolWindow::new(TerminalOptions::new(root.clone()), window, cx));

        let vcs = VcsSession::open(workspace, &root, window, cx);
        let mut vcs_windows = vcs
            .as_ref()
            .map(|vcs| vcs.read(cx).tool_windows(cx))
            .unwrap_or_default();

        let tree_focus = view.read(cx).focus_handle(cx);
        let content = view.clone();
        workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(
                ToolWindowDescriptor::new(
                    PROJECT_TOOL_WINDOW,
                    "Project",
                    icons::toolwindows::PROJECT,
                    ToolWindowAnchor::Left,
                    move |_, _| content.clone().into(),
                )
                // The Project view draws the header itself: the pane
                // selector and the tree actions live there.
                .own_header(true)
                .focus_target(tree_focus)
                .default_visible(true),
                window,
                cx,
            );
            for descriptor in code_view_tool_windows(&structure, &problems, cx) {
                workspace.register_tool_window(descriptor, window, cx);
            }
            workspace.register_tool_window(hierarchy_tool_window(&hierarchy, cx), window, cx);
            for descriptor in placeholder_tool_windows() {
                // In a Git repository the Commit and Git windows are real.
                let descriptor = match vcs_windows
                    .iter()
                    .position(|vcs| vcs.id() == descriptor.id())
                {
                    Some(ix) => vcs_windows.remove(ix),
                    None => descriptor,
                };
                workspace.register_tool_window(descriptor, window, cx);
            }
            workspace.register_tool_window(terminal_tool_window(&terminal, cx), window, cx);
            workspace.status_bar().update(cx, |status_bar, cx| {
                status_bar.add(
                    widget_ids::PROGRESS,
                    PROGRESS_ORDER,
                    StatusWidgetScope::Always,
                    progress.clone().into(),
                    cx,
                );
            });
        });

        let run_store = storage.run_configurations_file(&root);
        let run_root = root.clone();
        let runs = cx.new(|cx| RunController::new(workspace, run_root, run_store, window, cx));
        // Run and Debug save all files first.
        let saved_workspace = workspace.downgrade();
        runs.update(cx, |runs, _| {
            runs.set_before_launch(move |cx| match saved_workspace.upgrade() {
                Some(workspace) => save_all_task(&workspace, cx),
                None => Task::ready(()),
            });
        });
        let breakpoints_file = storage.breakpoints_file(&root);
        let debugger = {
            let debug_root = root.clone();
            let opener_workspace = workspace.downgrade();
            cx.new(|cx| {
                let mut debugger =
                    DebuggerController::new(workspace, &runs, debug_root, window, cx);
                // The debugger opens the file it stopped in as any other
                // navigation does.
                debugger.set_file_opener(std::rc::Rc::new(move |path, window, cx| {
                    let workspace = opener_workspace.upgrade()?;
                    let tab = open_file(&workspace, path, window, cx);
                    Some(tab.read(cx).editor().clone())
                }));
                if let Some(file) = breakpoints_file {
                    debugger.set_breakpoints_file(file, cx);
                }
                debugger
            })
        };
        // The Services window replaces its placeholder, in the same place.
        let services = run::ServicesView::tool_window(&runs, cx);
        workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(services, window, cx);
        });
        // So does the Notifications window, which shows the window's
        // balloon history.
        let notifications = workspace::NotificationsView::tool_window(workspace, cx);
        workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(notifications, window, cx);
        });

        let mut subscriptions = vec![
            cx.subscribe_in(&view, window, Self::on_project_view_event),
            cx.subscribe_in(&terminal, window, Self::on_terminal_event),
            cx.observe_in(workspace, window, |this, _, window, cx| {
                this.watch_open_files(cx);
                this.sync_active_editor(window, cx);
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.schedule_placement_save(window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.save_all(cx);
                }
            }),
        ];
        // A file changed on disk (Git, a build, another editor) reloads its
        // open editor, unless that has unsaved changes.
        let vfs = project.read(cx).vfs().clone();
        let editors = workspace.downgrade();
        subscriptions.push(
            cx.subscribe_in(&vfs, window, move |_, _, event, window, cx| {
                let path = match event {
                    VfsEvent::Changed(path) | VfsEvent::Created(path) => path,
                    VfsEvent::Renamed { to, .. } => to,
                    _ => return,
                };
                let Some(workspace) = editors.upgrade() else {
                    return;
                };
                let mut renamed = false;
                for (_, item) in workspace.read(cx).items(cx) {
                    let Some(tab) = FileTab::of(item.as_ref()) else {
                        continue;
                    };
                    if let VfsEvent::Renamed { from, to } = event
                        && tab.update(cx, |tab, cx| tab.follow_rename(from, to, window, cx))
                    {
                        renamed = true;
                    } else if tab.read(cx).path() == path {
                        let editor = tab.read(cx).editor().clone();
                        editor.update(cx, |editor, cx| editor.reload_from_disk(window, cx));
                    }
                }
                if renamed {
                    workspace.update(cx, |workspace, cx| {
                        workspace.schedule_save(cx);
                        cx.notify();
                    });
                }
            }),
        );
        let languages = Intelicraft::language_servers(cx);
        // Renaming a file in the Project view updates its references first.
        view.update(cx, |view, _| {
            view.set_before_rename(will_rename_files_hook(languages.clone()))
        });
        let servers = languages
            .as_ref()
            .map(|languages| languages.read(cx).manager().clone());
        structure.update(cx, |structure, cx| {
            structure.set_service_lookup(symbol_service_lookup(languages.clone(), &root), cx)
        });
        if let Some(languages) = &languages {
            subscriptions.push(cx.subscribe_in(languages, window, Self::on_languages_event));
        }
        if let Some(servers) = &servers {
            let widget = cx.new(|cx| {
                crate::language_servers::ServerStatusWidget::new(servers.clone(), root.clone(), cx)
            });
            let status_bar = workspace.read(cx).status_bar().clone();
            status_bar.update(cx, |bar, cx| {
                bar.add(
                    "LanguageServers",
                    PROGRESS_ORDER + 1,
                    StatusWidgetScope::Always,
                    widget.into(),
                    cx,
                );
            });
            subscriptions.push(cx.subscribe(servers, |this, _, event, cx| match event {
                LspManagerEvent::ProgressChanged(_) => this.sync_progress(cx),
                // A server that started or published diagnostics can answer
                // the Structure view now.
                LspManagerEvent::StatusChanged { key, .. }
                | LspManagerEvent::Diagnostics { key, .. }
                    if key.root() == this.root =>
                {
                    this.structure.update(cx, |view, cx| view.refresh_soon(cx));
                }
                _ => {}
            }));
        }

        if let Some(plugins) = Intelicraft::plugins(cx) {
            // The first window can open before startup has scanned the plugin
            // directories. The manager emits PluginsChanged even for an empty scan.
            let mut awaiting_scan = !plugins.discovered();
            if !awaiting_scan {
                window.defer(cx, |window, cx| {
                    crate::recommendations::check_required(window, cx)
                });
            }
            subscriptions.push(cx.subscribe_in(
                plugins.manager(),
                window,
                move |this, _, event, window, cx| match event {
                    PluginEvent::DownloadsChanged { .. } => this.sync_progress(cx),
                    PluginEvent::PluginsChanged if awaiting_scan => {
                        awaiting_scan = false;
                        crate::recommendations::check_required(window, cx);
                    }
                    _ => {}
                },
            ));
        }
        let mut this = Self {
            workspace: workspace.downgrade(),
            project,
            view,
            structure,
            problems,
            hierarchy,
            runs,
            debugger,
            terminal,
            vcs,
            placement_file: storage.window_placement_file(&root),
            root,
            active: None,
            status: None,
            progress,
            servers,
            placement_save: None,
            _subscriptions: subscriptions,
        };
        this.close_tabs_of_missing_files(workspace, window, cx);
        this.sync_active_editor(window, cx);
        this
    }

    /// Git in this window, when the project is in a Git repository.
    pub fn vcs(&self) -> Option<&Entity<VcsSession>> {
        self.vcs.as_ref()
    }

    /// The project.
    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }

    /// The Project tool window's content.
    pub fn project_view(&self) -> &Entity<ProjectView> {
        &self.view
    }

    /// The Structure tool window's content.
    pub fn structure_view(&self) -> &Entity<StructureView> {
        &self.structure
    }

    /// The Problems tool window's content.
    pub fn problems_view(&self) -> &Entity<ProblemsView> {
        &self.problems
    }

    /// The Hierarchy tool window's content.
    pub fn hierarchy_view(&self) -> &Entity<HierarchyView> {
        &self.hierarchy
    }

    /// The Terminal tool window's content.
    pub fn terminal(&self) -> &Entity<TerminalToolWindow> {
        &self.terminal
    }

    /// The Terminal tool window hides on its Hide button and when its last
    /// tab closes; a Ctrl+clicked file link opens the file.
    fn on_terminal_event(
        &mut self,
        _: &Entity<TerminalToolWindow>,
        event: &TerminalToolWindowEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TerminalToolWindowEvent::OpenFile { path, line, column } = event {
            if path.is_file()
                && let Some(tab) = self.open_file(path, window, cx)
                && let Some(line) = line
            {
                let offset = line_offset(path, *line, column.unwrap_or(1));
                let editor = tab.read(cx).editor().clone();
                editor.update(cx, |editor, cx| editor.navigate_to(offset, cx));
            }
            return;
        }
        if let TerminalToolWindowEvent::Hide = event
            && let Some(workspace) = self.workspace.upgrade()
        {
            workspace.update(cx, |workspace, cx| {
                workspace.tool_windows().clone().update(cx, |manager, cx| {
                    manager.hide(TERMINAL_TOOL_WINDOW, window, cx);
                });
                workspace.focus_editor_area(window, cx);
            });
        }
    }

    /// The debugger of this window: its sessions and breakpoints.
    pub fn debugger(&self) -> &Entity<DebuggerController> {
        &self.debugger
    }

    /// The run configurations and runs of this window.
    pub fn run_controller(&self) -> &Entity<RunController> {
        &self.runs
    }

    /// What the status bar's progress slot says: the first background
    /// operation and how many more, or nothing when all is quiet.
    pub fn progress_text(&self, cx: &gpui_kit::App) -> Option<SharedString> {
        self.progress.read(cx).current_text().cloned()
    }

    /// Whether the progress slot shows its cancel button: the operation it
    /// names is a plugin's download.
    pub fn progress_is_cancellable(&self, cx: &gpui_kit::App) -> bool {
        self.progress.read(cx).is_cancellable()
    }

    /// The project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The window's workspace, while it is open.
    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        self.workspace.upgrade()
    }

    /// The files open in the workspace's editors, the selected one first,
    /// then in tab order.
    pub fn open_files(&self, cx: &gpui_kit::App) -> Vec<PathBuf> {
        let Some(workspace) = self.workspace() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let path_of = |item: &dyn workspace::EditorItem| {
            crate::file_tab::FileTab::of(item)
                .and_then(|tab| tab.read(cx).editor().read(cx).path().map(Path::to_path_buf))
        };
        let mut paths: Vec<PathBuf> = workspace
            .active_item(cx)
            .and_then(|item| path_of(item.as_ref()))
            .into_iter()
            .collect();
        for (_, item) in workspace.items(cx) {
            if let Some(path) = path_of(item.as_ref())
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
        paths
    }

    /// Opens `path` in an editor tab of this window, or activates the tab
    /// that already shows it, and records it in the recent files.
    pub fn open_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FileTab>> {
        let workspace = self.workspace.upgrade()?;
        let tab = open_file(&workspace, path, window, cx);
        self.project
            .update(cx, |project, cx| project.file_opened(path, cx));
        Some(tab)
    }

    /// Saves every modified file of this window.
    pub fn save_all(&self, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            save_all(&workspace, cx);
        }
    }

    fn on_project_view_event(
        &mut self,
        _: &Entity<ProjectView>,
        event: &ProjectViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ProjectViewEvent::OpenFile(path) => {
                self.open_file(path, window, cx);
            }
            ProjectViewEvent::SelectOpenedFile => self.reveal_active_file(cx),
            ProjectViewEvent::Hide => {
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.tool_windows().clone().update(cx, |manager, cx| {
                            manager.hide(PROJECT_TOOL_WINDOW, window, cx);
                        });
                        workspace.focus_editor_area(window, cx);
                    });
                }
            }
            _ => {}
        }
    }

    /// Selects the active editor's file in the Project view.
    fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        let path = self
            .active
            .as_ref()
            .and_then(|active| active.editor.upgrade())
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        if let Some(path) = path {
            self.view
                .update(cx, |view, cx| view.select_in_project_view(path, cx));
        }
    }

    /// Tabs restored for files that are gone are closed, as IntelliJ drops
    /// them when it reopens a project.
    fn close_tabs_of_missing_files(
        &mut self,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let missing: Vec<_> = workspace
            .read(cx)
            .items(cx)
            .into_iter()
            .filter(|(_, item)| {
                FileTab::of(item.as_ref()).is_some_and(|tab| !tab.read(cx).path().is_file())
            })
            .map(|(id, _)| id)
            .collect();
        if !missing.is_empty() {
            workspace.update(cx, |workspace, cx| {
                for id in missing {
                    workspace.close_tab(id, window, cx);
                }
            });
        }
    }

    /// Follows the workspace's active tab: the status bar shows its editor.
    /// Lists (and so watches) the folder of every open file, so a change
    /// on disk reaches its editor even when the Project view never showed
    /// the folder.
    fn watch_open_files(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let dirs: Vec<PathBuf> = workspace
            .read(cx)
            .items(cx)
            .into_iter()
            .filter_map(|(_, item)| {
                let tab = FileTab::of(item.as_ref())?;
                Some(tab.read(cx).path().parent()?.to_owned())
            })
            .collect();
        let vfs = self.project.read(cx).vfs().clone();
        vfs.update(cx, |vfs, cx| {
            for dir in &dirs {
                vfs.load(dir, cx);
            }
        });
    }

    fn sync_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item(cx))
            .and_then(|item| FileTab::of(item.as_ref()))
            .map(|tab| tab.read(cx).editor().clone());
        let id = editor.as_ref().map(Entity::entity_id);
        if id == self.active.as_ref().map(|active| active.id) {
            return;
        }
        self.structure
            .update(cx, |view, cx| view.set_editor(editor.clone(), cx));
        self.problems
            .update(cx, |view, cx| view.set_editor(editor.clone(), cx));
        self.runs
            .update(cx, |runs, cx| runs.set_editor(editor.clone(), window, cx));
        self.debugger
            .update(cx, |debugger, cx| debugger.set_editor(editor.clone(), cx));
        if let Some(vcs) = &self.vcs {
            vcs.update(cx, |vcs, cx| vcs.set_active_editor(editor.clone(), cx));
        }
        self.active = editor.map(|editor| {
            let subscription = cx.subscribe(&editor, |this, _, event, cx| {
                if matches!(
                    event,
                    FileEditorEvent::CaretMoved { .. }
                        | FileEditorEvent::Loaded
                        | FileEditorEvent::Saved
                        | FileEditorEvent::DirtyChanged { .. }
                ) {
                    this.sync_status(cx);
                }
            });
            ActiveEditor {
                id: editor.entity_id(),
                read_only: is_read_only(editor.read(cx).path()),
                editor: editor.downgrade(),
                _subscription: subscription,
            }
        });
        self.sync_status(cx);
        if self.view.read(cx).always_select_opened() {
            self.reveal_active_file(cx);
        }
        let _ = window;
    }

    /// Writes the active editor's state into the stock status bar widgets.
    /// Only what changed is touched.
    fn sync_status(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let status = self.active.as_ref().and_then(|active| {
            let editor = active.editor.upgrade()?;
            let editor = editor.read(cx);
            Some(EditorStatus {
                caret: editor.caret(),
                separator: editor.line_separator(),
                read_only: active.read_only,
                tab_size: cx.ij_tokens().code_editor().tab_size(),
            })
        });
        if status == self.status {
            return;
        }
        let previous = std::mem::replace(&mut self.status, status.clone());
        let Some(status) = status else {
            return;
        };
        let status_bar = workspace.read(cx).status_bar().clone();
        let widget = |id: &str, cx: &Context<Self>| status_bar.read(cx).text_widget(id);
        if previous.as_ref().map(|previous| previous.caret) != Some(status.caret)
            && let Some(position) = widget(widget_ids::POSITION, cx)
        {
            let text = format!("{}:{}", status.caret.0, status.caret.1);
            position.update(cx, |widget, cx| widget.set_text(Some(text.into()), cx));
        }
        if previous.as_ref().map(|previous| previous.separator) != Some(status.separator)
            && let Some(separator) = widget(widget_ids::LINE_SEPARATOR, cx)
        {
            let label = status.separator.label();
            let escaped = status.separator.as_str().escape_default().to_string();
            separator.update(cx, |widget, cx| {
                widget.set_text(Some(label.into()), cx);
                widget.set_tooltip(Some(format!("Line Separator: {escaped}").into()), cx);
            });
        }
        if previous.as_ref().map(|previous| previous.tab_size) != Some(status.tab_size)
            && let Some(indent) = widget(widget_ids::INDENT, cx)
        {
            let text: SharedString = format!("{} spaces", status.tab_size).into();
            indent.update(cx, |widget, cx| {
                widget.set_tooltip(Some(format!("Indent: {text}").into()), cx);
                widget.set_text(Some(text), cx);
            });
        }
        if previous.as_ref().map(|previous| previous.read_only) != Some(status.read_only)
            && let Some(lock) = widget(widget_ids::READ_ONLY, cx)
        {
            let (icon, tooltip) = if status.read_only {
                (icons::general::LOCKED, "Make File Writable")
            } else {
                (icons::general::UNLOCKED, "Make File Read-Only")
            };
            lock.update(cx, |widget, cx| {
                widget.set_icon(Some(icon), cx);
                widget.set_tooltip(Some(tooltip.into()), cx);
            });
        }
    }

    /// Shows the background work in the status bar's progress slot: what
    /// the language servers of this project are doing and the downloads
    /// the host makes for plugins. The first operation, and how many more.
    /// Downloads come first: the slot's cancel button cancels the operation
    /// it names, and only a download can be cancelled.
    fn sync_progress(&mut self, cx: &mut Context<Self>) {
        let mut running: Vec<String> = Vec::new();
        let mut download = None;
        if let Some(plugins) = Intelicraft::plugins(cx) {
            for running_download in plugins.manager().read(cx).downloads() {
                if download.is_none() {
                    download = Some(CancellableDownload {
                        plugin_id: running_download.plugin_id().clone(),
                        id: running_download.id(),
                    });
                }
                running.push(download_text(running_download));
            }
        }
        if let Some(servers) = &self.servers {
            for (key, state) in servers.read(cx).progress() {
                if key.root() != self.root {
                    continue;
                }
                let mut text = state.title().to_string();
                if let Some(message) = state.message() {
                    text.push_str(": ");
                    text.push_str(message);
                }
                if let Some(percentage) = state.percentage() {
                    text.push_str(&format!(" {percentage}%"));
                }
                running.push(text);
            }
        }
        let text = running.first().map(|first| {
            let mut text = first.clone();
            if running.len() > 1 {
                text.push_str(&format!(" (+{} more)", running.len() - 1));
            }
            SharedString::from(text)
        });
        self.progress
            .update(cx, |widget, cx| widget.set(text, download, cx));
    }

    fn on_languages_event(
        &mut self,
        _: &Entity<LanguageServers>,
        event: &LanguageServersEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, notification) = match event {
            LanguageServersEvent::Unavailable {
                server_id,
                root,
                title,
                message,
                install,
            } => {
                if root != &self.root {
                    return;
                }
                let mut notification =
                    Notification::new(NotificationKind::Warning, title.clone(), message.clone());
                if let Some(tool) = install {
                    notification = notification.with_action(plugin_host::NotificationAction::new(
                        "Install",
                        crate::language_servers::install_action_id(tool),
                    ));
                }
                (format!("language-server-{server_id}"), notification)
            }
            LanguageServersEvent::ToolInstalled {
                root,
                title,
                message,
                success,
            } => {
                if root != &self.root {
                    return;
                }
                let kind = if *success {
                    NotificationKind::Information
                } else {
                    NotificationKind::Error
                };
                (
                    format!("tool-installed-{title}"),
                    Notification::new(kind, title.clone(), message.clone()),
                )
            }
        };
        let key = SharedString::from(key);
        let balloon = plugin_ui::plugin_balloon(key, &notification, cx);
        let record = plugin_ui::plugin_notification_record(&notification)
            .with_group(workspace::notification_group_ids::LANGUAGE_SERVERS);
        workspace::notify_with_balloon(window, record, balloon, cx);
    }

    fn schedule_placement_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.placement_file.clone() else {
            return;
        };
        let placement = WindowPlacement::of(window.window_bounds());
        self.placement_save = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(PLACEMENT_SAVE_DELAY).await;
            let saved = cx
                .background_spawn(async move { placement.save(&file) })
                .await;
            if let Err(error) = saved {
                log::warn!("cannot save the window placement: {error:#}");
            }
        }));
    }
}

/// Opens `path` in an editor tab of `workspace`, or activates the tab that
/// already shows it.
pub fn open_file(
    workspace: &Entity<Workspace>,
    path: &Path,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Entity<FileTab> {
    let existing = workspace
        .read(cx)
        .items(cx)
        .into_iter()
        .find_map(|(id, item)| {
            let tab = FileTab::of(item.as_ref())?;
            (tab.read(cx).path() == path).then_some((id, tab))
        });
    if let Some((id, tab)) = existing {
        workspace.update(cx, |workspace, cx| workspace.activate_tab(id, window, cx));
        return tab;
    }
    let item = FileTab::item(path, window, cx);
    let tab = FileTab::of(item.as_ref()).expect("FileTab::item builds a file tab");
    workspace.update(cx, |workspace, cx| workspace.open_item(item, window, cx));
    tab
}

/// Saves every modified file open in `workspace`. A failed save shows a
/// balloon in the file's window.
pub fn save_all(workspace: &Entity<Workspace>, cx: &mut gpui_kit::App) {
    save_all_task(workspace, cx).detach();
}

/// Saves every modified file of `workspace`; the task ends when all saves
/// have.
pub fn save_all_task(workspace: &Entity<Workspace>, cx: &mut gpui_kit::App) -> Task<()> {
    let mut paths = std::collections::HashSet::new();
    let editors: Vec<_> = workspace
        .read(cx)
        .items(cx)
        .into_iter()
        .filter_map(|(_, item)| FileTab::of(item.as_ref()))
        .filter(|tab| tab.read(cx).editor().read(cx).is_dirty())
        .filter(|tab| paths.insert(tab.read(cx).path().to_owned()))
        .map(|tab| tab.read(cx).editor().clone())
        .collect();
    // The editor reports a failure as `FileEditorEvent::SaveFailed`, which
    // its tab turns into a balloon.
    let saves: Vec<_> = editors
        .into_iter()
        .map(|editor| editor.update(cx, |editor, cx| editor.save(cx)))
        .collect();
    cx.spawn(async move |_| {
        for save in saves {
            save.await.ok();
        }
    })
}

fn is_read_only(path: Option<&Path>) -> bool {
    path.and_then(|path| std::fs::metadata(path).ok())
        .is_some_and(|metadata| metadata.permissions().readonly())
}

/// The Structure and Problems tool windows. Both draw their own header.
fn code_view_tool_windows(
    structure: &Entity<StructureView>,
    problems: &Entity<ProblemsView>,
    cx: &gpui_kit::App,
) -> Vec<ToolWindowDescriptor> {
    let structure_focus = structure.read(cx).focus_handle(cx);
    let problems_focus = problems.read(cx).focus_handle(cx);
    let structure = structure.clone();
    let problems = problems.clone();
    vec![
        ToolWindowDescriptor::new(
            STRUCTURE_TOOL_WINDOW,
            "Structure",
            icons::toolwindows::STRUCTURE,
            ToolWindowAnchor::Left,
            move |_, _| structure.clone().into(),
        )
        .own_header(true)
        .focus_target(structure_focus),
        ToolWindowDescriptor::new(
            PROBLEMS_TOOL_WINDOW,
            "Problems",
            icons::toolwindows::PROBLEMS,
            ToolWindowAnchor::Bottom,
            move |_, _| problems.clone().into(),
        )
        .own_header(true)
        .focus_target(problems_focus),
    ]
}

/// The Hierarchy tool window, on the right as in IntelliJ; it draws its
/// own header. IntelliJ registers it on the first hierarchy, so it has no
/// stripe button until it opens.
fn hierarchy_tool_window(
    hierarchy: &Entity<HierarchyView>,
    cx: &gpui_kit::App,
) -> ToolWindowDescriptor {
    let focus = hierarchy.read(cx).focus_handle(cx);
    let content = hierarchy.clone();
    ToolWindowDescriptor::new(
        HIERARCHY_TOOL_WINDOW,
        "Hierarchy",
        icons::toolwindows::HIERARCHY,
        ToolWindowAnchor::Right,
        move |_, _| content.clone().into(),
    )
    .own_header(true)
    .stripe_button(false)
    .focus_target(focus)
}

/// Before the Project view renames a file: every running language server
/// of the file that handles `workspace/willRenameFiles` is asked for the
/// edits that keep references working (imports, `mod` paths), applied as
/// one "Rename" undo group.
fn will_rename_files_hook(
    languages: Option<Entity<LanguageServers>>,
) -> impl Fn(PathBuf, PathBuf, &mut Window, &mut gpui_kit::App) -> Task<()> + 'static {
    move |from, to, window, cx| {
        let Some(languages) = languages.as_ref() else {
            return Task::ready(());
        };
        let manager = languages.read(cx).manager().read(cx);
        let services: Vec<SharedLanguageService> = manager
            .servers()
            .filter(|(key, _)| from.starts_with(key.root()))
            .filter_map(|(key, _)| manager.service(key))
            .map(|service| -> SharedLanguageService { service })
            .filter(|service| service.supports(Capability::WillRenameFiles))
            .collect();
        let (Ok(old_uri), Ok(new_uri)) = (lang_api::path_to_uri(&from), lang_api::path_to_uri(&to))
        else {
            return Task::ready(());
        };
        let rename = lang_api::lsp_types::FileRename {
            old_uri: old_uri.as_str().to_owned(),
            new_uri: new_uri.as_str().to_owned(),
        };
        let requests: Vec<_> = services
            .iter()
            .map(|service| service.will_rename_files(vec![rename.clone()]))
            .collect();
        window.spawn(cx, async move |cx| {
            for request in requests {
                let edit = match request.await {
                    Ok(Some(edit)) => edit,
                    Ok(None) => continue,
                    Err(error) => {
                        log::debug!("willRenameFiles failed: {error:#}");
                        continue;
                    }
                };
                let applied = cx
                    .update(|window, cx| editor::apply_workspace_edit(edit, "Rename", window, cx));
                if let Ok(applied) = applied
                    && let Err(error) = applied.await
                {
                    log::warn!("cannot update references before the rename: {error:#}");
                }
            }
        })
    }
}

/// How the Structure view finds the service answering document symbols
/// for an editor: the [`ServiceRegistry`] first (plugins, native engines),
/// then the language server this window attached the editor to.
fn symbol_service_lookup(
    languages: Option<Entity<LanguageServers>>,
    root: &Path,
) -> impl Fn(&FileEditor, &gpui_kit::App) -> Option<SharedLanguageService> + 'static {
    let root = root.to_path_buf();
    move |editor, cx| {
        let language = editor.language()?;
        let registered = ServiceRegistry::try_global(cx)
            .and_then(|registry| registry.best(language.id(), Capability::DocumentSymbols));
        if registered.is_some() {
            return registered;
        }
        let languages = languages.as_ref()?.read(cx);
        let server_id = languages.server_for(editor)?;
        let key = ServerKey::new(server_id, root.clone());
        let service = languages.manager().read(cx).service(&key)?;
        let service: SharedLanguageService = service;
        service
            .supports(Capability::DocumentSymbols)
            .then_some(service)
    }
}

/// The id of the Terminal tool window (`TerminalToolWindowFactory.TOOL_WINDOW_ID`).
pub const TERMINAL_TOOL_WINDOW: &str = "Terminal";

/// The Terminal tool window: its content draws the header, which holds the
/// terminal tabs.
fn terminal_tool_window(
    terminal: &Entity<TerminalToolWindow>,
    cx: &gpui_kit::App,
) -> ToolWindowDescriptor {
    let content = terminal.clone();
    ToolWindowDescriptor::new(
        TERMINAL_TOOL_WINDOW,
        "Terminal",
        // The terminal plugin's own icon (`TerminalIcons.OpenTerminal_13x13`
        // in the New UI: `expui/toolwindow/terminal`).
        icons::terminal::TERMINAL,
        ToolWindowAnchor::Bottom,
        move |_, _| content.clone().into(),
    )
    .own_header(true)
    .focus_target(terminal.focus_handle(cx))
}

/// The byte offset of 1-based `line` and `column` in the file at `path`,
/// clamped to the file; 0 when it cannot be read.
fn line_offset(path: &Path, line: u32, column: u32) -> usize {
    let Ok(text) = std::fs::read_to_string(path) else {
        return 0;
    };
    let mut offset = 0;
    for (ix, row) in text.split_inclusive('\n').enumerate() {
        if ix + 1 == line as usize {
            let row = row.trim_end_matches(['\n', '\r']);
            let column = row
                .char_indices()
                .nth(column.saturating_sub(1) as usize)
                .map_or(row.len(), |(byte, _)| byte);
            return offset + column;
        }
        offset += row.len();
    }
    offset
}

/// The tool windows whose features do not exist yet, so the stripes look
/// like IntelliJ's.
fn placeholder_tool_windows() -> Vec<ToolWindowDescriptor> {
    let placeholder = |id: &'static str, title: &'static str, icon, anchor, text: &'static str| {
        ToolWindowDescriptor::new(
            id,
            title,
            icon,
            anchor,
            PlaceholderToolWindow::factory(text),
        )
    };
    vec![
        placeholder(
            "Commit",
            "Commit",
            icons::toolwindows::COMMIT,
            ToolWindowAnchor::Left,
            "No changes",
        ),
        // Replaced by the real window once the run controller exists; this
        // keeps its stripe position.
        placeholder(
            "Services",
            "Services",
            icons::toolwindows::SERVICES,
            ToolWindowAnchor::Bottom,
            "No services configured.",
        ),
        placeholder(
            "Version Control",
            "Git",
            icons::toolwindows::VCS,
            ToolWindowAnchor::Bottom,
            "No changes",
        ),
        placeholder(
            "Notifications",
            "Notifications",
            icons::toolwindows::NOTIFICATIONS,
            ToolWindowAnchor::Right,
            "No notifications",
        ),
    ]
}

/// A plugin's download as the progress slot words it: the title the plugin
/// gave, then how far along it is.
pub(crate) fn download_text(download: &PluginDownload) -> String {
    const MB: f64 = 1024. * 1024.;
    let title = download.title();
    match (download.percentage(), download.received()) {
        (Some(percentage), _) => format!("{title} {percentage}%"),
        (None, 0) => title.to_string(),
        (None, received) => format!("{title} {:.1} MB", received as f64 / MB),
    }
}
