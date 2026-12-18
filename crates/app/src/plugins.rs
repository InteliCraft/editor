//! The plugin host as the application runs it: the manager, the workspace
//! bridge, and the seams plugins reach the editor and the languages through.

use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::{App, AppContext as _, Entity, SharedString, WeakEntity};
use lang_api::{LanguageConfig, LanguageId, LanguageRegistry};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, MarketplaceEvent};
use plugin_host::{Grammar, LanguageHost, PluginHostConfig, PluginManager};
use plugin_ui::{PluginUiBridge, WorkspaceEditorHost};

use crate::file_tab::FileTab;
use crate::language_servers::LanguageServers;

/// The running plugin host.
#[derive(Clone)]
pub struct Plugins {
    manager: Entity<PluginManager>,
    bridge: Entity<PluginUiBridge>,
    marketplace: Option<Entity<Marketplace>>,
}

/// The action the "Plugin updates available" balloon's Update link runs.
pub const UPDATE_PLUGINS: &str = "Intelicraft.UpdatePlugins";

impl Plugins {
    /// Creates the manager and the bridge, installs the editor and language
    /// hosts, and schedules discovery and activation for after the current
    /// update, so the first window is built before any plugin loads. Each
    /// plugin then compiles and runs on its own thread; the ones the user
    /// disabled stay off.
    ///
    /// With a marketplace configuration, the marketplace checks for updates
    /// at startup and every 24 hours and announces them in a balloon.
    pub(crate) fn start(
        config: PluginHostConfig,
        marketplace: Option<MarketplaceConfig>,
        languages: Option<&Entity<LanguageServers>>,
        cx: &mut App,
    ) -> Self {
        let manager = cx.new(|cx| PluginManager::new(config, cx));
        let bridge = cx.new(|cx| PluginUiBridge::new(manager.clone(), cx));
        let windows = bridge.read(cx).workspace_windows();
        let editor_host = WorkspaceEditorHost::new(windows)
            .with_open_file(Rc::new(|path, window, cx| {
                Some(FileTab::item(path, window, cx))
            }))
            .with_file_editor_resolver(Rc::new(|item, cx| {
                FileTab::of(item).map(|tab| tab.read(cx).editor().clone())
            }));
        let language_host = AppLanguageHost {
            languages: languages.map(Entity::downgrade),
        };
        manager.update(cx, |manager, _| {
            manager.set_editor_host(Rc::new(editor_host));
            manager.set_language_host(Rc::new(language_host));
        });
        let starting = manager.downgrade();
        cx.spawn(async move |cx| {
            let _ = starting.update(cx, |manager, cx| manager.start(cx));
        })
        .detach();
        let marketplace = marketplace.map(|config| start_marketplace(&manager, config, cx));
        Self {
            manager,
            bridge,
            marketplace,
        }
    }

    /// The marketplace, when the application browses one.
    pub fn marketplace(&self) -> Option<&Entity<Marketplace>> {
        self.marketplace.as_ref()
    }

    /// The plugin manager.
    pub fn manager(&self) -> &Entity<PluginManager> {
        &self.manager
    }

    /// The bridge that shows plugin contributions in workspace windows.
    pub fn bridge(&self) -> &Entity<PluginUiBridge> {
        &self.bridge
    }
}

/// Creates the marketplace, schedules its update checks, and wires the
/// "Plugin updates available" balloon and its Update action.
fn start_marketplace(
    manager: &Entity<PluginManager>,
    config: MarketplaceConfig,
    cx: &mut App,
) -> Entity<Marketplace> {
    let marketplace = cx.new(|cx| Marketplace::new(manager.clone(), config, cx));
    let registry = ActionRegistry::global_mut(cx);
    if registry.spec(UPDATE_PLUGINS).is_none() {
        registry.register(
            ActionSpec::new(UPDATE_PLUGINS, "Update Plugins")
                .with_description("Install the available plugin updates"),
        );
    }
    let updating = marketplace.downgrade();
    registry.on_run(UPDATE_PLUGINS, move |_, cx| {
        if let Some(marketplace) = updating.upgrade() {
            marketplace.update(cx, |marketplace, cx| marketplace.update_all(cx));
        }
    });
    cx.subscribe(&marketplace, |marketplace, event: &MarketplaceEvent, cx| {
        if let MarketplaceEvent::UpdatesAvailable { .. } = event {
            announce_updates(&marketplace, cx);
        }
    })
    .detach();
    // After the first window, like discovery.
    let checking = marketplace.downgrade();
    cx.spawn(async move |cx| {
        let _ = checking.update(cx, |marketplace, cx| marketplace.start_update_checks(cx));
    })
    .detach();
    marketplace
}

/// IntelliJ's "Plugin updates available" balloon, in the active window.
fn announce_updates(marketplace: &Entity<Marketplace>, cx: &mut App) {
    let names: Vec<String> = marketplace
        .read(cx)
        .updates(cx)
        .iter()
        .map(|update| format!("{} {}", update.name(), update.available()))
        .collect();
    if names.is_empty() {
        return;
    }
    let Some(window) = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())
    else {
        return;
    };
    let content = format!("Updates are ready for {}.", names.join(", "));
    let _ = window.update(cx, |_, window, cx| {
        workspace::notify(
            window,
            workspace::Notification::info("Plugin updates available", content)
                .with_link("Update", UPDATE_PLUGINS)
                .with_link("Show Plugins", settings::SHOW_PLUGINS),
            cx,
        );
    });
}

/// Feeds the language contributions of plugins to the language registry and
/// the language servers.
struct AppLanguageHost {
    languages: Option<WeakEntity<LanguageServers>>,
}

impl LanguageHost for AppLanguageHost {
    fn lsp_server_registered(&self, config: &plugin_host::LspServerConfig, cx: &mut App) {
        let Some(languages) = self.languages.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        let mut server =
            lang_lsp::LspServerConfig::new(config.id().clone(), config.command().to_string())
                .args(config.args().iter().map(|arg| arg.to_string()));
        if let Some(options) = config.initialization_options() {
            server = server.initialization_options(options.clone());
        }
        let language_id = config.language_id().clone();
        ensure_language(&language_id, config.file_globs(), cx);
        let contribution = Some((config.plugin_id().clone(), language_id));
        languages.update(cx, |languages, cx| {
            languages.register_server(server, contribution, cx);
        });
    }

    fn grammar_registered(&self, grammar: &Grammar, cx: &mut App) {
        // The editor highlights with the grammars built into gpui-component;
        // a plugin grammar makes its files known as the language, and they
        // highlight once a grammar of that name is available.
        ensure_language(grammar.language_id(), grammar.file_globs(), cx);
    }

    fn contributions_removed(&self, plugin_id: &str, cx: &mut App) {
        if let Some(languages) = self.languages.as_ref().and_then(WeakEntity::upgrade) {
            languages.update(cx, |languages, _| languages.remove_plugin(plugin_id));
        }
    }
}

/// Registers `language_id` for `globs` unless the registry knows it.
fn ensure_language(language_id: &SharedString, globs: &[SharedString], cx: &mut App) {
    let registry = LanguageRegistry::global_mut(cx);
    let id = LanguageId::new(language_id.clone());
    if registry.get(&id).is_some() || globs.is_empty() {
        return;
    }
    registry.register(
        LanguageConfig::new(id, language_id.clone())
            .file_names(globs.iter().cloned())
            .grammar(language_id.clone()),
    );
}
