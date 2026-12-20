//! The Home frame's "Theme:" menu in the composed application: the theme
//! picked there becomes the Appearance setting, as one picked in Settings ›
//! Appearance does.

use gpui_kit::TestAppContext;
use ij_theme::{ActiveIjTheme as _, IjThemeKind};
use intelicraft::{AppOptions, Storage};

#[gpui_kit::test]
async fn the_home_theme_menu_sets_the_appearance_setting(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let options = AppOptions::in_memory().with_storage(Storage::Dir(state.path().to_owned()));
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsDark);
        // What a click on a theme of the menu does.
        welcome::WelcomeThemeChooser::choose("Islands Light", cx);
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsLight);
        let store = cx.global::<settings::SettingsStore>();
        assert_eq!(store.settings().appearance.theme, "Islands Light");
    });
}
