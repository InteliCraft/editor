//! [`StripeButton`]: a tool window button on the window's side stripes.

use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, ElementId, SharedString, Window, div, svg};
use ij_assets::{IconKey, IconSize, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

use crate::style::{ButtonLook, Highlight, apply_look, padding, ui_font_size};
use crate::tooltip::IjTooltip;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Which stripe a [`StripeButton`] sits on. The icon padding differs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StripeSide {
    /// The left stripe.
    #[default]
    Left,
    /// The right stripe.
    Right,
}

/// A square tool window button (`SquareStripeButton`).
///
/// The button takes `StripeToolbar.Button.size` (37×40 in Islands) and draws
/// its state shape inset by the stripe icon padding:
///
/// - at rest: the icon only;
/// - hovered: the action button hover fill;
/// - [`Self::open`]: the tool window is visible, the pressed fill;
/// - [`Self::focused`]: the tool window has focus, the
///   `ToolWindow.Button.selectedBackground` fill with the icon recolored to
///   `ToolWindow.Button.selectedForeground`.
///
/// The New UI hides tool window names by default; [`Self::label`] shows one
/// under the icon.
#[derive(IntoElement)]
pub struct StripeButton {
    id: ElementId,
    icon: IconKey,
    title: SharedString,
    side: StripeSide,
    open: bool,
    focused: bool,
    show_label: bool,
    highlight: Highlight,
    badge: Option<gpui_kit::Hsla>,
    on_click: Option<ClickHandler>,
}

impl StripeButton {
    /// A button for the tool window called `title`.
    pub fn new(id: impl Into<ElementId>, icon: IconKey, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            title: title.into(),
            side: StripeSide::Left,
            open: false,
            focused: false,
            show_label: false,
            highlight: Highlight::None,
            badge: None,
            on_click: None,
        }
    }

    /// Draws a dot of `color` at the icon's top right corner, as IntelliJ
    /// badges a tool window icon (`BadgeIconSupplier`, `BadgeDotProvider`):
    /// the Notifications button while there are unread notifications.
    pub fn badge(mut self, color: Option<gpui_kit::Hsla>) -> Self {
        self.badge = color;
        self
    }

    /// The stripe the button is on.
    pub fn side(mut self, side: StripeSide) -> Self {
        self.side = side;
        self
    }

    /// Whether the tool window is visible.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Whether the tool window has keyboard focus.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Shows the tool window name under the icon.
    pub fn label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    /// Pins the hover or pressed look.
    pub fn highlight(mut self, highlight: Highlight) -> Self {
        self.highlight = highlight;
        self
    }

    /// Runs `handler` on click.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for StripeButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().stripe_toolbar();
        let size = tokens.button_size();
        let icon_padding = match self.side {
            StripeSide::Left => tokens.left_icon_padding(),
            StripeSide::Right => tokens.right_icon_padding(),
        };
        let selected_color = if self.focused {
            tokens.button_selected_background()
        } else {
            tokens.button_pressed_background()
        };
        let look = ButtonLook {
            hover: tokens.button_hover_background(),
            pressed: tokens.button_pressed_background(),
            selected: selected_color,
            radius: ij_radius(tokens.button_arc(), cx),
        };
        let selected = self.open || self.focused;
        let icon_size = IconSize::Toolbar;
        let icon = if self.focused {
            // `SquareStripeButtonLook.paintIcon` paints the icon in the
            // selected foreground while the tool window has focus.
            let mode = cx.theme().mode;
            svg()
                .path(self.icon.asset_path(icon_size, mode))
                .size(ij_px(tokens.button_icon_size(), cx))
                .text_color(tokens.button_selected_foreground())
                .into_any_element()
        } else {
            IjIcon::new(self.icon).size(icon_size).into_any_element()
        };
        let title = self.title.clone();
        let on_click = self.on_click;
        let icon = match self.badge {
            Some(color) => {
                // The dot sits in a ring cut out of the icon; the ring is
                // painted in what is behind the button.
                let notification = *cx.ij_tokens().notification();
                let icon_side = tokens.button_icon_size() as f32;
                let unit = icon_side / 20.;
                let radius = notification.badge_dot_radius() * unit;
                let ring = radius + notification.badge_border() * unit;
                let center_x = notification.badge_dot_x() * unit;
                let center_y = notification.badge_dot_y() * unit;
                let behind = if selected {
                    selected_color
                } else {
                    cx.ij_tokens().main_window().background()
                };
                let dot = |r: f32, fill| {
                    div()
                        .absolute()
                        .left(ij_px_f(center_x - r, cx))
                        .top(ij_px_f(center_y - r, cx))
                        .size(ij_px_f(r * 2., cx))
                        .rounded_full()
                        .bg(fill)
                };
                div()
                    .relative()
                    .size(ij_px(tokens.button_icon_size(), cx))
                    .child(icon)
                    .child(dot(ring, behind.into()))
                    .child(dot(radius, color))
                    .into_any_element()
            }
            None => icon,
        };

        let button = apply_look(
            BaseButton::new(self.id),
            look,
            self.highlight,
            selected,
            false,
            cx,
        )
        .selected(selected)
        .accessibility_label(self.title.clone())
        .size_full()
        .flex_col()
        .tooltip(move |window, cx| IjTooltip::new(title.clone()).build(window, cx))
        .when_some(on_click, |this, handler| {
            this.on_click(move |event, window, cx| handler(event, window, cx))
        })
        .child(icon)
        .when(self.show_label, |this| {
            this.child(
                div()
                    .text_size(ui_font_size(-2, cx))
                    .text_color(if self.focused {
                        tokens.button_selected_foreground()
                    } else {
                        tokens.button_foreground()
                    })
                    .child(self.title),
            )
        });

        padding(div(), icon_padding, cx)
            .w(ij_px(size.width, cx))
            .when(!self.show_label, |this| this.h(ij_px(size.height, cx)))
            .flex_none()
            .child(button)
    }
}
