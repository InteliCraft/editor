//! The Ed25519 public keys whose signature on the marketplace index this
//! build trusts.

/// The public keys of the marketplace server at `plugins.intelicraft.dev`:
/// the current one and, while a rotation is under way, the next or the
/// previous one. An index signed by any of them is accepted.
///
/// The key is made on the server (`intelicraft-marketplace keygen`); only
/// its public half lives here. To rotate, add the new key, ship a release,
/// switch the server to it, then drop the old one.
pub const TRUSTED_KEYS: &[[u8; 32]] = &[
    // Key id 3f618b6af5122324, made 2026-12-29:
    // VYTTM7OxE+jRNJ3clSpsn/sADsBGpdvtv0Y0gG/dT5E=
    [
        0x55, 0x84, 0xd3, 0x33, 0xb3, 0xb1, 0x13, 0xe8, 0xd1, 0x34, 0x9d, 0xdc, 0x95, 0x2a, 0x6c,
        0x9f, 0xfb, 0x00, 0x0e, 0xc0, 0x46, 0xa5, 0xdb, 0xed, 0xbf, 0x46, 0x34, 0x80, 0x6f, 0xdd,
        0x4f, 0x91,
    ],
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marketplace::signature::key_id;

    #[test]
    fn the_production_key_has_its_documented_id() {
        assert_eq!(key_id(&TRUSTED_KEYS[0]), "3f618b6af5122324");
    }
}
