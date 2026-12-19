//! Plugin keymaps and plugin action shortcuts in the composed application:
//! a plugin's `[[keymaps]]` can be chosen and go away with the plugin, and
//! its `[[actions]]` shortcuts bind unless the user's keymap has its own.
//!
//! Both plugins are without code, so no wasm toolchain is needed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use actions::{
    ActionRegistry, ActionSpec, ActiveKeymap, Keymap, KeymapKind, KeymapManager, Shortcut,
    display_shortcut, install_active_keymap,
};
use gpui_kit::{App, Entity, TestAppContext};
use intelicraft::{AppOptions, Intelicraft, Storage};
use plugin_host::{PluginHostConfig, PluginManager, PluginStatus};

const KEYMAP_PLUGIN: &str = "keymap-vscodeish";
const KEYMAP: &str = "VSCode-ish";
const GREET: &str = "Sample.Greet";

/// A plugin without code giving an action default shortcuts.
const GREETER_MANIFEST: &str = r#"
id = "greeter-keys"
name = "Greeter Keys"
version = "0.1.0"
license = "MIT OR Apache-2.0"
api = "0.3"

[[actions]]
id = "Sample.Greet"
shortcut = "ctrl alt H"
keymaps = { "VSCode-ish" = "ctrl alt shift H" }
"#;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn start(cx: &mut TestAppContext, state: &Path) -> Entity<PluginManager> {
    // Plugin threads wake the executor.
    cx.executor().allow_parking();
    let config = PluginHostConfig::new()
        .with_plugins_dir(state.join("plugins"))
        .with_state_file(state.join("plugin-state.toml"))
        .with_data_dir(state.join("plugin-data"))
        .with_settings_dir(state.join("plugin-settings"));
    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(state.to_owned()))
        .with_plugins(config);
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        ActionRegistry::global_mut(cx).register(ActionSpec::new(GREET, "Greet"));
        intelicraft::init(options, cx);
    });
    cx.read(|cx| Intelicraft::plugins(cx).unwrap().manager().clone())
}

/// Waits, in real time, until `done` holds: plugins load on their own
/// threads.
fn wait_until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.run_until_parked();
        if cx.read(|cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shortcuts(cx: &mut TestAppContext, id: &str) -> Vec<String> {
    cx.read(|cx| {
        ActiveKeymap::get(cx)
            .unwrap()
            .shortcuts(id)
            .iter()
            .map(display_shortcut)
            .collect()
    })
}

fn active(cx: &mut TestAppContext) -> String {
    cx.read(|cx| ActiveKeymap::get(cx).unwrap().name().to_string())
}

/// What Settings › Keymap's Apply does.
fn apply(cx: &mut TestAppContext, custom: Vec<Keymap>, selected: &'static str) {
    cx.update(|cx| {
        cx.global_mut::<KeymapManager>()
            .apply(custom, selected.into())
            .unwrap();
        install_active_keymap(cx).unwrap();
    });
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().canonicalize().unwrap().join("state");
    let plugins = state.join("plugins");
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins")
            .join(KEYMAP_PLUGIN),
        &plugins.join(KEYMAP_PLUGIN),
    );
    std::fs::create_dir_all(plugins.join("greeter-keys")).unwrap();
    std::fs::write(plugins.join("greeter-keys/plugin.toml"), GREETER_MANIFEST).unwrap();
    (dir, state)
}

fn is_active(manager: &Entity<PluginManager>, id: &str, cx: &App) -> bool {
    manager
        .read(cx)
        .plugin(id)
        .is_some_and(|plugin| *plugin.status() == PluginStatus::Active)
}

#[gpui_kit::test]
async fn plugin_keymaps_and_action_shortcuts_follow_their_plugins(cx: &mut TestAppContext) {
    let (_dir, state) = fixture();
    let manager = start(cx, &state);
    let default = intelicraft::default_keymap_name();
    wait_until(cx, "both plugins", |cx| {
        is_active(&manager, KEYMAP_PLUGIN, cx) && is_active(&manager, "greeter-keys", cx)
    });

    // The plugin's keymap is offered; the default one stays in effect, with
    // the plugin action's plain shortcut.
    cx.read(|cx| {
        let keymaps = KeymapManager::try_global(cx).unwrap();
        assert_eq!(
            keymaps.kind(KEYMAP),
            Some(&KeymapKind::Plugin(KEYMAP_PLUGIN.into()))
        );
        assert!(keymaps.keymaps().iter().any(|info| info.name() == KEYMAP));
    });
    assert_eq!(active(cx), default);
    assert_eq!(shortcuts(cx, GREET), ["Ctrl+Alt+H"]);

    // Chosen, it binds its shortcuts; the action's entry for this keymap
    // wins over its plain shortcut.
    apply(cx, Vec::new(), KEYMAP);
    assert_eq!(active(cx), KEYMAP);
    assert_eq!(shortcuts(cx, "GotoFile"), ["Ctrl+P"]);
    assert_eq!(shortcuts(cx, GREET), ["Ctrl+Alt+Shift+H"]);

    // The user's own shortcut for the action wins over the plugin's.
    let mut copy = Keymap::new("VSCode-ish copy", Some(KEYMAP.into()));
    copy.set_shortcuts(GREET, vec![Shortcut::keyboard("control G", None).unwrap()]);
    apply(cx, vec![copy], "VSCode-ish copy");
    assert_eq!(active(cx), "VSCode-ish copy");
    assert_eq!(shortcuts(cx, GREET), ["Ctrl+G"]);
    assert_eq!(shortcuts(cx, "GotoFile"), ["Ctrl+P"]);
    assert!(state.join("keymaps/VSCode-ish copy.xml").is_file());

    // Without the plugin its keymap is gone, and the copy with it: the
    // desktop's default keymap is in effect.
    cx.update(|cx| {
        manager.update(cx, |manager, cx| {
            manager.set_enabled(KEYMAP_PLUGIN, false, cx)
        })
    })
    .unwrap();
    wait_until(cx, "the default keymap", |cx| {
        ActiveKeymap::get(cx).unwrap().name() == default
    });
    cx.read(|cx| {
        assert!(
            KeymapManager::try_global(cx)
                .unwrap()
                .keymap(KEYMAP)
                .is_none()
        )
    });
    assert_eq!(shortcuts(cx, GREET), ["Ctrl+Alt+H"]);

    // The action's shortcut goes with its plugin.
    cx.update(|cx| {
        manager.update(cx, |manager, cx| {
            manager.set_enabled("greeter-keys", false, cx)
        })
    })
    .unwrap();
    wait_until(cx, "the shortcut to go", |cx| {
        ActiveKeymap::get(cx).unwrap().shortcuts(GREET).is_empty()
    });

    // The keymap plugin back, the user's choice is in effect again.
    cx.update(|cx| {
        manager.update(cx, |manager, cx| {
            manager.set_enabled(KEYMAP_PLUGIN, true, cx)
        })
    })
    .unwrap();
    wait_until(cx, "the user's keymap", |cx| {
        ActiveKeymap::get(cx).unwrap().name() == "VSCode-ish copy"
    });
    assert_eq!(shortcuts(cx, GREET), ["Ctrl+G"]);
}

#[gpui_kit::test]
async fn the_chosen_keymap_survives_a_restart(cx: &mut TestAppContext) {
    let (_dir, state) = fixture();
    std::fs::create_dir_all(state.join("keymaps")).unwrap();
    let mut copy = Keymap::new("My Keys", Some(KEYMAP.into()));
    copy.set_shortcuts(
        "GotoFile",
        vec![Shortcut::keyboard("control O", None).unwrap()],
    );
    std::fs::write(state.join("keymaps/My Keys.xml"), copy.to_xml()).unwrap();
    std::fs::write(
        state.join("keymap.xml"),
        "<application>\n  <component name=\"KeymapManager\">\n    <active_keymap name=\"My Keys\" />\n  </component>\n</application>\n",
    )
    .unwrap();

    // Until the plugin with its parent keymap is loaded, the default.
    let manager = start(cx, &state);
    wait_until(cx, "the saved keymap", |cx| {
        is_active(&manager, KEYMAP_PLUGIN, cx) && ActiveKeymap::get(cx).unwrap().name() == "My Keys"
    });
    assert_eq!(shortcuts(cx, "GotoFile"), ["Ctrl+O"]);
    assert_eq!(shortcuts(cx, "ShowSettings"), ["Ctrl+Comma"]);
}
