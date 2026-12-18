//! Contributes actions and runs IDE actions.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::actions as host;
pub use crate::bindings::intelicraft::plugin::types::ActionSpec;
use crate::menus::{self, Menu, MenuAnchor, MenuPlacement};

/// Builder for an action contribution.
///
/// ```ignore
/// Action::new("hello.greet", "Hello: Greet")
///     .menu(Menu::ToolsMenu)
///     .register()?;
/// ```
#[derive(Clone, Debug)]
pub struct Action {
    spec: ActionSpec,
    menus: Vec<MenuPlacement>,
}

impl Action {
    /// An action with a globally unique id and its menu text. Prefix the id
    /// with the plugin id, for example `hello-toolwindow.greet`.
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            spec: ActionSpec {
                id: id.into(),
                text: text.into(),
                description: None,
                icon: None,
                contexts: Vec::new(),
            },
            menus: Vec::new(),
        }
    }

    /// Sets the one-line description shown in Find Action.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.spec.description = Some(description.into());
        self
    }

    /// Sets the icon key, for example `general/add`.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.spec.icon = Some(icon.into());
        self
    }

    /// Restricts the action to a key context; call repeatedly for several.
    pub fn enabled_in(mut self, context: impl Into<String>) -> Self {
        self.spec.contexts.push(context.into());
        self
    }

    /// Adds the action to `menu`, after the menu's own items (API 0.2).
    /// Call repeatedly for several menus.
    pub fn menu(self, menu: Menu) -> Self {
        self.menu_at(menu, MenuAnchor::Last)
    }

    /// Adds the action to `menu` at `anchor`, for example
    /// `MenuAnchor::After("SaveFileAsTemplate".into())` (API 0.2).
    pub fn menu_at(mut self, menu: Menu, anchor: MenuAnchor) -> Self {
        self.menus.push(MenuPlacement { menu, anchor });
        self
    }

    /// The record sent to the host.
    pub fn spec(&self) -> &ActionSpec {
        &self.spec
    }

    /// Registers the action, then adds it to the menus it names. The
    /// plugin's `on_action` runs when it is invoked.
    pub fn register(self) -> HostResult<()> {
        host::register(&self.spec)?;
        for placement in &self.menus {
            menus::add_action(&self.spec.id, placement.clone())?;
        }
        Ok(())
    }
}

/// Removes an action this plugin registered.
pub fn unregister(id: &str) -> HostResult<()> {
    host::unregister(id)
}

/// Asks the IDE to run any action by id, later, on the UI thread.
pub fn run(id: &str) {
    host::run(id);
}
