//! The index's detached signature, `index.json.sig`.
//!
//! One line, `ed25519 <key-id> <base64 signature>`: an Ed25519 signature
//! over the exact bytes of `index.json`. `<key-id>` is the first 16 hex
//! digits of the SHA-256 of the 32-byte public key, so a client that trusts
//! several keys (a rotation) knows which one signed. The format is
//! documented in `docs/marketplace-api.md`.

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::package::to_hex;

/// The algorithm name a signature line starts with.
const ALGORITHM: &str = "ed25519";
/// The hex digits of a key id.
const KEY_ID_LENGTH: usize = 16;

/// Why an index's signature was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignatureError {
    /// The repository publishes no signature next to its index.
    Missing,
    /// The signature file is not `ed25519 <key-id> <base64>`.
    Malformed,
    /// The index is signed with a key this build does not trust; carries
    /// its key id.
    UnknownKey(String),
    /// The signature does not match the index.
    Invalid,
}

impl std::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => {
                f.write_str("the plugin repository's index is not signed; refusing to use it")
            }
            Self::Malformed => f.write_str(
                "the signature of the plugin repository's index is malformed; refusing to use \
                 the index",
            ),
            Self::UnknownKey(key_id) => write!(
                f,
                "the plugin repository's index is signed with a key ({key_id}) this version of \
                 Intelicraft does not trust; update Intelicraft to browse it"
            ),
            Self::Invalid => f.write_str(
                "the signature of the plugin repository's index does not match it; refusing to \
                 use the index",
            ),
        }
    }
}

impl std::error::Error for SignatureError {}

/// The id a signature names `public_key` by: the first 16 hex digits of
/// its SHA-256.
pub fn key_id(public_key: &[u8; 32]) -> String {
    let mut id = to_hex(&Sha256::digest(public_key));
    id.truncate(KEY_ID_LENGTH);
    id
}

/// Checks that `signature`, the text of `index.json.sig`, is a signature
/// over `index` by one of `trusted`.
pub fn verify_index(
    index: &[u8],
    signature: &str,
    trusted: &[[u8; 32]],
) -> Result<(), SignatureError> {
    let mut parts = signature.split_ascii_whitespace();
    let (Some(algorithm), Some(signed_by), Some(encoded), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(SignatureError::Malformed);
    };
    if algorithm != ALGORITHM {
        return Err(SignatureError::Malformed);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| SignatureError::Malformed)?;
    let signature = Signature::from_slice(&bytes).map_err(|_| SignatureError::Malformed)?;
    let key = trusted
        .iter()
        .find(|key| key_id(key).eq_ignore_ascii_case(signed_by))
        .ok_or_else(|| SignatureError::UnknownKey(signed_by.to_owned()))?;
    // A pinned key that is not a curve point can sign nothing.
    let key = VerifyingKey::from_bytes(key).map_err(|_| SignatureError::Invalid)?;
    key.verify_strict(index, &signature)
        .map_err(|_| SignatureError::Invalid)
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer as _, SigningKey};

    use super::*;

    fn signed(key: &SigningKey, index: &[u8]) -> String {
        format!(
            "ed25519 {} {}\n",
            key_id(&key.verifying_key().to_bytes()),
            base64::engine::general_purpose::STANDARD.encode(key.sign(index).to_bytes())
        )
    }

    #[test]
    fn a_signature_by_a_trusted_key_verifies() {
        let old = SigningKey::from_bytes(&[1; 32]);
        let new = SigningKey::from_bytes(&[2; 32]);
        // Both keys of a rotation are trusted.
        let trusted = [
            old.verifying_key().to_bytes(),
            new.verifying_key().to_bytes(),
        ];
        let index = br#"{"schema": 2, "plugins": []}"#;
        assert_eq!(verify_index(index, &signed(&old, index), &trusted), Ok(()));
        assert_eq!(verify_index(index, &signed(&new, index), &trusted), Ok(()));
        assert_eq!(key_id(&trusted[0]).len(), 16);
    }

    #[test]
    fn other_bytes_other_keys_and_other_formats_are_refused() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let stranger = SigningKey::from_bytes(&[9; 32]);
        let trusted = [key.verifying_key().to_bytes()];
        let index = b"{}";
        let line = signed(&key, index);
        assert_eq!(
            verify_index(b"{} ", &line, &trusted),
            Err(SignatureError::Invalid)
        );
        assert_eq!(
            verify_index(index, &signed(&stranger, index), &trusted),
            Err(SignatureError::UnknownKey(key_id(
                &stranger.verifying_key().to_bytes()
            )))
        );
        // A stranger's signature under a trusted key's id.
        let forged = signed(&stranger, index).replace(
            &key_id(&stranger.verifying_key().to_bytes()),
            &key_id(&trusted[0]),
        );
        assert_eq!(
            verify_index(index, &forged, &trusted),
            Err(SignatureError::Invalid)
        );
        for malformed in [
            "",
            "ed25519",
            "rsa 0123456789abcdef AAAA",
            "ed25519 0123456789abcdef not-base64!",
            "ed25519 0123456789abcdef AAAA",
            &format!("{} trailing", line.trim_end()),
        ] {
            assert_eq!(
                verify_index(index, malformed, &trusted),
                Err(SignatureError::Malformed),
                "{malformed:?}"
            );
        }
        assert_eq!(
            verify_index(index, &line, &[]),
            Err(SignatureError::UnknownKey(key_id(&trusted[0])))
        );
    }
}
