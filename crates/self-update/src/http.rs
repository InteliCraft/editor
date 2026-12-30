//! The updater's two kinds of request: a small file read whole, and the
//! AppImage streamed to disk while its size and hash are checked.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};
use ureq::http::Uri;

/// The proxy URL a request to the given URL goes through, `None` for a
/// direct connection: Settings › HTTP Proxy.
pub(crate) type ProxyResolver = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// GitHub answers a release download with a redirect or two.
const MAX_REDIRECTS: u32 = 8;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// A download may take long, but not stand still.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub(crate) struct Http {
    proxy: Option<ProxyResolver>,
}

impl Http {
    pub(crate) fn new(proxy: Option<ProxyResolver>) -> Self {
        Self { proxy }
    }

    /// GETs `url`: HTTPS, or plain HTTP to this machine (a test server).
    /// Redirects are followed, to HTTPS only; what arrives is checked by
    /// signature or hash, wherever it came from.
    fn get(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>> {
        let local = origin(url).is_some_and(|origin| origin.local);
        if !url.starts_with("https://") && !(local && url.starts_with("http://")) {
            bail!("{url} is not an HTTPS address");
        }
        let proxy = match &self.proxy {
            _ if local => None,
            Some(resolver) => match resolver(url) {
                Some(proxy) => Some(
                    ureq::Proxy::new(&proxy)
                        .map_err(|error| anyhow::anyhow!("bad proxy: {error}"))?,
                ),
                None => None,
            },
            None => ureq::Proxy::try_from_env(),
        };
        let config = ureq::Agent::config_builder()
            .https_only(!local)
            .max_redirects(MAX_REDIRECTS)
            .proxy(proxy)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RESPONSE_TIMEOUT))
            .timeout_per_read(Some(READ_TIMEOUT))
            .user_agent(concat!("Intelicraft/", env!("CARGO_PKG_VERSION")))
            .build();
        ureq::Agent::new_with_config(config)
            .get(url)
            .call()
            .map_err(|error| anyhow::anyhow!("{url}: {error}"))
    }

    /// The body of `url`, which must not be longer than `limit`.
    pub(crate) fn small(&self, url: &str, limit: usize) -> Result<Vec<u8>> {
        let mut response = self.get(url)?;
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut body)
            .with_context(|| format!("reading {url}"))?;
        if body.len() > limit {
            bail!("{url} is far too large");
        }
        Ok(body)
    }

    /// Streams `url` to `to`, which must end up `size` bytes long with the
    /// hash `sha256` (lowercase hex). `progress` hears each new percent.
    pub(crate) fn download(
        &self,
        url: &str,
        to: &Path,
        size: u64,
        sha256: &str,
        progress: &mut dyn FnMut(u8),
    ) -> Result<()> {
        let mut response = self.get(url)?;
        let mut reader = response.body_mut().as_reader();
        let mut file =
            fs::File::create(to).with_context(|| format!("creating {}", to.display()))?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let (mut received, mut percent) = (0u64, 0u8);
        progress(0);
        loop {
            let read = reader
                .read(&mut buffer)
                .with_context(|| format!("reading {url}"))?;
            if read == 0 {
                break;
            }
            received += read as u64;
            if received > size {
                bail!("{url} is longer than the {size} bytes announced");
            }
            hash.update(&buffer[..read]);
            file.write_all(&buffer[..read])?;
            let now = (received * 100 / size) as u8;
            if now != percent {
                percent = now;
                progress(percent);
            }
        }
        if received != size {
            bail!("{url} is {received} bytes long, not the {size} announced");
        }
        let actual: String = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if actual != sha256 {
            bail!("{url} is not the file that was signed (sha256 {actual})");
        }
        file.sync_all()?;
        Ok(())
    }
}

/// The scheme and authority of a URL.
pub(crate) struct Origin {
    /// `scheme://authority/`.
    pub(crate) prefix: String,
    /// Whether it is this machine.
    pub(crate) local: bool,
}

pub(crate) fn origin(url: &str) -> Option<Origin> {
    let uri: Uri = url.parse().ok()?;
    let (scheme, authority) = (uri.scheme_str()?, uri.authority()?);
    let host = authority.host().trim_matches(['[', ']']);
    let local = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    Some(Origin {
        prefix: format!("{scheme}://{authority}/"),
        local,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_know_this_machine() {
        let local = origin("http://127.0.0.1:8123/updates/latest.json").unwrap();
        assert_eq!(
            (local.prefix.as_str(), local.local),
            ("http://127.0.0.1:8123/", true)
        );
        assert!(origin("http://localhost/latest.json").unwrap().local);
        assert!(origin("http://[::1]:80/latest.json").unwrap().local);
        let remote = origin("https://github.com/InteliCraft/editor").unwrap();
        assert_eq!(
            (remote.prefix.as_str(), remote.local),
            ("https://github.com/", false)
        );
        assert!(!origin("https://127.0.0.1.example.com/x").unwrap().local);
        assert!(origin("latest.json").is_none());
    }

    #[test]
    fn plain_http_is_only_spoken_to_this_machine() {
        let http = Http::default();
        for url in [
            "http://example.com/latest.json",
            "ftp://localhost/x",
            "file:///etc/passwd",
        ] {
            let error = http.small(url, 10).unwrap_err().to_string();
            assert!(error.ends_with("is not an HTTPS address"), "{error}");
        }
    }
}
