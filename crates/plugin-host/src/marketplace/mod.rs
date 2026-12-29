//! The plugin marketplace: the `InteliCraft/plugins` registry's
//! `index.json` and its signature, the HTTP client that fetches them and the
//! release assets, and the [`Marketplace`] entity the Plugins page and the
//! update check drive.

mod client;
mod index;
mod keys;
mod model;
mod signature;

pub use client::{
    IndexFetch, MarketplaceClient, MarketplaceError, ProxySetting, RELEASE_HOSTS, proxy_url_for,
    set_proxy_resolver,
};
pub(crate) use client::{agent_for, is_loopback, resolve_location};
pub use index::{
    DEFAULT_INDEX_URL, INDEX_SCHEMA, IndexError, MarketplaceGrammar, MarketplaceIndex,
    MarketplacePlugin, MarketplaceProvenance, MarketplaceRating, MarketplaceVersion, SearchQuery,
    SortBy,
};
pub use keys::TRUSTED_KEYS;
pub use model::{
    AvailableUpdate, Marketplace, MarketplaceConfig, MarketplaceEvent, Operation,
    UPDATE_CHECK_INTERVAL,
};
pub use signature::{SignatureError, key_id, verify_index};
