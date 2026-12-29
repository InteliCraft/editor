//! The plugin host as the application runs it: the manager, the workspace
//! bridge, and the seams plugins reach the editor and the languages through.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::{App, AppContext as _, Entity, SharedString, WeakEntity};
use lang_api::{LanguageConfig, LanguageId, LanguageRegistry};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, MarketplaceEvent};
use plugin_host::{
    AppearanceFile, DeclaredLanguage, Grammar, HostError, LanguageGrammar, LanguageHost,
    LanguageQueries, PluginHostConfig, PluginManager, QueryFiles,
};
use plugin_ui::{PluginUiBridge, WorkspaceEditorHost};

use crate::file_tab::FileTab;
use crate::language_servers::LanguageServers;

/// The running plugin host.
#[derive(Clone)]
pub struct Plugins {
    discovered: Rc<Cell<bool>>,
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
            ..Default::default()
        };
        manager.update(cx, |manager, _| {
            manager.set_editor_host(Rc::new(editor_host));
            manager.set_language_host(Rc::new(language_host));
        });
        crate::keymap::watch_plugins(&manager, cx);
        let starting = manager.downgrade();
        let discovered = Rc::new(Cell::new(false));
        let ready = discovered.clone();
        cx.spawn(async move |cx| {
            let _ = starting.update(cx, |manager, cx| {
                manager.start(cx);
                ready.set(true);
            });
        })
        .detach();
        let marketplace = marketplace.map(|config| start_marketplace(&manager, config, cx));
        Self {
            discovered,
            manager,
            bridge,
            marketplace,
        }
    }

    pub(crate) fn discovered(&self) -> bool {
        self.discovered.get()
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
    // After the first window, like discovery; unless Advanced Settings
    // turned the checks off (the settings sync starts and stops them later).
    let checking = marketplace.downgrade();
    cx.spawn(async move |cx| {
        let _ = checking.update(cx, |marketplace, cx| {
            let enabled = cx
                .try_global::<settings::SettingsStore>()
                .is_none_or(|store| store.settings().advanced.plugin_update_checks);
            if enabled && !marketplace.is_checking_for_updates() {
                marketplace.start_update_checks(cx);
            }
        });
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
                .with_group(workspace::notification_group_ids::PLUGIN_UPDATES)
                .with_link("Update", UPDATE_PLUGINS)
                .with_link("Show Plugins", settings::SHOW_PLUGINS),
            cx,
        );
    });
}

/// Feeds the language contributions of plugins to the language registry,
/// the language servers and the editor's highlighter.
#[derive(Default)]
struct AppLanguageHost {
    languages: Option<WeakEntity<LanguageServers>>,
    /// The WebAssembly grammars each plugin registered, by plugin id.
    grammars: Rc<RefCell<HashMap<SharedString, Vec<SharedString>>>>,
    /// The WebAssembly grammars plugins registered that are still loading.
    pending_grammars: Rc<RefCell<HashSet<SharedString>>>,
    /// What each plugin's manifest declared and its queries, by plugin id.
    declared: Rc<RefCell<HashMap<SharedString, Declared>>>,
    /// The plugin that provides each language id, declared or registered.
    /// The first plugin to ask for an id keeps it until it stops.
    owners: Rc<RefCell<HashMap<SharedString, SharedString>>>,
}

/// The declarations of one plugin, to take back when it stops.
#[derive(Default)]
struct Declared {
    /// Languages put in the registry.
    languages: Vec<LanguageId>,
    /// Grammars registered for declared languages.
    grammars: Vec<SharedString>,
    /// Grammars given extra queries.
    queries: Vec<SharedString>,
    /// Grammars whose WebAssembly module is still loading.
    loading: Vec<SharedString>,
    /// Theme ids.
    themes: Vec<String>,
    /// Whether the plugin added editor color schemes.
    schemes: bool,
}

impl AppLanguageHost {
    fn declared(&self, plugin_id: &SharedString) -> std::cell::RefMut<'_, Declared> {
        std::cell::RefMut::map(self.declared.borrow_mut(), |declared| {
            declared.entry(plugin_id.clone()).or_default()
        })
    }

    /// Gives `language_id` to `plugin_id` unless another plugin provides
    /// it already: then the error names that plugin.
    fn claim_language(
        &self,
        language_id: &SharedString,
        plugin_id: &SharedString,
    ) -> Result<(), String> {
        let mut owners = self.owners.borrow_mut();
        match owners.get(language_id) {
            Some(owner) if owner != plugin_id => Err(format!(
                "the language `{language_id}` is already provided by the plugin `{owner}`"
            )),
            _ => {
                owners.insert(language_id.clone(), plugin_id.clone());
                Ok(())
            }
        }
    }

    /// Whether some plugin is loading a grammar named `grammar`.
    fn is_loading(&self, grammar: &str) -> bool {
        self.declared
            .borrow()
            .values()
            .any(|declared| declared.loading.iter().any(|name| name == grammar))
    }
}

/// Reads the query files other than `highlights.scm`.
fn query_sources(files: &QueryFiles) -> Result<editor::LanguageQuerySources, HostError> {
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|error| HostError::Failed(format!("cannot read {}: {error}", path.display())))
    };
    let mut sources = editor::LanguageQuerySources::new();
    if let Some(path) = files.brackets() {
        sources = sources.brackets(read(path)?);
    }
    if let Some(path) = files.indents() {
        sources = sources.indents(read(path)?);
    }
    if let Some(path) = files.outline() {
        sources = sources.outline(read(path)?);
    }
    if let Some(path) = files.injections() {
        sources = sources.injections(read(path)?);
    }
    if let Some(path) = files.folds() {
        sources = sources.folds(read(path)?);
    }
    Ok(sources)
}

/// The registry entry of a declared language.
fn language_config(
    language: &DeclaredLanguage,
    grammar: Option<&SharedString>,
) -> Result<LanguageConfig, HostError> {
    let mut config = LanguageConfig::new(
        LanguageId::new(language.id().clone()),
        language.name().clone(),
    )
    .file_names(language.files().iter().cloned())
    .brackets(language.brackets().iter().cloned());
    if let Some(token) = language.line_comment() {
        config = config.line_comment(token.clone());
    }
    if let Some((open, close)) = language.block_comment() {
        config = config.block_comment(open.clone(), close.clone());
    }
    if let Some(unit) = language.indent() {
        config = config.indent_unit(unit.clone());
    }
    if let Some(pattern) = language.first_line() {
        let pattern = regex::Regex::new(pattern).map_err(|error| {
            HostError::InvalidArgument(format!("the first-line pattern does not compile: {error}"))
        })?;
        config = config.first_line(pattern);
    }
    if let Some(grammar) = grammar {
        config = config.grammar(grammar.clone());
    }
    Ok(config)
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
        let options = config.options();
        server = server.root_markers(options.root_markers().iter().cloned());
        if let Some(settings) = options.settings() {
            server = server.settings(settings.clone());
        }
        let language_id = config.language_id().clone();
        ensure_language(&language_id, config.file_globs(), cx);
        let contribution = Some((config.plugin_id().clone(), language_id));
        languages.update(cx, |languages, cx| {
            languages.register_with_options(server, contribution, options.clone(), cx);
        });
    }

    fn grammar_registered(&self, grammar: &Grammar, cx: &mut App) {
        let language_id = grammar.language_id().clone();
        // A language the editor already highlights keeps its own grammar.
        let builtin = LanguageRegistry::try_global(cx)
            .and_then(|registry| registry.get(&LanguageId::new(language_id.clone())))
            .and_then(|config| config.grammar_name().cloned())
            .filter(|name| !editor::is_wasm_grammar(name));
        if let Some(name) = builtin {
            log::warn!(
                "plugin {}: `{language_id}` already highlights with the built-in `{name}` grammar",
                grammar.plugin_id()
            );
            return;
        }
        let plugin_id = grammar.plugin_id().clone();
        // Two plugins with the same language: the first one keeps it.
        if let Err(taken) = self.claim_language(&language_id, &plugin_id) {
            log::warn!("plugin {plugin_id}: its grammar is not used: {taken}");
            return;
        }
        let globs = grammar.file_globs().to_vec();
        let wasm_path = grammar.grammar_path().to_path_buf();
        let highlights_path = grammar.highlights_path().map(Path::to_path_buf);
        let grammars = self.grammars.clone();
        let pending = self.pending_grammars.clone();
        pending.borrow_mut().insert(language_id.clone());
        // Reading and compiling the module stays off the UI thread.
        let loading = cx.background_spawn({
            let language_id = language_id.clone();
            async move { load_wasm_grammar(&language_id, &wasm_path, highlights_path.as_deref()) }
        });
        cx.spawn(async move |cx| {
            let loaded = loading.await;
            pending.borrow_mut().remove(&language_id);
            cx.update(|cx| match loaded {
                Ok(()) => {
                    grammars
                        .borrow_mut()
                        .entry(plugin_id)
                        .or_default()
                        .push(language_id.clone());
                    ensure_language(&language_id, &globs, cx);
                    // Files already open take the new grammar.
                    refresh_open_editors(cx);
                }
                Err(error) => log::warn!(
                    "plugin {plugin_id}: cannot load the `{language_id}` grammar: {error:#}"
                ),
            })
        })
        .detach();
    }

    fn language_declared(
        &self,
        language: &DeclaredLanguage,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let plugin_id = language.plugin_id().clone();
        let id = language.id().clone();
        // Two plugins with the same language: the first one keeps it, and
        // the second fails to load with a message naming the first.
        self.claim_language(&id, &plugin_id)
            .map_err(HostError::Failed)?;
        let queries = query_sources(language.queries())?;
        let highlights = language
            .queries()
            .highlights()
            .map(|path| {
                std::fs::read_to_string(path).map_err(|error| {
                    HostError::Failed(format!("cannot read {}: {error}", path.display()))
                })
            })
            .transpose()?;
        // The editor's grammar for the language: its own name, so its
        // queries apply to its files alone; a bundled grammar of the same
        // name is used as it is.
        let grammar = match language.grammar() {
            None => None,
            Some(LanguageGrammar::Bundled(bundled)) if *bundled == id => Some(id.clone()),
            Some(LanguageGrammar::Bundled(bundled)) => {
                editor::register_grammar_alias(&id, bundled, highlights.as_deref())
                    .map_err(|error| HostError::Failed(format!("{error:#}")))?;
                self.declared(&plugin_id).grammars.push(id.clone());
                Some(id.clone())
            }
            Some(LanguageGrammar::Wasm(wasm_path)) => {
                if LanguageRegistry::try_global(cx)
                    .and_then(|registry| registry.get(&LanguageId::new(id.clone())))
                    .and_then(|config| config.grammar_name().cloned())
                    .is_some_and(|name| !editor::is_wasm_grammar(&name))
                {
                    return Err(HostError::Failed(format!(
                        "the editor already highlights `{id}` with its own grammar"
                    )));
                }
                let wasm_path = wasm_path.clone();
                let highlights_path = language.queries().highlights().map(Path::to_path_buf);
                let loading = cx.background_spawn({
                    let id = id.clone();
                    async move { load_wasm_grammar(&id, &wasm_path, highlights_path.as_deref()) }
                });
                self.declared(&plugin_id).loading.push(id.clone());
                let declared = self.declared.clone();
                let (plugin, name) = (plugin_id.clone(), id.clone());
                cx.spawn(async move |cx| {
                    let loaded = loading.await;
                    cx.update(|cx| {
                        let mut all = declared.borrow_mut();
                        // The plugin stopped meanwhile: drop the grammar.
                        let Some(entry) = all.get_mut(&plugin) else {
                            editor::unregister_wasm_grammar(&name);
                            return;
                        };
                        entry.loading.retain(|loading| *loading != name);
                        match loaded {
                            Ok(()) => entry.grammars.push(name.clone()),
                            Err(error) => {
                                log::warn!(
                                    "plugin {plugin}: cannot load the `{name}` grammar: {error:#}"
                                )
                            }
                        }
                        drop(all);
                        refresh_open_editors(cx);
                    })
                })
                .detach();
                Some(id.clone())
            }
        };
        if let Some(grammar) = &grammar
            && !queries.is_empty()
        {
            editor::register_language_queries(grammar, queries)
                .map_err(|error| HostError::Failed(format!("{error:#}")))?;
            self.declared(&plugin_id).queries.push(grammar.clone());
        }
        let config = language_config(language, grammar.as_ref())?;
        editor::apply_language_editing(&config, cx);
        LanguageRegistry::global_mut(cx).register(config);
        self.declared(&plugin_id)
            .languages
            .push(LanguageId::new(id));
        refresh_open_editors(cx);
        Ok(())
    }

    fn queries_registered(&self, queries: &LanguageQueries, cx: &mut App) -> Result<(), HostError> {
        let language_id = queries.language_id();
        // The grammar of the language: a registered language's, else a
        // plugin grammar of that name still loading.
        let grammar = LanguageRegistry::try_global(cx)
            .and_then(|registry| registry.get(&LanguageId::new(language_id.clone())))
            .and_then(|config| config.grammar_name().cloned())
            .or_else(|| {
                let loading = self.is_loading(language_id)
                    || self.pending_grammars.borrow().contains(language_id)
                    || editor::is_wasm_grammar(language_id);
                loading.then(|| language_id.clone())
            });
        let Some(grammar) = grammar else {
            return Err(HostError::NotFound(format!(
                "no grammar of the language `{language_id}` is registered"
            )));
        };
        let sources = query_sources(queries.files())?;
        editor::register_language_queries(&grammar, sources)
            .map_err(|error| HostError::InvalidArgument(format!("{error:#}")))?;
        self.declared(queries.plugin_id()).queries.push(grammar);
        refresh_open_editors(cx);
        Ok(())
    }

    fn theme_declared(&self, theme: &AppearanceFile, cx: &mut App) -> Result<(), HostError> {
        let json = std::fs::read_to_string(theme.path())
            .map_err(|error| HostError::Failed(format!("cannot read the file: {error}")))?;
        let id = ij_theme::register_theme(&json, Some(theme.package_dir()), cx)
            .map_err(|error| HostError::InvalidArgument(format!("{error:#}")))?;
        self.declared(theme.plugin_id()).themes.push(id.clone());
        // The user chose it in an earlier session: it applies now.
        let chosen = cx
            .try_global::<settings::SettingsStore>()
            .is_some_and(|store| {
                store
                    .settings()
                    .appearance
                    .preferred_theme(cx.window_appearance())
                    == id
            });
        if chosen {
            ij_theme::set_active_theme(&id, cx);
            cx.refresh_windows();
        }
        Ok(())
    }

    fn color_scheme_declared(
        &self,
        scheme: &AppearanceFile,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let xml = std::fs::read_to_string(scheme.path())
            .map_err(|error| HostError::Failed(format!("cannot read the file: {error}")))?;
        let names = ij_theme::register_editor_schemes(scheme.plugin_id(), &xml, cx)
            .map_err(|error| HostError::InvalidArgument(format!("{error:#}")))?;
        self.declared(scheme.plugin_id()).schemes = true;
        let chosen = cx
            .try_global::<settings::SettingsStore>()
            .map(|store| store.settings().color_scheme.scheme.clone())
            .filter(|chosen| names.contains(chosen));
        if let Some(chosen) = chosen {
            ij_theme::set_editor_scheme(Some(&chosen), cx);
            cx.refresh_windows();
        }
        Ok(())
    }

    fn contributions_removed(&self, plugin_id: &str, cx: &mut App) {
        self.owners
            .borrow_mut()
            .retain(|_, owner| owner.as_ref() != plugin_id);
        let declared = self.declared.borrow_mut().remove(plugin_id);
        if let Some(declared) = declared {
            for name in declared.queries {
                editor::unregister_language_queries(&name);
            }
            for name in declared.grammars.iter().chain(&declared.loading) {
                editor::unregister_wasm_grammar(name);
            }
            let registry = LanguageRegistry::global_mut(cx);
            for id in &declared.languages {
                // A language the editor knows goes back to its own entry.
                match editor::builtin_languages()
                    .into_iter()
                    .find(|builtin| builtin.id() == id)
                {
                    Some(builtin) => registry.register(builtin),
                    None => {
                        registry.unregister(id);
                    }
                }
            }
            for id in &declared.themes {
                ij_theme::unregister_theme(id, cx);
            }
            if declared.schemes {
                ij_theme::unregister_editor_schemes(plugin_id, cx);
            }
            if !declared.themes.is_empty() || declared.schemes {
                cx.refresh_windows();
            }
            refresh_open_editors(cx);
        }
        let names = self.grammars.borrow_mut().remove(plugin_id);
        if let Some(names) = names {
            for name in names {
                editor::unregister_wasm_grammar(&name);
            }
            // Their files are plain text again.
            refresh_open_editors(cx);
        }
        if let Some(languages) = self.languages.as_ref().and_then(WeakEntity::upgrade) {
            languages.update(cx, |languages, cx| languages.remove_plugin(plugin_id, cx));
        }
    }
}

/// Has every open editor pick its file's language again, after a plugin
/// grammar came or went.
fn refresh_open_editors(cx: &mut App) {
    for editor in editor::open_editors(cx) {
        editor.update(cx, |editor, cx| editor.refresh_language(cx));
    }
}

/// Reads a plugin's WebAssembly grammar and highlight query and registers
/// them with the editor as `language_id`. The module's grammar name is the
/// language id, else the file name without `tree-sitter-` (as
/// `tree-sitter build --wasm` names it).
fn load_wasm_grammar(
    language_id: &str,
    wasm_path: &Path,
    highlights_path: Option<&Path>,
) -> anyhow::Result<()> {
    let wasm = std::fs::read(wasm_path)?;
    let highlights = match highlights_path {
        Some(path) => std::fs::read_to_string(path)?,
        None => String::new(),
    };
    let stem = wasm_path
        .file_stem()
        .map(|stem| {
            stem.to_string_lossy()
                .trim_start_matches("tree-sitter-")
                .replace('-', "_")
        })
        .unwrap_or_default();
    editor::register_wasm_grammar(language_id, language_id, &wasm, &highlights).or_else(|error| {
        if stem.is_empty() || stem == language_id {
            return Err(error);
        }
        editor::register_wasm_grammar(language_id, &stem, &wasm, &highlights)
    })
}

/// Registers `language_id` for `globs` unless the registry knows it; a
/// known language without a grammar takes the grammar of that name.
fn ensure_language(language_id: &SharedString, globs: &[SharedString], cx: &mut App) {
    let registry = LanguageRegistry::global_mut(cx);
    let id = LanguageId::new(language_id.clone());
    if let Some(known) = registry.get(&id) {
        if known.grammar_name().is_none() && editor::is_wasm_grammar(language_id) {
            let config = known.clone().grammar(language_id.clone());
            registry.register(config);
        }
        return;
    }
    if globs.is_empty() {
        return;
    }
    registry.register(
        LanguageConfig::new(id, language_id.clone())
            .file_names(globs.iter().cloned())
            .grammar(language_id.clone()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use lang_lsp::{
        LanguageServer, ServerKey, StartedServer,
        rpc::pipe::pipe,
        testing::{FakeServerExit, run_fake_server},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn language_host(
        cx: &mut TestAppContext,
    ) -> (Entity<LanguageServers>, AppLanguageHost, Arc<AtomicUsize>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            ij_theme::init(cx);
            editor::init(cx);
        });
        let exits = Arc::new(AtomicUsize::new(0));
        let clean = exits.clone();
        let languages = cx.new(|cx| {
            LanguageServers::with_launcher(
                crate::builtin_servers(),
                Arc::new(move |config, root| {
                    let (client_tx, server_rx) = pipe();
                    let (server_tx, client_rx) = pipe();
                    let started =
                        LanguageServer::from_transport(config.clone(), root, client_rx, client_tx);
                    let (server, io, events) = started.into_parts();
                    let clean = clean.clone();
                    Ok(StartedServer::new(
                        server,
                        Box::pin(async move {
                            let (_, result) =
                                futures::future::join(io, run_fake_server(server_rx, server_tx))
                                    .await;
                            if result.unwrap() == FakeServerExit::Clean {
                                clean.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                        events,
                    ))
                }),
                cx,
            )
        });
        let host = AppLanguageHost {
            languages: Some(languages.downgrade()),
            ..Default::default()
        };
        (languages, host, exits)
    }

    #[gpui_kit::test]
    fn project_rules_choose_one_plugin_for_all_script_languages(cx: &mut TestAppContext) {
        let (languages, _, _) = language_host(cx);
        let fixture = tempfile::tempdir().unwrap();
        let node = fixture.path().join("node");
        let deno = fixture.path().join("deno");
        let jsonc = fixture.path().join("jsonc");
        for root in [&node, &deno, &jsonc] {
            std::fs::create_dir(root).unwrap();
        }
        std::fs::write(deno.join("deno.json"), "{}").unwrap();
        std::fs::write(jsonc.join("deno.jsonc"), "{}").unwrap();
        let mut window = cx.add_empty_window().clone();
        let mut files = Vec::new();
        for (root, expected) in [(&node, "typescript"), (&deno, "deno"), (&jsonc, "deno")] {
            for filename in ["a.ts", "b.tsx", "c.js", "d.jsx"] {
                let editor = window.update(|window, cx| {
                    cx.new(|cx| {
                        editor::FileEditor::from_text(
                            Some(root.join(filename)),
                            "const x = 1;",
                            window,
                            cx,
                        )
                    })
                });
                languages.update(cx, |languages, cx| languages.attach(&editor, root, cx));
                files.push((editor, expected));
            }
        }
        let register = |id: &'static str, filter: &str, cx: &mut TestAppContext| {
            let options = toml::from_str(&format!(
                r#"
                additional-languages = ["javascript", "tsx"]
                {filter} = ["deno.json", "deno.jsonc"]
            "#
            ))
            .unwrap();
            languages.update(cx, |languages, cx| {
                languages.register_with_options(
                    lang_lsp::LspServerConfig::new(id, std::env::current_exe().unwrap()),
                    Some((format!("lang-{id}").into(), "typescript".into())),
                    options,
                    cx,
                );
            });
            cx.run_until_parked();
        };
        let check = |enabled: &[&str], cx: &mut TestAppContext| {
            cx.read(|cx| {
                let languages = languages.read(cx);
                for (file, expected) in &files {
                    let editor = file.read(cx);
                    let active = enabled.contains(expected);
                    assert_eq!(
                        languages.server_for(editor).as_deref(),
                        active.then_some(*expected)
                    );
                    assert_eq!(editor.language_service().is_some(), active);
                }
            });
        };
        register("typescript", "exclude-project-files", cx);
        check(&["typescript"], cx);
        register("deno", "project-files", cx);
        check(&["typescript", "deno"], cx);
        languages.update(cx, |languages, cx| {
            languages.remove_plugin("lang-typescript", cx)
        });
        cx.run_until_parked();
        check(&["deno"], cx);
        register("typescript", "exclude-project-files", cx);
        check(&["deno", "typescript"], cx);
        languages.update(cx, |languages, cx| languages.remove_plugin("lang-deno", cx));
        cx.run_until_parked();
        check(&["typescript"], cx);
    }

    #[gpui_kit::test]
    fn rust_plugin_reconnects_an_open_file_and_shuts_down_cleanly(cx: &mut TestAppContext) {
        let (languages, host, exits) = language_host(cx);
        // Use an existing path to pass executable discovery. The launcher
        // above serves all requests over memory pipes.
        let config = plugin_host::LspServerConfig::new(
            "lang-rust",
            "rust-analyzer",
            "rust",
            std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .to_string(),
        );
        let root = std::env::temp_dir();
        let key = ServerKey::new("rust-analyzer", &root);
        let window = cx.add_empty_window();
        let editor = window.update(|window, cx| {
            cx.new(|cx| {
                editor::FileEditor::from_text(Some(root.join("main.rs")), "// TODO", window, cx)
            })
        });
        languages.update(cx, |languages, cx| languages.attach(&editor, &root, cx));
        // Disable before the asynchronous lookup can finish.
        cx.update(|cx| {
            host.lsp_server_registered(&config, cx);
            host.contributions_removed("lang-rust", cx);
        });
        cx.run_until_parked();
        for count in 1..=2 {
            cx.update(|cx| host.lsp_server_registered(&config, cx));
            cx.run_until_parked();
            let server = cx.read(|cx| {
                let editor = editor.read(cx);
                let state = editor.editor_state().read(cx);
                assert!(editor.language_service().is_some());
                assert!(state.lsp().completion_provider.is_some());
                assert_eq!(state.diagnostics().unwrap().len(), 1);
                languages
                    .read(cx)
                    .manager()
                    .read(cx)
                    .service(&key)
                    .unwrap()
                    .server()
            });
            cx.update(|cx| host.contributions_removed("lang-rust", cx));
            cx.run_until_parked();
            assert!(!server.is_running());
            assert_eq!(exits.load(Ordering::SeqCst), count);
            cx.read(|cx| {
                let languages = languages.read(cx);
                assert!(languages.command_of("rust-analyzer").is_none());
                assert!(
                    languages
                        .servers()
                        .iter()
                        .all(|(_, origin)| origin != "lang-rust")
                );
                let manager = languages.manager().read(cx);
                assert!(manager.config("rust-analyzer").is_none());
                assert!(manager.status(&key).is_none());
                let editor = editor.read(cx);
                assert!(languages.server_for(editor).is_none());
                assert!(editor.language_service().is_none());
                let state = editor.editor_state().read(cx);
                assert!(state.lsp().completion_provider.is_none());
                assert!(state.lsp().code_action_providers.is_empty());
                assert!(state.lsp().show_document.is_some());
                assert!(state.diagnostics().unwrap().is_empty());
                assert_eq!(state.language_name(), "rust");
                assert_eq!(state.text().to_string(), "// TODO");
            });
        }
    }
}
