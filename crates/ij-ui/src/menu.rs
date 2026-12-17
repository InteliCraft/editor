//! Popup menus opened from a trigger: the shared wiring behind
//! [`ActionButton::popup_menu`](crate::ActionButton::popup_menu) and
//! [`ToolWindowHeader::title_menu`](crate::ToolWindowHeader::title_menu).

use std::rc::Rc;

use gpui_kit::base::Selectable;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::popover::Popover;
use gpui_kit::{
    Anchor, App, Context, DismissEvent, ElementId, Entity, Focusable as _, IntoElement,
    SharedString, Window,
};

/// Builds a [`PopupMenu`]'s items each time the menu opens.
pub(crate) type MenuBuilder =
    Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

#[derive(Default)]
struct MenuState {
    menu: Option<Entity<PopupMenu>>,
}

/// Wraps `trigger` in a popover that opens a [`PopupMenu`] from `builder`
/// on click, as gpui-kit's `DropdownMenu` does for its own buttons. While
/// the menu is open the trigger is marked open ([`Selectable::open`]), which
/// an [`ActionButton`](crate::ActionButton) paints pressed, as IntelliJ does.
///
/// The menu is rebuilt every time it opens, so checked items follow state.
pub(crate) fn menu_popover<T: Selectable + IntoElement + 'static>(
    id: ElementId,
    anchor: Anchor,
    trigger: T,
    builder: MenuBuilder,
    window: &mut Window,
    cx: &mut App,
) -> Popover {
    let state_id = ElementId::from(SharedString::from(format!("menu-state:{id:?}")));
    let menu_state = window.use_keyed_state(state_id, cx, |_, _| MenuState::default());
    Popover::new(SharedString::from(format!("menu-popover:{id:?}")))
        .appearance(false)
        .overlay_closable(false)
        .anchor(anchor)
        .trigger(trigger)
        .content(move |_, window, cx| {
            if let Some(menu) = menu_state.read(cx).menu.clone() {
                return menu;
            }
            let builder = builder.clone();
            let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
                builder(menu, window, cx)
            });
            menu_state.update(cx, |state, _| state.menu = Some(menu.clone()));
            menu.focus_handle(cx).focus(window, cx);
            // Weak handles: the listener lives as long as `menu`, which
            // `menu_state` owns.
            let popover = cx.entity().downgrade();
            let state = menu_state.downgrade();
            window
                .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                    if let Some(popover) = popover.upgrade() {
                        popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                    }
                    _ = state.update(cx, |state, _| state.menu = None);
                })
                .detach();
            menu
        })
}
