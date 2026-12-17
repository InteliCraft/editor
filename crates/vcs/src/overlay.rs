//! Popups anchored at a point of the window, as IntelliJ shows its
//! lightweight popups: no dimming, Escape and a click outside close them.
//!
//! The popup lives in a window dialog (for focus, Escape and stacking)
//! whose content covers the window: a press on that cover closes the
//! dialog, and the popup surface sits on it at the anchor.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, App, FocusHandle, MouseButton, Pixels, Point, Window, anchored, deferred, div,
};

/// Opens `content` with its top-left corner at `position` (window
/// coordinates), moved inside the window when it would not fit. `focus` is
/// focused once, when the popup opens.
pub(crate) fn open_anchored(
    position: Point<Pixels>,
    content: AnyView,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let focus_once = std::cell::Cell::new(Some(focus));
    window.open_dialog(cx, move |dialog, window, cx| {
        if let Some(focus) = focus_once.take() {
            window.focus(&focus, cx);
        }
        // Measured runtime geometry: the cover is the viewport.
        let viewport = window.viewport_size();
        dialog
            .w(viewport.width)
            .margin_top(Pixels::ZERO)
            .overlay(false)
            .close_button(false)
            .entrance(DialogEntrance::None)
            .p_0()
            .bg(gpui_kit::transparent_black())
            .border_0()
            .shadow_none()
            .child(
                div()
                    .id("vcs-popup-cover")
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(MouseButton::Left, |_, window, cx| window.close_dialog(cx))
                    .on_mouse_down(MouseButton::Right, |_, window, cx| window.close_dialog(cx))
                    .child(deferred(
                        anchored().position(position).snap_to_window().child(
                            div()
                                .id("vcs-popup-surface")
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(content.clone()),
                        ),
                    )),
            )
    });
}
