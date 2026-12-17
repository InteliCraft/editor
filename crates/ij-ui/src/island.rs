//! [`Island`] and [`IslandsFrame`]: the rounded areas of the Islands layout.

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, StyleRefinement, Window, div};
use ij_theme::{ActiveIjTheme as _, IjInsets, ij_px, ij_radius};

use crate::style::{padding, under_caller_style};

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
        // A tool window's content ends where the component's border insets
        // (`Island.ToolWindow.insets`, 3) begin: one pixel short of the
        // outline on the right and bottom, which belongs to the island.
        let outline = match self.kind {
            IslandKind::ToolWindow => ij_px(tokens.island().border_line_width(), cx),
            IslandKind::Editor => ij_px(0, cx),
        };
        under_caller_style(self.base, |base| {
            base.flex()
                .flex_col()
                .overflow_hidden()
                .bg(background)
                .rounded(radius)
                .pr(outline)
                .pb(outline)
        })
    }
}

/// The distance between an island and the edges of the component that
/// holds it, in unscaled units.
///
/// IntelliJ paints an island inside its component: the main window
/// background fills `Island.borderWidth / 2` (3) on every side, and the
/// outline, stroked in `Island.borderColor`, lies on the island's first row
/// at the left and top but one pixel outside the fill at the right and bottom
/// (`IslandsUICustomization.paintIslandAreaRaw`). The island therefore starts
/// 3 from the component's left and top and ends 2 from its right and bottom,
/// and two neighbouring islands are 5 apart.
pub fn island_insets(cx: &App) -> IjInsets {
    let island = cx.ij_tokens().island();
    let near = island.border_width() / 2;
    let far = near - island.border_line_width();
    IjInsets::new(near, near, far, far)
}

/// The frame that holds islands, painted with `MainWindow.background`.
///
/// # Gaps
///
/// The frame lays its children out as IntelliJ lays out island components
/// that touch each other: [`island_insets`] to the frame edge and the sum of
/// the two facing insets between neighbours. It is a flex container, so set
/// its direction and nest frames for rows and columns.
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
        let insets = island_insets(cx);
        under_caller_style(self.base, |base| {
            padding(base.flex(), insets, cx)
                .bg(tokens.main_window().background())
                .gap(ij_px(insets.left + insets.right, cx))
        })
    }
}
