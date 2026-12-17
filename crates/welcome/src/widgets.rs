//! Small presentational pieces of the Welcome screen.

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, SharedString, Window, div,
    linear_color_stop, linear_gradient,
};
use ij_assets::{IconKey, IconSize, IjIcon};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

/// The UI font size with an IntelliJ font size offset.
pub(crate) fn ui_font(offset: i32, cx: &App) -> gpui_kit::Pixels {
    ij_px(UI_FONT_SIZE + offset, cx)
}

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

/// The product mark: a neutral rounded square with "IC" in the theme's
/// accent (the default button) colors. Intelicraft draws no vendor logo.
#[derive(IntoElement)]
pub(crate) struct ProductMark {
    size: i32,
}

impl ProductMark {
    pub(crate) fn new(size: i32) -> Self {
        Self { size }
    }
}

impl RenderOnce for ProductMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let button = *cx.ij_tokens().button();
        let colors = *cx.ij_tokens().project_color();
        let size = self.size as f32;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ij_px(self.size, cx))
            .rounded(ij_px_f(size * colors.avatar_arc_ratio() / 2., cx))
            .bg(button.default_background())
            .text_color(button.default_foreground())
            .text_size(ij_px_f(size * colors.avatar_font_ratio(), cx))
            .font_weight(FontWeight::BOLD)
            .line_height(ij_px(self.size, cx))
            .child("IC")
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// An IntelliJ push button (`DarculaButtonUI`): rounded and outlined.
#[derive(IntoElement)]
pub(crate) struct PushButton {
    id: ElementId,
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl PushButton {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on_click: None,
        }
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for PushButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().button();
        let component = *cx.ij_tokens().component();
        let insets = cx.ij_tokens().welcome().button_insets();
        let (background, foreground, border) = (
            tokens.background(),
            tokens.foreground(),
            tokens.border_color(),
        );
        let on_click = self.on_click;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(ij_px(tokens.minimum_size().height, cx))
            .min_w(ij_px(tokens.minimum_size().width, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .rounded(ij_radius(tokens.arc(), cx))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .focus_visible(|style| style.border_color(component.focus_color()))
            .on_click(move |event, window, cx| {
                if let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(self.label)
    }
}

/// A large empty-state action: a 60x60 tinted button with an icon and a
/// label under it (`WelcomeScreenActionsUtil.LargeIconWithTextPanel`).
#[derive(IntoElement)]
pub(crate) struct LargeAction {
    id: ElementId,
    icon: IconKey,
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl LargeAction {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: IconKey,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            on_click: None,
        }
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for LargeAction {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let button = *cx.ij_tokens().button();
        let component = *cx.ij_tokens().component();
        let on_click = self.on_click;
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(ij_px(welcome.large_button_label_gap(), cx))
            .px(ij_px(welcome.large_button_side_inset(), cx))
            .child(
                BaseButton::new(self.id)
                    .accessibility_label(self.label.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(ij_px(welcome.large_button_size(), cx))
                    .rounded(ij_radius(button.arc(), cx))
                    .bg(welcome.actions_background())
                    .border(ij_px(component.focus_width(), cx))
                    .border_color(ij_theme::IjColor::TRANSPARENT)
                    .focus_visible(|style| {
                        style.border_color(welcome.actions_selection_border_color())
                    })
                    .on_click(move |event, window, cx| {
                        if let Some(handler) = &on_click {
                            handler(event, window, cx);
                        }
                    })
                    .child(IjIcon::new(self.icon).size(IconSize::Toolbar)),
            )
            .child(
                div()
                    .text_size(ui_font(0, cx))
                    .text_color(cx.ij_tokens().text().foreground())
                    .whitespace_nowrap()
                    .child(self.label),
            )
    }
}
