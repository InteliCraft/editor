//! [`LspServerManager`]: starts language servers on demand, one per
//! (server configuration, project root), restarts them after crashes, and
//! turns what they report into GPUI events.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui_kit::{AppContext as _, Context, EventEmitter, SharedString, Task};
use lang_api::DocumentDiagnostics;
use lsp_types::{
    NumberOrString, ProgressParamsValue, ShowMessageParams, WorkDoneProgress, request::Request as _,
};
use smol::channel;

use crate::{
    server::{
        ApplyEditRequest, LanguageServer, LspServerConfig, RestartTracker, ServerEvent,
        StartedServer,
    },
    service::LspLanguageService,
};

/// Identifies one running server: a configuration id and a project root.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerKey {
    server_id: SharedString,
    root: PathBuf,
}

impl ServerKey {
    pub fn new(server_id: impl Into<SharedString>, root: impl Into<PathBuf>) -> Self {
        Self {
            server_id: server_id.into(),
            root: root.into(),
        }
    }

    pub fn server_id(&self) -> &SharedString {
        &self.server_id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// Lifecycle of a managed server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Starting,
    Running,
    /// Crashed and being started again.
    Restarting,
    /// Stopped on request.
    Stopped,
    /// Failed to start, or crashed more often than its restart policy allows.
    Failed(SharedString),
}

/// One `$/progress` operation in flight, for the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressState {
    title: SharedString,
    message: Option<SharedString>,
    percentage: Option<u32>,
}

impl ProgressState {
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    pub fn message(&self) -> Option<&SharedString> {
        self.message.as_ref()
    }

    pub fn percentage(&self) -> Option<u32> {
        self.percentage
    }
}

/// What the manager reports to the application.
#[derive(Debug, Clone)]
pub enum LspManagerEvent {
    /// New diagnostics for a document (also delivered to the service's
    /// diagnostics subscribers).
    Diagnostics {
        key: ServerKey,
        diagnostics: DocumentDiagnostics,
    },
    /// The set of operations in progress changed; read
    /// [`LspServerManager::progress`].
    ProgressChanged(ServerKey),
    StatusChanged {
        key: ServerKey,
        status: ServerStatus,
    },
    /// `workspace/applyEdit`: apply it and call
    /// [`ApplyEditRequest::respond`]; dropping it unanswered reports failure.
    ApplyEdit {
        key: ServerKey,
        request: ApplyEditRequest,
    },
    /// `window/showMessage` or `window/showMessageRequest`.
    Message {
        key: ServerKey,
        message: ShowMessageParams,
    },
    /// The server asked for a refresh (semantic tokens, inlay hints, …).
    Refresh { key: ServerKey, method: String },
}

/// Launches a server process (or an in-process server in tests).
pub type ServerLauncher =
    Arc<dyn Fn(&LspServerConfig, &Path) -> Result<StartedServer> + Send + Sync>;

type Waiter = oneshot::Sender<Result<Arc<LspLanguageService>, SharedString>>;

struct ServerSlot {
    log: process::LineLog,
    stderr: process::LineLog,
    /// A project-specific command survives crash restarts without changing other roots.
    project_config: Option<LspServerConfig>,
    status: ServerStatus,
    service: Option<Arc<LspLanguageService>>,
    waiters: Vec<Waiter>,
    restarts: RestartTracker,
    /// Increases with every launch; events from older launches are ignored.
    generation: u64,
    progress: BTreeMap<String, ProgressState>,
    _start: Option<Task<()>>,
    _io: Option<Task<()>>,
    _events: Option<Task<()>>,
}

impl ServerSlot {
    fn new() -> Self {
        Self {
            log: process::LineLog::default(),
            stderr: process::LineLog::default(),
            project_config: None,
            status: ServerStatus::Starting,
            service: None,
            waiters: Vec::new(),
            restarts: RestartTracker::default(),
            generation: 0,
            progress: BTreeMap::new(),
            _start: None,
            _io: None,
            _events: None,
        }
    }
}

/// Owns every language server of the application. Create it once with
/// `cx.new(|_| LspServerManager::new())` and subscribe to
/// [`LspManagerEvent`].
pub struct LspServerManager {
    configs: HashMap<SharedString, LspServerConfig>,
    servers: HashMap<ServerKey, ServerSlot>,
    launcher: ServerLauncher,
}

impl EventEmitter<LspManagerEvent> for LspServerManager {}

impl Default for LspServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServerManager {
    /// A manager that launches servers as processes.
    pub fn new() -> Self {
        Self::with_launcher(Arc::new(LanguageServer::spawn_with_config))
    }

    /// A manager that launches servers with `launcher`.
    pub fn with_launcher(launcher: ServerLauncher) -> Self {
        Self {
            configs: HashMap::new(),
            servers: HashMap::new(),
            launcher,
        }
    }

    /// Add or replace a server configuration. Running servers keep their
    /// old configuration until restarted.
    pub fn register_config(&mut self, config: LspServerConfig) {
        self.configs.insert(config.id().clone(), config);
    }

    /// Retire all instances of a configuration, including pending starts.
    /// Remove the slots immediately so a reloaded plugin gets fresh services.
    pub fn unregister_config(&mut self, server_id: &str, cx: &mut Context<Self>) {
        self.configs.remove(server_id);
        let keys: Vec<_> = self
            .servers
            .keys()
            .filter(|key| key.server_id() == server_id)
            .cloned()
            .collect();
        for key in keys {
            let shutdown = self.stop_server(&key, cx);
            let slot = self.servers.remove(&key).expect("key came from servers");
            cx.emit(LspManagerEvent::ProgressChanged(key));
            drain_transport(shutdown, slot._io, cx);
        }
    }

    pub fn config(&self, server_id: &str) -> Option<&LspServerConfig> {
        self.configs.get(server_id)
    }

    /// The project root `server_id` would use for `file`: the nearest
    /// ancestor with a root marker, else the file's directory.
    pub fn root_for(&self, server_id: &str, file: &Path) -> Option<PathBuf> {
        let config = self.configs.get(server_id)?;
        config
            .find_root(file)
            .or_else(|| file.parent().map(Path::to_path_buf))
    }

    pub fn status(&self, key: &ServerKey) -> Option<ServerStatus> {
        self.servers.get(key).map(|slot| slot.status.clone())
    }

    /// The actual launch command for this root, including project-local tools.
    pub fn project_config(&self, key: &ServerKey) -> Option<&LspServerConfig> {
        self.servers
            .get(key)?
            .project_config
            .as_ref()
            .or_else(|| self.config(key.server_id()))
    }

    /// A bounded history of lifecycle events and server messages, followed
    /// by the latest process's stderr. Available after failed starts too.
    pub fn recent_log(&self, key: &ServerKey) -> Vec<String> {
        let Some(slot) = self.servers.get(key) else {
            return Vec::new();
        };
        let mut lines = slot.log.lines();
        lines.extend(
            slot.stderr
                .lines()
                .into_iter()
                .map(|line| format!("[stderr] {line}")),
        );
        lines
    }

    /// Record a project-local executable lookup failure before process launch.
    pub fn unavailable(&mut self, key: ServerKey, reason: SharedString, cx: &mut Context<Self>) {
        if self.servers.contains_key(&key) || !self.configs.contains_key(key.server_id()) {
            return;
        }
        let status = ServerStatus::Failed(reason.clone());
        let mut slot = ServerSlot::new();
        slot.log.push(reason.to_string());
        slot.status = status.clone();
        self.servers.insert(key.clone(), slot);
        cx.emit(LspManagerEvent::StatusChanged { key, status });
    }

    /// Replace one process, keeping the language service and its open
    /// documents alive. Other projects using the same server are unaffected.
    pub fn restart_server(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        let Some(slot) = self.servers.get_mut(key) else {
            return;
        };
        if matches!(
            slot.status,
            ServerStatus::Starting | ServerStatus::Restarting
        ) {
            return;
        }
        slot.restarts = RestartTracker::default();
        slot._events = None;
        if let Some(service) = &slot.service {
            let server = service.server();
            let shutdown = cx.background_spawn(async move { server.shutdown().await });
            drain_transport(shutdown, slot._io.take(), cx);
        }
        slot.progress.clear();
        cx.emit(LspManagerEvent::ProgressChanged(key.clone()));
        self.launch(key.clone(), ServerStatus::Restarting, cx);
    }

    /// The service of a running server.
    pub fn service(&self, key: &ServerKey) -> Option<Arc<LspLanguageService>> {
        let slot = self.servers.get(key)?;
        (slot.status == ServerStatus::Running)
            .then(|| slot.service.clone())
            .flatten()
    }

    pub fn servers(&self) -> impl Iterator<Item = (&ServerKey, &ServerStatus)> {
        self.servers.iter().map(|(key, slot)| (key, &slot.status))
    }

    /// Every operation in progress, for the status bar.
    pub fn progress(&self) -> Vec<(ServerKey, ProgressState)> {
        let mut all: Vec<_> = self
            .servers
            .iter()
            .flat_map(|(key, slot)| {
                slot.progress
                    .values()
                    .map(move |state| (key.clone(), state.clone()))
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    /// The server `server_id` for `file`'s project, started if needed.
    pub fn server_for_file(
        &mut self,
        server_id: &str,
        file: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<Arc<LspLanguageService>>> {
        match self.root_for(server_id, file) {
            Some(root) => self.ensure_server(ServerKey::new(server_id.to_owned(), root), cx),
            None => Task::ready(Err(anyhow!("no language server configuration {server_id}"))),
        }
    }

    /// The running service for `key`, starting the server if it is not
    /// running. Concurrent callers share one start.
    pub fn ensure_server(
        &mut self,
        key: ServerKey,
        cx: &mut Context<Self>,
    ) -> Task<Result<Arc<LspLanguageService>>> {
        self.ensure_with_config(key, None, cx)
    }

    /// Start a registered server with an executable resolved for this root.
    pub fn ensure_project_server(
        &mut self,
        config: LspServerConfig,
        root: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<Arc<LspLanguageService>>> {
        self.ensure_with_config(ServerKey::new(config.id().clone(), root), Some(config), cx)
    }

    fn ensure_with_config(
        &mut self,
        key: ServerKey,
        project_config: Option<LspServerConfig>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Arc<LspLanguageService>>> {
        if !self.configs.contains_key(key.server_id.as_ref()) {
            return Task::ready(Err(anyhow!(
                "no language server configuration {}",
                key.server_id
            )));
        }
        if let Some(service) = self.service(&key) {
            return Task::ready(Ok(service));
        }
        let (tx, rx) = oneshot::channel();
        let slot = self
            .servers
            .entry(key.clone())
            .or_insert_with(ServerSlot::new);
        slot.waiters.push(tx);
        let starting = slot._start.is_some()
            && matches!(
                slot.status,
                ServerStatus::Starting | ServerStatus::Restarting
            );
        if !starting {
            slot.project_config = project_config;
            self.launch(key, ServerStatus::Starting, cx);
        }
        cx.background_spawn(async move {
            match rx.await {
                Ok(result) => result.map_err(|error| anyhow!("{error}")),
                Err(_) => Err(anyhow!("server start was cancelled")),
            }
        })
    }

    /// Shut the server down (`shutdown`, `exit`).
    pub fn stop_server(&mut self, key: &ServerKey, cx: &mut Context<Self>) -> Task<()> {
        let Some(slot) = self.servers.get_mut(key) else {
            return Task::ready(());
        };
        slot.status = ServerStatus::Stopped;
        slot._start = None;
        slot.progress.clear();
        for waiter in slot.waiters.drain(..) {
            let _ = waiter.send(Err("the server was stopped".into()));
        }
        cx.emit(LspManagerEvent::StatusChanged {
            key: key.clone(),
            status: ServerStatus::Stopped,
        });
        match slot.service.as_ref().map(|service| service.server()) {
            Some(server) => cx.background_spawn(async move { server.shutdown().await }),
            None => Task::ready(()),
        }
    }

    fn launch(&mut self, key: ServerKey, status: ServerStatus, cx: &mut Context<Self>) {
        let Some(slot) = self.servers.get_mut(&key) else {
            return;
        };
        let Some(config) = slot
            .project_config
            .as_ref()
            .or_else(|| self.configs.get(key.server_id()))
            .cloned()
        else {
            return;
        };
        slot.generation += 1;
        slot.status = status.clone();
        slot.log
            .push(format!("{status:?} {}", config.command().display()));
        let generation = slot.generation;
        let launcher = self.launcher.clone();
        let task_key = key.clone();
        slot._start = Some(cx.spawn(async move |this, cx| {
            let key = task_key;
            let root = key.root.clone();
            let launched = cx
                .background_spawn(async move { launcher(&config, &root) })
                .await;
            let (server, io, events) = match launched {
                Ok(started) => started.into_parts(),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.finish_start(&key, generation, Err(error), cx)
                    });
                    return;
                }
            };
            let io = cx.background_spawn(io);
            let pumped = this.update(cx, |this, cx| {
                let pump = this.pump_events(key.clone(), generation, events, cx);
                let slot = this.servers.get_mut(&key)?;
                if slot.generation != generation || slot.status == ServerStatus::Stopped {
                    return None;
                }
                slot.stderr = server.stderr_log();
                slot._io = Some(io);
                slot._events = Some(pump);
                Some(())
            });
            if !matches!(pumped, Ok(Some(()))) {
                return;
            }
            let initializing = server.clone();
            let initialized = cx
                .background_spawn(async move { initializing.initialize().await })
                .await
                .map(|()| server);
            let _ = this.update(cx, |this, cx| {
                this.finish_start(&key, generation, initialized, cx)
            });
        }));
        cx.emit(LspManagerEvent::StatusChanged { key, status });
    }

    fn pump_events(
        &mut self,
        key: ServerKey,
        generation: u64,
        events: channel::Receiver<ServerEvent>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let handled = this.update(cx, |this, cx| {
                    this.handle_server_event(&key, generation, event, cx)
                });
                if handled.is_err() {
                    break;
                }
            }
        })
    }

    fn finish_start(
        &mut self,
        key: &ServerKey,
        generation: u64,
        result: Result<LanguageServer>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.servers.get_mut(key) else {
            return;
        };
        if slot.generation != generation || slot.status == ServerStatus::Stopped {
            return;
        }
        slot._start = None;
        let outcome = result.and_then(|server| match &slot.service {
            Some(service) => service.replace_server(server).map(|()| service.clone()),
            None => Ok(Arc::new(LspLanguageService::new(server))),
        });
        let status = match outcome {
            Ok(service) => {
                slot.service = Some(service.clone());
                for waiter in slot.waiters.drain(..) {
                    let _ = waiter.send(Ok(service.clone()));
                }
                ServerStatus::Running
            }
            Err(error) => {
                let message: SharedString = format!("{error:#}").into();
                log::warn!(target: "lsp", "[{}] failed to start: {message}", key.server_id);
                for waiter in slot.waiters.drain(..) {
                    let _ = waiter.send(Err(message.clone()));
                }
                slot._io = None;
                slot._events = None;
                ServerStatus::Failed(message)
            }
        };
        slot.status = status.clone();
        slot.log.push(match &status {
            ServerStatus::Failed(message) => format!("Failed to start. {message}"),
            _ => "Running".to_string(),
        });
        cx.emit(LspManagerEvent::StatusChanged {
            key: key.clone(),
            status,
        });
    }

    fn handle_server_event(
        &mut self,
        key: &ServerKey,
        generation: u64,
        event: ServerEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.servers.get_mut(key) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        match event {
            ServerEvent::Diagnostics(params) => {
                if let Some(service) = &slot.service {
                    service.publish_diagnostics(params.clone());
                }
                cx.emit(LspManagerEvent::Diagnostics {
                    key: key.clone(),
                    diagnostics: DocumentDiagnostics::new(
                        lang_api::DocumentId::from_uri(params.uri),
                        params.version.map(lang_api::DocumentVersion::new),
                        params.diagnostics,
                    ),
                });
            }
            ServerEvent::Progress(params) => {
                let token = match params.token {
                    NumberOrString::Number(n) => n.to_string(),
                    NumberOrString::String(s) => s,
                };
                let ProgressParamsValue::WorkDone(progress) = params.value;
                match progress {
                    WorkDoneProgress::Begin(begin) => {
                        slot.progress.insert(
                            token,
                            ProgressState {
                                title: begin.title.into(),
                                message: begin.message.map(Into::into),
                                percentage: begin.percentage,
                            },
                        );
                    }
                    WorkDoneProgress::Report(report) => {
                        if let Some(state) = slot.progress.get_mut(&token) {
                            if let Some(message) = report.message {
                                state.message = Some(message.into());
                            }
                            if report.percentage.is_some() {
                                state.percentage = report.percentage;
                            }
                        }
                    }
                    WorkDoneProgress::End(_) => {
                        slot.progress.remove(&token);
                    }
                }
                cx.emit(LspManagerEvent::ProgressChanged(key.clone()));
            }
            ServerEvent::LogMessage(params) => {
                slot.log.push(params.message.clone());
                log::info!(target: "lsp", "[{}] {}", key.server_id, params.message);
            }
            ServerEvent::ShowMessage(message) => {
                slot.log.push(message.message.clone());
                cx.emit(LspManagerEvent::Message {
                    key: key.clone(),
                    message,
                });
            }
            ServerEvent::ApplyEdit(request) => cx.emit(LspManagerEvent::ApplyEdit {
                key: key.clone(),
                request,
            }),
            ServerEvent::Refresh(method) => {
                if method == lsp_types::request::WorkspaceDiagnosticRefresh::METHOD
                    && let Some(service) = &slot.service
                {
                    service.refresh_pulled_diagnostics();
                }
                cx.emit(LspManagerEvent::Refresh {
                    key: key.clone(),
                    method,
                })
            }
            ServerEvent::Exited(exit) => {
                let had_progress = !slot.progress.is_empty();
                slot.progress.clear();
                slot._io = None;
                if had_progress {
                    cx.emit(LspManagerEvent::ProgressChanged(key.clone()));
                }
                if exit.was_requested() || slot.status == ServerStatus::Stopped {
                    slot.status = ServerStatus::Stopped;
                    cx.emit(LspManagerEvent::StatusChanged {
                        key: key.clone(),
                        status: ServerStatus::Stopped,
                    });
                    return;
                }
                let policy = self
                    .configs
                    .get(key.server_id.as_ref())
                    .map(|config| config.policy())
                    .unwrap_or_else(crate::RestartPolicy::never);
                let tail = slot_stderr_tail(slot);
                slot.log
                    .push(format!("Unexpected exit ({:?}){tail}", exit.status()));
                log::warn!(
                    target: "lsp",
                    "[{}] exited unexpectedly ({:?}){tail}",
                    key.server_id,
                    exit.status()
                );
                if slot.restarts.record_crash(policy, Instant::now()) {
                    self.launch(key.clone(), ServerStatus::Restarting, cx);
                } else {
                    let status = ServerStatus::Failed(
                        format!("{} keeps crashing and was not restarted", key.server_id).into(),
                    );
                    slot.status = status.clone();
                    cx.emit(LspManagerEvent::StatusChanged {
                        key: key.clone(),
                        status,
                    });
                }
            }
        }
    }
}

// Keep the old transport alive to deliver shutdown and exit. Dropping
// stuck I/O after the timeout kills the child process.
fn drain_transport(shutdown: Task<()>, io: Option<Task<()>>, cx: &mut Context<LspServerManager>) {
    cx.background_spawn(async move {
        shutdown.await;
        if let Some(io) = io {
            smol::future::or(io, async {
                smol::Timer::after(std::time::Duration::from_secs(2)).await;
            })
            .await;
        }
    })
    .detach();
}

fn slot_stderr_tail(slot: &ServerSlot) -> String {
    let Some(service) = &slot.service else {
        return String::new();
    };
    let lines = service.server().stderr_log().lines();
    let tail: Vec<_> = lines.iter().rev().take(5).rev().cloned().collect();
    if tail.is_empty() {
        String::new()
    } else {
        format!("; stderr:\n{}", tail.join("\n"))
    }
}

impl LanguageServer {
    /// [`LanguageServer::spawn`] in the [`ServerLauncher`] shape.
    pub fn spawn_with_config(config: &LspServerConfig, root: &Path) -> Result<StartedServer> {
        Self::spawn(config.clone(), root)
    }
}
