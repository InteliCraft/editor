//! UI integration tests of Settings › Plugins over a local fixture
//! repository: the Installed and Marketplace sections, installing, disabling,
//! uninstalling and the permission prompt.

use actions::{KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, SharedString, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, ProxySetting};
use plugin_host::testing::{FixtureServer, IndexPlugin, index_json, package_zip, sha256_hex};
use plugin_host::{CapabilityRule, PermissionGrant, PluginHostConfig, PluginManager, PluginStatus};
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
                    rating: Some((4.5, 12)),
                    tags: &["demo"],
                    versions: hello,
                },
                IndexPlugin {
                    id: "other",
                    stars: 50,
                    downloads: 10,
                    rating: None,
                    tags: &[],
                    versions: other,
                },
                IndexPlugin {
                    id: "runner",
                    stars: 20,
                    downloads: 1,
                    rating: Some((3.0, 2)),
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
            // The fixture index is unsigned; signing is tested in plugin-host.
            .with_trusted_keys([])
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
async fn the_marketplace_lists_by_rating_filters_and_installs(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    let page = harness.page(cx);
    // Best rated first; `other`, which nobody rated, comes last.
    assert_eq!(harness.visible(cx), ["hello", "runner", "other"]);
    assert!(harness.exists("plugin-row-other", cx));
    assert!(harness.exists("plugins-section-marketplace", cx));
    assert!(!harness.exists("plugins-section-installed", cx));

    harness.search("/tag:lang", cx);
    assert_eq!(harness.visible(cx), ["runner"]);
    harness.search("/sortBy:installs", cx);
    assert_eq!(harness.visible(cx), ["hello", "other", "runner"]);
    harness.search("/sortBy:rating", cx);
    assert_eq!(harness.visible(cx), ["hello", "runner", "other"]);
    // What the orders were called before the index had ratings.
    harness.search("/sortBy:downloads", cx);
    assert_eq!(harness.visible(cx), ["hello", "other", "runner"]);
    harness.search("/sortBy:stars", cx);
    assert_eq!(harness.visible(cx), ["hello", "runner", "other"]);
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

    // The detail pane: installs, README, capabilities, links, the
    // unverified note.
    harness.click("plugin-row-other", cx);
    assert_eq!(
        page.read_with(cx, |page, _| page.selected().cloned()),
        Some("other".into())
    );
    for id in [
        "plugin-detail-name",
        "plugin-detail-installs",
        "plugin-detail-homepage",
        "plugin-detail-rate",
        "plugin-detail-install",
        "plugin-detail-capabilities",
        "plugin-detail-unverified",
        "plugin-detail-star",
        "plugin-detail-issues",
    ] {
        assert!(harness.exists(id, cx), "{id}");
    }
    // Nobody rated it, and its release names no CI run.
    assert!(!harness.exists("plugin-detail-rating", cx));
    assert!(!harness.exists("plugin-detail-provenance", cx));
}

#[gpui_kit::test]
async fn plugin_filter_leaves_room_to_clear_and_hides_unmatched_actions(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    let page = harness.page(cx);
    harness.click("plugin-row-hello", cx);
    harness.search("hel", cx);
    assert!(harness.exists("plugin-detail-install", cx));
    cx.update_window(harness.window, |_, window, _| {
        let field = window.find("plugins-search").bounds();
        let filter = window.find_by_label("Sort and Filter").bounds();
        assert!(field.right() <= filter.left());
    })
    .unwrap();

    harness.search("/tag:lang", cx);
    assert_eq!(harness.visible(cx), ["runner"]);
    assert!(!harness.exists("plugin-detail-install", cx));
    assert!(page.read_with(cx, |page, _| page.selected().is_none()));

    harness.click("plugin-row-runner", cx);
    harness.search("nothing-matches", cx);
    assert!(harness.exists("plugins-list-status", cx));
    assert!(!harness.exists("plugin-detail-name", cx));
    assert!(page.read_with(cx, |page, _| page.selected().is_none()));
}

#[gpui_kit::test]
async fn rated_plugins_show_their_stars_and_unrated_ones_none(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    // The list: stars with the number of ratings, only for rated plugins.
    assert!(harness.exists("plugin-row-rating-hello", cx));
    assert!(harness.exists("plugin-row-rating-runner", cx));
    assert!(harness.exists("plugin-row-other", cx));
    assert!(!harness.exists("plugin-row-rating-other", cx));

    // The detail pane's header: the stars, and the link to rate.
    harness.click("plugin-row-hello", cx);
    for id in [
        "plugin-detail-rating",
        "plugin-detail-installs",
        "plugin-detail-rate",
    ] {
        assert!(harness.exists(id, cx), "{id}");
    }
    // The published repository is not a chosen one: no notice.
    assert!(!harness.exists("plugins-unsigned-repository", cx));

    // An installed plugin's row shows its version, not the rating; its
    // details still do.
    harness.click("plugin-install-hello", cx);
    assert!(harness.exists("plugin-enabled-hello", cx));
    assert!(!harness.exists("plugin-row-rating-hello", cx));
    assert!(harness.exists("plugin-detail-rating", cx));
}

#[gpui_kit::test]
async fn a_chosen_repository_without_a_signature_is_marked_unsigned(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    assert!(!harness.exists("plugins-unsigned-repository", cx));

    // Manage Plugin Repositories…: another repository, which does not sign.
    let custom = FixtureServer::start();
    custom.serve(
        "/index.json",
        index_json(&[IndexPlugin {
            id: "custom",
            stars: 0,
            downloads: 3,
            rating: None,
            tags: &[],
            versions: vec![release(&custom, "custom", "1.0.0", false)],
        }]),
        None,
    );
    harness.marketplace.update(cx, |marketplace, cx| {
        marketplace.set_index_url(Some(custom.url("/index.json")), cx)
    });
    cx.run_until_parked();
    assert_eq!(harness.visible(cx), ["custom"]);
    assert!(harness.exists("plugins-unsigned-repository", cx));
    harness.marketplace.read_with(cx, |marketplace, _| {
        assert!(!marketplace.is_index_verified())
    });

    // Back to the published one.
    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.set_index_url(None, cx));
    cx.run_until_parked();
    assert!(!harness.exists("plugins-unsigned-repository", cx));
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

/// A package asking for two process rules and a download rule.
fn ruled_package(dir: &std::path::Path) -> std::path::PathBuf {
    let manifest = plugin_host::testing::manifest(
        "ruled",
        "1.0.0",
        "[[capabilities.process]]\ncommand = \"git\"\nargs = [\"status\", \"**\"]\n\n\
         [[capabilities.process]]\ncommand = \"cargo\"\n\n\
         [[capabilities.download]]\nhost = \"github.com\"\npath = \"/owner/repo/releases/**\"\n",
    )
    .replace("api = \"0.1\"", "api = \"0.3\"");
    let bytes = plugin_host::testing::zip_bytes(&[
        ("plugin.toml", manifest.as_bytes()),
        ("plugin.wasm", PLACEHOLDER),
    ]);
    plugin_host::testing::write_file(dir, "ruled-1.0.0.zip", &bytes)
}

const GIT: &str = "git status **";
const CARGO: &str = "cargo **";
const RELEASES: &str = "https://github.com/owner/repo/releases/**";

impl Harness {
    /// The answers about the rules of `ruled`, by rule as written.
    fn grants(&self, cx: &mut TestAppContext) -> Vec<(String, Option<PermissionGrant>)> {
        self.manager.read_with(cx, |manager, _| {
            manager
                .permissions("ruled")
                .iter()
                .map(|(rule, grant)| (rule.summary(), *grant))
                .collect()
        })
    }

    /// Installs `ruled` from disk and answers its prompt: everything but
    /// cargo.
    fn install_ruled(&self, cx: &mut TestAppContext) {
        let zip = ruled_package(self._tmp.path());
        self.page(cx)
            .update(cx, |page, cx| page.install_from_disk(zip, cx));
        cx.run_until_parked();
        assert!(
            self.exists("plugin-permission-dialog", cx),
            "the prompt is open"
        );
        // One box per rule, by the rule as the manifest writes it.
        for rule in [GIT, CARGO, RELEASES] {
            assert!(
                self.exists(&format!("plugin-permission-rule-{rule}"), cx),
                "{rule}"
            );
        }
        self.click(&format!("plugin-permission-rule-{CARGO}"), cx);
        self.click("plugin-permission-allow", cx);
        assert!(!self.exists("plugin-permission-dialog", cx));
    }
}

#[gpui_kit::test]
async fn the_prompt_lists_every_rule_and_grants_the_ticked_ones(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    harness.install_ruled(cx);
    assert_eq!(
        harness.grants(cx),
        [
            (GIT.to_owned(), Some(PermissionGrant::Granted)),
            (CARGO.to_owned(), Some(PermissionGrant::Denied)),
            (RELEASES.to_owned(), Some(PermissionGrant::Granted)),
        ]
    );
    assert!(
        !harness
            .manager
            .read_with(cx, |manager, _| manager.needs_permission("ruled"))
    );
}

#[gpui_kit::test]
async fn the_prompt_s_deny_refuses_every_rule(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    let zip = ruled_package(harness._tmp.path());
    harness
        .page(cx)
        .update(cx, |page, cx| page.install_from_disk(zip, cx));
    cx.run_until_parked();
    harness.click("plugin-permission-deny", cx);
    assert!(
        harness
            .grants(cx)
            .iter()
            .all(|(_, grant)| *grant == Some(PermissionGrant::Denied))
    );
    // Denied, not disabled: the plugin runs without them.
    assert!(
        harness
            .manager
            .read_with(cx, |manager, _| manager.is_enabled_by_user("ruled"))
    );
}

#[gpui_kit::test]
async fn the_permissions_tab_toggles_rules_on_apply_and_they_persist(cx: &mut TestAppContext) {
    let harness = Harness::new(cx).await;
    harness.install_ruled(cx);
    let page = harness.page(cx);
    harness.click("plugin-row-ruled", cx);
    assert!(harness.exists("plugin-detail-permissions", cx));
    // A plugin without rules has no such tab.
    harness.click("plugin-install-hello", cx);
    harness.click("plugin-row-hello", cx);
    assert!(!harness.exists("plugin-detail-permissions", cx));

    harness.click("plugin-row-ruled", cx);
    harness.click("plugin-detail-permissions", cx);
    for rule in [GIT, CARGO, RELEASES] {
        assert!(
            harness.exists(&format!("plugin-permission-toggle-{rule}"), cx),
            "{rule}"
        );
    }
    let shown = |cx: &mut TestAppContext| {
        page.read_with(cx, |page, cx| {
            page.permissions(&"ruled".into(), cx)
                .into_iter()
                .map(|(_, grant)| grant == Some(PermissionGrant::Granted))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(shown(cx), [true, false, true]);

    // Revoke git, allow cargo: nothing changes before Apply.
    harness.click(&format!("plugin-permission-toggle-{GIT}"), cx);
    harness.click(&format!("plugin-permission-toggle-{CARGO}"), cx);
    assert_eq!(shown(cx), [false, true, true]);
    assert!(
        harness
            .dialog
            .read_with(cx, |dialog, cx| dialog.is_modified(cx))
    );
    assert_eq!(harness.grants(cx)[0].1, Some(PermissionGrant::Granted));
    // Toggling back is no edit.
    harness.click(&format!("plugin-permission-toggle-{CARGO}"), cx);
    harness.click(&format!("plugin-permission-toggle-{CARGO}"), cx);

    harness.dialog.update(cx, |dialog, cx| dialog.apply(cx));
    cx.run_until_parked();
    assert!(
        !harness
            .dialog
            .read_with(cx, |dialog, cx| dialog.is_modified(cx))
    );
    let expected = [
        (GIT.to_owned(), Some(PermissionGrant::Denied)),
        (CARGO.to_owned(), Some(PermissionGrant::Granted)),
        (RELEASES.to_owned(), Some(PermissionGrant::Granted)),
    ];
    assert_eq!(harness.grants(cx), expected);

    // The state file has them: a new manager over it reads the same.
    let config = harness
        .manager
        .read_with(cx, |manager, _| manager.config().clone());
    let reopened = cx.update(|cx| cx.new(|cx| PluginManager::new(config, cx)));
    reopened.update(cx, |manager, cx| manager.discover(cx));
    let read: Vec<(String, Option<PermissionGrant>)> = reopened.read_with(cx, |manager, _| {
        manager
            .permissions("ruled")
            .iter()
            .map(|(rule, grant)| (rule.summary(), *grant))
            .collect()
    });
    assert_eq!(read, expected);
    let git = reopened.read_with(cx, |manager, _| manager.permissions("ruled")[0].0.clone());
    assert!(matches!(git, CapabilityRule::Process(rule) if rule.command() == "git"));
}
