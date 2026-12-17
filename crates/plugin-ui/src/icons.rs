//! Plugin icon keys to [`IconKey`]s.

use ij_assets::{IconKey, icons};

/// The icon drawn for a key no icon of the set matches.
pub const FALLBACK_ICON: IconKey = icons::nodes::PLUGIN;

/// The icon a plugin names with an expui key such as `general/add`.
///
/// Keys of the classic icon set that the New UI renamed by dropping the
/// `toolWindow` prefix (`toolwindows/toolWindowMessages` is
/// `toolwindows/messages`) resolve to the renamed icon. Anything else
/// unknown draws [`FALLBACK_ICON`].
pub fn resolve_icon(key: &str) -> IconKey {
    lookup_icon(key).unwrap_or(FALLBACK_ICON)
}

/// Like [`resolve_icon`], without the fallback.
pub fn lookup_icon(key: &str) -> Option<IconKey> {
    let key = key.trim().trim_end_matches(".svg");
    IconKey::from_name(key).or_else(|| {
        let (folder, name) = key.rsplit_once('/')?;
        let rest = name.strip_prefix("toolWindow")?;
        let mut chars = rest.chars();
        let first = chars.next()?.to_ascii_lowercase();
        IconKey::from_name(&format!("{folder}/{first}{}", chars.as_str()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_exact_classic_and_unknown_keys() {
        assert_eq!(resolve_icon("general/add"), icons::general::ADD);
        assert_eq!(
            resolve_icon("toolwindows/toolWindowMessages"),
            icons::toolwindows::MESSAGES
        );
        assert_eq!(resolve_icon("no/such-icon"), FALLBACK_ICON);
        assert_eq!(resolve_icon(""), FALLBACK_ICON);
        assert!(lookup_icon("no/such-icon").is_none());
    }
}
