//! UI integration tests of the Settings dialog.

use std::cell::RefCell;
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec, KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, IntoElement, Render,
    SharedString, Styled as _, Subscription, TestAppContext, Window, WindowBounds, WindowOptions,
    div, px, size,
};
use ij_theme::{ActiveIjTheme as _, IjThemeKind};
use settings::{
    EditorSettings, PluginCatalog, PluginRow, PluginState, SettingsDialog, SettingsPage,
    SettingsStore,
};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn setup(cx: &mut TestAppContext, path: Option<std::path::PathBuf>) {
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

async fn open_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    let (handle, _) = cx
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
                |_, cx| cx.new(|_| Blank),
            )
        })
        .await
        .expect("open test window");
    handle
}

fn new_dialog(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    page: SettingsPage,
) -> Entity<SettingsDialog> {
    cx.update_window(handle, |_, window, cx| {
        cx.new(|cx| SettingsDialog::new(page, window, cx))
    })
    .unwrap()
}

#[gpui_kit::test]
async fn apply_changes_the_theme_and_saves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let handle = open_window(cx).await;
    let dialog = new_dialog(cx, handle, SettingsPage::Appearance);
    cx.update(|cx| {
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsDark);
        assert!(!dialog.read(cx).is_modified(cx));
    });

    dialog.update(cx, |dialog, cx| {
        let mut pending = dialog.pending().clone();
        pending.appearance.theme = "Islands Light".into();
        pending.appearance.compact = true;
        pending.editor.font_size = 15.0;
        // Pending changes do not reach the application before Apply.
        settings::apply_settings(pending, cx).unwrap();
    });
    cx.update(|cx| {
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsLight);
        assert!(cx.ij_density().is_compact());
        assert_eq!(EditorSettings::get(cx).font_size(), 15.0);
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("Islands Light"), "{text}");

    // A fresh start reads the file back.
    let store = SettingsStore::load(Some(path));
    assert_eq!(store.settings().appearance.theme, "Islands Light");
    assert!(store.settings().appearance.compact);
}

#[gpui_kit::test]
async fn apply_button_applies_the_pending_compact_mode(cx: &mut TestAppContext) {
    setup(cx, None);
    let handle = open_window(cx).await;
    cx.update_window(handle, |_, window, cx| {
        settings::open_settings(SettingsPage::Appearance, window, cx);
        window.render_frame(cx);
        window.click("settings-compact", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| assert!(!cx.ij_density().is_compact(), "not before Apply"));
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-apply", cx);
    })
    .unwrap();
    cx.update(|cx| assert!(cx.ij_density().is_compact()));
}

#[gpui_kit::test]
async fn keymap_page_lists_find_action(cx: &mut TestAppContext) {
    setup(cx, None);
    cx.update(|cx| {
        ActionRegistry::global_mut(cx).register(ActionSpec::new("GotoAction", "Find Action…"));
    });
    let handle = open_window(cx).await;
    let dialog = new_dialog(cx, handle, SettingsPage::Keymap);
    cx.update(|cx| {
        let rows = dialog.read(cx).keymap_rows_shown();
        let row = rows
            .iter()
            .find(|(text, _)| text == "Find Action…")
            .expect("GotoAction is listed");
        assert!(row.1.contains("Ctrl+Shift+A"), "{:?}", row.1);
        assert!(rows.len() > 100, "every keymap action is listed");
    });
}

#[derive(Default)]
struct FakeCatalog {
    enabled: RefCell<Vec<(String, bool)>>,
    calls: RefCell<Vec<(String, bool)>>,
}

struct Shared(Rc<FakeCatalog>);

impl PluginCatalog for Shared {
    fn plugins(&self, _: &App) -> Vec<PluginRow> {
        self.0
            .enabled
            .borrow()
            .iter()
            .map(|(id, on)| {
                let state = if *on {
                    PluginState::Active
                } else {
                    PluginState::Disabled
                };
                PluginRow::new(id.clone(), format!("Plugin {id}"), "1.0.0", state)
            })
            .collect()
    }

    fn set_enabled(&self, id: &str, enabled: bool, _: &mut App) -> Result<(), SharedString> {
        self.0.calls.borrow_mut().push((id.to_owned(), enabled));
        for entry in self.0.enabled.borrow_mut().iter_mut() {
            if entry.0 == id {
                entry.1 = enabled;
            }
        }
        Ok(())
    }

    fn observe(&self, _: Box<dyn Fn(&mut App)>, _: &mut App) -> Option<Subscription> {
        None
    }
}

#[gpui_kit::test]
async fn plugin_checkboxes_enable_and_disable(cx: &mut TestAppContext) {
    setup(cx, None);
    let catalog = Rc::new(FakeCatalog::default());
    catalog.enabled.borrow_mut().push(("hello".into(), true));
    cx.update(|cx| settings::set_plugin_catalog(Rc::new(Shared(catalog.clone())), cx));
    let handle = open_window(cx).await;
    cx.update_window(handle, |_, window, cx| {
        settings::open_settings(SettingsPage::Plugins, window, cx);
        window.render_frame(cx);
        window.click("plugin-enabled-hello", cx);
        window.render_frame(cx);
        window.click("plugin-enabled-hello", cx);
    })
    .unwrap();
    assert_eq!(
        *catalog.calls.borrow(),
        [("hello".to_owned(), false), ("hello".to_owned(), true)]
    );
}

#[gpui_kit::test]
async fn plugins_page_lists_a_real_manager(cx: &mut TestAppContext) {
    setup(cx, None);
    let dir = tempfile::tempdir().unwrap();
    let manager = cx.update(|cx| {
        cx.new(|cx| {
            let mut manager = plugin_host::PluginManager::new(
                plugin_host::PluginHostConfig::new().with_plugins_dir(dir.path()),
                cx,
            );
            manager.discover(cx);
            manager
        })
    });
    cx.update(|cx| {
        settings::set_plugin_manager(manager.clone(), cx);
        let catalog: Rc<dyn PluginCatalog> = Rc::new(manager);
        assert!(catalog.plugins(cx).is_empty());
        assert!(catalog.set_enabled("missing", true, cx).is_err());
    });
    let handle = open_window(cx).await;
    cx.update_window(handle, |_, window, cx| {
        settings::open_settings(SettingsPage::Plugins, window, cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-plugins").is_none(), "empty state");
    })
    .unwrap();
}

#[gpui_kit::test]
async fn the_tree_follows_intellij_and_home_actions_open_pages(cx: &mut TestAppContext) {
    setup(cx, None);
    let handle = open_window(cx).await;
    let dialog = new_dialog(cx, handle, SettingsPage::Appearance);
    // A nested page expands its groups.
    dialog.update(cx, |dialog, cx| {
        dialog.select_page(SettingsPage::HttpProxy, cx)
    });
    cx.update(|cx| {
        assert_eq!(dialog.read(cx).page(), SettingsPage::HttpProxy);
        assert_eq!(
            SettingsPage::HttpProxy.path(),
            [
                SettingsPage::AppearanceBehavior,
                SettingsPage::SystemSettings,
                SettingsPage::HttpProxy
            ]
        );
    });
    // The Home frame's Plugins entry opens the dialog on Plugins.
    cx.update_window(handle, |_, window, cx| {
        actions::run_action(settings::SHOW_PLUGINS, window, cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-dialog").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn actions_on_save_are_applied_and_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let handle = open_window(cx).await;
    cx.update_window(handle, |_, window, cx| {
        settings::open_settings(SettingsPage::ActionsOnSave, window, cx);
        window.render_frame(cx);
        window.click("settings-reformat-on-save", cx);
        window.render_frame(cx);
        window.click("settings-optimize-imports-on-save", cx);
        window.render_frame(cx);
        window.click("settings-apply", cx);
    })
    .unwrap();
    let applied = cx.update(|cx| settings::ActionsOnSaveSettings::get(cx));
    assert!(applied.reformat_code && applied.optimize_imports);
    let store = SettingsStore::load(Some(path));
    assert!(store.settings().actions_on_save.reformat_code);
    assert!(store.settings().actions_on_save.optimize_imports);
}
