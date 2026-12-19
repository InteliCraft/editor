//! [`DebuggerController`]: the debugger of one project window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor::{
    BreakpointState, ExecutionPoint, FileEditor, FileEditorEvent, InlineValue, LoadState,
    ScrollType,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global,
    SharedString, Subscription, Task, WeakEntity, Window,
};
use ij_assets::{IconKey, icons};
use run::{RunConfiguration, RunController, RunEvent};
use workspace::{ToolWindowAnchor, ToolWindowDescriptor, Workspace};

use crate::DebugTarget;
use crate::breakpoints::BreakpointStore;
use crate::session::{DebugSession, DebugSessionEvent, SessionId};
use crate::view::DebugToolWindow;

/// The id of the Debug tool window (`ToolWindowId.DEBUG`); `Alt+5` opens
/// it.
pub const DEBUG_TOOL_WINDOW: &str = "Debug";

/// Opens a file in an editor tab of the window, or activates its tab, and
/// returns its editor. The app shell provides it.
pub type FileOpener = Rc<dyn Fn(&Path, &mut Window, &mut App) -> Option<Entity<FileEditor>>>;

/// What a [`DebuggerController`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DebuggerEvent {
    /// A session was added, removed or selected.
    SessionsChanged,
    /// A session's state, frames or variables changed.
    SessionChanged(SessionId),
    /// The breakpoints changed.
    BreakpointsChanged,
}

/// An editor the debugger draws into.
struct AdoptedEditor {
    editor: WeakEntity<FileEditor>,
    path: PathBuf,
    _subscription: Subscription,
}

struct SessionEntry {
    session: Entity<DebugSession>,
    _subscription: Subscription,
}

/// The controllers by window, so actions reach the one of their window.
#[derive(Default)]
struct Controllers(HashMap<AnyWindowHandle, WeakEntity<DebuggerController>>);

impl Global for Controllers {}

/// The debugger of one project window: its debug sessions, the project's
/// breakpoints, the Debug tool window, and the debugger's marks in the
/// editors.
///
/// - A session starts from a run configuration ([`Self::debug`], reached
///   through [`RunEvent::DebugRequested`]) or from any [`DebugTarget`]
///   ([`Self::start_session`]).
/// - Breakpoints follow the editors' gutters; every live session is sent
///   the files that changed.
/// - While the selected session is stopped, the editor of the selected
///   frame shows the execution point and the locals' values.
pub struct DebuggerController {
    workspace: WeakEntity<Workspace>,
    runs: Entity<RunController>,
    root: PathBuf,
    store: Entity<BreakpointStore>,
    sessions: Vec<SessionEntry>,
    selected: Option<SessionId>,
    next_id: u64,
    view: Entity<DebugToolWindow>,
    stripe_button: bool,
    editors: HashMap<EntityId, AdoptedEditor>,
    active_editor: Option<WeakEntity<FileEditor>>,
    opener: Option<FileOpener>,
    /// An editor that was still loading when the debugger stopped in it,
    /// and the row to show once it has loaded.
    pending_navigation: Option<(EntityId, usize, ScrollType)>,
    /// Where the breakpoints are saved, on every change.
    breakpoints_file: Option<PathBuf>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DebuggerEvent> for DebuggerController {}

impl DebuggerController {
    /// The debugger of `workspace`'s window, for the project at `root`,
    /// debugging the configurations of `runs`. Registers the Debug tool
    /// window.
    pub fn new(
        workspace: &Entity<Workspace>,
        runs: &Entity<RunController>,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::init(cx);
        let store = cx.new(|_| BreakpointStore::new());
        let controller = cx.weak_entity();
        let view = cx.new(|cx| DebugToolWindow::new(controller, window, cx));
        let weak = cx.weak_entity();
        cx.default_global::<Controllers>()
            .0
            .insert(window.window_handle(), weak);
        let predicate = crate::debuggable_predicate(cx);
        runs.update(cx, |runs, cx| runs.set_debuggable(predicate, cx));
        let subscriptions = vec![
            cx.subscribe_in(runs, window, |this, _, event: &RunEvent, window, cx| {
                if let RunEvent::DebugRequested(config) = event {
                    this.debug(config.clone(), window, cx);
                }
            }),
            cx.observe(&store, |this, _, cx| {
                this.save_breakpoints(cx);
                this.refresh_editors(cx);
                cx.emit(DebuggerEvent::BreakpointsChanged);
                cx.notify();
            }),
        ];
        let mut this = Self {
            workspace: workspace.downgrade(),
            runs: runs.clone(),
            root,
            store,
            sessions: Vec::new(),
            selected: None,
            next_id: 1,
            view,
            stripe_button: false,
            editors: HashMap::new(),
            active_editor: None,
            opener: None,
            pending_navigation: None,
            breakpoints_file: None,
            _subscriptions: subscriptions,
        };
        this.register_tool_window(window, cx);
        this
    }

    /// The debugger of `window`'s project, if it has one.
    pub fn for_window(window: &Window, cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Controllers>()?
            .0
            .get(&window.window_handle())?
            .upgrade()
    }

    fn register_tool_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let view = self.view.clone();
        let focus = self.view.read(cx).focus_handle().clone();
        // IntelliJ keeps Debug off the stripe until something was debugged.
        let descriptor = ToolWindowDescriptor::new(
            DEBUG_TOOL_WINDOW,
            "Debug",
            icons::toolwindows::DEBUG,
            ToolWindowAnchor::Bottom,
            move |_, _| view.clone().into(),
        )
        .own_header(true)
        .focus_target(focus)
        .stripe_button(self.stripe_button);
        workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(descriptor, window, cx)
        });
    }

    /// Opens the Debug tool window, putting its stripe button there for
    /// good the first time.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stripe_button {
            self.stripe_button = true;
            self.register_tool_window(window, cx);
        }
        if let Some(workspace) = self.workspace.upgrade() {
            let manager = workspace.read(cx).tool_windows().clone();
            manager.update(cx, |manager, cx| {
                manager.show(DEBUG_TOOL_WINDOW, window, cx)
            });
        }
        cx.notify();
    }

    fn is_tool_window_active(&self, window: &Window, cx: &App) -> bool {
        self.workspace.upgrade().is_some_and(|workspace| {
            workspace
                .read(cx)
                .tool_windows()
                .read(cx)
                .is_active(DEBUG_TOOL_WINDOW, window, cx)
        })
    }

    /// The Run controller whose configurations this debugger debugs.
    pub fn run_controller(&self) -> &Entity<RunController> {
        &self.runs
    }

    /// `Debug` (Shift+F9): debugs the selected run configuration, as the
    /// Debug tool window's empty state offers. False when there is none or
    /// it cannot be debugged.
    pub fn debug_selected(&mut self, cx: &mut Context<Self>) -> bool {
        self.runs.update(cx, |runs, cx| runs.debug_selected(cx))
    }

    /// The project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The Debug tool window's content.
    pub fn view(&self) -> &Entity<DebugToolWindow> {
        &self.view
    }

    /// Sets how the debugger opens the file it stopped in.
    pub fn set_file_opener(&mut self, opener: FileOpener) {
        self.opener = Some(opener);
    }

    // Sessions.

    /// The sessions, in tab order.
    pub fn sessions(&self) -> impl Iterator<Item = &Entity<DebugSession>> {
        self.sessions.iter().map(|entry| &entry.session)
    }

    /// The session with `id`.
    pub fn session(&self, id: SessionId, cx: &App) -> Option<&Entity<DebugSession>> {
        self.sessions().find(|session| session.read(cx).id() == id)
    }

    /// The selected tab's session.
    pub fn selected_session(&self, cx: &App) -> Option<&Entity<DebugSession>> {
        self.session(self.selected?, cx)
    }

    /// The selected tab.
    pub fn selected(&self) -> Option<SessionId> {
        self.selected
    }

    /// Selects a tab.
    pub fn select_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if self.selected != Some(id) && self.session(id, cx).is_some() {
            self.selected = Some(id);
            self.refresh_editors(cx);
            cx.emit(DebuggerEvent::SessionsChanged);
            cx.notify();
        }
    }

    /// How many sessions are alive.
    pub fn live_count(&self, cx: &App) -> usize {
        self.sessions()
            .filter(|session| session.read(cx).is_live())
            .count()
    }

    /// Whether any session is suspended: the Run widget shows Resume.
    pub fn any_paused(&self, cx: &App) -> bool {
        self.sessions().any(|session| session.read(cx).is_stopped())
    }

    /// Debugs a run configuration: a launcher builds its [`DebugTarget`]
    /// and the session opens in the Debug tool window. `None` when no
    /// launcher debugs this kind of configuration.
    pub fn debug(
        &mut self,
        config: RunConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SessionId> {
        let target = crate::launch(&config, &self.root, cx)?;
        let name = SharedString::from(config.name.clone());
        let icon = config.icon();
        Some(self.start_session(name, icon, Some(config), target, window, cx))
    }

    /// Opens a session for `target` in a tab called `name`. A tab of the
    /// same name is replaced, ending what it debugs.
    pub fn start_session(
        &mut self,
        name: SharedString,
        icon: IconKey,
        configuration: Option<RunConfiguration>,
        target: Task<anyhow::Result<DebugTarget>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SessionId {
        let id = SessionId(self.next_id);
        self.next_id += 1;
        let (adapters, locator) = crate::registry_snapshot(cx);
        let store = self.store.clone();
        let session_name = name.clone();
        let session = cx.new(|cx| {
            DebugSession::start(
                id,
                session_name,
                icon,
                configuration,
                target,
                adapters,
                locator,
                store,
                window,
                cx,
            )
        });
        let subscription = cx.subscribe_in(&session, window, Self::on_session_event);
        let entry = SessionEntry {
            session,
            _subscription: subscription,
        };
        match self
            .sessions
            .iter()
            .position(|entry| entry.session.read(cx).name() == &name)
        {
            Some(ix) => {
                let old = std::mem::replace(&mut self.sessions[ix], entry);
                old.session.update(cx, |session, cx| session.stop(cx));
            }
            None => self.sessions.push(entry),
        }
        self.selected = Some(id);
        self.sessions_changed(cx);
        self.show(window, cx);
        id
    }

    fn sessions_changed(&mut self, cx: &mut Context<Self>) {
        let (live, paused) = (self.live_count(cx), self.any_paused(cx));
        self.runs
            .update(cx, |runs, cx| runs.set_debug_sessions(live, paused, cx));
        self.refresh_editors(cx);
        cx.emit(DebuggerEvent::SessionsChanged);
        cx.notify();
    }

    fn on_session_event(
        &mut self,
        session: &Entity<DebugSession>,
        event: &DebugSessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = session.read(cx).id();
        match event {
            DebugSessionEvent::StateChanged => {
                let (live, paused) = (self.live_count(cx), self.any_paused(cx));
                self.runs
                    .update(cx, |runs, cx| runs.set_debug_sessions(live, paused, cx));
                if session.read(cx).is_stopped() {
                    // A stop brings its session and the tool window up.
                    self.selected = Some(id);
                    self.show(window, cx);
                }
                self.refresh_editors(cx);
            }
            DebugSessionEvent::FramesChanged => {
                if self.selected == Some(id) && session.read(cx).frames_loaded() {
                    self.show_execution_point(window, cx);
                }
                self.refresh_editors(cx);
            }
            DebugSessionEvent::VariablesChanged | DebugSessionEvent::BreakpointsVerified => {
                self.refresh_editors(cx);
            }
            _ => {}
        }
        cx.emit(DebuggerEvent::SessionChanged(id));
        cx.notify();
    }

    /// Closes a tab, ending its session.
    pub fn close_session(&mut self, id: SessionId, cx: &mut Context<Self>) {
        let Some(ix) = self
            .sessions
            .iter()
            .position(|entry| entry.session.read(cx).id() == id)
        else {
            return;
        };
        let entry = self.sessions.remove(ix);
        entry.session.update(cx, |session, cx| session.stop(cx));
        if self.selected == Some(id) {
            self.selected = self
                .sessions
                .get(ix.min(self.sessions.len().saturating_sub(1)))
                .map(|entry| entry.session.read(cx).id());
        }
        self.sessions_changed(cx);
    }

    /// Stops a session.
    pub fn stop(&mut self, id: SessionId, cx: &mut Context<Self>) {
        if let Some(session) = self.session(id, cx).cloned() {
            session.update(cx, |session, cx| session.stop(cx));
        }
    }

    /// Debugs a tab's configuration again, in its tab.
    pub fn rerun(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let config = self
            .session(id, cx)
            .and_then(|session| session.read(cx).configuration().cloned());
        if let Some(config) = config {
            self.debug(config, window, cx);
        }
    }

    fn update_selected(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DebugSession, &mut Context<DebugSession>),
    ) {
        if let Some(session) = self.selected_session(cx).cloned() {
            session.update(cx, f);
        }
    }

    // The action handlers.

    /// `Resume` (F9).
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.update_selected(cx, |session, cx| session.resume(cx));
    }

    /// `Pause`.
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.update_selected(cx, |session, cx| session.pause(cx));
    }

    /// `StepOver` (F8).
    pub fn step_over(&mut self, cx: &mut Context<Self>) {
        self.update_selected(cx, |session, cx| session.step_over(cx));
    }

    /// `StepInto` (F7) and `ForceStepInto`.
    pub fn step_into(&mut self, cx: &mut Context<Self>) {
        self.update_selected(cx, |session, cx| session.step_into(cx));
    }

    /// `StepOut` (Shift+F8).
    pub fn step_out(&mut self, cx: &mut Context<Self>) {
        self.update_selected(cx, |session, cx| session.step_out(cx));
    }

    /// The active editor's file and the zero-based row of its caret.
    fn caret_location(&self, cx: &App) -> Option<(Entity<FileEditor>, PathBuf, usize)> {
        let editor = self.active_editor.as_ref()?.upgrade()?;
        let (path, row) = {
            let editor = editor.read(cx);
            (
                editor.path()?.to_path_buf(),
                editor.caret().0.saturating_sub(1),
            )
        };
        Some((editor, path, row))
    }

    /// `RunToCursor` (Alt+F9): resumes until the caret's line.
    pub fn run_to_cursor(&mut self, cx: &mut Context<Self>) {
        let Some((_, path, row)) = self.caret_location(cx) else {
            return;
        };
        self.update_selected(cx, |session, cx| session.run_to(path, row as u32 + 1, cx));
    }

    /// `ToggleLineBreakpoint` (Ctrl+F8): on the caret's line.
    pub fn toggle_breakpoint_at_caret(&mut self, cx: &mut Context<Self>) {
        if let Some((editor, _, row)) = self.caret_location(cx) {
            editor.update(cx, |editor, cx| editor.toggle_breakpoint(row, cx));
        }
    }

    /// `XDebugger.MuteBreakpoints`.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let muted = !self.store.read(cx).is_muted();
        self.update_breakpoints(cx, |store| store.set_muted(muted));
    }

    /// `XDebugger.SetValue` (F2): edits the selected variable's value.
    pub fn set_value_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view
            .update(cx, |view, cx| view.start_set_value(window, cx));
    }

    /// `Stop` (Ctrl+F2), when it is the debugger's: the selected session
    /// while the Debug tool window has focus, or the selected live session
    /// when no run is alive. Returns whether it stopped one.
    pub fn stop_action(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let runs_alive = self.runs.read(cx).running_count() > 0;
        if !self.is_tool_window_active(window, cx) && runs_alive {
            return false;
        }
        let live = self
            .selected_session(cx)
            .filter(|session| session.read(cx).is_live())
            .or_else(|| self.sessions().find(|session| session.read(cx).is_live()))
            .cloned();
        match live {
            Some(session) => {
                session.update(cx, |session, cx| session.stop(cx));
                true
            }
            None => false,
        }
    }

    /// `Rerun` (Ctrl+F5), when the Debug tool window has focus: debugs the
    /// selected tab's configuration again. Returns whether it did.
    pub fn rerun_action(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_tool_window_active(window, cx) {
            return false;
        }
        match self.selected {
            Some(id) => {
                self.rerun(id, window, cx);
                true
            }
            None => false,
        }
    }

    // Breakpoints.

    /// Loads the project's breakpoints from `file` and saves them there on
    /// every change from now on. Paths in the file are relative to the
    /// project root.
    pub fn set_breakpoints_file(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        let loaded = match BreakpointStore::load(&file, &self.root) {
            Ok(loaded) => loaded,
            Err(error) => {
                log::warn!("could not load the breakpoints: {error:#}");
                BreakpointStore::new()
            }
        };
        // Set before the change notifies, which saves what was loaded.
        self.breakpoints_file = Some(file);
        self.store.update(cx, |store, cx| {
            if *store != loaded {
                *store = loaded;
                cx.notify();
            }
        });
    }

    fn save_breakpoints(&self, cx: &App) {
        if let Some(file) = &self.breakpoints_file
            && let Err(error) = self.store.read(cx).save(file, &self.root)
        {
            log::warn!("could not save the breakpoints: {error:#}");
        }
    }

    /// The project's breakpoints.
    pub fn breakpoints(&self) -> &Entity<BreakpointStore> {
        &self.store
    }

    /// Changes the breakpoints; `change` returns whether it changed
    /// anything.
    pub fn update_breakpoints(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut BreakpointStore) -> bool,
    ) {
        self.store.update(cx, |store, cx| {
            if change(store) {
                cx.notify();
            }
        });
    }

    /// Removes one breakpoint, from its editor's gutter too.
    pub fn remove_breakpoint(&mut self, path: &Path, line: u32, cx: &mut Context<Self>) {
        let row = line.saturating_sub(1) as usize;
        let editor = self
            .editors
            .values()
            .filter(|adopted| adopted.path == path)
            .filter_map(|adopted| adopted.editor.upgrade())
            .find(|editor| editor.read(cx).breakpoint_rows(cx).contains(&row));
        match editor {
            // The editor reports the change, which updates the store.
            Some(editor) => editor.update(cx, |editor, cx| editor.toggle_breakpoint(row, cx)),
            None => self.update_breakpoints(cx, |store| store.remove(path, line)),
        }
    }

    // Editors.

    /// Follows the active editor: its breakpoints feed the store, and it
    /// shows the debugger's marks.
    pub fn set_editor(&mut self, editor: Option<Entity<FileEditor>>, cx: &mut Context<Self>) {
        self.active_editor = editor.as_ref().map(Entity::downgrade);
        if let Some(editor) = editor {
            self.adopt(&editor, cx);
        }
    }

    fn adopt(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        self.editors
            .retain(|_, adopted| adopted.editor.upgrade().is_some());
        let id = editor.entity_id();
        if self.editors.contains_key(&id) {
            return;
        }
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let subscription = cx.subscribe(editor, |this, editor, event, cx| match event {
            FileEditorEvent::BreakpointsChanged => this.on_breakpoints_changed(&editor, cx),
            FileEditorEvent::Loaded => this.on_editor_loaded(&editor, cx),
            _ => {}
        });
        self.editors.insert(
            id,
            AdoptedEditor {
                editor: editor.downgrade(),
                path,
                _subscription: subscription,
            },
        );
        self.on_editor_loaded(editor, cx);
    }

    /// The editor's gutter changed: the store takes its lines.
    fn on_breakpoints_changed(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let lines: Vec<u32> = editor
            .read(cx)
            .breakpoint_rows(cx)
            .into_iter()
            .map(|row| row as u32 + 1)
            .collect();
        self.update_breakpoints(cx, |store| store.set_lines(&path, lines));
        self.refresh_editor(editor, cx);
    }

    /// A loaded editor gets the breakpoints the store has for its file
    /// (set while it was closed, or in another tab of the file), the
    /// debugger's marks, and a navigation that waited for it.
    fn on_editor_loaded(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        if editor.read(cx).load_state() != &LoadState::Loaded {
            return;
        }
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let wanted: Vec<usize> = self
            .store
            .read(cx)
            .in_file(&path)
            .iter()
            .map(|breakpoint| breakpoint.line().saturating_sub(1) as usize)
            .collect();
        let present = editor.read(cx).breakpoint_rows(cx);
        let missing: Vec<usize> = wanted
            .into_iter()
            .filter(|row| !present.contains(row))
            .collect();
        if !missing.is_empty() {
            editor.update(cx, |editor, cx| {
                for row in missing {
                    editor.toggle_breakpoint(row, cx);
                }
            });
        }
        self.refresh_editor(editor, cx);
        if let Some((id, row, scroll)) = self.pending_navigation
            && id == editor.entity_id()
        {
            self.pending_navigation = None;
            editor.update(cx, |editor, cx| {
                let offset = editor.row_start_offset(row, cx);
                editor.navigate_with(offset, scroll, cx);
            });
        }
    }

    /// Opens the selected frame's file and scrolls to its line.
    fn show_execution_point(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, line, top_frame)) = self
            .selected_session(cx)
            .and_then(|session| session.read(cx).execution_point())
        else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let Some(opener) = self.opener.clone() else {
            return;
        };
        let Some(editor) = opener(&path, window, cx) else {
            return;
        };
        self.adopt(&editor, cx);
        let row = line.saturating_sub(1) as usize;
        // The top frame's line only needs to be in view; another frame's is
        // centered (`ExecutionPointHighlighter`).
        let scroll = if top_frame {
            ScrollType::MakeVisible
        } else {
            ScrollType::Center
        };
        if editor.read(cx).load_state() == &LoadState::Loaded {
            editor.update(cx, |editor, cx| {
                let offset = editor.row_start_offset(row, cx);
                editor.navigate_with(offset, scroll, cx);
            });
        } else {
            self.pending_navigation = Some((editor.entity_id(), row, scroll));
        }
    }

    fn refresh_editors(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<Entity<FileEditor>> = self
            .editors
            .values()
            .filter_map(|adopted| adopted.editor.upgrade())
            .collect();
        for editor in editors {
            self.refresh_editor(&editor, cx);
        }
    }

    /// Writes the debugger's marks into one editor: breakpoint states, the
    /// execution point and the inline values.
    fn refresh_editor(&mut self, editor: &Entity<FileEditor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let session = self.selected_session(cx).map(|session| session.read(cx));
        let store = self.store.read(cx);
        let muted = store.is_muted();
        let states: Vec<(usize, BreakpointState)> = store
            .in_file(&path)
            .iter()
            .map(|breakpoint| {
                let verified =
                    session.and_then(|s| s.breakpoint_verified(&path, breakpoint.line()));
                let state = match (muted, breakpoint.is_enabled(), verified) {
                    (true, false, _) => BreakpointState::MutedDisabled,
                    (true, true, _) => BreakpointState::Muted,
                    (false, false, _) => BreakpointState::Disabled,
                    (false, true, Some(true)) => BreakpointState::Verified,
                    (false, true, Some(false)) => BreakpointState::Unverified,
                    (false, true, None) => BreakpointState::Set,
                };
                (breakpoint.line().saturating_sub(1) as usize, state)
            })
            .collect();
        let execution = session
            .and_then(|session| session.execution_point())
            .filter(|(file, _, _)| file == &path)
            .map(|(_, line, top)| {
                let row = line.saturating_sub(1) as usize;
                if top {
                    ExecutionPoint::new(row)
                } else {
                    ExecutionPoint::not_top_frame(row)
                }
            });
        let inline = match (execution.filter(ExecutionPoint::is_top_frame), session) {
            (Some(execution), Some(session)) => {
                let locals = session.locals();
                let text = editor.read(cx).editor_state().read(cx).text().to_string();
                inline_values(&text, execution.row(), &locals)
            }
            _ => Vec::new(),
        };
        editor.update(cx, |editor, cx| {
            editor.set_breakpoint_states(states, cx);
            editor.set_execution_point(execution, cx);
            editor.set_inline_values(inline, cx);
        });
    }
}

/// The longest value shown inline; IntelliJ cuts long renderings too
/// (`XDebuggerInlayUtil`: values are shortened to fit the line).
const INLINE_VALUE_LIMIT: usize = 60;

/// Where the locals' values are shown: after each line of the enclosing
/// function, down to the execution line, that mentions the variable.
///
/// The function's first line is found by indentation: the nearest line
/// above that is indented less than everything between it and the
/// execution line, walking out until the indentation is zero.
pub(crate) fn inline_values(
    text: &str,
    execution_row: usize,
    locals: &[(SharedString, SharedString, bool)],
) -> Vec<InlineValue> {
    let lines: Vec<&str> = text.lines().collect();
    if locals.is_empty() || execution_row >= lines.len() {
        return Vec::new();
    }
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut start = execution_row;
    let mut depth = indent(lines[execution_row]);
    for row in (0..execution_row).rev() {
        let line = lines[row];
        if line.trim().is_empty() {
            continue;
        }
        if indent(line) < depth {
            depth = indent(line);
            start = row;
            if depth == 0 {
                break;
            }
        }
    }
    let mut values = Vec::new();
    for (row, line) in lines.iter().enumerate().take(execution_row + 1).skip(start) {
        for (name, value, changed) in locals {
            if mentions(line, name) {
                let mut value = value.to_string();
                if value.chars().count() > INLINE_VALUE_LIMIT {
                    value = value.chars().take(INLINE_VALUE_LIMIT).collect::<String>() + "…";
                }
                values.push(InlineValue::new(row, name.clone(), value).modified(*changed));
            }
        }
    }
    values
}

/// Whether `line` has `name` as a whole identifier, outside a comment.
fn mentions(line: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let code = line.split("//").next().unwrap_or(line);
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(name).any(|(start, _)| {
        let before = code[..start].chars().next_back();
        let after = code[start + name.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(name: &str, value: &str, changed: bool) -> (SharedString, SharedString, bool) {
        (name.to_owned().into(), value.to_owned().into(), changed)
    }

    #[test]
    fn inline_values_follow_the_function_down_to_the_execution_line() {
        let text = "fn other() {\n    let items = 0;\n}\n\nfn main() {\n    let items = vec![1, 2, 3];\n    let count = items.len(); // count them\n    // items again\n    println!(\"{count}\");\n    let later = items;\n}\n";
        let locals = [
            local("items", "(3) vec![1, 2, 3]", false),
            local("count", "3", true),
        ];
        let values = inline_values(text, 8, &locals);
        let shown: Vec<(usize, String, bool)> = values
            .iter()
            .map(|value| (value.row(), value.text(), value.is_modified()))
            .collect();
        assert_eq!(
            shown,
            [
                (5, "items: (3) vec![1, 2, 3]".to_owned(), false),
                (6, "items: (3) vec![1, 2, 3]".to_owned(), false),
                (6, "count: 3".to_owned(), true),
                (8, "count: 3".to_owned(), true),
            ]
        );
        // Nothing of the other function, of comments, or below the line.
        assert!(
            values
                .iter()
                .all(|value| value.row() >= 5 && value.row() <= 8)
        );
    }

    #[test]
    fn identifiers_match_whole_words_only() {
        assert!(mentions("let total = count + 1;", "count"));
        assert!(!mentions("let recount = 1;", "count"));
        assert!(!mentions("let count_all = 1;", "count"));
        assert!(!mentions("// count", "count"));
        assert!(mentions("f(count)", "count"));
    }

    #[test]
    fn long_values_are_cut() {
        let long = "x".repeat(200);
        let values = inline_values(
            "fn f() {\n    let s = 1;\n}\n",
            1,
            &[local("s", &long, false)],
        );
        assert_eq!(
            values[0].text().chars().count(),
            "s: ".len() + INLINE_VALUE_LIMIT + 1
        );
    }
}
