//! The `settings` scene: the Settings dialog's 900×700 content on
//! Appearance & Behavior > Appearance, as IntelliJ's Settings window shows
//! it without the window's title bar.

use gpui_kit::{AnyView, App, AppContext as _, Entity, Global, Keystroke, Window};
use settings::{SettingsDialog, SettingsPage};

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    // In memory: the scene must not read or write the user's settings.
    settings::init_with_path(None, cx);
    cx.new(|cx| SettingsDialog::new(SettingsPage::Appearance, window, cx))
        .into()
}

fn build_page(page: SettingsPage, window: &mut Window, cx: &mut App) -> AnyView {
    settings::init_with_path(None, cx);
    cx.new(|cx| SettingsDialog::new(page, window, cx)).into()
}

/// The `settings-editor-general` scene: Editor › General.
pub fn build_editor_general(window: &mut Window, cx: &mut App) -> AnyView {
    build_page(SettingsPage::EditorGeneral, window, cx)
}

/// The `settings-http-proxy` scene: System Settings › HTTP Proxy.
pub fn build_http_proxy(window: &mut Window, cx: &mut App) -> AnyView {
    build_page(SettingsPage::HttpProxy, window, cx)
}

/// The `settings-commit` scene: Version Control › Commit.
pub fn build_commit(window: &mut Window, cx: &mut App) -> AnyView {
    build_page(SettingsPage::Commit, window, cx)
}

/// The Settings dialog of the keymap scenes, for their `after_draw`.
struct KeymapScene(Entity<SettingsDialog>);

impl Global for KeymapScene {}

/// The `settings-keymap` scene: Keymap, with Main Menu and its Navigate
/// group open. The keymap is the snapshot's (`Default for XWin`); nothing
/// is read from the user's keymaps.
pub fn build_keymap(window: &mut Window, cx: &mut App) -> AnyView {
    settings::init_with_path(None, cx);
    let dialog = cx.new(|cx| SettingsDialog::new(SettingsPage::Keymap, window, cx));
    let panel = dialog.read(cx).keymap_panel().clone();
    panel.update(cx, |panel, cx| {
        panel.set_group_expanded("Main Menu", true, cx);
        panel.set_group_expanded("Main Menu | Navigate", true, cx);
    });
    cx.set_global(KeymapScene(dialog.clone()));
    dialog.into()
}

/// The `keyboard-shortcut-dialog` scene: Add Keyboard Shortcut on Go to
/// File, with Ctrl+Shift+A typed, which Find Action has.
pub fn after_keyboard_shortcut(window: &mut Window, cx: &mut App) {
    let Some(dialog) = cx.try_global::<KeymapScene>().map(|scene| scene.0.clone()) else {
        return;
    };
    let panel = dialog.read(cx).keymap_panel().clone();
    let shortcut_dialog = panel.update(cx, |panel, cx| {
        panel.select_action("GotoFile", cx);
        panel.add_keyboard_shortcut(window, cx)
    });
    if let (Some(shortcut_dialog), Ok(keystroke)) =
        (shortcut_dialog, Keystroke::parse("ctrl-shift-a"))
    {
        shortcut_dialog.update(cx, |dialog, cx| dialog.record(&keystroke, window, cx));
    }
}
