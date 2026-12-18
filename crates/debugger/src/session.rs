//! [`DebugSession`]: one debugged program.
//!
//! The session owns the adapter connections (the first one, and the child
//! sessions an adapter such as js-debug starts with `startDebugging`),
//! keeps them configured with the project's breakpoints, and holds what
//! the Debug tool window shows while the program is stopped: threads,
//! frames and the variables tree, each loaded when it is first needed and
//! dropped at the next resume.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dap::types::{
    ConfigurationDone, Continue, ContinueArguments, Evaluate, EvaluateArguments, EvaluateResponse,
    Event, Next, OutputEvent, Pause, PauseArguments, Scope, Scopes, ScopesArguments,
    SetBreakpoints, SetBreakpointsArguments, SetExceptionBreakpoints,
    SetExceptionBreakpointsArguments, SetVariable, SetVariableArguments, Source, StackFrame,
    StackTrace, StackTraceArguments, StepArguments, StepIn, StepOut, StoppedEvent, Terminate,
    TerminateArguments, Thread, Threads, Variable, Variables, VariablesArguments,
};
use dap::{AdapterRegistry, SessionEvent, Spawner, StartError, ToolLocator};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, Task, Window,
};
use ij_assets::IconKey;
use run::RunConfiguration;
use smol::channel::Receiver;
use terminal::ConsoleView;

use crate::DebugTarget;
use crate::breakpoints::{BreakpointStore, BreakpointSync};

/// A tab of the Debug tool window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub(crate) u64);

/// Where a session is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionState {
    /// Building or connecting; the text says which.
    Starting(SharedString),
    /// The program runs.
    Running,
    /// The program is stopped at a breakpoint, after a step, or paused.
    Stopped,
    /// The program ended, with its exit code when the adapter reported it.
    Terminated(Option<i64>),
    /// The session could not start.
    Failed(SharedString),
}

/// What a [`DebugSession`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DebugSessionEvent {
    /// [`DebugSession::state`] changed.
    StateChanged,
    /// The frames, the selected frame or the selected thread changed.
    FramesChanged,
    /// The variables tree changed.
    VariablesChanged,
    /// The console received output.
    Output,
    /// The adapter confirmed or refused breakpoints.
    BreakpointsVerified,
}

/// A node of the variables tree, by the names from a root down. Watches
/// and scope groups have prefixed names so they cannot collide with
/// variables.
pub type NodePath = Vec<SharedString>;

/// What a [`VariableNode`] stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NodeKind {
    /// A variable or a child of one.
    Variable,
    /// A scope other than the locals: Static, Global, Registers.
    Scope,
    /// A watch expression and its value.
    Watch,
    /// A watch that could not be evaluated; the value is the error.
    WatchError,
}

/// The children of a [`VariableNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Children {
    NotLoaded,
    Loading,
    Loaded(Vec<VariableNode>),
}

/// One row of the variables tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableNode {
    key: SharedString,
    name: SharedString,
    value: SharedString,
    type_name: Option<SharedString>,
    kind: NodeKind,
    /// The adapter's handle for the children; 0 when there are none.
    reference: i64,
    /// The handle of the container this variable is in, for `setVariable`.
    container: i64,
    evaluate_name: Option<String>,
    changed: bool,
    children: Children,
}

impl VariableNode {
    fn variable(variable: Variable, container: i64) -> Self {
        Self {
            key: variable.name.clone().into(),
            name: variable.name.into(),
            value: variable.value.into(),
            type_name: variable.type_name.map(Into::into),
            kind: NodeKind::Variable,
            reference: variable.variables_reference,
            container,
            evaluate_name: variable.evaluate_name,
            changed: false,
            children: Children::NotLoaded,
        }
    }

    fn scope(scope: &Scope) -> Self {
        Self {
            key: format!("scope:{}", scope.name).into(),
            name: scope.name.clone().into(),
            value: SharedString::default(),
            type_name: None,
            kind: NodeKind::Scope,
            reference: scope.variables_reference,
            container: 0,
            evaluate_name: None,
            changed: false,
            children: Children::NotLoaded,
        }
    }

    fn watch(expression: &str, result: Result<EvaluateResponse, String>) -> Self {
        let (value, type_name, reference, kind) = match result {
            Ok(response) => (
                response.result,
                response.type_name,
                response.variables_reference,
                NodeKind::Watch,
            ),
            Err(error) => (error, None, 0, NodeKind::WatchError),
        };
        Self {
            key: watch_key(expression),
            name: expression.to_owned().into(),
            value: value.into(),
            type_name: type_name.map(Into::into),
            kind,
            reference,
            container: 0,
            evaluate_name: Some(expression.to_owned()),
            changed: false,
            children: Children::NotLoaded,
        }
    }

    /// The name shown: the variable's, the scope's, or the watch
    /// expression.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The value as the adapter renders it.
    pub fn value(&self) -> &SharedString {
        &self.value
    }

    /// The value's type.
    pub fn type_name(&self) -> Option<&SharedString> {
        self.type_name.as_ref()
    }

    /// What the node stands for.
    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    /// Whether it can be expanded.
    pub fn has_children(&self) -> bool {
        self.reference != 0
    }

    /// Whether its children are being fetched.
    pub fn is_loading(&self) -> bool {
        self.children == Children::Loading
    }

    /// Whether the value differs from the one at the previous stop.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// The loaded children; empty until they are.
    pub fn children(&self) -> &[VariableNode] {
        match &self.children {
            Children::Loaded(children) => children,
            _ => &[],
        }
    }

    /// The expression that evaluates to this value, when the adapter gave
    /// one: what Add to Watches and Copy use.
    pub fn evaluate_name(&self) -> Option<&str> {
        self.evaluate_name.as_deref()
    }
}

fn watch_key(expression: &str) -> SharedString {
    format!("watch:{expression}").into()
}

/// A visible row of the variables tree, flattened for a list.
#[derive(Clone, Debug)]
pub struct VariableRow<'a> {
    /// The node's path.
    pub path: NodePath,
    /// Nesting depth; 0 is a root.
    pub depth: usize,
    /// Whether its children are shown.
    pub expanded: bool,
    /// The node.
    pub node: &'a VariableNode,
}

/// One adapter connection of a session.
struct Connection {
    id: usize,
    session: dap::Session,
    sync: BreakpointSync,
    /// `initialized` arrived and the breakpoints were sent.
    configured: bool,
    terminated: bool,
    /// A thread to pause when none is stopped.
    last_thread: Option<i64>,
    _pump: Task<()>,
}

/// What is known about the current stop.
struct Stop {
    connection: usize,
    serial: u64,
    reason: SharedString,
    threads: Vec<Thread>,
    /// The thread whose frames are shown.
    thread: i64,
    frames: Vec<StackFrame>,
    frames_loaded: bool,
    selected_frame: usize,
    roots: Vec<VariableNode>,
    variables_loaded: bool,
}

/// One debugged program: its state, its console, and while it is stopped
/// its threads, frames and variables.
///
/// Created by [`DebuggerController`](crate::DebuggerController); the Debug
/// tool window draws it and sends it the stepping commands.
pub struct DebugSession {
    id: SessionId,
    name: SharedString,
    icon: IconKey,
    configuration: Option<RunConfiguration>,
    state: SessionState,
    /// The adapter is not installed: the tool to install.
    not_installed: Option<(SharedString, SharedString)>,
    store: Entity<BreakpointStore>,
    console: Entity<ConsoleView>,
    connections: Vec<Connection>,
    next_connection: usize,
    stop: Option<Stop>,
    stop_serial: u64,
    expanded: HashSet<NodePath>,
    /// The values at the previous stop, to mark the changed ones.
    previous_values: HashMap<NodePath, SharedString>,
    watches: Vec<String>,
    /// Whether the adapter placed the breakpoint, by file and line.
    verified: HashMap<(PathBuf, u32), bool>,
    /// The temporary breakpoint of Run to Cursor.
    run_to: Option<(PathBuf, u32)>,
    exit_code: Option<i64>,
    finished: bool,
    spawner: Spawner,
    _start: Option<Task<()>>,
    _store: Subscription,
}

impl EventEmitter<DebugSessionEvent> for DebugSession {}

/// How long a session whose root connection ended waits for its child
/// sessions to report the exit code before it finishes anyway.
const CHILD_EXIT_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

impl DebugSession {
    /// A session that debugs what `target` resolves to (after a build,
    /// say), with an adapter from `adapters` found by `locator`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        id: SessionId,
        name: SharedString,
        icon: IconKey,
        configuration: Option<RunConfiguration>,
        target: Task<anyhow::Result<DebugTarget>>,
        adapters: AdapterRegistry,
        locator: ToolLocator,
        store: Entity<BreakpointStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let console = cx.new(|cx| ConsoleView::new(window, cx));
        let executor = cx.background_executor().clone();
        let spawner: Spawner = Arc::new(move |future| executor.spawn(future).detach());
        let subscription = cx.observe(&store, |this, _, cx| this.sync_breakpoints(cx));
        let start_spawner = spawner.clone();
        let start = cx.spawn(async move |this, cx| {
            let target = match target.await {
                Ok(target) => target,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.fail(format!("{error:#}"), cx));
                    return;
                }
            };
            let Some(adapter) = adapters.get(target.adapter()).cloned() else {
                let message = format!("No debug adapter is registered as '{}'", target.adapter());
                let _ = this.update(cx, |this, cx| this.fail(message, cx));
                return;
            };
            let alive = this.update(cx, |this, cx| {
                if let Some(log) = target.log_text() {
                    this.console
                        .update(cx, |console, cx| console.print_system(log, cx));
                }
                this.set_state(
                    SessionState::Starting("Connecting to the debugger…".into()),
                    cx,
                );
            });
            if alive.is_err() {
                return;
            }
            let started = cx
                .background_spawn({
                    let adapter = adapter.clone();
                    async move { adapter.start(&locator, start_spawner).await }
                })
                .await;
            let (session, events) = match started {
                Ok(started) => started,
                Err(StartError::NotInstalled { adapter, tool }) => {
                    let _ = this.update(cx, |this, cx| {
                        this.not_installed = Some((adapter.clone().into(), tool.clone().into()));
                        this.fail(
                            format!(
                                "Debugger is not configured: {adapter} is not installed.\n\
                                 Run `cargo xtask setup-tools {tool}`."
                            ),
                            cx,
                        );
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.fail(error.to_string(), cx));
                    return;
                }
            };
            let spec = target.spec().clone();
            let arguments = adapter.launch_arguments(&spec);
            let launched = session.launch(spec.request, arguments);
            let alive = this.update(cx, |this, cx| {
                let header = std::iter::once(spec.program.to_string_lossy().into_owned())
                    .chain(spec.args.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" ");
                this.console.update(cx, |console, cx| {
                    console.print_system(&format!("{header}\n"), cx)
                });
                this.add_connection(session, events, cx);
            });
            if alive.is_err() {
                return;
            }
            if let Err(error) = launched.await
                && error != dap::DapError::ConnectionClosed
            {
                let _ = this.update(cx, |this, cx| {
                    if !this.finished {
                        this.fail(error.to_string(), cx);
                    }
                });
            }
        });
        Self {
            id,
            name,
            icon,
            configuration,
            state: SessionState::Starting("Building…".into()),
            not_installed: None,
            store,
            console,
            connections: Vec::new(),
            next_connection: 0,
            stop: None,
            stop_serial: 0,
            expanded: HashSet::new(),
            previous_values: HashMap::new(),
            watches: Vec::new(),
            verified: HashMap::new(),
            run_to: None,
            exit_code: None,
            finished: false,
            spawner,
            _start: Some(start),
            _store: subscription,
        }
    }

    // What the session is.

    /// The tab's id.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// The tab's name: the run configuration's.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The tab's icon.
    pub fn icon(&self) -> IconKey {
        self.icon
    }

    /// The run configuration being debugged, for Rerun.
    pub fn configuration(&self) -> Option<&RunConfiguration> {
        self.configuration.as_ref()
    }

    /// Where the session is.
    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Whether the session has not ended.
    pub fn is_live(&self) -> bool {
        !matches!(
            self.state,
            SessionState::Terminated(_) | SessionState::Failed(_)
        )
    }

    /// Whether the program is stopped.
    pub fn is_stopped(&self) -> bool {
        self.state == SessionState::Stopped
    }

    /// Whether the program runs.
    pub fn is_running(&self) -> bool {
        self.state == SessionState::Running
    }

    /// The adapter and the tool to install, when the session failed
    /// because the adapter is not installed.
    pub fn not_installed(&self) -> Option<(&SharedString, &SharedString)> {
        self.not_installed.as_ref().map(|(a, t)| (a, t))
    }

    /// The console: the program's output and the debugger's messages.
    pub fn console(&self) -> &Entity<ConsoleView> {
        &self.console
    }

    /// The console's text.
    pub fn console_text(&self, cx: &App) -> String {
        self.console.read(cx).text()
    }

    /// How many adapter connections the session has: one, plus the child
    /// sessions the adapter started.
    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    fn set_state(&mut self, state: SessionState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.emit(DebugSessionEvent::StateChanged);
            cx.notify();
        }
    }

    fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        self.finished = true;
        self.stop = None;
        self.console.update(cx, |console, cx| {
            console.feed_stderr(format!("{message}\n").as_bytes(), cx)
        });
        self.close_connections(cx);
        cx.emit(DebugSessionEvent::Output);
        cx.emit(DebugSessionEvent::FramesChanged);
        self.set_state(SessionState::Failed(message.into()), cx);
    }

    // Connections.

    fn add_connection(
        &mut self,
        session: dap::Session,
        events: Receiver<SessionEvent>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_connection;
        self.next_connection += 1;
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| this.on_event(id, event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.connections.push(Connection {
            id,
            session,
            sync: BreakpointSync::new(),
            configured: false,
            terminated: false,
            last_thread: None,
            _pump: pump,
        });
    }

    fn connection(&self, id: usize) -> Option<&Connection> {
        self.connections.iter().find(|c| c.id == id)
    }

    fn connection_mut(&mut self, id: usize) -> Option<&mut Connection> {
        self.connections.iter_mut().find(|c| c.id == id)
    }

    /// The connection commands go to: the stopped one, else the newest
    /// live one (a child session is the debuggee, its parent is not).
    fn active_connection(&self) -> Option<&Connection> {
        if let Some(stop) = &self.stop {
            return self.connection(stop.connection);
        }
        self.connections
            .iter()
            .rev()
            .find(|c| !c.terminated && c.configured)
    }

    fn on_event(&mut self, connection: usize, event: SessionEvent, cx: &mut Context<Self>) {
        match event {
            SessionEvent::Event(event) => self.on_adapter_event(connection, event, cx),
            SessionEvent::Child {
                session, events, ..
            } => self.add_connection(session, events, cx),
            SessionEvent::Closed => self.on_connection_ended(connection, cx),
            _ => {}
        }
    }

    fn on_adapter_event(&mut self, connection: usize, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Initialized => self.configure(connection, cx),
            Event::Stopped(stopped) => self.on_stopped(connection, stopped, cx),
            Event::Continued(_) => {
                if self
                    .stop
                    .as_ref()
                    .is_some_and(|s| s.connection == connection)
                {
                    self.resumed(cx);
                }
            }
            Event::Exited(exited) => self.exit_code = Some(exited.exit_code),
            Event::Terminated(_) => self.on_connection_ended(connection, cx),
            Event::Output(output) => self.on_output(output, cx),
            Event::Breakpoint(event) => {
                let breakpoint = event.breakpoint;
                if let (Some(path), Some(line)) = (
                    breakpoint.source.and_then(|source| source.path),
                    breakpoint.line,
                ) {
                    self.verified
                        .insert((PathBuf::from(path), line), breakpoint.verified);
                    cx.emit(DebugSessionEvent::BreakpointsVerified);
                }
            }
            Event::Thread(thread) => {
                if let Some(connection) = self.connection_mut(connection)
                    && thread.reason == "started"
                    && connection.last_thread.is_none()
                {
                    connection.last_thread = Some(thread.thread_id);
                }
            }
            _ => {}
        }
    }

    fn on_output(&mut self, output: OutputEvent, cx: &mut Context<Self>) {
        let text = output.output;
        if text.is_empty() {
            return;
        }
        self.console
            .update(cx, |console, cx| match output.category.as_deref() {
                Some("stdout") => console.feed_stdout(text.as_bytes(), cx),
                Some("stderr") => console.feed_stderr(text.as_bytes(), cx),
                Some("telemetry") => {}
                // The debugger's own messages.
                _ => console.print_system(&text, cx),
            });
        cx.emit(DebugSessionEvent::Output);
    }

    /// `initialized`: the breakpoints, then `configurationDone`.
    fn configure(&mut self, connection: usize, cx: &mut Context<Self>) {
        let Some(found) = self.connection_mut(connection) else {
            return;
        };
        found.configured = true;
        let session = found.session.clone();
        self.send_breakpoints(connection, cx);
        let exceptions =
            session.request::<SetExceptionBreakpoints>(SetExceptionBreakpointsArguments::default());
        let done = session.request::<ConfigurationDone>(None);
        cx.spawn(async move |this, cx| {
            // Adapters without exception filters may refuse the request.
            let _ = exceptions.await;
            if let Err(error) = done.await
                && error != dap::DapError::ConnectionClosed
            {
                let _ = this.update(cx, |this, cx| this.fail(error.to_string(), cx));
            }
        })
        .detach();
        if matches!(self.state, SessionState::Starting(_)) {
            self.set_state(SessionState::Running, cx);
        }
    }

    /// Sends one connection the files whose breakpoints changed.
    fn send_breakpoints(&mut self, connection: usize, cx: &mut Context<Self>) {
        let extra = self.run_to.clone();
        let wanted = self
            .store
            .read(cx)
            .wanted(extra.as_ref().map(|(path, line)| (path.as_path(), *line)));
        let Some(found) = self.connection_mut(connection) else {
            return;
        };
        if !found.configured || found.terminated {
            return;
        }
        let session = found.session.clone();
        for (path, breakpoints) in found.sync.diff(&wanted) {
            let lines: Vec<u32> = breakpoints.iter().map(|b| b.line).collect();
            let response = session.request::<SetBreakpoints>(SetBreakpointsArguments {
                source: Source::path(&path),
                breakpoints,
                source_modified: false,
            });
            cx.spawn(async move |this, cx| {
                let Ok(response) = response.await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    // Any connection that places a breakpoint verifies it:
                    // js-debug's first session places none.
                    for (line, breakpoint) in lines.iter().zip(&response.breakpoints) {
                        let entry = this.verified.entry((path.clone(), *line)).or_insert(false);
                        *entry |= breakpoint.verified;
                    }
                    cx.emit(DebugSessionEvent::BreakpointsVerified);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The store changed: every configured connection gets the difference.
    fn sync_breakpoints(&mut self, cx: &mut Context<Self>) {
        // Verdicts of breakpoints that are gone are dropped.
        let store = self.store.read(cx);
        self.verified
            .retain(|(path, line), _| store.get(path, *line).is_some());
        let ids: Vec<usize> = self.connections.iter().map(|c| c.id).collect();
        for id in ids {
            self.send_breakpoints(id, cx);
        }
    }

    /// Whether the adapter placed the breakpoint; `None` before it
    /// answered.
    pub fn breakpoint_verified(&self, path: &Path, line: u32) -> Option<bool> {
        if !self.is_live() {
            return None;
        }
        self.verified.get(&(path.to_path_buf(), line)).copied()
    }

    fn on_connection_ended(&mut self, connection: usize, cx: &mut Context<Self>) {
        let Some(found) = self.connection_mut(connection) else {
            return;
        };
        found.terminated = true;
        let root = self.connections.first().is_some_and(|c| c.id == connection);
        if self.connections.iter().all(|c| c.terminated) {
            self.finish(cx);
        } else if root {
            // The root can end before a child session reports the exit
            // code over its own connection: wait for the children, briefly.
            if self.exit_code.is_some() {
                self.finish(cx);
            } else {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CHILD_EXIT_GRACE).await;
                    this.update(cx, |this, cx| this.finish(cx)).ok();
                })
                .detach();
            }
        } else if self
            .stop
            .as_ref()
            .is_some_and(|s| s.connection == connection)
        {
            self.resumed(cx);
        }
    }

    fn close_connections(&mut self, cx: &mut Context<Self>) {
        for connection in self.connections.drain(..) {
            let session = connection.session;
            cx.background_spawn(async move { session.shutdown().await })
                .detach();
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.stop = None;
        self.run_to = None;
        let text = match self.exit_code {
            Some(code) => format!("\nProcess finished with exit code {code}\n"),
            None => "\nProcess finished\n".to_owned(),
        };
        self.console
            .update(cx, |console, cx| console.print_system(&text, cx));
        self.close_connections(cx);
        cx.emit(DebugSessionEvent::Output);
        cx.emit(DebugSessionEvent::FramesChanged);
        cx.emit(DebugSessionEvent::VariablesChanged);
        self.set_state(SessionState::Terminated(self.exit_code), cx);
        cx.notify();
    }

    // Stops.

    fn on_stopped(&mut self, connection: usize, stopped: StoppedEvent, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        // The values of this stop are what the next one compares with.
        if let Some(stop) = &self.stop {
            self.previous_values = values_by_path(&stop.roots);
        }
        self.stop_serial += 1;
        let serial = self.stop_serial;
        if let (Some(thread), Some(found)) = (stopped.thread_id, self.connection_mut(connection)) {
            found.last_thread = Some(thread);
        }
        let reason = stopped
            .description
            .clone()
            .unwrap_or_else(|| stopped.reason.clone());
        self.stop = Some(Stop {
            connection,
            serial,
            reason: reason.into(),
            threads: Vec::new(),
            thread: stopped.thread_id.unwrap_or(0),
            frames: Vec::new(),
            frames_loaded: false,
            selected_frame: 0,
            roots: Vec::new(),
            variables_loaded: false,
        });
        if self.run_to.take().is_some() {
            self.sync_breakpoints(cx);
        }
        self.set_state(SessionState::Stopped, cx);
        let Some(session) = self.connection(connection).map(|c| c.session.clone()) else {
            return;
        };
        let threads = session.request::<Threads>(None);
        let known_thread = stopped.thread_id;
        cx.spawn(async move |this, cx| {
            let threads = threads.await.map(|r| r.threads).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let Some(stop) = this.stop.as_mut().filter(|s| s.serial == serial) else {
                    return;
                };
                if known_thread.is_none() {
                    stop.thread = threads.first().map_or(0, |thread| thread.id);
                }
                stop.threads = threads;
                let thread = stop.thread;
                cx.emit(DebugSessionEvent::FramesChanged);
                this.load_frames(thread, cx);
            });
        })
        .detach();
        cx.emit(DebugSessionEvent::FramesChanged);
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
    }

    /// The program runs again: the stop's caches are dropped.
    fn resumed(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.stop.take() {
            self.previous_values = values_by_path(&stop.roots);
        }
        if !self.finished {
            self.set_state(SessionState::Running, cx);
        }
        cx.emit(DebugSessionEvent::FramesChanged);
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
    }

    fn stop_session(&self) -> Option<(dap::Session, u64)> {
        let stop = self.stop.as_ref()?;
        let connection = self.connection(stop.connection)?;
        Some((connection.session.clone(), stop.serial))
    }

    fn load_frames(&mut self, thread: i64, cx: &mut Context<Self>) {
        let Some((session, serial)) = self.stop_session() else {
            return;
        };
        let frames = session.request::<StackTrace>(StackTraceArguments {
            thread_id: thread,
            ..StackTraceArguments::default()
        });
        cx.spawn(async move |this, cx| {
            let frames = frames.await.map(|r| r.stack_frames).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let Some(stop) = this
                    .stop
                    .as_mut()
                    .filter(|s| s.serial == serial && s.thread == thread)
                else {
                    return;
                };
                stop.frames = frames;
                stop.frames_loaded = true;
                stop.selected_frame = 0;
                cx.emit(DebugSessionEvent::FramesChanged);
                cx.notify();
                this.load_variables(cx);
            });
        })
        .detach();
    }

    /// The reason of the stop: `breakpoint`, `step`, `pause`, …
    pub fn stop_reason(&self) -> Option<&SharedString> {
        self.stop.as_ref().map(|stop| &stop.reason)
    }

    /// The threads of the stopped program.
    pub fn threads(&self) -> &[Thread] {
        self.stop.as_ref().map_or(&[], |stop| &stop.threads)
    }

    /// The thread whose frames are shown.
    pub fn selected_thread(&self) -> Option<&Thread> {
        let stop = self.stop.as_ref()?;
        stop.threads.iter().find(|thread| thread.id == stop.thread)
    }

    /// Shows another thread's frames.
    pub fn select_thread(&mut self, thread: i64, cx: &mut Context<Self>) {
        let Some(stop) = self.stop.as_mut().filter(|stop| stop.thread != thread) else {
            return;
        };
        stop.thread = thread;
        stop.frames.clear();
        stop.frames_loaded = false;
        stop.roots.clear();
        stop.variables_loaded = false;
        cx.emit(DebugSessionEvent::FramesChanged);
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
        self.load_frames(thread, cx);
    }

    /// The frames of the selected thread, innermost first.
    pub fn frames(&self) -> &[StackFrame] {
        self.stop.as_ref().map_or(&[], |stop| &stop.frames)
    }

    /// Whether the frames of the stop have arrived.
    pub fn frames_loaded(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| stop.frames_loaded)
    }

    /// The index of the selected frame.
    pub fn selected_frame_index(&self) -> usize {
        self.stop.as_ref().map_or(0, |stop| stop.selected_frame)
    }

    /// The frame whose variables are shown.
    pub fn selected_frame(&self) -> Option<&StackFrame> {
        let stop = self.stop.as_ref()?;
        stop.frames.get(stop.selected_frame)
    }

    /// Shows another frame's variables.
    pub fn select_frame(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(stop) = self
            .stop
            .as_mut()
            .filter(|stop| stop.selected_frame != index && index < stop.frames.len())
        else {
            return;
        };
        stop.selected_frame = index;
        stop.roots.clear();
        stop.variables_loaded = false;
        cx.emit(DebugSessionEvent::FramesChanged);
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
        self.load_variables(cx);
    }

    /// The file, one-based line and whether it is the top frame of the
    /// selected frame: the execution point.
    pub fn execution_point(&self) -> Option<(PathBuf, u32, bool)> {
        let stop = self.stop.as_ref()?;
        let frame = stop.frames.get(stop.selected_frame)?;
        let path = frame.source.as_ref()?.path.as_ref()?;
        Some((PathBuf::from(path), frame.line, stop.selected_frame == 0))
    }

    // Variables.

    /// Loads the selected frame's scopes, the variables of its first scope
    /// (the locals, shown without a group), the watches, and the children
    /// of every node that was expanded at the previous stop.
    fn load_variables(&mut self, cx: &mut Context<Self>) {
        let Some((session, serial)) = self.stop_session() else {
            return;
        };
        let Some(frame) = self.selected_frame().map(|frame| frame.id) else {
            if let Some(stop) = &mut self.stop {
                stop.variables_loaded = true;
            }
            cx.emit(DebugSessionEvent::VariablesChanged);
            return;
        };
        let watches = self.watches.clone();
        let scopes = session.request::<Scopes>(ScopesArguments { frame_id: frame });
        let watch_values: Vec<_> = watches
            .iter()
            .map(|expression| {
                session.request::<Evaluate>(EvaluateArguments {
                    expression: expression.clone(),
                    frame_id: Some(frame),
                    context: Some("watch".into()),
                })
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let scopes = scopes.await.map(|r| r.scopes).unwrap_or_default();
            let locals_reference = scopes
                .first()
                .filter(|scope| !scope.expensive)
                .map(|scope| scope.variables_reference)
                .filter(|reference| *reference != 0);
            let locals = match locals_reference {
                Some(reference) => session
                    .request::<Variables>(VariablesArguments {
                        variables_reference: reference,
                        ..VariablesArguments::default()
                    })
                    .await
                    .map(|r| r.variables)
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            let mut roots = Vec::new();
            for (expression, value) in watches.iter().zip(watch_values) {
                let result = value.await.map_err(|error| error_text(&error));
                roots.push(VariableNode::watch(expression, result));
            }
            let container = locals_reference.unwrap_or(0);
            roots.extend(
                locals
                    .into_iter()
                    .map(|variable| VariableNode::variable(variable, container)),
            );
            let groups = if locals_reference.is_some() { 1 } else { 0 };
            roots.extend(
                scopes
                    .iter()
                    .skip(groups)
                    .filter(|scope| scope.variables_reference != 0)
                    .map(VariableNode::scope),
            );
            let _ = this.update(cx, |this, cx| {
                let selected = this.selected_frame().map(|frame| frame.id);
                let previous = this.previous_values.clone();
                let Some(stop) = this
                    .stop
                    .as_mut()
                    .filter(|s| s.serial == serial && selected == Some(frame))
                else {
                    return;
                };
                mark_changed(&mut roots, &mut Vec::new(), &previous);
                stop.roots = roots;
                stop.variables_loaded = true;
                cx.emit(DebugSessionEvent::VariablesChanged);
                cx.notify();
                // Expanded nodes show their children again.
                let expanded: Vec<NodePath> = this
                    .expanded
                    .iter()
                    .filter(|path| path.len() == 1)
                    .cloned()
                    .collect();
                for path in expanded {
                    this.load_children(path, cx);
                }
            });
        })
        .detach();
    }

    /// The roots of the variables tree: the watches, the locals of the
    /// selected frame, then its other scopes.
    pub fn variables(&self) -> &[VariableNode] {
        self.stop.as_ref().map_or(&[], |stop| &stop.roots)
    }

    /// Whether the variables of the selected frame have arrived.
    pub fn variables_loaded(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| stop.variables_loaded)
    }

    /// The node at `path`.
    pub fn variable(&self, path: &[SharedString]) -> Option<&VariableNode> {
        find_node(self.variables(), path)
    }

    /// Whether the node at `path` shows its children.
    pub fn is_expanded(&self, path: &[SharedString]) -> bool {
        self.expanded.contains(path)
    }

    /// The visible rows of the variables tree, top to bottom.
    pub fn variable_rows(&self) -> Vec<VariableRow<'_>> {
        let mut rows = Vec::new();
        self.collect_rows(self.variables(), &mut Vec::new(), &mut rows);
        rows
    }

    fn collect_rows<'a>(
        &self,
        nodes: &'a [VariableNode],
        path: &mut NodePath,
        rows: &mut Vec<VariableRow<'a>>,
    ) {
        for node in nodes {
            path.push(node.key.clone());
            let expanded = node.has_children() && self.expanded.contains(path.as_slice());
            rows.push(VariableRow {
                path: path.clone(),
                depth: path.len() - 1,
                expanded,
                node,
            });
            if expanded {
                self.collect_rows(node.children(), path, rows);
            }
            path.pop();
        }
    }

    /// Shows the children of the node at `path`, fetching them the first
    /// time.
    pub fn expand(&mut self, path: NodePath, cx: &mut Context<Self>) {
        if self.variable(&path).is_none_or(|node| !node.has_children()) {
            return;
        }
        self.expanded.insert(path.clone());
        self.load_children(path, cx);
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
    }

    /// Hides the children of the node at `path`.
    pub fn collapse(&mut self, path: &[SharedString], cx: &mut Context<Self>) {
        if self.expanded.remove(path) {
            cx.emit(DebugSessionEvent::VariablesChanged);
            cx.notify();
        }
    }

    /// Expands or collapses the node at `path`.
    pub fn toggle_expanded(&mut self, path: NodePath, cx: &mut Context<Self>) {
        if self.is_expanded(&path) {
            self.collapse(&path, cx);
        } else {
            self.expand(path, cx);
        }
    }

    fn load_children(&mut self, path: NodePath, cx: &mut Context<Self>) {
        let Some((session, serial)) = self.stop_session() else {
            return;
        };
        let Some(stop) = &mut self.stop else {
            return;
        };
        let Some(node) = find_node_mut(&mut stop.roots, &path) else {
            return;
        };
        if node.reference == 0 || node.children != Children::NotLoaded {
            return;
        }
        node.children = Children::Loading;
        let reference = node.reference;
        let children = session.request::<Variables>(VariablesArguments {
            variables_reference: reference,
            ..VariablesArguments::default()
        });
        cx.spawn(async move |this, cx| {
            let children = children.await.map(|r| r.variables).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let previous = this.previous_values.clone();
                let Some(stop) = this.stop.as_mut().filter(|s| s.serial == serial) else {
                    return;
                };
                let Some(node) = find_node_mut(&mut stop.roots, &path) else {
                    return;
                };
                let mut nodes: Vec<VariableNode> = children
                    .into_iter()
                    .map(|variable| VariableNode::variable(variable, reference))
                    .collect();
                mark_changed(&mut nodes, &mut path.clone(), &previous);
                node.children = Children::Loaded(nodes);
                cx.emit(DebugSessionEvent::VariablesChanged);
                cx.notify();
                let below: Vec<NodePath> = this
                    .expanded
                    .iter()
                    .filter(|other| other.len() == path.len() + 1 && other.starts_with(&path))
                    .cloned()
                    .collect();
                for path in below {
                    this.load_children(path, cx);
                }
            });
        })
        .detach();
    }

    /// The locals of the top frame, for the editor's inline values: name,
    /// value and whether it changed.
    pub fn locals(&self) -> Vec<(SharedString, SharedString, bool)> {
        let Some(stop) = self.stop.as_ref().filter(|stop| stop.selected_frame == 0) else {
            return Vec::new();
        };
        stop.roots
            .iter()
            .filter(|node| node.kind == NodeKind::Variable)
            .map(|node| (node.name.clone(), node.value.clone(), node.changed))
            .collect()
    }

    // Watches and evaluation.

    /// The watch expressions.
    pub fn watches(&self) -> &[String] {
        &self.watches
    }

    /// Adds a watch; it is evaluated at every stop.
    pub fn add_watch(&mut self, expression: &str, cx: &mut Context<Self>) {
        let expression = expression.trim();
        if expression.is_empty() || self.watches.iter().any(|w| w == expression) {
            return;
        }
        self.watches.push(expression.to_owned());
        self.reload_variables(cx);
    }

    /// Removes a watch.
    pub fn remove_watch(&mut self, expression: &str, cx: &mut Context<Self>) {
        let before = self.watches.len();
        self.watches.retain(|w| w != expression);
        if self.watches.len() != before {
            self.expanded.remove([watch_key(expression)].as_slice());
            self.reload_variables(cx);
        }
    }

    fn reload_variables(&mut self, cx: &mut Context<Self>) {
        cx.emit(DebugSessionEvent::VariablesChanged);
        cx.notify();
        if self.stop.is_some() {
            self.load_variables(cx);
        }
    }

    /// Evaluates `expression` in the selected frame.
    pub fn evaluate(
        &self,
        expression: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<EvaluateResponse, String>> {
        let Some((session, _)) = self.stop_session() else {
            return Task::ready(Err("The program is not stopped".to_owned()));
        };
        let response = session.request::<Evaluate>(EvaluateArguments {
            expression: expression.to_owned(),
            frame_id: self.selected_frame().map(|frame| frame.id),
            // An expression, as IntelliJ's Evaluate is, not a console line:
            // in `repl` CodeLLDB reads LLDB commands.
            context: Some("watch".into()),
        });
        cx.background_spawn(async move { response.await.map_err(|error| error_text(&error)) })
    }

    /// Sets the value of the variable at `path` (Set Value), then reloads
    /// the variables, as other values may depend on it.
    pub fn set_value(
        &mut self,
        path: &[SharedString],
        value: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some((session, serial)) = self.stop_session() else {
            return Task::ready(Err("The program is not stopped".to_owned()));
        };
        let Some(node) = self
            .variable(path)
            .filter(|node| node.kind == NodeKind::Variable && node.container != 0)
        else {
            return Task::ready(Err("This value cannot be changed".to_owned()));
        };
        let response = session.request::<SetVariable>(SetVariableArguments {
            variables_reference: node.container,
            name: node.name.to_string(),
            value: value.to_owned(),
        });
        cx.spawn(async move |this, cx| {
            response.await.map_err(|error| error_text(&error))?;
            let _ = this.update(cx, |this, cx| {
                if this.stop.as_ref().is_some_and(|s| s.serial == serial) {
                    this.previous_values = this
                        .stop
                        .as_ref()
                        .map(|stop| values_by_path(&stop.roots))
                        .unwrap_or_default();
                    this.load_variables(cx);
                }
            });
            Ok(())
        })
    }

    // Commands.

    fn thread_for_command(&self) -> Option<(dap::Session, i64)> {
        let stop = self.stop.as_ref()?;
        let connection = self.connection(stop.connection)?;
        Some((connection.session.clone(), stop.thread))
    }

    fn after_command(
        &mut self,
        response: impl Future<Output = Result<(), dap::DapError>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        // The adapter's `continued` event is optional: the program runs as
        // soon as the command is accepted.
        self.resumed(cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = response.await
                && error != dap::DapError::ConnectionClosed
            {
                let _ = this.update(cx, |this, cx| {
                    let text = format!("{}\n", error_text(&error));
                    this.console
                        .update(cx, |console, cx| console.feed_stderr(text.as_bytes(), cx));
                    cx.emit(DebugSessionEvent::Output);
                });
            }
        })
        .detach();
    }

    /// Resume Program (F9).
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        let Some((session, thread)) = self.thread_for_command() else {
            return;
        };
        let response = session.request::<Continue>(ContinueArguments {
            thread_id: thread,
            single_thread: false,
        });
        self.after_command(async move { response.await.map(|_| ()) }, cx);
    }

    /// Step Over (F8).
    pub fn step_over(&mut self, cx: &mut Context<Self>) {
        let Some((session, thread)) = self.thread_for_command() else {
            return;
        };
        let response = session.request::<Next>(StepArguments::thread(thread));
        self.after_command(async move { response.await.map(|_| ()) }, cx);
    }

    /// Step Into (F7) and Force Step Into.
    pub fn step_into(&mut self, cx: &mut Context<Self>) {
        let Some((session, thread)) = self.thread_for_command() else {
            return;
        };
        let response = session.request::<StepIn>(StepArguments::thread(thread));
        self.after_command(async move { response.await.map(|_| ()) }, cx);
    }

    /// Step Out (Shift+F8).
    pub fn step_out(&mut self, cx: &mut Context<Self>) {
        let Some((session, thread)) = self.thread_for_command() else {
            return;
        };
        let response = session.request::<StepOut>(StepArguments::thread(thread));
        self.after_command(async move { response.await.map(|_| ()) }, cx);
    }

    /// Run to Cursor (Alt+F9): resumes until the one-based `line` of
    /// `path`, with a breakpoint that lasts until the next stop.
    pub fn run_to(&mut self, path: PathBuf, line: u32, cx: &mut Context<Self>) {
        if self.stop.is_none() {
            return;
        }
        self.run_to = Some((path, line));
        self.sync_breakpoints(cx);
        self.resume(cx);
    }

    /// Pause Program.
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        if !self.is_running() {
            return;
        }
        let Some(connection) = self.active_connection() else {
            return;
        };
        let session = connection.session.clone();
        let thread = connection.last_thread;
        cx.background_spawn(async move {
            let thread = match thread {
                Some(thread) => thread,
                None => session
                    .request::<Threads>(None)
                    .await
                    .ok()
                    .and_then(|r| r.threads.first().map(|thread| thread.id))
                    .unwrap_or(0),
            };
            let _ = session
                .request::<Pause>(PauseArguments { thread_id: thread })
                .await;
        })
        .detach();
    }

    /// Stop: ends the program and the session.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        if self.connections.is_empty() {
            // Still building or connecting.
            self._start = None;
            self.finish(cx);
            return;
        }
        // Ask for a clean end; `finish` disconnects whatever remains.
        for connection in &self.connections {
            if connection.session.capabilities().supports_terminate_request {
                let terminate = connection
                    .session
                    .request::<Terminate>(TerminateArguments::default());
                (self.spawner)(Box::pin(async move {
                    let _ = terminate.await;
                }));
            }
        }
        self.finish(cx);
    }
}

fn error_text(error: &dap::DapError) -> String {
    match error {
        dap::DapError::Response { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

fn find_node<'a>(nodes: &'a [VariableNode], path: &[SharedString]) -> Option<&'a VariableNode> {
    let (first, rest) = path.split_first()?;
    let node = nodes.iter().find(|node| &node.key == first)?;
    if rest.is_empty() {
        Some(node)
    } else {
        find_node(node.children(), rest)
    }
}

fn find_node_mut<'a>(
    nodes: &'a mut [VariableNode],
    path: &[SharedString],
) -> Option<&'a mut VariableNode> {
    let (first, rest) = path.split_first()?;
    let node = nodes.iter_mut().find(|node| &node.key == first)?;
    if rest.is_empty() {
        return Some(node);
    }
    match &mut node.children {
        Children::Loaded(children) => find_node_mut(children, rest),
        _ => None,
    }
}

/// Every loaded node's value, by path.
fn values_by_path(roots: &[VariableNode]) -> HashMap<NodePath, SharedString> {
    fn walk(
        nodes: &[VariableNode],
        path: &mut NodePath,
        values: &mut HashMap<NodePath, SharedString>,
    ) {
        for node in nodes {
            path.push(node.key.clone());
            values.insert(path.clone(), node.value.clone());
            walk(node.children(), path, values);
            path.pop();
        }
    }
    let mut values = HashMap::new();
    walk(roots, &mut Vec::new(), &mut values);
    values
}

/// Marks the nodes whose value differs from the previous stop's.
fn mark_changed(
    nodes: &mut [VariableNode],
    path: &mut NodePath,
    previous: &HashMap<NodePath, SharedString>,
) {
    for node in nodes {
        path.push(node.key.clone());
        node.changed = node.kind == NodeKind::Variable
            && previous
                .get(path.as_slice())
                .is_some_and(|value| value != &node.value);
        path.pop();
    }
}
