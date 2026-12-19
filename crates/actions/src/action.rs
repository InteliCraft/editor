use std::{borrow::Borrow, fmt};

use gpui_kit::SharedString;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Stable identity of an action, for example `"GotoAction"` or `"ReformatCode"`.
///
/// Ids are strings rather than Rust types so that WebAssembly plugins can
/// contribute actions at runtime. The ids of IntelliJ's bundled actions are
/// reused verbatim so its keymaps apply unchanged.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ActionId(SharedString);

impl ActionId {
    /// Creates an id from any string-like value.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self(id.into())
    }

    /// The id as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id as a shared string, cheap to clone.
    pub fn as_shared(&self) -> &SharedString {
        &self.0
    }
}

impl fmt::Debug for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::ops::Deref for ActionId {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for ActionId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

// `SharedString` hashes as its `str`, so lookups by `&str` are consistent.
impl Borrow<str> for ActionId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl From<&'static str> for ActionId {
    fn from(id: &'static str) -> Self {
        Self(SharedString::new_static(id))
    }
}

impl From<String> for ActionId {
    fn from(id: String) -> Self {
        Self(id.into())
    }
}

impl From<SharedString> for ActionId {
    fn from(id: SharedString) -> Self {
        Self(id)
    }
}

/// Describes an action for menus, toolbars and Find Action: its id, text,
/// description, icon and the key contexts it is enabled in.
///
/// The spec is presentation data only. What the action does is registered
/// separately with [`ActionRegistry::on_run`](crate::ActionRegistry::on_run),
/// so the owner of the behavior can differ from the contributor of the spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionSpec {
    id: ActionId,
    text: SharedString,
    description: Option<SharedString>,
    icon: Option<SharedString>,
    contexts: Vec<SharedString>,
}

impl ActionSpec {
    /// Creates a spec with its menu text, for example `"Find Action…"`.
    pub fn new(id: impl Into<ActionId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            description: None,
            icon: None,
            contexts: Vec::new(),
        }
    }

    /// Sets the one-line description shown in tooltips and Find Action.
    pub fn with_description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the icon key, an IntelliJ icon path such as `"general/add"`.
    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Restricts the action to a GPUI key context such as `"Editor"`.
    ///
    /// Call repeatedly to enable it in several contexts. Without any context
    /// the action is enabled everywhere.
    pub fn enabled_in(mut self, context: impl Into<SharedString>) -> Self {
        self.contexts.push(context.into());
        self
    }

    /// The action's stable id.
    pub fn id(&self) -> &ActionId {
        &self.id
    }

    /// The menu text.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// The description, if any.
    pub fn description(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// The icon key, if any.
    pub fn icon(&self) -> Option<&SharedString> {
        self.icon.as_ref()
    }

    /// The key contexts the action is enabled in; empty means everywhere.
    pub fn contexts(&self) -> &[SharedString] {
        &self.contexts
    }

    /// Whether the action is enabled when `context` is in the focused key
    /// context stack.
    pub fn is_enabled_in(&self, context: &str) -> bool {
        self.contexts.is_empty() || self.contexts.iter().any(|c| c == context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_builder_and_readers() {
        let spec = ActionSpec::new("GotoAction", "Find Action…")
            .with_description("Find an action by name")
            .with_icon("actions/find")
            .enabled_in("Editor");
        assert_eq!(spec.id().as_str(), "GotoAction");
        assert_eq!(spec.text(), "Find Action…");
        assert_eq!(
            spec.description().map(|d| d.as_ref()),
            Some("Find an action by name")
        );
        assert_eq!(spec.icon().map(|i| i.as_ref()), Some("actions/find"));
        assert!(spec.is_enabled_in("Editor"));
        assert!(!spec.is_enabled_in("Terminal"));
        assert!(ActionSpec::new("A", "A").is_enabled_in("Anything"));
    }

    #[test]
    fn action_id_serializes_as_plain_string() {
        let id = ActionId::from("ReformatCode");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"ReformatCode\"");
        let back: ActionId = serde_json::from_str("\"ReformatCode\"").unwrap();
        assert_eq!(back, id);
    }
}
