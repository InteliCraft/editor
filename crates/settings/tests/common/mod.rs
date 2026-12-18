//! Helpers of the Settings page tests: a window showing the dialog, clicks
//! and typing.

#![allow(dead_code)]

use actions::{KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use settings::{SettingsDialog, SettingsPage, SettingsStore};

pub fn setup(cx: &mut TestAppContext, path: Option<std::path::PathBuf>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        let keymap = KeymapLibrary::bundled()
            .unwrap()
            .resolve(LINUX_DEFAULT_KEYMAP)
            .unwrap();
        install_keymap(&keymap, cx);
        settings::init_with_path(path, cx);
    });
}

/// A window showing the dialog on `page`.
pub async fn open(
    cx: &mut TestAppContext,
    page: SettingsPage,
) -> (AnyWindowHandle, Entity<SettingsDialog>) {
    let (handle, dialog) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1000.), px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| SettingsDialog::new(page, window, cx)),
            )
        })
        .await
        .expect("open the settings window");
    (handle, dialog)
}

pub fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

pub fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) {
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from(id.to_owned()), cx);
        window.render_frame(cx);
    });
}

/// Replaces the text of the dialog's field `id` as typing does.
pub fn type_into(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    dialog: &Entity<SettingsDialog>,
    id: &str,
    text: &str,
) {
    let input = cx.read(|cx| dialog.read(cx).input(id).expect("the field").clone());
    win(cx, window, |window, cx| {
        input.update(cx, |input, cx| {
            let len = input.value().len();
            input.set_selected_range(0..len, cx);
            input.replace(text.to_owned(), window, cx);
        });
    });
    cx.run_until_parked();
}

pub fn apply(cx: &mut TestAppContext, window: AnyWindowHandle) {
    click(cx, window, "settings-apply");
    cx.run_until_parked();
}

pub fn saved(cx: &mut TestAppContext) -> settings::UserSettings {
    cx.read(|cx| SettingsStore::global(cx).settings().clone())
}
