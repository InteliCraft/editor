//! Test support (feature `test-support`): plugin packages built in memory
//! and a local HTTP server standing in for the registry and GitHub.

use std::{
    collections::HashMap,
    io::{Cursor, Write as _},
    path::Path,
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;

use crate::package::to_hex;

/// A `plugin.toml` for plugin `id` at `version`, with extra lines (such as
/// a `[capabilities]` table) appended.
pub fn manifest(id: &str, version: &str, extra: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Plugin {id}\"\nversion = \"{version}\"\n\
         description = \"The {id} plugin.\"\ncomponent = \"plugin.wasm\"\napi = \"0.1\"\n{extra}"
    )
}

/// A zip holding `files` (name, bytes) at its root, as written.
pub fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files {
        zip.start_file(*name, options).expect("start a zip entry");
        zip.write_all(bytes).expect("write a zip entry");
    }
    zip.finish().expect("finish the zip").into_inner()
}

/// A package: `plugin.toml` from [`manifest`] and `component` as
/// `plugin.wasm`, plus `extra_files`.
pub fn package_zip(
    id: &str,
    version: &str,
    capabilities: &str,
    component: &[u8],
    extra_files: &[(&str, &[u8])],
) -> Vec<u8> {
    let manifest = manifest(id, version, capabilities);
    let mut files: Vec<(&str, &[u8])> = vec![
        ("plugin.toml", manifest.as_bytes()),
        ("plugin.wasm", component),
    ];
    files.extend_from_slice(extra_files);
    zip_bytes(&files)
}

/// SHA-256 of `bytes`, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// Writes `bytes` to `dir/name` and returns the path.
pub fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write a fixture file");
    path
}

/// One canned answer.
#[derive(Clone, Debug)]
pub enum Route {
    /// `200` with this body; `304` when the request's `If-None-Match`
    /// equals the ETag.
    Body {
        /// The body.
        bytes: Vec<u8>,
        /// The ETag, if any.
        etag: Option<String>,
    },
    /// `302` to this URL.
    Redirect(String),
}

#[derive(Default)]
struct Shared {
    routes: HashMap<String, Route>,
    requests: Vec<(String, Option<String>)>,
}

/// A local HTTP server on `127.0.0.1` answering from a route table.
/// Stopped when dropped.
pub struct FixtureServer {
    server: Arc<tiny_http::Server>,
    shared: Arc<Mutex<Shared>>,
    port: u16,
    thread: Option<JoinHandle<()>>,
}

impl FixtureServer {
    /// Starts the server on a free port.
    pub fn start() -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind a local port"));
        let port = server.server_addr().to_ip().expect("an IP listener").port();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread = {
            let server = server.clone();
            let shared = shared.clone();
            std::thread::spawn(move || {
                for request in server.incoming_requests() {
                    let path = request.url().to_owned();
                    let if_none_match = request
                        .headers()
                        .iter()
                        .find(|header| header.field.equiv("If-None-Match"))
                        .map(|header| header.value.as_str().to_owned());
                    let route = {
                        let mut shared = shared.lock().unwrap();
                        shared.requests.push((path.clone(), if_none_match.clone()));
                        shared.routes.get(&path).cloned()
                    };
                    let _ = match route {
                        None => request.respond(tiny_http::Response::empty(404)),
                        Some(Route::Redirect(location)) => request.respond(
                            tiny_http::Response::empty(302).with_header(
                                tiny_http::Header::from_bytes("Location", location.as_bytes())
                                    .unwrap(),
                            ),
                        ),
                        Some(Route::Body { etag, .. })
                            if etag.is_some() && etag == if_none_match =>
                        {
                            request.respond(tiny_http::Response::empty(304))
                        }
                        Some(Route::Body { bytes, etag }) => {
                            let mut response = tiny_http::Response::from_data(bytes);
                            if let Some(etag) = etag {
                                response = response.with_header(
                                    tiny_http::Header::from_bytes("ETag", etag.as_bytes()).unwrap(),
                                );
                            }
                            request.respond(response)
                        }
                    };
                }
            })
        };
        Self {
            server,
            shared,
            port,
            thread: Some(thread),
        }
    }

    /// The server's port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port><path>`.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Serves `bytes` at `path`.
    pub fn serve(&self, path: &str, bytes: impl Into<Vec<u8>>, etag: Option<&str>) {
        self.route(
            path,
            Route::Body {
                bytes: bytes.into(),
                etag: etag.map(str::to_owned),
            },
        );
    }

    /// Answers `path` with `route`.
    pub fn route(&self, path: &str, route: Route) {
        self.shared
            .lock()
            .unwrap()
            .routes
            .insert(path.to_owned(), route);
    }

    /// Every request so far: the path and its `If-None-Match`.
    pub fn requests(&self) -> Vec<(String, Option<String>)> {
        self.shared.lock().unwrap().requests.clone()
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One plugin of a fixture index.
pub struct IndexPlugin<'a> {
    /// The id.
    pub id: &'a str,
    /// Stars.
    pub stars: u64,
    /// Downloads (schema 1) or installs (schema 2).
    pub downloads: u64,
    /// The users' rating, `(average, count)`; with one, the index is
    /// schema 2.
    pub rating: Option<(f64, u64)>,
    /// Tags.
    pub tags: &'a [&'a str],
    /// `(version, url, sha256, size, capabilities JSON, prerelease)`.
    pub versions: Vec<(String, String, String, u64, String, bool)>,
}

/// An `index.json` for `plugins`: schema 1, or schema 2 when a plugin has
/// a rating.
pub fn index_json(plugins: &[IndexPlugin<'_>]) -> String {
    let schema = if plugins.iter().any(|plugin| plugin.rating.is_some()) {
        2
    } else {
        1
    };
    let plugins: Vec<serde_json::Value> = plugins
        .iter()
        .map(|plugin| {
            let versions: Vec<serde_json::Value> = plugin
                .versions
                .iter()
                .map(|(version, url, sha256, size, capabilities, prerelease)| {
                    serde_json::json!({
                        "version": version,
                        "api": "0.1",
                        "url": url,
                        "sha256": sha256,
                        "size": size,
                        "published": "2026-12-01T00:00:00Z",
                        "prerelease": prerelease,
                        "capabilities": serde_json::from_str::<serde_json::Value>(capabilities)
                            .expect("capabilities JSON"),
                        "attested": false,
                    })
                })
                .collect();
            let mut entry = serde_json::json!({
                "id": plugin.id,
                "name": format!("Plugin {}", plugin.id),
                "description": format!("The {} plugin.", plugin.id),
                "repo": format!("example/{}", plugin.id),
                "homepage": null,
                "tags": plugin.tags,
                "verified": plugin.stars > 10,
                "stars": plugin.stars,
                "updated": "2026-12-01T00:00:00Z",
                "readme": format!("# Plugin {}\n\nIt does things.", plugin.id),
                "icon": null,
                "versions": versions,
            });
            let count = if schema == 1 { "downloads" } else { "installs" };
            entry[count] = plugin.downloads.into();
            if let Some((average, count)) = plugin.rating {
                entry["rating"] = serde_json::json!({"average": average, "count": count});
            }
            entry
        })
        .collect();
    serde_json::json!({
        "schema": schema,
        "generated": "2026-12-18T00:00:00Z",
        "plugins": plugins,
    })
    .to_string()
}

/// An Ed25519 key that signs fixture indexes the way the marketplace server
/// does.
pub struct IndexSigner {
    key: ed25519_dalek::SigningKey,
}

impl IndexSigner {
    /// The key made from `seed`; the same seed gives the same key.
    pub fn new(seed: u8) -> Self {
        Self {
            key: ed25519_dalek::SigningKey::from_bytes(&[seed; 32]),
        }
    }

    /// The public key, as a client trusts it.
    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// The text of `index.json.sig` for `index`:
    /// `ed25519 <key-id> <base64 signature>`.
    pub fn sign(&self, index: &[u8]) -> String {
        use base64::Engine as _;
        use ed25519_dalek::Signer as _;
        format!(
            "ed25519 {} {}\n",
            crate::marketplace::key_id(&self.public_key()),
            base64::engine::general_purpose::STANDARD.encode(self.key.sign(index).to_bytes())
        )
    }
}
