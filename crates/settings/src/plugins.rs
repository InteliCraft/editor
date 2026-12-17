//! The Plugins page's seam: [`PluginCatalog`], implemented for
//! `Entity<PluginManager>`.

use std::rc::Rc;

use gpui_kit::{App, Entity, Global, SharedString, Subscription};
use plugin_host::{PluginManager, PluginStatus};

/// A plugin's state as the Plugins page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginState {
    /// Installed, not running.
    Disabled,
    /// Starting.
    Loading,
    /// Running.
    Active,
    /// Stopped by an error, with the message to show.
    Failed(SharedString),
}

impl PluginState {
    /// Whether the plugin is enabled (running or starting).
    pub fn is_enabled(&self) -> bool {
        matches!(self, Self::Loading | Self::Active)
    }
}

/// One row of the Plugins page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRow {
    id: SharedString,
    name: SharedString,
    version: SharedString,
    description: SharedString,
    state: PluginState,
}

impl PluginRow {
    /// A row for plugin `id`.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        version: impl Into<SharedString>,
        state: PluginState,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            description: SharedString::default(),
            state,
        }
    }

    /// The one-line description.
    pub fn with_description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = description.into();
        self
    }

    /// The plugin id.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The display name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The version.
    pub fn version(&self) -> &SharedString {
        &self.version
    }

    /// The description.
    pub fn description(&self) -> &SharedString {
        &self.description
    }

    /// The lifecycle state.
    pub fn state(&self) -> &PluginState {
        &self.state
    }
}

/// The installed plugins and how to enable or disable them.
pub trait PluginCatalog: 'static {
    /// Every installed plugin.
    fn plugins(&self, cx: &App) -> Vec<PluginRow>;

    /// Starts or stops a plugin. The error is shown next to the plugin.
    fn set_enabled(&self, id: &str, enabled: bool, cx: &mut App) -> Result<(), SharedString>;

    /// Calls `on_change` whenever the list or a state changes.
    fn observe(&self, on_change: Box<dyn Fn(&mut App)>, cx: &mut App) -> Option<Subscription>;
}

impl PluginCatalog for Entity<PluginManager> {
    fn plugins(&self, cx: &App) -> Vec<PluginRow> {
        self.read(cx)
            .plugins()
            .map(|info| {
                let manifest = info.manifest();
                let state = match info.status() {
                    PluginStatus::Disabled => PluginState::Disabled,
                    PluginStatus::Loading => PluginState::Loading,
                    PluginStatus::Active => PluginState::Active,
                    PluginStatus::Failed(message) => PluginState::Failed(message.clone()),
                };
                PluginRow::new(
                    info.id().to_owned(),
                    manifest.name().to_owned(),
                    manifest.version().to_string(),
                    state,
                )
                .with_description(manifest.description().to_owned())
            })
            .collect()
    }

    fn set_enabled(&self, id: &str, enabled: bool, cx: &mut App) -> Result<(), SharedString> {
        self.update(cx, |manager, cx| {
            if enabled {
                manager.enable(id, cx)
            } else {
                manager.disable(id, cx)
            }
        })
        .map_err(|error| error.to_string().into())
    }

    fn observe(&self, on_change: Box<dyn Fn(&mut App)>, cx: &mut App) -> Option<Subscription> {
        Some(cx.observe(self, move |_, cx| on_change(cx)))
    }
}

/// The catalog registered with [`set_plugin_catalog`].
pub(crate) struct CatalogSlot(pub(crate) Rc<dyn PluginCatalog>);

impl Global for CatalogSlot {}

/// Sets the plugins the Plugins page lists. Without one, the page shows an
/// empty state.
pub fn set_plugin_catalog(catalog: Rc<dyn PluginCatalog>, cx: &mut App) {
    cx.set_global(CatalogSlot(catalog));
}

/// Lists `manager`'s plugins on the Plugins page.
pub fn set_plugin_manager(manager: Entity<PluginManager>, cx: &mut App) {
    set_plugin_catalog(Rc::new(manager), cx);
}

pub(crate) fn catalog(cx: &App) -> Option<Rc<dyn PluginCatalog>> {
    cx.try_global::<CatalogSlot>().map(|slot| slot.0.clone())
}
