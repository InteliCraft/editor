//! Notifications: the balloon history of one project window
//! ([`NotificationCenter`]), the Notifications tool window that shows it
//! ([`NotificationsView`], IntelliJ's `NotificationsToolWindowFactory` and
//! `NotificationsPanel`), and [`notify`], which records a notification and
//! shows its balloon.
//!
//! The Workspace owns the center. While it holds unread notifications the
//! Notifications stripe button carries IntelliJ's badge dot
//! (`IdeNotificationArea.getActionCenterNotificationIcon`); opening the tool
//! window reads them.

use std::rc::Rc;

use actions::ActionId;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::{Notification as Balloon, NotificationType};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, Render,
    SharedString, Window, div,
};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::LinkLabel;

use crate::Workspace;
use crate::tool_window::{ToolWindowAnchor, ToolWindowDescriptor};

/// The id of the Notifications tool window (`NotificationsToolWindowFactory.ID`).
pub const NOTIFICATIONS_TOOL_WINDOW: &str = "Notifications";

/// How serious a notification is (`NotificationType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotificationKind {
    Information,
    Warning,
    Error,
}

impl NotificationKind {
    /// The icon of an item in the tool window (`NotificationsUtil.getIcon`:
    /// the New UI's status icons).
    fn icon(self) -> IconKey {
        match self {
            Self::Information => icons::status::INFO,
            Self::Warning => icons::status::WARNING,
            Self::Error => icons::status::ERROR,
        }
    }
}

/// How a notification group's notifications show
/// (`NotificationDisplayType`), set in Settings › Notifications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NotificationDisplayType {
    /// A balloon that hides by itself.
    #[default]
    Balloon,
    /// A balloon that stays until closed.
    StickyBalloon,
    /// No balloon: an unread entry in the Notifications tool window.
    ToolWindow,
    /// No balloon: a read entry in the Notifications tool window.
    None,
}

/// A registered notification group (`NotificationGroup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationGroup {
    id: SharedString,
    display_name: SharedString,
    default_display: NotificationDisplayType,
}

impl NotificationGroup {
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    pub fn display_name(&self) -> &SharedString {
        &self.display_name
    }

    /// The type the group shows with unless Settings says otherwise.
    pub fn default_display(&self) -> NotificationDisplayType {
        self.default_display
    }
}

/// The registered groups and the display types Settings chose.
#[derive(Default)]
struct NotificationGroups {
    groups: Vec<NotificationGroup>,
    overrides: std::collections::HashMap<SharedString, NotificationDisplayType>,
}

impl gpui_kit::Global for NotificationGroups {}

/// Registers a notification group, as a `<notificationGroup>` extension
/// does; registering an id again replaces its name.
pub fn register_notification_group(
    id: impl Into<SharedString>,
    display_name: impl Into<SharedString>,
    default_display: NotificationDisplayType,
    cx: &mut App,
) {
    let group = NotificationGroup {
        id: id.into(),
        display_name: display_name.into(),
        default_display,
    };
    let groups = &mut cx.default_global::<NotificationGroups>().groups;
    match groups.iter_mut().find(|existing| existing.id == group.id) {
        Some(existing) => *existing = group,
        None => groups.push(group),
    }
}

/// Every registered group, sorted by name.
pub fn notification_groups(cx: &App) -> Vec<NotificationGroup> {
    let mut groups = cx
        .try_global::<NotificationGroups>()
        .map(|registry| registry.groups.clone())
        .unwrap_or_default();
    groups.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    groups
}

/// Sets the display types Settings chose, replacing the earlier ones;
/// groups not named show with their default.
pub fn set_notification_display_types(
    types: impl IntoIterator<Item = (SharedString, NotificationDisplayType)>,
    cx: &mut App,
) {
    cx.default_global::<NotificationGroups>().overrides = types.into_iter().collect();
}

/// How notifications of `group` show: the type Settings chose, else none
/// (the notification's own stickiness decides).
fn display_override(group: Option<&SharedString>, cx: &App) -> Option<NotificationDisplayType> {
    let group = group?;
    cx.try_global::<NotificationGroups>()?
        .overrides
        .get(group)
        .copied()
}

/// A link under a notification that runs an action id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationLink {
    label: SharedString,
    action: ActionId,
}

impl NotificationLink {
    pub fn new(label: impl Into<SharedString>, action: impl Into<ActionId>) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
        }
    }

    pub fn label(&self) -> &SharedString {
        &self.label
    }

    pub fn action(&self) -> &ActionId {
        &self.action
    }
}

/// The id of a recorded notification, unique in its center.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NotificationId(u64);

/// One notification: what its balloon said, and when.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    kind: NotificationKind,
    title: SharedString,
    content: SharedString,
    links: Vec<NotificationLink>,
    /// Seconds since the epoch; set when the center records it.
    timestamp: Option<i64>,
    /// Whether the balloon hides by itself. Errors and warnings stay, as
    /// IntelliJ's sticky balloons do.
    sticky: Option<bool>,
    /// The notification group, whose display type Settings sets.
    group: Option<SharedString>,
}

impl Notification {
    pub fn new(
        kind: NotificationKind,
        title: impl Into<SharedString>,
        content: impl Into<SharedString>,
    ) -> Self {
        Self {
            kind,
            title: title.into(),
            content: content.into(),
            links: Vec::new(),
            timestamp: None,
            sticky: None,
            group: None,
        }
    }

    /// Puts it in the notification group `group` (see
    /// [`register_notification_group`]).
    pub fn with_group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Its notification group.
    pub fn group(&self) -> Option<&SharedString> {
        self.group.as_ref()
    }

    pub fn info(title: impl Into<SharedString>, content: impl Into<SharedString>) -> Self {
        Self::new(NotificationKind::Information, title, content)
    }

    pub fn warning(title: impl Into<SharedString>, content: impl Into<SharedString>) -> Self {
        Self::new(NotificationKind::Warning, title, content)
    }

    pub fn error(title: impl Into<SharedString>, content: impl Into<SharedString>) -> Self {
        Self::new(NotificationKind::Error, title, content)
    }

    /// Adds a link that runs `action`.
    pub fn with_link(
        mut self,
        label: impl Into<SharedString>,
        action: impl Into<ActionId>,
    ) -> Self {
        self.links.push(NotificationLink::new(label, action));
        self
    }

    /// Records it at `timestamp` (seconds since the epoch) instead of now.
    pub fn with_timestamp(mut self, timestamp: i64) -> Self {
        self.timestamp = Some(timestamp);
        self
    }

    /// Whether the balloon stays until closed. Default: errors and
    /// warnings do.
    pub fn sticky(mut self, sticky: bool) -> Self {
        self.sticky = Some(sticky);
        self
    }

    pub fn kind(&self) -> NotificationKind {
        self.kind
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    pub fn content(&self) -> &SharedString {
        &self.content
    }

    pub fn links(&self) -> &[NotificationLink] {
        &self.links
    }

    /// When it was recorded, in seconds since the epoch.
    pub fn timestamp(&self) -> i64 {
        self.timestamp.unwrap_or_default()
    }

    fn is_sticky(&self) -> bool {
        self.sticky
            .unwrap_or(self.kind != NotificationKind::Information)
    }

    /// The balloon IntelliJ shows for it: title, content, the severity's
    /// colors and its links. `key` makes it unique in the window's list.
    pub fn balloon(&self, key: impl Into<SharedString>, cx: &App) -> Balloon {
        struct IdeBalloon;
        let tokens = *cx.ij_tokens().notification();
        let (kind, background, foreground, border) = match self.kind {
            NotificationKind::Information => (
                NotificationType::Info,
                tokens.background(),
                tokens.foreground(),
                tokens.border_color(),
            ),
            NotificationKind::Warning => (
                NotificationType::Warning,
                tokens.background(),
                tokens.foreground(),
                tokens.border_color(),
            ),
            NotificationKind::Error => (
                NotificationType::Error,
                tokens.error_background(),
                tokens.error_foreground(),
                tokens.error_border_color(),
            ),
        };
        let links: Rc<[NotificationLink]> = self.links.clone().into();
        let link_color = tokens.link_foreground();
        Balloon::new()
            .id1::<IdeBalloon>(key.into())
            .with_type(kind)
            .when(!self.title.is_empty(), |this| {
                this.title(self.title.clone())
            })
            .when(!self.content.is_empty(), |this| {
                this.message(self.content.clone())
            })
            .autohide(!self.is_sticky())
            .bg(background)
            .text_color(foreground)
            .border_color(border)
            .rounded(ij_px(tokens.corner_radius(), cx))
            .when(!links.is_empty(), |this| {
                this.content(move |_, _, cx| {
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_x_4()
                        .children(links.iter().map(|link| {
                            let action = link.action.clone();
                            LinkLabel::new(link_element_id("balloon", link), link.label.clone())
                                .color(link_color)
                                .on_click(cx.listener(move |balloon, _, window, cx| {
                                    balloon.dismiss(window, cx);
                                    actions::run_action(action.as_str(), window, cx);
                                }))
                        }))
                        .into_any_element()
                })
            })
    }
}

fn link_element_id(prefix: &str, link: &NotificationLink) -> ElementId {
    ElementId::from(SharedString::from(format!(
        "{prefix}-link-{}",
        link.action.as_str()
    )))
}

/// A recorded notification and its state in the tool window.
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationEntry {
    id: NotificationId,
    notification: Notification,
    /// Seen: the tool window was opened since it arrived.
    read: bool,
    /// Drawn highlighted (`NotificationComponent.NEW_COLOR`) until the tool
    /// window that showed it unread is closed.
    fresh: bool,
}

impl NotificationEntry {
    pub fn id(&self) -> NotificationId {
        self.id
    }

    pub fn notification(&self) -> &Notification {
        &self.notification
    }

    pub fn is_read(&self) -> bool {
        self.read
    }

    /// Whether the tool window highlights it as new.
    pub fn is_fresh(&self) -> bool {
        self.fresh
    }
}

/// What a [`NotificationCenter`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationCenterEvent {
    Added(NotificationId),
    Changed,
}

/// The notifications of one project window, newest first
/// (`ApplicationNotificationsModel`'s project list).
#[derive(Default)]
pub struct NotificationCenter {
    entries: Vec<NotificationEntry>,
    next_id: u64,
    panel_visible: bool,
}

impl EventEmitter<NotificationCenterEvent> for NotificationCenter {}

impl NotificationCenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `notification`, stamped now unless it has a timestamp. It
    /// is unread unless the tool window is open.
    pub fn add(
        &mut self,
        mut notification: Notification,
        cx: &mut Context<Self>,
    ) -> NotificationId {
        if notification.timestamp.is_none() {
            notification.timestamp = Some(jiff::Timestamp::now().as_second());
        }
        let id = NotificationId(self.next_id);
        self.next_id += 1;
        self.entries.insert(
            0,
            NotificationEntry {
                id,
                notification,
                read: self.panel_visible,
                fresh: true,
            },
        );
        cx.emit(NotificationCenterEvent::Added(id));
        cx.notify();
        id
    }

    /// Every notification, newest first.
    pub fn entries(&self) -> &[NotificationEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn unread_count(&self) -> usize {
        self.entries.iter().filter(|entry| !entry.read).count()
    }

    /// The most serious kind among the unread notifications: what the
    /// stripe badge shows (an error dot, else the information dot).
    pub fn unread_kind(&self) -> Option<NotificationKind> {
        self.entries
            .iter()
            .filter(|entry| !entry.read)
            .map(|entry| entry.notification.kind)
            .max()
    }

    /// Marks one notification read.
    pub fn mark_read(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == id && !entry.read)
        {
            entry.read = true;
            cx.emit(NotificationCenterEvent::Changed);
            cx.notify();
        }
    }

    /// Marks every notification read (`markAllRead`).
    pub fn mark_all_read(&mut self, cx: &mut Context<Self>) {
        if self.entries.iter().all(|entry| entry.read) {
            return;
        }
        for entry in &mut self.entries {
            entry.read = true;
        }
        cx.emit(NotificationCenterEvent::Changed);
        cx.notify();
    }

    /// Follows the tool window: opening it reads every notification (which
    /// stay highlighted while it is open); closing it ends the highlight.
    pub fn set_panel_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.panel_visible == visible {
            return;
        }
        self.panel_visible = visible;
        if visible {
            self.mark_all_read(cx);
        } else {
            for entry in &mut self.entries {
                entry.fresh = false;
            }
            cx.notify();
        }
    }

    /// Removes one notification (its close button).
    pub fn remove(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        if self.entries.len() != before {
            cx.emit(NotificationCenterEvent::Changed);
            cx.notify();
        }
    }

    /// Clear all: forgets every notification (`ClearAllNotificationsAction`).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        self.entries.clear();
        cx.emit(NotificationCenterEvent::Changed);
        cx.notify();
    }
}

/// Records `notification` in the Notifications tool window of `window`'s
/// workspace, and shows its balloon.
///
/// The group's display type from Settings decides: "Tool window only" and
/// "No popup" show no balloon (the latter records it as read), "Balloon"
/// and "Sticky balloon" set whether it hides by itself.
pub fn notify(window: &mut Window, notification: Notification, cx: &mut App) {
    let display = display_override(notification.group.as_ref(), cx);
    let key = record(window, &notification, display, cx);
    let notification = match display {
        Some(NotificationDisplayType::Balloon) => notification.sticky(false),
        Some(NotificationDisplayType::StickyBalloon) => notification.sticky(true),
        Some(NotificationDisplayType::ToolWindow | NotificationDisplayType::None) => return,
        None => notification,
    };
    let balloon = notification.balloon(key, cx);
    window.push_notification(balloon, cx);
}

/// [`notify`] with a balloon the caller built: records `notification` and
/// shows `balloon`.
pub fn notify_with_balloon(
    window: &mut Window,
    notification: Notification,
    balloon: Balloon,
    cx: &mut App,
) {
    let display = display_override(notification.group.as_ref(), cx);
    record(window, &notification, display, cx);
    let balloon = match display {
        Some(NotificationDisplayType::Balloon) => balloon.autohide(true),
        Some(NotificationDisplayType::StickyBalloon) => balloon.autohide(false),
        Some(NotificationDisplayType::ToolWindow | NotificationDisplayType::None) => return,
        None => balloon,
    };
    window.push_notification(balloon, cx);
}

/// Records `notification` in the window's center, if the window has a
/// workspace; returns a key unique among its balloons.
fn record(
    window: &Window,
    notification: &Notification,
    display: Option<NotificationDisplayType>,
    cx: &mut App,
) -> SharedString {
    struct Unrecorded(u64);
    impl gpui_kit::Global for Unrecorded {}
    match Workspace::for_window(window, cx) {
        Some(workspace) => {
            let center = workspace.read(cx).notifications().clone();
            let id = center.update(cx, |center, cx| {
                let id = center.add(notification.clone(), cx);
                if display == Some(NotificationDisplayType::None) {
                    center.mark_read(id, cx);
                }
                id
            });
            format!("notification-{}", id.0).into()
        }
        None => {
            let next = cx.try_global::<Unrecorded>().map_or(0, |n| n.0 + 1);
            cx.set_global(Unrecorded(next));
            format!("balloon-{next}").into()
        }
    }
}

/// The color of the badge dot for `kind`.
pub(crate) fn badge_color(kind: NotificationKind, cx: &App) -> Hsla {
    let tokens = cx.ij_tokens().notification();
    match kind {
        NotificationKind::Error => tokens.badge_error().into(),
        _ => tokens.badge_info().into(),
    }
}

/// The time of day, as IntelliJ's short time format: `14:05`, or `2:05 PM`
/// in the US.
fn format_time(hour: i8, minute: i8, us: bool) -> String {
    if !us {
        return format!("{hour:02}:{minute:02}");
    }
    let (hour12, meridiem) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!("{hour12}:{minute:02}\u{202F}{meridiem}")
}

/// When a notification arrived, as the tool window shows it
/// (`DateFormatUtil.formatPrettyDateTime`, then
/// `NotificationGroupComponent.formatPrettyDateTime` once it is older):
/// "Moments ago", "5 minutes ago" within the hour, the time today,
/// "Yesterday", else the date.
pub fn format_timestamp(time: i64, now: i64, zone: &jiff::tz::TimeZone, us: bool) -> String {
    let delta = now - time;
    if (0..=3660).contains(&delta) {
        let minutes = ((delta as f64) / 60.).round() as i64;
        return match minutes {
            0 => "Moments ago".to_owned(),
            1 => "A minute ago".to_owned(),
            60.. => "1 hour ago".to_owned(),
            n => format!("{n} minutes ago"),
        };
    }
    let Ok(at) = jiff::Timestamp::from_second(time) else {
        return String::new();
    };
    let Ok(today) = jiff::Timestamp::from_second(now) else {
        return String::new();
    };
    let at = at.to_zoned(zone.clone());
    let today = today.to_zoned(zone.clone()).date();
    let date = at.date();
    if date == today {
        return format_time(at.hour(), at.minute(), us);
    }
    if today.yesterday().ok() == Some(date) {
        return "Yesterday".to_owned();
    }
    if us {
        format!("{}/{}/{:02}", date.month(), date.day(), date.year() % 100)
    } else {
        format!("{:02}/{:02}/{}", date.day(), date.month(), date.year())
    }
}

/// Whether the system formats times the US way (`LC_ALL`, `LC_TIME`, then
/// `LANG`).
fn us_locale() -> bool {
    ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .is_some_and(|locale| locale.starts_with("en_US") || locale == "C" || locale == "POSIX")
}

/// The Notifications tool window's content: the "Timeline" group with its
/// "Clear all" link, newest first; unread items highlighted; each item's
/// icon, title, content, action links and time, with a close button on
/// hover. Empty, it shows IntelliJ's two-line hint.
pub struct NotificationsView {
    center: gpui_kit::Entity<NotificationCenter>,
    focus: FocusHandle,
    /// The current time, for tests and snapshots; `None` reads the clock.
    now: Option<i64>,
    _observe: gpui_kit::Subscription,
}

impl NotificationsView {
    pub fn new(center: gpui_kit::Entity<NotificationCenter>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&center, |_, _, cx| cx.notify());
        Self {
            center,
            focus: cx.focus_handle(),
            now: None,
            _observe: observe,
        }
    }

    /// Freezes the clock the timestamps are relative to.
    pub fn set_now(&mut self, now: i64, cx: &mut Context<Self>) {
        self.now = Some(now);
        cx.notify();
    }

    /// The Notifications tool window of `workspace`, on the right stripe.
    pub fn tool_window(workspace: &gpui_kit::Entity<Workspace>, cx: &App) -> ToolWindowDescriptor {
        let center = workspace.read(cx).notifications().clone();
        ToolWindowDescriptor::new(
            NOTIFICATIONS_TOOL_WINDOW,
            "Notifications",
            icons::toolwindows::NOTIFICATIONS,
            ToolWindowAnchor::Right,
            move |_, cx| {
                let center = center.clone();
                cx.new(|cx| NotificationsView::new(center, cx)).into()
            },
        )
    }

    fn render_empty(&self, cx: &App) -> gpui_kit::AnyElement {
        let color = cx.ij_tokens().text().info_foreground();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .text_color(color)
            .child("Suggestions, events,")
            .child("and errors will appear here")
            .into_any_element()
    }

    fn render_entry(
        &self,
        entry: &NotificationEntry,
        now: i64,
        zone: &jiff::tz::TimeZone,
        us: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tokens = *cx.ij_tokens().notification();
        let item = tokens.item_insets();
        let id = entry.id;
        let group: SharedString = format!("notification-{}", id.0).into();
        let notification = &entry.notification;
        let time = format_timestamp(notification.timestamp(), now, zone, us);
        let link_color = tokens.link_foreground();
        let title_row = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(ij_px(tokens.item_icon_gap(), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(!notification.title.is_empty(), |this| {
                        this.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(notification.title.clone())
                    })
                    .when(notification.title.is_empty(), |this| {
                        this.child(notification.content.clone())
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("notification-close-{}", id.0)))
                    .flex_none()
                    .opacity(0.)
                    .group_hover(group.clone(), |style| style.opacity(1.))
                    .cursor_pointer()
                    .child(IjIcon::new(icons::general::CLOSE_SMALL))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.center.update(cx, |center, cx| center.remove(id, cx));
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .pr(ij_px(tokens.time_right_inset(), cx))
                    .text_size(ij_px(UI_FONT_SIZE - 1, cx))
                    .text_color(tokens.info_foreground())
                    .child(time),
            );
        let background = if entry.fresh {
            tokens.new_background()
        } else {
            cx.ij_tokens().tool_window().background()
        };
        div()
            .id(group.clone())
            .group(group)
            .flex()
            .flex_row()
            .gap(ij_px(tokens.item_icon_gap(), cx))
            .pt(ij_px(item.top, cx))
            .pb(ij_px(item.bottom, cx))
            .pl(ij_px(item.left, cx))
            .pr(ij_px(item.right, cx))
            .rounded(ij_px(tokens.corner_radius(), cx))
            .bg(background)
            .when(!entry.fresh, |this| {
                this.hover(|style| style.bg(tokens.hover_background()))
            })
            .child(
                div()
                    .flex_none()
                    .child(IjIcon::new(notification.kind.icon())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(ij_px(tokens.item_text_gap(), cx))
                    .child(title_row)
                    .when(
                        !notification.title.is_empty() && !notification.content.is_empty(),
                        |this| {
                            this.child(
                                div()
                                    .pr(ij_px(tokens.item_text_gap() + 2, cx))
                                    .child(notification.content.clone()),
                            )
                        },
                    )
                    .when(!notification.links.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(ij_px(tokens.action_gap(), cx))
                                .children(notification.links.iter().map(|link| {
                                    let action = link.action.clone();
                                    LinkLabel::new(
                                        link_element_id(&format!("notification-{}", id.0), link),
                                        link.label.clone(),
                                    )
                                    .color(link_color)
                                    .on_click(
                                        move |_, window, cx| {
                                            actions::run_action(action.as_str(), window, cx);
                                        },
                                    )
                                })),
                        )
                    }),
            )
    }
}

impl Focusable for NotificationsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NotificationsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.ij_tokens().tool_window().background();
        let root = div()
            .id("notifications-view")
            .track_focus(&self.focus)
            .size_full()
            .bg(background)
            .text_color(cx.ij_tokens().notification().foreground());
        if self.center.read(cx).is_empty() {
            return root.child(self.render_empty(cx));
        }
        let tokens = *cx.ij_tokens().notification();
        let title_insets = tokens.group_title_insets();
        let list = tokens.list_insets();
        let now = self
            .now
            .unwrap_or_else(|| jiff::Timestamp::now().as_second());
        let zone = jiff::tz::TimeZone::system();
        let us = us_locale();
        let entries = self.center.read(cx).entries().to_vec();
        let items: Vec<_> = entries
            .iter()
            .map(|entry| self.render_entry(entry, now, &zone, us, cx))
            .collect();
        let medium = ij_px(UI_FONT_SIZE - 1, cx);
        root.flex()
            .flex_col()
            .pt(ij_px(tokens.group_top(), cx))
            .gap(ij_px(tokens.group_top(), cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pl(ij_px(title_insets.left, cx))
                    .pr(ij_px(title_insets.right, cx))
                    .text_size(medium)
                    .child(div().text_color(tokens.info_foreground()).child("Timeline"))
                    .child(
                        LinkLabel::new("notifications-clear-all", "Clear all")
                            .color(tokens.link_foreground())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.center.update(cx, |center, cx| center.clear(cx));
                            })),
                    ),
            )
            .child(
                div()
                    .id("notifications-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(ij_px(tokens.item_gap(), cx))
                    .pl(ij_px(list.left, cx))
                    .pr(ij_px(list.right, cx))
                    .pb(ij_px(list.bottom.max(tokens.item_gap()), cx))
                    .children(items),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_relative_then_absolute() {
        let zone = jiff::tz::TimeZone::UTC;
        // 2026-03-02 10:00 UTC.
        let now = 1_772_445_600;
        assert_eq!(format_timestamp(now - 10, now, &zone, false), "Moments ago");
        assert_eq!(
            format_timestamp(now - 60, now, &zone, false),
            "A minute ago"
        );
        assert_eq!(
            format_timestamp(now - 5 * 60, now, &zone, false),
            "5 minutes ago"
        );
        assert_eq!(format_timestamp(now - 2 * 3600, now, &zone, false), "08:00");
        assert_eq!(
            format_timestamp(now - 2 * 3600, now, &zone, true),
            "8:00\u{202F}AM"
        );
        assert_eq!(
            format_timestamp(now - 86_400, now, &zone, false),
            "Yesterday"
        );
        assert_eq!(
            format_timestamp(now - 3 * 86_400, now, &zone, false),
            "27/02/2026"
        );
        assert_eq!(
            format_timestamp(now - 3 * 86_400, now, &zone, true),
            "2/27/26"
        );
    }
}
