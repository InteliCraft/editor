//! [`PluginManager`]: the UI-thread owner of every plugin.

use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use actions::{ActionId, ActionRegistry};
use gpui_kit::{Context, EventEmitter, SharedString, Task};
use indexmap::{IndexMap, IndexSet};

use crate::{
    hosts::{EditorHost, LanguageHost, NoEditorHost, NoLanguageHost},
    manifest::{
        EditorAccess, FsAccess, FsRootKind, MANIFEST_FILE_NAME, ManifestError, PluginManifest,
        RequestedCapabilities,
    },
    model::{
        AppearanceFile, ColorSchemeFragment, DeclaredLanguage, EditorEvent, EditorEventKind,
        Grammar, HostError, LanguageGrammar, LanguageQueries, LogLevel, LspServerConfig,
        Notification, PluginMenu, QueryFiles, StatusWidget, ToolWindow,
    },
    package::{InstallError, StagedPackage},
    rules::{CapabilityRule, DATA_PREFIX, GrantedRules, SharedGrants},
    runtime::{
        Command, DeliveredEvent, Effect, Envelope, GrantedRoot, InstanceHandle, InstanceSpec,
        Message, PluginEngine, Request, SandboxLimits, Sink, spawn_instance,
    },
    settings::SettingsStore,
    state::{PermissionGrant, PluginStateFile, STATE_FILE_NAME},
    ui::{UiEvent, UiNode},
};

/// How many messages from plugin threads may wait for the UI thread before
/// the sending plugins block.
const INBOX_CAPACITY: usize = 1024;

/// How long the text of a document must stay unchanged before plugins hear
/// of the change: IntelliJ's `DaemonCodeAnalyzer` reparse delay.
pub const DOCUMENT_CHANGE_DEBOUNCE: Duration = Duration::from_millis(300);

/// Where plugins live and what they may be granted.
#[derive(Clone, Debug, Default)]
pub struct PluginHostConfig {
    plugins_dir: Option<PathBuf>,
    dev_dirs: Vec<PathBuf>,
    data_dir: Option<PathBuf>,
    settings_dir: Option<PathBuf>,
    project_root: Option<PathBuf>,
    state_file: Option<PathBuf>,
    limits: SandboxLimits,
    process_grants: HashSet<String>,
    download_grants: HashSet<String>,
}

impl PluginHostConfig {
    /// A configuration that touches nothing on disk: no plugin directory, no
    /// data directory, in-memory settings. Suits tests.
    pub fn new() -> Self {
        Self::default()
    }

    /// The per-user configuration: plugins in
    /// `<data dir>/intelicraft/plugins/<id>/`, plugin data in
    /// `<data dir>/intelicraft/plugin-data/<id>/` and settings in
    /// `<data dir>/intelicraft/plugin-settings/<id>.json`; the user's
    /// decisions (enabled, permissions) in
    /// `<config dir>/intelicraft/plugin-state.toml`.
    pub fn for_user() -> Self {
        let base = dirs::data_dir().map(|dir| dir.join("intelicraft"));
        Self {
            plugins_dir: base.as_ref().map(|base| base.join("plugins")),
            data_dir: base.as_ref().map(|base| base.join("plugin-data")),
            settings_dir: base.as_ref().map(|base| base.join("plugin-settings")),
            state_file: dirs::config_dir().map(|dir| dir.join("intelicraft").join(STATE_FILE_NAME)),
            ..Self::default()
        }
    }

    /// Sets the file that keeps which plugins are enabled and what they
    /// were granted. Without one, those decisions last for the session.
    pub fn with_state_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.state_file = Some(path.into());
        self
    }

    /// Sets the directory whose subdirectories are plugin packages.
    pub fn with_plugins_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.plugins_dir = Some(dir.into());
        self
    }

    /// Adds one plugin package directory outside the plugins directory, for
    /// plugin development.
    pub fn with_dev_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dev_dirs.push(dir.into());
        self
    }

    /// Sets the parent of the per-plugin data directories.
    pub fn with_data_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(dir.into());
        self
    }

    /// Sets where plugin settings are persisted.
    pub fn with_settings_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.settings_dir = Some(dir.into());
        self
    }

    /// Sets the project root granted to plugins that request it.
    pub fn with_project_root(mut self, dir: impl Into<PathBuf>) -> Self {
        self.project_root = Some(dir.into());
        self
    }

    /// Sets the sandbox limits.
    pub fn with_limits(mut self, limits: SandboxLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Grants one plugin every process rule its manifest asks for, unless
    /// the user answered otherwise.
    pub fn with_process_granted(mut self, plugin_id: impl Into<String>) -> Self {
        self.process_grants.insert(plugin_id.into());
        self
    }

    /// Grants one plugin every download rule its manifest asks for, unless
    /// the user answered otherwise.
    pub fn with_downloads_granted(mut self, plugin_id: impl Into<String>) -> Self {
        self.download_grants.insert(plugin_id.into());
        self
    }

    /// The directory whose subdirectories are plugin packages.
    pub fn plugins_dir(&self) -> Option<&Path> {
        self.plugins_dir.as_deref()
    }

    /// The file that keeps the user's decisions about plugins.
    pub fn state_file(&self) -> Option<&Path> {
        self.state_file.as_deref()
    }

    /// The sandbox limits.
    pub fn limits(&self) -> &SandboxLimits {
        &self.limits
    }
}

/// Where a plugin is in its lifecycle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    /// Known but not running.
    Disabled,
    /// Being compiled, instantiated and activated on its thread.
    Loading,
    /// Running.
    Active,
    /// Stopped by the host: activation failed, it trapped, or it overran a
    /// call deadline. The message is fit to show to the user. Enable it
    /// again to retry.
    Failed(SharedString),
}

/// One row of the Settings > Plugins page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    manifest: Arc<PluginManifest>,
    dir: PathBuf,
    status: PluginStatus,
}

impl PluginInfo {
    /// The plugin's id.
    pub fn id(&self) -> &str {
        self.manifest.id()
    }

    /// The validated manifest: name, version, description, requested
    /// capabilities.
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// The package directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Lifecycle state.
    pub fn status(&self) -> &PluginStatus {
        &self.status
    }

    /// Whether the plugin is running or starting.
    pub fn is_enabled(&self) -> bool {
        matches!(self.status, PluginStatus::Loading | PluginStatus::Active)
    }
}

/// A directory that looked like a plugin but could not be registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryError {
    dir: PathBuf,
    error: PluginError,
}

impl DiscoveryError {
    /// The offending package directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What is wrong with it.
    pub fn error(&self) -> &PluginError {
        &self.error
    }
}

/// Why a [`PluginManager`] operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginError {
    /// The manifest is missing or invalid.
    Manifest(ManifestError),
    /// No plugin with this id is known.
    UnknownPlugin(String),
    /// Another package directory already provides this id.
    DuplicateId {
        /// The contested id.
        id: String,
        /// The directory that registered it first.
        existing: PathBuf,
    },
    /// The plugin is running; disable it first.
    StillEnabled(String),
    /// The runtime could not start the plugin.
    Runtime(String),
    /// Installing, updating or uninstalling a package failed.
    Install(InstallError),
    /// The plugin was not installed into the plugins directory (it is a
    /// development package) and cannot be updated or uninstalled here.
    NotInstalled(String),
    /// The value does not fit the setting's `[settings]` field.
    InvalidSetting(String),
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Manifest(error) => error.fmt(f),
            Self::UnknownPlugin(id) => write!(f, "no plugin has the id `{id}`"),
            Self::DuplicateId { id, existing } => write!(
                f,
                "the plugin id `{id}` is already provided by {}",
                existing.display()
            ),
            Self::StillEnabled(id) => write!(f, "the plugin `{id}` is enabled; disable it first"),
            Self::Runtime(message) => write!(f, "cannot start the plugin: {message}"),
            Self::Install(error) => error.fmt(f),
            Self::NotInstalled(id) => write!(
                f,
                "the plugin `{id}` is a development package outside the plugins directory"
            ),
            Self::InvalidSetting(message) => message.fmt(f),
        }
    }
}

impl std::error::Error for PluginError {}

impl From<ManifestError> for PluginError {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

impl From<InstallError> for PluginError {
    fn from(error: InstallError) -> Self {
        Self::Install(error)
    }
}

/// A download the host is running for a plugin.
#[derive(Clone, Debug)]
pub struct PluginDownload {
    plugin_id: SharedString,
    id: u64,
    title: SharedString,
    received: u64,
    total: Option<u64>,
    cancel: Arc<AtomicBool>,
}

impl PluginDownload {
    /// The plugin that asked for it.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Its id, as the plugin knows it.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The text for the background-task indicator.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Bytes received so far.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// The size the server announced, if it did.
    pub fn total(&self) -> Option<u64> {
        self.total
    }

    /// How far along it is, 0 to 100, when the size is known.
    pub fn percentage(&self) -> Option<u8> {
        let total = self.total.filter(|total| *total > 0)?;
        Some((self.received.min(total) * 100 / total) as u8)
    }
}

/// A plugin asks for capabilities the user has to allow: process or
/// download rules not answered yet, or more than the version it replaces
/// asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRequest {
    plugin_id: SharedString,
    plugin_name: SharedString,
    capabilities: RequestedCapabilities,
    update: bool,
}

impl PermissionRequest {
    /// Asks again about an installed plugin's capabilities (the Plugins
    /// page's "Review Permissions…").
    pub fn for_plugin(
        plugin_id: SharedString,
        plugin_name: SharedString,
        capabilities: RequestedCapabilities,
    ) -> Self {
        Self {
            plugin_id,
            plugin_name,
            capabilities,
            update: false,
        }
    }

    /// The plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Its display name.
    pub fn plugin_name(&self) -> &SharedString {
        &self.plugin_name
    }

    /// Everything the plugin asks for.
    pub fn capabilities(&self) -> &RequestedCapabilities {
        &self.capabilities
    }

    /// Whether an update asks for more than the version it replaced.
    pub fn is_update(&self) -> bool {
        self.update
    }

    /// The process and download rules the user answers one by one, in
    /// manifest order: processes first.
    pub fn rules(&self) -> Vec<CapabilityRule> {
        capability_rules(&self.capabilities)
    }
}

/// Every rule `capabilities` asks for: processes, then downloads.
fn capability_rules(capabilities: &RequestedCapabilities) -> Vec<CapabilityRule> {
    capabilities
        .process_rules()
        .iter()
        .cloned()
        .map(CapabilityRule::Process)
        .chain(
            capabilities
                .download_rules()
                .iter()
                .cloned()
                .map(CapabilityRule::Download),
        )
        .collect()
}

/// What [`PluginManager::install`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    plugin_id: SharedString,
    previous_version: Option<semver::Version>,
    permission: Option<PermissionRequest>,
}

impl InstallOutcome {
    /// The installed plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// The version it replaced, for an update.
    pub fn previous_version(&self) -> Option<&semver::Version> {
        self.previous_version.as_ref()
    }

    /// Capabilities to ask the user about, if any.
    pub fn permission(&self) -> Option<&PermissionRequest> {
        self.permission.as_ref()
    }
}

/// What [`PluginManager`] emits. The workspace subscribes and renders tool
/// windows, status widgets and notifications; `lang-lsp` and the editor pick
/// up the language contributions.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PluginEvent {
    /// The list of known plugins changed (discovery, unload).
    PluginsChanged,
    /// A plugin moved to another [`PluginStatus`].
    StatusChanged {
        /// The plugin.
        plugin_id: SharedString,
        /// Its new status.
        status: PluginStatus,
    },
    /// A plugin action was added to the [`ActionRegistry`].
    ActionRegistered {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The action's id in the registry.
        action_id: ActionId,
    },
    /// A plugin action was removed from the [`ActionRegistry`].
    ActionUnregistered {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The removed id.
        action_id: ActionId,
    },
    /// A plugin registered a tool window; it has no content yet.
    ToolWindowRegistered {
        /// The tool window.
        tool_window: ToolWindow,
    },
    /// A plugin replaced a tool window's content.
    ToolWindowContentChanged {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The tool window's id within the plugin.
        tool_window_id: SharedString,
        /// The new tree.
        content: Arc<UiNode>,
    },
    /// A tool window went away (unregistered, or its plugin stopped).
    ToolWindowUnregistered {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The tool window's id within the plugin.
        tool_window_id: SharedString,
    },
    /// A status bar widget was added or updated.
    StatusWidgetChanged {
        /// The widget's new state.
        widget: StatusWidget,
    },
    /// A status bar widget went away.
    StatusWidgetRemoved {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The widget's id within the plugin.
        widget_id: SharedString,
    },
    /// A plugin asks for a balloon notification.
    NotificationRequested {
        /// The requesting plugin.
        plugin_id: SharedString,
        /// What to show.
        notification: Notification,
    },
    /// A plugin registered a language server.
    LspServerRegistered {
        /// How to start it.
        config: LspServerConfig,
    },
    /// A plugin registered a tree-sitter grammar.
    GrammarRegistered {
        /// The grammar.
        grammar: Grammar,
    },
    /// A plugin registered a color scheme fragment.
    ColorSchemeRegistered {
        /// The fragment.
        fragment: ColorSchemeFragment,
    },
    /// A plugin's manifest declares a language (`[[languages]]`).
    LanguageDeclared {
        /// The language.
        language: DeclaredLanguage,
    },
    /// A plugin registered extra tree-sitter queries for a language.
    QueriesRegistered {
        /// The queries.
        queries: LanguageQueries,
    },
    /// A plugin's manifest declares an IntelliJ theme (`[[themes]]`).
    ThemeDeclared {
        /// The `.theme.json`.
        theme: AppearanceFile,
    },
    /// A plugin's manifest declares an editor color scheme
    /// (`[[color-schemes]]`).
    ColorSchemeFileDeclared {
        /// The `.icls` or scheme `.xml`.
        scheme: AppearanceFile,
    },
    /// A plugin stopped; drop all its language and appearance contributions.
    LanguageContributionsRemoved {
        /// The stopped plugin.
        plugin_id: SharedString,
    },
    /// A plugin added an action to a menu or took one out; menus read
    /// their additions from the [`ActionRegistry`] when they open.
    MenuContributionsChanged {
        /// The contributing plugin.
        plugin_id: SharedString,
        /// The menu.
        menu: PluginMenu,
    },
    /// A setting of a plugin changed, from the plugin or from Settings.
    SettingChanged {
        /// The plugin.
        plugin_id: SharedString,
        /// The changed key.
        key: SharedString,
    },
    /// A download the host runs for a plugin started, progressed or ended;
    /// read [`PluginManager::downloads`].
    DownloadsChanged {
        /// The plugin.
        plugin_id: SharedString,
    },
    /// The user changed which rules a plugin is granted.
    PermissionsChanged {
        /// The plugin.
        plugin_id: SharedString,
    },
    /// A plugin logged a line (also forwarded to the `log` crate).
    Log {
        /// The plugin.
        plugin_id: SharedString,
        /// Severity.
        level: LogLevel,
        /// The line.
        message: SharedString,
    },
}

struct PluginEntry {
    info: PluginInfo,
    /// Identifies the current activation; messages from older ones are stale.
    generation: u64,
    handle: Option<InstanceHandle>,
    settings: Arc<SettingsStore>,
    actions: Vec<ActionId>,
    tool_windows: IndexMap<SharedString, ToolWindow>,
    status_widgets: IndexMap<SharedString, StatusWidget>,
    lsp_servers: Vec<LspServerConfig>,
    grammars: Vec<Grammar>,
    color_schemes: Vec<ColorSchemeFragment>,
    /// What the manifest declares, applied while the plugin is enabled.
    declared_languages: Vec<DeclaredLanguage>,
    queries: Vec<LanguageQueries>,
    themes: Vec<AppearanceFile>,
    scheme_files: Vec<AppearanceFile>,
    /// The editor events the running plugin subscribed to.
    subscriptions: BTreeSet<EditorEventKind>,
    /// The menus the running plugin added its actions to.
    menu_entries: Vec<(ActionId, PluginMenu)>,
    /// The rules the running plugin is held to, changed in place when the
    /// user changes a grant.
    grants: SharedGrants,
    /// The downloads the host is running for it.
    downloads: IndexMap<u64, PluginDownload>,
}

/// Discovers, runs and supervises plugins, and holds everything they
/// contribute.
///
/// Create it once with `cx.new(|cx| PluginManager::new(config, cx))` after
/// `actions::init`. Each enabled plugin runs on its own thread; this entity
/// receives what plugins ask for, applies it on the UI thread and emits a
/// [`PluginEvent`]. Nothing here blocks on a plugin.
pub struct PluginManager {
    config: PluginHostConfig,
    engine: Option<PluginEngine>,
    editor: Rc<dyn EditorHost>,
    language: Rc<dyn LanguageHost>,
    plugins: IndexMap<SharedString, PluginEntry>,
    discovery_errors: Vec<DiscoveryError>,
    state: PluginStateFile,
    sink: Sink,
    next_generation: u64,
    /// Documents changed since the last delivery of `document-changed`.
    changed_documents: IndexSet<String>,
    /// Delivers `changed_documents` once typing pauses.
    change_debounce: Option<Task<()>>,
    /// The active document last reported to plugins.
    last_active_document: Option<Option<String>>,
    _pump: Task<()>,
}

impl EventEmitter<PluginEvent> for PluginManager {}

impl PluginManager {
    /// A manager with no plugins. Call [`discover`](Self::discover) next.
    pub fn new(config: PluginHostConfig, cx: &mut Context<Self>) -> Self {
        cx.default_global::<ActionRegistry>();
        let (outbox, inbox) = async_channel::bounded::<Envelope>(INBOX_CAPACITY);
        // Plugin threads block here when the UI thread falls behind, which
        // bounds the queue; the error case is the manager having been dropped.
        let sink: Sink = Arc::new(move |envelope| {
            let _ = outbox.send_blocking(envelope);
        });
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(envelope) = inbox.recv().await {
                let alive = this.update(cx, |this, cx| this.handle_envelope(envelope, cx));
                if alive.is_err() {
                    break;
                }
            }
        });
        let state = PluginStateFile::open(config.state_file.clone());
        Self {
            config,
            state,
            engine: None,
            editor: Rc::new(NoEditorHost),
            language: Rc::new(NoLanguageHost),
            plugins: IndexMap::new(),
            discovery_errors: Vec::new(),
            sink,
            next_generation: 1,
            changed_documents: IndexSet::new(),
            change_debounce: None,
            last_active_document: None,
            _pump: pump,
        }
    }

    /// Installs the application's editor bridge.
    pub fn set_editor_host(&mut self, editor: Rc<dyn EditorHost>) {
        self.editor = editor;
    }

    /// Installs the application's language bridge.
    pub fn set_language_host(&mut self, language: Rc<dyn LanguageHost>) {
        self.language = language;
    }

    /// Sets the project root granted to plugins enabled from now on.
    pub fn set_project_root(&mut self, root: Option<PathBuf>) {
        self.config.project_root = root;
    }

    /// Answers every process rule of one plugin at once, and remembers
    /// it in the state file. A running plugin is held to the new answer at
    /// once; what it was newly allowed it learns the next time it starts.
    pub fn set_process_granted(&mut self, plugin_id: &str, granted: bool) {
        let grant = if granted {
            PermissionGrant::Granted
        } else {
            PermissionGrant::Denied
        };
        let rules: Vec<CapabilityRule> = self
            .plugin(plugin_id)
            .map(|info| capability_rules(info.manifest().capabilities()))
            .unwrap_or_default();
        for rule in rules
            .iter()
            .filter(|rule| matches!(rule, CapabilityRule::Process(_)))
        {
            self.state.set_rule_grant(plugin_id, rule, Some(grant));
        }
        if !granted {
            self.config.process_grants.remove(plugin_id);
        }
        self.sync_grants(plugin_id);
    }

    /// The user's answers about the process rules of a plugin, as one:
    /// `None` while a rule is unanswered (or the plugin asks for none),
    /// else granted when any rule is.
    pub fn process_grant(&self, plugin_id: &str) -> Option<PermissionGrant> {
        let grants: Vec<Option<PermissionGrant>> = self
            .permissions(plugin_id)
            .into_iter()
            .filter(|(rule, _)| matches!(rule, CapabilityRule::Process(_)))
            .map(|(_, grant)| grant)
            .collect();
        if grants.is_empty() || grants.contains(&None) {
            return None;
        }
        Some(if grants.contains(&Some(PermissionGrant::Granted)) {
            PermissionGrant::Granted
        } else {
            PermissionGrant::Denied
        })
    }

    /// What the user answered about one rule of a plugin, if asked.
    pub fn rule_grant(&self, plugin_id: &str, rule: &CapabilityRule) -> Option<PermissionGrant> {
        self.state.rule_grant(plugin_id, rule).or_else(|| {
            let granted = match rule {
                CapabilityRule::Process(_) => &self.config.process_grants,
                CapabilityRule::Download(_) => &self.config.download_grants,
            };
            granted
                .contains(plugin_id)
                .then_some(PermissionGrant::Granted)
        })
    }

    /// Every process and download rule the plugin's manifest asks for, with
    /// the user's answer: what Settings › Plugins › Permissions lists.
    pub fn permissions(&self, plugin_id: &str) -> Vec<(CapabilityRule, Option<PermissionGrant>)> {
        let Some(info) = self.plugin(plugin_id) else {
            return Vec::new();
        };
        capability_rules(info.manifest().capabilities())
            .into_iter()
            .map(|rule| {
                let grant = self.rule_grant(plugin_id, &rule);
                (rule, grant)
            })
            .collect()
    }

    /// Records the user's answers about rules of a plugin and holds the
    /// running plugin to them at once: a revoked rule refuses the next
    /// spawn or download. A plugin that was allowed something new is
    /// restarted, so it can act on it.
    pub fn set_permissions(
        &mut self,
        plugin_id: &str,
        answers: &[(CapabilityRule, PermissionGrant)],
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        if !self.plugins.contains_key(plugin_id) {
            return Err(PluginError::UnknownPlugin(plugin_id.to_owned()));
        }
        let asked = capability_rules(self.plugins[plugin_id].info.manifest().capabilities());
        let mut newly_granted = false;
        let mut changed = false;
        for (rule, grant) in answers {
            if !asked.contains(rule) {
                continue;
            }
            let before = self.rule_grant(plugin_id, rule);
            if self.state.rule_grant(plugin_id, rule) != Some(*grant) {
                self.state.set_rule_grant(plugin_id, rule, Some(*grant));
                changed = true;
            }
            newly_granted |=
                *grant == PermissionGrant::Granted && before != Some(PermissionGrant::Granted);
        }
        self.sync_grants(plugin_id);
        if newly_granted && self.plugins[plugin_id].handle.is_some() {
            self.disable(plugin_id, cx)?;
            self.enable(plugin_id, cx)?;
        }
        if changed {
            cx.emit(PluginEvent::PermissionsChanged {
                plugin_id: plugin_id.to_owned().into(),
            });
            cx.notify();
        }
        Ok(())
    }

    /// Whether the plugin asks for a process or download rule the user has
    /// not answered.
    pub fn needs_permission(&self, plugin_id: &str) -> bool {
        self.permissions(plugin_id)
            .iter()
            .any(|(_, grant)| grant.is_none())
    }

    /// The rules of the plugin the user allowed.
    fn granted_rules(&self, plugin_id: &str) -> GrantedRules {
        let mut granted = GrantedRules::default();
        for (rule, grant) in self.permissions(plugin_id) {
            if grant != Some(PermissionGrant::Granted) {
                continue;
            }
            match rule {
                CapabilityRule::Process(rule) => granted.process.push(rule),
                CapabilityRule::Download(rule) => granted.download.push(rule),
            }
        }
        granted
    }

    /// Hands the current grants to the plugin's threads.
    fn sync_grants(&mut self, plugin_id: &str) {
        let granted = self.granted_rules(plugin_id);
        if let Some(entry) = self.plugins.get(plugin_id) {
            entry.grants.set(granted);
        }
    }

    /// The downloads the host is running for plugins.
    pub fn downloads(&self) -> impl Iterator<Item = &PluginDownload> {
        self.plugins
            .values()
            .flat_map(|entry| entry.downloads.values())
    }

    /// Cancels a running download; the plugin hears that it failed.
    pub fn cancel_download(&self, plugin_id: &str, id: u64) {
        if let Some(download) = self
            .plugins
            .get(plugin_id)
            .and_then(|entry| entry.downloads.get(&id))
        {
            download.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The configuration in effect.
    pub fn config(&self) -> &PluginHostConfig {
        &self.config
    }

    /// Scans the plugins directory and the dev directories for packages.
    /// New plugins are added as [`PluginStatus::Disabled`]; manifests of
    /// plugins that are not running are refreshed. Broken packages are
    /// listed by [`discovery_errors`](Self::discovery_errors).
    pub fn discover(&mut self, cx: &mut Context<Self>) {
        let mut dirs = self.config.dev_dirs.clone();
        if let Some(plugins_dir) = &self.config.plugins_dir
            && let Ok(entries) = std::fs::read_dir(plugins_dir)
        {
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.join(MANIFEST_FILE_NAME).is_file())
                .collect();
            found.sort();
            dirs.extend(found);
        }

        self.discovery_errors.clear();
        for dir in dirs {
            if let Err(error) = self.register_dir(&dir) {
                log::warn!("skipping plugin package {}: {error}", dir.display());
                self.discovery_errors.push(DiscoveryError { dir, error });
            }
        }
        cx.emit(PluginEvent::PluginsChanged);
        cx.notify();
    }

    /// Registers one package directory, returning the plugin's id.
    pub fn add_plugin_dir(
        &mut self,
        dir: &Path,
        cx: &mut Context<Self>,
    ) -> Result<SharedString, PluginError> {
        let id = self.register_dir(dir)?;
        cx.emit(PluginEvent::PluginsChanged);
        cx.notify();
        Ok(id)
    }

    fn register_dir(&mut self, dir: &Path) -> Result<SharedString, PluginError> {
        let manifest = PluginManifest::load(dir)?;
        let id = SharedString::from(manifest.id().to_owned());
        if let Some(entry) = self.plugins.get_mut(&id) {
            if entry.info.dir != dir {
                return Err(PluginError::DuplicateId {
                    id: id.to_string(),
                    existing: entry.info.dir.clone(),
                });
            }
            if !entry.info.is_enabled() {
                entry.info.manifest = Arc::new(manifest);
            }
            return Ok(id);
        }
        let settings_path = self
            .config
            .settings_dir
            .as_ref()
            .map(|settings_dir| settings_dir.join(format!("{id}.json")));
        self.plugins.insert(
            id.clone(),
            PluginEntry {
                info: PluginInfo {
                    manifest: Arc::new(manifest),
                    dir: dir.to_path_buf(),
                    status: PluginStatus::Disabled,
                },
                generation: 0,
                handle: None,
                settings: Arc::new(SettingsStore::open(settings_path)),
                actions: Vec::new(),
                tool_windows: IndexMap::new(),
                status_widgets: IndexMap::new(),
                lsp_servers: Vec::new(),
                grammars: Vec::new(),
                color_schemes: Vec::new(),
                declared_languages: Vec::new(),
                queries: Vec::new(),
                themes: Vec::new(),
                scheme_files: Vec::new(),
                subscriptions: BTreeSet::new(),
                menu_entries: Vec::new(),
                grants: SharedGrants::default(),
                downloads: IndexMap::new(),
            },
        );
        Ok(id)
    }

    /// Starts a plugin. Returns at once: the plugin is
    /// [`PluginStatus::Loading`] until its thread reports back, then
    /// `Active` or `Failed` (watch [`PluginEvent::StatusChanged`]).
    pub fn enable(&mut self, plugin_id: &str, cx: &mut Context<Self>) -> Result<(), PluginError> {
        let entry = self
            .plugins
            .get(plugin_id)
            .ok_or_else(|| PluginError::UnknownPlugin(plugin_id.to_owned()))?;
        if entry.info.is_enabled() {
            return Ok(());
        }
        let generation = self.next_generation;
        self.next_generation += 1;
        let has_component = entry.info.manifest.component().is_some();

        // The manifest's declarations come first, so a component's
        // `activate` already finds its languages and themes.
        let started = self.apply_declarations(plugin_id, cx).and_then(|()| {
            if !has_component {
                return Ok(None);
            }
            self.sync_grants(plugin_id);
            let entry = &self.plugins[plugin_id];
            let spec = self.instance_spec(entry, generation)?;
            if self.engine.is_none() {
                let engine = PluginEngine::new().map_err(|error| format!("{error:#}"))?;
                self.engine = Some(engine);
            }
            let engine = self.engine.as_ref().expect("engine was just created");
            spawn_instance(engine, spec, self.sink.clone())
                .map(Some)
                .map_err(|error| error.to_string())
        });

        let entry = self.plugins.get_mut(plugin_id).expect("looked up above");
        entry.generation = generation;
        let (status, result) = match started {
            // A plugin without code is running once its declarations are.
            Ok(None) => (PluginStatus::Active, Ok(())),
            Ok(Some(handle)) => {
                entry.handle = Some(handle);
                (PluginStatus::Loading, Ok(()))
            }
            Err(message) => {
                // Take back the declarations applied before the failure,
                // and whatever the host kept of the one that failed.
                self.stop(plugin_id, PluginStatus::Disabled, cx);
                self.language.clone().contributions_removed(plugin_id, cx);
                (
                    PluginStatus::Failed(message.clone().into()),
                    Err(PluginError::Runtime(message)),
                )
            }
        };
        self.set_status(plugin_id, status, cx);
        result
    }

    /// Resolves the manifest's declarations against the package and hands
    /// them to the [`LanguageHost`]. A declared grammar whose module is
    /// missing, a file outside the package or a refusal of the host fails
    /// the plugin with a message fit for the user.
    fn apply_declarations(
        &mut self,
        plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let entry = &self.plugins[plugin_id];
        let manifest = entry.info.manifest.clone();
        let contributions = manifest.contributions();
        if contributions.is_empty() {
            return Ok(());
        }
        let id = SharedString::from(manifest.id().to_owned());
        let package = entry
            .info
            .dir
            .canonicalize()
            .map_err(|error| format!("cannot open {}: {error}", entry.info.dir.display()))?;

        for grammar in contributions.grammars() {
            let relative = grammar.wasm_path();
            if !package.join(&relative).is_file() {
                return Err(format!(
                    "the grammar `{}` has no built module: {} is missing from the package \
                     (the publish step or `cargo xtask plugin-pack` builds it)",
                    grammar.name(),
                    relative.display()
                ));
            }
        }

        let mut languages = Vec::new();
        for decl in contributions.languages() {
            let grammar = match decl.grammar() {
                Some(name) => Some(
                    match contributions.grammars().iter().find(|g| g.name() == name) {
                        Some(source) => {
                            LanguageGrammar::Wasm(package_file(&package, &source.wasm_path())?)
                        }
                        None => LanguageGrammar::Bundled(name.to_owned().into()),
                    },
                ),
                None => None,
            };
            let mut queries = QueryFiles::default();
            if let Some(dir) = decl.queries() {
                let dir_path = package.join(dir);
                if !dir_path.is_dir() {
                    return Err(format!(
                        "the queries directory {} of the language `{}` is missing",
                        dir.display(),
                        decl.id()
                    ));
                }
                for name in QueryFiles::FILE_NAMES {
                    let relative = dir.join(name);
                    if package.join(&relative).exists() {
                        queries.set(name, package_file(&package, &relative)?);
                    }
                }
            }
            languages.push(DeclaredLanguage::new(id.clone(), decl, grammar, queries));
        }
        let themes = contributions
            .themes()
            .iter()
            .map(|path| {
                package_file(&package, path)
                    .map(|p| AppearanceFile::new(id.clone(), package.clone(), p))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let schemes = contributions
            .color_schemes()
            .iter()
            .map(|path| {
                package_file(&package, path)
                    .map(|p| AppearanceFile::new(id.clone(), package.clone(), p))
            })
            .collect::<Result<Vec<_>, _>>()?;

        let host = self.language.clone();
        // Color schemes first: a theme may name one of them.
        for scheme in schemes {
            host.color_scheme_declared(&scheme, cx).map_err(|error| {
                format!("the color scheme {}: {error}", scheme.path().display())
            })?;
            self.plugins[plugin_id].scheme_files.push(scheme.clone());
            cx.emit(PluginEvent::ColorSchemeFileDeclared { scheme });
        }
        for theme in themes {
            host.theme_declared(&theme, cx)
                .map_err(|error| format!("the theme {}: {error}", theme.path().display()))?;
            self.plugins[plugin_id].themes.push(theme.clone());
            cx.emit(PluginEvent::ThemeDeclared { theme });
        }
        for language in languages {
            host.language_declared(&language, cx)
                .map_err(|error| format!("the language `{}`: {error}", language.id()))?;
            self.plugins[plugin_id]
                .declared_languages
                .push(language.clone());
            cx.emit(PluginEvent::LanguageDeclared { language });
        }
        Ok(())
    }

    /// Starts every plugin that is not running.
    pub fn enable_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<SharedString> = self.plugins.keys().cloned().collect();
        for id in ids {
            if let Err(error) = self.enable(&id, cx) {
                log::error!("cannot enable plugin {id}: {error}");
            }
        }
    }

    /// Discovers the packages and starts those the user left enabled (every
    /// plugin the state file does not mark disabled). Plugins asking for
    /// `process` start without it until the user allows it.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.discover(cx);
        let ids: Vec<SharedString> = self
            .plugins
            .keys()
            .filter(|id| self.state.is_enabled(id))
            .cloned()
            .collect();
        for id in ids {
            if let Err(error) = self.enable(&id, cx) {
                log::error!("cannot enable plugin {id}: {error}");
            }
        }
    }

    /// Enables or disables a plugin as the user asked, and remembers it.
    pub fn set_enabled(
        &mut self,
        plugin_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        if !self.plugins.contains_key(plugin_id) {
            return Err(PluginError::UnknownPlugin(plugin_id.to_owned()));
        }
        self.state.set_enabled(plugin_id, enabled);
        if enabled {
            self.enable(plugin_id, cx)
        } else {
            self.disable(plugin_id, cx)
        }
    }

    /// Whether the user left the plugin enabled (what [`start`](Self::start)
    /// goes by), whatever its status now.
    pub fn is_enabled_by_user(&self, plugin_id: &str) -> bool {
        self.state.is_enabled(plugin_id)
    }

    /// Whether the plugin was installed into the plugins directory, so it
    /// can be updated and uninstalled (development packages cannot).
    pub fn is_installed(&self, plugin_id: &str) -> bool {
        let (Some(info), Some(plugins_dir)) = (self.plugin(plugin_id), &self.config.plugins_dir)
        else {
            return false;
        };
        info.dir() == plugins_dir.join(info.id())
    }

    /// Switches a staged package into `<plugins dir>/<id>/` and loads it,
    /// without a restart: a running older version is stopped and forgotten
    /// first. The plugin starts unless the user disabled it; if it asks for
    /// capabilities the user has not seen, the outcome carries a
    /// [`PermissionRequest`] to show, and `process` stays withheld until
    /// [`resolve_permission`](Self::resolve_permission).
    pub fn install(
        &mut self,
        staged: StagedPackage,
        cx: &mut Context<Self>,
    ) -> Result<InstallOutcome, PluginError> {
        let plugins_dir =
            self.config.plugins_dir.clone().ok_or_else(|| {
                PluginError::Install(InstallError::Io("no plugins directory".into()))
            })?;
        let id = staged.manifest().id().to_owned();
        let target = plugins_dir.join(&id);
        let previous = self.plugin(&id).cloned();
        if let Some(previous) = &previous
            && previous.dir != target
        {
            return Err(PluginError::DuplicateId {
                id,
                existing: previous.dir.clone(),
            });
        }
        if previous.is_some() {
            self.unload(&id, cx)?;
        }
        let dir = match staged.commit(&plugins_dir) {
            Ok(dir) => dir,
            Err(error) => {
                // The old package was put back; bring it back up.
                if let Some(previous) = &previous
                    && self.register_dir(&previous.dir).is_ok()
                    && previous.is_enabled()
                {
                    let _ = self.enable(&id, cx);
                }
                cx.emit(PluginEvent::PluginsChanged);
                cx.notify();
                return Err(error.into());
            }
        };
        self.register_dir(&dir)?;
        let manifest = self.plugins[id.as_str()].info.manifest.clone();
        let capabilities = manifest.capabilities();

        let grew = previous
            .as_ref()
            .is_some_and(|previous| capabilities.grew_from(previous.manifest().capabilities()));
        if previous.is_some() {
            // Answers about rules the new version dropped are forgotten,
            // and leave to run anything is confirmed again: `process =
            // true` of API 0.1 and 0.2 was one switch, and an update is
            // when a plugin is expected to narrow it.
            let rules = capability_rules(capabilities);
            self.state.keep_rule_grants(&id, &rules);
            let any = CapabilityRule::Process(crate::manifest::ProcessRule::any());
            if self.state.rule_grant(&id, &any) == Some(PermissionGrant::Granted) {
                self.state.set_rule_grant(&id, &any, None);
            }
        }
        let permission = (grew || self.needs_permission(&id)).then(|| PermissionRequest {
            plugin_id: id.clone().into(),
            plugin_name: manifest.name().to_owned().into(),
            capabilities: capabilities.clone(),
            update: previous.is_some(),
        });

        if self.state.is_enabled(&id)
            && let Err(error) = self.enable(&id, cx)
        {
            log::error!("cannot enable plugin {id}: {error}");
        }
        cx.emit(PluginEvent::PluginsChanged);
        cx.notify();
        Ok(InstallOutcome {
            plugin_id: id.into(),
            previous_version: previous.map(|previous| previous.manifest().version().clone()),
            permission,
        })
    }

    /// Applies the user's answer to a [`PermissionRequest`]. Allow grants
    /// every process and download rule it lists and restarts the plugin so
    /// it takes effect. Deny refuses them all and the plugin keeps running
    /// without; when the request was only about other capabilities an
    /// update added, Deny disables the plugin instead.
    pub fn resolve_permission(
        &mut self,
        request: &PermissionRequest,
        allow: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        let allowed = if allow { request.rules() } else { Vec::new() };
        self.resolve_permission_rules(request, allow, &allowed, cx)
    }

    /// Applies a per-rule answer to a [`PermissionRequest`]: the rules in
    /// `allowed` are granted, the request's other rules denied. `accept`
    /// is the answer to what cannot be withheld on its own (file system
    /// roots, editor access): without it, a request that lists no rule
    /// disables the plugin.
    pub fn resolve_permission_rules(
        &mut self,
        request: &PermissionRequest,
        accept: bool,
        allowed: &[CapabilityRule],
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        let plugin_id = request.plugin_id().as_ref();
        if !self.plugins.contains_key(plugin_id) {
            return Err(PluginError::UnknownPlugin(plugin_id.to_owned()));
        }
        let rules = request.rules();
        if rules.is_empty() {
            if !accept {
                self.set_enabled(plugin_id, false, cx)?;
            }
            cx.notify();
            return Ok(());
        }
        let answers: Vec<(CapabilityRule, PermissionGrant)> = rules
            .into_iter()
            .map(|rule| {
                let grant = if accept && allowed.contains(&rule) {
                    PermissionGrant::Granted
                } else {
                    PermissionGrant::Denied
                };
                (rule, grant)
            })
            .collect();
        self.set_permissions(plugin_id, &answers, cx)?;
        cx.notify();
        Ok(())
    }

    /// Stops a plugin, forgets it and deletes its package, without a
    /// restart. Its settings and data directory stay, as IntelliJ keeps a
    /// removed plugin's options.
    pub fn uninstall(
        &mut self,
        plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        if !self.plugins.contains_key(plugin_id) {
            return Err(PluginError::UnknownPlugin(plugin_id.to_owned()));
        }
        if !self.is_installed(plugin_id) {
            return Err(PluginError::NotInstalled(plugin_id.to_owned()));
        }
        let dir = self.plugins[plugin_id].info.dir.clone();
        let plugins_dir = self
            .config
            .plugins_dir
            .clone()
            .expect("installed plugins have one");
        self.unload(plugin_id, cx)?;
        // Move it out of discovery's sight in one rename, then delete.
        let trash = crate::package::staging_dir(&plugins_dir)
            .join(crate::package::unique_name(&format!("{plugin_id}.removed")));
        let removed = std::fs::create_dir_all(crate::package::staging_dir(&plugins_dir))
            .and_then(|()| std::fs::rename(&dir, &trash))
            .and_then(|()| std::fs::remove_dir_all(&trash));
        if let Err(error) = removed {
            return Err(PluginError::Install(InstallError::Io(format!(
                "cannot delete {}: {error}",
                dir.display()
            ))));
        }
        self.config.process_grants.remove(plugin_id);
        self.config.download_grants.remove(plugin_id);
        self.state.forget(plugin_id);
        Ok(())
    }

    /// The marketplace index URL the user chose, if not the default.
    pub fn index_url(&self) -> Option<&str> {
        self.state.index_url()
    }

    /// Remembers the marketplace index URL; `None` restores the default.
    pub fn set_index_url(&mut self, url: Option<String>) {
        self.state.set_index_url(url);
    }

    /// Stops a plugin and removes everything it contributed. Its
    /// `deactivate` export runs on the plugin thread; this does not wait.
    pub fn disable(&mut self, plugin_id: &str, cx: &mut Context<Self>) -> Result<(), PluginError> {
        if !self.plugins.contains_key(plugin_id) {
            return Err(PluginError::UnknownPlugin(plugin_id.to_owned()));
        }
        self.stop(plugin_id, PluginStatus::Disabled, cx);
        Ok(())
    }

    /// Disables a plugin and forgets it. The package stays on disk.
    pub fn unload(&mut self, plugin_id: &str, cx: &mut Context<Self>) -> Result<(), PluginError> {
        self.disable(plugin_id, cx)?;
        self.plugins.shift_remove(plugin_id);
        cx.emit(PluginEvent::PluginsChanged);
        cx.notify();
        Ok(())
    }

    /// Disables a plugin, re-reads its manifest and component, and enables
    /// it again. For plugin development.
    pub fn reload(&mut self, plugin_id: &str, cx: &mut Context<Self>) -> Result<(), PluginError> {
        self.disable(plugin_id, cx)?;
        let entry = self.plugins.get_mut(plugin_id).expect("disable found it");
        match PluginManifest::load(&entry.info.dir) {
            Ok(manifest) if manifest.id() == plugin_id => entry.info.manifest = Arc::new(manifest),
            Ok(manifest) => {
                let error = ManifestError::InvalidId(manifest.id().to_owned());
                return Err(self.fail(plugin_id, error.into(), cx));
            }
            Err(error) => return Err(self.fail(plugin_id, error.into(), cx)),
        }
        self.enable(plugin_id, cx)
    }

    fn fail(&mut self, plugin_id: &str, error: PluginError, cx: &mut Context<Self>) -> PluginError {
        self.set_status(
            plugin_id,
            PluginStatus::Failed(error.to_string().into()),
            cx,
        );
        error
    }

    /// Every known plugin, in discovery order.
    pub fn plugins(&self) -> impl Iterator<Item = &PluginInfo> {
        self.plugins.values().map(|entry| &entry.info)
    }

    /// One plugin by id.
    pub fn plugin(&self, plugin_id: &str) -> Option<&PluginInfo> {
        self.plugins.get(plugin_id).map(|entry| &entry.info)
    }

    /// Packages the last [`discover`](Self::discover) could not register.
    pub fn discovery_errors(&self) -> &[DiscoveryError] {
        &self.discovery_errors
    }

    /// Every tool window contributed by running plugins.
    pub fn tool_windows(&self) -> impl Iterator<Item = &ToolWindow> {
        self.plugins
            .values()
            .flat_map(|entry| entry.tool_windows.values())
    }

    /// One tool window by plugin and id.
    pub fn tool_window(&self, plugin_id: &str, tool_window_id: &str) -> Option<&ToolWindow> {
        self.plugins
            .get(plugin_id)?
            .tool_windows
            .get(tool_window_id)
    }

    /// Every status bar widget contributed by running plugins.
    pub fn status_widgets(&self) -> impl Iterator<Item = &StatusWidget> {
        self.plugins
            .values()
            .flat_map(|entry| entry.status_widgets.values())
    }

    /// Every language server contributed by running plugins.
    pub fn lsp_servers(&self) -> impl Iterator<Item = &LspServerConfig> {
        self.plugins.values().flat_map(|entry| &entry.lsp_servers)
    }

    /// Every grammar contributed by running plugins.
    pub fn grammars(&self) -> impl Iterator<Item = &Grammar> {
        self.plugins.values().flat_map(|entry| &entry.grammars)
    }

    /// Every language the manifests of enabled plugins declare.
    pub fn declared_languages(&self) -> impl Iterator<Item = &DeclaredLanguage> {
        self.plugins
            .values()
            .flat_map(|entry| &entry.declared_languages)
    }

    /// Every theme file the manifests of enabled plugins declare.
    pub fn declared_themes(&self) -> impl Iterator<Item = &AppearanceFile> {
        self.plugins.values().flat_map(|entry| &entry.themes)
    }

    /// Every color scheme fragment contributed by running plugins.
    pub fn color_schemes(&self) -> impl Iterator<Item = &ColorSchemeFragment> {
        self.plugins.values().flat_map(|entry| &entry.color_schemes)
    }

    /// The plugin that registered an action, if a plugin did.
    pub fn action_owner(&self, action_id: &str) -> Option<&SharedString> {
        self.plugins.iter().find_map(|(id, entry)| {
            entry
                .actions
                .iter()
                .any(|action| action.as_str() == action_id)
                .then_some(id)
        })
    }

    /// Reports user input on a tool window node to its plugin. Call this
    /// from the rendered content's listeners. Returns `false` when the
    /// plugin is not running.
    pub fn dispatch_ui_event(
        &self,
        plugin_id: &str,
        tool_window_id: &str,
        node_id: &str,
        event: UiEvent,
    ) -> bool {
        self.send(
            plugin_id,
            Command::UiEvent {
                tool_window_id: tool_window_id.to_owned(),
                node_id: node_id.to_owned(),
                event,
            },
        )
    }

    /// Calls a plugin's `on-action`. The [`ActionRegistry`] handlers of
    /// plugin actions end up here. Returns `false` when the plugin is not
    /// running.
    pub fn run_plugin_action(&self, plugin_id: &str, action_id: &str) -> bool {
        self.send(plugin_id, Command::Action(action_id.to_owned()))
    }

    fn send(&self, plugin_id: &str, command: Command) -> bool {
        self.plugins
            .get(plugin_id)
            .and_then(|entry| entry.handle.as_ref())
            .is_some_and(|handle| handle.send(command))
    }

    /// One stored setting of a plugin; `None` when unset, whatever the
    /// schema's default. See [`setting_value`](Self::setting_value).
    pub fn setting(&self, plugin_id: &str, key: &str) -> Option<serde_json::Value> {
        self.plugins.get(plugin_id)?.settings.get(key)
    }

    /// A setting of a plugin as the plugin sees it: the stored value, else
    /// the default its `[settings]` schema declares.
    pub fn setting_value(&self, plugin_id: &str, key: &str) -> Option<serde_json::Value> {
        let entry = self.plugins.get(plugin_id)?;
        entry.settings.get(key).or_else(|| {
            entry
                .info
                .manifest()
                .settings()
                .field(key)
                .map(|field| field.default_value().clone())
        })
    }

    /// The plugins whose manifest declares a `[settings]` schema: the pages
    /// under Settings › Tools.
    pub fn plugins_with_settings(&self) -> impl Iterator<Item = &PluginInfo> {
        self.plugins()
            .filter(|info| !info.manifest().settings().is_empty())
    }

    /// The keys of a plugin's settings, sorted.
    pub fn setting_keys(&self, plugin_id: &str) -> Vec<String> {
        self.plugins
            .get(plugin_id)
            .map(|entry| entry.settings.keys())
            .unwrap_or_default()
    }

    /// Changes (`Some`) or removes (`None`) a setting of a plugin, and tells
    /// the plugin through `on-settings-changed` if it is running.
    pub fn set_setting(
        &mut self,
        plugin_id: &str,
        key: &str,
        value: Option<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> Result<(), PluginError> {
        let entry = self
            .plugins
            .get(plugin_id)
            .ok_or_else(|| PluginError::UnknownPlugin(plugin_id.to_owned()))?;
        if let (Some(value), Some(field)) = (&value, entry.info.manifest().settings().field(key)) {
            field.check(value).map_err(PluginError::InvalidSetting)?;
        }
        let json = value.as_ref().map(|value| value.to_string());
        let changed = match value {
            Some(value) => entry.settings.set(key, value),
            None => entry.settings.remove(key),
        };
        if changed {
            if let Some(handle) = &entry.handle {
                handle.send(Command::SettingsChanged {
                    key: key.to_owned(),
                    value: json,
                });
            }
            cx.emit(PluginEvent::SettingChanged {
                plugin_id: entry.info.id().to_owned().into(),
                key: key.to_owned().into(),
            });
        }
        Ok(())
    }

    /// Decides what the plugin is granted and where its files are.
    fn instance_spec(&self, entry: &PluginEntry, generation: u64) -> Result<InstanceSpec, String> {
        let manifest = &entry.info.manifest;
        let requested = manifest.capabilities();
        let mount = |kind, access, path: &Path| {
            GrantedRoot::new(kind, access, path)
                .map_err(|error| format!("cannot open {}: {error}", path.display()))
        };

        // The package itself is always readable: grammars and queries live there.
        let package = mount(FsRootKind::Plugin, FsAccess::Read, &entry.info.dir)?;
        let package_dir = package.host_path.clone();
        let mut roots = vec![package];
        // A plugin's own directory, `<data dir>/<id>/`: mounted when the
        // manifest asks for the `data` root, and made all the same for a
        // plugin that downloads or runs files from `$data/`, which then
        // gets host paths but cannot read the directory itself.
        let uses_data = requested
            .fs()
            .iter()
            .any(|request| request.root() == FsRootKind::Data)
            || !requested.download_rules().is_empty()
            || requested
                .process_rules()
                .iter()
                .any(|rule| rule.command().starts_with(DATA_PREFIX));
        let data_dir = match &self.config.data_dir {
            Some(data_dir) if uses_data => {
                let dir = data_dir.join(manifest.id());
                std::fs::create_dir_all(&dir)
                    .and_then(|()| dir.canonicalize())
                    .map(Some)
                    .map_err(|error| format!("cannot create {}: {error}", dir.display()))?
            }
            _ => None,
        };
        for request in requested.fs() {
            match request.root() {
                FsRootKind::Project => {
                    if let Some(project_root) = &self.config.project_root {
                        roots.push(mount(FsRootKind::Project, request.access(), project_root)?);
                    }
                }
                FsRootKind::Data => {
                    if let Some(dir) = &data_dir {
                        roots.push(mount(FsRootKind::Data, request.access(), dir)?);
                    }
                }
                FsRootKind::Plugin => {}
            }
        }

        Ok(InstanceSpec {
            plugin_id: manifest.id().to_owned().into(),
            version: manifest.version().to_string(),
            generation,
            component_path: package_dir.join(
                manifest
                    .component()
                    .ok_or_else(|| "the plugin has no component".to_owned())?,
            ),
            package_dir,
            roots,
            editor: requested.editor(),
            grants: entry.grants.clone(),
            download_temp: data_dir.as_ref().and_then(|_| {
                self.config
                    .data_dir
                    .as_ref()
                    .map(|data_dir| data_dir.join(crate::downloads::TEMP_DIR_NAME))
            }),
            data_dir,
            process_cwd: self.config.project_root.clone(),
            settings: entry.settings.clone(),
            schema: Arc::new(manifest.settings().clone()),
            limits: self.config.limits.clone(),
        })
    }

    fn set_status(&mut self, plugin_id: &str, status: PluginStatus, cx: &mut Context<Self>) {
        let Some(entry) = self.plugins.get_mut(plugin_id) else {
            return;
        };
        if entry.info.status == status {
            return;
        }
        entry.info.status = status.clone();
        cx.emit(PluginEvent::StatusChanged {
            plugin_id: entry.info.id().to_owned().into(),
            status,
        });
        cx.notify();
    }

    /// Ends the current activation: drops the thread handle, retires the
    /// generation so late messages are ignored, and removes contributions.
    fn stop(&mut self, plugin_id: &str, status: PluginStatus, cx: &mut Context<Self>) {
        let Some((_, id, entry)) = self.plugins.get_full_mut(plugin_id) else {
            return;
        };
        let plugin_id = id.clone();
        entry.handle = None;
        entry.generation = 0;

        for action_id in std::mem::take(&mut entry.actions) {
            ActionRegistry::global_mut(cx).unregister(action_id.as_str());
            cx.emit(PluginEvent::ActionUnregistered {
                plugin_id: plugin_id.clone(),
                action_id,
            });
        }
        for (tool_window_id, _) in std::mem::take(&mut entry.tool_windows) {
            cx.emit(PluginEvent::ToolWindowUnregistered {
                plugin_id: plugin_id.clone(),
                tool_window_id,
            });
        }
        for (widget_id, _) in std::mem::take(&mut entry.status_widgets) {
            cx.emit(PluginEvent::StatusWidgetRemoved {
                plugin_id: plugin_id.clone(),
                widget_id,
            });
        }
        entry.subscriptions.clear();
        // Nobody is left to hear of its downloads.
        let downloads = std::mem::take(&mut entry.downloads);
        for download in downloads.values() {
            download.cancel.store(true, Ordering::SeqCst);
        }
        if !downloads.is_empty() {
            cx.emit(PluginEvent::DownloadsChanged {
                plugin_id: plugin_id.clone(),
            });
        }
        let menus: HashSet<PluginMenu> = std::mem::take(&mut entry.menu_entries)
            .into_iter()
            .map(|(action_id, menu)| {
                // The registry dropped it with the action already; this
                // covers an entry whose action outlives it.
                ActionRegistry::global_mut(cx)
                    .remove_from_group(menu.group_id(), action_id.as_str());
                menu
            })
            .collect();
        for menu in menus {
            cx.emit(PluginEvent::MenuContributionsChanged {
                plugin_id: plugin_id.clone(),
                menu,
            });
        }
        let Some(entry) = self.plugins.get_mut(&plugin_id) else {
            return;
        };
        let had_language = !entry.lsp_servers.is_empty()
            || !entry.grammars.is_empty()
            || !entry.color_schemes.is_empty()
            || !entry.declared_languages.is_empty()
            || !entry.queries.is_empty()
            || !entry.themes.is_empty()
            || !entry.scheme_files.is_empty();
        entry.lsp_servers.clear();
        entry.grammars.clear();
        entry.color_schemes.clear();
        entry.declared_languages.clear();
        entry.queries.clear();
        entry.themes.clear();
        entry.scheme_files.clear();
        if had_language {
            self.language.clone().contributions_removed(&plugin_id, cx);
            cx.emit(PluginEvent::LanguageContributionsRemoved {
                plugin_id: plugin_id.clone(),
            });
        }
        self.set_status(&plugin_id, status, cx);
        cx.notify();
    }

    fn handle_envelope(&mut self, envelope: Envelope, cx: &mut Context<Self>) {
        let Envelope {
            plugin_id,
            generation,
            message,
        } = envelope;
        // A message from an activation that was since disabled or reloaded.
        // Dropping a request drops its reply channel, which unblocks the
        // plugin thread with an error.
        if self
            .plugins
            .get(&plugin_id)
            .is_none_or(|entry| entry.generation != generation)
        {
            return;
        }
        match message {
            Message::Activated => self.set_status(&plugin_id, PluginStatus::Active, cx),
            Message::Stopped(None) => self.stop(&plugin_id, PluginStatus::Disabled, cx),
            Message::Stopped(Some(reason)) => {
                log::error!("plugin {plugin_id} was disabled: {reason}");
                self.stop(&plugin_id, PluginStatus::Failed(reason.into()), cx);
            }
            Message::Effect(effect) => self.apply_effect(plugin_id, effect, cx),
            Message::Request(request) => self.answer(plugin_id, request, cx),
        }
    }

    fn apply_effect(&mut self, plugin_id: SharedString, effect: Effect, cx: &mut Context<Self>) {
        let Some(entry) = self.plugins.get_mut(&plugin_id) else {
            return;
        };
        match effect {
            Effect::Log(level, message) => {
                let log_level = match level {
                    LogLevel::Trace => log::Level::Trace,
                    LogLevel::Debug => log::Level::Debug,
                    LogLevel::Info => log::Level::Info,
                    LogLevel::Warn => log::Level::Warn,
                    LogLevel::Error => log::Level::Error,
                };
                log::log!(target: "plugin", log_level, "[{plugin_id}] {message}");
                cx.emit(PluginEvent::Log {
                    plugin_id,
                    level,
                    message: message.into(),
                });
            }
            Effect::ActionUnregistered(id) => {
                entry.actions.retain(|action| action.as_str() != id);
                ActionRegistry::global_mut(cx).unregister(&id);
                cx.emit(PluginEvent::ActionUnregistered {
                    plugin_id,
                    action_id: ActionId::from(id),
                });
            }
            Effect::RunAction(id) => self.run_action_for_plugin(&id, cx),
            Effect::Notify(notification) => cx.emit(PluginEvent::NotificationRequested {
                plugin_id,
                notification,
            }),
            Effect::ToolWindowRegistered(tool_window) => {
                entry
                    .tool_windows
                    .insert(tool_window.id().clone(), tool_window.clone());
                cx.emit(PluginEvent::ToolWindowRegistered { tool_window });
                cx.notify();
            }
            Effect::ToolWindowContent { id, content } => {
                if let Some(tool_window) = entry.tool_windows.get_mut(id.as_str()) {
                    tool_window.set_content(content.clone());
                    cx.emit(PluginEvent::ToolWindowContentChanged {
                        plugin_id,
                        tool_window_id: id.into(),
                        content,
                    });
                    cx.notify();
                }
            }
            Effect::ToolWindowUnregistered(id) => {
                if entry.tool_windows.shift_remove(id.as_str()).is_some() {
                    cx.emit(PluginEvent::ToolWindowUnregistered {
                        plugin_id,
                        tool_window_id: id.into(),
                    });
                    cx.notify();
                }
            }
            Effect::StatusWidgetSet(widget) => {
                entry
                    .status_widgets
                    .insert(widget.id().clone(), widget.clone());
                cx.emit(PluginEvent::StatusWidgetChanged { widget });
                cx.notify();
            }
            Effect::StatusWidgetRemoved(id) => {
                if entry.status_widgets.shift_remove(id.as_str()).is_some() {
                    cx.emit(PluginEvent::StatusWidgetRemoved {
                        plugin_id,
                        widget_id: id.into(),
                    });
                    cx.notify();
                }
            }
            Effect::LspServer(mut config) => {
                if let Some(options) = entry.info.manifest.language_server(config.id()) {
                    config.options = Arc::new(options.clone());
                }
                entry.lsp_servers.push(config.clone());
                self.language.clone().lsp_server_registered(&config, cx);
                cx.emit(PluginEvent::LspServerRegistered { config });
            }
            Effect::Grammar(grammar) => {
                entry.grammars.push(grammar.clone());
                self.language.clone().grammar_registered(&grammar, cx);
                cx.emit(PluginEvent::GrammarRegistered { grammar });
            }
            Effect::ColorScheme(fragment) => {
                entry.color_schemes.push(fragment.clone());
                self.language.clone().color_scheme_registered(&fragment, cx);
                cx.emit(PluginEvent::ColorSchemeRegistered { fragment });
            }
            Effect::SettingChanged(key) => cx.emit(PluginEvent::SettingChanged {
                plugin_id,
                key: key.into(),
            }),
            Effect::Subscriptions(kinds) => entry.subscriptions = kinds,
            Effect::MenuAdded {
                action_id,
                menu,
                anchor,
            } => {
                let action_id = ActionId::from(action_id);
                if !entry.actions.contains(&action_id) {
                    return;
                }
                if !entry
                    .menu_entries
                    .iter()
                    .any(|(id, existing)| *id == action_id && *existing == menu)
                {
                    entry.menu_entries.push((action_id.clone(), menu));
                }
                ActionRegistry::global_mut(cx).add_to_group(menu.group_id(), action_id, anchor);
                cx.emit(PluginEvent::MenuContributionsChanged { plugin_id, menu });
            }
            Effect::DownloadStarted { id, title, cancel } => {
                entry.downloads.insert(
                    id,
                    PluginDownload {
                        plugin_id: plugin_id.clone(),
                        id,
                        title: title.into(),
                        received: 0,
                        total: None,
                        cancel,
                    },
                );
                cx.emit(PluginEvent::DownloadsChanged { plugin_id });
                cx.notify();
            }
            Effect::DownloadProgress {
                id,
                received,
                total,
            } => {
                if let Some(download) = entry.downloads.get_mut(&id) {
                    download.received = received;
                    download.total = total;
                    cx.emit(PluginEvent::DownloadsChanged { plugin_id });
                    cx.notify();
                }
            }
            Effect::DownloadFinished { id, outcome } => {
                if entry.downloads.shift_remove(&id).is_some() {
                    if let Err(error) = &outcome {
                        log::warn!("plugin {plugin_id}: download {id} failed: {error}");
                    }
                    if let Some(handle) = &entry.handle {
                        handle.send(Command::DownloadFinished { id, outcome });
                    }
                    cx.emit(PluginEvent::DownloadsChanged { plugin_id });
                    cx.notify();
                }
            }
            Effect::MenuRemoved { action_id, menu } => {
                entry
                    .menu_entries
                    .retain(|(id, existing)| !(id.as_str() == action_id && *existing == menu));
                ActionRegistry::global_mut(cx).remove_from_group(menu.group_id(), &action_id);
                cx.emit(PluginEvent::MenuContributionsChanged { plugin_id, menu });
            }
        }
    }

    /// Reports an editor event to the plugins subscribed to its kind. The
    /// application calls this from its editor tabs. `document-changed` is
    /// debounced by [`DOCUMENT_CHANGE_DEBOUNCE`] per document; the text of
    /// document events is read from the [`EditorHost`] on delivery, and only
    /// plugins with editor read access receive them.
    pub fn editor_event(&mut self, event: EditorEvent, cx: &mut Context<Self>) {
        match event {
            EditorEvent::DocumentChanged(document) => {
                if !self.anyone_subscribed(EditorEventKind::DocumentChanged) {
                    return;
                }
                self.changed_documents.insert(document);
                self.change_debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(DOCUMENT_CHANGE_DEBOUNCE)
                        .await;
                    let _ = this.update(cx, |this, cx| this.flush_changed_documents(cx));
                }));
            }
            EditorEvent::DocumentSaved(document) => {
                // A save delivers the pending change first, in order.
                if self.changed_documents.shift_remove(&document) {
                    self.deliver(EditorEventKind::DocumentChanged, Some(document.clone()), cx);
                }
                self.deliver(EditorEventKind::DocumentSaved, Some(document), cx);
            }
            EditorEvent::DocumentOpened(document) => {
                self.deliver(EditorEventKind::DocumentOpened, Some(document), cx)
            }
            EditorEvent::ActiveEditorChanged(document) => {
                self.last_active_document = Some(document.clone());
                self.deliver(EditorEventKind::ActiveEditorChanged, document, cx)
            }
        }
    }

    /// Asks the [`EditorHost`] for the active document and reports
    /// `active-editor-changed` when it differs from the last one reported.
    /// Call it whenever the active editor tab may have changed; it is cheap
    /// when nothing did.
    pub fn check_active_editor(&mut self, cx: &mut Context<Self>) {
        if !self.anyone_subscribed(EditorEventKind::ActiveEditorChanged) {
            return;
        }
        let active = self.editor.active_document(cx);
        if self.last_active_document.as_ref() != Some(&active) {
            self.editor_event(EditorEvent::ActiveEditorChanged(active), cx);
        }
    }

    fn anyone_subscribed(&self, kind: EditorEventKind) -> bool {
        self.plugins
            .values()
            .any(|entry| entry.handle.is_some() && entry.subscriptions.contains(&kind))
    }

    fn flush_changed_documents(&mut self, cx: &mut Context<Self>) {
        self.change_debounce = None;
        for document in std::mem::take(&mut self.changed_documents) {
            self.deliver(EditorEventKind::DocumentChanged, Some(document), cx);
        }
    }

    /// Sends one event to every running plugin subscribed to `kind`.
    fn deliver(&self, kind: EditorEventKind, document: Option<String>, cx: &mut Context<Self>) {
        if !self.anyone_subscribed(kind) {
            return;
        }
        let event = if kind.carries_text() {
            let Some(document) = document else { return };
            // A document closed before the delivery has nothing to send.
            let Ok(text) = self.editor.read_text(&document, cx) else {
                return;
            };
            match kind {
                EditorEventKind::DocumentOpened => {
                    DeliveredEvent::DocumentOpened { document, text }
                }
                EditorEventKind::DocumentChanged => {
                    DeliveredEvent::DocumentChanged { document, text }
                }
                _ => DeliveredEvent::DocumentSaved { document, text },
            }
        } else {
            DeliveredEvent::ActiveEditorChanged(document)
        };
        for entry in self.plugins.values() {
            let Some(handle) = &entry.handle else {
                continue;
            };
            let allowed = !kind.carries_text()
                || entry.info.manifest().capabilities().editor() >= EditorAccess::Read;
            if allowed && entry.subscriptions.contains(&kind) {
                handle.send(Command::Event(event.clone()));
            }
        }
    }

    /// A plugin asked to run an action by id.
    fn run_action_for_plugin(&mut self, action_id: &str, cx: &mut Context<Self>) {
        // Plugin actions need no window; route them directly.
        if let Some(owner) = self.action_owner(action_id).cloned() {
            self.run_plugin_action(&owner, action_id);
            return;
        }
        // IDE actions run in a window, and after this update: their handlers
        // may want to read this entity.
        let action_id = action_id.to_owned();
        cx.defer(move |cx| {
            let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
                log::warn!("a plugin asked to run `{action_id}`, but no window is open");
                return;
            };
            let ran = window.update(cx, |_, window, cx| {
                actions::run_action(&action_id, window, cx)
            });
            if !matches!(ran, Ok(true)) {
                log::warn!("a plugin asked to run the unknown action `{action_id}`");
            }
        });
    }

    fn answer(&mut self, plugin_id: SharedString, request: Request, cx: &mut Context<Self>) {
        let editor = self.editor.clone();
        // A failed send means the plugin thread gave up waiting; nothing to do.
        match request {
            Request::RegisterAction { spec, reply } => {
                let _ = reply.send(self.register_action(plugin_id, spec, cx));
            }
            Request::ActiveDocument { reply } => {
                let _ = reply.send(Ok(editor.active_document(cx)));
            }
            Request::ReadText {
                document,
                range,
                reply,
            } => {
                let _ = reply.send(match range {
                    Some(range) => editor.read_range(&document, range, cx),
                    None => editor.read_text(&document, cx),
                });
            }
            Request::Selections { document, reply } => {
                let _ = reply.send(editor.selections(&document, cx));
            }
            Request::ApplyEdits {
                document,
                edits,
                reply,
            } => {
                let _ = reply.send(editor.apply_edits(&document, &edits, cx));
            }
            Request::OpenFile {
                document,
                position,
                reply,
            } => {
                let _ = reply.send(editor.open_file(&document, position, cx));
            }
            Request::RegisterQueries { queries, reply } => {
                let result = self.language.clone().queries_registered(&queries, cx);
                if result.is_ok() {
                    if let Some(entry) = self.plugins.get_mut(&plugin_id) {
                        entry.queries.push(queries.clone());
                    }
                    cx.emit(PluginEvent::QueriesRegistered { queries });
                }
                let _ = reply.send(result);
            }
        }
    }

    fn register_action(
        &mut self,
        plugin_id: SharedString,
        spec: actions::ActionSpec,
        cx: &mut Context<Self>,
    ) -> Result<(), HostError> {
        let action_id = spec.id().clone();
        let registry = ActionRegistry::global(cx);
        if registry.spec(action_id.as_str()).is_some() || registry.has_handler(action_id.as_str()) {
            return Err(HostError::InvalidArgument(format!(
                "the action id `{action_id}` is already taken"
            )));
        }
        let manager = cx.weak_entity();
        let handler_plugin = plugin_id.clone();
        let handler_action = action_id.clone();
        let registry = ActionRegistry::global_mut(cx);
        registry.register(spec);
        registry.on_run(action_id.clone(), move |_window, cx| {
            if let Some(manager) = manager.upgrade() {
                manager
                    .read(cx)
                    .run_plugin_action(&handler_plugin, handler_action.as_str());
            }
        });
        if let Some(entry) = self.plugins.get_mut(&plugin_id) {
            entry.actions.push(action_id.clone());
        }
        cx.emit(PluginEvent::ActionRegistered {
            plugin_id,
            action_id,
        });
        Ok(())
    }
}

/// `relative` inside the (canonical) package directory, following links:
/// a file that resolves outside the package is refused.
fn package_file(package: &Path, relative: &Path) -> Result<PathBuf, String> {
    let full = package.join(relative);
    match full.canonicalize() {
        Ok(real) if real.is_file() && real.starts_with(package) => Ok(real),
        Ok(_) => Err(format!(
            "{} is not a file inside the plugin package",
            relative.display()
        )),
        Err(_) => Err(format!(
            "{} is missing from the package",
            relative.display()
        )),
    }
}
