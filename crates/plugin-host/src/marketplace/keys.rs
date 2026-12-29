//! The Ed25519 public keys whose signature on the marketplace index this
//! build trusts.

/// The public keys of the marketplace server at `plugins.intelicraft.dev`:
/// the current one and, while a rotation is under way, the next or the
/// previous one. An index signed by any of them is accepted.
///
/// Empty until the server is deployed: its signing key is made on the server
/// (`intelicraft-marketplace keygen`) and the public half is pinned here in
/// the same change that points
/// [`DEFAULT_INDEX_URL`](super::DEFAULT_INDEX_URL) at it. While the list is
/// empty no index is checked, and none can be shown as verified.
pub const TRUSTED_KEYS: &[[u8; 32]] = &[];
