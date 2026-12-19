//! [`CheckBox`], [`PushButton`] and [`OnOffButton`]: IntelliJ's dialog controls
//! (`DarculaCheckBoxUI`, `DarculaButtonUI`), as the VCS dialogs and the
//! Settings dialog draw them. Their geometry tokens were measured for the
//! VCS dialogs and are shared by every dialog.

use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, ElementId, IntoElement, SharedString, Window, div};
use ij_assets::icons;
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};

type ToggleHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;
type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// An IntelliJ check box: the square, then an optional label.
#[derive(IntoElement)]
pub struct CheckBox {
    id: ElementId,
    label: Option<SharedString>,
    checked: bool,
    indeterminate: bool,
    on_click: Option<ToggleHandler>,
}

impl CheckBox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            checked: false,
            indeterminate: false,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Some children checked, some not: a group node.
    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    /// Runs `handler` with the requested state.
    pub fn on_click(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let vcs = *cx.ij_tokens().vcs();
        let text = *cx.ij_tokens().text();
        let focus = cx.ij_tokens().component().focus_color();
        let on = self.checked || self.indeterminate;
        let (background, border) = if on {
            (
                tokens.check_box_selected_background(),
                tokens.check_box_selected_background(),
            )
        } else {
            (
                tokens.check_box_background(),
                tokens.check_box_border_color(),
            )
        };
        let mark = tokens.check_box_selected_foreground();
        let size = ij_px(vcs.check_box_size(), cx);
        let checked = self.checked;
        let on_click = self.on_click;
        let label = self.label.clone().unwrap_or_default();
        BaseButton::new(self.id)
            .accessibility_label(label)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(ij_px(vcs.check_box_label_gap(), cx))
            .text_color(text.foreground())
            .on_click(move |_, window, cx| {
                if let Some(handler) = &on_click {
                    handler(&!checked, window, cx);
                }
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(size)
                    .rounded(ij_radius(tokens.check_box_arc(), cx))
                    .border(ij_px_f(vcs.check_box_border_width(), cx))
                    .border_color(border)
                    .bg(background)
                    .when(self.checked, |this| {
                        this.child(
                            Icon::new(icons::actions::CHECKED)
                                .size(size)
                                .text_color(mark),
                        )
                    })
                    .when(!self.checked && self.indeterminate, |this| {
                        this.child(
                            div()
                                .w(ij_px(vcs.check_box_size() / 2, cx))
                                .h(ij_px_f(vcs.check_box_dash_thickness(), cx))
                                .bg(mark),
                        )
                    }),
            )
            .focus_visible(move |style| style.border_color(focus))
            .when_some(self.label, |this, label| {
                this.child(div().whitespace_nowrap().child(label))
            })
    }
}

/// An IntelliJ push button, plain or default (the decision's primary
/// command).
#[derive(IntoElement)]
pub struct PushButton {
    id: ElementId,
    label: SharedString,
    default: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl PushButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            default: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn default_button(mut self, default: bool) -> Self {
        self.default = default;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PushButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().button();
        let component = *cx.ij_tokens().component();
        let margin = cx.ij_tokens().vcs().push_button_insets();
        let (background, foreground, border, focus) = if self.disabled {
            (
                IjColor::TRANSPARENT,
                tokens.disabled_foreground(),
                tokens.disabled_border_color(),
                component.focus_color(),
            )
        } else if self.default {
            (
                tokens.default_background(),
                tokens.default_foreground(),
                tokens.default_border_color(),
                tokens.default_focus_color(),
            )
        } else {
            (
                tokens.background(),
                tokens.foreground(),
                tokens.border_color(),
                component.focus_color(),
            )
        };
        let on_click = self.on_click;
        let disabled = self.disabled;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .disabled(disabled)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(ij_px(tokens.minimum_size().height, cx))
            .min_w(ij_px(tokens.minimum_size().width, cx))
            .pl(ij_px(margin.left, cx))
            .pr(ij_px(margin.right, cx))
            .rounded(ij_radius(tokens.arc(), cx))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .whitespace_nowrap()
            .focus_visible(move |style| style.border_color(focus))
            .on_click(move |event, window, cx| {
                if !disabled && let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(self.label)
    }
}

/// The New UI toggle switch (`OnOffButton` with `DarculaOnOffButtonUI`): a
/// pill-shaped track with a filled notch at its end when on and a ring at
/// its start when off. The plugin list and Search Everywhere's toggle
/// actions show it.
#[derive(IntoElement)]
pub struct OnOffButton {
    id: ElementId,
    on: bool,
    on_click: Option<ClickHandler>,
}

impl OnOffButton {
    /// A switch, on or off.
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            on_click: None,
        }
    }

    /// Runs `handler` on a click; the click does not reach the row under
    /// the switch.
    pub fn on_click(
        mut self,
        handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for OnOffButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let plugins = *cx.ij_tokens().plugins();
        let on = self.on;
        let on_click = self.on_click;
        let height = plugins.toggle_height();
        let (notch, inset) = if on {
            (
                plugins.toggle_on_notch(),
                (height - plugins.toggle_on_notch()) / 2,
            )
        } else {
            (
                plugins.toggle_off_notch(),
                (height - plugins.toggle_off_notch()) / 2,
            )
        };
        BaseButton::new(self.id)
            .accessibility_label(if on { "Enabled" } else { "Disabled" })
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .w(ij_px(plugins.toggle_width(), cx))
            .h(ij_px(height, cx))
            .px(ij_px(inset, cx))
            .rounded_full()
            .bg(if on {
                plugins.toggle_on_background()
            } else {
                plugins.toggle_off_background()
            })
            .map(|this| {
                if on {
                    this.justify_end()
                } else {
                    this.justify_start()
                }
            })
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                if let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(
                div()
                    .flex_none()
                    .size(ij_px(notch, cx))
                    .rounded_full()
                    .map(|this| {
                        if on {
                            this.bg(plugins.toggle_notch())
                        } else {
                            this.border(ij_px(plugins.toggle_off_stroke(), cx))
                                .border_color(plugins.toggle_notch())
                        }
                    }),
            )
    }
}
