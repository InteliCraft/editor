//! The `settings` scene: the Settings dialog's 900×700 content on
//! Appearance & Behavior > Appearance, as IntelliJ's Settings window shows
//! it without the window's title bar.

use gpui_kit::{AnyView, App, AppContext as _, Window};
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
