//! The Intelicraft Settings dialog and the persisted user settings.
//!
//! - [`SettingsDialog`]: IntelliJ's Settings (`Ctrl+Alt+S`): a searchable
//!   tree, the page under a breadcrumb, OK / Cancel / Apply. Pages:
//!   Appearance (theme, zoom, compact mode), Editor > Font, Keymap, Plugins.
//! - [`SettingsStore`]: `settings.toml` in the user's config directory,
//!   applied at startup by [`init`].
//! - [`EditorSettings`]: the editor font, a global the editor reads and
//!   observes (`cx.observe_global::<EditorSettings>`).
//! - [`PluginCatalog`]: the Plugins page's seam, implemented for
//!   `Entity<plugin_host::PluginManager>`; see [`set_plugin_manager`].
//!
//! ```no_run
//! # fn setup(cx: &mut gpui_kit::App) {
//! // after gpui_kit::init, ij_theme::init, actions::init and the keymap:
//! settings::init(cx);
//! # }
//! ```

mod dialog;
mod plugins;
mod store;

use std::cell::Cell;
use std::path::PathBuf;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{App, Focusable as _, Window};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};

pub use dialog::{KEY_CONTEXT, SettingsDialog, SettingsPage};
pub use plugins::{PluginCatalog, PluginRow, PluginState, set_plugin_catalog, set_plugin_manager};
pub use store::{
    AppearanceSettings, EditorFontSettings, EditorSettings, SettingsStore, UserSettings,
    apply_settings,
};

/// The action id that opens the dialog (`Ctrl+Alt+S` in the keymap).
pub const SHOW_SETTINGS: &str = "ShowSettings";

/// Loads `<config dir>/intelicraft/settings.toml`, applies it, and
/// registers the `ShowSettings` action.
pub fn init(cx: &mut App) {
    init_with_path(SettingsStore::default_path(), cx);
}

/// [`init`] with the settings file at `path`; `None` keeps the settings
/// in memory (tests, previews).
pub fn init_with_path(path: Option<PathBuf>, cx: &mut App) {
    actions::init(cx);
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
}

/// Opens the Settings dialog on `page`.
pub fn open_settings(page: SettingsPage, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsDialog::new(page, window, cx));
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
        dialog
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
                view.update(cx, |view, cx| view.apply(cx));
                true
            })
            .child(content.clone())
    });
    view.update(cx, |view, _| view.set_dialog(dialog));
}
