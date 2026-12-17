//! [`Separator`]: a one pixel line.

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{App, Axis, Window, div};
use ij_theme::{ActiveIjTheme as _, IjColor};

/// A horizontal or vertical separator line in `Separator.separatorColor`.
///
/// It fills its container along its axis; size the container or set the
/// line's length with [`Styled`] methods on the parent.
#[derive(IntoElement)]
pub struct Separator {
    axis: Axis,
    color: Option<IjColor>,
}

impl Separator {
    /// A horizontal line.
    pub fn horizontal() -> Self {
        Self {
            axis: Axis::Horizontal,
            color: None,
        }
    }

    /// A vertical line.
    pub fn vertical() -> Self {
        Self {
            axis: Axis::Vertical,
            color: None,
        }
    }

    /// Draws the line in another theme color, such as
    /// `main_toolbar().separator_color()`.
    pub fn color(mut self, color: IjColor) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Separator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self
            .color
            .unwrap_or_else(|| cx.ij_tokens().separator().color());
        div().flex_none().bg(color).map(|this| match self.axis {
            Axis::Horizontal => this.w_full().h_px(),
            Axis::Vertical => this.h_full().w_px(),
        })
    }
}
