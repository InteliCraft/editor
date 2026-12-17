//! [`StatusBarWidget`]: a segment of the status bar.

use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, ElementId, SharedString, Window, div};
use ij_assets::{IconKey, IjIcon};
use ij_theme::{ActiveIjTheme as _, IjInsets, ij_px, ij_radius};

use crate::style::{Highlight, padding, ui_font_size};
use crate::tooltip::IjTooltip;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A status bar widget: text, an icon, or both, padded by
/// `StatusBar.Widget.widgetInsets`, with the New UI hover shape: the widget
/// minus the difference to `StatusBar.Widget.hoverInsets`, rounded
/// (`WidgetEffectRenderer`).
#[derive(IntoElement)]
pub struct StatusBarWidget {
    id: ElementId,
    text: Option<SharedString>,
    icon: Option<IconKey>,
    tooltip: Option<SharedString>,
    highlight: Highlight,
    on_click: Option<ClickHandler>,
}

impl StatusBarWidget {
    /// An empty widget; add text, an icon, or both.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            text: None,
            icon: None,
            tooltip: None,
            highlight: Highlight::None,
            on_click: None,
        }
    }

    /// The widget text, such as `12:34` or `UTF-8`.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// An icon before the text.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The tooltip title.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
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

impl RenderOnce for StatusBarWidget {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().status_bar();
        let widget = tokens.widget_insets();
        let hover = tokens.widget_hover_insets();
        // `WidgetEffectRenderer.calcHoverInsetsCorrection`.
        let outside = IjInsets::new(
            (widget.top - hover.top).max(0),
            (widget.left - hover.left).max(0),
            (widget.bottom - hover.bottom).max(0),
            (widget.right - hover.right).max(0),
        );
        let inside = IjInsets::new(
            widget.top - outside.top,
            widget.left - outside.left,
            widget.bottom - outside.bottom,
            widget.right - outside.right,
        );
        let pinned = match self.highlight {
            Highlight::None => None,
            Highlight::Hovered => Some(tokens.widget_hover_background()),
            Highlight::Pressed => Some(tokens.widget_pressed_background()),
        };
        let hover_bg = tokens.widget_hover_background();
        let pressed_bg = tokens.widget_pressed_background();
        let hover_fg = tokens.widget_hover_foreground();
        let focus = cx.ij_tokens().component().focus_color();
        let label = self.tooltip.clone().or_else(|| self.text.clone());
        let tooltip = self.tooltip;
        let on_click = self.on_click;

        let shape = padding(BaseButton::new(self.id), inside, cx)
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(cx.ij_tokens().tree().icon_text_gap(), cx))
            .rounded(ij_radius(tokens.widget_hover_arc(), cx))
            .text_color(tokens.widget_foreground())
            .when_some(pinned, |this, color| this.bg(color).text_color(hover_fg))
            .hover(|style| style.bg(hover_bg).text_color(hover_fg))
            .active(|style| style.bg(pressed_bg))
            .focus_visible(|style| style.border_1().border_color(focus))
            .when_some(label, |this, label| this.accessibility_label(label))
            .when_some(tooltip, |this, tooltip| {
                this.tooltip(move |window, cx| IjTooltip::new(tooltip.clone()).build(window, cx))
            })
            .when_some(on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when_some(self.icon, |this, icon| this.child(IjIcon::new(icon)))
            .when_some(self.text, |this, text| {
                this.child(div().whitespace_nowrap().child(text))
            });

        padding(div(), outside, cx)
            .flex()
            .flex_none()
            .text_size(ui_font_size(tokens.font_size_offset(), cx))
            .child(shape)
    }
}
