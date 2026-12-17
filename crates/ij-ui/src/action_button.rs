//! [`ActionButton`]: the square icon button of toolbars and tool window
//! headers.

use std::rc::Rc;

use actions::{ActionId, RunAction};
use gpui_kit::IntoElement;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{Action as _, App, ClickEvent, ElementId, SharedString, Window, div};
use ij_assets::{IconKey, IconSize, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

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
    highlight: Highlight,
    on_click: Option<ClickHandler>,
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
            highlight: Highlight::None,
            on_click: None,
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

impl RenderOnce for ActionButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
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
        .child(
            div()
                .when(disabled, |this| this.opacity(DISABLED_ICON_OPACITY))
                .child(IjIcon::new(self.icon).size(self.icon_size)),
        )
    }
}

/// How strongly a disabled icon is drawn. IntelliJ paints a grayed copy
/// (`IconLoader.getDisabledIcon`); half opacity stands in for it.
pub(crate) const DISABLED_ICON_OPACITY: f32 = 0.5;
