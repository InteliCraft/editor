//! UI integration tests of Settings › Plugins over a local fixture
//! repository: the Installed and Marketplace sections, installing, disabling,
//! uninstalling and the permission prompt.

use actions::{KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, SharedString, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, ProxySetting};
use plugin_host::testing::{FixtureServer, IndexPlugin, index_json, package_zip, sha256_hex};
use plugin_host::{PermissionGrant, PluginHostConfig, PluginManager, PluginStatus};
use settings::{PluginSection, PluginsPage, SettingsDialog, SettingsPage};

const PLACEHOLDER: &[u8] = b"not a component";

fn release(
    server: &FixtureServer,
    id: &str,
    version: &str,
    process: bool,
) -> (String, String, String, u64, String, bool) {
    let toml = if process {
        "[capabilities]\nprocess = true\n"
    } else {
        ""
    };
    let bytes = package_zip(id, version, toml, PLACEHOLDER, &[]);
    let path = format!("/releases/{id}-{version}.zip");
    server.serve(&path, bytes.clone(), None);
    let capabilities = if process {
        r#"{"process": true}"#
    } else {
        "{}"
    };
    (
        version.into(),
        server.url(&path),
        sha256_hex(&bytes),
        bytes.len() as u64,
        capabilities.into(),
        false,
    )
}

struct Harness {
    _server: FixtureServer,
    _tmp: tempfile::TempDir,
    manager: Entity<PluginManager>,
    marketplace: Entity<Marketplace>,
    window: AnyWindowHandle,
    dialog: Entity<SettingsDialog>,
}

impl Harness {
    async fn new(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        let server = FixtureServer::start();
        let hello = vec![
            release(&server, "hello", "2.0.0", false),
            release(&server, "hello", "1.0.0", false),
        ];
        let other = vec![release(&server, "other", "0.1.0", false)];
        let runner = vec![release(&server, "runner", "1.0.0", true)];
        server.serve(
            "/index.json",
            index_json(&[
                IndexPlugin {
                    id: "hello",
                    stars: 5,
                    downloads: 900,
                    tags: &["demo"],
                    versions: hello,
                },
                IndexPlugin {
                    id: "other",
                    stars: 50,
                    downloads: 10,
                    tags: &[],
                    versions: other,
                },
                IndexPlugin {
                    id: "runner",
                    stars: 20,
                    downloads: 1,
                    tags: &["lang"],
                    versions: runner,
                },
            ]),
            None,
        );
        let tmp = tempfile::tempdir().unwrap();
        let config = PluginHostConfig::new()
            .with_plugins_dir(tmp.path().join("plugins"))
            .with_state_file(tmp.path().join("plugin-state.toml"));
        let marketplace_config = MarketplaceConfig::new()
            .with_index_url(server.url("/index.json"))
            .with_proxy(ProxySetting::Direct);
        let (manager, marketplace) = cx.update(|cx| {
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
            let manager = cx.new(|cx| PluginManager::new(config, cx));
            let marketplace =
                cx.new(|cx| Marketplace::new(manager.clone(), marketplace_config, cx));
            settings::set_marketplace(marketplace.clone(), cx);
            settings::install_permission_prompts(&marketplace, cx);
            (manager, marketplace)
        });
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
                    |window, cx| {
                        cx.new(|cx| SettingsDialog::new(SettingsPage::Plugins, window, cx))
                    },
                )
            })
            .await
            .expect("open the settings window");
        cx.run_until_parked();
        Self {
            _server: server,
            _tmp: tmp,
            manager,
            marketplace,
            window,
            dialog,
        }
    }

    fn page(&self, cx: &mut TestAppContext) -> Entity<PluginsPage> {
        self.dialog
            .read_with(cx, |dialog, _| dialog.plugins_page().cloned())
            .expect("the plugins page")
    }

    fn visible(&self, cx: &mut TestAppContext) -> Vec<String> {
        let page = self.page(cx);
        page.read_with(cx, |page, cx| {
            page.visible_ids(cx)
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    fn search(&self, text: &str, cx: &mut TestAppContext) {
        let page = self.page(cx);
        cx.update_window(self.window, |_, window, cx| {
            let input = page.read(cx).search_input().clone();
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        })
        .unwrap();
    }

    fn click(&self, id: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(id.to_owned());
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn exists(&self, id: &str, cx: &mut TestAppContext) -> bool {
        let id = SharedString::from(id.to_owned());
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    fn version(&self, id: &str, cx: &mut TestAppContext) -> Option<String> {
        self.manager.read_with(cx, |manager, _| {
            manager
                .plugin(id)
                .map(|info| info.manifest().version().to_string())
        })
    }
}

#[gpui_kit::test]
async fn the_marketplace_lists_by_stars_filters_and_installs(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    let page = harness.page(cx);
    assert_eq!(harness.visible(cx), ["other", "runner", "hello"]);
    assert!(harness.exists("plugin-row-other", cx));
    assert!(harness.exists("plugins-section-marketplace", cx));
    assert!(!harness.exists("plugins-section-installed", cx));

    harness.search("/tag:lang", cx);
    assert_eq!(harness.visible(cx), ["runner"]);
    harness.search("/sortBy:downloads", cx);
    assert_eq!(harness.visible(cx), ["hello", "other", "runner"]);
    harness.search("/sortBy:name", cx);
    assert_eq!(harness.visible(cx), ["hello", "other", "runner"]);
    harness.search("HEL", cx);
    assert_eq!(harness.visible(cx), ["hello"]);
    harness.search("", cx);

    harness.click("plugin-install-hello", cx);
    assert_eq!(harness.version("hello", cx).as_deref(), Some("2.0.0"));
    // It moves to Installed, with its toggle.
    assert_eq!(
        page.read_with(cx, |page, cx| page
            .section_ids(PluginSection::Installed, cx)),
        ["hello"]
    );
    assert!(harness.exists("plugin-enabled-hello", cx));
    assert!(!harness.exists("plugin-install-hello", cx));

    // The detail pane: README, capabilities, links, the unverified note.
    harness.click("plugin-row-other", cx);
    assert_eq!(
        page.read_with(cx, |page, _| page.selected().cloned()),
        Some("other".into())
    );
    for id in [
        "plugin-detail-name",
        "plugin-detail-install",
        "plugin-detail-capabilities",
        "plugin-detail-unverified",
        "plugin-detail-star",
        "plugin-detail-issues",
    ] {
        assert!(harness.exists(id, cx), "{id}");
    }
}

#[gpui_kit::test]
async fn the_installed_section_disables_updates_and_uninstalls(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    let page = harness.page(cx);
    // An old version, so an update is offered.
    harness
        .marketplace
        .update(cx, |marketplace, cx| {
            marketplace.install("hello", Some(&semver::Version::new(1, 0, 0)), cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(harness.version("hello", cx).as_deref(), Some("1.0.0"));
    assert_eq!(cx.update(|cx| settings::update_count(cx)), 1);

    assert_eq!(
        page.read_with(cx, |page, cx| page
            .section_ids(PluginSection::Installed, cx)),
        ["hello"]
    );
    assert!(harness.exists("plugin-update-hello", cx));
    assert!(harness.exists("plugins-update-all-link", cx));

    harness.click("plugin-update-hello", cx);
    assert_eq!(harness.version("hello", cx).as_deref(), Some("2.0.0"));
    assert_eq!(cx.update(|cx| settings::update_count(cx)), 0);

    // Disable from the list's checkbox, and the choice is saved.
    harness.click("plugin-enabled-hello", cx);
    harness.manager.read_with(cx, |manager, _| {
        assert!(!manager.is_enabled_by_user("hello"));
        assert_eq!(
            manager.plugin("hello").unwrap().status(),
            &PluginStatus::Disabled
        );
    });
    // Enable again from the detail pane.
    harness.click("plugin-row-hello", cx);
    harness.click("plugin-detail-enable", cx);
    assert!(
        harness
            .manager
            .read_with(cx, |manager, _| manager.is_enabled_by_user("hello"))
    );

    harness.click("plugin-detail-uninstall", cx);
    assert_eq!(harness.version("hello", cx), None);
    assert!(
        page.read_with(cx, |page, cx| page
            .section_ids(PluginSection::Installed, cx))
            .is_empty()
    );
    assert!(!harness.exists("plugins-section-installed", cx));
}

#[gpui_kit::test]
async fn a_plugin_asking_for_processes_prompts_and_remembers(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    harness.click("plugin-install-runner", cx);
    assert_eq!(harness.version("runner", cx).as_deref(), Some("1.0.0"));
    assert!(
        harness.exists("plugin-permission-dialog", cx),
        "the prompt is open"
    );
    assert!(
        harness
            .manager
            .read_with(cx, |manager, _| manager.needs_permission("runner"))
    );

    harness.click("plugin-permission-allow", cx);
    assert!(!harness.exists("plugin-permission-dialog", cx));
    assert_eq!(
        harness
            .manager
            .read_with(cx, |manager, _| manager.process_grant("runner")),
        Some(PermissionGrant::Granted)
    );
}
