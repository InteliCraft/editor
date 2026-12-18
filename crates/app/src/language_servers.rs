//! [`LanguageServers`]: the application's language servers and how file
//! editors get attached to them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor::FileEditor;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, WeakEntity,
};
use lang_lsp::{
    LanguageServer, LspManagerEvent, LspServerConfig, LspServerManager, ServerKey, ServerStatus,
    StartedServer,
};
use serde_json::json;
use toolchain::ToolDirs;
use toolchain::js::{JsServer, js_server, typescript_server};

/// The id of the TypeScript/JavaScript server (TypeScript 7's
/// `tsc --lsp --stdio`). Its command is resolved per project when it
/// starts: the project's TypeScript 7+, else the pinned one.
pub const TYPESCRIPT_SERVER: &str = "typescript";
/// The id of `deno lsp`, which serves JavaScript and TypeScript in Deno
/// projects instead of [`TYPESCRIPT_SERVER`].
pub const DENO_SERVER: &str = "deno";

/// The language servers Intelicraft knows without any plugin.
pub fn builtin_servers() -> Vec<LspServerConfig> {
    // The Deno extension's defaults, as `deno lsp` expects them.
    let deno = json!({ "enable": true, "lint": true });
    vec![
        LspServerConfig::new("rust-analyzer", "rust-analyzer")
            .root_markers(["Cargo.toml", "rust-project.json"]),
        LspServerConfig::new(TYPESCRIPT_SERVER, "tsc")
            .args(["--lsp", "--stdio"])
            .root_markers(["package.json", "tsconfig.json", "jsconfig.json"]),
        LspServerConfig::new(DENO_SERVER, "deno")
            .args(["lsp"])
            .initialization_options(deno.clone())
            .settings(json!({ "deno": deno }))
            .root_markers(["deno.json", "deno.jsonc"]),
    ]
}

/// Starts a server process; the TypeScript server's command is resolved
/// for the project at `root` first.
fn launch(config: &LspServerConfig, root: &Path) -> anyhow::Result<StartedServer> {
    // A path from Settings › Language Servers runs as given.
    if config.id().as_ref() == TYPESCRIPT_SERVER && config.command() == Path::new("tsc") {
        let server = typescript_server(root, &ToolDirs::detect())
            .ok_or_else(|| anyhow::anyhow!("TypeScript is not installed"))?;
        log::info!(target: "lsp", "TypeScript server for {}: {server:?}", root.display());
        let config = config
            .clone()
            .command_line(server.command(), server.args().iter().cloned());
        return LanguageServer::spawn(config, root);
    }
    LanguageServer::spawn(config.clone(), root)
}

/// What [`LanguageServers::attach`] found for an editor's project.
enum Resolution {
    /// Start (or reuse) this server.
    Use(ServerKey),
    /// The server's executable is missing.
    Missing(ServerKey),
    /// A pinned tool the server needs is not installed; it can be.
    MissingTool(ServerKey, &'static toolchain::Tool),
}

/// Which server serves the project at `root` for `server_id`: Deno
/// projects get `deno lsp` instead of the TypeScript server. Blocking.
fn resolve(server_id: SharedString, command: &Path, root: &Path) -> Resolution {
    let key = |id: SharedString| ServerKey::new(id, root);
    if server_id.as_ref() == TYPESCRIPT_SERVER && command == Path::new("tsc") {
        return match js_server(root, &ToolDirs::detect()) {
            JsServer::Deno(_) => Resolution::Use(key(DENO_SERVER.into())),
            JsServer::TypeScript(_) => Resolution::Use(key(server_id)),
            JsServer::MissingDeno => Resolution::Missing(key(DENO_SERVER.into())),
            JsServer::MissingTypeScript(tool) => Resolution::MissingTool(key(server_id), tool),
        };
    }
    if executable_exists(command, root) {
        Resolution::Use(key(server_id))
    } else {
        Resolution::Missing(key(server_id))
    }
}

/// What [`LanguageServers`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LanguageServersEvent {
    /// A server cannot be used for the project at `root`. Reported once per
    /// server, so the user sees one warning.
    Unavailable {
        /// The server's id, such as `rust-analyzer`.
        server_id: SharedString,
        /// The project the server was wanted for.
        root: PathBuf,
        /// A short title: "rust-analyzer not found".
        title: SharedString,
        /// What to do about it.
        message: SharedString,
        /// The pinned tool that would fix it, offered as an Install
        /// action (`Intelicraft.InstallTool.<name>`).
        install: Option<SharedString>,
    },
    /// A tool was installed (or failed to), on behalf of the project at
    /// `root`.
    ToolInstalled {
        /// The project that asked for it.
        root: PathBuf,
        /// "TypeScript 7.1.2 installed", or "Cannot install TypeScript".
        title: SharedString,
        /// Details; empty on success.
        message: SharedString,
        /// Whether it worked.
        success: bool,
    },
}

/// The action id of the Install link for the pinned tool `name`.
pub fn install_action_id(name: &str) -> String {
    format!("Intelicraft.InstallTool.{name}")
}

/// Settings › Language Servers for one server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerOverride {
    /// Unchecked: the server is never started.
    pub disabled: bool,
    /// The executable to run instead of the configured command.
    pub path: Option<PathBuf>,
}

/// A server a plugin contributed for a language.
struct PluginServer {
    plugin_id: SharedString,
    language_id: SharedString,
    server_id: SharedString,
}

/// Owns the [`LspServerManager`] and connects file editors to the server of
/// their language, one server per (configuration, project root).
///
/// The servers of a language are the ones its `LanguageConfig` names plus
/// those plugins registered for it; the first one with a configuration is
/// used. Looking the executable up and starting the server happen off the
/// UI thread.
pub struct LanguageServers {
    manager: Entity<LspServerManager>,
    plugin_servers: Vec<PluginServer>,
    reported: HashSet<SharedString>,
    commands: HashMap<SharedString, PathBuf>,
    /// Every configuration as registered, with who provided it.
    configs: Vec<(LspServerConfig, SharedString)>,
    /// Settings › Language Servers, by server id.
    overrides: HashMap<SharedString, ServerOverride>,
    /// Editors waiting for a tool to be installed, with their project root.
    pending: Vec<(WeakEntity<FileEditor>, PathBuf)>,
    installing: HashSet<&'static str>,
    _subscription: Subscription,
}

impl EventEmitter<LanguageServersEvent> for LanguageServers {}

/// `workspace/applyEdit`: apply the edit in the active window as one undo
/// group, and tell the server whether it was applied.
fn apply_server_edit(request: lang_lsp::ApplyEditRequest, cx: &mut gpui_kit::App) {
    let Some(window) = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())
    else {
        request.respond(false, Some("no window is open".into()));
        return;
    };
    let params = request.params().clone();
    let label: SharedString = params.label.unwrap_or_else(|| "Edit".into()).into();
    let task = window.update(cx, |_, window, cx| {
        editor::apply_workspace_edit(params.edit, label, window, cx)
    });
    match task {
        Ok(task) => cx
            .spawn(async move |_| match task.await {
                Ok(()) => request.respond(true, None),
                Err(error) => request.respond(false, Some(format!("{error:#}"))),
            })
            .detach(),
        Err(error) => request.respond(false, Some(format!("{error:#}"))),
    }
}

impl LanguageServers {
    /// A set of servers started on demand from `configs`.
    pub fn new(configs: Vec<LspServerConfig>, cx: &mut Context<Self>) -> Self {
        let commands = configs
            .iter()
            .map(|config| (config.id().clone(), config.command().to_path_buf()))
            .collect();
        let registered = configs
            .iter()
            .map(|config| (config.clone(), SharedString::from("Built-in")))
            .collect();
        let manager = cx.new(|_| {
            let mut manager = LspServerManager::with_launcher(Arc::new(launch));
            for config in configs {
                manager.register_config(config);
            }
            manager
        });
        let subscription = cx.subscribe(
            &manager,
            |this, _, event: &LspManagerEvent, cx| match event {
                LspManagerEvent::StatusChanged {
                    key,
                    status: ServerStatus::Failed(message),
                } => this.report_failure(key, message.clone(), cx),
                LspManagerEvent::ApplyEdit { request, .. } => {
                    apply_server_edit(request.clone(), cx)
                }
                _ => {}
            },
        );
        Self {
            manager,
            plugin_servers: Vec::new(),
            reported: HashSet::new(),
            commands,
            configs: registered,
            overrides: HashMap::new(),
            pending: Vec::new(),
            installing: HashSet::new(),
            _subscription: subscription,
        }
    }

    /// The server manager: statuses, progress and diagnostics.
    pub fn manager(&self) -> &Entity<LspServerManager> {
        &self.manager
    }

    /// Adds or replaces a server configuration. With a `language_id` the
    /// server also serves that language, on behalf of `plugin_id`.
    pub fn register_server(
        &mut self,
        config: LspServerConfig,
        contribution: Option<(SharedString, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        let server_id = config.id().clone();
        let origin = contribution.as_ref().map_or_else(
            || SharedString::from("Plugin"),
            |(plugin, _)| plugin.clone(),
        );
        self.configs
            .retain(|(existing, _)| existing.id() != &server_id);
        self.configs.push((config.clone(), origin));
        let config = self.effective(config);
        self.commands
            .insert(server_id.clone(), config.command().to_path_buf());
        // A replaced configuration gets a fresh chance to warn.
        self.reported.remove(&server_id);
        self.manager
            .update(cx, |manager, _| manager.register_config(config));
        cx.notify();
        if let Some((plugin_id, language_id)) = contribution {
            self.plugin_servers.retain(|server| {
                !(server.plugin_id == plugin_id
                    && server.language_id == language_id
                    && server.server_id == server_id)
            });
            self.plugin_servers.push(PluginServer {
                plugin_id,
                language_id,
                server_id,
            });
        }
    }

    /// `config` with the executable Settings sets for it.
    fn effective(&self, config: LspServerConfig) -> LspServerConfig {
        match self
            .overrides
            .get(config.id())
            .and_then(|server| server.path.clone())
        {
            Some(path) => {
                let args = config.arg_list().to_vec();
                config.command_line(path, args)
            }
            None => config,
        }
    }

    /// Applies Settings › Language Servers: disabled servers are not
    /// started for new editors, and a path replaces the configured
    /// command (for servers started from now on).
    pub fn set_overrides(
        &mut self,
        overrides: HashMap<SharedString, ServerOverride>,
        cx: &mut Context<Self>,
    ) {
        if self.overrides == overrides {
            return;
        }
        self.overrides = overrides;
        self.reported.clear();
        let configs: Vec<LspServerConfig> = self
            .configs
            .iter()
            .map(|(config, _)| self.effective(config.clone()))
            .collect();
        for config in configs {
            self.commands
                .insert(config.id().clone(), config.command().to_path_buf());
            self.manager
                .update(cx, |manager, _| manager.register_config(config));
        }
        cx.notify();
    }

    /// Every server, with who provided it ("Built-in" or the plugin id).
    pub fn servers(&self) -> Vec<(LspServerConfig, SharedString)> {
        self.configs.clone()
    }

    /// Whether Settings lets the server `server_id` start.
    pub fn is_enabled(&self, server_id: &str) -> bool {
        !self
            .overrides
            .get(server_id)
            .is_some_and(|server| server.disabled)
    }

    /// The command `server_id` starts with.
    pub fn command_of(&self, server_id: &str) -> Option<&Path> {
        self.commands.get(server_id).map(PathBuf::as_path)
    }

    /// Forgets the language associations `plugin_id` contributed. Running
    /// servers keep running for the editors already attached.
    pub fn remove_plugin(&mut self, plugin_id: &str) {
        self.plugin_servers
            .retain(|server| server.plugin_id.as_ref() != plugin_id);
    }

    /// The id of the server that serves `editor`'s language, if any is
    /// configured.
    pub fn server_for(&self, editor: &FileEditor) -> Option<SharedString> {
        let language = editor.language()?;
        let language_id = language.id().as_str();
        language
            .lsp_server_ids()
            .iter()
            .chain(
                self.plugin_servers
                    .iter()
                    .filter(|server| server.language_id.as_ref() == language_id)
                    .map(|server| &server.server_id),
            )
            .find(|id| self.commands.contains_key(*id))
            .cloned()
    }

    /// Connects `editor` to the server of its language for the project at
    /// `root`, starting the server if needed. Does nothing for a language
    /// without a server. A server that cannot be used is reported once as
    /// [`LanguageServersEvent::Unavailable`].
    pub fn attach(&mut self, editor: &Entity<FileEditor>, root: &Path, cx: &mut Context<Self>) {
        let Some(server_id) = self.server_for(editor.read(cx)) else {
            return;
        };
        if !self.is_enabled(&server_id) {
            return;
        }
        let Some(command) = self.commands.get(&server_id).cloned() else {
            return;
        };
        let editor = editor.downgrade();
        let root = root.to_path_buf();
        cx.spawn(async move |this, cx| {
            let lookup_root = root.clone();
            let resolution = cx
                .background_spawn(async move { resolve(server_id, &command, &lookup_root) })
                .await;
            let key = match resolution {
                // Deno projects get `deno lsp`, which can be off too.
                Resolution::Use(key) | Resolution::Missing(key)
                    if !this
                        .read_with(cx, |this, _| this.is_enabled(key.server_id()))
                        .unwrap_or(false) =>
                {
                    return;
                }
                Resolution::Use(key) => key,
                Resolution::Missing(key) => {
                    let _ = this.update(cx, |this, cx| this.report_missing(&key, cx));
                    return;
                }
                Resolution::MissingTool(key, tool) => {
                    let _ = this.update(cx, |this, cx| {
                        this.pending.push((editor.clone(), root.clone()));
                        this.report_missing_tool(&key, tool, cx);
                    });
                    return;
                }
            };
            let Ok(start) = this.update(cx, |this, cx| {
                this.manager
                    .update(cx, |manager, cx| manager.ensure_server(key.clone(), cx))
            }) else {
                return;
            };
            match start.await {
                Ok(service) => attach_service(&editor, service, cx),
                Err(error) => {
                    let message: SharedString = format!("{error:#}").into();
                    let _ = this.update(cx, |this, cx| this.report_failure(&key, message, cx));
                }
            }
        })
        .detach();
    }

    fn report_missing(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        let server_id = key.server_id().clone();
        let title = format!("{server_id} not found").into();
        let message = format!(
            "Code insight is unavailable: install {server_id} and make sure it is on your PATH, \
             then reopen the file."
        )
        .into();
        self.report(key, title, message, cx);
    }

    fn report_failure(&mut self, key: &ServerKey, reason: SharedString, cx: &mut Context<Self>) {
        let title = format!("Cannot start {}", key.server_id()).into();
        self.report(key, title, reason, cx);
    }

    /// IntelliJ's "<Tool> is not installed" balloon, with Install.
    fn report_missing_tool(
        &mut self,
        key: &ServerKey,
        tool: &'static toolchain::Tool,
        cx: &mut Context<Self>,
    ) {
        if self.installing.contains(tool.name) {
            return;
        }
        let title = format!("{} is not installed", tool.display_name).into();
        let message = format!(
            "Code insight for JavaScript and TypeScript needs the {} {} language server.",
            tool.display_name, tool.version
        )
        .into();
        self.report_with(key, title, message, Some(tool.name.into()), cx);
    }

    /// Installs the pinned tool `name` into the user's tools directory,
    /// then attaches the editors that were waiting for it.
    pub fn install_tool(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(tool) = toolchain::tool(name) else {
            log::warn!("no pinned tool {name}");
            return;
        };
        if !self.installing.insert(tool.name) {
            return;
        }
        let root = self
            .pending
            .first()
            .map(|(_, root)| root.clone())
            .unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_spawn(async move {
                    let dirs = ToolDirs::detect();
                    let target = dirs
                        .user_root()
                        .ok_or_else(|| anyhow::anyhow!("no user data directory"))?;
                    toolchain::install(tool, target)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.installing.remove(tool.name);
                let (title, message, success) = match installed {
                    Ok(dir) => {
                        log::info!("installed {} at {}", tool.name, dir.display());
                        (
                            format!("{} {} installed", tool.display_name, tool.version),
                            String::new(),
                            true,
                        )
                    }
                    Err(error) => (
                        format!("Cannot install {}", tool.display_name),
                        format!("{error:#}"),
                        false,
                    ),
                };
                // A later failure may warn again.
                this.reported.retain(|id| id.as_ref() != TYPESCRIPT_SERVER);
                cx.emit(LanguageServersEvent::ToolInstalled {
                    root,
                    title: title.into(),
                    message: message.into(),
                    success,
                });
                if success {
                    for (editor, root) in std::mem::take(&mut this.pending) {
                        if let Some(editor) = editor.upgrade() {
                            this.attach(&editor, &root, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    fn report(
        &mut self,
        key: &ServerKey,
        title: SharedString,
        message: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.report_with(key, title, message, None, cx);
    }

    fn report_with(
        &mut self,
        key: &ServerKey,
        title: SharedString,
        message: SharedString,
        install: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if !self.reported.insert(key.server_id().clone()) {
            return;
        }
        log::warn!(target: "lsp", "{title}: {message}");
        cx.emit(LanguageServersEvent::Unavailable {
            server_id: key.server_id().clone(),
            root: key.root().to_path_buf(),
            title,
            message,
            install,
        });
    }
}

fn attach_service(
    editor: &WeakEntity<FileEditor>,
    service: std::sync::Arc<lang_lsp::LspLanguageService>,
    cx: &mut gpui_kit::AsyncApp,
) {
    let attached = editor.update(cx, |editor, cx| editor.attach_language_service(service, cx));
    if let Ok(Err(error)) = attached {
        log::warn!(target: "lsp", "cannot attach the language service: {error:#}");
    }
}

/// Whether `command` names something to run: a file when it has a
/// directory part (relative ones resolve against `root`, the server's
/// working directory), else an entry of `PATH`. Blocking.
pub fn executable_exists(command: &Path, root: &Path) -> bool {
    if command.components().count() > 1 {
        return root.join(command).is_file();
    }
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            let candidate = dir.join(command);
            candidate.is_file() || (cfg!(windows) && candidate.with_extension("exe").is_file())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_executables_on_path_and_by_path() {
        let root = std::env::temp_dir();
        assert!(!executable_exists(
            Path::new("intelicraft-no-such-language-server"),
            &root
        ));
        assert!(!executable_exists(Path::new("bin/no-such-server"), &root));
        let exe = std::env::current_exe().unwrap();
        assert!(executable_exists(&exe, &root));
    }
}
