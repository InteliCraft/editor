//! Plugin-scoped key/value settings, shared between the plugin's thread and
//! the UI thread.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use serde_json::Value;

/// One plugin's settings: JSON values by key, optionally persisted to a JSON
/// file after every change.
#[derive(Debug, Default)]
pub(crate) struct SettingsStore {
    path: Option<PathBuf>,
    values: Mutex<BTreeMap<String, Value>>,
}

impl SettingsStore {
    /// Loads `path` if given and present. A missing or corrupt file starts
    /// empty; the corrupt case is logged.
    pub fn open(path: Option<PathBuf>) -> Self {
        let values = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| {
                serde_json::from_str(&text).unwrap_or_else(|error| {
                    log::warn!("ignoring corrupt plugin settings {path:?}: {error}");
                    BTreeMap::new()
                })
            })
            .unwrap_or_default();
        Self {
            path,
            values: Mutex::new(values),
        }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.lock().get(key).cloned()
    }

    pub fn keys(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Returns whether the stored value changed.
    pub fn set(&self, key: &str, value: Value) -> bool {
        let mut values = self.lock();
        if values.get(key) == Some(&value) {
            return false;
        }
        values.insert(key.to_owned(), value);
        self.save(&values);
        true
    }

    /// Returns whether a value was removed.
    pub fn remove(&self, key: &str) -> bool {
        let mut values = self.lock();
        let removed = values.remove(key).is_some();
        if removed {
            self.save(&values);
        }
        removed
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Value>> {
        // The map is valid after every operation, so a poisoned lock is safe
        // to keep using.
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, values: &BTreeMap<String, Value>) {
        let Some(path) = &self.path else { return };
        let result = (|| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let text = serde_json::to_string_pretty(values).map_err(std::io::Error::other)?;
            std::fs::write(path, text)
        })();
        if let Err(error) = result {
            log::warn!("cannot save plugin settings {path:?}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stores_and_reports_changes() {
        let store = SettingsStore::open(None);
        assert!(store.set("b", json!(1)));
        assert!(!store.set("b", json!(1)));
        assert!(store.set("a", json!({"x": true})));
        assert_eq!(store.keys(), ["a", "b"]);
        assert_eq!(store.get("b"), Some(json!(1)));
        assert!(store.remove("b"));
        assert!(!store.remove("b"));
        assert_eq!(store.get("b"), None);
    }

    #[test]
    fn persists_to_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/hello.json");
        SettingsStore::open(Some(path.clone())).set("greeting", json!("hi"));
        assert_eq!(
            SettingsStore::open(Some(path.clone())).get("greeting"),
            Some(json!("hi"))
        );

        std::fs::write(&path, "not json").unwrap();
        assert!(SettingsStore::open(Some(path)).keys().is_empty());
    }
}
