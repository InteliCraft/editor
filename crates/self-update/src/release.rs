//! `latest.json`, the signed description of the newest release.
//!
//! ```json
//! {"version": "0.1.1",
//!  "files": {"x86_64": {"url": "https://github.com/InteliCraft/editor/releases/download/v0.1.1/Intelicraft-0.1.1-x86_64.AppImage",
//!                       "sha256": "<hex>", "size": 123}}}
//! ```
//!
//! `latest.json.sig` beside it is the base64 of the Ed25519 signature over
//! the exact bytes of `latest.json`. The file names the download and its
//! hash, so a release nobody with the key signed is never installed,
//! whatever the network or the release page serve.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;

/// Where every download of a release lives.
pub const RELEASES: &str = "https://github.com/InteliCraft/editor/releases/download/";

/// The largest `latest.json` read.
pub(crate) const MAX_MANIFEST: usize = 64 << 10;
/// The largest signature file read: 88 base64 characters and a line end
/// fit many times over.
pub(crate) const MAX_SIGNATURE: usize = 1 << 10;
/// The largest AppImage a manifest may announce.
const MAX_ASSET: u64 = 2 << 30;

/// Why a `latest.json` was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReleaseError {
    /// It is longer than 64 KiB.
    TooLarge,
    /// The signature file is not the base64 of an Ed25519 signature.
    Unsigned,
    /// The signature is not the release key's over these bytes.
    WrongSignature,
    /// It is not the JSON described above; carries what is wrong.
    Malformed(String),
    /// A download outside the releases of Intelicraft; carries the URL.
    ForeignUrl(String),
}

impl fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the release description is far too large"),
            Self::Unsigned => f.write_str("the release description is not signed"),
            Self::WrongSignature => {
                f.write_str("the release description is not signed by the Intelicraft release key")
            }
            Self::Malformed(what) => write!(f, "the release description is malformed: {what}"),
            Self::ForeignUrl(url) => write!(
                f,
                "the release description names a download outside Intelicraft's releases: {url}"
            ),
        }
    }
}

impl std::error::Error for ReleaseError {}

/// The download of a release for one architecture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    url: String,
    sha256: String,
    size: u64,
}

impl Asset {
    /// Where the AppImage is.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Its SHA-256, in lowercase hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Its length in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// A verified `latest.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    version: Version,
    files: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
struct RawRelease {
    version: String,
    files: BTreeMap<String, RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    url: String,
    sha256: String,
    size: u64,
}

impl Release {
    /// Reads `manifest`, the bytes of `latest.json`, after checking that
    /// `signature`, the text of `latest.json.sig`, is `key`'s signature
    /// over them. Every download must start with one of `prefixes`
    /// ([`RELEASES`] for a real release).
    pub fn verified(
        manifest: &[u8],
        signature: &[u8],
        key: &[u8; 32],
        prefixes: &[&str],
    ) -> Result<Self, ReleaseError> {
        if manifest.len() > MAX_MANIFEST {
            return Err(ReleaseError::TooLarge);
        }
        let signature = std::str::from_utf8(signature)
            .ok()
            .and_then(|text| {
                base64::engine::general_purpose::STANDARD
                    .decode(text.trim())
                    .ok()
            })
            .and_then(|bytes| Signature::from_slice(&bytes).ok())
            .ok_or(ReleaseError::Unsigned)?;
        // A pinned key that is not a curve point can sign nothing.
        let key = VerifyingKey::from_bytes(key).map_err(|_| ReleaseError::WrongSignature)?;
        key.verify_strict(manifest, &signature)
            .map_err(|_| ReleaseError::WrongSignature)?;

        let raw: RawRelease = serde_json::from_slice(manifest)
            .map_err(|error| ReleaseError::Malformed(error.to_string()))?;
        let version = Version::parse(&raw.version).map_err(|error| {
            ReleaseError::Malformed(format!("version {:?}: {error}", raw.version))
        })?;
        let mut files = BTreeMap::new();
        for (arch, asset) in raw.files {
            if !is_release_url(&asset.url, prefixes) {
                return Err(ReleaseError::ForeignUrl(asset.url));
            }
            let is_hash = asset.sha256.len() == 64
                && asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit());
            if !is_hash {
                return Err(ReleaseError::Malformed(format!(
                    "the sha256 of {arch} is not 64 hex digits"
                )));
            }
            if asset.size == 0 || asset.size > MAX_ASSET {
                return Err(ReleaseError::Malformed(format!(
                    "the size of {arch} is {}",
                    asset.size
                )));
            }
            let asset = Asset {
                url: asset.url,
                sha256: asset.sha256.to_ascii_lowercase(),
                size: asset.size,
            };
            files.insert(arch, asset);
        }
        Ok(Self { version, files })
    }

    /// The release's version.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The download for `arch` (`std::env::consts::ARCH`), when the release
    /// has one.
    pub fn asset(&self, arch: &str) -> Option<&Asset> {
        self.files.get(arch)
    }
}

/// Whether `url` is a plain path under one of `prefixes`: nothing that
/// could lead elsewhere (`..`, a query, credentials).
fn is_release_url(url: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        url.strip_prefix(prefix).is_some_and(|path| {
            !path.is_empty()
                && !path.contains("..")
                && !path.contains("//")
                && path
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-+/".contains(&byte))
        })
    })
}

/// Whether `release` should replace `running`: it is newer, and a
/// pre-release only when the running version is one too.
pub fn is_update(release: &Version, running: &Version) -> bool {
    release > running && (release.pre.is_empty() || !running.pre.is_empty())
}

/// Whether `version` is a later version than `than`; `false` when either
/// is not a version.
pub(crate) fn is_newer(version: &str, than: &str) -> bool {
    match (Version::parse(version), Version::parse(than)) {
        (Ok(version), Ok(than)) => version > than,
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use ed25519_dalek::{Signer as _, SigningKey};

    use super::*;

    /// What `latest.json.sig` holds for `manifest` signed by `key`.
    pub(crate) fn sign(key: &SigningKey, manifest: &[u8]) -> Vec<u8> {
        let mut text =
            base64::engine::general_purpose::STANDARD.encode(key.sign(manifest).to_bytes());
        text.push('\n');
        text.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::SigningKey;
    use serde_json::json;

    use super::testing::sign;
    use super::*;

    const HASH: &str = "9f86d081884c7d659a2feae0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn manifest(version: &str, url: &str, sha256: &str, size: u64) -> Vec<u8> {
        json!({"version": version, "files": {"x86_64": {"url": url, "sha256": sha256, "size": size}}})
            .to_string()
            .into_bytes()
    }

    fn read(manifest: &[u8]) -> Result<Release, ReleaseError> {
        Release::verified(
            manifest,
            &sign(&key(), manifest),
            &key().verifying_key().to_bytes(),
            &[RELEASES],
        )
    }

    fn url(rest: &str) -> String {
        format!("{RELEASES}{rest}")
    }

    #[test]
    fn a_signed_release_is_read() {
        let asset = url("v0.1.1/Intelicraft-0.1.1-x86_64.AppImage");
        let release = read(&manifest("0.1.1", &asset, &HASH.to_uppercase(), 123)).unwrap();
        assert_eq!(release.version(), &Version::new(0, 1, 1));
        let file = release.asset("x86_64").unwrap();
        assert_eq!(
            (file.url(), file.sha256(), file.size()),
            (&*asset, HASH, 123)
        );
        assert_eq!(release.asset("aarch64"), None);
    }

    #[test]
    fn the_documented_example_parses() {
        // The line the release workflow writes, byte for byte.
        let text = format!(
            r#"{{"version":"0.1.1","files":{{"x86_64":{{"url":"https://github.com/InteliCraft/editor/releases/download/v0.1.1/Intelicraft-0.1.1-x86_64.AppImage","sha256":"{HASH}","size":123}}}}}}"#
        );
        assert!(read(text.as_bytes()).is_ok());
    }

    #[test]
    fn only_the_release_key_over_these_bytes_counts() {
        let bytes = manifest("0.1.1", &url("v0.1.1/a.AppImage"), HASH, 1);
        let trusted = key().verifying_key().to_bytes();
        let verify = |manifest: &[u8], signature: &[u8], key: &[u8; 32]| {
            Release::verified(manifest, signature, key, &[RELEASES])
        };
        assert!(verify(&bytes, &sign(&key(), &bytes), &trusted).is_ok());
        // The raw signature, as openssl writes it before base64, is not it.
        for unsigned in [&b""[..], b"AAAA", b"not base64!", &[0; 64]] {
            assert_eq!(
                verify(&bytes, unsigned, &trusted),
                Err(ReleaseError::Unsigned)
            );
        }
        let stranger = SigningKey::from_bytes(&[9; 32]);
        assert_eq!(
            verify(&bytes, &sign(&stranger, &bytes), &trusted),
            Err(ReleaseError::WrongSignature)
        );
        let mut changed = bytes.clone();
        changed.push(b' ');
        assert_eq!(
            verify(&changed, &sign(&key(), &bytes), &trusted),
            Err(ReleaseError::WrongSignature)
        );
        assert_eq!(
            verify(&bytes, &sign(&key(), &bytes), &[0xff; 32]),
            Err(ReleaseError::WrongSignature)
        );
    }

    #[test]
    fn oversized_malformed_and_foreign_releases_are_refused() {
        let mut large = manifest("0.1.1", &url("v0.1.1/a.AppImage"), HASH, 1);
        large.resize(MAX_MANIFEST + 1, b' ');
        assert_eq!(read(&large), Err(ReleaseError::TooLarge));

        let good = url("v0.1.1/a.AppImage");
        for malformed in [
            b"{}".to_vec(),
            b"not json".to_vec(),
            manifest("next", &good, HASH, 1),
            manifest("0.1", &good, HASH, 1),
            manifest("0.1.1", &good, "abc", 1),
            manifest("0.1.1", &good, &HASH.replace('9', "g"), 1),
            manifest("0.1.1", &good, HASH, 0),
            manifest("0.1.1", &good, HASH, MAX_ASSET + 1),
        ] {
            assert!(
                matches!(read(&malformed), Err(ReleaseError::Malformed(_))),
                "{}",
                String::from_utf8_lossy(&malformed)
            );
        }

        for foreign in [
            "https://example.com/Intelicraft.AppImage".to_owned(),
            "http://github.com/InteliCraft/editor/releases/download/v1/a".to_owned(),
            "https://github.com/Someone/else/releases/download/v1/a".to_owned(),
            "https://github.com/InteliCraft/editor/releases/downloads/v1/a".to_owned(),
            RELEASES.to_owned(),
            url("../../../../Someone/else/releases/download/v1/a"),
            url("v1/a?redirect=https://example.com"),
            url("v1/a#x"),
            url("v1//a"),
            url("v1/a b"),
            format!("{RELEASES}@example.com/a"),
        ] {
            assert_eq!(
                read(&manifest("0.1.1", &foreign, HASH, 1)),
                Err(ReleaseError::ForeignUrl(foreign.clone()))
            );
        }
    }

    #[test]
    fn only_newer_releases_are_updates_and_pre_releases_only_for_pre_releases() {
        let update = |release: &str, running: &str| {
            is_update(
                &Version::parse(release).unwrap(),
                &Version::parse(running).unwrap(),
            )
        };
        assert!(update("0.1.1", "0.1.0"));
        assert!(update("0.10.0", "0.9.9"));
        assert!(!update("0.1.0", "0.1.0"));
        assert!(!update("0.1.0", "0.1.1"));
        // A release candidate is offered to release candidates only.
        assert!(!update("0.2.0-rc.1", "0.1.0"));
        assert!(update("0.2.0-rc.2", "0.2.0-rc.1"));
        assert!(update("0.2.0", "0.2.0-rc.2"));
        assert!(!update("0.2.0-rc.2", "0.2.0"));

        assert!(is_newer("0.10.0", "0.9.9") && !is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("2.0", "1.0.0") && !is_newer("next", "1.0.0"));
    }
}
