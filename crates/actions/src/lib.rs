//! Actions for Intelicraft: a runtime registry of string-identified actions,
//! IntelliJ keymaps bound to GPUI, and IntelliJ-style shortcut text.
//!
//! Actions are identified by [`ActionId`] strings rather than Rust types so
//! that plugins can contribute them at runtime. Every key binding dispatches
//! the single GPUI action [`RunAction`], whose listener looks up the handler
//! in the [`ActionRegistry`] global.
//!
//! Startup order:
//!
//! ```no_run
//! # fn setup(cx: &mut gpui_kit::App) -> anyhow::Result<()> {
//! actions::init(cx);
//! actions::ActionRegistry::global_mut(cx).on_run("GotoAction", |_window, _cx| {
//!     // open Find Action
//! });
//! let library = actions::KeymapLibrary::bundled()?;
//! let keymap = library.resolve(actions::LINUX_DEFAULT_KEYMAP)?;
//! let report = actions::install_keymap(&keymap, cx);
//! for warning in report.skipped() {
//!     eprintln!("skipped shortcut: {warning}");
//! }
//! // then cx.set_menus(...), and on the workspace root element:
//! // .on_action(actions::handle_run_action)
//! # Ok(()) }
//! ```

mod action;
mod desktop;
mod double_modifier;
mod group;
mod install;
mod keymap;
mod manager;
mod registry;
mod shortcut;

pub use action::{ActionId, ActionSpec};
pub use desktop::{
    DesktopShortcuts, gnome_defaults, kde_defaults, parse_gsettings, parse_kglobalshortcutsrc,
};
pub use double_modifier::DoubleModifierDetector;
pub use group::{EDITOR_POPUP_MENU, GroupAnchor, GroupItem, PROJECT_VIEW_POPUP_MENU, TOOLS_MENU};
pub use install::{ActiveKeymap, InstallReport, install_keymap, replace_keymap};
pub use keymap::{
    DefaultShortcuts, Keymap, KeymapLibrary, LINUX_DEFAULT_KEYMAP, ResolvedKeymap, ShortcutWarning,
    keymap_presentable_name,
};
pub use manager::{
    KeymapInfo, KeymapKind, KeymapManager, install_active_keymap, is_registered, keymap_file_name,
};
pub use registry::{
    ActionHandler, ActionRegistry, ActionState, RunAction, action_text, handle_run_action,
    is_action_enabled, run_action, toggle_state,
};
pub use shortcut::{
    KeyStroke, KeyboardShortcut, ModifierKey, ModifierSet, MouseShortcut, Shortcut, ShortcutError,
    display_shortcut, mouse_click_text,
};

/// Installs an empty [`ActionRegistry`] global if there is none yet.
pub fn init(cx: &mut gpui_kit::App) {
    cx.default_global::<ActionRegistry>();
}
