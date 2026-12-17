//! Balloon notifications.

use crate::bindings::intelicraft::plugin::notifications as host;
pub use crate::bindings::intelicraft::plugin::types::{
    Notification as NotificationRecord, NotificationAction, NotificationKind,
};

/// Builder for a balloon notification.
#[derive(Clone, Debug)]
pub struct Notification {
    record: NotificationRecord,
}

impl Notification {
    /// A notification of the given kind.
    pub fn new(kind: NotificationKind, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            record: NotificationRecord {
                kind,
                title: title.into(),
                body: body.into(),
                actions: Vec::new(),
            },
        }
    }

    /// An informational notification.
    pub fn info(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(NotificationKind::Information, title, body)
    }

    /// A warning notification.
    pub fn warning(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(NotificationKind::Warning, title, body)
    }

    /// An error notification.
    pub fn error(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(NotificationKind::Error, title, body)
    }

    /// Adds a link that runs the action `action_id` when activated.
    pub fn action(mut self, label: impl Into<String>, action_id: impl Into<String>) -> Self {
        self.record.actions.push(NotificationAction {
            label: label.into(),
            action_id: action_id.into(),
        });
        self
    }

    /// The record sent to the host.
    pub fn record(&self) -> &NotificationRecord {
        &self.record
    }

    /// Shows the notification.
    pub fn show(self) {
        host::show(&self.record);
    }
}
