//! [`LanguageServers`]: the application's language servers and how file
//! editors get attached to them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor::FileEditor;
use gpui_kit::{
    AppContext as _, Context, Entity, EntityId, EventEmitter, IntoElement, Render, SharedString,
    Subscription, Task, WeakEntity, Window, div,
};
use indexmap::IndexMap;
use lang_lsp::{
    LanguageServer, LspManagerEvent, LspServerConfig, LspServerManager, ServerKey, ServerStatus,
};
use plugin_host::LanguageServerOptions;
use toolchain::ToolDirs;

/// The application starts with no language servers. Plugins register them
/// as they activate, independently of the editor's syntax grammars.
pub fn builtin_servers() -> Vec<LspServerConfig> {
    Vec::new()
}

/// One indicator per project. Surface failures before ongoing work so a
/// healthy server cannot hide another language's problem.
pub(crate) struct ServerStatusWidget {
    manager: Entity<LspServerManager>,
    root: PathBuf,
    _subscription: Subscription,
}

impl ServerStatusWidget {
    pub(crate) fn new(
        manager: Entity<LspServerManager>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&manager, |this, _, event, cx| {
            if let LspManagerEvent::StatusChanged { key, .. } = event
                && key.root() == this.root
            {
                cx.notify();
            }
        });
        Self {
            manager,
            root,
            _subscription: subscription,
        }
    }

    fn label(&self, cx: &gpui_kit::App) -> Option<&'static str> {
        self.manager
            .read(cx)
            .servers()
            .filter(|(key, _)| key.root() == self.root)
            .filter_map(|(_, status)| match status {
                ServerStatus::Failed(_) => Some((0, "LSP failed")),
                ServerStatus::Restarting => Some((1, "LSP restarting")),
                ServerStatus::Starting => Some((2, "LSP starting")),
                ServerStatus::Running => Some((3, "LSP running")),
                ServerStatus::Stopped => None,
            })
            .min()
            .map(|(_, label)| label)
    }
}

impl Render for ServerStatusWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(label) = self.label(cx) else {
            return div().into_any_element();
        };
        ij_ui::StatusBarWidget::new("status-language-servers")
            .text(label)
            .tooltip("Open Language Servers")
            .on_click(|_, window, cx| {
                settings::open_settings(settings::SettingsPage::LanguageServers, window, cx)
            })
            .into_any_element()
    }
}

struct Candidate {
    config: LspServerConfig,
    options: LanguageServerOptions,
    custom_command: bool,
}

enum Resolution {
    Use(Box<LspServerConfig>),
    Missing(ServerKey),
    MissingTool(ServerKey, &'static toolchain::Tool),
}

/// File checks and compiler discovery run off the UI thread, once a plugin
/// has registered a server for the language.
fn resolve(
    candidates: Vec<Candidate>,
    root: &Path,
    trusted_locations: Option<&[PathBuf]>,
) -> Option<Resolution> {
    let has_file = |name: &String| root.join(name).is_file();
    let Candidate {
        config,
        options,
        custom_command,
    } = candidates.into_iter().find(|candidate| {
        let options = &candidate.options;
        (options.project_files().is_empty() || options.project_files().iter().any(has_file))
            && !options.exclude_project_files().iter().any(has_file)
    })?;
    let key = ServerKey::new(config.id().clone(), root);
    if !custom_command && let Some(tool) = options.tool() {
        return Some(
            match toolchain::js::compiler_in_locations(
                tool,
                config.command(),
                root,
                &ToolDirs::detect(),
                trusted_locations,
            ) {
                Ok(Some(compiler)) => {
                    let args = config.arg_list().to_vec();
                    Resolution::Use(Box::new(
                        config
                            .command_line(compiler.command(), compiler.args())
                            .args(args),
                    ))
                }
                Ok(None) => Resolution::Missing(key),
                Err(tool) => Resolution::MissingTool(key, tool),
            },
        );
    }
    Some(if executable_exists(config.command(), root) {
        Resolution::Use(Box::new(config))
    } else {
        Resolution::Missing(key)
    })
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

/// Keep shadowed registrations so unloading an override restores its predecessor.
struct Registration {
    config: LspServerConfig,
    origin: SharedString,
    /// Only a plugin registration supplies a language association.
    language: Option<SharedString>,
    options: LanguageServerOptions,
}

/// Remember loaded files even while no provider is installed. Dropping
/// this entry cancels any in-flight executable lookup or service attachment.
struct EditorBinding {
    editor: WeakEntity<FileEditor>,
    root: PathBuf,
    candidates: Vec<SharedString>,
    resolved: Option<SharedString>,
    waiting_for: Option<&'static str>,
    _attach: Option<Task<()>>,
    _release: Subscription,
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
    editors: HashMap<EntityId, EditorBinding>,
    reported: HashSet<ServerKey>,
    /// Registration order determines priority. The last provider of each id wins.
    configs: IndexMap<SharedString, Vec<Registration>>,
    /// Settings › Language Servers, by server id.
    overrides: HashMap<SharedString, ServerOverride>,
    trusted_locations: Option<Vec<PathBuf>>,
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
        Self::with_launcher(configs, Arc::new(LanguageServer::spawn_with_config), cx)
    }

    pub(crate) fn with_launcher(
        configs: Vec<LspServerConfig>,
        launcher: lang_lsp::ServerLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let registered = configs
            .iter()
            .map(|config| {
                (
                    config.id().clone(),
                    vec![Registration {
                        config: config.clone(),
                        origin: "Built-in".into(),
                        language: None,
                        options: Default::default(),
                    }],
                )
            })
            .collect();
        let manager = cx.new(|_| {
            let mut manager = LspServerManager::with_launcher(launcher);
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
                LspManagerEvent::Refresh { key, method }
                    if matches!(
                        method.as_str(),
                        "workspace/inlayHint/refresh" | "workspace/semanticTokens/refresh"
                    ) =>
                {
                    for binding in this.editors.values() {
                        if binding.resolved.as_ref() == Some(key.server_id())
                            && binding.root == key.root()
                            && let Some(editor) = binding.editor.upgrade()
                        {
                            let state = editor.read(cx).editor_state().clone();
                            state.update(cx, |state, cx| state.refresh(cx));
                        }
                    }
                }
                _ => {}
            },
        );
        Self {
            manager,
            editors: HashMap::new(),
            reported: HashSet::new(),
            configs: registered,
            overrides: HashMap::new(),
            trusted_locations: None,
            installing: HashSet::new(),
            _subscription: subscription,
        }
    }

    /// The server manager: statuses, progress and diagnostics.
    pub fn manager(&self) -> &Entity<LspServerManager> {
        &self.manager
    }

    /// Restart just this project's server. If executable discovery or the
    /// initial launch failed, retry discovery for the waiting editors too.
    pub(crate) fn restart(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        if !self.is_enabled(key.server_id()) {
            return;
        }
        self.reported.remove(key);
        let waiting = self
            .editors
            .values()
            .filter(|binding| {
                binding.root == key.root() && binding.resolved.as_ref() == Some(key.server_id())
            })
            .filter_map(|binding| binding.editor.upgrade())
            .filter(|editor| editor.read(cx).language_service().is_none())
            .collect::<Vec<_>>();
        if waiting.is_empty() || self.manager.read(cx).service(key).is_some() {
            self.manager
                .update(cx, |manager, cx| manager.restart_server(key, cx));
        }
        for editor in waiting {
            self.attach(&editor, key.root(), cx);
        }
    }

    /// Adds or replaces a server configuration. With a `language_id` the
    /// server also serves that language, on behalf of `plugin_id`.
    pub fn register_server(
        &mut self,
        config: LspServerConfig,
        contribution: Option<(SharedString, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        self.register_with_options(config, contribution, Default::default(), cx);
    }

    pub(crate) fn register_with_options(
        &mut self,
        config: LspServerConfig,
        contribution: Option<(SharedString, SharedString)>,
        options: LanguageServerOptions,
        cx: &mut Context<Self>,
    ) {
        let id = config.id().clone();
        let (origin, language) = match contribution {
            Some((plugin, language)) => (plugin, Some(language)),
            None => ("Plugin".into(), None),
        };
        let providers = self.configs.entry(id.clone()).or_default();
        providers.retain(|entry| {
            entry.origin != origin || entry.language.is_some() != language.is_some()
        });
        providers.push(Registration {
            config,
            origin,
            language,
            options,
        });
        self.refresh_servers(&[id], cx);
    }

    fn active(&self) -> impl Iterator<Item = &Registration> {
        self.configs
            .values()
            .filter_map(|providers| providers.last())
    }

    fn config(&self, id: &str) -> Option<&LspServerConfig> {
        Some(&self.configs.get(id)?.last()?.config)
    }

    /// Cancel obsolete attachments before stopping their servers. Only
    /// editors whose chosen provider changed need to reconnect.
    fn refresh_servers(&mut self, changed: &[SharedString], cx: &mut Context<Self>) {
        let affected: Vec<_> = self
            .editors
            .values()
            .filter_map(|binding| {
                let editor = binding.editor.upgrade()?;
                let next = self.candidate_ids(editor.read(cx));
                // Keep a selected server connected when a different plugin
                // for this language is enabled or disabled in another project.
                if let Some(selected) = &binding.resolved
                    && next.contains(selected)
                    && !changed.contains(selected)
                {
                    return None;
                }
                let replaced = binding.candidates.iter().any(|id| changed.contains(id));
                (replaced || next != binding.candidates).then(|| (editor, binding.root.clone()))
            })
            .collect();
        for (editor, _) in &affected {
            let id = editor.read(cx).editor_state().entity_id();
            if let Some(binding) = self.editors.remove(&id)
                && binding.resolved.is_some()
            {
                editor.update(cx, |editor, cx| editor.detach_language_service(cx));
            }
        }
        for id in changed {
            self.reported.retain(|key| key.server_id() != id);
            let config = self.config(id).map(|config| self.effective(config.clone()));
            self.manager.update(cx, |manager, cx| {
                manager.unregister_config(id, cx);
                if let Some(config) = config {
                    manager.register_config(config);
                }
            });
        }
        for (editor, root) in affected {
            self.attach(&editor, &root, cx);
        }
        cx.notify();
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

    /// Reconnect affected editors when a server is disabled, re-enabled,
    /// or pointed at a different executable.
    pub fn set_overrides(
        &mut self,
        overrides: HashMap<SharedString, ServerOverride>,
        cx: &mut Context<Self>,
    ) {
        let locations = cx
            .try_global::<settings::SettingsStore>()
            .map(|store| store.settings())
            .filter(|user| user.restrict_local_compilers)
            .map(|user| user.trusted_locations.clone());
        let trust_changed = self.trusted_locations != locations;
        self.trusted_locations = locations;
        let changed: Vec<_> = self
            .configs
            .keys()
            .filter(|id| {
                self.overrides.get(*id) != overrides.get(*id)
                    || (trust_changed
                        && self
                            .configs
                            .get(*id)
                            .and_then(|providers| providers.last())
                            .is_some_and(|provider| {
                                provider.options.tool() == Some(toolchain::js::TYPESCRIPT)
                            }))
            })
            .cloned()
            .collect();
        self.overrides = overrides;
        if !changed.is_empty() {
            self.refresh_servers(&changed, cx);
        }
    }

    /// Every server, with who provided it ("Built-in" or the plugin id).
    pub fn servers(&self) -> Vec<(LspServerConfig, SharedString)> {
        self.active()
            .map(|entry| (entry.config.clone(), entry.origin.clone()))
            .collect()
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
        let config = self.config(server_id)?;
        Some(
            self.overrides
                .get(server_id)
                .and_then(|setting| setting.path.as_deref())
                .unwrap_or_else(|| config.command()),
        )
    }

    /// Remove this plugin's registrations and retire its running servers.
    pub fn remove_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let owns = |entry: &Registration| entry.language.is_some() && entry.origin == plugin_id;
        let mut changed = Vec::new();
        self.configs.retain(|id, providers| {
            if providers.last().is_some_and(owns) {
                changed.push(id.clone());
            }
            providers.retain(|entry| !owns(entry));
            !providers.is_empty()
        });
        if !changed.is_empty() {
            self.refresh_servers(&changed, cx);
        }
    }

    fn candidate_ids(&self, editor: &FileEditor) -> Vec<SharedString> {
        let Some(language) = editor.language() else {
            return Vec::new();
        };
        let id = language.id().as_str();
        let mut ids: Vec<_> = language
            .lsp_server_ids()
            .iter()
            .filter(|id| self.config(id).is_some())
            .cloned()
            .collect();
        for entry in self.active() {
            if (entry.language.as_deref() == Some(id)
                || entry
                    .options
                    .additional_languages()
                    .iter()
                    .any(|other| other == id))
                && !ids.contains(entry.config.id())
            {
                ids.push(entry.config.id().clone());
            }
        }
        ids
    }

    /// The server selected for this editor's language and project, once resolved.
    pub fn server_for(&self, editor: &FileEditor) -> Option<SharedString> {
        self.editors
            .get(&editor.editor_state().entity_id())?
            .resolved
            .clone()
    }

    /// Track the editor even when its plugin hasn't activated yet.
    pub fn attach(&mut self, editor: &Entity<FileEditor>, root: &Path, cx: &mut Context<Self>) {
        let id = editor.read(cx).editor_state().entity_id();
        let ids = self.candidate_ids(editor.read(cx));
        let candidates: Vec<_> = ids
            .iter()
            .filter(|id| self.is_enabled(id))
            .filter_map(|id| {
                let entry = self.configs.get(id)?.last()?;
                Some(Candidate {
                    config: self.effective(entry.config.clone()),
                    options: entry.options.clone(),
                    custom_command: self
                        .overrides
                        .get(id)
                        .is_some_and(|setting| setting.path.is_some()),
                })
            })
            .collect();
        let task = (!candidates.is_empty()).then(|| {
            self.start_attachment(id, editor.downgrade(), root.to_path_buf(), candidates, cx)
        });
        let release = cx.observe_release(editor, move |this, _, _| {
            this.editors.remove(&id);
        });
        self.editors.insert(
            id,
            EditorBinding {
                editor: editor.downgrade(),
                root: root.to_path_buf(),
                candidates: ids,
                resolved: None,
                waiting_for: None,
                _attach: task,
                _release: release,
            },
        );
    }

    fn start_attachment(
        &self,
        id: EntityId,
        editor: WeakEntity<FileEditor>,
        root: PathBuf,
        candidates: Vec<Candidate>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let trusted_locations = self.trusted_locations.clone();
        cx.spawn(async move |this, cx| {
            let lookup_root = root.clone();
            let resolution = cx
                .background_spawn(async move {
                    resolve(candidates, &lookup_root, trusted_locations.as_deref())
                })
                .await;
            let Ok(Some((key, start))) = this.update(cx, |this, cx| {
                let config = match resolution? {
                    Resolution::Use(config) => *config,
                    Resolution::Missing(key) => {
                        this.editors.get_mut(&id)?.resolved = Some(key.server_id().clone());
                        this.report_missing(&key, cx);
                        return None;
                    }
                    Resolution::MissingTool(key, tool) => {
                        this.editors.get_mut(&id)?.resolved = Some(key.server_id().clone());
                        this.editors.get_mut(&id)?.waiting_for = Some(tool.name);
                        this.report_missing_tool(&key, tool, cx);
                        return None;
                    }
                };
                if !this.is_enabled(config.id()) {
                    return None;
                }
                let key = ServerKey::new(config.id().clone(), &root);
                this.editors.get_mut(&id)?.resolved = Some(config.id().clone());
                let start = this.manager.update(cx, |manager, cx| {
                    manager.ensure_project_server(config, &root, cx)
                });
                Some((key, start))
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
            "This project needs {} {} for code insight.",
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
            .editors
            .values()
            .find(|binding| binding.waiting_for == Some(tool.name))
            .map(|binding| binding.root.clone())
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
                let affected: Vec<_> = this
                    .active()
                    .filter(|entry| entry.options.tool() == Some(tool.name))
                    .map(|entry| entry.config.id().clone())
                    .collect();
                for id in affected {
                    this.reported.retain(|key| key.server_id() != &id);
                }
                cx.emit(LanguageServersEvent::ToolInstalled {
                    root,
                    title: title.into(),
                    message: message.into(),
                    success,
                });
                if success {
                    let waiting: Vec<_> = this
                        .editors
                        .values()
                        .filter(|binding| binding.waiting_for == Some(tool.name))
                        .filter_map(|binding| {
                            Some((binding.editor.upgrade()?, binding.root.clone()))
                        })
                        .collect();
                    for (editor, root) in waiting {
                        this.attach(&editor, &root, cx);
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
        if !self.reported.insert(key.clone()) {
            return;
        }
        if self.manager.read(cx).status(key).is_none() {
            self.manager.update(cx, |manager, cx| {
                manager.unavailable(key.clone(), title.clone(), cx)
            });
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
    process::search_path().is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            let candidate = dir.join(command);
            process::is_host_file(&candidate)
                || (cfg!(windows) && candidate.with_extension("exe").is_file())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn unloading_only_retires_the_owning_provider(cx: &mut gpui_kit::TestAppContext) {
        let languages = cx
            .new(|cx| LanguageServers::new(vec![LspServerConfig::new("example", "original")], cx));
        languages.update(cx, |languages, cx| {
            for plugin in ["first", "second"] {
                languages.register_server(
                    LspServerConfig::new("example", plugin),
                    Some((plugin.into(), "example".into())),
                    cx,
                );
            }
            languages.remove_plugin("first", cx);
            assert_eq!(languages.command_of("example"), Some(Path::new("second")));
            languages.remove_plugin("second", cx);
            assert_eq!(languages.command_of("example"), Some(Path::new("original")));
            assert_eq!(languages.servers().len(), 1);
            let restored = languages.manager().read(cx).config("example").unwrap();
            assert_eq!(restored.command(), Path::new("original"));
        });
    }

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
