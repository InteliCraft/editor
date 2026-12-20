//! The marketplace's HTTP side: fetching `index.json` with an ETag cache,
//! and downloading release assets, from allowed hosts only.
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

use super::index::{IndexError, MarketplaceIndex, MarketplaceVersion};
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

/// A fetched index.
#[derive(Clone, Debug)]
pub struct IndexFetch {
    index: MarketplaceIndex,
    not_modified: bool,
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
}

/// Fetches the index and release assets of one plugin repository.
#[derive(Clone, Debug)]
pub struct MarketplaceClient {
    index_url: String,
    cache_dir: Option<PathBuf>,
    proxy: Option<ProxySetting>,
}

impl MarketplaceClient {
    /// A client of the index at `index_url`, without a cache, using the
    /// proxy resolver (see [`set_proxy_resolver`]).
    pub fn new(index_url: impl Into<String>) -> Self {
        Self {
            index_url: index_url.into(),
            cache_dir: None,
            proxy: None,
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

    /// The index URL.
    pub fn index_url(&self) -> &str {
        &self.index_url
    }

    /// Fetches and parses the index. With a cache, sends the stored ETag
    /// and reuses the stored copy on `304 Not Modified`.
    pub fn fetch_index(&self) -> Result<IndexFetch, MarketplaceError> {
        let cache = self.cache_files();
        let etag = cache
            .as_ref()
            .filter(|(body, _)| body.is_file())
            .and_then(|(_, etag)| std::fs::read_to_string(etag).ok())
            .map(|etag| etag.trim().to_owned())
            .filter(|etag| !etag.is_empty());

        let mut response = self.get(&self.index_url, etag.as_deref())?;
        if response.status() == StatusCode::NOT_MODIFIED
            && let Some((body, _)) = &cache
            && let Ok(text) = std::fs::read_to_string(body)
        {
            return Ok(IndexFetch {
                index: MarketplaceIndex::parse(&text)?,
                not_modified: true,
            });
        }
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
        let text = String::from_utf8(bytes)
            .map_err(|_| IndexError::Malformed("the index is not UTF-8".into()))?;
        let index = MarketplaceIndex::parse(&text)?;
        if let Some((body, etag_file)) = &cache {
            let stored =
                crate::state::write_atomically(body, text.as_bytes()).and_then(
                    |()| match &new_etag {
                        Some(etag) => crate::state::write_atomically(etag_file, etag.as_bytes()),
                        None => std::fs::remove_file(etag_file)
                            .or_else(|error| match error.kind() {
                                std::io::ErrorKind::NotFound => Ok(()),
                                _ => Err(error),
                            })
                            .map_err(|error| error.to_string()),
                    },
                );
            if let Err(error) = stored {
                log::warn!("cannot cache the plugin index: {error}");
            }
        }
        Ok(IndexFetch {
            index,
            not_modified: false,
        })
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
        let mut response = self.get(version.url(), None)?;
        check_status(&response, version.url())?;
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

    /// The hosts this client fetches from: the index's and GitHub's.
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

    fn cache_files(&self) -> Option<(PathBuf, PathBuf)> {
        let dir = self.cache_dir.as_ref()?;
        let key = &package::to_hex(&Sha256::digest(self.index_url.as_bytes()))[..16];
        Some((
            dir.join(format!("index-{key}.json")),
            dir.join(format!("index-{key}.etag")),
        ))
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
