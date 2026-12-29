//! The marketplace client and [`Marketplace`] against a local HTTP fixture
//! server standing in for the marketplace server (or GitHub Pages) and the
//! release assets.

use std::path::PathBuf;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use plugin_host::marketplace::{
    IndexError, Marketplace, MarketplaceClient, MarketplaceConfig, MarketplaceError,
    MarketplaceEvent, ProxySetting, SignatureError, key_id,
};
use plugin_host::testing::{
    FixtureServer, IndexPlugin, IndexSigner, Route, index_json, package_zip, sha256_hex,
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
        rating: None,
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
    // An optional signature may be asked for too, now that keys are pinned.
    let requests: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|(path, _)| !path.ends_with(".sig"))
        .collect();
    assert_eq!(requests[0], ("/index.json".into(), None));
    assert_eq!(requests[1], ("/index.json".into(), Some("\"v1\"".into())));
}

#[test]
fn a_newer_schema_is_refused() {
    let server = FixtureServer::start();
    server.serve("/index.json", r#"{"schema": 3, "plugins": {}}"#, None);
    let error = client(&server, None).fetch_index().unwrap_err();
    assert_eq!(
        error,
        MarketplaceError::Index(IndexError::UnsupportedSchema(3))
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
            rating: None,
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
            rating: None,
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

/// An index of one plugin, `hello`, without versions.
fn small_index() -> String {
    index_json(&[IndexPlugin {
        id: "hello",
        stars: 3,
        downloads: 10,
        rating: Some((4.5, 2)),
        tags: &[],
        versions: Vec::new(),
    }])
}

fn signature_requests(server: &FixtureServer) -> usize {
    server
        .requests()
        .iter()
        .filter(|(path, _)| path == "/index.json.sig")
        .count()
}

#[test]
fn a_required_signature_must_be_a_trusted_key_s_over_the_index() {
    let server = FixtureServer::start();
    let signer = IndexSigner::new(1);
    let stranger = IndexSigner::new(2);
    let index = small_index();
    server.serve("/index.json", index.clone(), None);
    let client = client(&server, None)
        .with_trusted_keys([signer.public_key()])
        .with_signature_required(true);
    assert!(client.is_signature_required());
    assert_eq!(client.signature_url(), server.url("/index.json.sig"));

    // Missing: the server has no `.sig`.
    let error = client.fetch_index().unwrap_err();
    assert_eq!(error, MarketplaceError::Signature(SignatureError::Missing));
    assert!(error.to_string().contains("not signed"), "{error}");

    // Good.
    server.serve("/index.json.sig", signer.sign(index.as_bytes()), None);
    let fetch = client.fetch_index().unwrap();
    assert!(fetch.is_verified());
    let rating = fetch.index().plugin("hello").unwrap().rating().unwrap();
    assert_eq!((rating.average, rating.count), (4.5, 2));

    // Bad: a signature over other bytes, after the retry too.
    server.serve("/index.json.sig", signer.sign(b"another index"), None);
    let before = signature_requests(&server);
    let error = client.fetch_index().unwrap_err();
    assert_eq!(error, MarketplaceError::Signature(SignatureError::Invalid));
    assert!(error.to_string().contains("does not match"), "{error}");
    assert_eq!(signature_requests(&server) - before, 2, "one retry");

    // Signed, but by a key that is not trusted.
    server.serve("/index.json.sig", stranger.sign(index.as_bytes()), None);
    assert_eq!(
        client.fetch_index().unwrap_err(),
        MarketplaceError::Signature(SignatureError::UnknownKey(key_id(&stranger.public_key())))
    );

    // Not a signature at all.
    server.serve("/index.json.sig", "<html>404</html>", None);
    assert_eq!(
        client.fetch_index().unwrap_err(),
        MarketplaceError::Signature(SignatureError::Malformed)
    );

    // Either key of a rotation will do.
    server.serve("/index.json.sig", stranger.sign(index.as_bytes()), None);
    let rotating = client.with_trusted_keys([signer.public_key(), stranger.public_key()]);
    assert!(rotating.fetch_index().unwrap().is_verified());
}

#[test]
fn a_custom_repository_may_be_unsigned() {
    let server = FixtureServer::start();
    let signer = IndexSigner::new(1);
    let index = small_index();
    server.serve("/index.json", index.clone(), None);

    // The fixture's URL is not the default one: nothing is required, and
    // without trusted keys the signature is not even asked for.
    let plain = client(&server, None);
    assert!(!plain.is_signature_required());
    let fetch = plain.with_trusted_keys([]).fetch_index().unwrap();
    assert!(!fetch.is_verified());
    assert_eq!(signature_requests(&server), 0);

    let client = client(&server, None).with_trusted_keys([signer.public_key()]);
    // Missing.
    let fetch = client.fetch_index().unwrap();
    assert!(!fetch.is_verified());
    assert!(fetch.index().plugin("hello").is_some());
    assert_eq!(signature_requests(&server), 1);
    // Bad: the index is still taken, as unsigned.
    server.serve("/index.json.sig", signer.sign(b"another index"), None);
    assert!(!client.fetch_index().unwrap().is_verified());
    // Good: a custom repository signed by a trusted key is verified.
    server.serve("/index.json.sig", signer.sign(index.as_bytes()), None);
    assert!(client.fetch_index().unwrap().is_verified());
}

#[test]
fn not_modified_keeps_the_verified_state_without_fetching_the_signature() {
    let server = FixtureServer::start();
    let signer = IndexSigner::new(1);
    let index = small_index();
    server.serve("/index.json", index.clone(), Some("\"v1\""));
    server.serve(
        "/index.json.sig",
        signer.sign(index.as_bytes()),
        Some("\"v1\""),
    );
    let cache = tempfile::tempdir().unwrap();
    let client = client(&server, Some(cache.path()))
        .with_trusted_keys([signer.public_key()])
        .with_signature_required(true);

    let first = client.fetch_index().unwrap();
    assert!(first.is_verified() && !first.is_not_modified());
    let second = client.fetch_index().unwrap();
    assert!(second.is_not_modified(), "the second fetch is a 304");
    assert!(second.is_verified(), "the cached signature still counts");
    assert_eq!(second.index(), first.index());
    assert_eq!(signature_requests(&server), 1);

    // A cached copy that was changed on disk is not trusted: the index and
    // its signature are fetched afresh.
    let cached = std::fs::read_dir(cache.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .expect("the cached index");
    std::fs::write(&cached, index.replace("hello", "jello")).unwrap();
    let third = client.fetch_index().unwrap();
    assert!(third.is_verified() && !third.is_not_modified());
    assert!(third.index().plugin("hello").is_some());
    assert_eq!(signature_requests(&server), 2);
    assert_eq!(std::fs::read_to_string(&cached).unwrap(), index);

    // An unsigned repository's 304 stays unsigned.
    let unsigned = FixtureServer::start();
    unsigned.serve("/index.json", index.clone(), Some("\"v1\""));
    let client =
        self::client(&unsigned, Some(cache.path())).with_trusted_keys([signer.public_key()]);
    assert!(!client.fetch_index().unwrap().is_verified());
    let again = client.fetch_index().unwrap();
    assert!(again.is_not_modified() && !again.is_verified());
}

/// A schema-2 index of `hello` 1.0.0 whose asset `url` is on GitHub (never
/// contacted) and whose `download_url` is `download_url`.
fn counted_index(server: &FixtureServer, download_url: &str) -> (String, Vec<u8>) {
    let bytes = package_zip("hello", "1.0.0", "", PLACEHOLDER, &[]);
    server.serve("/assets/hello-1.0.0.zip", bytes.clone(), None);
    let index = serde_json::json!({
        "schema": 2,
        "plugins": [{
            "id": "hello", "repo": "example/hello", "installs": 7,
            "rating": {"average": 4.0, "count": 3},
            "versions": [{
                "version": "1.0.0", "api": "0.1",
                "url": "https://github.com/example/hello/releases/download/v1.0.0/hello-1.0.0.zip",
                "download_url": download_url,
                "sha256": sha256_hex(&bytes), "size": bytes.len(), "installs": 7,
                "attested": true,
            }],
        }],
    });
    (index.to_string(), bytes)
}

#[test]
fn the_counted_download_url_is_followed_to_the_asset_and_hash_checked() {
    let server = FixtureServer::start();
    let counted = server.url("/v1/download/hello/1.0.0");
    let (index, bytes) = counted_index(&server, &counted);
    server.serve("/index.json", index, None);
    server.route(
        "/v1/download/hello/1.0.0",
        Route::Redirect(server.url("/assets/hello-1.0.0.zip")),
    );
    let client = client(&server, None);
    let index = client.fetch_index().unwrap().into_index();
    let plugin = index.plugin("hello").unwrap();
    assert_eq!(plugin.installs(), 7);
    let version = plugin.latest(false).unwrap().clone();
    assert_eq!(version.download_url(), Some(counted.as_str()));
    assert_eq!(version.installs(), 7);

    let plugins_dir = tempfile::tempdir().unwrap();
    let staged = client
        .download("hello", &version, plugins_dir.path())
        .unwrap();
    assert_eq!(staged.manifest().id(), "hello");
    // With production keys pinned, an unsigned repository is still asked
    // for an optional signature; only the downloads matter here.
    let paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| !path.ends_with(".sig"))
        .collect();
    assert_eq!(
        paths,
        [
            "/index.json",
            "/v1/download/hello/1.0.0",
            "/assets/hello-1.0.0.zip"
        ]
    );

    // The redirect cannot swap in another file: the index's hash decides.
    let mut other = bytes;
    other.reverse();
    server.serve("/assets/other.zip", other, None);
    server.route(
        "/v1/download/hello/1.0.0",
        Route::Redirect(server.url("/assets/other.zip")),
    );
    assert!(matches!(
        client.download("hello", &version, plugins_dir.path()),
        Err(MarketplaceError::Install(
            InstallError::DigestMismatch { .. }
        ))
    ));
}

#[test]
fn a_counted_download_redirecting_to_another_host_is_refused() {
    let server = FixtureServer::start();
    let (index, _) = counted_index(&server, &server.url("/v1/download/hello/1.0.0"));
    server.serve("/index.json", index, None);
    // Another host name for the same server: not the index's host.
    server.route(
        "/v1/download/hello/1.0.0",
        Route::Redirect(format!(
            "http://localhost:{}/assets/hello-1.0.0.zip",
            server.port()
        )),
    );
    let client = client(&server, None);
    let index = client.fetch_index().unwrap().into_index();
    let version = index.plugin("hello").unwrap().versions()[0].clone();
    let plugins_dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        client.download("hello", &version, plugins_dir.path()),
        Err(MarketplaceError::HostNotAllowed(_))
    ));
    assert!(
        server
            .requests()
            .iter()
            .all(|(path, _)| path != "/assets/hello-1.0.0.zip"),
        "{:?}",
        server.requests()
    );

    // A counted URL on a host that is neither the index's nor GitHub's.
    let (index, _) = counted_index(&server, "https://counter.example/v1/download/hello/1.0.0");
    server.serve("/index.json", index, None);
    let index = client.fetch_index().unwrap().into_index();
    let version = index.plugin("hello").unwrap().versions()[0].clone();
    assert!(matches!(
        client.download("hello", &version, plugins_dir.path()),
        Err(MarketplaceError::HostNotAllowed(_))
    ));
}

/// The key the [`Harness`]'s repository signs its index with.
const HARNESS_KEY: u8 = 7;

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
        let index = index_json(&[
            IndexPlugin {
                id: "hello",
                stars: 5,
                downloads: 100,
                rating: None,
                tags: &["demo"],
                versions: vec![v2, v1],
            },
            IndexPlugin {
                id: "other",
                stars: 50,
                downloads: 1,
                rating: None,
                tags: &[],
                versions: vec![other],
            },
        ]);
        // The published repository: signed, and the signature is required.
        let signer = IndexSigner::new(HARNESS_KEY);
        server.serve("/index.json.sig", signer.sign(index.as_bytes()), None);
        server.serve("/index.json", index, Some("\"1\""));
        let tmp = tempfile::tempdir().unwrap();
        let plugins_dir = tmp.path().join("plugins");
        let config = PluginHostConfig::new()
            .with_plugins_dir(&plugins_dir)
            .with_state_file(tmp.path().join("plugin-state.toml"));
        let marketplace_config = MarketplaceConfig::new()
            .with_index_url(server.url("/index.json"))
            .with_cache_dir(tmp.path().join("cache"))
            .with_trusted_keys([signer.public_key()])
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

#[gpui_kit::test]
fn the_published_index_must_be_signed_and_a_chosen_repository_need_not(cx: &mut TestAppContext) {
    let harness = Harness::new(cx);
    let marketplace = harness.marketplace.clone();
    marketplace.update(cx, |marketplace, cx| marketplace.refresh(cx));
    cx.run_until_parked();
    marketplace.read_with(cx, |marketplace, cx| {
        assert!(marketplace.client(cx).is_signature_required());
        assert!(marketplace.is_index_verified());
        assert!(!marketplace.is_custom_repository(cx));
    });

    // The signature goes bad: the refresh fails and says why.
    harness
        .server
        .serve("/index.json.sig", "ed25519 0000000000000000 AAAA", None);
    harness.server.serve("/index.json", small_index(), None);
    marketplace.update(cx, |marketplace, cx| marketplace.refresh(cx));
    cx.run_until_parked();
    marketplace.read_with(cx, |marketplace, _| {
        let error = marketplace.load_error().expect("the refresh failed");
        assert!(error.contains("signature"), "{error}");
        // The index verified earlier stays; the unsigned one was not taken.
        assert!(marketplace.index().unwrap().plugin("other").is_some());
        assert!(marketplace.is_index_verified());
    });

    // A repository the user chose (Manage Plugin Repositories…) is taken
    // unsigned and reported so.
    let custom = FixtureServer::start();
    custom.serve("/index.json", small_index(), None);
    marketplace.update(cx, |marketplace, cx| {
        marketplace.set_index_url(Some(custom.url("/index.json")), cx)
    });
    cx.run_until_parked();
    marketplace.read_with(cx, |marketplace, cx| {
        assert!(marketplace.is_custom_repository(cx));
        assert!(!marketplace.client(cx).is_signature_required());
        assert_eq!(marketplace.load_error(), None);
        assert!(marketplace.index().unwrap().plugin("hello").is_some());
        assert!(!marketplace.is_index_verified());
    });
}
