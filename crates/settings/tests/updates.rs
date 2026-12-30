//! Settings › Updates for the application itself: an AppImage shows its
//! updater, any other build where its updates come from. Alone in its
//! binary: each test decides whether there is an updater.

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use self_update::{Config, DESKTOP_FILE, Updater};
use settings::SettingsPage;

const CONTROLS: [&str; 4] = [
    "settings-app-update-automatic",
    "settings-app-in-menu",
    "settings-app-check-updates",
    "settings-app-update-status",
];

/// An updater of a fake AppImage in `home`, with `state` as its state file.
fn updater(home: &Path, state: &str) -> Updater {
    let file = home.join("Applications/Intelicraft.AppImage");
    let folder = home.join("data/intelicraft/appimage");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&file, "#!/bin/sh\necho intelicraft 1.0.0\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    for kept in ["new.AppImage", "previous.AppImage"] {
        std::fs::write(folder.join(kept), "#!/bin/sh\n").unwrap();
    }
    std::fs::write(folder.join("state.json"), state).unwrap();
    // No network, and the menu entry inside the temporary folder.
    let config = Config::new(file, folder, "1.0.0")
        .without_checks()
        .with_menu(home.join("data"));
    Updater::open(config)
}

#[gpui_kit::test]
async fn a_build_that_is_no_appimage_says_where_updates_come_from(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::Updates).await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-app-version").is_some());
        assert!(window.try_find("settings-app-update-source").is_some());
        for id in CONTROLS {
            assert!(window.try_find(id).is_none(), "{id}");
        }
        // The plugins' part of the page is still there.
        assert!(
            window
                .try_find("settings-advanced-plugin-updates")
                .is_some()
        );
    });
    cx.read(|cx| assert!(!dialog.read(cx).is_modified(cx)));
}

#[gpui_kit::test]
async fn an_appimage_shows_its_updater_and_applies_the_check_boxes(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    setup(cx, None);
    let updater = updater(home.path(), "{}");
    updater.sync_menu();
    let entry = home.path().join("data").join(DESKTOP_FILE);
    assert!(entry.exists());
    cx.update(|cx| settings::set_app_updater(updater.clone(), cx));

    let (window, dialog) = open(cx, SettingsPage::Updates).await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        for id in CONTROLS {
            assert!(window.try_find(id).is_some(), "{id}");
        }
        assert!(window.try_find("settings-app-update-source").is_none());
        // Nothing is ready and nothing was replaced yet.
        assert!(window.try_find("settings-app-restart-to-update").is_none());
        assert!(window.try_find("settings-app-go-back").is_none());
        assert_eq!(
            window.find("settings-app-update-status").label(),
            // The test's updater never contacts the network.
            Some("INTELICRAFT_NO_UPDATES is set: this session does not look for updates.")
        );
    });

    // The check boxes are pending until Apply, like every setting.
    click(cx, window, "settings-app-update-automatic");
    click(cx, window, "settings-app-in-menu");
    cx.read(|cx| assert!(dialog.read(cx).is_modified(cx)));
    let state = updater.state();
    assert!(state.automatic() && state.in_menu() && entry.exists());
    apply(cx, window);
    let state = updater.state();
    assert!(!state.automatic() && !state.in_menu());
    assert!(!entry.exists(), "the menu entry goes with the check box");
    cx.read(|cx| assert!(!dialog.read(cx).is_modified(cx)));

    click(cx, window, "settings-app-in-menu");
    apply(cx, window);
    assert!(updater.state().in_menu() && entry.exists());
    assert!(!updater.state().automatic());
}

#[gpui_kit::test]
async fn a_ready_and_a_previous_version_get_their_buttons(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    setup(cx, None);
    let updater = updater(home.path(), r#"{"ready": "1.1.0", "previous": "0.9.0"}"#);
    cx.update(|cx| settings::set_app_updater(updater.clone(), cx));
    let (window, _dialog) = open(cx, SettingsPage::Updates).await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-app-restart-to-update").is_some());
        assert!(window.try_find_by_label("Restart to Update").is_some());
        assert!(window.try_find("settings-app-go-back").is_some());
        assert!(window.try_find_by_label("Go Back to 0.9.0…").is_some());
        assert_eq!(
            window.find("settings-app-update-status").label(),
            Some("Intelicraft 1.1.0 is ready. It starts with the next launch.")
        );
    });
}
