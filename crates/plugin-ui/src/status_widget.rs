//! [`PluginStatusWidget`]: a plugin's status bar widget.

use gpui_kit::prelude::*;
use gpui_kit::{Context, ElementId, IntoElement, Render, SharedString, Window};
use ij_ui::StatusBarWidget;
use plugin_host::StatusWidget;

use crate::icons::resolve_icon;

/// The `ElementId` of the widget whose [`StatusWidget::key`] is `key`.
pub fn status_widget_element_id(key: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("plugin-status-{key}")))
}

/// Draws a plugin [`StatusWidget`] as an IntelliJ status bar segment: text,
/// icon and tooltip. A click runs the widget's action with
/// [`actions::run_action`].
pub struct PluginStatusWidget {
    widget: StatusWidget,
}

impl PluginStatusWidget {
    /// A view of `widget`.
    pub fn new(widget: StatusWidget) -> Self {
        Self { widget }
    }

    /// The widget drawn now.
    pub fn widget(&self) -> &StatusWidget {
        &self.widget
    }

    /// Replaces the widget's state.
    pub fn set_widget(&mut self, widget: StatusWidget, cx: &mut Context<Self>) {
        if self.widget != widget {
            self.widget = widget;
            cx.notify();
        }
    }
}

impl Render for PluginStatusWidget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let widget = &self.widget;
        let action = widget.action_id().cloned();
        StatusBarWidget::new(status_widget_element_id(&widget.key()))
            .when(!widget.text().is_empty(), |this| {
                this.text(widget.text().clone())
            })
            .when_some(widget.icon(), |this, icon| this.icon(resolve_icon(icon)))
            .when_some(widget.tooltip().cloned(), StatusBarWidget::tooltip)
            .when_some(action, |this, action| {
                this.on_click(move |_, window, cx| {
                    if !actions::run_action(&action, window, cx) {
                        log::warn!("the status bar widget action `{action}` has no handler");
                    }
                })
            })
    }
}
