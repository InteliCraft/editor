//! Editor events (API 0.2). Subscribe in `activate`; the events arrive in
//! [`Plugin::on_event`](crate::Plugin::on_event).
//!
//! ```ignore
//! plugin_sdk::events::subscribe(&[EditorEventKind::DocumentSaved])?;
//! ```
//!
//! Document events carry the text and need `editor = "read"` in
//! `plugin.toml`; `ActiveEditorChanged` needs nothing.
//! `DocumentChanged` arrives once typing pauses, not per keystroke.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::events as host;
pub use crate::bindings::intelicraft::plugin::types::{
    DocumentSnapshot, EditorEvent, EditorEventKind,
};

/// Starts delivering events of `kinds` to `on_event`.
pub fn subscribe(kinds: &[EditorEventKind]) -> HostResult<()> {
    host::subscribe(kinds)
}

/// Stops delivering events of `kinds`.
pub fn unsubscribe(kinds: &[EditorEventKind]) {
    host::unsubscribe(kinds);
}
