//! Plugin notifications as IntelliJ balloons on gpui-kit's notification
//! layer.

use std::rc::Rc;

use gpui_kit::component::notification::{Notification as Balloon, NotificationType as BalloonType};
use gpui_kit::prelude::*;
use gpui_kit::{App, ElementId, IntoElement, SharedString, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::LinkLabel;
use plugin_host::{Notification, NotificationAction, NotificationKind};

/// Marks the balloons of plugin notifications in the window's notification
/// list (`Notification::id1`).
pub struct PluginBalloon;

/// The `ElementId` of the link running `action_id` in a balloon.
pub fn balloon_action_element_id(action_id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!(
        "plugin-notification-action-{action_id}"
    )))
}

/// Builds the balloon for a plugin notification: title, body, severity and
/// action links that run their action ids. `key` makes it unique in the
/// window's notification list.
///
/// Information balloons hide by themselves; warnings and errors stay until
/// closed or one of their links is used, as IntelliJ's sticky balloons do.
pub fn plugin_balloon(key: SharedString, notification: &Notification, cx: &App) -> Balloon {
    let tokens = *cx.ij_tokens().notification();
    let (kind, background, foreground, border) = match notification.kind() {
        NotificationKind::Information => (
            BalloonType::Info,
            tokens.background(),
            tokens.foreground(),
            tokens.border_color(),
        ),
        NotificationKind::Warning => (
            BalloonType::Warning,
            tokens.background(),
            tokens.foreground(),
            tokens.border_color(),
        ),
        NotificationKind::Error => (
            BalloonType::Error,
            tokens.error_background(),
            tokens.error_foreground(),
            tokens.error_border_color(),
        ),
    };
    let actions: Rc<[NotificationAction]> = notification.actions().into();
    let link = tokens.link_foreground();
    Balloon::new()
        .id1::<PluginBalloon>(key)
        .with_type(kind)
        .when(!notification.title().is_empty(), |this| {
            this.title(notification.title().clone())
        })
        .when(!notification.body().is_empty(), |this| {
            this.message(notification.body().clone())
        })
        .autohide(notification.kind() == NotificationKind::Information)
        .bg(background)
        .text_color(foreground)
        .border_color(border)
        .rounded(ij_px(tokens.corner_radius(), cx))
        .when(!actions.is_empty(), |this| {
            this.content(move |_, _, cx| {
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_x_4()
                    .children(actions.iter().map(|action| {
                        let action_id = action.action_id().clone();
                        LinkLabel::new(
                            balloon_action_element_id(&action_id),
                            action.label().clone(),
                        )
                        .color(link)
                        .on_click(cx.listener(
                            move |balloon, _, window, cx| {
                                balloon.dismiss(window, cx);
                                if !actions::run_action(&action_id, window, cx) {
                                    log::warn!(
                                        "the notification action `{action_id}` has no handler"
                                    );
                                }
                            },
                        ))
                    }))
                    .into_any_element()
            })
        })
}

/// The record of a plugin notification in the Notifications tool window.
pub fn plugin_notification_record(notification: &Notification) -> workspace::Notification {
    let kind = match notification.kind() {
        NotificationKind::Information => workspace::NotificationKind::Information,
        NotificationKind::Warning => workspace::NotificationKind::Warning,
        NotificationKind::Error => workspace::NotificationKind::Error,
    };
    notification.actions().iter().fold(
        workspace::Notification::new(
            kind,
            notification.title().clone(),
            notification.body().clone(),
        ),
        |record, action| record.with_link(action.label().clone(), action.action_id().clone()),
    )
}
