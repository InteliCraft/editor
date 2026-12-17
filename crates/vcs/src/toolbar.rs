//! The action toolbars of the VCS tool windows (`ActionToolbarImpl`): a row
//! of [`ActionButton`]s with the toolbar's insets around it, the button
//! insets around each button, and separator lines between groups.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, IntoElement, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{ActionButton, Separator};

/// A horizontal toolbar row: `ToolBar.horizontalToolbarInsets` around it.
pub(crate) fn row(cx: &App) -> Div {
    let insets = cx.ij_tokens().vcs().toolbar_insets();
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
}

/// A vertical toolbar column: `ToolBar.verticalToolbarInsets` (5,7 in the
/// New UI, the same as the horizontal one).
pub(crate) fn column(cx: &App) -> Div {
    let insets = cx.ij_tokens().vcs().toolbar_insets();
    div()
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
}

/// `button` with the toolbar's button insets around it.
pub(crate) fn button(button: ActionButton, cx: &App) -> impl IntoElement {
    let insets = cx.ij_tokens().vcs().toolbar_button_insets();
    div()
        .flex_none()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
        .child(button)
}

/// A separator between groups of a horizontal toolbar.
pub(crate) fn separator(cx: &App) -> impl IntoElement {
    let vcs = *cx.ij_tokens().vcs();
    div()
        .flex_none()
        .mx(ij_px(vcs.toolbar_separator_gap(), cx))
        .h(ij_px(vcs.toolbar_separator_height(), cx))
        .child(Separator::vertical().color(vcs.toolbar_separator_color()))
}

/// A separator between groups of a vertical toolbar.
pub(crate) fn separator_horizontal(cx: &App) -> impl IntoElement {
    let vcs = *cx.ij_tokens().vcs();
    div()
        .flex_none()
        .my(ij_px(vcs.toolbar_separator_gap(), cx))
        .w(ij_px(vcs.toolbar_separator_height(), cx))
        .child(Separator::horizontal().color(vcs.toolbar_separator_color()))
}
