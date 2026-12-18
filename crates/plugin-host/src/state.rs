//! `plugin-state.toml`: what the user decided about each plugin, kept
//! between sessions.
//!
//! ```toml
//! [marketplace]
//! index-url = "https://intelicraft.github.io/plugins/index.json"
//!
//! [plugins.hello]
//! enabled = false
//!
//! [plugins.lang-rust]
//! process = "granted"   # or "denied"; absent until the user answers
//! ```
//!
//! A plugin without an entry is enabled and has not been asked about
//! `process`. The file is rewritten whole on every change.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// File name of the state file in the user's config directory.
pub const STATE_FILE_NAME: &str = "plugin-state.toml";

/// The user's answer to a plugin's request for the `process` capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionGrant {
    /// Allowed.
    Granted,
    /// Refused; the plugin runs without it.
    Denied,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PluginEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process: Option<PermissionGrant>,
}

impl PluginEntry {
    fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.process.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct MarketplaceEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Document {
    #[serde(default, skip_serializing_if = "is_default")]
    marketplace: MarketplaceEntry,
    #[serde(default)]
    plugins: BTreeMap<String, PluginEntry>,
}

fn is_default(entry: &MarketplaceEntry) -> bool {
    entry == &MarketplaceEntry::default()
}

/// The persisted per-plugin decisions. Without a path it lives in memory.
#[derive(Clone, Debug, Default)]
pub(crate) struct PluginStateFile {
    path: Option<PathBuf>,
    document: Document,
}

impl PluginStateFile {
    /// Reads `path`; a missing or unreadable file starts empty (and is
    /// logged when it exists but cannot be parsed).
    pub(crate) fn open(path: Option<PathBuf>) -> Self {
        let document = path
            .as_deref()
            .and_then(|path| match std::fs::read_to_string(path) {
                Ok(text) => match toml::from_str(&text) {
                    Ok(document) => Some(document),
                    Err(error) => {
                        log::warn!("ignoring {}: {error}", path.display());
                        None
                    }
                },
                Err(_) => None,
            })
            .unwrap_or_default();
        Self { path, document }
    }

    /// Whether the user left the plugin enabled; `true` when never asked.
    pub(crate) fn is_enabled(&self, plugin_id: &str) -> bool {
        self.document
            .plugins
            .get(plugin_id)
            .and_then(|entry| entry.enabled)
            .unwrap_or(true)
    }

    pub(crate) fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        // Enabled is the default; only a disabled plugin needs a line.
        self.update(plugin_id, |entry| {
            entry.enabled = (!enabled).then_some(false)
        });
    }

    pub(crate) fn process_grant(&self, plugin_id: &str) -> Option<PermissionGrant> {
        self.document
            .plugins
            .get(plugin_id)
            .and_then(|entry| entry.process)
    }

    pub(crate) fn set_process_grant(&mut self, plugin_id: &str, grant: Option<PermissionGrant>) {
        self.update(plugin_id, |entry| entry.process = grant);
    }

    /// Every plugin whose `process` request was granted.
    pub(crate) fn granted_process(&self) -> impl Iterator<Item = &str> {
        self.document
            .plugins
            .iter()
            .filter(|(_, entry)| entry.process == Some(PermissionGrant::Granted))
            .map(|(id, _)| id.as_str())
    }

    /// Drops everything recorded about a plugin (on uninstall).
    pub(crate) fn forget(&mut self, plugin_id: &str) {
        if self.document.plugins.remove(plugin_id).is_some() {
            self.save();
        }
    }

    pub(crate) fn index_url(&self) -> Option<&str> {
        self.document.marketplace.index_url.as_deref()
    }

    pub(crate) fn set_index_url(&mut self, url: Option<String>) {
        if self.document.marketplace.index_url != url {
            self.document.marketplace.index_url = url;
            self.save();
        }
    }

    fn update(&mut self, plugin_id: &str, change: impl FnOnce(&mut PluginEntry)) {
        let entry = self
            .document
            .plugins
            .entry(plugin_id.to_owned())
            .or_default();
        let before = entry.clone();
        change(entry);
        let changed = *entry != before;
        if entry.is_empty() {
            self.document.plugins.remove(plugin_id);
        }
        if changed {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let result = toml::to_string_pretty(&self.document)
            .map_err(|error| error.to_string())
            .and_then(|text| write_atomically(path, text.as_bytes()));
        if let Err(error) = result {
            log::error!("cannot save {}: {error}", path.display());
        }
    }
}

/// Writes `bytes` to a sibling temporary file and renames it over `path`,
/// so a crash never leaves half a file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = parent.join(format!(".{file_name}.tmp"));
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip_and_empty_entries_vanish() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(STATE_FILE_NAME);
        let mut state = PluginStateFile::open(Some(path.clone()));
        assert!(state.is_enabled("a"));
        assert_eq!(state.process_grant("a"), None);

        state.set_enabled("a", false);
        state.set_process_grant("b", Some(PermissionGrant::Denied));
        state.set_process_grant("c", Some(PermissionGrant::Granted));
        state.set_index_url(Some("http://example.test/index.json".into()));

        let reopened = PluginStateFile::open(Some(path.clone()));
        assert!(!reopened.is_enabled("a"));
        assert_eq!(reopened.process_grant("b"), Some(PermissionGrant::Denied));
        assert_eq!(reopened.granted_process().collect::<Vec<_>>(), ["c"]);
        assert_eq!(reopened.index_url(), Some("http://example.test/index.json"));

        state.set_enabled("a", true);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("[plugins.a]"), "{text}");
    }
}
