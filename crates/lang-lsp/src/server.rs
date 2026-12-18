//! One running language server: process, initialisation, server→client
//! requests and shutdown.

use std::{
    collections::HashMap,
    ffi::OsString,
    fmt,
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use futures::{AsyncRead, AsyncWrite, future::BoxFuture};
use gpui_kit::SharedString;
use lsp_types::{
    ApplyWorkspaceEditParams, ApplyWorkspaceEditResponse, ClientCapabilities, ClientInfo,
    ConfigurationParams, InitializeParams, InitializeResult, LogMessageParams, OneOf,
    ProgressParams, PublishDiagnosticsParams, Registration, RegistrationParams, ServerCapabilities,
    ServerInfo, ShowMessageParams, UnregistrationParams, WorkspaceFolder,
    notification::{self, Notification as _},
    request::{self, Request as _},
};
use serde_json::{Value, json};
use smol::channel;

use crate::rpc::{Connection, IncomingMessage, ResponseError, error_codes};

/// How a crashed server is restarted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPolicy {
    max_restarts: u32,
    window: Duration,
}

impl RestartPolicy {
    /// Restart at most `max_restarts` times within any `window`.
    pub fn new(max_restarts: u32, window: Duration) -> Self {
        Self {
            max_restarts,
            window,
        }
    }

    /// Never restart.
    pub fn never() -> Self {
        Self::new(0, Duration::ZERO)
    }

    pub fn max_restarts(&self) -> u32 {
        self.max_restarts
    }

    pub fn window(&self) -> Duration {
        self.window
    }
}

impl Default for RestartPolicy {
    /// Three restarts per three minutes, like IntelliJ's LSP support.
    fn default() -> Self {
        Self::new(3, Duration::from_secs(180))
    }
}

/// Counts crashes against a [`RestartPolicy`].
#[derive(Debug, Clone, Default)]
pub struct RestartTracker {
    crashes: Vec<Instant>,
}

impl RestartTracker {
    /// Record a crash at `now`; returns whether the server may restart.
    pub fn record_crash(&mut self, policy: RestartPolicy, now: Instant) -> bool {
        self.crashes
            .retain(|crash| now.saturating_duration_since(*crash) < policy.window);
        self.crashes.push(now);
        self.crashes.len() as u32 <= policy.max_restarts
    }
}

/// How to launch and talk to one kind of language server.
#[derive(Debug, Clone)]
pub struct LspServerConfig {
    id: SharedString,
    command: PathBuf,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    initialization_options: Option<Value>,
    settings: Value,
    root_markers: Vec<String>,
    request_timeout: Option<Duration>,
    restart_policy: RestartPolicy,
}

impl LspServerConfig {
    pub fn new(id: impl Into<SharedString>, command: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            command: command.into(),
            args: Vec::new(),
            env: Vec::new(),
            initialization_options: None,
            settings: Value::Null,
            root_markers: Vec::new(),
            request_timeout: Some(Duration::from_secs(30)),
            restart_policy: RestartPolicy::default(),
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Replaces the command and its arguments, as a launcher does when the
    /// executable depends on the project (a project-local TypeScript).
    pub fn command_line<I, S>(mut self, command: impl Into<PathBuf>, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.command = command.into();
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Sent as `initializationOptions`.
    pub fn initialization_options(mut self, options: Value) -> Self {
        self.initialization_options = Some(options);
        self
    }

    /// The settings tree answered to `workspace/configuration`, looked up by
    /// dotted section (`"rust-analyzer.cargo"`).
    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    /// File names that mark a project root (`"Cargo.toml"`, `".git"`).
    pub fn root_markers<I, S>(mut self, markers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.root_markers
            .extend(markers.into_iter().map(Into::into));
        self
    }

    /// Per-request timeout; `None` waits forever. Defaults to 30 s.
    pub fn request_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.request_timeout = timeout;
        self
    }

    pub fn restart_policy(mut self, policy: RestartPolicy) -> Self {
        self.restart_policy = policy;
        self
    }

    pub fn id(&self) -> &SharedString {
        &self.id
    }

    pub fn command(&self) -> &Path {
        &self.command
    }

    pub fn arg_list(&self) -> &[OsString] {
        &self.args
    }

    pub fn timeout(&self) -> Option<Duration> {
        self.request_timeout
    }

    pub fn policy(&self) -> RestartPolicy {
        self.restart_policy
    }

    /// The nearest ancestor directory of `file` that contains a root marker,
    /// as build tools resolve it. `None` when no ancestor has one.
    pub fn find_root(&self, file: &Path) -> Option<PathBuf> {
        file.ancestors()
            .skip(1)
            .find(|dir| {
                self.root_markers
                    .iter()
                    .any(|marker| dir.join(marker).exists())
            })
            .map(Path::to_path_buf)
    }

    /// The value of a dotted settings section, or `null`.
    pub fn setting(&self, section: Option<&str>) -> Value {
        let Some(section) = section.filter(|s| !s.is_empty()) else {
            return self.settings.clone();
        };
        section
            .split('.')
            .try_fold(&self.settings, |value, key| value.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// Why a server stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerExit {
    status: Option<ExitStatus>,
    requested: bool,
}

impl ServerExit {
    /// The process exit status, when the server was a process.
    pub fn status(&self) -> Option<ExitStatus> {
        self.status
    }

    /// Whether the client asked it to stop (`shutdown`/`exit`). Anything
    /// else is a crash.
    pub fn was_requested(&self) -> bool {
        self.requested
    }
}

/// A `workspace/applyEdit` request waiting for the application. Respond
/// once; if every clone is dropped unanswered, the server is told the edit
/// was not applied.
#[derive(Clone)]
pub struct ApplyEditRequest {
    params: Arc<ApplyWorkspaceEditParams>,
    responder: Arc<ApplyEditResponder>,
}

struct ApplyEditResponder {
    connection: Connection,
    id: crate::rpc::RequestId,
    responded: Mutex<bool>,
}

impl ApplyEditResponder {
    fn respond(&self, response: ApplyWorkspaceEditResponse) {
        let mut responded = self.responded.lock().unwrap_or_else(|e| e.into_inner());
        if !*responded {
            *responded = true;
            let value = serde_json::to_value(response).unwrap_or(Value::Null);
            let _ = self.connection.respond(self.id.clone(), Ok(value));
        }
    }
}

impl Drop for ApplyEditResponder {
    fn drop(&mut self) {
        self.respond(ApplyWorkspaceEditResponse {
            applied: false,
            failure_reason: Some("the edit was not handled".into()),
            failed_change: None,
        });
    }
}

impl ApplyEditRequest {
    pub fn params(&self) -> &ApplyWorkspaceEditParams {
        &self.params
    }

    /// Report the outcome to the server. Later calls are ignored.
    pub fn respond(&self, applied: bool, failure_reason: Option<String>) {
        self.responder.respond(ApplyWorkspaceEditResponse {
            applied,
            failure_reason,
            failed_change: None,
        });
    }
}

impl fmt::Debug for ApplyEditRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApplyEditRequest")
            .field("params", &self.params)
            .finish_non_exhaustive()
    }
}

/// Something the server reported that the application may surface.
#[derive(Debug, Clone)]
pub enum ServerEvent {
    Diagnostics(PublishDiagnosticsParams),
    Progress(ProgressParams),
    LogMessage(LogMessageParams),
    ShowMessage(ShowMessageParams),
    ApplyEdit(ApplyEditRequest),
    /// The server asked the client to re-request something
    /// (`workspace/semanticTokens/refresh`, `workspace/inlayHint/refresh`, …).
    Refresh(String),
    Exited(ServerExit),
}

/// The last lines a server wrote to stderr, for the log and crash reports.
pub type StderrLog = process::LineLog;

struct Shared {
    config: LspServerConfig,
    root: PathBuf,
    connection: Connection,
    capabilities: RwLock<ServerCapabilities>,
    server_info: RwLock<Option<ServerInfo>>,
    registrations: Mutex<HashMap<String, Registration>>,
    stderr: StderrLog,
    shutdown_requested: std::sync::atomic::AtomicBool,
    /// `typeHierarchyProvider` from `initialize`; lsp-types has no field for it.
    type_hierarchy: std::sync::atomic::AtomicBool,
}

/// `initialize` with the result kept as JSON, so capabilities lsp-types
/// doesn't model are still visible.
enum InitializeRaw {}

impl lsp_types::request::Request for InitializeRaw {
    type Params = InitializeParams;
    type Result = Value;
    const METHOD: &'static str = request::Initialize::METHOD;
}

/// A handle to a running language server. Clones share the server.
#[derive(Clone)]
pub struct LanguageServer {
    shared: Arc<Shared>,
}

impl fmt::Debug for LanguageServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanguageServer")
            .field("id", &self.shared.config.id)
            .field("root", &self.shared.root)
            .finish_non_exhaustive()
    }
}

/// The future that drives a server's I/O.
pub type ServerIo = BoxFuture<'static, ()>;

/// A server that has been launched but not yet initialised: the server
/// handle (call [`LanguageServer::initialize`] next), the I/O future (spawn
/// it on a background executor; it finishes after the server exits, having
/// sent [`ServerEvent::Exited`]), and the events the server reports, in order.
pub struct StartedServer {
    server: LanguageServer,
    io: ServerIo,
    events: channel::Receiver<ServerEvent>,
}

impl StartedServer {
    pub fn new(
        server: LanguageServer,
        io: ServerIo,
        events: channel::Receiver<ServerEvent>,
    ) -> Self {
        Self { server, io, events }
    }

    pub fn server(&self) -> &LanguageServer {
        &self.server
    }

    /// Split into the server, its I/O future and its event receiver.
    pub fn into_parts(self) -> (LanguageServer, ServerIo, channel::Receiver<ServerEvent>) {
        (self.server, self.io, self.events)
    }
}

impl fmt::Debug for StartedServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartedServer")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

impl LanguageServer {
    /// Launch `config.command` in `root` with piped stdio.
    pub fn spawn(config: LspServerConfig, root: &Path) -> Result<StartedServer> {
        let mut spec = process::Spec::new(&config.command)
            .args(&config.args)
            .cwd(root);
        for (key, value) in &config.env {
            spec = spec.env(key, value);
        }
        let process::Piped {
            mut child,
            stdin,
            stdout,
            stderr,
        } = process::spawn_piped(&spec)?;

        let started = Self::with_transport(config, root, stdout, stdin);
        let log = started.server.stderr_log();
        let id = started.server.id().clone();
        let stderr_pump = process::for_each_line(stderr, move |line| {
            log::debug!(target: "lsp", "[{id}] {line}");
            log.push(line);
        });
        let io = started.io;
        let events_tx = started.events_sender;
        let server = started.server;
        let shared = server.shared.clone();
        let io = Box::pin(async move {
            futures::future::join(io, stderr_pump).await;
            // Give the process a moment to exit after closing its pipes.
            let status = process::wait_or_kill(&mut child, Duration::from_secs(2)).await;
            let _ = events_tx.try_send(ServerEvent::Exited(ServerExit {
                status,
                requested: shared
                    .shutdown_requested
                    .load(std::sync::atomic::Ordering::Acquire),
            }));
        });
        Ok(StartedServer {
            server,
            io,
            events: started.events,
        })
    }

    /// Talk to a server over an existing byte stream (an in-process server,
    /// a socket). `reader` is the server's output.
    pub fn from_transport<R, W>(
        config: LspServerConfig,
        root: &Path,
        reader: R,
        writer: W,
    ) -> StartedServer
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let started = Self::with_transport(config, root, reader, writer);
        let shared = started.server.shared.clone();
        let events_tx = started.events_sender;
        let io = started.io;
        StartedServer {
            server: started.server,
            io: Box::pin(async move {
                io.await;
                let _ = events_tx.try_send(ServerEvent::Exited(ServerExit {
                    status: None,
                    requested: shared
                        .shutdown_requested
                        .load(std::sync::atomic::Ordering::Acquire),
                }));
            }),
            events: started.events,
        }
    }

    fn with_transport<R, W>(
        config: LspServerConfig,
        root: &Path,
        reader: R,
        writer: W,
    ) -> Transported
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (connection, incoming, connection_io) = Connection::new(reader, writer);
        let (events_tx, events_rx) = channel::unbounded();
        let shared = Arc::new(Shared {
            config,
            root: root.to_path_buf(),
            connection,
            capabilities: RwLock::default(),
            server_info: RwLock::default(),
            registrations: Mutex::default(),
            stderr: StderrLog::default(),
            shutdown_requested: false.into(),
            type_hierarchy: false.into(),
        });
        let dispatcher_shared = shared.clone();
        let dispatcher_events = events_tx.clone();
        let id = shared.config.id.clone();
        let io = Box::pin(async move {
            let (result, ()) = futures::future::join(connection_io, async move {
                while let Ok(message) = incoming.recv().await {
                    handle_incoming(&dispatcher_shared, message, &dispatcher_events);
                }
            })
            .await;
            if let Err(error) = result {
                log::warn!(target: "lsp", "[{id}] connection failed: {error:#}");
            }
        });
        Transported {
            server: LanguageServer { shared },
            io,
            events: events_rx,
            events_sender: events_tx,
        }
    }

    /// Send `initialize` and `initialized`. Must complete before any other
    /// request.
    pub async fn initialize(&self) -> Result<()> {
        let shared = &self.shared;
        let root_uri = lang_api::path_to_uri(&shared.root)?;
        let name = shared
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        #[allow(deprecated)]
        let params = InitializeParams {
            process_id: Some(std::process::id()),
            root_path: Some(shared.root.to_string_lossy().into_owned()),
            root_uri: Some(root_uri.clone()),
            initialization_options: shared.config.initialization_options.clone(),
            capabilities: client_capabilities(),
            workspace_folders: Some(vec![WorkspaceFolder {
                uri: root_uri,
                name,
            }]),
            client_info: Some(ClientInfo {
                name: "Intelicraft".into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            ..Default::default()
        };
        let raw = shared
            .connection
            .request::<InitializeRaw>(params, shared.config.request_timeout)
            .await
            .map_err(|e| anyhow!("{}: initialize failed: {e}", shared.config.id))?;
        let type_hierarchy = raw
            .pointer("/capabilities/typeHierarchyProvider")
            .is_some_and(|value| value != &Value::Bool(false) && !value.is_null());
        shared
            .type_hierarchy
            .store(type_hierarchy, std::sync::atomic::Ordering::Relaxed);
        let result: InitializeResult = serde_json::from_value(raw)
            .map_err(|e| anyhow!("{}: initialize result: {e}", shared.config.id))?;
        *shared
            .capabilities
            .write()
            .unwrap_or_else(|e| e.into_inner()) = result.capabilities;
        *shared
            .server_info
            .write()
            .unwrap_or_else(|e| e.into_inner()) = result.server_info;
        shared
            .connection
            .notify::<notification::Initialized>(lsp_types::InitializedParams {})?;
        Ok(())
    }

    /// `shutdown`, then `exit`, then close the connection. Errors from a
    /// server that is already gone are ignored.
    pub async fn shutdown(&self) {
        let shared = &self.shared;
        shared
            .shutdown_requested
            .store(true, std::sync::atomic::Ordering::Release);
        let timeout = Some(Duration::from_secs(5));
        if let Err(error) = shared
            .connection
            .request::<request::Shutdown>((), timeout)
            .await
        {
            log::debug!(target: "lsp", "[{}] shutdown: {error}", shared.config.id);
        }
        let _ = shared.connection.notify::<notification::Exit>(());
        shared.connection.close();
    }

    pub fn id(&self) -> &SharedString {
        &self.shared.config.id
    }

    pub fn config(&self) -> &LspServerConfig {
        &self.shared.config
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    pub fn connection(&self) -> &Connection {
        &self.shared.connection
    }

    /// The capabilities from `initialize`.
    pub fn capabilities(&self) -> ServerCapabilities {
        self.shared
            .capabilities
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn with_capabilities<T>(&self, f: impl FnOnce(&ServerCapabilities) -> T) -> T {
        f(&self
            .shared
            .capabilities
            .read()
            .unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether `initialize` advertised `typeHierarchyProvider`.
    pub fn supports_type_hierarchy(&self) -> bool {
        self.shared
            .type_hierarchy
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn server_info(&self) -> Option<ServerInfo> {
        self.shared
            .server_info
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Whether the server registered `method` dynamically.
    pub fn has_registration(&self, method: &str) -> bool {
        self.shared
            .registrations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|registration| registration.method == method)
    }

    pub fn stderr_log(&self) -> StderrLog {
        self.shared.stderr.clone()
    }

    pub fn is_running(&self) -> bool {
        !self.shared.connection.is_closed()
    }
}

struct Transported {
    server: LanguageServer,
    io: BoxFuture<'static, ()>,
    events: channel::Receiver<ServerEvent>,
    events_sender: channel::Sender<ServerEvent>,
}

fn handle_incoming(
    shared: &Shared,
    message: IncomingMessage,
    events: &channel::Sender<ServerEvent>,
) {
    match message {
        IncomingMessage::Notification { method, params } => {
            let event = match method.as_str() {
                notification::PublishDiagnostics::METHOD => serde_json::from_value(params)
                    .ok()
                    .map(ServerEvent::Diagnostics),
                notification::Progress::METHOD => serde_json::from_value(params)
                    .ok()
                    .map(ServerEvent::Progress),
                notification::LogMessage::METHOD => serde_json::from_value(params)
                    .ok()
                    .map(ServerEvent::LogMessage),
                notification::ShowMessage::METHOD => serde_json::from_value(params)
                    .ok()
                    .map(ServerEvent::ShowMessage),
                _ => None,
            };
            if let Some(event) = event {
                let _ = events.try_send(event);
            }
        }
        IncomingMessage::Request { id, method, params } => {
            let connection = &shared.connection;
            let result = match method.as_str() {
                request::WorkspaceConfiguration::METHOD => parse::<ConfigurationParams>(params)
                    .map(|params| {
                        Value::Array(
                            params
                                .items
                                .iter()
                                .map(|item| shared.config.setting(item.section.as_deref()))
                                .collect(),
                        )
                    }),
                request::WorkDoneProgressCreate::METHOD => Ok(Value::Null),
                request::RegisterCapability::METHOD => {
                    parse::<RegistrationParams>(params).map(|params| {
                        let mut registrations = shared
                            .registrations
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        for registration in params.registrations {
                            registrations.insert(registration.id.clone(), registration);
                        }
                        Value::Null
                    })
                }
                request::UnregisterCapability::METHOD => {
                    parse::<UnregistrationParams>(params).map(|params| {
                        let mut registrations = shared
                            .registrations
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        for unregistration in params.unregisterations {
                            registrations.remove(&unregistration.id);
                        }
                        Value::Null
                    })
                }
                request::WorkspaceFoldersRequest::METHOD => {
                    let folders = lang_api::path_to_uri(&shared.root).map(|uri| {
                        json!([{ "uri": uri, "name": shared.root.file_name()
                            .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }])
                    });
                    folders
                        .map_err(|e| ResponseError::new(error_codes::INTERNAL_ERROR, e.to_string()))
                }
                request::ApplyWorkspaceEdit::METHOD => {
                    match parse::<ApplyWorkspaceEditParams>(params) {
                        Ok(params) => {
                            let request = ApplyEditRequest {
                                params: Arc::new(params),
                                responder: Arc::new(ApplyEditResponder {
                                    connection: connection.clone(),
                                    id,
                                    responded: Mutex::new(false),
                                }),
                            };
                            // Answered by the application, or on drop.
                            let _ = events.try_send(ServerEvent::ApplyEdit(request));
                            return;
                        }
                        Err(error) => Err(error),
                    }
                }
                request::ShowMessageRequest::METHOD => {
                    if let Ok(params) = serde_json::from_value::<ShowMessageParams>(params) {
                        let _ = events.try_send(ServerEvent::ShowMessage(params));
                    }
                    Ok(Value::Null)
                }
                request::ShowDocument::METHOD => Ok(json!({ "success": false })),
                request::SemanticTokensRefresh::METHOD
                | request::InlayHintRefreshRequest::METHOD
                | request::CodeLensRefresh::METHOD
                | request::WorkspaceDiagnosticRefresh::METHOD
                | request::InlineValueRefreshRequest::METHOD => {
                    let _ = events.try_send(ServerEvent::Refresh(method.clone()));
                    Ok(Value::Null)
                }
                _ => Err(ResponseError::new(
                    error_codes::METHOD_NOT_FOUND,
                    format!("unhandled method {method}"),
                )),
            };
            let _ = connection.respond(id, result);
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, ResponseError> {
    serde_json::from_value(params)
        .map_err(|e| ResponseError::new(error_codes::INVALID_PARAMS, e.to_string()))
}

/// The capabilities this client implements.
pub fn client_capabilities() -> ClientCapabilities {
    let value = json!({
        "general": {
            "positionEncodings": ["utf-16"],
            "staleRequestSupport": {
                "cancel": true,
                "retryOnContentModified": [
                    "textDocument/semanticTokens/full",
                    "textDocument/semanticTokens/range",
                    "textDocument/inlayHint"
                ]
            }
        },
        "window": {
            "workDoneProgress": true,
            "showMessage": { "messageActionItem": { "additionalPropertiesSupport": false } },
            "showDocument": { "support": false }
        },
        "workspace": {
            "applyEdit": true,
            "workspaceEdit": {
                "documentChanges": true,
                "resourceOperations": ["create", "rename", "delete"],
                "failureHandling": "abort"
            },
            "configuration": true,
            "workspaceFolders": true,
            "didChangeConfiguration": { "dynamicRegistration": false },
            "symbol": {
                "symbolKind": { "valueSet": (1..=26).collect::<Vec<_>>() }
            },
            "executeCommand": {},
            "semanticTokens": { "refreshSupport": true },
            "inlayHint": { "refreshSupport": true },
            "diagnostics": { "refreshSupport": true },
            "fileOperations": { "willRename": true, "didRename": false }
        },
        "textDocument": {
            "synchronization": {
                "didSave": true,
                "willSave": false,
                "willSaveWaitUntil": false,
                "dynamicRegistration": false
            },
            "completion": {
                "contextSupport": true,
                "completionItem": {
                    "snippetSupport": true,
                    "commitCharactersSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    "deprecatedSupport": true,
                    "preselectSupport": true,
                    "insertReplaceSupport": true,
                    "labelDetailsSupport": true,
                    "tagSupport": { "valueSet": [1] },
                    "resolveSupport": {
                        "properties": ["documentation", "detail", "additionalTextEdits"]
                    }
                },
                "completionItemKind": { "valueSet": (1..=25).collect::<Vec<_>>() }
            },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "definition": { "linkSupport": true },
            "declaration": { "linkSupport": true },
            "typeDefinition": { "linkSupport": true },
            "implementation": { "linkSupport": true },
            "references": {},
            "documentHighlight": {},
            "signatureHelp": {
                "contextSupport": true,
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": { "labelOffsetSupport": true },
                    "activeParameterSupport": true
                }
            },
            "callHierarchy": {},
            "typeHierarchy": {},
            "documentSymbol": {
                "hierarchicalDocumentSymbolSupport": true,
                "symbolKind": { "valueSet": (1..=26).collect::<Vec<_>>() }
            },
            "codeAction": {
                "codeActionLiteralSupport": {
                    "codeActionKind": {
                        "valueSet": [
                            "", "quickfix", "refactor", "refactor.extract",
                            "refactor.inline", "refactor.rewrite", "source",
                            "source.organizeImports"
                        ]
                    }
                },
                "isPreferredSupport": true,
                "disabledSupport": true,
                "dataSupport": true,
                "resolveSupport": { "properties": ["edit"] }
            },
            "formatting": {},
            "rangeFormatting": {},
            "rename": { "prepareSupport": true },
            "publishDiagnostics": {
                "relatedInformation": true,
                "tagSupport": { "valueSet": [1, 2] },
                "versionSupport": true,
                "codeDescriptionSupport": true,
                "dataSupport": true
            },
            "semanticTokens": {
                "requests": { "range": true, "full": true },
                "tokenTypes": [
                    "namespace", "type", "class", "enum", "interface", "struct",
                    "typeParameter", "parameter", "variable", "property", "enumMember",
                    "event", "function", "method", "macro", "keyword", "modifier",
                    "comment", "string", "number", "regexp", "operator", "decorator"
                ],
                "tokenModifiers": [
                    "declaration", "definition", "readonly", "static", "deprecated",
                    "abstract", "async", "modification", "documentation", "defaultLibrary"
                ],
                "formats": ["relative"],
                "overlappingTokenSupport": false,
                "multilineTokenSupport": false
            },
            "inlayHint": {},
            "diagnostic": { "dynamicRegistration": false, "relatedDocumentSupport": false }
        }
    });
    serde_json::from_value(value).expect("client capabilities are valid")
}

/// Whether an `Option<OneOf<bool, T>>` capability is enabled.
pub(crate) fn one_of_enabled<T>(capability: &Option<OneOf<bool, T>>) -> bool {
    matches!(capability, Some(OneOf::Left(true)) | Some(OneOf::Right(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_tracker_honours_window() {
        let policy = RestartPolicy::new(2, Duration::from_secs(60));
        let mut tracker = RestartTracker::default();
        let t0 = Instant::now();
        assert!(tracker.record_crash(policy, t0));
        assert!(tracker.record_crash(policy, t0 + Duration::from_secs(1)));
        assert!(!tracker.record_crash(policy, t0 + Duration::from_secs(2)));
        // Old crashes age out.
        assert!(tracker.record_crash(policy, t0 + Duration::from_secs(120)));
        assert!(!RestartTracker::default().record_crash(RestartPolicy::never(), t0));
    }

    #[test]
    fn settings_sections() {
        let config = LspServerConfig::new("ra", "rust-analyzer")
            .settings(json!({ "rust-analyzer": { "cargo": { "features": "all" } } }));
        assert_eq!(
            config.setting(Some("rust-analyzer.cargo")),
            json!({ "features": "all" })
        );
        assert_eq!(config.setting(Some("missing.key")), Value::Null);
        assert_eq!(config.setting(None), config.setting(Some("")));
    }

    #[test]
    fn finds_the_nearest_root() {
        let dir = std::env::temp_dir().join(format!("lang-lsp-root-{}", std::process::id()));
        let nested = dir.join("crates/a/src");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        std::fs::write(dir.join("crates/a/Cargo.toml"), "").unwrap();
        let config = LspServerConfig::new("ra", "rust-analyzer").root_markers(["Cargo.toml"]);
        assert_eq!(
            config.find_root(&nested.join("lib.rs")).unwrap(),
            dir.join("crates/a")
        );
        assert_eq!(config.find_root(Path::new("/lib.rs")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn client_capabilities_parse() {
        let caps = client_capabilities();
        let text = caps.text_document.unwrap();
        assert!(
            text.completion
                .unwrap()
                .completion_item
                .unwrap()
                .snippet_support
                == Some(true)
        );
        assert!(text.publish_diagnostics.is_some());
        assert!(text.semantic_tokens.is_some());
        assert!(text.inlay_hint.is_some());
        assert_eq!(caps.window.unwrap().work_done_progress, Some(true));
    }
}
