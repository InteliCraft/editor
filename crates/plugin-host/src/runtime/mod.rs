//! The Wasmtime side of the host: one OS thread, `Store` and component
//! instance per plugin.
//!
//! Nothing here touches GPUI. A plugin thread talks to the UI thread only
//! through [`Envelope`]s pushed into a [`Sink`], and is driven only by
//! [`Command`]s; `PluginManager` owns the other end of both.

mod fs;
mod process;
mod state;
mod stdio;

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gpui_kit::SharedString;
use wasmtime::{
    Config, Engine, Store, UpdateDeadline,
    component::{Component, Linker},
};

pub(crate) use fs::GrantedRoot;
use state::{PluginState, wit, wit01, wit02};

use crate::{
    manifest::EditorAccess,
    model::{
        ColorSchemeFragment, EditorEventKind, Grammar, HostError, LanguageQueries, LogLevel,
        LspServerConfig, Notification, PluginMenu, StatusWidget, TextEdit, TextPosition, TextRange,
        ToolWindow,
    },
    rules::SharedGrants,
    schema::SettingsSchema,
    settings::SettingsStore,
    ui::{UiEvent, UiNode},
};

/// How often the engine's epoch advances; the granularity of call deadlines.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// Resource limits applied to every plugin instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxLimits {
    call_timeout: Duration,
    activation_timeout: Duration,
    max_memory_bytes: usize,
    max_table_elements: usize,
    process_timeout: Duration,
    host_request_timeout: Duration,
    max_download_bytes: u64,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            call_timeout: Duration::from_secs(5),
            activation_timeout: Duration::from_secs(10),
            max_memory_bytes: 256 << 20,
            max_table_elements: 100_000,
            process_timeout: Duration::from_secs(30),
            host_request_timeout: Duration::from_secs(30),
            max_download_bytes: 512 << 20,
        }
    }
}

impl SandboxLimits {
    /// Sets how long one call into a plugin (an action, a UI event) may run
    /// before the plugin is interrupted and disabled. Time spent waiting for
    /// the IDE or a child process does not count.
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    /// Sets how long instantiation plus `activate` may run.
    pub fn with_activation_timeout(mut self, timeout: Duration) -> Self {
        self.activation_timeout = timeout;
        self
    }

    /// Sets the cap on each linear memory of a plugin.
    pub fn with_max_memory_bytes(mut self, bytes: usize) -> Self {
        self.max_memory_bytes = bytes;
        self
    }

    /// Sets the cap on the elements of each table of a plugin.
    pub fn with_max_table_elements(mut self, elements: usize) -> Self {
        self.max_table_elements = elements;
        self
    }

    /// Sets how long a process spawned by a plugin may run.
    pub fn with_process_timeout(mut self, timeout: Duration) -> Self {
        self.process_timeout = timeout;
        self
    }

    /// Sets the largest file the host downloads for a plugin. What an
    /// archive unpacks to may be eight times that.
    pub fn with_max_download_bytes(mut self, bytes: u64) -> Self {
        self.max_download_bytes = bytes;
        self
    }

    /// The largest file the host downloads for a plugin.
    pub fn max_download_bytes(&self) -> u64 {
        self.max_download_bytes
    }

    /// Deadline of one call into a plugin.
    pub fn call_timeout(&self) -> Duration {
        self.call_timeout
    }

    /// Deadline of instantiation plus `activate`.
    pub fn activation_timeout(&self) -> Duration {
        self.activation_timeout
    }

    /// Cap on each linear memory.
    pub fn max_memory_bytes(&self) -> usize {
        self.max_memory_bytes
    }

    /// Cap on the elements of each table.
    pub fn max_table_elements(&self) -> usize {
        self.max_table_elements
    }

    /// Time limit of a spawned process.
    pub fn process_timeout(&self) -> Duration {
        self.process_timeout
    }
}

/// A message from a plugin thread to the UI thread.
pub(crate) struct Envelope {
    pub plugin_id: SharedString,
    /// Which activation of the plugin sent it; stale ones are dropped.
    pub generation: u64,
    pub message: Message,
}

pub(crate) enum Message {
    /// `activate` returned successfully.
    Activated,
    /// Something the plugin asked for that needs no answer.
    Effect(Effect),
    /// Something the plugin is blocked on until the UI thread answers.
    Request(Request),
    /// The thread ended: cleanly after `deactivate`, or with the reason the
    /// plugin failed (activation error, trap, deadline).
    Stopped(Option<String>),
}

pub(crate) enum Effect {
    Log(LogLevel, String),
    ActionUnregistered(String),
    RunAction(String),
    Notify(Notification),
    ToolWindowRegistered(ToolWindow),
    ToolWindowContent {
        id: String,
        content: Arc<UiNode>,
    },
    ToolWindowUnregistered(String),
    StatusWidgetSet(StatusWidget),
    StatusWidgetRemoved(String),
    LspServer(LspServerConfig),
    Grammar(Grammar),
    ColorScheme(ColorSchemeFragment),
    SettingChanged(String),
    /// The editor event kinds the plugin is now subscribed to.
    Subscriptions(BTreeSet<EditorEventKind>),
    MenuAdded {
        action_id: String,
        menu: PluginMenu,
        anchor: actions::GroupAnchor,
    },
    MenuRemoved {
        action_id: String,
        menu: PluginMenu,
    },
    /// A download began; setting `cancel` ends it.
    DownloadStarted {
        id: u64,
        title: String,
        cancel: Arc<AtomicBool>,
    },
    DownloadProgress {
        id: u64,
        received: u64,
        total: Option<u64>,
    },
    /// A download ended: the path it produced, or why it failed. Sent from
    /// the download's thread.
    DownloadFinished {
        id: u64,
        outcome: Result<String, String>,
    },
}

/// Where the UI thread sends the answer to a [`Request`].
pub(crate) type Reply<T> = mpsc::SyncSender<Result<T, HostError>>;

pub(crate) enum Request {
    RegisterAction {
        spec: actions::ActionSpec,
        reply: Reply<()>,
    },
    ActiveDocument {
        reply: Reply<Option<String>>,
    },
    ReadText {
        document: String,
        range: Option<TextRange>,
        reply: Reply<String>,
    },
    Selections {
        document: String,
        reply: Reply<Vec<TextRange>>,
    },
    ApplyEdits {
        document: String,
        edits: Vec<TextEdit>,
        reply: Reply<()>,
    },
    OpenFile {
        document: String,
        position: Option<TextPosition>,
        reply: Reply<()>,
    },
    RegisterQueries {
        queries: LanguageQueries,
        reply: Reply<()>,
    },
}

/// Receives every [`Envelope`]; called on plugin threads.
pub(crate) type Sink = Arc<dyn Fn(Envelope) + Send + Sync>;

/// A call from the UI thread into a plugin.
pub(crate) enum Command {
    Action(String),
    UiEvent {
        tool_window_id: String,
        node_id: String,
        event: UiEvent,
    },
    SettingsChanged {
        key: String,
        value: Option<String>,
    },
    /// An editor event the plugin subscribed to (API 0.2 plugins only).
    Event(DeliveredEvent),
    /// A download the plugin started ended (API 0.3 plugins only): the path
    /// it produced, or why it failed.
    DownloadFinished {
        id: u64,
        outcome: Result<String, String>,
    },
    /// Call `deactivate` and end the thread.
    Shutdown,
}

/// An editor event with the text it carries, ready for `on-event`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeliveredEvent {
    DocumentOpened { document: String, text: String },
    DocumentChanged { document: String, text: String },
    DocumentSaved { document: String, text: String },
    ActiveEditorChanged(Option<String>),
}

/// The wall-clock deadline of the guest call in progress.
///
/// The engine's epoch ticks every [`EPOCH_TICK`]; on each tick running guest
/// code calls back into [`Deadline::should_interrupt`].
#[derive(Default)]
pub(crate) struct Deadline {
    at: Mutex<Option<Instant>>,
    tripped: AtomicBool,
}

impl Deadline {
    fn arm(&self, timeout: Duration) {
        self.tripped.store(false, Ordering::SeqCst);
        *self.lock() = Some(Instant::now() + timeout);
    }

    fn disarm(&self) {
        *self.lock() = None;
    }

    /// Pushes the deadline back by time the guest spent blocked on the host.
    fn extend(&self, by: Duration) {
        if let Some(at) = self.lock().as_mut() {
            *at += by;
        }
    }

    fn should_interrupt(&self) -> bool {
        let expired = self.lock().is_some_and(|at| Instant::now() >= at);
        if expired {
            self.tripped.store(true, Ordering::SeqCst);
        }
        expired
    }

    fn has_tripped(&self) -> bool {
        self.tripped.load(Ordering::SeqCst)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A plugin thread's connection to the UI thread.
#[derive(Clone)]
pub(crate) struct HostLink {
    plugin_id: SharedString,
    generation: u64,
    sink: Sink,
    deadline: Arc<Deadline>,
    request_timeout: Duration,
}

impl HostLink {
    fn send(&self, message: Message) {
        (self.sink)(Envelope {
            plugin_id: self.plugin_id.clone(),
            generation: self.generation,
            message,
        });
    }

    pub fn effect(&self, effect: Effect) {
        self.send(Message::Effect(effect));
    }

    /// Sends a request and blocks this (plugin) thread until the UI thread
    /// answers. The wait does not count against the call deadline.
    pub fn request<T>(&self, build: impl FnOnce(Reply<T>) -> Request) -> Result<T, HostError> {
        let (reply, answer) = mpsc::sync_channel(1);
        let started = Instant::now();
        self.send(Message::Request(build(reply)));
        let result = match answer.recv_timeout(self.request_timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(HostError::Failed("the IDE did not answer in time".into()))
            }
            // The UI thread dropped the request: the plugin is being stopped.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(HostError::Failed("the plugin is being stopped".into()))
            }
        };
        self.deadline.extend(started.elapsed());
        result
    }

    /// Runs blocking host work without charging it to the call deadline.
    pub fn untimed<T>(&self, work: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let result = work();
        self.deadline.extend(started.elapsed());
        result
    }
}

/// The shared Wasmtime engine and linker, plus the thread that advances the
/// engine's epoch.
pub(crate) struct PluginEngine {
    engine: Engine,
    linker: Arc<Linker<PluginState>>,
    /// Held by the engine and by every plugin thread. The epoch keeps
    /// ticking while any of them lives, so a plugin that is still running
    /// when the engine is dropped is interrupted by its deadline all the same.
    alive: Arc<()>,
}

impl PluginEngine {
    pub fn new() -> anyhow::Result<Self> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config)?;

        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        state::add_to_linker(&mut linker)?;

        let alive = Arc::new(());
        let ticker_engine = engine.clone();
        let ticker_alive = Arc::downgrade(&alive);
        std::thread::Builder::new()
            .name("plugin-epoch".into())
            .spawn(move || {
                while ticker_alive.strong_count() > 0 {
                    std::thread::sleep(EPOCH_TICK);
                    ticker_engine.increment_epoch();
                }
            })?;

        Ok(Self {
            engine,
            linker: Arc::new(linker),
            alive,
        })
    }
}

/// Everything a plugin thread needs to start one activation.
pub(crate) struct InstanceSpec {
    pub plugin_id: SharedString,
    pub version: String,
    pub generation: u64,
    pub package_dir: PathBuf,
    pub component_path: PathBuf,
    pub roots: Vec<GrantedRoot>,
    pub editor: EditorAccess,
    /// The process and download rules the user granted; the manager changes
    /// them while the plugin runs.
    pub grants: SharedGrants,
    /// The plugin's own data directory, when it has one: where downloads go
    /// and what `$data/` stands for. It exists.
    pub data_dir: Option<PathBuf>,
    /// Where downloads are assembled before they move into `data_dir`.
    pub download_temp: Option<PathBuf>,
    pub process_cwd: Option<PathBuf>,
    pub settings: Arc<SettingsStore>,
    pub schema: Arc<SettingsSchema>,
    pub limits: SandboxLimits,
}

/// The UI thread's handle to a running plugin thread. Dropping it asks the
/// plugin to deactivate; the thread is not joined, so a stuck plugin cannot
/// stall the caller (its call deadline ends it instead).
pub(crate) struct InstanceHandle {
    commands: mpsc::Sender<Command>,
}

impl InstanceHandle {
    /// Queues a call. Returns `false` when the thread has already ended.
    pub fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }
}

impl Drop for InstanceHandle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

/// Starts a plugin on its own thread. Compilation, instantiation and
/// `activate` all happen there; the outcome arrives through `sink` as
/// [`Message::Activated`] or [`Message::Stopped`].
pub(crate) fn spawn_instance(
    engine: &PluginEngine,
    spec: InstanceSpec,
    sink: Sink,
) -> std::io::Result<InstanceHandle> {
    let (commands, inbox) = mpsc::channel();
    let wasm_engine = engine.engine.clone();
    let linker = engine.linker.clone();
    let alive = engine.alive.clone();
    std::thread::Builder::new()
        .name(format!("plugin:{}", spec.plugin_id))
        .spawn(move || {
            let _alive = alive;
            let link = HostLink {
                plugin_id: spec.plugin_id.clone(),
                generation: spec.generation,
                sink,
                deadline: Arc::default(),
                request_timeout: spec.limits.host_request_timeout,
            };
            let outcome = run(&wasm_engine, &linker, spec, link.clone(), inbox);
            link.send(Message::Stopped(outcome.err()));
        })?;
    Ok(InstanceHandle { commands })
}

/// The body of a plugin thread. `Err` carries why the plugin failed.
fn run(
    engine: &Engine,
    linker: &Linker<PluginState>,
    spec: InstanceSpec,
    link: HostLink,
    inbox: mpsc::Receiver<Command>,
) -> Result<(), String> {
    let limits = spec.limits.clone();
    let mut instance = Instance::start(engine, linker, spec, link.clone())?;
    link.send(Message::Activated);

    loop {
        let command = inbox.recv().unwrap_or(Command::Shutdown);
        let timeout = limits.call_timeout;
        match command {
            Command::Action(id) => instance.call("on-action", timeout, |guest, store| {
                every!(guest, |g| g.call_on_action(store, &id))
            })?,
            Command::UiEvent {
                tool_window_id,
                node_id,
                event,
            } => {
                let event = state::ui_event_to_wit(event);
                instance.call("on-ui-event", timeout, |guest, store| {
                    every!(guest, |g| g.call_on_ui_event(
                        store,
                        &tool_window_id,
                        &node_id,
                        &event
                    ))
                })?
            }
            Command::SettingsChanged { key, value } => {
                instance.call("on-settings-changed", timeout, |guest, store| {
                    every!(guest, |g| g.call_on_settings_changed(
                        store,
                        &key,
                        value.as_ref()
                    ))
                })?
            }
            Command::Event(event) => {
                let event = state::editor_event_to_wit(event);
                instance.call("on-event", timeout, |guest, store| match guest {
                    Guests::V03(g) => g.call_on_event(store, &event),
                    Guests::V02(g) => g.call_on_event(store, &event),
                    // 0.1 plugins cannot subscribe, so nothing reaches here.
                    Guests::V01(_) => Ok(()),
                })?
            }
            Command::DownloadFinished { id, outcome } => instance.call(
                "on-download-finished",
                timeout,
                |guest, store| match guest {
                    Guests::V03(g) => g.call_on_download_finished(
                        store,
                        id,
                        outcome.as_deref().map_err(String::as_str),
                    ),
                    // Older plugins cannot start downloads.
                    Guests::V02(_) | Guests::V01(_) => Ok(()),
                },
            )?,
            Command::Shutdown => {
                // The plugin is going away either way; a failing `deactivate`
                // is logged, not reported as a crash.
                if let Err(error) = instance.call("deactivate", timeout, |guest, store| {
                    every!(guest, |g| g.call_deactivate(store))
                }) {
                    link.effect(Effect::Log(LogLevel::Warn, error));
                }
                return Ok(());
            }
        }
    }
}

type Guest = wit::exports::intelicraft::plugin::plugin::Guest;
type Guest02 = wit02::exports::intelicraft::plugin::plugin::Guest;
type Guest01 = wit01::exports::intelicraft::plugin::plugin::Guest;

/// The export interface of a component built against API 0.3, 0.2 and 0.1.
const PLUGIN_EXPORT: &str = "intelicraft:plugin/plugin@0.3.0";
const PLUGIN_EXPORT_02: &str = "intelicraft:plugin/plugin@0.2.0";
const PLUGIN_EXPORT_01: &str = "intelicraft:plugin/plugin@0.1.0";

/// The instantiated world, by the API version the component was built for.
enum World {
    V03(wit::PluginWorld),
    V02(wit02::PluginWorld),
    V01(wit01::PluginWorld),
}

/// The plugin's exports, by API version. The export functions an older
/// version has are the same as their namesakes in the newer ones, over the
/// same Rust types, so [`every!`] calls one on whichever version is there.
enum Guests<'a> {
    V03(&'a Guest),
    V02(&'a Guest02),
    V01(&'a Guest01),
}

/// Runs `$body` with `$g` bound to the guest of any API version.
macro_rules! every {
    ($guest:expr, |$g:ident| $body:expr) => {
        match $guest {
            Guests::V03($g) => $body,
            Guests::V02($g) => $body,
            Guests::V01($g) => $body,
        }
    };
}
use every;

struct Instance {
    store: Store<PluginState>,
    world: World,
    deadline: Arc<Deadline>,
}

impl Instance {
    /// Compiles and instantiates the component and calls `activate`.
    fn start(
        engine: &Engine,
        linker: &Linker<PluginState>,
        spec: InstanceSpec,
        link: HostLink,
    ) -> Result<Self, String> {
        let activation_timeout = spec.limits.activation_timeout;
        let component = Component::from_file(engine, &spec.component_path)
            .map_err(|error| format!("cannot load the component: {error:#}"))?;

        let deadline = link.deadline.clone();
        let context = state::plugin_context(&spec);
        let state = PluginState::new(spec, link).map_err(|error| format!("{error:#}"))?;
        let mut store = Store::new(engine, state);
        store.limiter(|state| state.limits());
        store.set_epoch_deadline(1);
        let callback_deadline = deadline.clone();
        store.epoch_deadline_callback(move |_| {
            Ok(if callback_deadline.should_interrupt() {
                UpdateDeadline::Interrupt
            } else {
                UpdateDeadline::Continue(1)
            })
        });

        let exports: Vec<String> = component
            .component_type()
            .exports(engine)
            .map(|(name, _)| name.to_owned())
            .collect();
        deadline.arm(activation_timeout);
        let world = if exports.iter().any(|name| name == PLUGIN_EXPORT) {
            wit::PluginWorld::instantiate(&mut store, &component, linker).map(World::V03)
        } else if exports.iter().any(|name| name == PLUGIN_EXPORT_02) {
            wit02::PluginWorld::instantiate(&mut store, &component, linker).map(World::V02)
        } else if exports.iter().any(|name| name == PLUGIN_EXPORT_01) {
            wit01::PluginWorld::instantiate(&mut store, &component, linker).map(World::V01)
        } else {
            Err(wasmtime::format_err!(
                "it exports none of `{PLUGIN_EXPORT}`, `{PLUGIN_EXPORT_02}` and `{PLUGIN_EXPORT_01}`"
            ))
        };
        deadline.disarm();
        let world =
            world.map_err(|error| format!("cannot instantiate the component: {error:#}"))?;

        let mut instance = Self {
            store,
            world,
            deadline,
        };
        instance
            .call("activate", activation_timeout, |guest, store| {
                every!(guest, |g| g.call_activate(store, &context))
            })?
            .map_err(|message| format!("activation failed: {message}"))?;
        Ok(instance)
    }

    /// Calls one export under a deadline. `Err` means the plugin trapped or
    /// overran and must not be called again.
    fn call<R>(
        &mut self,
        export: &str,
        timeout: Duration,
        call: impl FnOnce(Guests<'_>, &mut Store<PluginState>) -> wasmtime::Result<R>,
    ) -> Result<R, String> {
        self.deadline.arm(timeout);
        let guests = match &self.world {
            World::V03(world) => Guests::V03(world.intelicraft_plugin_plugin()),
            World::V02(world) => Guests::V02(world.intelicraft_plugin_plugin()),
            World::V01(world) => Guests::V01(world.intelicraft_plugin_plugin()),
        };
        let result = call(guests, &mut self.store);
        self.deadline.disarm();
        result.map_err(|error| {
            if self.deadline.has_tripped() {
                format!(
                    "`{export}` did not finish within {:?} and was interrupted",
                    timeout
                )
            } else {
                format!("`{export}` trapped: {}", root_cause(&error))
            }
        })
    }
}

/// The innermost message of a trap, without the wasm backtrace.
fn root_cause(error: &wasmtime::Error) -> String {
    error.root_cause().to_string()
}
