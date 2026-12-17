//! The plugin host as the application runs it: the manager, the workspace
//! bridge, and the seams plugins reach the editor and the languages through.

use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Entity, SharedString, WeakEntity};
use lang_api::{LanguageConfig, LanguageId, LanguageRegistry};
use plugin_host::{Grammar, LanguageHost, PluginHostConfig, PluginManager};
use plugin_ui::{PluginUiBridge, WorkspaceEditorHost};

use crate::file_tab::FileTab;
use crate::language_servers::LanguageServers;

/// The running plugin host.
#[derive(Clone)]
pub struct Plugins {
    manager: Entity<PluginManager>,
    bridge: Entity<PluginUiBridge>,
}

impl Plugins {
    /// Creates the manager and the bridge, installs the editor and language
    /// hosts, and schedules discovery and activation for after the current
    /// update, so the first window is built before any plugin loads. Each
    /// plugin then compiles and runs on its own thread.
    pub(crate) fn start(
        config: PluginHostConfig,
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
            let _ = starting.update(cx, |manager, cx| {
                manager.discover(cx);
                manager.enable_all(cx);
            });
        })
        .detach();
        Self { manager, bridge }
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
