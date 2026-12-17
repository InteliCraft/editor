//! The `settings` scene: the Settings dialog on Appearance over the main
//! frame.

use gpui_kit::{AnyView, App, Window};
use settings::SettingsPage;

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    // In memory: the scene must not read or write the user's settings.
    settings::init_with_path(None, cx);
    let view = crate::workspace_scene::build(window, cx);
    window.defer(cx, |window, cx| {
        settings::open_settings(SettingsPage::Appearance, window, cx);
    });
    view
}
