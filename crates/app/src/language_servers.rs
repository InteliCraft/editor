//! [`LanguageServers`]: the application's language servers and how file
//! editors get attached to them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use editor::FileEditor;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, WeakEntity,
};
use lang_lsp::{LspManagerEvent, LspServerConfig, LspServerManager, ServerKey, ServerStatus};

/// The language servers Intelicraft knows without any plugin.
pub fn builtin_servers() -> Vec<LspServerConfig> {
    vec![
        LspServerConfig::new("rust-analyzer", "rust-analyzer")
            .root_markers(["Cargo.toml", "rust-project.json"]),
    ]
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
    },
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
    _subscription: Subscription,
}

impl EventEmitter<LanguageServersEvent> for LanguageServers {}

impl LanguageServers {
    /// A set of servers started on demand from `configs`.
    pub fn new(configs: Vec<LspServerConfig>, cx: &mut Context<Self>) -> Self {
        let commands = configs
            .iter()
            .map(|config| (config.id().clone(), config.command().to_path_buf()))
            .collect();
        let manager = cx.new(|_| {
            let mut manager = LspServerManager::new();
            for config in configs {
                manager.register_config(config);
            }
            manager
        });
        let subscription = cx.subscribe(&manager, |this, _, event: &LspManagerEvent, cx| {
            if let LspManagerEvent::StatusChanged {
                key,
                status: ServerStatus::Failed(message),
            } = event
            {
                this.report_failure(key, message.clone(), cx);
            }
        });
        Self {
            manager,
            plugin_servers: Vec::new(),
            reported: HashSet::new(),
            commands,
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
        self.commands
            .insert(server_id.clone(), config.command().to_path_buf());
        // A replaced configuration gets a fresh chance to warn.
        self.reported.remove(&server_id);
        self.manager
            .update(cx, |manager, _| manager.register_config(config));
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
        let Some(command) = self.commands.get(&server_id).cloned() else {
            return;
        };
        let key = ServerKey::new(server_id, root);
        let editor = editor.downgrade();
        cx.spawn(async move |this, cx| {
            let lookup_root = key.root().to_path_buf();
            let found = cx
                .background_spawn(async move { executable_exists(&command, &lookup_root) })
                .await;
            if !found {
                let _ = this.update(cx, |this, cx| this.report_missing(&key, cx));
                return;
            }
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

    fn report(
        &mut self,
        key: &ServerKey,
        title: SharedString,
        message: SharedString,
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
