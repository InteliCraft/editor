//! Tool windows with declarative content.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::tool_windows as host;
pub use crate::bindings::intelicraft::plugin::types::{Anchor, ToolWindowSpec};
use crate::ui::Node;

/// Registers a tool window. `icon` is an icon key such as
/// `toolwindows/project`.
pub fn register(
    id: impl Into<String>,
    title: impl Into<String>,
    icon: impl Into<String>,
    anchor: Anchor,
) -> HostResult<()> {
    host::register(&ToolWindowSpec {
        id: id.into(),
        title: title.into(),
        icon: icon.into(),
        anchor,
    })
}

/// Replaces the content of a registered tool window.
pub fn set_content(id: &str, root: Node) -> HostResult<()> {
    host::set_content(id, &root.into_tree())
}

/// Removes a tool window this plugin registered.
pub fn unregister(id: &str) -> HostResult<()> {
    host::unregister(id)
}
