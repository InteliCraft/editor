//! [`Marketplace`]: the plugin repository as the UI sees it, and every
//! install, update and uninstall, run without a restart.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, Task,
};
use semver::Version;

use super::client::{MarketplaceClient, MarketplaceError, ProxySetting};
use super::index::{DEFAULT_INDEX_URL, MarketplaceIndex};
use super::keys::TRUSTED_KEYS;
use crate::manager::{PermissionRequest, PluginManager};
use crate::package::{self, StagedPackage};

/// How often the update check runs.
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Where the marketplace looks, and how.
#[derive(Clone, Debug, Default)]
pub struct MarketplaceConfig {
    index_url: Option<String>,
    cache_dir: Option<PathBuf>,
    proxy: Option<ProxySetting>,
    trusted_keys: Option<Vec<[u8; 32]>>,
}

impl MarketplaceConfig {
    /// The published index, no cache, the proxy resolver's proxy.
    pub fn new() -> Self {
        Self::default()
    }

    /// The published index cached in `<cache dir>/intelicraft/marketplace`.
    pub fn for_user() -> Self {
        Self {
            cache_dir: dirs::cache_dir().map(|dir| dir.join("intelicraft").join("marketplace")),
            ..Self::default()
        }
    }

    /// Reads the index at `url` unless the user chose another one.
    pub fn with_index_url(mut self, url: impl Into<String>) -> Self {
        self.index_url = Some(url.into());
        self
    }

    /// Caches the index (and its ETag) in `dir`.
    pub fn with_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(dir.into());
        self
    }

    /// Uses `proxy` instead of the resolver's.
    pub fn with_proxy(mut self, proxy: ProxySetting) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// Trusts `keys` (Ed25519 public keys) to sign the index instead of the
    /// pinned [`TRUSTED_KEYS`]. With any key trusted, the index must be
    /// signed by one unless the user chose another repository.
    pub fn with_trusted_keys(mut self, keys: impl Into<Vec<[u8; 32]>>) -> Self {
        self.trusted_keys = Some(keys.into());
        self
    }
}

/// What the marketplace is doing to a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Downloading and installing.
    Installing,
    /// Downloading and replacing the installed version.
    Updating,
}

/// A newer version of an installed plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    plugin_id: SharedString,
    name: SharedString,
    installed: Version,
    available: Version,
}

impl AvailableUpdate {
    /// The plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Its display name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The installed version.
    pub fn installed(&self) -> &Version {
        &self.installed
    }

    /// The version the update installs.
    pub fn available(&self) -> &Version {
        &self.available
    }
}

/// What [`Marketplace`] emits.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MarketplaceEvent {
    /// A fresh index arrived.
    IndexLoaded,
    /// The scheduled check found updates for installed plugins: show
    /// "Plugin updates available".
    UpdatesAvailable {
        /// How many plugins have one.
        count: usize,
    },
    /// An installed plugin asks for capabilities the user must allow.
    PermissionRequested(PermissionRequest),
    /// A plugin was installed or updated and is loaded.
    Installed {
        /// The plugin.
        plugin_id: SharedString,
        /// Its version now.
        version: Version,
    },
    /// A plugin was uninstalled.
    Uninstalled {
        /// The plugin.
        plugin_id: SharedString,
    },
    /// An operation failed.
    Failed {
        /// The plugin, when the failure is about one.
        plugin_id: Option<SharedString>,
        /// What went wrong, fit to show.
        message: SharedString,
    },
}

/// The key under which an install from disk is tracked: its plugin id is
/// known only once the package is read.
const DISK_INSTALL: &str = "\0disk";

/// The plugin repository and the operations on installed plugins.
///
/// Network and file work runs on the background executor; results are
/// applied here and to the [`PluginManager`] on the UI thread.
pub struct Marketplace {
    manager: Entity<PluginManager>,
    config: MarketplaceConfig,
    index: Option<Arc<MarketplaceIndex>>,
    index_verified: bool,
    loading: bool,
    load_error: Option<SharedString>,
    operations: HashMap<SharedString, Operation>,
    errors: HashMap<SharedString, SharedString>,
    tasks: HashMap<SharedString, Task<()>>,
    refresh_task: Option<Task<()>>,
    check_task: Option<Task<()>>,
    _manager_changed: Subscription,
}

impl EventEmitter<MarketplaceEvent> for Marketplace {}

impl Marketplace {
    /// A marketplace installing into `manager`'s plugins directory. Nothing
    /// is fetched until [`refresh`](Self::refresh) or
    /// [`start_update_checks`](Self::start_update_checks).
    pub fn new(
        manager: Entity<PluginManager>,
        config: MarketplaceConfig,
        cx: &mut Context<Self>,
    ) -> Self {
        let manager_changed = cx.observe(&manager, |_, _, cx| cx.notify());
        Self {
            manager,
            config,
            index: None,
            index_verified: false,
            loading: false,
            load_error: None,
            operations: HashMap::new(),
            errors: HashMap::new(),
            tasks: HashMap::new(),
            refresh_task: None,
            check_task: None,
            _manager_changed: manager_changed,
        }
    }

    /// The plugin manager installs go to.
    pub fn manager(&self) -> &Entity<PluginManager> {
        &self.manager
    }

    /// The index URL in effect: the user's choice, else the configured
    /// one, else [`DEFAULT_INDEX_URL`].
    pub fn index_url(&self, cx: &App) -> String {
        self.manager
            .read(cx)
            .index_url()
            .map(str::to_owned)
            .or_else(|| self.config.index_url.clone())
            .unwrap_or_else(|| DEFAULT_INDEX_URL.to_owned())
    }

    /// Changes the index URL (Manage Plugin Repositories…), remembers it,
    /// and reloads. `None` or the default URL restores the default.
    pub fn set_index_url(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        let url = url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty() && url != DEFAULT_INDEX_URL);
        self.manager
            .update(cx, |manager, _| manager.set_index_url(url));
        self.index = None;
        self.index_verified = false;
        self.refresh(cx);
    }

    /// Whether the user chose a repository of their own (Manage Plugin
    /// Repositories…) instead of the published one.
    pub fn is_custom_repository(&self, cx: &App) -> bool {
        self.manager.read(cx).index_url().is_some()
    }

    /// The client for the current index URL. The published repository must
    /// be signed by a trusted key once there is one; a repository the user
    /// chose may be unsigned.
    pub fn client(&self, cx: &App) -> MarketplaceClient {
        let trusted_keys = self
            .config
            .trusted_keys
            .clone()
            .unwrap_or_else(|| TRUSTED_KEYS.to_vec());
        let mut client = MarketplaceClient::new(self.index_url(cx))
            .with_signature_required(!self.is_custom_repository(cx) && !trusted_keys.is_empty())
            .with_trusted_keys(trusted_keys);
        if let Some(dir) = &self.config.cache_dir {
            client = client.with_cache_dir(dir);
        }
        if let Some(proxy) = &self.config.proxy {
            client = client.with_proxy(proxy.clone());
        }
        client
    }

    /// The last index fetched.
    pub fn index(&self) -> Option<&Arc<MarketplaceIndex>> {
        self.index.as_ref()
    }

    /// Whether the last index fetched carries a valid signature by a
    /// trusted key. A repository the user chose may be unsigned.
    pub fn is_index_verified(&self) -> bool {
        self.index.is_some() && self.index_verified
    }

    /// Whether the index is being fetched.
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// Why the last fetch failed.
    pub fn load_error(&self) -> Option<&SharedString> {
        self.load_error.as_ref()
    }

    /// What is being done to a plugin.
    pub fn operation(&self, plugin_id: &str) -> Option<Operation> {
        self.operations.get(plugin_id).copied()
    }

    /// Why the last operation on a plugin failed.
    pub fn error(&self, plugin_id: &str) -> Option<&SharedString> {
        self.errors.get(plugin_id)
    }

    /// Uses `index` as if it had just been fetched, unsigned (previews,
    /// offline scenes).
    pub fn set_index(&mut self, index: MarketplaceIndex, cx: &mut Context<Self>) {
        self.index = Some(Arc::new(index));
        self.index_verified = false;
        self.load_error = None;
        cx.emit(MarketplaceEvent::IndexLoaded);
        cx.notify();
    }

    /// Fetches the index again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.fetch(false, cx);
    }

    /// Checks for updates now and then every [`UPDATE_CHECK_INTERVAL`];
    /// each check that finds some emits
    /// [`MarketplaceEvent::UpdatesAvailable`].
    pub fn start_update_checks(&mut self, cx: &mut Context<Self>) {
        self.check_task = Some(cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.fetch(true, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(UPDATE_CHECK_INTERVAL).await;
            }
        }));
    }

    /// Stops the update checks [`Self::start_update_checks`] started.
    pub fn stop_update_checks(&mut self) {
        self.check_task = None;
    }

    /// Whether the update checks run.
    pub fn is_checking_for_updates(&self) -> bool {
        self.check_task.is_some()
    }

    fn fetch(&mut self, announce_updates: bool, cx: &mut Context<Self>) {
        let client = self.client(cx);
        self.loading = true;
        cx.notify();
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { client.fetch_index() })
                .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(fetch) => {
                        this.index_verified = fetch.is_verified();
                        this.index = Some(Arc::new(fetch.into_index()));
                        this.load_error = None;
                        cx.emit(MarketplaceEvent::IndexLoaded);
                        let count = this.updates(cx).len();
                        if announce_updates && count > 0 {
                            cx.emit(MarketplaceEvent::UpdatesAvailable { count });
                        }
                    }
                    Err(error) => {
                        log::warn!("cannot load the plugin index: {error}");
                        this.load_error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Installed plugins with a newer stable version in the index.
    pub fn updates(&self, cx: &App) -> Vec<AvailableUpdate> {
        let Some(index) = &self.index else {
            return Vec::new();
        };
        let manager = self.manager.read(cx);
        manager
            .plugins()
            .filter(|info| manager.is_installed(info.id()))
            .filter_map(|info| {
                let installed = info.manifest().version();
                let update = index.plugin(info.id())?.update_for(installed)?;
                Some(AvailableUpdate {
                    plugin_id: info.id().to_owned().into(),
                    name: info.manifest().name().to_owned().into(),
                    installed: installed.clone(),
                    available: update.version().clone(),
                })
            })
            .collect()
    }

    /// Downloads and installs `version` of a plugin from the index (the
    /// newest stable one when `None`), replacing an installed version.
    /// Returns at once; watch [`MarketplaceEvent::Installed`] and
    /// [`MarketplaceEvent::Failed`].
    pub fn install(
        &mut self,
        plugin_id: &str,
        version: Option<&Version>,
        cx: &mut Context<Self>,
    ) -> Result<(), MarketplaceError> {
        let index = self
            .index
            .clone()
            .ok_or_else(|| MarketplaceError::NotFound("plugin index yet".into()))?;
        let plugin = index
            .plugin(plugin_id)
            .ok_or_else(|| MarketplaceError::NotFound(format!("plugin `{plugin_id}`")))?;
        let chosen = match version {
            Some(version) => plugin.version(version).ok_or_else(|| {
                MarketplaceError::NotFound(format!("version {version} of `{plugin_id}`"))
            })?,
            None => plugin
                .latest(false)
                .ok_or_else(|| MarketplaceError::Incompatible(plugin_id.to_owned()))?,
        };
        if !chosen.is_supported() {
            return Err(MarketplaceError::Incompatible(plugin_id.to_owned()));
        }
        let plugins_dir = self.plugins_dir(cx)?;
        let key = SharedString::from(plugin_id.to_owned());
        if self.operations.contains_key(&key) {
            return Ok(());
        }
        let operation = if self.manager.read(cx).plugin(plugin_id).is_some() {
            Operation::Updating
        } else {
            Operation::Installing
        };
        self.operations.insert(key.clone(), operation);
        self.errors.remove(&key);
        cx.notify();

        let client = self.client(cx);
        let version = chosen.clone();
        let id = plugin_id.to_owned();
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let staged = cx
                .background_spawn(async move { client.download(&id, &version, &plugins_dir) })
                .await
                .map_err(|error| error.to_string());
            this.update(cx, |this, cx| this.finish(task_key, staged, cx))
                .ok();
        });
        self.tasks.insert(key, task);
        Ok(())
    }

    /// Updates one plugin to the newest stable version.
    pub fn update(
        &mut self,
        plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), MarketplaceError> {
        self.install(plugin_id, None, cx)
    }

    /// Updates every plugin that has an update.
    pub fn update_all(&mut self, cx: &mut Context<Self>) {
        for update in self.updates(cx) {
            if let Err(error) = self.update(update.plugin_id(), cx) {
                self.fail(Some(update.plugin_id().clone()), error.to_string(), cx);
            }
        }
    }

    /// Installs a `.zip` package or a package directory from disk ("Install
    /// Plugin from Disk…"). Returns at once.
    pub fn install_from_disk(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let plugins_dir = match self.plugins_dir(cx) {
            Ok(dir) => dir,
            Err(error) => return self.fail(None, error.to_string(), cx),
        };
        let key = SharedString::from(DISK_INSTALL);
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let staged = cx
                .background_spawn(async move { stage_from_disk(&path, &plugins_dir) })
                .await;
            this.update(cx, |this, cx| this.finish(task_key, staged, cx))
                .ok();
        });
        self.tasks.insert(key, task);
    }

    /// Uninstalls a plugin without a restart.
    pub fn uninstall(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let result = self
            .manager
            .update(cx, |manager, cx| manager.uninstall(plugin_id, cx));
        let key = SharedString::from(plugin_id.to_owned());
        match result {
            Ok(()) => {
                self.errors.remove(&key);
                cx.emit(MarketplaceEvent::Uninstalled { plugin_id: key });
            }
            Err(error) => self.fail(Some(key), error.to_string(), cx),
        }
        cx.notify();
    }

    /// Applies the user's answer to a permission prompt.
    pub fn resolve_permission(
        &mut self,
        request: &PermissionRequest,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        let result = self.manager.update(cx, |manager, cx| {
            manager.resolve_permission(request, allow, cx)
        });
        if let Err(error) = result {
            self.fail(Some(request.plugin_id().clone()), error.to_string(), cx);
        }
        cx.notify();
    }

    /// Applies a per-rule answer to a permission prompt: the rules in
    /// `allowed` are granted, the request's others denied.
    pub fn resolve_permission_rules(
        &mut self,
        request: &PermissionRequest,
        allowed: &[crate::CapabilityRule],
        cx: &mut Context<Self>,
    ) {
        let result = self.manager.update(cx, |manager, cx| {
            manager.resolve_permission_rules(request, true, allowed, cx)
        });
        if let Err(error) = result {
            self.fail(Some(request.plugin_id().clone()), error.to_string(), cx);
        }
        cx.notify();
    }

    fn plugins_dir(&self, cx: &App) -> Result<PathBuf, MarketplaceError> {
        self.manager
            .read(cx)
            .config()
            .plugins_dir()
            .map(Path::to_path_buf)
            .ok_or_else(|| {
                MarketplaceError::Install(package::InstallError::Io(
                    "plugins are not installed anywhere in this session".into(),
                ))
            })
    }

    fn finish(
        &mut self,
        key: SharedString,
        staged: Result<StagedPackage, String>,
        cx: &mut Context<Self>,
    ) {
        self.tasks.remove(&key);
        self.operations.remove(&key);
        let known = (key.as_ref() != DISK_INSTALL).then(|| key.clone());
        let staged = match staged {
            Ok(staged) => staged,
            Err(message) => return self.fail(known, message, cx),
        };
        let plugin_id = SharedString::from(staged.manifest().id().to_owned());
        let version = staged.manifest().version().clone();
        let result = self
            .manager
            .update(cx, |manager, cx| manager.install(staged, cx));
        match result {
            Ok(outcome) => {
                self.errors.remove(&plugin_id);
                cx.emit(MarketplaceEvent::Installed { plugin_id, version });
                if let Some(request) = outcome.permission() {
                    cx.emit(MarketplaceEvent::PermissionRequested(request.clone()));
                }
            }
            Err(error) => self.fail(Some(plugin_id), error.to_string(), cx),
        }
        cx.notify();
    }

    fn fail(&mut self, plugin_id: Option<SharedString>, message: String, cx: &mut Context<Self>) {
        log::warn!(
            "plugin operation failed{}: {message}",
            plugin_id
                .as_ref()
                .map(|id| format!(" for {id}"))
                .unwrap_or_default()
        );
        let message = SharedString::from(message);
        if let Some(id) = &plugin_id {
            self.errors.insert(id.clone(), message.clone());
        }
        cx.emit(MarketplaceEvent::Failed { plugin_id, message });
        cx.notify();
    }
}

fn stage_from_disk(path: &Path, plugins_dir: &Path) -> Result<StagedPackage, String> {
    let staged = if path.is_dir() {
        package::stage_dir(path, plugins_dir)
    } else {
        package::stage_zip(path, plugins_dir, None, None)
    };
    staged.map_err(|error| error.to_string())
}
