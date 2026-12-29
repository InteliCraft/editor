//! [`RunController`]: the run feature of one project window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use editor::{FileEditor, FileEditorEvent};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyWindowHandle, App, Context, Entity, EntityId, EventEmitter, Global, Pixels,
    Point, SharedString, Subscription, Task, WeakEntity, Window,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_ui::{IjMenu, MenuItem};
use process::{Output, Pty, PtyEvent, PtySize, Receiver, Spec, Streaming};
use workspace::{RunWidgetState, ToolWindowAnchor, ToolWindowDescriptor, Workspace};

use crate::config::{RunConfiguration, RunConfigurations};
use crate::console::{ActiveConsole, Console, ContentType};
use crate::context::{Runnable, runnable_at_in, runnables_in};
use crate::detect::{CargoWorkspace, cargo_metadata};
use crate::popup;
use crate::tests_view::{TestResultsEvent, TestResultsView, TestSelection};
use crate::view::RunToolWindow;

/// The name of Build Project's run tab.
pub const BUILD_PROJECT: &str = "Build Project";

/// The id of the Run tool window (`ToolWindowId.RUN`); `Alt+4` opens it.
pub const RUN_TOOL_WINDOW: &str = "Run";

/// How long the gutter markers wait for typing to pause.
const MARKER_DELAY: Duration = Duration::from_millis(300);

/// A tab of the Run tool window. It keeps its id when a rerun replaces its
/// content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(u64);

/// Where a run is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunStatus {
    /// The process is alive.
    Running,
    /// It exited; `None` when killed by a signal.
    Finished(Option<i32>),
    /// It could not be started.
    FailedToStart(SharedString),
}

/// What a [`RunController`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunEvent {
    /// A process started in the tab `RunId`.
    Started(RunId),
    /// The tab's console received output.
    Output(RunId),
    /// The tab's process ended.
    Finished(RunId, RunStatus),
    /// The configurations or the selection changed.
    ConfigurationsChanged,
    /// The active editor's run markers changed.
    MarkersChanged,
    /// The user asked to debug this configuration (the Debug action, the
    /// gutter popup's "Debug 'X'"). The debugger starts the session.
    DebugRequested(RunConfiguration),
}

/// One tab: a configuration's latest run.
pub(crate) struct RunTab {
    pub(crate) id: RunId,
    generation: u64,
    pub(crate) configuration: RunConfiguration,
    pub(crate) console: Entity<ActiveConsole>,
    pub(crate) tests: Option<Entity<TestResultsView>>,
    pub(crate) status: RunStatus,
    pub(crate) pinned: bool,
    pub(crate) soft_wrap: bool,
    /// Everything the console was given, to show it again after a test
    /// selection showed one test's output.
    transcript: Vec<(ContentType, Vec<u8>)>,
    /// Incomplete lines of stdout and stderr, for the test parser.
    partial: [Vec<u8>; 2],
    stopped: bool,
    process: Option<RunProcess>,
    _io: Option<Task<()>>,
    _pump: Option<Task<()>>,
    _tests: Option<Subscription>,
}

impl RunTab {
    pub(crate) fn is_running(&self) -> bool {
        self.status == RunStatus::Running
    }

    /// What the Run tool window draws of the tab.
    pub(crate) fn snapshot(&self) -> TabSnapshot {
        TabSnapshot {
            id: self.id,
            icon: self.configuration.icon(),
            name: self.configuration.name.clone().into(),
            running: self.is_running(),
            terminated: !self.is_running(),
            pinned: self.pinned,
            soft_wrap: self.soft_wrap,
            console: self.console.clone(),
            tests: self.tests.clone(),
        }
    }
}

/// A tab as the Run tool window draws it.
#[derive(Clone)]
pub(crate) struct TabSnapshot {
    pub(crate) id: RunId,
    pub(crate) icon: ij_assets::IconKey,
    pub(crate) name: SharedString,
    pub(crate) running: bool,
    /// The process ended or never started: the icon is drawn transparent.
    pub(crate) terminated: bool,
    pub(crate) pinned: bool,
    pub(crate) soft_wrap: bool,
    pub(crate) console: Entity<ActiveConsole>,
    pub(crate) tests: Option<Entity<TestResultsView>>,
}

/// The editor whose run markers are shown.
struct MarkedEditor {
    id: EntityId,
    editor: WeakEntity<FileEditor>,
    path: PathBuf,
    runnables: Vec<Runnable>,
    _subscriptions: Vec<Subscription>,
}

/// The controllers by window, so actions reach the one of their window.
#[derive(Default)]
struct Controllers(HashMap<AnyWindowHandle, WeakEntity<RunController>>);

impl Global for Controllers {}

/// Says whether a configuration can be debugged.
type Debuggable = Rc<dyn Fn(&RunConfiguration) -> bool>;

/// What runs before a launch; the launch waits for its task.
type BeforeLaunch = Rc<dyn Fn(&mut App) -> Task<()>>;

/// The run feature of one project window: its run configurations, the runs
/// of the Run tool window, the header's Run widget, and the run markers of
/// the active Rust editor.
///
/// - Configurations persist in the project's metadata file; Cargo
///   configurations are detected once from `cargo metadata`.
/// - Each run gets a tab; running a configuration again replaces its tab
///   unless the tab is pinned. Many runs can be alive at once.
/// - The Run widget follows the selection and the number of live runs.
pub struct RunController {
    workspace: WeakEntity<Workspace>,
    root: PathBuf,
    store: Option<PathBuf>,
    configurations: RunConfigurations,
    cargo: Option<CargoWorkspace>,
    tabs: Vec<RunTab>,
    selected_tab: Option<RunId>,
    next_id: u64,
    view: Entity<RunToolWindow>,
    stripe_button: bool,
    marked: Option<MarkedEditor>,
    marker_task: Option<Task<()>>,
    /// Which configurations the debugger can debug; none without one.
    debuggable: Option<Debuggable>,
    before_launch: Option<BeforeLaunch>,
    /// The live debug sessions, counted by the Run widget with the runs.
    debug_sessions: usize,
    debug_paused: bool,
    _detect: Option<Task<()>>,
    _save: Option<Task<()>>,
}

impl EventEmitter<RunEvent> for RunController {}

impl RunController {
    /// The run feature of `workspace`'s window, for the project at `root`,
    /// with configurations saved in `store`. Registers the Run tool window
    /// and starts detecting Cargo configurations.
    pub fn new(
        workspace: &Entity<Workspace>,
        root: PathBuf,
        store: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::init(cx);
        let configurations = store
            .as_deref()
            .map(|file| {
                RunConfigurations::load(file).unwrap_or_else(|error| {
                    log::warn!("ignoring the saved run configurations: {error:#}");
                    RunConfigurations::new()
                })
            })
            .unwrap_or_default();
        let controller = cx.weak_entity();
        let view = cx.new(|cx| RunToolWindow::new(controller, window, cx));
        let weak = cx.weak_entity();
        cx.default_global::<Controllers>()
            .0
            .insert(window.window_handle(), weak);
        let mut this = Self {
            workspace: workspace.downgrade(),
            root,
            store,
            configurations,
            cargo: None,
            tabs: Vec::new(),
            selected_tab: None,
            next_id: 1,
            view,
            stripe_button: false,
            marked: None,
            marker_task: None,
            debuggable: None,
            before_launch: None,
            debug_sessions: 0,
            debug_paused: false,
            _detect: None,
            _save: None,
        };
        this.register_tool_window(window, cx);
        this.sync_widget(cx);
        this.detect(cx);
        this
    }

    /// The controller of `window`'s project, if it has one.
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
        // IntelliJ keeps Run off the stripe until something has run.
        let descriptor = ToolWindowDescriptor::new(
            RUN_TOOL_WINDOW,
            "Run",
            icons::toolwindows::RUN,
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

    /// The project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The Run tool window's content.
    pub fn view(&self) -> &Entity<RunToolWindow> {
        &self.view
    }

    /// The run configurations.
    pub fn configurations(&self) -> &RunConfigurations {
        &self.configurations
    }

    /// The Cargo packages, once `cargo metadata` answered.
    pub fn cargo_workspace(&self) -> Option<&CargoWorkspace> {
        self.cargo.as_ref()
    }

    /// Replaces the configurations, as the Edit Configurations dialog
    /// applies.
    pub fn set_configurations(
        &mut self,
        configurations: RunConfigurations,
        cx: &mut Context<Self>,
    ) {
        self.configurations = configurations;
        self.configurations_changed(cx);
    }

    /// Adds or replaces a permanent configuration and selects it.
    pub fn add_configuration(&mut self, config: RunConfiguration, cx: &mut Context<Self>) {
        let name = config.name.clone();
        self.configurations.add(config);
        self.configurations.select(&name);
        self.configurations_changed(cx);
    }

    /// Selects the configuration called `name`.
    pub fn select_configuration(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.configurations.select(name) {
            self.configurations_changed(cx);
        }
    }

    fn configurations_changed(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        self.sync_widget(cx);
        cx.emit(RunEvent::ConfigurationsChanged);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.store.clone() else {
            return;
        };
        let list = self.configurations.clone();
        self._save = Some(cx.background_spawn(async move {
            if let Err(error) = list.save(&file) {
                log::warn!("cannot save the run configurations: {error:#}");
            }
        }));
    }

    /// Runs `cargo metadata` and reads `package.json` scripts and
    /// `deno.json` tasks, and adds the default configurations once.
    fn detect(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let js_root = root.clone();
        let js = cx.background_spawn(async move { crate::js::detect_configurations(&js_root) });
        let metadata = root
            .join("Cargo.toml")
            .is_file()
            .then(|| cx.background_spawn(cargo_metadata(root)));
        self._detect = Some(cx.spawn(async move |this, cx| {
            let js = js.await;
            let workspace = match metadata {
                Some(metadata) => match metadata.await {
                    Ok(workspace) => Some(workspace),
                    Err(error) => {
                        log::info!("no Cargo configurations: {error:#}");
                        None
                    }
                },
                None => None,
            };
            if workspace.is_none() && js.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let mut defaults = workspace
                    .as_ref()
                    .map(CargoWorkspace::default_configurations)
                    .unwrap_or_default();
                defaults.extend(js);
                if let Some(workspace) = workspace {
                    this.cargo = Some(workspace);
                }
                if this.configurations.add_detected(defaults) {
                    this.configurations_changed(cx);
                }
            });
        }));
    }

    /// Writes the selection and the number of live runs into the header's
    /// Run widget.
    fn sync_widget(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let selected = self.configurations.selected();
        let state = RunWidgetState {
            configuration: selected.map(|config| SharedString::from(config.name.clone())),
            icon: selected.map(RunConfiguration::icon),
            runnable: selected.is_some(),
            debuggable: selected.is_some_and(|config| self.is_debuggable(config)),
            running: self.running_count(),
            debugging: self.debug_sessions,
            paused: self.debug_paused,
        };
        workspace.update(cx, |workspace, cx| workspace.set_run_widget(state, cx));
    }

    // Debugging: the debugger crate starts sessions; this controller only
    // knows what can be debugged and how many sessions are alive.

    /// Sets which configurations can be debugged. The debugger installs
    /// it; without one nothing is debuggable.
    pub fn set_debuggable(
        &mut self,
        debuggable: impl Fn(&RunConfiguration) -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        self.debuggable = Some(Rc::new(debuggable));
        self.sync_widget(cx);
        cx.notify();
    }

    /// Whether `config` can be debugged.
    pub fn is_debuggable(&self, config: &RunConfiguration) -> bool {
        self.debuggable
            .as_ref()
            .is_some_and(|debuggable| debuggable(config))
    }

    /// Sets how many debug sessions are alive and whether one is
    /// suspended: the Run widget shows Rerun Debug and Stop while any is
    /// alive, and Resume while one is suspended.
    pub fn set_debug_sessions(&mut self, count: usize, paused: bool, cx: &mut Context<Self>) {
        if (self.debug_sessions, self.debug_paused) != (count, paused) {
            self.debug_sessions = count;
            self.debug_paused = paused;
            self.sync_widget(cx);
        }
    }

    /// How many debug sessions are alive.
    pub fn debug_sessions(&self) -> usize {
        self.debug_sessions
    }

    /// Asks the debugger to debug `config`
    /// ([`RunEvent::DebugRequested`]), when it is debuggable.
    pub fn debug(&mut self, config: RunConfiguration, cx: &mut Context<Self>) -> bool {
        let debuggable = self.is_debuggable(&config);
        if debuggable {
            match self.before_launch.clone() {
                Some(hook) => {
                    let ready = hook(cx);
                    cx.spawn(async move |this, cx| {
                        ready.await;
                        this.update(cx, |_, cx| cx.emit(RunEvent::DebugRequested(config)))
                            .ok();
                    })
                    .detach();
                }
                None => cx.emit(RunEvent::DebugRequested(config)),
            }
        }
        debuggable
    }

    /// Sets what runs before every Run and Debug launch, as IntelliJ saves
    /// all documents first (`ExecutionManagerImpl`,
    /// `FileDocumentManager.saveAllDocuments`); the launch waits for its
    /// task.
    pub fn set_before_launch(&mut self, hook: impl Fn(&mut App) -> Task<()> + 'static) {
        self.before_launch = Some(Rc::new(hook));
    }

    /// `Debug` (Shift+F9): debugs the selected configuration.
    pub fn debug_selected(&mut self, cx: &mut Context<Self>) -> bool {
        match self.configurations.selected().cloned() {
            Some(config) => self.debug(config, cx),
            None => false,
        }
    }

    /// Selects the configuration called `name` and debugs it.
    pub fn debug_named(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        self.select_configuration(name, cx);
        match self.configurations.get(name).cloned() {
            Some(config) => self.debug(config, cx),
            None => false,
        }
    }

    /// Debugs a context configuration: it becomes a temporary
    /// configuration (or reuses an equal one) and is selected, as
    /// [`Self::run_context_configuration`] does.
    pub fn debug_context_configuration(
        &mut self,
        config: RunConfiguration,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = self.configurations.use_temporary(config);
        self.configurations_changed(cx);
        match self.configurations.get(&name).cloned() {
            Some(config) => self.debug(config, cx),
            None => false,
        }
    }

    // Runs.

    /// The tabs, in order: id, configuration and status.
    pub fn runs(&self) -> impl Iterator<Item = (RunId, &RunConfiguration, &RunStatus)> {
        self.tabs
            .iter()
            .map(|tab| (tab.id, &tab.configuration, &tab.status))
    }

    pub(crate) fn tabs(&self) -> &[RunTab] {
        &self.tabs
    }

    fn tab(&self, id: RunId) -> Option<&RunTab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn tab_mut(&mut self, id: RunId) -> Option<&mut RunTab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// How many runs are alive.
    pub fn running_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.is_running()).count()
    }

    /// The selected tab of the Run tool window.
    pub fn selected_run(&self) -> Option<RunId> {
        self.selected_tab
    }

    /// Selects a tab.
    pub fn select_run(&mut self, id: RunId, cx: &mut Context<Self>) {
        if self.tab(id).is_some() {
            self.selected_tab = Some(id);
            cx.notify();
        }
    }

    /// The status of a run.
    pub fn status(&self, id: RunId) -> Option<&RunStatus> {
        self.tab(id).map(|tab| &tab.status)
    }

    /// A run's console.
    pub fn console(&self, id: RunId) -> Option<&Entity<ActiveConsole>> {
        self.tab(id).map(|tab| &tab.console)
    }

    /// A run's console text.
    pub fn console_text(&self, id: RunId, cx: &App) -> Option<String> {
        self.console(id).map(|console| console.read(cx).text())
    }

    /// A Cargo test run's results.
    pub fn test_results(&self, id: RunId) -> Option<&Entity<TestResultsView>> {
        self.tab(id).and_then(|tab| tab.tests.as_ref())
    }

    /// Runs the selected configuration.
    pub fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<RunId> {
        let config = self.configurations.selected()?.clone();
        Some(self.run(config, window, cx))
    }

    /// Runs the configuration called `name` and selects it.
    pub fn run_named(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<RunId> {
        self.select_configuration(name, cx);
        let config = self.configurations.get(name)?.clone();
        Some(self.run(config, window, cx))
    }

    /// Runs `config` in its tab: the unpinned tab of the same configuration
    /// is reused, stopping what runs there, as IntelliJ reruns; otherwise a
    /// new tab opens. The Run tool window opens on it.
    pub fn run(
        &mut self,
        config: RunConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunId {
        let id = self.prepare_tab(config, window, cx);
        match self.before_launch.clone() {
            Some(hook) => {
                let ready = hook(cx);
                cx.spawn(async move |this, cx| {
                    ready.await;
                    this.update(cx, |this, cx| this.start(id, cx)).ok();
                })
                .detach();
            }
            None => self.start(id, cx),
        }
        self.show(window, cx);
        id
    }

    /// The configuration Build › Build Project runs: `cargo build` for a
    /// Cargo project or the configured build task for another project.
    pub fn build_configuration(&self) -> Option<RunConfiguration> {
        self.root
            .join("Cargo.toml")
            .is_file()
            .then(|| {
                RunConfiguration::cargo(
                    BUILD_PROJECT,
                    crate::CargoSettings::new(crate::CargoCommand::Build),
                )
            })
            .or_else(|| self.configurations.get("build").cloned())
    }

    /// Build › Build Project (`CompileDirty`): builds the project in a Run
    /// tab, through the same executor as any run. Returns `None` when the
    /// project has no build this can run.
    pub fn build_project(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<RunId> {
        let mut config = self.build_configuration()?;
        if let crate::ConfigurationKind::Cargo(settings) = &mut config.kind {
            settings
                .args
                .extend(crate::build_flags(cx).iter().map(|flag| (*flag).to_owned()));
        }
        Some(self.run(config, window, cx))
    }

    /// Shows a run of `config` whose process produced `output`, without
    /// starting one: the same console and test results a real run would
    /// show, for previews and tests.
    pub fn play(
        &mut self,
        config: RunConfiguration,
        output: Vec<Output>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunId {
        let id = self.prepare_tab(config, window, cx);
        let spec = self.tab(id).map(|tab| tab.configuration.spec(&self.root));
        if let (Some(tab), Some(spec)) = (self.tab_mut(id), spec) {
            tab.status = RunStatus::Running;
            let console = tab.console.clone();
            console.update(cx, |console, cx| {
                console.print_system(&format!("{}\n", spec.display()), cx)
            });
        }
        let generation = self.tab(id).map_or(0, |tab| tab.generation);
        self.on_output(id, generation, output, cx);
        self.show(window, cx);
        id
    }

    /// The tab `config` runs in, emptied for a new run.
    fn prepare_tab(
        &mut self,
        config: RunConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunId {
        let reuse = self
            .tabs
            .iter()
            .position(|tab| !tab.pinned && tab.configuration.name == config.name);
        let tests = config
            .is_cargo_test()
            .then(|| cx.new(|cx| TestResultsView::new(window, cx)));
        let id = match reuse {
            Some(ix) => {
                let tab = &mut self.tabs[ix];
                // The old process is stopped; its output no longer reaches
                // the tab.
                if let Some(process) = tab.process.take() {
                    process.kill();
                }
                if let Some(io) = tab._io.take() {
                    io.detach();
                }
                tab._pump = None;
                tab.generation += 1;
                tab.configuration = config;
                tab.transcript.clear();
                tab.partial = Default::default();
                tab.stopped = false;
                tab.status = RunStatus::Running;
                tab.console.update(cx, |console, cx| console.clear(cx));
                tab.tests = tests;
                tab.id
            }
            None => {
                let id = RunId(self.next_id);
                self.next_id += 1;
                let console = cx.new(|cx| ActiveConsole::new(window, cx));
                self.tabs.push(RunTab {
                    id,
                    generation: 0,
                    configuration: config,
                    console,
                    tests,
                    status: RunStatus::Running,
                    pinned: false,
                    soft_wrap: false,
                    transcript: Vec::new(),
                    partial: Default::default(),
                    stopped: false,
                    process: None,
                    _io: None,
                    _pump: None,
                    _tests: None,
                });
                id
            }
        };
        let subscription = self.test_results(id).cloned().map(|tests| {
            cx.subscribe(&tests, move |this, _, event: &TestResultsEvent, cx| {
                let TestResultsEvent::Selected(selection) = event;
                this.show_test_output(id, selection.clone(), cx);
            })
        });
        if let Some(tab) = self.tab_mut(id) {
            tab._tests = subscription;
        }
        self.selected_tab = Some(id);
        id
    }

    /// Starts the tab's configuration.
    fn start(&mut self, id: RunId, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let Some(tab) = self.tab_mut(id) else {
            return;
        };
        let spec = tab.configuration.spec(&root);
        let generation = tab.generation;
        let console = tab.console.clone();
        // `ProcessHandler.startNotify`: the command line comes first.
        let header = format!("{}\n", spec.display());
        tab.transcript
            .push((ContentType::System, header.clone().into_bytes()));
        console.update(cx, |console, cx| console.print_system(&header, cx));
        let pty_size = tab.configuration.runs_on_pty().then(|| {
            let (cols, rows) = console.read(cx).grid().read(cx).grid_size();
            PtySize::cells(cols, rows)
        });
        match launch(&spec, pty_size, cx) {
            Ok(launched) => {
                if let Some(input) = launched.input {
                    console.update(cx, |console, cx| match pty_size {
                        Some(_) => Console::set_pty_input_handler(console, input, cx),
                        None => Console::set_input_handler(console, input, cx),
                    });
                }
                let output = launched.output;
                tab.process = Some(launched.process);
                tab._io = Some(cx.background_spawn(launched.io));
                tab._pump = Some(cx.spawn(async move |this, cx| {
                    while let Ok(first) = output.recv().await {
                        let mut batch = vec![first];
                        while let Ok(more) = output.try_recv() {
                            batch.push(more);
                        }
                        let alive =
                            this.update(cx, |this, cx| this.on_output(id, generation, batch, cx));
                        if alive.is_err() {
                            break;
                        }
                    }
                }));
                cx.emit(RunEvent::Started(id));
            }
            Err(error) => {
                // `ExecutionException`: "Cannot run program …".
                let message = format!(
                    "Cannot run program \"{}\" (in directory \"{}\"): {error:#}\n",
                    spec.program.display(),
                    spec.cwd.as_deref().unwrap_or(&root).display()
                );
                tab.status = RunStatus::FailedToStart(message.clone().into());
                console.update(cx, |console, cx| {
                    console.feed_stderr(message.as_bytes(), cx)
                });
                let status = tab.status.clone();
                cx.emit(RunEvent::Finished(id, status));
            }
        }
        self.sync_widget(cx);
        cx.notify();
    }

    fn on_output(
        &mut self,
        id: RunId,
        generation: u64,
        batch: Vec<Output>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_mut(id) else {
            return;
        };
        if tab.generation != generation {
            return;
        }
        let console = tab.console.clone();
        let tests = tab.tests.clone();
        let mut finished = None;
        let mut lines = Vec::new();
        for event in batch {
            match event {
                Output::Stdout(bytes) | Output::Stderr(bytes) if bytes.is_empty() => {}
                Output::Stdout(bytes) => {
                    collect_lines(&mut tab.partial[0], &bytes, &mut lines);
                    console.update(cx, |console, cx| console.feed_stdout(&bytes, cx));
                    tab.transcript.push((ContentType::Normal, bytes));
                }
                Output::Stderr(bytes) => {
                    collect_lines(&mut tab.partial[1], &bytes, &mut lines);
                    console.update(cx, |console, cx| console.feed_stderr(&bytes, cx));
                    tab.transcript.push((ContentType::Error, bytes));
                }
                Output::Exited(code) => {
                    for partial in &mut tab.partial {
                        if !partial.is_empty() {
                            lines.push(String::from_utf8_lossy(partial).into_owned());
                            partial.clear();
                        }
                    }
                    finished = Some(code);
                }
            }
        }
        if let Some(tests) = &tests {
            tests.update(cx, |tests, cx| {
                for line in &lines {
                    tests.feed_line(line, cx);
                }
            });
        }
        if let Some(code) = finished {
            let stopped = tab.stopped;
            // `ProcessTerminatedListener`: an empty line, then the code.
            let text = match code {
                Some(code) => format!("\nProcess finished with exit code {code}\n"),
                None if stopped => {
                    "\nProcess finished with exit code 137 (interrupted by signal 9:SIGKILL)\n"
                        .to_owned()
                }
                None => "\nProcess finished with exit code -1\n".to_owned(),
            };
            tab.transcript
                .push((ContentType::System, text.clone().into_bytes()));
            console.update(cx, |console, cx| {
                console.print_system(&text, cx);
                Console::clear_input_handler(console, cx);
            });
            tab.status = RunStatus::Finished(code);
            tab.process = None;
            tab._io = None;
            let status = tab.status.clone();
            if let Some(tests) = &tests {
                tests.update(cx, |tests, cx| tests.finish(stopped, cx));
            }
            cx.emit(RunEvent::Output(id));
            cx.emit(RunEvent::Finished(id, status));
            self.sync_widget(cx);
        } else {
            cx.emit(RunEvent::Output(id));
        }
        cx.notify();
    }

    /// Shows the whole output again, or one test's.
    fn show_test_output(&mut self, id: RunId, selection: TestSelection, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let console = tab.console.clone();
        let transcript = tab.transcript.clone();
        console.update(cx, |console, cx| {
            console.clear(cx);
            match selection {
                TestSelection::All => {
                    for (kind, bytes) in &transcript {
                        match kind {
                            ContentType::Error => console.feed_stderr(bytes, cx),
                            ContentType::System => {
                                console.print_system(&String::from_utf8_lossy(bytes), cx)
                            }
                            _ => console.feed_stdout(bytes, cx),
                        }
                    }
                }
                TestSelection::Test { output, .. } => console.feed_stdout(output.as_bytes(), cx),
            }
        });
    }

    /// Stops a run: its process is killed.
    pub fn stop(&mut self, id: RunId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id)
            && let Some(process) = &tab.process
        {
            tab.stopped = true;
            process.kill();
            cx.notify();
        }
    }

    /// Stops every run.
    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.is_running())
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.stop(id, cx);
        }
    }

    /// Runs a tab's configuration again in it.
    pub fn rerun(&mut self, id: RunId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let config = tab.configuration.clone();
        let pinned = tab.pinned;
        if pinned {
            // A pinned tab is not replaced by a run of its configuration,
            // but Rerun inside it reruns there.
            if let Some(tab) = self.tab_mut(id) {
                tab.pinned = false;
            }
            self.run(config, window, cx);
            if let Some(tab) = self.tab_mut(id) {
                tab.pinned = true;
            }
        } else {
            self.run(config, window, cx);
        }
    }

    /// Closes a tab, stopping its run.
    pub fn close(&mut self, id: RunId, cx: &mut Context<Self>) {
        self.stop(id, cx);
        if let Some(ix) = self.tabs.iter().position(|tab| tab.id == id) {
            let mut tab = self.tabs.remove(ix);
            if let Some(io) = tab._io.take() {
                io.detach();
            }
            if self.selected_tab == Some(id) {
                self.selected_tab = self
                    .tabs
                    .get(ix.min(self.tabs.len().saturating_sub(1)))
                    .map(|tab| tab.id);
            }
            self.sync_widget(cx);
            cx.notify();
        }
    }

    /// Pins or unpins a tab: a pinned tab is not reused by the next run of
    /// its configuration.
    pub fn toggle_pin(&mut self, id: RunId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.pinned = !tab.pinned;
            cx.notify();
        }
    }

    /// Turns a tab's soft wraps on or off.
    pub fn toggle_soft_wrap(&mut self, id: RunId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.soft_wrap = !tab.soft_wrap;
            let (console, on) = (tab.console.clone(), tab.soft_wrap);
            console.update(cx, |console, cx| console.set_soft_wrap(on, cx));
            cx.notify();
        }
    }

    /// Shows the end of a tab's console, which then follows the output
    /// again (Scroll to the End).
    pub fn scroll_to_end(&mut self, id: RunId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            let console = tab.console.clone();
            console.update(cx, |console, cx| console.set_scroll_to_end(true, cx));
            cx.notify();
        }
    }

    /// Empties a tab's console (Clear All).
    pub fn clear(&mut self, id: RunId, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.transcript.clear();
            let console = tab.console.clone();
            console.update(cx, |console, cx| console.clear(cx));
        }
    }

    /// Opens the Run tool window, putting its stripe button there for
    /// good the first time.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stripe_button {
            self.stripe_button = true;
            self.register_tool_window(window, cx);
        }
        if let Some(workspace) = self.workspace.upgrade() {
            let manager = workspace.read(cx).tool_windows().clone();
            manager.update(cx, |manager, cx| manager.show(RUN_TOOL_WINDOW, window, cx));
        }
        cx.notify();
    }

    /// Whether focus is in the Run tool window.
    fn is_tool_window_active(&self, window: &Window, cx: &App) -> bool {
        self.workspace.upgrade().is_some_and(|workspace| {
            workspace
                .read(cx)
                .tool_windows()
                .read(cx)
                .is_active(RUN_TOOL_WINDOW, window, cx)
        })
    }

    // The action handlers.

    /// `Stop` (Ctrl+F2): the selected tab's run when the Run tool window
    /// has focus; otherwise the only run, or a chooser of the live runs
    /// with Stop All (`StopAction`).
    pub fn stop_action(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_tool_window_active(window, cx)
            && let Some(id) = self.selected_tab
            && self.tab(id).is_some_and(RunTab::is_running)
        {
            self.stop(id, cx);
            return;
        }
        let running: Vec<(RunId, RunConfiguration)> = self
            .tabs
            .iter()
            .filter(|tab| tab.is_running())
            .map(|tab| (tab.id, tab.configuration.clone()))
            .collect();
        match running.as_slice() {
            [] => {}
            [(id, _)] => self.stop(*id, cx),
            _ => {
                let controller = cx.weak_entity();
                let position = position.unwrap_or_else(|| popup::default_position(window));
                popup::open_menu(position, window, cx, move |menu, _, _| {
                    stop_menu(menu, &running, controller.clone())
                });
            }
        }
    }

    /// `Rerun` (Ctrl+F5): the selected tab's configuration.
    pub fn rerun_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_tab {
            self.rerun(id, window, cx);
        } else {
            self.run_selected(window, cx);
        }
    }

    /// Where the header's Run widget shows its configuration selector.
    pub(crate) fn run_selector_bounds(&self, cx: &App) -> Option<gpui_kit::Bounds<Pixels>> {
        self.workspace.upgrade()?.read(cx).run_selector_bounds()
    }

    /// `ChooseRunConfiguration`: the run configurations popup at `position`.
    pub fn choose_configuration(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let configs: Vec<(RunConfiguration, bool)> = self
            .configurations
            .all()
            .map(|config| (config.clone(), self.is_debuggable(config)))
            .collect();
        let controller = cx.weak_entity();
        let min_width = ij_theme::ij_px(cx_popup_width(cx), cx);
        popup::open_ij_menu(position, Some(min_width), window, cx, move |menu, _, cx| {
            configurations_menu(menu, &configs, controller, cx)
        });
    }

    /// A one-click debug selector listing only supported configurations.
    pub(crate) fn choose_debug_configuration(&self, window: &mut Window, cx: &mut Context<Self>) {
        let controller = cx.weak_entity();
        popup::open_ij_menu(
            popup::default_position(window),
            None,
            window,
            cx,
            |mut menu, _, cx| {
                for config in self
                    .configurations
                    .all()
                    .filter(|config| self.is_debuggable(config))
                {
                    let controller = controller.clone();
                    let name = config.name.clone();
                    menu = menu.item(MenuItem::new(name.clone()).icon(config.icon()).on_click(
                        move |_, cx| {
                            let _ = controller
                                .update(cx, |controller, cx| controller.debug_named(&name, cx));
                        },
                    ));
                }
                if menu.is_empty() {
                    menu = menu.item(MenuItem::new("No debuggable configurations").disabled(true));
                }
                menu.separator().item(MenuItem::run_action(
                    "editRunConfigurations",
                    "Edit Configurations…",
                    cx,
                ))
            },
        );
    }

    // Editor context.

    /// Follows the active editor: Rust files get run markers, kept up to
    /// date after edits.
    pub fn set_editor(
        &mut self,
        editor: Option<Entity<FileEditor>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = editor.as_ref().map(Entity::entity_id);
        if id == self.marked.as_ref().map(|marked| marked.id) {
            return;
        }
        self.marker_task = None;
        self.marked = editor.and_then(|editor| {
            let path = editor.read(cx).path()?.to_path_buf();
            if path.extension().is_none_or(|ext| ext != "rs") && !crate::js::is_js_file(&path) {
                return None;
            }
            let state = editor.read(cx).editor_state().clone();
            let subscriptions = vec![
                cx.subscribe_in(
                    &editor,
                    window,
                    |this, _, event: &FileEditorEvent, window, cx| match event {
                        FileEditorEvent::LineMarkerClicked { row, position, .. } => {
                            this.open_marker_popup(*row, *position, window, cx)
                        }
                        FileEditorEvent::Loaded => this.schedule_markers(Duration::ZERO, cx),
                        _ => {}
                    },
                ),
                cx.observe(&state, |this, _, cx| {
                    this.schedule_markers(MARKER_DELAY, cx)
                }),
            ];
            Some(MarkedEditor {
                id: editor.entity_id(),
                editor: editor.downgrade(),
                path,
                runnables: Vec::new(),
                _subscriptions: subscriptions,
            })
        });
        self.schedule_markers(Duration::ZERO, cx);
    }

    /// The runnable places of the active editor, as its markers show them.
    pub fn runnables(&self) -> &[Runnable] {
        self.marked.as_ref().map_or(&[], |marked| &marked.runnables)
    }

    /// Recomputes the active editor's run markers: now for `Duration::ZERO`
    /// (a file switch or load), after `delay` otherwise, so typing is
    /// debounced.
    fn schedule_markers(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(editor) = self.marked.as_ref().and_then(|m| m.editor.upgrade()) else {
            return;
        };
        let text = editor.read(cx).editor_state().read(cx).text().to_string();
        let id = editor.entity_id();
        let path = self
            .marked
            .as_ref()
            .map(|marked| marked.path.clone())
            .unwrap_or_default();
        if delay.is_zero() {
            self.marker_task = None;
            self.set_markers(id, runnables_in(&path, &text), cx);
            return;
        }
        self.marker_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let found = cx
                .background_spawn(async move { runnables_in(&path, &text) })
                .await;
            let _ = this.update(cx, |this, cx| this.set_markers(id, found, cx));
        }));
    }

    fn set_markers(&mut self, id: EntityId, found: Vec<Runnable>, cx: &mut Context<Self>) {
        let Some(marked) = self.marked.as_mut().filter(|m| m.id == id) else {
            return;
        };
        if marked.runnables == found {
            return;
        }
        let Some(editor) = marked.editor.upgrade() else {
            return;
        };
        let markers: Vec<_> = found.iter().map(|r| (r.row(), r.icon())).collect();
        marked.runnables = found;
        editor.update(cx, |editor, cx| editor.set_line_markers(markers, cx));
        cx.emit(RunEvent::MarkersChanged);
    }

    /// The configuration running `runnable` of the active file.
    fn configuration_for(&self, runnable: &Runnable) -> Option<RunConfiguration> {
        let marked = self.marked.as_ref()?;
        Some(runnable.configuration(&marked.path, self.cargo.as_ref()))
    }

    /// Runs a context configuration: it becomes a temporary configuration
    /// (or reuses an equal one) and is selected.
    pub fn run_context_configuration(
        &mut self,
        config: RunConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunId {
        let name = self.configurations.use_temporary(config);
        self.configurations_changed(cx);
        let config = self
            .configurations
            .get(&name)
            .cloned()
            .expect("the configuration just added");
        self.run(config, window, cx)
    }

    /// `RunClass` (Ctrl+Shift+F10): runs what is around the caret of the
    /// active Rust editor.
    pub fn run_context(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<RunId> {
        let editor = self.marked.as_ref()?.editor.upgrade()?;
        let state = editor.read(cx).editor_state().read(cx);
        let text = state.text().to_string();
        let offset = state.cursor();
        let path = self.marked.as_ref()?.path.clone();
        let runnable = runnable_at_in(&path, &text, offset)?;
        let config = self.configuration_for(&runnable)?;
        Some(self.run_context_configuration(config, window, cx))
    }

    /// The gutter marker popup (`RunLineMarkerProvider`'s actions).
    fn open_marker_popup(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runnable) = self.runnables().iter().find(|r| r.row() == row).cloned() else {
            return;
        };
        let Some(config) = self.configuration_for(&runnable) else {
            return;
        };
        let controller = cx.weak_entity();
        let debuggable = self.is_debuggable(&config);
        popup::open_menu(position, window, cx, move |menu, _, _| {
            marker_menu(menu, &config, debuggable, controller.clone())
        });
    }
}

impl Drop for RunTab {
    fn drop(&mut self) {
        if let Some(process) = &self.process {
            process.kill();
        }
    }
}

/// Splits `bytes` into complete lines, keeping the rest in `partial`.
fn collect_lines(partial: &mut Vec<u8>, bytes: &[u8], lines: &mut Vec<String>) {
    partial.extend_from_slice(bytes);
    while let Some(end) = partial.iter().position(|b| *b == b'\n') {
        let line: Vec<u8> = partial.drain(..=end).collect();
        let text = String::from_utf8_lossy(&line[..line.len() - 1]);
        lines.push(text.trim_end_matches('\r').to_owned());
    }
}

/// A run's process.
enum RunProcess {
    /// With piped stdio, stderr apart from stdout: Cargo runs.
    Piped(Streaming),
    /// On a pty: shell scripts (see [`RunConfiguration::runs_on_pty`]).
    /// Typed input is written to it from the console.
    Pty(Rc<RefCell<Pty>>),
}

impl RunProcess {
    fn kill(&self) {
        match self {
            Self::Piped(streaming) => streaming.kill(),
            Self::Pty(pty) => pty.borrow().kill(),
        }
    }
}

/// A started process: its output, the future that drives it, and where
/// typed input goes.
struct Launched {
    process: RunProcess,
    output: Receiver<Output>,
    io: futures::future::BoxFuture<'static, ()>,
    input: Option<crate::console::InputHandler>,
}

/// Starts `spec` with piped stdio, or on a pty of `pty_size`.
fn launch(
    spec: &Spec,
    pty_size: Option<PtySize>,
    cx: &mut Context<RunController>,
) -> anyhow::Result<Launched> {
    let Some(size) = pty_size else {
        let mut streaming = process::stream(spec)?;
        let io = std::mem::replace(&mut streaming.io, Box::pin(async {}));
        let output = streaming.output.clone();
        let input = streaming.take_stdin().map(|stdin| stdin_writer(stdin, cx));
        return Ok(Launched {
            process: RunProcess::Piped(streaming),
            output,
            io,
            input,
        });
    };
    // `PtyCommandLine` sets the terminal type the console understands.
    let spec = spec.clone().env("TERM", "xterm-256color");
    let pty = Rc::new(RefCell::new(Pty::spawn(&spec, size)?));
    let events = pty.borrow().events().clone();
    let (tx, output) = smol::channel::unbounded();
    let io = Box::pin(async move {
        while let Ok(event) = events.recv().await {
            let output = match event {
                PtyEvent::Output(bytes) => Output::Stdout(bytes),
                PtyEvent::Exited(code) => {
                    Output::Exited(code.map(|code| i32::try_from(code).unwrap_or(i32::MAX)))
                }
            };
            if tx.send(output).await.is_err() {
                break;
            }
        }
    });
    let writer = Rc::downgrade(&pty);
    let input: crate::console::InputHandler = Rc::new(move |bytes: &[u8], _: &mut App| {
        if let Some(pty) = writer.upgrade()
            && let Err(error) = pty.borrow_mut().write(bytes)
        {
            log::debug!("cannot write to the run's pty: {error:#}");
        }
    });
    Ok(Launched {
        process: RunProcess::Pty(pty),
        output,
        io,
        input: Some(input),
    })
}

/// Writes typed input to the process in the background.
fn stdin_writer(
    mut stdin: smol::process::ChildStdin,
    cx: &mut Context<RunController>,
) -> crate::console::InputHandler {
    let (tx, rx) = smol::channel::unbounded::<Vec<u8>>();
    cx.background_spawn(async move {
        use futures::AsyncWriteExt as _;
        while let Ok(bytes) = rx.recv().await {
            if stdin.write_all(&bytes).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    })
    .detach();
    std::rc::Rc::new(move |bytes: &[u8], _: &mut App| {
        let _ = tx.try_send(bytes.to_vec());
    })
}

/// A configuration row of a popup: its full-color icon and name.
fn config_row(
    icon: ij_assets::IconKey,
    label: SharedString,
) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyElement {
    move |_, cx| {
        let gap = ij_theme::ij_px(cx_run_gap(cx), cx);
        gpui_kit::div()
            .flex()
            .flex_row()
            .items_center()
            .gap(gap)
            .child(IjIcon::new(icon).size(IconSize::Small))
            .child(label.clone())
            .into_any_element()
    }
}

fn cx_run_gap(cx: &App) -> i32 {
    use ij_theme::ActiveIjTheme as _;
    cx.ij_tokens().run().tab_gap()
}

/// The run configurations popup of the redesigned Run widget
/// (`RunConfigurationsActionGroup`): the configurations grouped by type,
/// a separator after each group, then Edit Configurations…. Each
/// configuration row shows its type's icon and opens a submenu: Run,
/// Debug when it can be debugged (IntelliJ hides an executor that cannot
/// run it), a separator and Edit… (`SelectConfigAction.getDefaultChildren`).
///
/// IntelliJ marks no row as the selected configuration: the widget itself
/// shows it.
fn configurations_menu(
    mut menu: IjMenu,
    configs: &[(RunConfiguration, bool)],
    controller: WeakEntity<RunController>,
    cx: &App,
) -> IjMenu {
    // `RunManagerImpl.getConfigurationsGroupedByTypeAndFolder`: one group
    // per type, in the order the types first appear.
    let mut groups: Vec<(&'static str, Vec<&(RunConfiguration, bool)>)> = Vec::new();
    for entry in configs {
        let type_name = entry.0.kind.type_name();
        match groups.iter_mut().find(|(name, _)| *name == type_name) {
            Some((_, group)) => group.push(entry),
            None => groups.push((type_name, vec![entry])),
        }
    }
    for (_, group) in groups {
        for (config, debuggable) in group {
            let debuggable = *debuggable;
            let name = config.name.clone();
            let controller = controller.clone();
            menu = menu.submenu(
                name.clone(),
                Some(config.icon()),
                false,
                move |submenu, _, _| configuration_submenu(submenu, &name, debuggable, &controller),
            );
        }
        menu = menu.separator();
    }
    let edit = controller.clone();
    menu.item(
        MenuItem::run_action("editRunConfigurations", "Edit Configurations…", cx).on_click(
            move |window, cx| {
                if let Some(controller) = edit.upgrade() {
                    crate::dialog::open_edit_configurations(controller, None, window, cx);
                }
            },
        ),
    )
}

/// A configuration row's submenu: Run, Debug, then Edit….
fn configuration_submenu(
    submenu: IjMenu,
    name: &str,
    debuggable: bool,
    controller: &WeakEntity<RunController>,
) -> IjMenu {
    let run_controller = controller.clone();
    let run_name = name.to_owned();
    let submenu = submenu.item(MenuItem::new("Run").icon(icons::run::RUN).on_click(
        move |window, cx| {
            if let Some(controller) = run_controller.upgrade() {
                controller.update(cx, |controller, cx| {
                    controller.run_named(&run_name, window, cx);
                });
            }
        },
    ));
    let submenu = if debuggable {
        let debug_controller = controller.clone();
        let debug_name = name.to_owned();
        submenu.item(
            MenuItem::new("Debug")
                .icon(icons::run::DEBUG)
                .on_click(move |_, cx| {
                    if let Some(controller) = debug_controller.upgrade() {
                        controller.update(cx, |controller, cx| {
                            controller.debug_named(&debug_name, cx);
                        });
                    }
                }),
        )
    } else {
        submenu
    };
    let edit_controller = controller.clone();
    let edit_name = name.to_owned();
    submenu
        .separator()
        .item(MenuItem::new("Edit…").on_click(move |window, cx| {
            if let Some(controller) = edit_controller.upgrade() {
                crate::dialog::open_edit_configurations(
                    controller,
                    Some(edit_name.clone()),
                    window,
                    cx,
                );
            }
        }))
}

fn cx_popup_width(cx: &App) -> i32 {
    use ij_theme::ActiveIjTheme as _;
    cx.ij_tokens().run().popup_width()
}

/// The gutter marker popup: Run 'name' (Ctrl+Shift+F10) and Debug 'name'.
fn marker_menu(
    menu: PopupMenu,
    config: &RunConfiguration,
    debuggable: bool,
    controller: WeakEntity<RunController>,
) -> PopupMenu {
    let run = config.clone();
    let debug = config.clone();
    let debug_controller = controller.clone();
    menu.item(
        gpui_kit::component::menu::PopupMenuItem::element(config_row(
            icons::run::RUN,
            format!("Run '{}'", config.name).into(),
        ))
        .action(actions::RunAction::new("RunClass").boxed_clone())
        .on_click(move |_, window, cx| {
            if let Some(controller) = controller.upgrade() {
                let run = run.clone();
                controller.update(cx, |controller, cx| {
                    controller.run_context_configuration(run, window, cx);
                });
            }
        }),
    )
    .item(
        gpui_kit::component::menu::PopupMenuItem::element(config_row(
            icons::run::DEBUG,
            format!("Debug '{}'", config.name).into(),
        ))
        .disabled(!debuggable)
        .on_click(move |_, _, cx| {
            if let Some(controller) = debug_controller.upgrade() {
                let debug = debug.clone();
                controller.update(cx, |controller, cx| {
                    controller.debug_context_configuration(debug, cx);
                });
            }
        }),
    )
}

/// The Stop chooser: each live run, then Stop All.
fn stop_menu(
    mut menu: PopupMenu,
    running: &[(RunId, RunConfiguration)],
    controller: WeakEntity<RunController>,
) -> PopupMenu {
    for (id, config) in running {
        let id = *id;
        let controller = controller.clone();
        menu = menu.item(
            gpui_kit::component::menu::PopupMenuItem::element(config_row(
                config.icon(),
                config.name.clone().into(),
            ))
            .on_click(move |_, _, cx| {
                if let Some(controller) = controller.upgrade() {
                    controller.update(cx, |controller, cx| controller.stop(id, cx));
                }
            }),
        );
    }
    menu.separator().item(
        gpui_kit::component::menu::PopupMenuItem::new("Stop All").on_click(move |_, _, cx| {
            if let Some(controller) = controller.upgrade() {
                controller.update(cx, |controller, cx| controller.stop_all(cx));
            }
        }),
    )
}
