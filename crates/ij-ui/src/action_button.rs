//! [`ActionButton`]: the square icon button of toolbars and tool window
//! headers.

use std::rc::Rc;

use actions::{ActionId, RunAction};
use gpui_kit::IntoElement;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::base::Selectable;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, Anchor, AnyElement, App, ClickEvent, Context, ElementId, SharedString, Window,
    div, svg,
};
use ij_assets::{IconKey, IconSize, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::menu::{MenuBuilder, menu_popover};
use crate::style::{ButtonLook, Highlight, apply_look};
use crate::tooltip::IjTooltip;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A square icon button, painted like IntelliJ's `IdeaActionButtonLook`: no
/// background at rest, a rounded fill on hover and press, and the pressed
/// fill while selected (a toggled action).
///
/// The button is 22×22 with a 16px icon; [`Self::icon_size`] switches to the
/// 20px icon set. Bound to an action with [`Self::action`], a click
/// dispatches [`RunAction`] and the tooltip shows the action's shortcut from
/// the active keymap.
///
/// ```no_run
/// use ij_assets::icons;
/// use ij_ui::ActionButton;
///
/// let hide = ActionButton::new("hide-project", icons::general::HIDE).tooltip("Hide");
/// let settings = ActionButton::new("settings", icons::general::SETTINGS).action("ShowSettings");
/// ```
#[derive(IntoElement)]
pub struct ActionButton {
    id: ElementId,
    icon: IconKey,
    icon_size: IconSize,
    tooltip: Option<SharedString>,
    shortcut: Option<SharedString>,
    action: Option<ActionId>,
    selected: bool,
    disabled: bool,
    dropdown: bool,
    highlight: Highlight,
    on_click: Option<ClickHandler>,
    popup_menu: Option<(Anchor, MenuBuilder)>,
}

impl ActionButton {
    /// A button showing `icon`.
    pub fn new(id: impl Into<ElementId>, icon: IconKey) -> Self {
        Self {
            id: id.into(),
            icon,
            icon_size: IconSize::Small,
            tooltip: None,
            shortcut: None,
            action: None,
            selected: false,
            disabled: false,
            dropdown: false,
            highlight: Highlight::None,
            on_click: None,
            popup_menu: None,
        }
    }

    /// Draws the icon at `size`; the button grows by the same amount.
    pub fn icon_size(mut self, size: IconSize) -> Self {
        self.icon_size = size;
        self
    }

    /// The tooltip title. Bound to an action, the action's text is the
    /// default.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// A shortcut shown in the tooltip. Bound to an action, the active
    /// keymap supplies it.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Binds the button to an action: a click dispatches [`RunAction`] for
    /// `id`, after any [`Self::on_click`] handler.
    pub fn action(mut self, id: impl Into<ActionId>) -> Self {
        self.action = Some(id.into());
        self
    }

    /// Shows the button toggled on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Disables the button: a dimmed icon, no pointer feedback, no clicks.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the icon with the corner arrow of a button that opens a menu
    /// (`LayeredIcon.GEAR_WITH_DROPDOWN`, `EDIT_WITH_DROPDOWN`:
    /// `AllIcons.General.Dropdown` over the icon).
    pub fn dropdown(mut self, dropdown: bool) -> Self {
        self.dropdown = dropdown;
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

    /// Opens a popup menu below the button on click, built by `builder`
    /// each time it opens. The button keeps its pressed look while the menu
    /// is open (`ActionButton` with a popup group, `isPopupShowing`).
    pub fn popup_menu(
        self,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.popup_menu_with_anchor(Anchor::TopLeft, builder)
    }

    /// [`Self::popup_menu`], with the menu's `anchor` corner placed at the
    /// matching corner below the button: `Anchor::TopRight` for a button at
    /// the right edge.
    pub fn popup_menu_with_anchor(
        mut self,
        anchor: Anchor,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.popup_menu = Some((anchor, Rc::new(builder)));
        self
    }
}

impl Selectable for ActionButton {
    fn selected(self, selected: bool) -> Self {
        ActionButton::selected(self, selected)
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl RenderOnce for ActionButton {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // A disabled button opens nothing.
        match self.popup_menu.take().filter(|_| !self.disabled) {
            Some((anchor, builder)) => {
                let id = self.id.clone();
                menu_popover(id, anchor, self, builder, window, cx).into_any_element()
            }
            None => self.render_button(window, cx),
        }
    }
}

impl ActionButton {
    fn render_button(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let tokens = cx.ij_tokens().action_button();
        let look = ButtonLook {
            hover: tokens.hover_background(),
            pressed: tokens.pressed_background(),
            selected: tokens.pressed_background(),
            radius: ij_radius(tokens.arc(), cx),
        };
        // `ActionToolbar.DEFAULT_MINIMUM_BUTTON_SIZE` fits a 16px icon; a
        // 20px icon grows the button by the icon difference.
        let grow = (IconSize::Toolbar.base_size() - IconSize::Small.base_size()) as i32;
        let extra = if self.icon_size == IconSize::Toolbar {
            grow
        } else {
            0
        };
        let size = tokens.size();
        let tooltip = match (&self.action, self.tooltip.clone()) {
            (Some(action), title) => Some(IjTooltip::for_action(action.as_str(), title, cx)),
            (None, Some(title)) => Some(IjTooltip::new(title)),
            (None, None) => None,
        }
        .map(|tooltip| match self.shortcut.clone() {
            Some(shortcut) => tooltip.shortcut(shortcut),
            None => tooltip,
        });
        let accessibility_label = tooltip.as_ref().map(|tooltip| tooltip.title().clone());
        let on_click = self.on_click;
        let action = self.action;
        let disabled = self.disabled;

        apply_look(
            BaseButton::new(self.id),
            look,
            self.highlight,
            self.selected,
            disabled,
            cx,
        )
        .disabled(disabled)
        .selected(self.selected)
        .w(ij_px(size.width + extra, cx))
        .h(ij_px(size.height + extra, cx))
        .flex_none()
        .when_some(accessibility_label, |this, label| {
            this.accessibility_label(label)
        })
        .when_some(tooltip, |this, tooltip| {
            this.tooltip(move |window, cx| tooltip.clone().build(window, cx))
        })
        .on_click(move |event, window, cx| {
            if let Some(handler) = &on_click {
                handler(event, window, cx);
            }
            if let Some(action) = &action {
                window.dispatch_action(RunAction::new(action.clone()).boxed_clone(), cx);
            }
        })
        .when(self.dropdown, |this| {
            // The arrow is a 16px layer with its triangle in the corner,
            // over the icon.
            this.relative().child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(IjIcon::new(ij_assets::icons::general::DROPDOWN)),
            )
        })
        .map(|this| {
            if disabled {
                // IntelliJ paints a grayed copy (`IconLoader.getDisabledIcon`);
                // the icon's shape in the disabled icon color stands in for it,
                // as in `ToolbarButton`.
                this.child(
                    svg()
                        .path(self.icon.asset_path(
                            self.icon_size,
                            gpui_kit::component::ActiveTheme::theme(cx).mode,
                        ))
                        .size(self.icon_size.pixels(window.rem_size()))
                        .flex_none()
                        .text_color(cx.ij_tokens().action_button().disabled_icon_color()),
                )
            } else {
                this.child(IjIcon::new(self.icon).size(self.icon_size))
            }
        })
        .into_any_element()
    }
}
