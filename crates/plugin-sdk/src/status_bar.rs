//! Status bar widgets.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::status_bar as host;
pub use crate::bindings::intelicraft::plugin::types::StatusWidget;

/// Builder for a status bar widget.
#[derive(Clone, Debug)]
pub struct Widget {
    record: StatusWidget,
}

impl Widget {
    /// A text widget with an id unique among this plugin's widgets.
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            record: StatusWidget {
                id: id.into(),
                text: text.into(),
                icon: None,
                tooltip: None,
                action_id: None,
            },
        }
    }

    /// Sets the icon key.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.record.icon = Some(icon.into());
        self
    }

    /// Sets the tooltip.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.record.tooltip = Some(tooltip.into());
        self
    }

    /// Runs the action `action_id` when the widget is clicked.
    pub fn on_click(mut self, action_id: impl Into<String>) -> Self {
        self.record.action_id = Some(action_id.into());
        self
    }

    /// The record sent to the host.
    pub fn record(&self) -> &StatusWidget {
        &self.record
    }

    /// Adds the widget to the status bar.
    pub fn register(&self) -> HostResult<()> {
        host::register(&self.record)
    }

    /// Replaces the registered widget with this state.
    pub fn update(&self) -> HostResult<()> {
        host::update(&self.record)
    }
}

/// Removes a widget this plugin registered.
pub fn unregister(id: &str) -> HostResult<()> {
    host::unregister(id)
}
