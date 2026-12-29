//! UI integration tests of the Settings dialog.

use actions::{ActionRegistry, ActionSpec, KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, IntoElement, Render, Styled as _,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use ij_theme::{ActiveIjTheme as _, IjThemeKind};
use settings::{EditorSettings, SettingsDialog, SettingsPage, SettingsStore};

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
        let rows = dialog.read(cx).keymap_rows_shown(cx);
        let row = rows
            .iter()
            .find(|(text, _)| text == "Find Action…")
            .expect("GotoAction is listed");
        assert!(row.1.contains("Ctrl+Shift+A"), "{:?}", row.1);
        assert!(rows.len() > 100, "every keymap action is listed");
    });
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

#[gpui_kit::test]
async fn restore_default_settings_backs_up_and_applies_the_defaults(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    cx.update(|cx| {
        let mut changed = SettingsStore::global(cx).settings().clone();
        changed.appearance.theme = IjThemeKind::IslandsLight.id().to_owned();
        settings::apply_settings(changed, cx).unwrap();
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsLight);

        settings::restore_default_settings(cx).unwrap();
        assert_eq!(
            SettingsStore::global(cx).settings(),
            &settings::UserSettings::default()
        );
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::default());
    });
    let backup = std::fs::read_to_string(dir.path().join("settings.toml.bak")).unwrap();
    assert!(backup.contains("Islands Light"), "{backup}");
}

#[gpui_kit::test]
async fn a_plugins_theme_and_color_scheme_are_chosen_in_settings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    // What the sample `theme-dusk` plugin declares.
    let themes =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/theme-dusk/themes");
    let read = |name: &str| std::fs::read_to_string(themes.join(name)).unwrap();
    cx.update(|cx| {
        ij_theme::register_editor_schemes("theme-dusk", &read("Dusk.icls"), cx).unwrap();
        ij_theme::register_theme(&read("dusk.theme.json"), None, cx).unwrap();
        // Adding a theme does not switch to it.
        assert_eq!(cx.ij_theme().id(), IjThemeKind::default().id());
    });

    // Editor › Color Scheme lists the plugin's scheme; choosing it applies.
    let handle = open_window(cx).await;
    let dialog = new_dialog(cx, handle, SettingsPage::ColorScheme);
    let index = cx.update(|cx| {
        ij_theme::editor_scheme_names(cx)
            .iter()
            .position(|name| name == "Dusk")
            .expect("the plugin's scheme is listed")
    });
    dialog.update(cx, |dialog, cx| {
        dialog.choose("settings-color-scheme", index, cx);
        assert_eq!(dialog.pending().color_scheme.scheme, "Dusk");
        dialog.apply(cx);
    });
    cx.update(|cx| {
        assert_eq!(cx.ij_theme().id(), IjThemeKind::default().id());
        assert_eq!(cx.ij_theme().scheme().name(), "Dusk");
    });

    // Appearance › Theme: the plugin's theme is one of the themes, and
    // applying it switches the UI.
    cx.update(|cx| {
        let ids: Vec<String> = ij_theme::themes(cx)
            .iter()
            .map(|theme| theme.id().to_owned())
            .collect();
        assert_eq!(ids, ["Islands Dark", "Islands Light", "Dusk"]);
        let mut changed = SettingsStore::global(cx).settings().clone();
        changed.appearance.theme = "Dusk".into();
        settings::apply_settings(changed, cx).unwrap();
        assert_eq!(cx.ij_theme().id(), "Dusk");
        assert!(cx.ij_tokens().is_dark());
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("theme = \"Dusk\""), "{text}");
    // A dialog opened now shows nothing pending.
    let dialog = new_dialog(cx, handle, SettingsPage::Appearance);
    cx.update(|cx| assert!(!dialog.read(cx).is_modified(cx)));

    // The plugin goes: the default theme and its own scheme take over.
    cx.update(|cx| {
        assert!(ij_theme::unregister_theme("Dusk", cx));
        ij_theme::unregister_editor_schemes("theme-dusk", cx);
        assert_eq!(cx.ij_theme().id(), IjThemeKind::default().id());
        assert_ne!(cx.ij_theme().scheme().name(), "Dusk");
    });
}

#[gpui_kit::test]
async fn the_theme_combo_box_shows_the_theme_in_effect(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path));
    // The chosen theme was a plugin's, and the plugin is gone: the default
    // theme took over.
    cx.update(|cx| {
        let mut user = SettingsStore::load(None).settings().clone();
        user.appearance.theme = "A Removed Plugin's Theme".into();
        settings::apply_settings(user, cx).unwrap();
        assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsDark);
    });
    let handle = open_window(cx).await;
    let dialog = new_dialog(cx, handle, SettingsPage::Appearance);
    cx.update(|cx| {
        let dialog = dialog.read(cx);
        // Never empty: the theme in effect. The setting keeps the choice,
        // for when the plugin is back.
        assert_eq!(dialog.theme_shown(cx).as_deref(), Some("Islands Dark"));
        assert_eq!(
            dialog.pending().appearance.theme,
            "A Removed Plugin's Theme"
        );
        assert!(!dialog.is_modified(cx));
    });
}

#[gpui_kit::test]
async fn shortcut_filter_accepts_clicks_over_the_settings_dialog(cx: &mut TestAppContext) {
    setup(cx, None);
    let handle = open_window(cx).await;
    cx.update_window(handle, |_, window, cx| {
        settings::open_settings(SettingsPage::Keymap, window, cx);
        window.render_frame(cx);
        window.click("keymap-find-by-shortcut", cx);
        window.render_frame(cx);
        // The left side of the popup overlaps the underlying Settings dialog.
        window.click_at(
            "keymap-find-second-enabled",
            gpui_kit::point(px(7.), px(7.)),
            cx,
        );
        window.render_frame(cx);
        assert!(window.try_find("keymap-find-second").is_some());
        assert!(window.try_find("settings-dialog").is_some());
    })
    .unwrap();
}
