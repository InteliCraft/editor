//! Menu contributions (API 0.2): put actions of the plugin in the main
//! menu's Tools menu and the editor and Project view context menus. Most
//! plugins use [`Action::menu`](crate::actions::Action::menu) instead.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::menus as host;
pub use crate::bindings::intelicraft::plugin::types::{Menu, MenuAnchor, MenuPlacement};

/// Adds an action this plugin registered to a menu.
pub fn add_action(action_id: &str, placement: MenuPlacement) -> HostResult<()> {
    host::add_action(action_id, &placement)
}

/// Takes an action out of a menu.
pub fn remove_action(action_id: &str, menu: Menu) -> HostResult<()> {
    host::remove_action(action_id, menu)
}
