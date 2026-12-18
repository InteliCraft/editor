//! The Plugins page's seam: the plugin manager and, when the application
//! has one, the marketplace. Register them with [`set_plugin_manager`] and
//! [`set_marketplace`].

use gpui_kit::{App, Entity, Global};
use plugin_host::PluginManager;
use plugin_host::marketplace::Marketplace;

/// What the Plugins page shows and acts on.
#[derive(Clone)]
pub(crate) struct PluginsSlot {
    pub(crate) manager: Entity<PluginManager>,
    pub(crate) marketplace: Option<Entity<Marketplace>>,
}

impl Global for PluginsSlot {}

/// Lists `manager`'s plugins on the Plugins page's Installed tab. Without
/// it, the page shows an empty state.
pub fn set_plugin_manager(manager: Entity<PluginManager>, cx: &mut App) {
    let marketplace = cx
        .try_global::<PluginsSlot>()
        .and_then(|slot| slot.marketplace.clone());
    cx.set_global(PluginsSlot {
        manager,
        marketplace,
    });
}

/// Gives the Plugins page its Marketplace tab, update badges and install
/// actions. Also registers the marketplace's plugin manager.
pub fn set_marketplace(marketplace: Entity<Marketplace>, cx: &mut App) {
    let manager = marketplace.read(cx).manager().clone();
    cx.set_global(PluginsSlot {
        manager,
        marketplace: Some(marketplace),
    });
}

pub(crate) fn slot(cx: &App) -> Option<PluginsSlot> {
    cx.try_global::<PluginsSlot>().cloned()
}

/// How many installed plugins have an update: the badge on Settings ›
/// Plugins and on the Installed tab.
pub fn update_count(cx: &App) -> usize {
    slot(cx)
        .and_then(|slot| slot.marketplace)
        .map_or(0, |marketplace| marketplace.read(cx).updates(cx).len())
}
