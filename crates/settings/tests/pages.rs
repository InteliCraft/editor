//! The Settings pages backed by features: each control writes its setting,
//! Apply saves it, and the color scheme reaches the theme. The HTTP proxy,
//! process-wide state, is tested alone in `proxy.rs`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use ij_theme::ActiveIjTheme as _;
use settings::{NotificationDisplay, SettingsPage, SettingsStore, StripTrailingSpaces};

#[gpui_kit::test]
async fn editor_general_controls_write_their_settings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, dialog) = open(cx, SettingsPage::EditorGeneral).await;
    click(cx, window, "settings-smart-home");
    click(cx, window, "settings-ensure-line-feed");
    click(cx, window, "settings-caret-blinking");
    type_into(
        cx,
        window,
        &dialog,
        "settings-soft-wrap-files",
        "*.md; *.log",
    );
    dialog.update(cx, |dialog, cx| {
        dialog.choose("settings-strip-trailing-on", 1, cx)
    });
    apply(cx, window);
    let general = saved(cx).editor_general;
    assert!(!general.smart_home);
    assert!(general.ensure_line_feed);
    assert!(!general.caret_blinking);
    assert_eq!(general.soft_wrap_files, "*.md; *.log");
    assert_eq!(general.strip_trailing_spaces, StripTrailingSpaces::All);

    click(cx, window, "settings-strip-trailing");
    apply(cx, window);
    assert_eq!(
        saved(cx).editor_general.strip_trailing_spaces,
        StripTrailingSpaces::None
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[editor_general]"), "{text}");
    assert!(text.contains("strip_trailing_spaces = \"none\""), "{text}");
}

#[gpui_kit::test]
async fn the_color_scheme_page_switches_the_editor_scheme(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::ColorScheme).await;
    let darcula = cx.update(|cx| {
        ij_theme::editor_scheme_names(cx)
            .iter()
            .position(|name| name == "Darcula")
            .unwrap()
    });
    dialog.update(cx, |dialog, cx| {
        dialog.choose("settings-color-scheme", darcula, cx)
    });
    // The page shows the editor font controls too.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-font").is_some());
    });
    apply(cx, window);
    cx.read(|cx| {
        assert_eq!(cx.ij_theme().scheme().name(), "Darcula");
        assert_eq!(
            SettingsStore::global(cx).settings().color_scheme.scheme,
            "Darcula"
        );
    });
}

#[gpui_kit::test]
async fn commit_and_debugger_controls_write_their_settings(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::Commit).await;
    click(cx, window, "settings-commit-blank-line");
    click(cx, window, "settings-commit-wrap-body");
    type_into(cx, window, &dialog, "settings-commit-subject-length", "50");
    apply(cx, window);
    let commit = saved(cx).commit;
    assert!(!commit.blank_line_between_subject_and_body);
    assert!(commit.wrap_body);
    assert_eq!(commit.subject_line_length, 50);

    dialog.update(cx, |dialog, cx| {
        dialog.select_page(SettingsPage::Debugger, cx)
    });
    type_into(
        cx,
        window,
        &dialog,
        "settings-debugger-codelldb",
        "/opt/codelldb",
    );
    type_into(
        cx,
        window,
        &dialog,
        "settings-debugger-js-debug",
        "/opt/js-debug",
    );
    apply(cx, window);
    let debugger = saved(cx).debugger;
    assert_eq!(debugger.codelldb_path, "/opt/codelldb");
    assert_eq!(debugger.js_debug_path, "/opt/js-debug");
    assert_eq!(debugger.bun_debug_path, "");
}

#[gpui_kit::test]
async fn notification_groups_get_a_display_type(cx: &mut TestAppContext) {
    setup(cx, None);
    cx.update(|cx| {
        workspace::register_notification_group(
            "Test Group",
            "Test Group",
            workspace::NotificationDisplayType::Balloon,
            cx,
        );
    });
    let (window, dialog) = open(cx, SettingsPage::Notifications).await;
    let id = settings::display_choice_id("Test Group");
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(id.clone()).is_some(), "a row per group");
    });
    // "No popup".
    dialog.update(cx, |dialog, cx| dialog.choose(&id, 3, cx));
    apply(cx, window);
    assert_eq!(
        saved(cx).notifications.groups.get("Test Group"),
        Some(&NotificationDisplay::None)
    );
    // Back to the default: nothing is stored.
    dialog.update(cx, |dialog, cx| dialog.choose(&id, 0, cx));
    apply(cx, window);
    assert!(saved(cx).notifications.groups.is_empty());
}

#[gpui_kit::test]
async fn file_color_rules_are_added_and_colored(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::FileColors).await;
    click(cx, window, "settings-file-colors-project-view");
    type_into(
        cx,
        window,
        &dialog,
        "settings-file-colors-new-scope",
        "docs/**",
    );
    win(cx, window, |window, cx| {
        dialog.update(cx, |dialog, cx| dialog.add_file_color_rule(window, cx))
    });
    let added = cx.read(|cx| dialog.read(cx).pending().file_colors.rules.len() - 1);
    let blue = settings::FileColor::ALL
        .iter()
        .position(|color| *color == settings::FileColor::Blue)
        .unwrap();
    dialog.update(cx, |dialog, cx| {
        dialog.choose(&settings::rule_color_id(added), blue, cx)
    });
    apply(cx, window);
    let colors = saved(cx).file_colors;
    assert!(!colors.use_in_project_view);
    let rule = colors.rules.last().unwrap();
    assert_eq!(rule.scope, "docs/**");
    assert_eq!(rule.color, settings::FileColor::Blue);
}

#[gpui_kit::test]
async fn language_servers_can_be_disabled_and_pointed_elsewhere(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::LanguageServers).await;
    cx.update(|cx| {
        settings::set_language_server_catalog(
            vec![
                settings::LanguageServerInfo {
                    id: "rust-analyzer".into(),
                    command: "rust-analyzer".into(),
                    origin: "lang-rust".into(),
                },
                settings::LanguageServerInfo {
                    id: "zls".into(),
                    command: "zls".into(),
                    origin: "zig-plugin".into(),
                },
            ],
            cx,
        )
    });
    cx.run_until_parked();
    click(cx, window, &settings::server_enabled_id("zls"));
    type_into(
        cx,
        window,
        &dialog,
        &settings::server_path_input_id("rust-analyzer"),
        "/opt/ra",
    );
    apply(cx, window);
    let servers = saved(cx).language_servers;
    assert!(!servers.server("zls").enabled);
    assert_eq!(servers.server("rust-analyzer").path, "/opt/ra");
    assert!(servers.server("rust-analyzer").enabled);
    cx.update(|cx| settings::set_language_server_catalog(Vec::new(), cx));
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find(settings::server_enabled_id("rust-analyzer"))
                .is_none()
        );
    });
}

#[gpui_kit::test]
async fn advanced_settings_are_searchable(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::AdvancedSettings).await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-advanced-trace-keys").is_some());
        assert!(
            window
                .try_find("settings-advanced-plugin-updates")
                .is_some()
        );
    });
    click(cx, window, "settings-advanced-plugin-updates");
    let search = cx.read(|cx| dialog.read(cx).advanced_search().unwrap().clone());
    win(cx, window, |window, cx| {
        search.update(cx, |search, cx| {
            search.replace("keystroke".to_owned(), window, cx)
        });
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-advanced-trace-keys").is_some());
        assert!(
            window
                .try_find("settings-advanced-plugin-updates")
                .is_none()
        );
    });
    click(cx, window, "settings-advanced-trace-keys");
    apply(cx, window);
    let advanced = saved(cx).advanced;
    assert!(!advanced.plugin_update_checks);
    assert!(advanced.trace_keystrokes);
}

#[gpui_kit::test]
async fn appearance_options_apply_and_survive_reopening(cx: &mut TestAppContext) {
    use ij_ui::{AppearanceOption::*, AppearanceOptions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, dialog) = open(cx, SettingsPage::Appearance).await;
    let options = [
        ("settings-project-colors", ProjectColors),
        ("settings-full-path", FullPath),
        ("settings-menu-icons", MenuIcons),
        ("settings-main-menu", MainMenuBar),
        ("settings-keep-popups", KeepPopups),
        ("settings-tool-window-background", ToolWindowBackground),
        ("settings-indent-guides", IndentGuides),
        ("settings-smaller-indents", SmallerIndents),
    ];
    let original = cx.read(|cx| *cx.ij_tokens());
    let defaults = AppearanceOptions::default();
    for (id, option) in options {
        click(cx, window, id);
        cx.read(|cx| {
            assert_ne!(
                dialog.read(cx).pending().appearance.options.enabled(option),
                defaults.enabled(option),
                "{id}"
            );
            assert_eq!(AppearanceOptions::get(cx), defaults);
            assert!(dialog.read(cx).is_modified(cx));
        });
    }
    apply(cx, window);
    cx.read(|cx| {
        assert!(cx.ij_theme().resolved().has_alt_colors());
        assert_ne!(
            cx.ij_tokens().tool_window().background(),
            original.tool_window().background()
        );
        assert!(cx.ij_tokens().tree().right_child_indent() < original.tree().right_child_indent());
    });
    let persisted = SettingsStore::load(Some(path))
        .settings()
        .appearance
        .options;
    assert_eq!(persisted, cx.read(AppearanceOptions::get));
    for (id, option) in options {
        assert_ne!(persisted.enabled(option), defaults.enabled(option), "{id}");
    }
    let (_, reopened) = open(cx, SettingsPage::Appearance).await;
    cx.read(|cx| assert_eq!(reopened.read(cx).pending().appearance.options, persisted));
}

#[gpui_kit::test]
async fn invalid_font_input_blocks_apply_until_corrected(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::EditorFont).await;
    let original = saved(cx).editor;
    type_into(cx, window, &dialog, "settings-font-size", "18");
    type_into(cx, window, &dialog, "settings-font-size", "18x");
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-font-error").is_some());
    });
    dialog.update(cx, |dialog, cx| dialog.apply(cx));
    assert_eq!(saved(cx).editor, original);
    type_into(cx, window, &dialog, "settings-font-size", "18");
    type_into(cx, window, &dialog, "settings-line-height", "0");
    dialog.update(cx, |dialog, cx| dialog.apply(cx));
    assert_eq!(saved(cx).editor, original);
    type_into(cx, window, &dialog, "settings-line-height", "1.5");
    apply(cx, window);
    assert_eq!(saved(cx).editor.font_size, 18.);
    assert_eq!(saved(cx).editor.line_height, 1.5);
}

#[gpui_kit::test]
async fn settings_search_finds_controls_and_hides_unrelated_pages(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::Appearance).await;
    type_into(cx, window, &dialog, "settings-search", "xyzzy");
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-empty").is_some());
        assert!(window.try_find("settings-compact").is_none());
    });
    for (query, expected) in [
        ("font", SettingsPage::EditorFont),
        (" Theme ", SettingsPage::Appearance),
        ("line height", SettingsPage::EditorFont),
    ] {
        type_into(cx, window, &dialog, "settings-search", query);
        cx.read(|cx| assert_eq!(dialog.read(cx).page(), expected));
    }
    type_into(cx, window, &dialog, "settings-search", "");
    click(cx, window, "settings-node-keymap");
    click(cx, window, "settings-back");
    cx.read(|cx| assert_eq!(dialog.read(cx).page(), SettingsPage::EditorFont));
    click(cx, window, "settings-forward");
    cx.read(|cx| assert_eq!(dialog.read(cx).page(), SettingsPage::Keymap));
}

#[gpui_kit::test]
async fn system_themes_and_scheme_defaults_are_reversible(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, dialog) = open(cx, SettingsPage::Appearance).await;
    click(cx, window, "settings-sync-with-os");
    dialog.update(cx, |dialog, cx| {
        let names = ij_theme::editor_scheme_names(cx);
        dialog.choose(
            "settings-color-scheme",
            names.iter().position(|name| name == "Darcula").unwrap(),
            cx,
        );
    });
    apply(cx, window);
    let stored = SettingsStore::load(Some(path));
    let appearance = &stored.settings().appearance;
    assert!(appearance.sync_with_os);
    assert_eq!(
        appearance.preferred_theme(gpui_kit::WindowAppearance::Dark),
        "Islands Dark"
    );
    assert_eq!(
        appearance.preferred_theme(gpui_kit::WindowAppearance::VibrantLight),
        "Islands Light"
    );
    cx.read(|cx| {
        assert_eq!(
            cx.ij_theme().id(),
            appearance.preferred_theme(cx.window_appearance())
        );
        assert_eq!(cx.ij_theme().scheme().name(), "Darcula");
    });
    click(cx, window, "settings-sync-with-os");
    dialog.update(cx, |dialog, cx| {
        let default_index = ij_theme::editor_scheme_names(cx).len();
        dialog.choose("settings-color-scheme", default_index, cx);
    });
    apply(cx, window);
    assert!(saved(cx).color_scheme.scheme.is_empty());
    cx.read(|cx| assert_eq!(cx.ij_theme().id(), appearance.theme));
}

#[gpui_kit::test]
async fn accessibility_menus_updates_and_build_tools_apply_real_preferences(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, dialog) = open(cx, SettingsPage::Accessibility).await;
    click(cx, window, "settings-caret-blinking");
    dialog.update(cx, |dialog, cx| {
        dialog.select_page(SettingsPage::MenusToolbars, cx)
    });
    click(cx, window, "settings-navigation-bar");
    dialog.update(cx, |dialog, cx| {
        dialog.select_page(SettingsPage::Updates, cx)
    });
    click(cx, window, "settings-advanced-plugin-updates");
    dialog.update(cx, |dialog, cx| {
        dialog.select_page(SettingsPage::BuildTools, cx)
    });
    for id in [
        "settings-cargo-workspace",
        "settings-cargo-release",
        "settings-cargo-offline",
    ] {
        click(cx, window, id);
    }
    apply(cx, window);
    let store = SettingsStore::load(Some(path));
    let settings = store.settings();
    assert!(!settings.editor_general.caret_blinking);
    assert!(
        !settings
            .appearance
            .options
            .enabled(ij_ui::AppearanceOption::NavigationBar)
    );
    assert!(!settings.advanced.plugin_update_checks);
    let build = settings.build_tools;
    assert!(build.workspace && build.release && build.offline);
}

#[gpui_kit::test]
async fn trusted_locations_are_opt_in_and_pending_until_apply(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, _) = open(cx, SettingsPage::TrustedLocations).await;
    click(cx, window, "settings-restrict-local-compilers");
    click(cx, window, "settings-trust-directory");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && options.multiple && !options.files);
        Some(vec![dir.path().to_owned(), dir.path().to_owned()])
    });
    cx.run_until_parked();
    assert!(!saved(cx).restrict_local_compilers);
    assert!(saved(cx).trusted_locations.is_empty());
    apply(cx, window);
    let canonical = dir.path().canonicalize().unwrap();
    let store = SettingsStore::load(Some(path.clone()));
    assert!(store.settings().restrict_local_compilers);
    assert_eq!(
        store.settings().trusted_locations,
        std::slice::from_ref(&canonical)
    );
    click(
        cx,
        window,
        &format!("settings-remove-trust:{}", canonical.display()),
    );
    apply(cx, window);
    assert!(
        SettingsStore::load(Some(path))
            .settings()
            .trusted_locations
            .is_empty()
    );
}

#[gpui_kit::test]
async fn table_preview_settings_are_applied(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::DataEditor).await;
    click(cx, window, "table-row-numbers");
    click(cx, window, "table-show-nulls");
    dialog.update(cx, |dialog, cx| dialog.choose("table-preview-limit", 0, cx));
    apply(cx, window);
    let table = saved(cx).data_editor;
    assert!(!table.row_numbers);
    assert!(!table.show_nulls);
    assert_eq!(table.row_limit, 25);
}
