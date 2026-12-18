//! [`ToolbarButton`]: buttons of the main toolbar in the window header.

use std::rc::Rc;

use actions::{ActionId, RunAction};
use gpui_kit::IntoElement;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{Action as _, App, ClickEvent, ElementId, Hsla, SharedString, Window, div, svg};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

use crate::style::{ButtonLook, Highlight, apply_look, ui_font_size};
use crate::tooltip::IjTooltip;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Icon,
    Widget,
}

/// A main toolbar button, drawn on the header background.
///
/// - [`Self::icon`]: a 30×30 button with a 20px icon (`MainToolbar.Button.*`),
///   such as Run, Debug, Search Everywhere, or Settings.
/// - [`Self::widget`]: a toolbar combo (`MainToolbar.Dropdown.*`) with an
///   optional icon, text, and a chevron, such as the project, VCS, and run
///   configuration widgets.
///
/// ```no_run
/// use ij_assets::{IconSize, icons};
/// use ij_ui::ToolbarButton;
///
/// let run = ToolbarButton::icon("run", icons::run::RUN).tooltip("Run");
/// let branch = ToolbarButton::widget("vcs", "main").leading_icon(icons::toolwindows::VCS, IconSize::Small);
/// ```
#[derive(IntoElement)]
pub struct ToolbarButton {
    id: ElementId,
    kind: Kind,
    icon: Option<(IconKey, IconSize)>,
    label: Option<SharedString>,
    chevron: bool,
    tooltip: Option<SharedString>,
    action: Option<ActionId>,
    selected: bool,
    disabled: bool,
    highlight: Highlight,
    fill: Option<Hsla>,
    badge: Option<Hsla>,
    on_click: Option<ClickHandler>,
}

impl ToolbarButton {
    fn base(id: ElementId, kind: Kind) -> Self {
        Self {
            id,
            kind,
            icon: None,
            label: None,
            chevron: kind == Kind::Widget,
            tooltip: None,
            action: None,
            selected: false,
            disabled: false,
            highlight: Highlight::None,
            fill: None,
            badge: None,
            on_click: None,
        }
    }

    /// An icon-only button with a 20px icon.
    pub fn icon(id: impl Into<ElementId>, icon: IconKey) -> Self {
        let mut button = Self::base(id.into(), Kind::Icon);
        button.icon = Some((icon, IconSize::Toolbar));
        button
    }

    /// A widget showing `label` and a chevron.
    pub fn widget(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let mut button = Self::base(id.into(), Kind::Widget);
        button.label = Some(label.into());
        button
    }

    /// The icon before a widget's text.
    pub fn leading_icon(mut self, icon: IconKey, size: IconSize) -> Self {
        self.icon = Some((icon, size));
        self
    }

    /// Shows or hides a widget's chevron. Widgets show it by default.
    pub fn chevron(mut self, chevron: bool) -> Self {
        self.chevron = chevron;
        self
    }

    /// The tooltip title.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Binds the button to an action: a click dispatches [`RunAction`].
    pub fn action(mut self, id: impl Into<ActionId>) -> Self {
        self.action = Some(id.into());
        self
    }

    /// Shows the button toggled on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Disables the button. A disabled button draws its icon as a one-color
    /// shape in the disabled icon color and its text in the disabled
    /// foreground, so give it a stroke icon (`icons::run::RUN_STROKE`).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Pins the hover or pressed look, as while the widget's popup is open.
    pub fn highlight(mut self, highlight: Highlight) -> Self {
        self.highlight = highlight;
        self
    }

    /// Fills the button with `color` and paints its icon in
    /// `RunWidget.runningIconColor`, as the Run widget's Stop button and the
    /// button of an executor with a live process
    /// (`RunWidgetButtonLook.getStateBackground`).
    pub fn fill(mut self, color: Option<Hsla>) -> Self {
        self.fill = color;
        self
    }

    /// Puts a dot of `color` on the leading icon's top right corner, in a
    /// ring cut out of the icon (`withIconBadge`, `BadgeDotProvider`): the
    /// live indicator of a running configuration.
    pub fn badge(mut self, color: Option<Hsla>) -> Self {
        self.badge = color;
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

impl RenderOnce for ToolbarButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().main_toolbar();
        let widget = self.kind == Kind::Widget;
        let look = if widget {
            ButtonLook {
                hover: tokens.dropdown_hover_background(),
                pressed: tokens.dropdown_pressed_background(),
                selected: tokens.dropdown_pressed_background(),
                radius: ij_radius(tokens.dropdown_arc(), cx),
            }
        } else {
            ButtonLook {
                hover: tokens.button_hover_background(),
                pressed: tokens.button_pressed_background(),
                selected: tokens.button_pressed_background(),
                radius: ij_radius(tokens.button_arc(), cx),
            }
        };
        let size = tokens.button_size();
        let tooltip = match (&self.action, self.tooltip.clone()) {
            (Some(action), title) => Some(IjTooltip::for_action(action.as_str(), title, cx)),
            (None, Some(title)) => Some(IjTooltip::new(title)),
            (None, None) => None,
        };
        let accessibility_label = tooltip
            .as_ref()
            .map(|tooltip| tooltip.title().clone())
            .or_else(|| self.label.clone());
        let on_click = self.on_click;
        let action = self.action;
        let disabled = self.disabled;
        let gap = ij_px(tokens.dropdown_icon_text_gap(), cx);
        let chevron_gap = ij_px(tokens.dropdown_chevron_gap(), cx);
        let insets = tokens.dropdown_insets();
        let disabled_icon = cx.ij_tokens().action_button().disabled_icon_color();
        let mode = cx.theme().mode;
        let has_icon = self.icon.is_some();
        let fill = self.fill.filter(|_| !disabled);
        let fill_icon = tokens.run_running_icon_color();
        let badge = self.badge;
        let behind = tokens.background();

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
        .h(ij_px(size.height, cx))
        .flex_none()
        .map(|this| {
            if widget {
                // The border insets hold the 2px focus ring that
                // `apply_look` reserves, so the padding is what remains.
                let ring = cx.ij_tokens().component().focus_width();
                this.pl(ij_px(insets.left - ring, cx))
                    .pr(ij_px(insets.right - ring, cx))
                    .when(tokens.dropdown_max_width() > 0, |this| {
                        this.max_w(ij_px(tokens.dropdown_max_width(), cx))
                    })
            } else {
                this.w(ij_px(size.width, cx))
            }
        })
        .text_size(ui_font_size(tokens.font_size_offset(), cx))
        .text_color(tokens.foreground())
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
        .when_some(fill, |this, fill| {
            this.bg(fill).hover(move |style| style.bg(fill))
        })
        .when_some(self.icon, |this, (icon, size)| {
            let icon_size = size.pixels(window.rem_size());
            let icon_element = if disabled || fill.is_some() {
                // IntelliJ paints the disabled variant of the icon; the
                // one-color shape of the stroke icon stands in for it. On a
                // fill, the icon is painted in the running icon color.
                svg()
                    .path(icon.asset_path(size, mode))
                    .size(icon_size)
                    .flex_none()
                    .text_color(if disabled { disabled_icon } else { fill_icon })
                    .into_any_element()
            } else {
                IjIcon::new(icon).size(size).into_any_element()
            };
            match badge {
                Some(color) => {
                    let notification = *cx.ij_tokens().notification();
                    let unit = size.base_size() / 20.;
                    let radius = notification.badge_dot_radius() * unit;
                    let ring = radius + notification.badge_border() * unit;
                    let center_x = notification.badge_dot_x() * unit;
                    let center_y = notification.badge_dot_y() * unit;
                    let dot = |r: f32, color: Hsla| {
                        div()
                            .absolute()
                            .left(ij_px_f(center_x - r, cx))
                            .top(ij_px_f(center_y - r, cx))
                            .size(ij_px_f(r * 2., cx))
                            .rounded_full()
                            .bg(color)
                    };
                    this.child(
                        div()
                            .relative()
                            .flex_none()
                            .size(icon_size)
                            .child(icon_element)
                            .child(dot(ring, behind.into()))
                            .child(dot(radius, color)),
                    )
                }
                None => this.child(icon_element),
            }
        })
        .when_some(self.label, |this, label| {
            this.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(has_icon, |this| this.ml(gap))
                    .child(label),
            )
        })
        .when(widget && self.chevron, |this| {
            // `ToolbarComboButtonUI.BEFORE_CHEVRON_GAP`.
            this.child(
                div()
                    .flex_none()
                    .ml(chevron_gap)
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
            )
        })
    }
}
