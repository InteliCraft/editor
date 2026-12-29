//! The marketplace's HTTP side: fetching `index.json` with an ETag cache
//! and checking its signature, and downloading release assets, from allowed
//! hosts only.
//!
//! Every call blocks; run them on the background executor.

use std::{
    fs::File,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

use sha2::{Digest as _, Sha256};
use ureq::http::{StatusCode, Uri};

use super::index::{DEFAULT_INDEX_URL, IndexError, MarketplaceIndex, MarketplaceVersion};
use super::keys::TRUSTED_KEYS;
use super::signature::{SignatureError, verify_index};
use crate::package::{self, InstallError, StagedPackage};

/// Hosts release assets may be downloaded from, besides the index's own:
/// GitHub release URLs and the storage they redirect to
/// (`objects.githubusercontent.com`, and `release-assets.githubusercontent.com`
/// that GitHub moved release downloads to in 2025).
pub const RELEASE_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// The largest index accepted.
const MAX_INDEX_BYTES: u64 = 32 * 1024 * 1024;
/// The largest signature file accepted; a real one is about 120 bytes.
const MAX_SIGNATURE_BYTES: u64 = 1024;
/// The largest release asset accepted, whatever the index says.
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
/// Redirects followed per request.
const MAX_REDIRECTS: usize = 8;
/// The deadline of one request, body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// How the marketplace reaches the network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProxySetting {
    /// `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` from the
    /// environment (the default).
    #[default]
    Environment,
    /// No proxy.
    Direct,
    /// This proxy URL, such as `http://proxy:3128` or
    /// `socks5://user:pass@host:1080`.
    Manual(String),
    /// A proxy URL and the hosts reached without it (`localhost`,
    /// `*.domain.com`, `192.168.*`): Settings › HTTP Proxy's "Manual proxy
    /// configuration".
    ManualExcept {
        /// The proxy URL.
        url: String,
        /// "No proxy for:".
        no_proxy: Vec<String>,
    },
}

impl ProxySetting {
    /// The proxy URL a request to `host` goes through, `None` for a direct
    /// connection; [`Self::Environment`] reads the environment.
    pub fn proxy_url_for(&self, host: &str) -> Option<String> {
        match self {
            Self::Direct => None,
            Self::Environment => ureq::Proxy::try_from_env()
                .filter(|proxy| {
                    Uri::try_from(format!("https://{host}/"))
                        .map(|uri| !proxy.is_no_proxy(&uri))
                        .unwrap_or(true)
                })
                .map(|proxy| proxy.uri().to_string()),
            Self::Manual(url) => Some(url.clone()),
            Self::ManualExcept { url, no_proxy } => {
                (!no_proxy.iter().any(|pattern| host_matches(pattern, host))).then(|| url.clone())
            }
        }
    }
}

/// Whether `host` is one of IntelliJ's "No proxy for" patterns: `*`
/// matches any run of characters (`*.domain.com`, `192.168.*`), and a
/// leading dot or a bare domain also covers its subdomains.
fn host_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('*') {
        let bare = pattern.trim_start_matches('.');
        return host == bare || host.ends_with(&format!(".{bare}"));
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = host.as_str();
    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            match rest.strip_prefix(part) {
                Some(after) => rest = after,
                None => return false,
            }
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            match rest.find(part) {
                Some(at) => rest = &rest[at + part.len()..],
                None => return false,
            }
        }
    }
    rest.is_empty()
}

/// The proxy URL a marketplace request to `url` goes through under the
/// installed resolver: what Settings › HTTP Proxy gives the HTTP agent.
pub fn proxy_url_for(url: &str) -> Option<String> {
    let uri = Uri::try_from(url).ok()?;
    let host = uri.host()?;
    if is_loopback(host.trim_matches(['[', ']'])) {
        return None;
    }
    current_proxy_setting().proxy_url_for(host)
}

type ProxyResolver = Arc<dyn Fn() -> ProxySetting + Send + Sync>;

static PROXY_RESOLVER: RwLock<Option<ProxyResolver>> = RwLock::new(None);

/// Installs the function the marketplace asks for its proxy before each
/// request: Settings › HTTP Proxy wires itself in here. Without one, the
/// environment decides.
pub fn set_proxy_resolver(resolver: impl Fn() -> ProxySetting + Send + Sync + 'static) {
    *PROXY_RESOLVER
        .write()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(resolver));
}

fn current_proxy_setting() -> ProxySetting {
    PROXY_RESOLVER
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map_or(ProxySetting::Environment, |resolver| resolver())
}

/// Why a marketplace request failed. Every message is fit to show.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarketplaceError {
    /// The URL is not one the marketplace may fetch from.
    HostNotAllowed(String),
    /// The URL is malformed or not `https` (plain `http` is allowed only
    /// for the local machine).
    BadUrl(String),
    /// Connecting or reading failed.
    Network(String),
    /// The server answered with an error status.
    Status {
        /// The status code.
        status: u16,
        /// The URL that answered.
        url: String,
    },
    /// The index could not be read.
    Index(IndexError),
    /// The index's signature is required and was missing or wrong.
    Signature(SignatureError),
    /// The download or its package was rejected.
    Install(InstallError),
    /// The index does not list this plugin or version.
    NotFound(String),
    /// No version of the plugin runs on this host.
    Incompatible(String),
}

impl std::fmt::Display for MarketplaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HostNotAllowed(url) => write!(
                f,
                "refusing to download from {url}: plugins come only from the plugin repository \
                 and GitHub"
            ),
            Self::BadUrl(url) => write!(f, "{url} is not an https URL"),
            Self::Network(message) => write!(f, "cannot reach the plugin repository: {message}"),
            Self::Status { status, url } => write!(f, "{url} answered HTTP {status}"),
            Self::Index(error) => error.fmt(f),
            Self::Signature(error) => error.fmt(f),
            Self::Install(error) => error.fmt(f),
            Self::NotFound(what) => write!(f, "the plugin repository has no {what}"),
            Self::Incompatible(id) => write!(
                f,
                "no version of `{id}` works with this version of Intelicraft"
            ),
        }
    }
}

impl std::error::Error for MarketplaceError {}

impl From<InstallError> for MarketplaceError {
    fn from(error: InstallError) -> Self {
        Self::Install(error)
    }
}

impl From<IndexError> for MarketplaceError {
    fn from(error: IndexError) -> Self {
        Self::Index(error)
    }
}

impl From<SignatureError> for MarketplaceError {
    fn from(error: SignatureError) -> Self {
        Self::Signature(error)
    }
}

/// A fetched index.
#[derive(Clone, Debug)]
pub struct IndexFetch {
    index: MarketplaceIndex,
    not_modified: bool,
    verified: bool,
}

impl IndexFetch {
    /// The index.
    pub fn index(&self) -> &MarketplaceIndex {
        &self.index
    }

    /// Takes the index.
    pub fn into_index(self) -> MarketplaceIndex {
        self.index
    }

    /// Whether the server answered `304 Not Modified` and the cached copy
    /// was used.
    pub fn is_not_modified(&self) -> bool {
        self.not_modified
    }

    /// Whether the index carries a valid signature by a trusted key. An
    /// index a client takes without one (a custom repository) is unsigned.
    pub fn is_verified(&self) -> bool {
        self.verified
    }
}

/// Fetches the index and release assets of one plugin repository.
#[derive(Clone, Debug)]
pub struct MarketplaceClient {
    index_url: String,
    cache_dir: Option<PathBuf>,
    proxy: Option<ProxySetting>,
    trusted_keys: Vec<[u8; 32]>,
    signature_required: bool,
}

/// Where the cache keeps one index.
struct CacheFiles {
    body: PathBuf,
    etag: PathBuf,
    signature: PathBuf,
}

impl MarketplaceClient {
    /// A client of the index at `index_url`, without a cache, using the
    /// proxy resolver (see [`set_proxy_resolver`]).
    ///
    /// It trusts the pinned keys ([`TRUSTED_KEYS`]) and requires their
    /// signature when `index_url` is [`DEFAULT_INDEX_URL`] and there are
    /// pinned keys; any other repository may be unsigned.
    pub fn new(index_url: impl Into<String>) -> Self {
        let index_url = index_url.into();
        Self {
            signature_required: index_url == DEFAULT_INDEX_URL && !TRUSTED_KEYS.is_empty(),
            index_url,
            cache_dir: None,
            proxy: None,
            trusted_keys: TRUSTED_KEYS.to_vec(),
        }
    }

    /// Keeps the index and its ETag in `dir`, so an unchanged index costs a
    /// `304`.
    pub fn with_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(dir.into());
        self
    }

    /// Uses `proxy` instead of asking the resolver.
    pub fn with_proxy(mut self, proxy: ProxySetting) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// Trusts `keys` (Ed25519 public keys) instead of the pinned ones.
    /// Whether a signature is required stays as it was.
    pub fn with_trusted_keys(mut self, keys: impl Into<Vec<[u8; 32]>>) -> Self {
        self.trusted_keys = keys.into();
        self
    }

    /// Requires a valid signature by a trusted key, or takes the index
    /// without one and reports it unsigned.
    pub fn with_signature_required(mut self, required: bool) -> Self {
        self.signature_required = required;
        self
    }

    /// The index URL.
    pub fn index_url(&self) -> &str {
        &self.index_url
    }

    /// Where the index's signature is: `<index URL>.sig`.
    pub fn signature_url(&self) -> String {
        format!("{}.sig", self.index_url)
    }

    /// Whether an index without a valid signature is refused.
    pub fn is_signature_required(&self) -> bool {
        self.signature_required
    }

    /// Fetches, verifies and parses the index. With a cache, sends the
    /// stored ETag and reuses the stored copy, with the signature stored
    /// beside it, on `304 Not Modified`.
    ///
    /// The signature is `<index URL>.sig`. When one is required, a missing
    /// or wrong one is [`MarketplaceError::Signature`]; otherwise the index
    /// is taken and [`IndexFetch::is_verified`] says whether it had one.
    pub fn fetch_index(&self) -> Result<IndexFetch, MarketplaceError> {
        let cache = self.cache_files();
        let etag = cache
            .as_ref()
            .filter(|cache| cache.body.is_file())
            .and_then(|cache| std::fs::read_to_string(&cache.etag).ok())
            .map(|etag| etag.trim().to_owned())
            .filter(|etag| !etag.is_empty());

        let mut response = self.get(&self.index_url, etag.as_deref())?;
        if response.status() == StatusCode::NOT_MODIFIED
            && let Some(cache) = &cache
            && let Ok(text) = std::fs::read_to_string(&cache.body)
        {
            let signature = std::fs::read_to_string(&cache.signature).ok();
            match self.verify(text.as_bytes(), signature.as_deref()) {
                Ok(verified) => {
                    return Ok(IndexFetch {
                        index: MarketplaceIndex::parse(&text)?,
                        not_modified: true,
                        verified,
                    });
                }
                // The stored copy no longer passes: fetch it afresh.
                Err(error) => {
                    log::warn!("the cached plugin index is not usable: {error}");
                    response = self.get(&self.index_url, None)?;
                }
            }
        }
        // The server may publish a new index between the two requests; the
        // signature then belongs to the newer one, so try once more.
        let mut attempts = 2;
        let (text, new_etag, signature, verified) = loop {
            check_status(&response, &self.index_url)?;
            let new_etag = response
                .headers()
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            let bytes = response
                .body_mut()
                .with_config()
                .limit(MAX_INDEX_BYTES)
                .read_to_vec()
                .map_err(|error| MarketplaceError::Network(error.to_string()))?;
            let signature = self.fetch_signature()?;
            attempts -= 1;
            match self.verify(&bytes, signature.as_deref()) {
                Ok(verified) => {
                    let text = String::from_utf8(bytes)
                        .map_err(|_| IndexError::Malformed("the index is not UTF-8".into()))?;
                    break (text, new_etag, signature, verified);
                }
                Err(SignatureError::Invalid) if attempts > 0 => {
                    response = self.get(&self.index_url, None)?;
                }
                Err(error) => return Err(error.into()),
            }
        };
        let index = MarketplaceIndex::parse(&text)?;
        if let Some(cache) = &cache {
            let stored = crate::state::write_atomically(&cache.body, text.as_bytes())
                .and_then(|()| store_or_remove(&cache.signature, signature.as_deref()))
                .and_then(|()| store_or_remove(&cache.etag, new_etag.as_deref()));
            if let Err(error) = stored {
                log::warn!("cannot cache the plugin index: {error}");
            }
        }
        Ok(IndexFetch {
            index,
            not_modified: false,
            verified,
        })
    }

    /// The text of the signature file, `None` when the repository has none
    /// or, for a repository that may be unsigned, when it cannot be had.
    /// Nothing is asked of a repository no trusted key could have signed.
    fn fetch_signature(&self) -> Result<Option<String>, MarketplaceError> {
        if self.trusted_keys.is_empty() && !self.signature_required {
            return Ok(None);
        }
        let url = self.signature_url();
        let fetched = self.get(&url, None).and_then(|mut response| {
            if response.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            check_status(&response, &url)?;
            response
                .body_mut()
                .with_config()
                .limit(MAX_SIGNATURE_BYTES)
                .read_to_string()
                .map(Some)
                .map_err(|error| MarketplaceError::Network(error.to_string()))
        });
        match fetched {
            Err(error) if !self.signature_required => {
                log::warn!("cannot fetch the plugin index's signature: {error}");
                Ok(None)
            }
            fetched => fetched,
        }
    }

    /// Whether `signature` is a trusted key's over `index`. Without a valid
    /// one, an error when it is required and `false` otherwise.
    fn verify(&self, index: &[u8], signature: Option<&str>) -> Result<bool, SignatureError> {
        let checked = match signature {
            Some(signature) => verify_index(index, signature, &self.trusted_keys),
            None => Err(SignatureError::Missing),
        };
        match checked {
            Ok(()) => Ok(true),
            Err(error) if self.signature_required => Err(error),
            Err(_) => Ok(false),
        }
    }

    /// Downloads `version` of plugin `plugin_id` into the staging directory
    /// of `plugins_dir`, rejects it unless its size and SHA-256 match the
    /// index, and unpacks and validates it.
    pub fn download(
        &self,
        plugin_id: &str,
        version: &MarketplaceVersion,
        plugins_dir: &Path,
    ) -> Result<StagedPackage, MarketplaceError> {
        let staging = package::staging_dir(plugins_dir);
        std::fs::create_dir_all(&staging).map_err(|error| {
            InstallError::Io(format!("cannot create {}: {error}", staging.display()))
        })?;
        let file_path = staging.join(format!("{}.zip", package::unique_name("download")));
        let result = self.download_to(version, &file_path).and_then(|()| {
            package::stage_zip(&file_path, plugins_dir, None, Some(plugin_id))
                .map_err(MarketplaceError::from)
        });
        let _ = std::fs::remove_file(&file_path);
        result
    }

    fn download_to(
        &self,
        version: &MarketplaceVersion,
        path: &Path,
    ) -> Result<(), MarketplaceError> {
        // The counted URL redirects to the asset; every hop is checked
        // against the allowed hosts, and the bytes against the index.
        let url = version.download_url().unwrap_or(version.url());
        let mut response = self.get(url, None)?;
        check_status(&response, url)?;
        let limit = version.size().min(MAX_ASSET_BYTES);
        let mut reader = response.body_mut().as_reader();
        let mut file = File::create(path).map_err(|error| {
            InstallError::Io(format!("cannot create {}: {error}", path.display()))
        })?;
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| MarketplaceError::Network(error.to_string()))?;
            if read == 0 {
                break;
            }
            size += read as u64;
            if size > limit {
                // Longer than promised: stop reading and report the size seen.
                return Err(InstallError::SizeMismatch {
                    expected: version.size(),
                    actual: size,
                }
                .into());
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(|error| {
                InstallError::Io(format!("cannot write {}: {error}", path.display()))
            })?;
        }
        file.flush().map_err(|error| {
            InstallError::Io(format!("cannot write {}: {error}", path.display()))
        })?;
        crate::package::ExpectedDigest::new(version.size(), version.sha256())
            .check(size, &package::to_hex(&hasher.finalize()))?;
        Ok(())
    }

    /// The hosts this client fetches from: GitHub's and the index's, which
    /// also serves the signature and the counted download redirects.
    pub fn allowed_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = RELEASE_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect();
        if let Some(host) = self
            .index_url
            .parse::<Uri>()
            .ok()
            .and_then(|uri| uri.host().map(str::to_ascii_lowercase))
        {
            hosts.push(host);
        }
        hosts
    }

    /// Checks that `url` may be fetched: an allowed host, and `https`
    /// unless it is the local machine.
    pub fn check_url(&self, url: &str) -> Result<Uri, MarketplaceError> {
        let uri: Uri = url
            .parse()
            .map_err(|_| MarketplaceError::BadUrl(url.to_owned()))?;
        let host = uri
            .host()
            .map(|host| host.trim_matches(['[', ']']).to_ascii_lowercase())
            .ok_or_else(|| MarketplaceError::BadUrl(url.to_owned()))?;
        match uri.scheme_str() {
            Some("https") => {}
            Some("http") if is_loopback(&host) => {}
            _ => return Err(MarketplaceError::BadUrl(url.to_owned())),
        }
        if !self.allowed_hosts().contains(&host) {
            return Err(MarketplaceError::HostNotAllowed(url.to_owned()));
        }
        Ok(uri)
    }

    /// GETs `url`, following redirects by hand so every hop is checked
    /// against the allowed hosts.
    fn get(
        &self,
        url: &str,
        if_none_match: Option<&str>,
    ) -> Result<ureq::http::Response<ureq::Body>, MarketplaceError> {
        let mut current = self.check_url(url)?;
        for _ in 0..=MAX_REDIRECTS {
            let agent = self.agent(&current)?;
            let mut request = agent.get(current.clone());
            if let Some(etag) = if_none_match {
                request = request.header("If-None-Match", etag);
            }
            let response = request
                .call()
                .map_err(|error| MarketplaceError::Network(error.to_string()))?;
            if !response.status().is_redirection() || response.status() == StatusCode::NOT_MODIFIED
            {
                return Ok(response);
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| MarketplaceError::Network("a redirect without a target".into()))?;
            let next = resolve_location(&current, location)
                .ok_or_else(|| MarketplaceError::BadUrl(location.to_owned()))?;
            current = self.check_url(&next)?;
        }
        Err(MarketplaceError::Network("too many redirects".into()))
    }

    fn agent(&self, uri: &Uri) -> Result<ureq::Agent, MarketplaceError> {
        agent_for(uri, self.proxy.clone(), REQUEST_TIMEOUT).map_err(MarketplaceError::Network)
    }

    fn cache_files(&self) -> Option<CacheFiles> {
        let dir = self.cache_dir.as_ref()?;
        let key = &package::to_hex(&Sha256::digest(self.index_url.as_bytes()))[..16];
        Some(CacheFiles {
            body: dir.join(format!("index-{key}.json")),
            etag: dir.join(format!("index-{key}.etag")),
            signature: dir.join(format!("index-{key}.sig")),
        })
    }
}

/// Writes `text` to `path`, or removes the file when there is none.
fn store_or_remove(path: &Path, text: Option<&str>) -> Result<(), String> {
    match text {
        Some(text) => crate::state::write_atomically(path, text.as_bytes()),
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        },
    }
}

fn check_status(
    response: &ureq::http::Response<ureq::Body>,
    url: &str,
) -> Result<(), MarketplaceError> {
    if response.status().is_success() {
        Ok(())
    } else {
        Err(MarketplaceError::Status {
            status: response.status().as_u16(),
            url: url.to_owned(),
        })
    }
}

/// An HTTP agent for one request to `uri` that follows no redirects, going
/// through `proxy` or else what Settings › HTTP Proxy says; the local
/// machine is always reached directly. `timeout` covers the whole request,
/// body included.
pub(crate) fn agent_for(
    uri: &Uri,
    proxy: Option<ProxySetting>,
    timeout: Duration,
) -> Result<ureq::Agent, String> {
    let local = uri
        .host()
        .is_some_and(|host| is_loopback(host.trim_matches(['[', ']'])));
    let setting = if local {
        ProxySetting::Direct
    } else {
        proxy.unwrap_or_else(current_proxy_setting)
    };
    let host = uri.host().unwrap_or_default();
    let proxy = match setting {
        ProxySetting::Environment => ureq::Proxy::try_from_env(),
        ProxySetting::Direct => None,
        manual => match manual.proxy_url_for(host) {
            Some(url) => {
                Some(ureq::Proxy::new(&url).map_err(|error| format!("bad proxy {url}: {error}"))?)
            }
            None => None,
        },
    };
    let config = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(proxy)
        .timeout_global(Some(timeout))
        .user_agent(concat!("Intelicraft/", env!("CARGO_PKG_VERSION")))
        .build();
    Ok(ureq::Agent::new_with_config(config))
}

pub(crate) fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// The absolute URL a `Location` header points to from `base`.
pub(crate) fn resolve_location(base: &Uri, location: &str) -> Option<String> {
    if location
        .parse::<Uri>()
        .is_ok_and(|uri| uri.scheme().is_some())
    {
        return Some(location.to_owned());
    }
    let scheme = base.scheme_str()?;
    let authority = base.authority()?.as_str();
    if let Some(rest) = location.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    if location.starts_with('/') {
        return Some(format!("{scheme}://{authority}{location}"));
    }
    let path = base.path();
    let directory = &path[..path.rfind('/').map_or(0, |slash| slash + 1)];
    Some(format!("{scheme}://{authority}{directory}{location}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn manual_proxy_skips_the_no_proxy_hosts() {
        let setting = super::ProxySetting::ManualExcept {
            url: "http://proxy.local:3128".into(),
            no_proxy: vec![
                "*.corp.example".into(),
                "192.168.*".into(),
                "intranet".into(),
            ],
        };
        let via = |host: &str| setting.proxy_url_for(host);
        assert_eq!(
            via("github.com").as_deref(),
            Some("http://proxy.local:3128")
        );
        assert_eq!(via("git.corp.example"), None);
        assert_eq!(via("192.168.1.4"), None);
        assert_eq!(via("docs.intranet"), None);
        assert_eq!(
            super::ProxySetting::Direct.proxy_url_for("github.com"),
            None
        );
    }

    use super::*;

    #[test]
    fn urls_must_be_https_on_allowed_hosts() {
        let client = MarketplaceClient::new("https://intelicraft.github.io/plugins/index.json");
        assert!(
            client
                .check_url("https://github.com/o/r/releases/download/v1/a.zip")
                .is_ok()
        );
        assert!(
            client
                .check_url("https://objects.githubusercontent.com/x")
                .is_ok()
        );
        assert!(
            client
                .check_url("https://intelicraft.github.io/other")
                .is_ok()
        );
        assert!(matches!(
            client.check_url("https://evil.example/a.zip"),
            Err(MarketplaceError::HostNotAllowed(_))
        ));
        assert!(matches!(
            client.check_url("http://github.com/a.zip"),
            Err(MarketplaceError::BadUrl(_))
        ));
        let local = MarketplaceClient::new("http://127.0.0.1:9/index.json");
        assert!(local.check_url("http://127.0.0.1:9/a.zip").is_ok());
        assert!(matches!(
            local.check_url("http://localhost:9/a.zip"),
            Err(MarketplaceError::HostNotAllowed(_))
        ));
    }

    #[test]
    fn redirect_targets_resolve_against_the_request() {
        let base: Uri = "https://github.com/o/r/releases/download/v1/a.zip"
            .parse()
            .unwrap();
        assert_eq!(
            resolve_location(&base, "https://objects.githubusercontent.com/x").as_deref(),
            Some("https://objects.githubusercontent.com/x")
        );
        assert_eq!(
            resolve_location(&base, "/elsewhere").as_deref(),
            Some("https://github.com/elsewhere")
        );
        assert_eq!(
            resolve_location(&base, "b.zip").as_deref(),
            Some("https://github.com/o/r/releases/download/v1/b.zip")
        );
    }
}
