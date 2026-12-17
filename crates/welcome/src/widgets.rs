//! Small presentational pieces of the Welcome screen.

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, SharedString, Window, div,
    linear_color_stop, linear_gradient,
};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

/// A project avatar: a rounded square with the project's palette gradient
/// and white initials (`AvatarUtils.generateColoredAvatar`).
#[derive(IntoElement)]
pub(crate) struct ProjectAvatar {
    initials: SharedString,
    color_index: usize,
    size: i32,
}

impl ProjectAvatar {
    pub(crate) fn new(initials: impl Into<SharedString>, color_index: usize, size: i32) -> Self {
        Self {
            initials: initials.into(),
            color_index,
            size,
        }
    }
}

impl RenderOnce for ProjectAvatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *cx.ij_tokens().project_color();
        let ix = self.color_index % colors.avatar_starts().len();
        let size = self.size as f32;
        // `GradientPaint(0, size, end, size, 0, start)`: from the bottom-left
        // corner to the top-right one.
        let gradient = linear_gradient(
            45.,
            linear_color_stop(colors.avatar_ends()[ix], 0.),
            linear_color_stop(colors.avatar_starts()[ix], 1.),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ij_px(self.size, cx))
            .rounded(ij_px_f(size * colors.avatar_arc_ratio() / 2., cx))
            .bg(gradient)
            .text_color(colors.avatar_foreground())
            .text_size(ij_px_f(size * colors.avatar_font_ratio(), cx))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(ij_px(self.size, cx))
            .child(self.initials)
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A full-width soft button of the Projects and Files panel ("Open",
/// "New", "Clone Repository"): a filled rounded row with an icon, the text
/// and an optional dropdown arrow at the end.
#[derive(IntoElement)]
pub(crate) struct PanelButton {
    id: ElementId,
    icon: IconKey,
    label: SharedString,
    dropdown: bool,
    on_click: Option<ClickHandler>,
}

impl PanelButton {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: IconKey,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            dropdown: false,
            on_click: None,
        }
    }

    /// Shows the dropdown arrow at the end.
    pub(crate) fn dropdown(mut self) -> Self {
        self.dropdown = true;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for PanelButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let focus = cx.ij_tokens().component().focus_color();
        let on_click = self.on_click;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(welcome.home_button_height(), cx))
            .px(ij_px(welcome.home_button_padding(), cx))
            .gap(ij_px(welcome.home_button_icon_gap(), cx))
            .rounded(ij_radius(welcome.home_button_arc(), cx))
            .bg(welcome.home_button_background())
            .hover(|style| style.bg(welcome.home_button_hover_background()))
            .border(ij_px_f(1., cx))
            .border_color(ij_theme::IjColor::TRANSPARENT)
            .focus_visible(move |style| style.border_color(focus))
            .whitespace_nowrap()
            .on_click(move |event, window, cx| {
                if let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(IjIcon::new(self.icon))
            .child(div().flex_1().min_w_0().child(self.label))
            .when(self.dropdown, |this| {
                this.child(IjIcon::new(icons::general::CHEVRON_DOWN))
            })
    }
}

/// A quick action of the Home island ("New Markdown File", "Open File",
/// "Open Terminal"): a filled rounded button with an icon and its text.
#[derive(IntoElement)]
pub(crate) struct QuickAction {
    id: ElementId,
    icon: IconKey,
    label: SharedString,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl QuickAction {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: IconKey,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            disabled: false,
            on_click: None,
        }
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for QuickAction {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let focus = cx.ij_tokens().component().focus_color();
        let padding = welcome.home_action_padding();
        let disabled = self.disabled;
        let on_click = self.on_click;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .disabled(disabled)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(welcome.home_action_height(), cx))
            .pl(ij_px(padding.left, cx))
            .pr(ij_px(padding.right, cx))
            .gap(ij_px(welcome.home_action_icon_gap(), cx))
            .rounded(ij_radius(welcome.home_action_arc(), cx))
            .bg(welcome.home_button_background())
            .when(!disabled, |this| {
                this.hover(|style| style.bg(welcome.home_button_hover_background()))
            })
            .border(ij_px_f(1., cx))
            .border_color(ij_theme::IjColor::TRANSPARENT)
            .focus_visible(move |style| style.border_color(focus))
            .text_color(if disabled {
                text.disabled_foreground()
            } else {
                text.foreground()
            })
            .whitespace_nowrap()
            .on_click(move |event, window, cx| {
                if !disabled && let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(IjIcon::new(self.icon))
            .child(self.label)
    }
}
