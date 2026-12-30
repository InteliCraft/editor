//! The Intelicraft Settings dialog and the persisted user settings.
//!
//! - [`SettingsDialog`]: IntelliJ's Settings (`Ctrl+Alt+S`): a searchable
//!   tree, the page under a breadcrumb, OK / Cancel / Apply. Pages:
//!   Appearance (theme, UI font size, compact mode), Notifications, File
//!   Colors, HTTP Proxy, Editor > General, Font and Color Scheme, Keymap,
//!   Plugins, Version Control > Commit, Debugger, Language Servers, Node.js,
//!   Actions on Save, Tools › <plugin name> for each plugin that declares
//!   `[settings]`, and Advanced Settings. The feature pages' settings are tables of
//!   `settings.toml` ([`UserSettings`]); the application hands them to the
//!   features, except the color scheme and the HTTP proxy, which this crate
//!   applies itself.
//! - [`SettingsStore`]: `settings.toml` in the user's config directory,
//!   applied at startup by [`init`].
//! - [`EditorSettings`]: the editor font, a global the editor reads and
//!   observes (`cx.observe_global::<EditorSettings>`).
//! - [`PluginsPage`]: Settings › Plugins, over the plugin manager and the
//!   marketplace; see [`set_plugin_manager`] and [`set_marketplace`].
//!
//! ```no_run
//! # fn setup(cx: &mut gpui_kit::App) {
//! // after gpui_kit::init, ij_theme::init, actions::init and the keymap:
//! settings::init(cx);
//! # }
//! ```

mod actions_on_save;
mod advanced;
mod appearance;
mod commit;
mod data_editor;
mod debugger;
mod dialog;
mod editor_general;
mod external_tools;
mod file_colors;
mod keymap;
mod language_servers;
mod maintenance;
mod nodejs;
mod notifications;
mod page;
mod plugin_dialogs;
mod plugin_rating;
mod plugin_settings;
mod plugins;
mod quick_lists;
mod scopes;
pub use maintenance::PluginPreferences;
mod plugins_page;
mod proxy;
mod sections;
mod store;
mod updates;
mod widgets;

use std::cell::Cell;
use std::path::PathBuf;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{App, Focusable as _, Window, div};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::ActionButton;

pub use data_editor::DataEditorSettings;
pub use dialog::{KEY_CONTEXT, SettingsDialog};
pub use external_tools::ExternalTool;
pub use file_colors::rule_color_id;
pub use keymap::{
    ConflictLine, KEYBOARD_SHORTCUT_TITLE, KeyboardShortcutDialog, KeymapPanel,
    ShortcutFilterPopup, keyboard_shortcut,
};
pub use language_servers::{
    LanguageServerInfo, server_enabled_id, server_path_input_id, set_language_server_catalog,
    set_language_server_monitor,
};
pub use notifications::{display_choice_id, display_from, display_to};
pub use page::{PluginPage, SettingsPage};
pub use plugin_dialogs::{
    PermissionDialog, RepositoryDialog, capability_lines, install_permission_prompts,
    open_permission_dialog, open_repository_dialog,
};
pub use plugins::{set_marketplace, set_plugin_manager, update_count};
pub use plugins_page::{PluginSection, PluginsHeader, PluginsPage};
pub use proxy::{download_proxy, marketplace_proxy};
pub use sections::{
    AdvancedSettings, ColorSchemeSettings, CommitSettings, DebuggerSettings, EditorGeneralSettings,
    FileColor, FileColorRule, FileColorSettings, LanguageServerSetting, LanguageServerSettings,
    NON_PROJECT_SCOPE, NotificationDisplay, NotificationSettings, ProxyMode, ProxySettings,
    StripTrailingSpaces, TESTS_SCOPE,
};
pub use store::{
    ActionsOnSaveSettings, AppearanceSettings, BuildToolSettings, EditorFontSettings,
    EditorSettings, SettingsStore, UserSettings, apply_settings, observe_appearance,
};
pub use updates::{app_updater, check_for_app_update, restart_to_update, set_app_updater};

/// The action id that opens the dialog (`Ctrl+Alt+S` in the keymap).
pub const SHOW_SETTINGS: &str = "ShowSettings";

/// The action id that opens the dialog on Plugins: IntelliJ's welcome
/// screen "Plugins".
pub const SHOW_PLUGINS: &str = "WelcomeScreen.Plugins";

/// The action id that opens the dialog on Keymap: IntelliJ's "Switch
/// Keymap".
pub const CHANGE_KEYMAP: &str = "ChangeKeymap";

/// Loads `<config dir>/intelicraft/settings.toml`, applies it, and
/// registers the `ShowSettings` action.
pub fn init(cx: &mut App) {
    init_with_path(SettingsStore::default_path(), cx);
}

/// [`init`] with the settings file at `path`; `None` keeps the settings
/// in memory (tests, previews).
pub fn init_with_path(path: Option<PathBuf>, cx: &mut App) {
    actions::init(cx);
    keymap::init(cx);
    let store = SettingsStore::load_or_current(path, cx);
    store::apply_to_app(store.settings(), cx);
    cx.set_global(store);
    let registry = ActionRegistry::global_mut(cx);
    if registry.spec(SHOW_SETTINGS).is_none() {
        registry.register(
            ActionSpec::new(SHOW_SETTINGS, "Settings…")
                .with_description("Edit application settings")
                .with_icon("general/settings"),
        );
    }
    registry.on_run(SHOW_SETTINGS, |window, cx| {
        open_settings(SettingsPage::Appearance, window, cx)
    });
    // The Home frame's "Plugins" and "Keymap" entries.
    for (id, text, page) in [
        (SHOW_PLUGINS, "Plugins", SettingsPage::Plugins),
        (CHANGE_KEYMAP, "Switch Keymap…", SettingsPage::Keymap),
    ] {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(id, text));
        }
        registry.on_run(id, move |window, cx| open_settings(page, window, cx));
    }
    if registry.spec(RESTORE_DEFAULT_SETTINGS).is_none() {
        registry.register(
            ActionSpec::new(RESTORE_DEFAULT_SETTINGS, "Restore Default Settings…")
                .with_description("Reset all settings to their default values"),
        );
    }
    registry.on_run(RESTORE_DEFAULT_SETTINGS, confirm_restore_default_settings);
}

/// File | Manage IDE Settings | Restore Default Settings….
pub const RESTORE_DEFAULT_SETTINGS: &str = "RestoreDefaultSettings";

/// Asks, as `DefaultSettingsService.restoreDefaultSettings` does, then
/// backs the settings file up and applies the defaults.
fn confirm_restore_default_settings(window: &mut Window, cx: &mut App) {
    let backup = SettingsStore::global(cx).path().map(backup_path);
    let message = match &backup {
        Some(path) => format!(
            "The current settings will be backed up to {}",
            path.display()
        ),
        None => "The current settings will be replaced by the defaults".to_owned(),
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title("Restore Default IDE Settings?")
            .description(message.clone())
            .show_cancel(true)
            .ok_text("Restore")
            .on_ok(|_, _, cx| {
                if let Err(error) = restore_default_settings(cx) {
                    eprintln!("intelicraft: could not restore the default settings: {error:#}");
                }
                true
            })
    });
}

/// Where Restore Default Settings backs up `settings`: beside it, with a
/// `.bak` extension.
fn backup_path(settings: &std::path::Path) -> PathBuf {
    settings.with_extension("toml.bak")
}

/// Backs the settings file up (when there is one) and applies the default
/// settings.
pub fn restore_default_settings(cx: &mut App) -> anyhow::Result<()> {
    if let Some(path) = SettingsStore::global(cx).path()
        && path.exists()
    {
        std::fs::copy(path, backup_path(path))?;
    }
    apply_settings(UserSettings::default(), cx)
}

/// Opens the Settings dialog on `page`, over the window, with a title bar
/// standing in for the dialog window's own.
pub fn open_settings(page: SettingsPage, window: &mut Window, cx: &mut App) {
    open_page(page, None, window, cx);
}

/// Opens Settings with the suggested plugin selected for review.
pub fn show_plugin(id: gpui_kit::SharedString, window: &mut Window, cx: &mut App) {
    open_page(SettingsPage::Plugins, Some(id), window, cx);
}

fn open_page(
    page: SettingsPage,
    plugin: Option<gpui_kit::SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| SettingsDialog::new(page, window, cx));
    if let Some(id) = plugin
        && let Some(page) = view.read(cx).plugins_page().cloned()
    {
        page.update(cx, |page, cx| page.select_plugin(id, window, cx));
    }
    let tokens = *cx.ij_tokens().settings();
    let popup = *cx.ij_tokens().popup();
    let width = ij_px(tokens.dialog_size().width, cx);
    let focus = Cell::new(true);
    let content = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, window, cx| {
        if focus.replace(false) {
            content.read(cx).focus_handle(cx).focus(window, cx);
        }
        let view = content.clone();
        let close = content.clone();
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.title_height(), cx))
            .pl(ij_px(tokens.title_inset(), cx))
            .pr(ij_px(tokens.title_inset() / 2, cx))
            .border_b(ij_px_f(1., cx))
            .border_color(tokens.divider_color())
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_color(cx.ij_tokens().text().foreground())
            .child(div().flex_1().child("Settings"))
            .child(
                ActionButton::new("settings-close", icons::general::CLOSE)
                    .tooltip("Close")
                    .on_click(move |_, window, cx| {
                        close.update(cx, |view, cx| view.close(window, cx));
                    }),
            );
        dialog
            .overlay_closable(!content.read(cx).pinned)
            .w(width)
            .centered()
            .close_button(false)
            .entrance(DialogEntrance::None)
            .p_0()
            .bg(cx.ij_tokens().component().panel_background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            // Enter is OK, as in an IntelliJ dialog.
            .on_ok(move |_, _, cx| {
                view.update(cx, |view, cx| {
                    if view.font_error(cx).is_some() {
                        return false;
                    }
                    view.apply(cx);
                    true
                })
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(title)
                    .child(content.clone()),
            )
    });
    view.update(cx, |view, _| view.set_dialog(dialog));
}
