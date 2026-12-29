//! [`IjMenu`]: IntelliJ's Swing popup menu, the look of the main menu's
//! popups and of context menus (`IdeaPopupMenuUI`,
//! `DarculaMenuItemUIBase`, `DarculaMenuSeparatorUI`), and
//! [`open_context_menu`], which shows one at a window position.

use std::rc::Rc;

use actions::RunAction;
use gpui_kit::base::actions::{
    Cancel, Confirm, SelectDown, SelectFirst, SelectLast, SelectLeft, SelectRight, SelectUp,
};
use gpui_kit::base::{A11yDisabledExt as _, ElementExt as _, Root, RootPlugin};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, Anchor, AnyElement, App, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point,
    Render, Role, ScrollHandle, SharedString, Subscription, TestSupportExt as _, WeakEntity,
    Window, anchored, deferred, div, point,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjInsets, ij_px, ij_px_f, ij_radius};

use crate::style::ui_font_size;

/// The key context of a focused [`IjMenu`].
const CONTEXT: &str = "IjMenu";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("home", SelectFirst, Some(CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
    ]);
    Root::register_plugin::<MenuLayer>(cx, |_, _| MenuLayer { open: None });
}

/// Which Swing menu an [`IjMenu`] looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuKind {
    /// A popup of the main menu bar: `Menu.*` insets and thin separators
    /// drawn to the edges.
    Main,
    /// A context menu (`ActionPopupMenu`): `PopupMenu.*` insets and inset
    /// separators.
    #[default]
    Context,
}

/// Asks the menu bar a root [`IjMenu`] belongs to for its neighbor, as the
/// arrow keys move between the main menu's groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBarStep {
    /// Left: the previous group.
    Previous,
    /// Right: the next group.
    Next,
}

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;
type SubmenuBuilder = Rc<dyn Fn(IjMenu, &mut Window, &mut Context<IjMenu>) -> IjMenu>;

/// An item of an [`IjMenu`]: text, an optional icon and shortcut, and what
/// choosing it does.
pub struct MenuItem {
    text: SharedString,
    icon: Option<IconKey>,
    shortcut: Option<SharedString>,
    action: Option<Box<dyn Action>>,
    handler: Option<Handler>,
    disabled: bool,
    checked: bool,
}

impl MenuItem {
    fn toggle_id(&self) -> Option<&str> {
        self.action
            .as_ref()?
            .as_any()
            .downcast_ref::<RunAction>()
            .map(|action| action.id().as_str())
    }

    /// An item showing `text` that does nothing until given an action or a
    /// handler.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            shortcut: None,
            action: None,
            handler: None,
            disabled: false,
            checked: false,
        }
    }

    /// An item running the IntelliJ action `id`, with the action's
    /// shortcut in the active keymap.
    pub fn run_action(id: &str, text: impl Into<SharedString>, cx: &App) -> Self {
        let item = Self::new(text).action(Box::new(RunAction::new(id.to_owned())));
        match crate::shortcut_text(id, cx) {
            Some(shortcut) => item.shortcut(shortcut),
            None => item,
        }
    }

    /// Dispatches `action` to the menu's action context when chosen.
    pub fn action(mut self, action: Box<dyn Action>) -> Self {
        self.action = Some(action);
        self
    }

    /// Runs `handler` when chosen, instead of an action.
    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.handler = Some(Rc::new(handler));
        self
    }

    /// The icon in the icon column.
    pub fn icon(mut self, icon: impl Into<Option<IconKey>>) -> Self {
        self.icon = icon.into();
        self
    }

    /// The shortcut shown at the end of the row.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Shows the item grayed out and inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a check mark in the icon column (a selected toggle action).
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

enum Entry {
    Item(MenuItem),
    Submenu {
        text: SharedString,
        icon: Option<IconKey>,
        disabled: bool,
        build: SubmenuBuilder,
    },
    Separator,
}

impl Entry {
    fn is_selectable(&self) -> bool {
        match self {
            Entry::Item(item) => !item.disabled,
            Entry::Submenu { disabled, .. } => !disabled,
            Entry::Separator => false,
        }
    }
}

struct OpenSubmenu {
    ix: usize,
    menu: Entity<IjMenu>,
}

/// A Swing popup menu in the New UI look: 26 high rows of 13px text with
/// an icon column and right-aligned shortcuts, submenus that open beside
/// their row, and separators.
///
/// Build one with [`IjMenu::build`] and show it in an overlay, or open a
/// context menu with [`open_context_menu`]. Choosing an item dismisses the
/// whole menu ([`DismissEvent`] on the root menu) and then runs it.
///
/// Keys: Up and Down move the selection, Right opens a submenu, Left
/// closes it, Enter chooses, Escape dismisses. On a root menu of the main
/// menu bar, Left and Right emit [`MenuBarStep`].
pub struct IjMenu {
    kind: MenuKind,
    entries: Vec<Entry>,
    selected: Option<usize>,
    scroll: ScrollHandle,
    submenu: Option<OpenSubmenu>,
    parent: Option<WeakEntity<IjMenu>>,
    action_context: Option<FocusHandle>,
    focus_handle: FocusHandle,
    bounds: Bounds<Pixels>,
}

impl EventEmitter<DismissEvent> for IjMenu {}
impl EventEmitter<MenuBarStep> for IjMenu {}

impl Focusable for IjMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl IjMenu {
    /// Builds a menu of `kind` with the items `build` adds.
    pub fn build(
        kind: MenuKind,
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let menu = Self {
                kind,
                entries: Vec::new(),
                selected: None,
                scroll: ScrollHandle::new(),
                submenu: None,
                parent: None,
                action_context: None,
                focus_handle: cx.focus_handle(),
                bounds: Bounds::default(),
            };
            build(menu, window, cx)
        })
    }

    /// Where chosen actions are dispatched: the view the menu acts on.
    /// Without one, they go to the window's focus after the menu closes.
    pub fn action_context(mut self, focus: FocusHandle) -> Self {
        self.action_context = Some(focus);
        self
    }

    /// Adds an item.
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    /// Adds a separator. Separators at the start or end, or after another
    /// separator, are not shown.
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    /// Adds a submenu whose items `build` adds when it opens.
    pub fn submenu(
        mut self,
        text: impl Into<SharedString>,
        icon: Option<IconKey>,
        disabled: bool,
        build: impl Fn(IjMenu, &mut Window, &mut Context<IjMenu>) -> IjMenu + 'static,
    ) -> Self {
        self.entries.push(Entry::Submenu {
            text: text.into(),
            icon,
            disabled,
            build: Rc::new(build),
        });
        self
    }

    /// Whether the menu has no items.
    pub fn is_empty(&self) -> bool {
        !self
            .entries
            .iter()
            .any(|entry| !matches!(entry, Entry::Separator))
    }

    /// Selects the first enabled item, as a menu opened from the keyboard
    /// starts.
    pub fn select_first(&mut self, cx: &mut Context<Self>) {
        self.select_row(self.entries.iter().position(Entry::is_selectable), cx);
    }

    fn select_row(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        self.close_submenu(cx);
        self.selected = selected;
        if let Some(ix) = selected {
            // Hidden separators have no child in the scroll container.
            let row = (0..ix).filter(|i| self.is_shown(*i)).count();
            self.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    /// The texts of the items and submenus, in order (separators left
    /// out).
    pub fn item_texts(&self) -> Vec<SharedString> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item.text.clone()),
                Entry::Submenu { text, .. } => Some(text.clone()),
                Entry::Separator => None,
            })
            .collect()
    }

    /// The open submenu, if any.
    pub fn open_submenu(&self) -> Option<&Entity<IjMenu>> {
        self.submenu.as_ref().map(|open| &open.menu)
    }

    /// Whether the entry at `ix` is shown: separators only between items.
    fn is_shown(&self, ix: usize) -> bool {
        if !matches!(self.entries[ix], Entry::Separator) {
            return true;
        }
        let before = self.entries[..ix]
            .iter()
            .rev()
            .find(|entry| !matches!(entry, Entry::Separator));
        let after_item = self.entries[ix + 1..]
            .iter()
            .any(|entry| !matches!(entry, Entry::Separator));
        let previous_is_separator = ix > 0 && matches!(self.entries[ix - 1], Entry::Separator);
        before.is_some() && after_item && !previous_is_separator
    }

    fn resolved_action_context(&self, cx: &App) -> Option<FocusHandle> {
        self.action_context.clone().or_else(|| {
            let parent = self.parent.as_ref()?.upgrade()?;
            parent.read(cx).resolved_action_context(cx)
        })
    }

    /// The root of this menu's chain.
    fn root(&self, cx: &App) -> Option<Entity<IjMenu>> {
        let mut parent = self.parent.as_ref()?.upgrade()?;
        while let Some(next) = parent
            .read(cx)
            .parent
            .as_ref()
            .and_then(WeakEntity::upgrade)
        {
            parent = next;
        }
        Some(parent)
    }

    /// Dismisses the whole chain: the root menu emits [`DismissEvent`].
    fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        match self.root(cx) {
            Some(root) => root.update(cx, |_, cx| cx.emit(DismissEvent)),
            None => cx.emit(DismissEvent),
        }
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        if self.submenu.take().is_some() {
            cx.notify();
        }
    }

    fn open_submenu_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.submenu.as_ref().is_some_and(|open| open.ix == ix) {
            return;
        }
        let Some(Entry::Submenu {
            build,
            disabled: false,
            ..
        }) = self.entries.get(ix)
        else {
            self.close_submenu(cx);
            return;
        };
        let build = build.clone();
        let parent = cx.weak_entity();
        let kind = self.kind;
        let menu = IjMenu::build(kind, window, cx, move |mut menu, window, cx| {
            menu.parent = Some(parent);
            build(menu, window, cx)
        });
        self.submenu = Some(OpenSubmenu { ix, menu });
        cx.notify();
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }
        let start = self.selected.unwrap_or(if forward { count - 1 } else { 0 });
        let mut ix = start;
        for _ in 0..count {
            ix = if forward {
                (ix + 1) % count
            } else {
                (ix + count - 1) % count
            };
            if self.entries[ix].is_selectable() {
                self.select_row(Some(ix), cx);
                return;
            }
        }
    }

    fn on_select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    fn on_select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    fn on_select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        match self.parent.as_ref().and_then(WeakEntity::upgrade) {
            Some(parent) => parent.update(cx, |parent, cx| {
                parent.close_submenu(cx);
                parent.focus_handle.focus(window, cx);
            }),
            None => cx.emit(MenuBarStep::Previous),
        }
    }

    fn on_select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected
            && matches!(
                self.entries[ix],
                Entry::Submenu {
                    disabled: false,
                    ..
                }
            )
        {
            self.open_submenu_at(ix, window, cx);
            if let Some(open) = &self.submenu {
                open.menu.update(cx, |menu, cx| {
                    menu.select_first(cx);
                    menu.focus_handle.focus(window, cx);
                });
            }
            return;
        }
        match self.root(cx) {
            Some(root) => root.update(cx, |_, cx| cx.emit(MenuBarStep::Next)),
            None => cx.emit(MenuBarStep::Next),
        }
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected {
            self.activate(ix, window, cx);
        }
    }

    fn on_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        // Escape closes this level: a submenu returns to its parent.
        match self.parent.as_ref().and_then(WeakEntity::upgrade) {
            Some(parent) => parent.update(cx, |parent, cx| {
                parent.close_submenu(cx);
                parent.focus_handle.focus(window, cx);
            }),
            None => cx.emit(DismissEvent),
        }
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.entries.get(ix) {
            Some(Entry::Item(item)) if !item.disabled => {
                // Dispatch a registered toggle in place. Restoring focus here
                // would blur the menu and dismiss the entire submenu chain.
                if crate::AppearanceOptions::get(cx).enabled(crate::AppearanceOption::KeepPopups)
                    && item.handler.is_none()
                    && let Some(id) = item.toggle_id()
                    && actions::toggle_state(id, cx).is_some()
                    && actions::run_action(id, window, cx)
                {
                    cx.notify();
                    return;
                }
                let handler = item.handler.clone();
                let action = item.action.as_ref().map(|action| action.boxed_clone());
                let context = self.resolved_action_context(cx);
                self.dismiss_all(cx);
                if let Some(context) = &context {
                    context.focus(window, cx);
                }
                if let Some(handler) = handler {
                    handler(window, cx);
                } else if let Some(action) = action {
                    match context {
                        Some(context) => context.dispatch_action(action.as_ref(), window, cx),
                        None => window.dispatch_action(action, cx),
                    }
                }
            }
            Some(Entry::Submenu {
                disabled: false, ..
            }) => {
                self.open_submenu_at(ix, window, cx);
                if let Some(open) = &self.submenu {
                    open.menu.update(cx, |menu, cx| {
                        menu.select_first(cx);
                        menu.focus_handle.focus(window, cx);
                    });
                }
            }
            _ => {}
        }
    }

    /// The pointer entered row `ix`: select it and open its submenu, or
    /// close the open one. The menu under the pointer takes the keys.
    fn hover(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.entries[ix].is_selectable() {
            self.selected = Some(ix);
            self.open_submenu_at(ix, window, cx);
        } else {
            self.selected = None;
            self.close_submenu(cx);
        }
        if !self.focus_handle.is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether `position` is inside this menu or a menu of its chain.
    fn chain_contains(&self, position: Point<Pixels>, cx: &App) -> bool {
        if self.bounds.contains(&position) {
            return true;
        }
        let mut parent = self.parent.as_ref().and_then(WeakEntity::upgrade);
        while let Some(menu) = parent {
            let menu = menu.read(cx);
            if menu.bounds.contains(&position) {
                return true;
            }
            parent = menu.parent.as_ref().and_then(WeakEntity::upgrade);
        }
        false
    }

    fn on_mouse_down_out(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The deepest open menu decides: a click in any menu of the chain
        // is that menu's own.
        if self.submenu.is_some() || self.chain_contains(event.position, cx) {
            return;
        }
        self.dismiss_all(cx);
    }

    fn render_entry(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().menu();
        // The icon column: menu icons are 16 wide.
        let icon_column = IconSize::Small.pixels(window.rem_size());
        let (outer, separator_height, separator_inset) = match self.kind {
            MenuKind::Main => (
                tokens.main_selection_outer_insets(),
                tokens.main_separator_height(),
                0,
            ),
            MenuKind::Context => (
                tokens.popup_selection_outer_insets(),
                tokens.popup_separator_height(),
                tokens.popup_separator_inset(),
            ),
        };
        let inner = tokens.selection_inner_insets();
        let (text, icon, shortcut, disabled, checked, submenu) = match &self.entries[ix] {
            Entry::Separator => {
                return div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .flex_none()
                    .h(ij_px(separator_height, cx))
                    .px(ij_px(separator_inset, cx))
                    .child(
                        div()
                            .h(ij_px(tokens.separator_stripe_width(), cx))
                            .bg(tokens.separator_color()),
                    )
                    .into_any_element();
            }
            Entry::Item(item) => (
                item.text.clone(),
                item.icon,
                item.shortcut.clone(),
                item.disabled,
                item.toggle_id()
                    .and_then(|id| actions::toggle_state(id, cx))
                    .unwrap_or(item.checked),
                false,
            ),
            Entry::Submenu {
                text,
                icon,
                disabled,
                ..
            } => (text.clone(), *icon, None, *disabled, false, true),
        };
        let selected = self.selected == Some(ix) && !disabled;
        let foreground = if disabled {
            tokens.disabled_foreground()
        } else if selected {
            tokens.selection_foreground()
        } else {
            tokens.foreground()
        };
        let accelerator = if selected {
            tokens.selection_foreground()
        } else if disabled {
            tokens.disabled_foreground()
        } else {
            tokens.accelerator_foreground()
        };
        let icon = icon
            .filter(|_| {
                crate::AppearanceOptions::get(cx).enabled(crate::AppearanceOption::MenuIcons)
            })
            .or(checked.then_some(icons::actions::CHECKED));
        let main = self.kind == MenuKind::Main;
        let entity = cx.entity().downgrade();
        let row = div()
            .id(SharedString::from(format!("menu-item:{text}")))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(text.clone())
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.item_height(), cx))
            .pt(ij_px(outer.top, cx))
            .pb(ij_px(outer.bottom, cx))
            .pl(ij_px(outer.left, cx))
            .pr(ij_px(outer.right, cx))
            .on_hover({
                let entity = entity.clone();
                move |hovered, window, cx| {
                    if !*hovered {
                        return;
                    }
                    _ = entity.update(cx, |menu, cx| menu.hover(ix, window, cx));
                }
            })
            .when(!disabled, |this| {
                this.on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    _ = entity.update(cx, |menu, cx| menu.activate(ix, window, cx));
                })
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .size_full()
                    .pl(ij_px(inner.left, cx))
                    .pr(ij_px(inner.right, cx))
                    .rounded(ij_radius(tokens.selection_arc(), cx))
                    .when(selected, |this| this.bg(tokens.selection_background()))
                    .text_color(foreground)
                    .whitespace_nowrap()
                    // The icon column: always there, as Swing reserves it
                    // for every item of a menu with icons.
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(icon_column)
                            .when_some(icon, |this, icon| this.child(IjIcon::new(icon))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(ij_px(tokens.icon_gap(), cx))
                            .child(text),
                    )
                    .when_some(shortcut, |this, shortcut| {
                        this.child(
                            div()
                                .flex_none()
                                .ml(ij_px(tokens.accelerator_gap(), cx))
                                .when(main, |this| {
                                    this.mr(ij_px(tokens.main_accelerator_right_gap(), cx))
                                })
                                .text_color(accelerator)
                                .child(shortcut),
                        )
                    })
                    .when(submenu, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .ml(ij_px(tokens.accelerator_gap(), cx))
                                .child(IjIcon::new(icons::general::CHEVRON_RIGHT)),
                        )
                    })
                    .children(self.render_submenu(ix, outer, window, cx)),
            );
        row.a11y_disabled(disabled).into_any_element()
    }

    /// The open submenu of row `ix`, beside the row and level with it:
    /// its first item's top on this row's top. It opens on the right, or
    /// on the left when the window has no room for it on the right, as
    /// Swing's `JMenu.getPopupMenuOrigin` places it.
    fn render_submenu(
        &self,
        ix: usize,
        outer: IjInsets,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let open = self.submenu.as_ref().filter(|open| open.ix == ix)?;
        let tokens = cx.ij_tokens().menu();
        let border = match self.kind {
            MenuKind::Main => tokens.main_border_insets(),
            MenuKind::Context => tokens.popup_border_insets(),
        };
        // The submenu's width is known once it has been laid out; until
        // then it opens on the right.
        let width = open.menu.read(cx).bounds.size.width;
        let on_left = self.bounds.right() + width > window.viewport_size().width
            && self.bounds.left() - width >= Pixels::ZERO;
        let anchor = div().absolute().top(-ij_px(border.top + outer.top, cx));
        let (anchor, corner) = if on_left {
            (
                anchor.left(-ij_px(outer.left + border.left, cx)),
                Anchor::TopRight,
            )
        } else {
            (
                anchor.right(-ij_px(outer.right + border.right, cx)),
                Anchor::TopLeft,
            )
        };
        Some(
            anchor
                .child(
                    deferred(
                        anchored()
                            .anchor(corner)
                            .snap_to_window()
                            .child(div().occlude().child(open.menu.clone())),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }
}

impl Render for IjMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().menu();
        let popup = *cx.ij_tokens().popup();
        let border = match self.kind {
            MenuKind::Main => tokens.main_border_insets(),
            MenuKind::Context => tokens.popup_border_insets(),
        };
        let line = popup.border_width();
        let entity = cx.entity().downgrade();
        let rows: Vec<AnyElement> = (0..self.entries.len())
            .filter(|ix| self.is_shown(*ix))
            .map(|ix| self.render_entry(ix, window, cx))
            .collect();
        div()
            .id("ij-menu")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select_first(cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                this.select_row(this.entries.iter().rposition(Entry::is_selectable), cx);
            }))
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_cancel))
            .on_mouse_down_out(cx.listener(Self::on_mouse_down_out))
            .occlude()
            .flex()
            .flex_col()
            // The border is part of the insets, as Swing's border is.
            .pt(ij_px_f(border.top as f32 - line, cx))
            .pb(ij_px_f(border.bottom as f32 - line, cx))
            .pl(ij_px_f(border.left as f32 - line, cx))
            .pr(ij_px_f(border.right as f32 - line, cx))
            .bg(tokens.background())
            .border(ij_px_f(line, cx))
            .border_color(tokens.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .shadow_lg()
            .text_size(ui_font_size(0, cx))
            .text_color(tokens.foreground())
            .max_h(window.viewport_size().height - ij_px(border.top + border.bottom, cx))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _, _, cx| this.close_submenu(cx)))
            .children(rows)
            .on_prepaint(move |bounds, _, cx| {
                _ = entity.update(cx, |menu, cx| {
                    if menu.bounds.size == bounds.size {
                        menu.bounds = bounds;
                        return;
                    }
                    menu.bounds = bounds;
                    // The parent places this submenu by its width.
                    if let Some(parent) = menu.parent.as_ref().and_then(WeakEntity::upgrade) {
                        parent.update(cx, |_, cx| cx.notify());
                    }
                });
            })
    }
}

/// The overlay hosting the context menu of a window.
pub struct MenuLayer {
    open: Option<OpenMenu>,
}

struct OpenMenu {
    position: Point<Pixels>,
    menu: Entity<IjMenu>,
    _dismiss: Subscription,
}

impl RootPlugin for MenuLayer {
    fn has_open_layers(&self, _: &App) -> bool {
        self.open.is_some()
    }
}

impl Render for MenuLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.open {
            Some(open) => deferred(
                anchored()
                    .position(open.position)
                    .snap_to_window()
                    .child(div().occlude().child(open.menu.clone())),
            )
            .into_any_element(),
            None => div().into_any_element(),
        }
    }
}

/// Opens a context menu at `position` (window coordinates), replacing any
/// open one. Its actions go to the view focused now, which gets the focus
/// back when the menu closes. Nothing opens when `build` adds no items.
pub fn open_context_menu(
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(IjMenu, &mut Window, &mut Context<IjMenu>) -> IjMenu,
) {
    let Some(layer) = window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<MenuLayer>())
    else {
        // Windows opened before `ij_ui::init` have no layer.
        return;
    };
    let previous = window.focused(cx);
    let menu = IjMenu::build(MenuKind::Context, window, cx, |menu, window, cx| {
        let menu = match &previous {
            Some(focus) => menu.action_context(focus.clone()),
            None => menu,
        };
        build(menu, window, cx)
    });
    if menu.read(cx).is_empty() {
        return;
    }
    let focus = menu.read(cx).focus_handle.clone();
    focus.focus(window, cx);
    let position = point(position.x, position.y);
    layer.update(cx, |layer, cx| {
        let dismiss = cx.subscribe_in(
            &menu,
            window,
            move |layer: &mut MenuLayer, menu, _: &DismissEvent, window, cx| {
                // Give the focus back unless choosing an item moved it.
                if menu.read(cx).focus_handle.contains_focused(window, cx)
                    && let Some(previous) = &previous
                {
                    previous.focus(window, cx);
                }
                layer.open = None;
                cx.notify();
            },
        );
        layer.open = Some(OpenMenu {
            position,
            menu,
            _dismiss: dismiss,
        });
        cx.notify();
    });
}

/// Whether a context menu is open in `window`.
pub fn is_context_menu_open(window: &Window, cx: &App) -> bool {
    window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<MenuLayer>())
        .is_some_and(|layer| layer.read(cx).open.is_some())
}

/// The open context menu of `window`, if any.
pub fn open_context_menu_entity(window: &Window, cx: &App) -> Option<Entity<IjMenu>> {
    window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<MenuLayer>())
        .and_then(|layer| layer.read(cx).open.as_ref().map(|open| open.menu.clone()))
}
