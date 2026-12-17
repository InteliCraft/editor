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
