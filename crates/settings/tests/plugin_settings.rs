//! UI integration tests of Settings › Tools › <plugin name>: the form a
//! plugin's `[settings]` schema declares, editing it and applying it.

use actions::{KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, MouseButton, SharedString, TestAppContext,
    Window, WindowBounds, WindowOptions, px, size,
};
use plugin_host::{PluginEvent, PluginHostConfig, PluginManager};
use serde_json::json;
use settings::{SettingsDialog, SettingsPage};

const MANIFEST: &str = r#"
id = "hello"
name = "Hello"
version = "1.0.0"
component = "plugin.wasm"
api = "0.2"

[settings.greeting]
type = "string"
label = "Greeting:"
description = "The first words of the greeting."
default = "Hello"

[settings.shout]
type = "bool"
label = "Shout the greeting"

[settings.style]
type = "enum"
label = "Style:"
options = ["plain", { value = "fancy", label = "Fancy" }]

[settings.step]
type = "number"
label = "Increment by:"
min = 1
max = 10
default = 1
"#;

struct Harness {
    _tmp: tempfile::TempDir,
    manager: Entity<PluginManager>,
    window: AnyWindowHandle,
    dialog: Entity<SettingsDialog>,
}

impl Harness {
    async fn new(cx: &mut TestAppContext) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let package = tmp.path().join("hello");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("plugin.toml"), MANIFEST).unwrap();
        std::fs::write(package.join("plugin.wasm"), b"not a component").unwrap();
        let config = PluginHostConfig::new().with_dev_dir(&package);
        let manager = cx.update(|cx| {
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
            settings::init_with_path(None, cx);
            let manager = cx.new(|cx| {
                let mut manager = PluginManager::new(config, cx);
                manager.discover(cx);
                manager
            });
            settings::set_plugin_manager(manager.clone(), cx);
            manager
        });
        let page = SettingsPage::plugin("hello", "Hello");
        let (window, dialog) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(1280.), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| cx.new(|cx| SettingsDialog::new(page, window, cx)),
                )
            })
            .await
            .expect("open the settings window");
        cx.run_until_parked();
        Self {
            _tmp: tmp,
            manager,
            window,
            dialog,
        }
    }

    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R,
    ) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        result
    }

    fn click(&self, id: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(id.to_owned());
        self.update(cx, |window, cx| window.click(id, cx));
    }

    fn shown(&self, key: &str, cx: &mut TestAppContext) -> Option<serde_json::Value> {
        self.dialog.read_with(cx, |dialog, cx| {
            dialog.plugin_setting_shown("hello", key, cx)
        })
    }
}

/// Clicks the centre of the element labelled `label`, such as a menu item.
fn click_label(window: &mut Window, label: &str, cx: &mut gpui_kit::App) {
    let at = window.find_by_label(label).bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

#[gpui_kit::test]
async fn the_plugin_page_sits_under_tools_and_shows_the_schema(cx: &mut TestAppContext) {
    let h = Harness::new(cx).await;
    h.update(cx, |window, _| {
        // The tree lists the page under Tools, and the form has a control
        // per field, with the description as a comment.
        assert!(window.try_find("settings-node-tools").is_some());
        assert!(
            window
                .try_find("settings-node-plugin-settings-hello")
                .is_some()
        );
        for key in ["greeting", "shout", "style", "step"] {
            let id = format!("plugin-setting-hello-{key}");
            assert!(
                window.try_find(SharedString::from(id.clone())).is_some(),
                "{id}"
            );
        }
        assert!(window.try_find_by_label("Shout the greeting").is_some());
    });
    assert_eq!(h.shown("greeting", cx), Some(json!("Hello")));
    assert_eq!(h.shown("style", cx), Some(json!("plain")));

    // The Tools group page links to it.
    h.click("settings-node-tools", cx);
    h.update(cx, |window, _| {
        assert!(
            window
                .try_find("settings-link-plugin-settings-hello")
                .is_some()
        );
    });
    h.click("settings-link-plugin-settings-hello", cx);
    let page = h.dialog.read_with(cx, |dialog, _| dialog.page());
    assert_eq!(page, SettingsPage::plugin("hello", "Hello"));
}

#[gpui_kit::test]
async fn edits_stay_pending_until_apply_then_reach_the_plugin(cx: &mut TestAppContext) {
    let h = Harness::new(cx).await;
    let mut events = cx.events(&h.manager);

    // Type into the text field and toggle the check box.
    h.click("plugin-setting-hello-greeting", cx);
    h.update(cx, |window, cx| window.input(" there", cx));
    h.click("plugin-setting-hello-shout", cx);
    // Pick an enum option from the combo box.
    h.click("plugin-setting-hello-style", cx);
    h.update(cx, |window, cx| click_label(window, "Fancy", cx));
    // An out-of-range number is not taken; a valid one is.
    h.click("plugin-setting-hello-step", cx);
    h.update(cx, |window, cx| window.input("5", cx));
    assert_eq!(h.shown("step", cx), Some(json!(1)), "15 is outside 1..10");
    h.update(cx, |window, cx| {
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("7", cx);
    });

    assert_eq!(h.shown("greeting", cx), Some(json!("Hello there")));
    assert_eq!(h.shown("shout", cx), Some(json!(true)));
    assert_eq!(h.shown("style", cx), Some(json!("fancy")));
    assert_eq!(h.shown("step", cx), Some(json!(7)));
    let modified = h.dialog.read_with(cx, |dialog, cx| dialog.is_modified(cx));
    assert!(modified);
    // Nothing is stored before Apply.
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(manager.setting("hello", "greeting"), None);
    });

    h.click("settings-apply", cx);
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager.setting("hello", "greeting"),
            Some(json!("Hello there"))
        );
        assert_eq!(manager.setting("hello", "shout"), Some(json!(true)));
        assert_eq!(manager.setting("hello", "style"), Some(json!("fancy")));
        assert_eq!(manager.setting("hello", "step"), Some(json!(7)));
    });
    let modified = h.dialog.read_with(cx, |dialog, cx| dialog.is_modified(cx));
    assert!(!modified);

    // Each stored value was announced (and, for a running plugin, sent to
    // its `on-settings-changed`).
    let mut changed = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let PluginEvent::SettingChanged { key, .. } = event {
            changed.push(key.to_string());
        }
    }
    changed.sort();
    assert_eq!(changed, ["greeting", "shout", "step", "style"]);
}
