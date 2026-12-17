//! [`Island`] and [`IslandsFrame`]: the rounded areas of the Islands layout.

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, StyleRefinement, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::style::under_caller_style;

/// What an [`Island`] holds; it picks the background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IslandKind {
    /// The editor area: the editor color scheme's background.
    #[default]
    Editor,
    /// A tool window: `ToolWindow.background`.
    ToolWindow,
}

/// A rounded island: the editor or a tool window in the Islands themes.
///
/// The corner radius is half of `Island.arc`, and content is clipped to it.
/// Place islands in an [`IslandsFrame`], which supplies the gaps.
#[derive(IntoElement)]
pub struct Island {
    kind: IslandKind,
    base: Div,
}

impl Island {
    /// An empty island of `kind`.
    pub fn new(kind: IslandKind) -> Self {
        Self { kind, base: div() }
    }
}

impl ParentElement for Island {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for Island {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for Island {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let background = match self.kind {
            IslandKind::Editor => cx
                .ij_theme()
                .scheme()
                .default_background()
                .unwrap_or_else(|| tokens.editor().background()),
            IslandKind::ToolWindow => tokens.tool_window().background(),
        };
        let radius = ij_radius(tokens.island().arc(), cx);
        under_caller_style(self.base, |base| {
            base.flex()
                .flex_col()
                .overflow_hidden()
                .bg(background)
                .rounded(radius)
        })
    }
}

/// The frame that holds islands, painted with `MainWindow.background`.
///
/// # Gaps
///
/// IntelliJ gives every island component an `Island.borderWidth` (6) frame
/// and paints the rounded outline half of it inside, filling the rest with
/// the main window background (`IslandsUICustomization.paintIslandBorder`).
/// Two neighbouring islands are therefore one border width apart, and an
/// island is half a border width from the frame edge. The frame lays its
/// children out with exactly those gaps; it is a flex container, so set its
/// direction and nest frames for rows and columns.
#[derive(IntoElement)]
pub struct IslandsFrame {
    base: Div,
}

impl IslandsFrame {
    /// An empty frame.
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl Default for IslandsFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for IslandsFrame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for IslandsFrame {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for IslandsFrame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let border = tokens.island().border_width();
        under_caller_style(self.base, |base| {
            base.flex()
                .bg(tokens.main_window().background())
                .gap(ij_px(border, cx))
                .p(ij_px(border / 2, cx))
        })
    }
}
