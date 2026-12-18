//! The marketplace client and [`Marketplace`] against a local HTTP fixture
//! server standing in for GitHub Pages and the release assets.

use std::path::PathBuf;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use plugin_host::marketplace::{
    IndexError, Marketplace, MarketplaceClient, MarketplaceConfig, MarketplaceError,
    MarketplaceEvent, ProxySetting,
};
use plugin_host::testing::{
    FixtureServer, IndexPlugin, Route, index_json, package_zip, sha256_hex,
};
use plugin_host::{InstallError, PluginHostConfig, PluginManager};

const PLACEHOLDER: &[u8] = b"not a component";

/// A served package and the index line for it.
fn version(
    server: &FixtureServer,
    id: &str,
    version: &str,
    capabilities: &str,
) -> (String, String, String, u64, String, bool) {
    let toml_capabilities = if capabilities.contains("process") {
        "[capabilities]\nprocess = true\n"
    } else {
        ""
    };
    let bytes = package_zip(id, version, toml_capabilities, PLACEHOLDER, &[]);
    let path = format!("/releases/{id}-{version}.zip");
    server.serve(&path, bytes.clone(), None);
    (
        version.to_owned(),
        server.url(&path),
        sha256_hex(&bytes),
        bytes.len() as u64,
        capabilities.to_owned(),
        false,
    )
}

fn client(server: &FixtureServer, cache: Option<&std::path::Path>) -> MarketplaceClient {
    let client = MarketplaceClient::new(server.url("/index.json")).with_proxy(ProxySetting::Direct);
    match cache {
        Some(dir) => client.with_cache_dir(dir),
        None => client,
    }
}

#[test]
fn the_index_is_fetched_parsed_and_cached_by_etag() {
    let server = FixtureServer::start();
    let index = index_json(&[IndexPlugin {
        id: "hello",
        stars: 3,
        downloads: 10,
        tags: &["demo"],
        versions: vec![version(&server, "hello", "1.0.0", "{}")],
    }]);
    server.serve("/index.json", index, Some("\"v1\""));
    let cache = tempfile::tempdir().unwrap();
    let client = client(&server, Some(cache.path()));

    let first = client.fetch_index().unwrap();
    assert!(!first.is_not_modified());
    let hello = first.index().plugin("hello").unwrap();
    assert_eq!(hello.stars(), 3);
    assert_eq!(hello.latest(false).unwrap().version().to_string(), "1.0.0");

    let second = client.fetch_index().unwrap();
    assert!(second.is_not_modified(), "the second fetch is a 304");
    assert_eq!(second.index(), first.index());
    let requests = server.requests();
    assert_eq!(requests[0], ("/index.json".into(), None));
    assert_eq!(requests[1], ("/index.json".into(), Some("\"v1\"".into())));
}

#[test]
fn a_newer_schema_is_refused() {
    let server = FixtureServer::start();
    server.serve("/index.json", r#"{"schema": 2, "plugins": {}}"#, None);
    let error = client(&server, None).fetch_index().unwrap_err();
    assert_eq!(
        error,
        MarketplaceError::Index(IndexError::UnsupportedSchema(2))
    );
    assert!(error.to_string().contains("update Intelicraft"), "{error}");
}

#[test]
fn downloads_stay_on_allowed_hosts_even_through_redirects() {
    let server = FixtureServer::start();
    let good = version(&server, "hello", "1.0.0", "{}");
    // Another host name for the same server: not the index's host.
    let elsewhere = format!(
        "http://localhost:{}/releases/hello-1.0.0.zip",
        server.port()
    );
    server.route("/redirect.zip", Route::Redirect(elsewhere.clone()));
    let plugins = |url: String| {
        index_json(&[IndexPlugin {
            id: "hello",
            stars: 0,
            downloads: 0,
            tags: &[],
            versions: vec![(
                good.0.clone(),
                url,
                good.2.clone(),
                good.3,
                good.4.clone(),
                false,
            )],
        }])
    };
    let plugins_dir = tempfile::tempdir().unwrap();

    for url in [elsewhere.clone(), server.url("/redirect.zip")] {
        server.serve("/index.json", plugins(url.clone()), None);
        let client = client(&server, None);
        let index = client.fetch_index().unwrap().into_index();
        let version = index
            .plugin("hello")
            .unwrap()
            .latest(false)
            .unwrap()
            .clone();
        let error = client
            .download("hello", &version, plugins_dir.path())
            .unwrap_err();
        assert!(
            matches!(error, MarketplaceError::HostNotAllowed(_)),
            "{url}: {error:?}"
        );
    }
    // The disallowed host was never contacted.
    assert!(
        server
            .requests()
            .iter()
            .all(|(path, _)| path != "/releases/hello-1.0.0.zip"),
        "{:?}",
        server.requests()
    );
}

#[test]
fn a_download_that_does_not_match_the_index_is_rejected() {
    let server = FixtureServer::start();
    let (number, url, _, size, capabilities, _) = version(&server, "hello", "1.0.0", "{}");
    server.serve(
        "/index.json",
        index_json(&[IndexPlugin {
            id: "hello",
            stars: 0,
            downloads: 0,
            tags: &[],
            versions: vec![(number, url, "ab".repeat(32), size, capabilities, false)],
        }]),
        None,
    );
    let client = client(&server, None);
    let index = client.fetch_index().unwrap().into_index();
    let version = index.plugin("hello").unwrap().versions()[0].clone();
    let plugins_dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        client.download("hello", &version, plugins_dir.path()),
        Err(MarketplaceError::Install(
            InstallError::DigestMismatch { .. }
        ))
    ));
    assert!(!plugins_dir.path().join("hello").exists());
}

struct Harness {
    server: FixtureServer,
    manager: Entity<PluginManager>,
    marketplace: Entity<Marketplace>,
    plugins_dir: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Harness {
    fn new(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        let server = FixtureServer::start();
        let v1 = version(&server, "hello", "1.0.0", "{}");
        let v2 = version(&server, "hello", "2.0.0", r#"{"process": true}"#);
        let other = version(&server, "other", "0.3.0", "{}");
        server.serve(
            "/index.json",
            index_json(&[
                IndexPlugin {
                    id: "hello",
                    stars: 5,
                    downloads: 100,
                    tags: &["demo"],
                    versions: vec![v2, v1],
                },
                IndexPlugin {
                    id: "other",
                    stars: 50,
                    downloads: 1,
                    tags: &[],
                    versions: vec![other],
                },
            ]),
            Some("\"1\""),
        );
        let tmp = tempfile::tempdir().unwrap();
        let plugins_dir = tmp.path().join("plugins");
        let config = PluginHostConfig::new()
            .with_plugins_dir(&plugins_dir)
            .with_state_file(tmp.path().join("plugin-state.toml"));
        let marketplace_config = MarketplaceConfig::new()
            .with_index_url(server.url("/index.json"))
            .with_cache_dir(tmp.path().join("cache"))
            .with_proxy(ProxySetting::Direct);
        cx.update(actions::init);
        let manager = cx.new(|cx| PluginManager::new(config, cx));
        let marketplace = cx.new(|cx| Marketplace::new(manager.clone(), marketplace_config, cx));
        Self {
            server,
            manager,
            marketplace,
            plugins_dir,
            _tmp: tmp,
        }
    }

    fn installed_version(&self, id: &str, cx: &mut TestAppContext) -> Option<String> {
        self.manager.read_with(cx, |manager, _| {
            manager
                .plugin(id)
                .map(|info| info.manifest().version().to_string())
        })
    }
}

#[gpui_kit::test]
fn install_from_the_index_then_offer_and_apply_the_update(cx: &mut TestAppContext) {
    let harness = Harness::new(cx);
    let mut events = cx.events(&harness.marketplace);
    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.refresh(cx));
    cx.run_until_parked();
    assert!(
        harness
            .marketplace
            .read_with(cx, |m, _| m.index().is_some())
    );

    // An older version on request.
    let old = semver::Version::new(1, 0, 0);
    harness
        .marketplace
        .update(cx, |marketplace, cx| {
            marketplace.install("hello", Some(&old), cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        harness.installed_version("hello", cx).as_deref(),
        Some("1.0.0")
    );
    assert!(harness.plugins_dir.join("hello/plugin.toml").is_file());

    let updates = harness
        .marketplace
        .read_with(cx, |marketplace, cx| marketplace.updates(cx));
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].available().to_string(), "2.0.0");

    // The scheduled check announces it.
    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.start_update_checks(cx));
    cx.run_until_parked();

    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.update_all(cx));
    cx.run_until_parked();
    assert_eq!(
        harness.installed_version("hello", cx).as_deref(),
        Some("2.0.0")
    );
    assert!(
        harness
            .marketplace
            .read_with(cx, |marketplace, cx| marketplace.updates(cx).is_empty())
    );

    let events: Vec<MarketplaceEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(
        events.contains(&MarketplaceEvent::UpdatesAvailable { count: 1 }),
        "{events:?}"
    );
    // 2.0.0 newly asks for `process`.
    assert!(
        events.iter().any(|event| matches!(
            event,
            MarketplaceEvent::PermissionRequested(request)
                if request.plugin_id() == "hello" && request.is_update()
        )),
        "{events:?}"
    );
    // The index came from the cache once the ETag matched.
    assert!(
        harness
            .server
            .requests()
            .iter()
            .any(|(path, etag)| path == "/index.json" && etag.as_deref() == Some("\"1\""))
    );

    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.uninstall("hello", cx));
    assert_eq!(harness.installed_version("hello", cx), None);
    assert!(!harness.plugins_dir.join("hello").exists());
}

#[gpui_kit::test]
fn install_from_disk_and_unknown_plugins(cx: &mut TestAppContext) {
    let harness = Harness::new(cx);
    let zip = harness._tmp.path().join("local.zip");
    std::fs::write(&zip, package_zip("local", "0.1.0", "", PLACEHOLDER, &[])).unwrap();
    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.install_from_disk(zip, cx));
    cx.run_until_parked();
    assert_eq!(
        harness.installed_version("local", cx).as_deref(),
        Some("0.1.0")
    );

    // Before the index arrives, and for an id it lacks, install refuses.
    assert!(matches!(
        harness
            .marketplace
            .update(cx, |marketplace, cx| marketplace.install("hello", None, cx)),
        Err(MarketplaceError::NotFound(_))
    ));
    harness
        .marketplace
        .update(cx, |marketplace, cx| marketplace.refresh(cx));
    cx.run_until_parked();
    assert!(matches!(
        harness.marketplace.update(cx, |marketplace, cx| marketplace
            .install("missing", None, cx)),
        Err(MarketplaceError::NotFound(_))
    ));
}
