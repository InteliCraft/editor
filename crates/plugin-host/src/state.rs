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
//! [[plugins.lang-rust.process]]
//! command = "rust-analyzer"
//! args = ["**"]
//! grant = "granted"          # or "denied"; no entry until the user answers
//!
//! [[plugins.lang-rust.download]]
//! host = "github.com"
//! path = "/rust-lang/rust-analyzer/releases/**"
//! grant = "granted"
//! ```
//!
//! A plugin without an entry is enabled and has not been asked about
//! anything. Before per-rule grants the file held `process = "granted"`;
//! that is read as the same answer to the rule `process = true` stands for
//! (any command). The file is rewritten whole on every change.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    manifest::{DownloadRule, ProcessRule},
    rules::CapabilityRule,
};

/// File name of the state file in the user's config directory.
pub const STATE_FILE_NAME: &str = "plugin-state.toml";

/// The user's answer to one rule a plugin asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionGrant {
    /// Allowed.
    Granted,
    /// Refused; the plugin runs without it.
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ProcessGrant {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    grant: PermissionGrant,
}

impl ProcessGrant {
    fn of(rule: &ProcessRule, grant: PermissionGrant) -> Self {
        Self {
            command: rule.command().to_owned(),
            args: rule.args().to_vec(),
            grant,
        }
    }

    fn is(&self, rule: &ProcessRule) -> bool {
        self.command == rule.command() && self.args == rule.args()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DownloadGrant {
    host: String,
    path: String,
    grant: PermissionGrant,
}

impl DownloadGrant {
    fn is(&self, rule: &DownloadRule) -> bool {
        self.host == rule.host() && self.path == rule.path()
    }
}

/// `process` in a plugin's entry: the per-rule answers, or the single
/// answer older versions saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum ProcessGrants {
    Legacy(PermissionGrant),
    Rules(Vec<ProcessGrant>),
}

impl Default for ProcessGrants {
    fn default() -> Self {
        Self::Rules(Vec::new())
    }
}

impl ProcessGrants {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Rules(rules) if rules.is_empty())
    }

    /// The per-rule form; the old single answer becomes the any-rule's.
    fn rules_mut(&mut self) -> &mut Vec<ProcessGrant> {
        if let Self::Legacy(grant) = *self {
            *self = Self::Rules(vec![ProcessGrant::of(&ProcessRule::any(), grant)]);
        }
        match self {
            Self::Rules(rules) => rules,
            Self::Legacy(_) => unreachable!("converted above"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PluginEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "ProcessGrants::is_empty")]
    process: ProcessGrants,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    download: Vec<DownloadGrant>,
}

impl PluginEntry {
    fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.process.is_empty() && self.download.is_empty()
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
        let mut state = Self { path, document };
        // The single `process` answer of older versions becomes the
        // any-rule's; the file takes the new form on its next save.
        for entry in state.document.plugins.values_mut() {
            entry.process.rules_mut();
        }
        state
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

    /// What the user answered about `rule` of the plugin, if asked.
    pub(crate) fn rule_grant(
        &self,
        plugin_id: &str,
        rule: &CapabilityRule,
    ) -> Option<PermissionGrant> {
        let entry = self.document.plugins.get(plugin_id)?;
        match rule {
            CapabilityRule::Process(rule) => match &entry.process {
                ProcessGrants::Rules(grants) => grants
                    .iter()
                    .find(|grant| grant.is(rule))
                    .map(|grant| grant.grant),
                ProcessGrants::Legacy(grant) => rule.is_any().then_some(*grant),
            },
            CapabilityRule::Download(rule) => entry
                .download
                .iter()
                .find(|grant| grant.is(rule))
                .map(|grant| grant.grant),
        }
    }

    /// Records the answer about `rule`; `None` forgets it, so the user is
    /// asked again.
    pub(crate) fn set_rule_grant(
        &mut self,
        plugin_id: &str,
        rule: &CapabilityRule,
        grant: Option<PermissionGrant>,
    ) {
        self.update(plugin_id, |entry| match rule {
            CapabilityRule::Process(rule) => {
                let grants = entry.process.rules_mut();
                grants.retain(|existing| !existing.is(rule));
                if let Some(grant) = grant {
                    grants.push(ProcessGrant::of(rule, grant));
                }
            }
            CapabilityRule::Download(rule) => {
                entry.download.retain(|existing| !existing.is(rule));
                if let Some(grant) = grant {
                    entry.download.push(DownloadGrant {
                        host: rule.host().to_owned(),
                        path: rule.path().to_owned(),
                        grant,
                    });
                }
            }
        });
    }

    /// Forgets the answers about rules the plugin no longer asks for.
    pub(crate) fn keep_rule_grants(&mut self, plugin_id: &str, rules: &[CapabilityRule]) {
        if !self.document.plugins.contains_key(plugin_id) {
            return;
        }
        self.update(plugin_id, |entry| {
            entry.process.rules_mut().retain(|grant| {
                rules
                    .iter()
                    .any(|rule| matches!(rule, CapabilityRule::Process(rule) if grant.is(rule)))
            });
            entry.download.retain(|grant| {
                rules
                    .iter()
                    .any(|rule| matches!(rule, CapabilityRule::Download(rule) if grant.is(rule)))
            });
        });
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

    fn process(command: &str) -> CapabilityRule {
        CapabilityRule::Process(ProcessRule::new(command, vec!["**".into()]))
    }

    #[test]
    fn defaults_round_trip_and_empty_entries_vanish() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(STATE_FILE_NAME);
        let mut state = PluginStateFile::open(Some(path.clone()));
        let download = CapabilityRule::Download(DownloadRule::new("github.com", "/a/**"));
        assert!(state.is_enabled("a"));
        assert_eq!(state.rule_grant("a", &process("git")), None);

        state.set_enabled("a", false);
        state.set_rule_grant("b", &process("git"), Some(PermissionGrant::Denied));
        state.set_rule_grant("c", &process("git"), Some(PermissionGrant::Granted));
        state.set_rule_grant("c", &download, Some(PermissionGrant::Denied));
        state.set_index_url(Some("http://example.test/index.json".into()));

        let mut reopened = PluginStateFile::open(Some(path.clone()));
        assert!(!reopened.is_enabled("a"));
        assert_eq!(
            reopened.rule_grant("b", &process("git")),
            Some(PermissionGrant::Denied)
        );
        assert_eq!(
            reopened.rule_grant("c", &process("git")),
            Some(PermissionGrant::Granted)
        );
        assert_eq!(
            reopened.rule_grant("c", &download),
            Some(PermissionGrant::Denied)
        );
        // Another rule of the same plugin was never answered.
        assert_eq!(reopened.rule_grant("c", &process("cargo")), None);
        assert_eq!(reopened.index_url(), Some("http://example.test/index.json"));

        // Rules the plugin dropped are forgotten.
        reopened.keep_rule_grants("c", std::slice::from_ref(&download));
        assert_eq!(reopened.rule_grant("c", &process("git")), None);
        assert_eq!(
            reopened.rule_grant("c", &download),
            Some(PermissionGrant::Denied)
        );

        state.set_enabled("a", true);
        state.set_rule_grant("b", &process("git"), None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("[plugins.a]"), "{text}");
        assert!(!text.contains("plugins.b"), "{text}");
    }

    #[test]
    fn the_old_process_answer_becomes_the_any_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(STATE_FILE_NAME);
        std::fs::write(
            &path,
            "[plugins.old]\nprocess = \"granted\"\n\n[plugins.refused]\nenabled = false\nprocess = \"denied\"\n",
        )
        .unwrap();
        let mut state = PluginStateFile::open(Some(path.clone()));
        let any = CapabilityRule::Process(ProcessRule::any());
        assert_eq!(
            state.rule_grant("old", &any),
            Some(PermissionGrant::Granted)
        );
        assert_eq!(
            state.rule_grant("refused", &any),
            Some(PermissionGrant::Denied)
        );
        assert!(!state.is_enabled("refused"));
        // A narrower rule was never answered.
        assert_eq!(state.rule_grant("old", &process("git")), None);

        // The next save writes the per-rule form.
        state.set_rule_grant("old", &process("git"), Some(PermissionGrant::Granted));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[[plugins.old.process]]"), "{text}");
        assert!(text.contains("[[plugins.refused.process]]"), "{text}");
        assert!(!text.contains("process = \"granted\""), "{text}");
        let reopened = PluginStateFile::open(Some(path));
        assert_eq!(
            reopened.rule_grant("old", &any),
            Some(PermissionGrant::Granted)
        );
        assert_eq!(
            reopened.rule_grant("refused", &any),
            Some(PermissionGrant::Denied)
        );
    }
}
