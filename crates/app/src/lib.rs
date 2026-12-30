//! The Intelicraft application: bootstraps GPUI Kit and composes the feature
//! crates into the IDE.
//!
//! The binary is thin; this library is the composition, so the snapshot
//! renderer and the integration tests build the same windows.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`init_foundation`], [`init`] | Startup, in dependency order. |
//! | [`AppOptions`] | Where state is stored, which plugins and language servers run. |
//! | [`Intelicraft`] | The application global: storage, language servers, plugins, and the session of every project window. |
//! | [`open_project`], [`project_workspace`] | A project window: [`workspace::Workspace`] plus its [`ProjectSession`]. |
//! | [`open_welcome`] | The Welcome window, which opens project windows. |
//! | [`FileTab`] | A [`editor::FileEditor`] as an editor tab. |
//! | [`LanguageServers`] | The LSP servers and how editors attach to them. |
//! | [`install_update_on_exit`] | An AppImage puts its downloaded update in place. |
//!
//! # Ownership
//!
//! [`Intelicraft`] is a GPUI global that owns the long-lived entities: the
//! [`LanguageServers`] (which owns `lang_lsp::LspServerManager`), the plugin
//! manager and its UI bridge, and one [`ProjectSession`] per project window,
//! dropped when the window's workspace is released.

mod app_update;
mod data_preview;
mod external_tools;
mod file_tab;
mod js_debug;
mod keymap;
mod language_servers;
mod menu_actions;
mod plugins;
mod progress_widget;
mod recommendations;
mod search_files;
mod session;
mod settings_sync;
mod storage;
mod window_placement;
mod windows;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use actions::ActionRegistry;
use anyhow::Result;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Global, Window};
use lang_lsp::LspServerConfig;
use plugin_host::PluginHostConfig;
use plugin_host::marketplace::MarketplaceConfig;
use project::RecentProjects;
use workspace::Workspace;

pub use app_update::{RESTART_TO_UPDATE, install_update_on_exit};
pub use file_tab::{FILE_KIND, FileTab, TabProject};
pub use keymap::default_keymap_name;
pub use language_servers::{
    LanguageServers, LanguageServersEvent, builtin_servers, executable_exists,
};
pub use menu_actions::{KEYBOARD_SHORTCUTS_PDF, PRODUCT_NAME, about_text};
pub use plugins::Plugins;
pub use progress_widget::PROGRESS_CANCEL;
pub use session::{PROJECT_TOOL_WINDOW, ProjectSession, TERMINAL_TOOL_WINDOW, open_file, save_all};
pub use storage::Storage;
pub use window_placement::WindowPlacement;
pub use windows::{open_project, open_welcome, project_workspace};

/// What the application runs with.
#[derive(Clone, Debug)]
pub struct AppOptions {
    storage: Storage,
    plugins: Option<PluginHostConfig>,
    marketplace: Option<MarketplaceConfig>,
    language_servers: Option<Vec<LspServerConfig>>,
}

impl AppOptions {
    /// The application as users run it: state in the configuration
    /// directory, plugins from `<data dir>/intelicraft/plugins`, and the
    /// language server manager for plugin registrations.
    pub fn for_user() -> Self {
        Self {
            storage: Storage::User,
            plugins: Some(PluginHostConfig::for_user()),
            marketplace: Some(MarketplaceConfig::for_user()),
            language_servers: Some(builtin_servers()),
        }
    }

    /// Nothing is read from or written to the user's directories, and no
    /// plugin or language server runs: for the snapshot renderer.
    pub fn in_memory() -> Self {
        Self {
            storage: Storage::None,
            plugins: None,
            marketplace: None,
            language_servers: None,
        }
    }

    /// Sets where state is stored.
    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.storage = storage;
        self
    }

    /// Runs plugins with `config`.
    pub fn with_plugins(mut self, config: PluginHostConfig) -> Self {
        self.plugins = Some(config);
        self
    }

    /// Browses the plugin marketplace with `config`, and checks it for
    /// updates at startup and every 24 hours. Needs the plugin host.
    pub fn with_marketplace(mut self, config: MarketplaceConfig) -> Self {
        self.marketplace = Some(config);
        self
    }

    /// Never contacts the plugin marketplace.
    pub fn without_marketplace(mut self) -> Self {
        self.marketplace = None;
        self
    }

    /// Adds a plugin package directory outside the plugins directory, for
    /// plugin development. Starts the plugin host if it was off.
    pub fn with_plugin_dev_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        let config = self.plugins.take().unwrap_or_default();
        self.plugins = Some(config.with_dev_dir(dir));
        self
    }

    /// Seeds the language server manager with explicit configurations.
    pub fn with_language_servers(mut self, configs: Vec<LspServerConfig>) -> Self {
        self.language_servers = Some(configs);
        self
    }

    /// Where state is stored.
    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}

/// The application's long-lived state.
pub struct Intelicraft {
    storage: Storage,
    languages: Option<Entity<LanguageServers>>,
    plugins: Option<Plugins>,
    sessions: HashMap<AnyWindowHandle, Entity<ProjectSession>>,
    window_projects: HashMap<AnyWindowHandle, TabProject>,
}

impl Global for Intelicraft {}

impl Intelicraft {
    /// Where state is stored. Nowhere before [`init`].
    pub fn storage(cx: &App) -> Storage {
        cx.try_global::<Self>()
            .map_or(Storage::None, |app| app.storage.clone())
    }

    /// The language servers, when they are enabled.
    pub fn language_servers(cx: &App) -> Option<Entity<LanguageServers>> {
        cx.try_global::<Self>()?.languages.clone()
    }

    /// The plugin host, when it is enabled.
    pub fn plugins(cx: &App) -> Option<Plugins> {
        cx.try_global::<Self>()?.plugins.clone()
    }

    /// The session of the project window `window`.
    pub fn session(window: AnyWindowHandle, cx: &App) -> Option<Entity<ProjectSession>> {
        cx.try_global::<Self>()?.sessions.get(&window).cloned()
    }

    /// The window that shows the project at `root`, if one is open.
    pub fn window_of(root: &std::path::Path, cx: &App) -> Option<AnyWindowHandle> {
        cx.try_global::<Self>()?
            .window_projects
            .iter()
            .find(|(_, project)| project.root() == root)
            .map(|(window, _)| *window)
    }

    /// The project shown in `window`.
    pub(crate) fn project_of(window: &Window, cx: &App) -> Option<TabProject> {
        cx.try_global::<Self>()?
            .window_projects
            .get(&window.window_handle())
            .cloned()
    }

    pub(crate) fn set_window_project(window: AnyWindowHandle, project: TabProject, cx: &mut App) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>()
                .window_projects
                .insert(window, project);
        }
    }

    pub(crate) fn set_session(
        window: AnyWindowHandle,
        session: Entity<ProjectSession>,
        cx: &mut App,
    ) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>().sessions.insert(window, session);
        }
    }

    pub(crate) fn forget_window(window: AnyWindowHandle, cx: &mut App) {
        if cx.has_global::<Self>() {
            let app = cx.global_mut::<Self>();
            app.sessions.remove(&window);
            app.window_projects.remove(&window);
        }
    }
}

/// Initializes the layers under the features, in dependency order: GPUI
/// Kit, assets (fonts, icon remap), the IntelliJ theme, actions with the
/// platform keymap, the IntelliJ components, and the workspace.
pub fn init_foundation(cx: &mut App) -> Result<()> {
    gpui_kit::init(cx);
    ij_assets::init(cx)?;
    ij_theme::init(cx);
    actions::init(cx);
    let keymap = actions::KeymapLibrary::bundled()?.resolve(default_keymap_name())?;
    actions::install_keymap(&keymap, cx);
    ij_ui::init(cx);
    workspace::init(cx);
    Ok(())
}

/// Initializes the features on top of [`init_foundation`]: the editor and
/// its languages, projects, the Welcome screen, the language servers and the
/// plugin host, then the application's own commands. Calling it again does
/// nothing.
///
/// Search Everywhere and Settings replace the workspace's stand-in
/// handlers here, so they are initialized after the workspace.
pub fn init(options: AppOptions, cx: &mut App) {
    if cx.has_global::<Intelicraft>() {
        return;
    }
    editor::init(cx);
    find::init(cx);
    project::init(cx);
    vcs::init(cx);
    install_recent_projects(&options.storage, cx);
    welcome::init(cx);
    // The Home frame's theme menu sets the Appearance setting, as the
    // Settings dialog does, so the choice is there after a restart.
    welcome::WelcomeThemeChooser::set(cx, choose_theme);
    let history_dir = match &options.storage {
        Storage::User => dirs::data_local_dir().map(|dir| dir.join("intelicraft")),
        storage => storage.dir(),
    };
    editor::set_history_directory(history_dir.map(|dir| dir.join("history")), cx);
    editor::init_templates(options.storage.dir().map(|dir| dir.join("templates")), cx);
    FileTab::register(cx);
    install_navigation_host(cx);

    let languages = options
        .language_servers
        .map(|configs| cx.new(|cx| LanguageServers::new(configs, cx)));
    let plugins = options
        .plugins
        .map(|config| Plugins::start(config, options.marketplace, languages.as_ref(), cx));
    cx.set_global(Intelicraft {
        storage: options.storage,
        languages,
        plugins,
        sessions: HashMap::new(),
        window_projects: HashMap::new(),
    });
    register_handlers(cx);
    menu_actions::register(cx);
    js_debug::register(cx);
    init_search_and_settings(cx);
    // An AppImage updates itself, unless it runs for a test or a preview.
    if matches!(Intelicraft::storage(cx), Storage::User) {
        app_update::start(cx);
    }
}

/// Installs Search Everywhere (with the project file index) and the
/// Settings dialog (with the plugin list, when plugins are enabled).
fn init_search_and_settings(cx: &mut App) {
    let storage = Intelicraft::storage(cx);
    settings::init_with_path(storage.settings_file(), cx);
    keymap::install_manager(&storage, cx);
    register_notification_groups(cx);
    // The feature pages of Settings drive their features.
    settings_sync::install(cx);
    // Settings › Tools › Actions on Save drive the editor's saves.
    sync_save_actions(cx);
    cx.observe_global::<settings::ActionsOnSaveSettings>(sync_save_actions)
        .detach();
    search::init(cx);
    search_files::init(cx);
    if let Some(plugins) = Intelicraft::plugins(cx) {
        match plugins.marketplace() {
            Some(marketplace) => {
                settings::set_marketplace(marketplace.clone(), cx);
                settings::install_permission_prompts(marketplace, cx);
            }
            None => settings::set_plugin_manager(plugins.manager().clone(), cx),
        }
    }
}

/// The notification groups of the application's own balloons.
fn register_notification_groups(cx: &mut App) {
    use workspace::{NotificationDisplayType, notification_group_ids as groups};
    for (id, name, display) in [
        (
            groups::PLUGIN_UPDATES,
            "Plugin Updates",
            NotificationDisplayType::Balloon,
        ),
        (
            groups::IDE_UPDATES,
            "IDE Updates",
            NotificationDisplayType::StickyBalloon,
        ),
        (
            groups::PLUGINS,
            "Plugin Notifications",
            NotificationDisplayType::Balloon,
        ),
        (
            groups::LANGUAGE_SERVERS,
            "Language Servers",
            NotificationDisplayType::StickyBalloon,
        ),
        (
            groups::FILE_SAVING,
            "File Saving",
            NotificationDisplayType::StickyBalloon,
        ),
    ] {
        workspace::register_notification_group(id, name, display, cx);
    }
}

fn sync_save_actions(cx: &mut App) {
    let actions = settings::ActionsOnSaveSettings::get(cx);
    editor::set_save_actions(
        editor::SaveActions::new(actions.reformat_code, actions.optimize_imports),
        cx,
    );
}

/// `project::init` loads the user's recent projects; other storage replaces
/// them so nothing of the user's is shown or overwritten.
fn install_recent_projects(storage: &Storage, cx: &mut App) {
    match storage {
        Storage::User => {}
        Storage::None => cx.set_global(RecentProjects::in_memory(Vec::new())),
        other => {
            let list = other
                .recent_projects_file()
                .and_then(|file| RecentProjects::load(file).ok())
                .unwrap_or_default();
            cx.set_global(list);
        }
    }
}

/// The commands the application owns, by IntelliJ action id.
fn register_handlers(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    // Ctrl+S in IntelliJ's keymap.
    registry.on_run("SaveAll", |window, cx| {
        if let Some(workspace) = Workspace::for_window(window, cx) {
            save_all(&workspace, cx);
        }
    });
    // Navigate | Line/Column (Ctrl+G) when the editor does not have focus,
    // as from the status bar's caret position: the active editor's.
    registry.on_run("GotoLine", |window, cx| {
        let editor = Workspace::for_window(window, cx)
            .and_then(|workspace| workspace.read(cx).active_item(cx))
            .and_then(|item| FileTab::of(item.as_ref()))
            .map(|tab| tab.read(cx).editor().clone());
        if let Some(editor) = editor {
            editor::open_goto_line(editor, window, cx);
        }
    });
    // Navigate | Back, Forward and Last Edit Location, from the active
    // editor's caret.
    registry.on_run("Back", |window, cx| {
        let current = active_place(window, cx);
        editor::go_back(current, window, cx);
    });
    registry.on_run("Forward", |window, cx| {
        let current = active_place(window, cx);
        editor::go_forward(current, window, cx);
    });
    registry.on_run("JumpToLastChange", |window, cx| {
        let current = active_place(window, cx);
        editor::go_to_last_edit(current, window, cx);
    });
    // Navigate | Call Hierarchy and Type Hierarchy: the Hierarchy tool
    // window for the active editor's caret.
    registry.on_run("CallHierarchy", |window, cx| {
        show_hierarchy(false, window, cx)
    });
    registry.on_run("TypeHierarchy", |window, cx| {
        show_hierarchy(true, window, cx)
    });
    // File | Open…: a folder opens as a project in a new window.
    registry.on_run("OpenFile", |window, cx| {
        windows::prompt_for_project(window, "Open", cx)
    });
    // Project view | Open In | Terminal: a terminal tab in the selected
    // directory (a file's parent), or the project root.
    registry.on_run("Terminal.OpenInTerminal", open_in_terminal);
    // The Install link of a "<Tool> is not installed" balloon.
    for tool in toolchain::TOOLS {
        let name = tool.name;
        registry.on_run(language_servers::install_action_id(name), move |_, cx| {
            if let Some(languages) = Intelicraft::language_servers(cx) {
                languages.update(cx, |languages, cx| languages.install_tool(name, cx));
            }
        });
    }
}

/// Fills the Hierarchy tool window for the active editor's caret and
/// shows it.
fn show_hierarchy(types: bool, window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    let Some(workspace) = Workspace::for_window(window, cx) else {
        return;
    };
    let editor = workspace
        .read(cx)
        .active_item(cx)
        .and_then(|item| FileTab::of(item.as_ref()))
        .map(|tab| tab.read(cx).editor().clone());
    let Some(editor) = editor else {
        return;
    };
    let hierarchy = session.read(cx).hierarchy_view().clone();
    hierarchy.update(cx, |view, cx| {
        if types {
            view.show_type_hierarchy(&editor, cx);
        } else {
            view.show_call_hierarchy(&editor, cx);
        }
    });
    let manager = workspace.read(cx).tool_windows().clone();
    manager.update(cx, |manager, cx| {
        manager.show(code_views::HIERARCHY_TOOL_WINDOW, window, cx)
    });
}

/// The caret of the window's active file editor.
fn active_place(window: &mut Window, cx: &mut App) -> Option<editor::Place> {
    Workspace::for_window(window, cx)
        .and_then(|workspace| workspace.read(cx).active_item(cx))
        .and_then(|item| FileTab::of(item.as_ref()))
        .and_then(|tab| tab.read(cx).editor().read(cx).place(cx))
}

/// Opens files for Go to Declaration, Back and the other jumps: a tab in
/// the window's workspace, focused.
fn install_navigation_host(cx: &mut App) {
    editor::set_current_place_host(cx, active_place);
    editor::set_navigation_host(cx, |path, window, cx| {
        let workspace = Workspace::for_window(window, cx)?;
        if !path.is_file() {
            return None;
        }
        let tab = session::open_file(&workspace, path, window, cx);
        let editor = tab.read(cx).editor().clone();
        let focus = gpui_kit::Focusable::focus_handle(editor.read(cx), cx);
        window.focus(&focus, cx);
        Some(editor)
    });
}

fn open_in_terminal(window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    let (dir, terminal) = {
        let session = session.read(cx);
        let selected = session.project_view().read(cx).selected_paths(cx);
        let dir = selected
            .first()
            .map(|path| {
                if path.is_dir() {
                    path.clone()
                } else {
                    path.parent().map(Path::to_path_buf).unwrap_or_default()
                }
            })
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(|| session.root().to_path_buf());
        (dir, session.terminal().clone())
    };
    terminal.update(cx, |terminal, cx| {
        terminal.new_tab_in(dir, window, cx);
    });
    if let Some(workspace) = Workspace::for_window(window, cx) {
        let manager = workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.show(session::TERMINAL_TOOL_WINDOW, window, cx)
        });
    }
}

/// Makes the theme `id` the user's Appearance setting and applies it.
fn choose_theme(id: &str, cx: &mut App) {
    let mut user = cx
        .try_global::<settings::SettingsStore>()
        .map(|store| store.settings().clone())
        .unwrap_or_default();
    user.appearance.sync_with_os = false;
    user.appearance.theme = id.to_owned();
    if let Err(error) = settings::apply_settings(user, cx) {
        eprintln!("intelicraft: cannot save settings: {error:#}");
    }
    cx.refresh_windows();
}
