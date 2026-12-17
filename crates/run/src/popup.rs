//! Window-level popups of the run feature: the run configurations chooser,
//! the gutter marker popup and the Stop chooser.
//!
//! They open from action handlers and editor events, which own no element
//! to anchor a popover to, so a Root plugin ([`RunPopupLayer`]) hosts them
//! above the window's content, at a window position.

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, DismissEvent, Entity, Focusable as _, IntoElement, Pixels, Point, Render,
    Subscription, Window, anchored, deferred, div, point,
};

/// The overlay hosting at most one run popup per window.
pub struct RunPopupLayer {
    popup: Option<OpenPopup>,
}

struct OpenPopup {
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _dismiss: Subscription,
}

impl RootPlugin for RunPopupLayer {
    fn has_open_layers(&self, _: &App) -> bool {
        self.popup.is_some()
    }
}

impl Render for RunPopupLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.popup {
            Some(popup) => deferred(
                anchored()
                    .position(popup.position)
                    .snap_to_window()
                    .child(div().occlude().child(popup.menu.clone())),
            )
            .into_any_element(),
            None => div().into_any_element(),
        }
    }
}

/// Registers the layer for windows opened from now on.
pub(crate) fn init(cx: &mut App) {
    Root::register_plugin::<RunPopupLayer>(cx, |_, _| RunPopupLayer { popup: None });
}

fn layer(window: &Window, cx: &App) -> Option<Entity<RunPopupLayer>> {
    window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<RunPopupLayer>())
}

/// Where a popup opens when it was not opened by a click: centered near the
/// top of the window, as IntelliJ shows a popup for a keyboard shortcut.
pub(crate) fn default_position(window: &Window) -> Point<Pixels> {
    let size = window.viewport_size();
    point(size.width / 3., size.height / 5.)
}

/// Opens a popup menu built by `builder` at `position`, replacing any open
/// run popup. The menu takes focus and closes on dismissal.
pub(crate) fn open_menu(
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
    builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) {
    let Some(layer) = layer(window, cx) else {
        log::warn!("the run popup layer is not installed in this window");
        return;
    };
    let menu = PopupMenu::build(window, cx, builder);
    menu.read(cx).focus_handle(cx).focus(window, cx);
    layer.update(cx, |layer, cx| {
        let dismiss = cx.subscribe(
            &menu,
            |layer: &mut RunPopupLayer, _, _: &DismissEvent, cx| {
                layer.popup = None;
                cx.notify();
            },
        );
        layer.popup = Some(OpenPopup {
            position,
            menu,
            _dismiss: dismiss,
        });
        cx.notify();
    });
}

/// Whether a run popup is open in `window`.
pub fn is_popup_open(window: &Window, cx: &App) -> bool {
    layer(window, cx).is_some_and(|layer| layer.read(cx).popup.is_some())
}
