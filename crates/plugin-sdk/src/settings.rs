//! Plugin-scoped persistent settings. Values are JSON text.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::settings as host;

/// The JSON value stored under `key`.
pub fn get(key: &str) -> Option<String> {
    host::get(key)
}

/// Stores a JSON value under `key`.
pub fn set(key: &str, json: &str) -> HostResult<()> {
    host::set(key, json)
}

/// Removes `key`.
pub fn remove(key: &str) {
    host::remove(key);
}

/// Every key that has a value, sorted.
pub fn keys() -> Vec<String> {
    host::keys()
}
