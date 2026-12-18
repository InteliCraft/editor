//! Appearance & Behavior › Notifications (`NotificationsConfigurable`):
//! how each registered notification group shows.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use workspace::NotificationDisplayType;

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::sections::NotificationDisplay;
use crate::widgets::comment;

/// The settings value of a workspace display type.
pub fn display_from(display: NotificationDisplayType) -> NotificationDisplay {
    match display {
        NotificationDisplayType::Balloon => NotificationDisplay::Balloon,
        NotificationDisplayType::StickyBalloon => NotificationDisplay::StickyBalloon,
        NotificationDisplayType::ToolWindow => NotificationDisplay::ToolWindow,
        NotificationDisplayType::None => NotificationDisplay::None,
    }
}

/// The workspace display type of a settings value.
pub fn display_to(display: NotificationDisplay) -> NotificationDisplayType {
    match display {
        NotificationDisplay::Balloon => NotificationDisplayType::Balloon,
        NotificationDisplay::StickyBalloon => NotificationDisplayType::StickyBalloon,
        NotificationDisplay::ToolWindow => NotificationDisplayType::ToolWindow,
        NotificationDisplay::None => NotificationDisplayType::None,
    }
}

/// The combo box id of the group `group`.
pub fn display_choice_id(group: &str) -> SharedString {
    element_id("settings-notification", &group.replace(' ', "-"))
}

impl SettingsDialog {
    pub(crate) fn create_notification_choices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let labels: Vec<SharedString> = NotificationDisplay::ALL
            .iter()
            .map(|display| SharedString::from(display.label()))
            .collect();
        for group in workspace::notification_groups(cx) {
            let id = group.id().to_string();
            let current = self
                .pending
                .notifications
                .groups
                .get(&id)
                .copied()
                .unwrap_or_else(|| display_from(group.default_display()));
            let selected = NotificationDisplay::ALL
                .iter()
                .position(|display| *display == current);
            let default = display_from(group.default_display());
            self.choice(
                display_choice_id(&id),
                labels.clone(),
                selected,
                window,
                cx,
                move |settings, index| {
                    let display = NotificationDisplay::ALL[index.min(3)];
                    if display == default {
                        settings.notifications.groups.remove(&id);
                    } else {
                        settings.notifications.groups.insert(id.clone(), display);
                    }
                },
            );
        }
    }

    pub(crate) fn render_notifications(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let groups = workspace::notification_groups(cx);
        let combo = ij_px(tokens.combo_width(), cx) / 1.5;
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(tokens.tree_row_height(), cx))
            .px(ij_px(tokens.label_gap(), cx))
            .font_weight(FontWeight::MEDIUM)
            .border_b_1()
            .border_color(tokens.grid_color())
            .child(div().flex_1().child("Group"))
            .child(div().flex_none().w(combo).child("Popup"));
        let mut table = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(cx.ij_tokens().separator().color())
            .child(header);
        if groups.is_empty() {
            table = table.child(
                div()
                    .p(ij_px(tokens.label_gap(), cx))
                    .text_color(text.info_foreground())
                    .child("No notification groups are registered"),
            );
        }
        for group in &groups {
            let id = display_choice_id(group.id());
            table = table.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .py(ij_px(tokens.small_gap(), cx))
                    .px(ij_px(tokens.label_gap(), cx))
                    .border_b_1()
                    .border_color(tokens.grid_color())
                    .child(div().flex_1().min_w_0().child(group.display_name().clone()))
                    .child(self.combo_box(&id, combo, cx)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(table)
            .child(comment(
                &[
                    "Tool window only: no balloon; the notification waits unread in Notifications.",
                    "No popup: no balloon; the notification is kept, read, in Notifications.",
                ],
                cx,
            ))
            .into_any_element()
    }
}
