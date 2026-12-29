//! The real marketplace: installs the sample plugin from the published
//! index (https://plugins.intelicraft.dev/v1/index.json, signed) and its GitHub
//! release. Needs the network, so it is ignored by default:
//!
//!     cargo test -p plugin-host --test live_marketplace -- --ignored

use gpui_kit::{AppContext as _, TestAppContext};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, ProxySetting};
use plugin_host::{PluginHostConfig, PluginManager};

#[gpui_kit::test]
#[ignore = "needs the network and the published index"]
fn the_sample_plugin_installs_from_the_published_index(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let config = PluginHostConfig::new()
        .with_plugins_dir(&plugins_dir)
        .with_state_file(tmp.path().join("plugin-state.toml"));
    let marketplace_config = MarketplaceConfig::new()
        .with_cache_dir(tmp.path().join("cache"))
        .with_proxy(ProxySetting::Direct);
    cx.update(actions::init);
    let manager = cx.new(|cx| PluginManager::new(config, cx));
    let marketplace = cx.new(|cx| Marketplace::new(manager.clone(), marketplace_config, cx));

    marketplace.update(cx, |marketplace, cx| marketplace.refresh(cx));
    cx.run_until_parked();
    let listed = marketplace.read_with(cx, |marketplace, _| {
        marketplace
            .index()
            .is_some_and(|index| index.plugins().iter().any(|p| p.id() == "hello-toolwindow"))
    });
    assert!(listed, "the index lists hello-toolwindow");
    let verified = marketplace.read_with(cx, |marketplace, _| marketplace.is_index_verified());
    assert!(
        verified,
        "the published index carries a signature from the pinned key"
    );

    marketplace
        .update(cx, |marketplace, cx| {
            marketplace.install("hello-toolwindow", None, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let version = manager.read_with(cx, |manager, _| {
        manager
            .plugin("hello-toolwindow")
            .map(|info| info.manifest().version().to_string())
    });
    assert!(version.is_some(), "hello-toolwindow is installed");
    assert!(plugins_dir.join("hello-toolwindow/plugin.toml").is_file());
}
