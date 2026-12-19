//! The IntelliJ controls the Settings pages are built from: push buttons,
//! check boxes, read-only combo boxes, comments and group titles, painted
//! with the Darcula/Islands look (`DarculaButtonUI`, `DarculaCheckBoxUI`,
//! `DarculaComboBoxUI`, `TitledSeparator`).

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Entity, FontWeight, IntoElement, SharedString, Window,
    div,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};

/// How strongly a disabled icon is drawn; IntelliJ paints a grayed copy.
pub(crate) const DISABLED_OPACITY: f32 = 0.5;

pub(crate) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ToggleHandler = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// The label font, `offset` points from the UI font size.
pub(crate) fn ui_font(offset: i32, cx: &App) -> gpui_kit::Pixels {
    ij_px(UI_FONT_SIZE + offset, cx)
}

/// An IntelliJ push button (`DarculaButtonUI`), plain or default.
#[derive(IntoElement)]
pub(crate) struct PushButton {
    id: ElementId,
    label: SharedString,
    default: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl PushButton {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            default: false,
            disabled: false,
            on_click: None,
        }
    }

    pub(crate) fn default_button(mut self) -> Self {
        self.default = true;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for PushButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().button();
        let component = *cx.ij_tokens().component();
        let margin = cx.ij_tokens().welcome().button_insets();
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
            .text_size(ui_font(0, cx))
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

/// An IntelliJ check box (`DarculaCheckBoxUI`): the square, then the label.
#[derive(IntoElement)]
pub(crate) struct CheckBox {
    id: ElementId,
    label: Option<SharedString>,
    checked: bool,
    disabled: bool,
    on_click: Option<ToggleHandler>,
}

impl CheckBox {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            checked: false,
            disabled: false,
            on_click: None,
        }
    }

    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` with the new state when the box is toggled.
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let focus = cx.ij_tokens().component().focus_color();
        let checked = self.checked;
        let disabled = self.disabled;
        let on_click = self.on_click;
        let (background, border) = if checked {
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
        let label = self.label.clone().unwrap_or_default();
        BaseButton::new(self.id)
            .accessibility_label(label)
            .disabled(disabled)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(ij_px(tokens.check_box_row_height(), cx))
            .text_color(if disabled {
                text.disabled_foreground()
            } else {
                text.foreground()
            })
            .on_click(move |_, window, cx| {
                if !disabled && let Some(handler) = &on_click {
                    handler(&!checked, window, cx);
                }
            })
            .child(
                div()
                    .flex_none()
                    .w(ij_px(tokens.check_box_indent(), cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(ij_px(tokens.check_box_size(), cx))
                            .rounded(ij_radius(tokens.check_box_arc(), cx))
                            .border(ij_px_f(1., cx))
                            .border_color(border)
                            .bg(background)
                            .when(checked, |this| {
                                this.child(
                                    Icon::new(icons::actions::CHECKED)
                                        .size(ij_px(tokens.check_box_size(), cx))
                                        .text_color(mark),
                                )
                            }),
                    ),
            )
            .focus_visible(move |style| style.border_color(focus))
            .when_some(self.label, |this, label| {
                this.child(div().whitespace_nowrap().child(label))
            })
    }
}

/// An IntelliJ radio button (`DarculaRadioButtonUI` with the expUI
/// `radio.svg` icons): the circle in the check box's icon cell, then the
/// label.
#[derive(IntoElement)]
pub(crate) struct RadioButton {
    id: ElementId,
    label: SharedString,
    checked: bool,
    on_click: Option<ClickHandler>,
}

impl RadioButton {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked: false,
            on_click: None,
        }
    }

    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for RadioButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let focus = cx.ij_tokens().component().focus_color();
        let checked = self.checked;
        let on_click = self.on_click;
        let (background, border) = if checked {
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
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(ij_px(tokens.check_box_row_height(), cx))
            .text_color(text.foreground())
            .on_click(move |event, window, cx| {
                if let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(
                div()
                    .flex_none()
                    .w(ij_px(tokens.check_box_indent(), cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(ij_px(tokens.check_box_size(), cx))
                            .rounded_full()
                            .border(ij_px_f(1., cx))
                            .border_color(border)
                            .bg(background)
                            .when(checked, |this| {
                                this.child(
                                    div()
                                        .size(ij_px(tokens.radio_dot_size(), cx))
                                        .rounded_full()
                                        .bg(tokens.check_box_selected_foreground()),
                                )
                            }),
                    ),
            )
            .focus_visible(move |style| style.border_color(focus))
            .child(div().whitespace_nowrap().child(self.label))
    }
}

/// A text field (`DarculaTextFieldUI` with the New UI border): the label
/// font, 28 high inside its focus room, the text inset by the New UI
/// margins.
pub(crate) fn text_field(
    input: &Entity<InputState>,
    id: impl Into<ElementId>,
    enabled: bool,
    cx: &App,
) -> Input {
    let settings = *cx.ij_tokens().settings();
    let component = *cx.ij_tokens().component();
    let margin = component.text_field_margin();
    Input::new(input)
        .id(id)
        .disabled(!enabled)
        .h(ij_px(settings.combo_height(), cx))
        .pl(ij_px(margin.left - component.focus_width(), cx))
        .pr(ij_px(margin.right - component.focus_width(), cx))
        .text_size(ui_font(0, cx))
        .rounded(ij_radius(component.arc() * 2, cx))
        // A disabled field shows the panel through it, and a dimmer line
        // (`DarculaTextFieldUI.paintBackground`, `DarculaTextBorder`).
        .map(|this| {
            if enabled {
                this.bg(component.text_field_background())
                    .border_color(component.border_color())
            } else {
                this.bg(IjColor::TRANSPARENT)
                    .border_color(component.disabled_border_color())
                    .text_color(cx.ij_tokens().text().disabled_foreground())
            }
        })
}

/// A Kotlin UI DSL row of a check box or radio button: its height, the
/// children centered on it.
pub(crate) fn check_row(cx: &App) -> gpui_kit::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(ij_px(cx.ij_tokens().settings().check_box_row_height(), cx))
        .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
}

/// A Kotlin UI DSL row holding a text field: the field's 34 with its focus
/// room, the children centered on it.
pub(crate) fn field_row(cx: &App) -> gpui_kit::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(ij_px(cx.ij_tokens().settings().text_field_row_height(), cx))
        .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
}

/// A Kotlin UI DSL `group(title)`: the titled separator, then `rows`
/// indented by `horizontalIndent` and `verticalComponentGap` apart. A
/// group after another keeps `verticalMediumGap` and the title's own
/// padding above its title (measured 23 from the row before).
pub(crate) fn group(title: &'static str, first: bool, cx: &App) -> gpui_kit::Div {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_col()
        .when(!first, |this| {
            this.mt(ij_px(
                tokens.group_gap() + tokens.group_title_bottom_gap(),
                cx,
            ))
        })
        .child(group_title(title, cx))
}

/// The rows of a group, or of a nested level: one `horizontalIndent` to
/// the right, `verticalComponentGap` apart.
pub(crate) fn indented_rows(cx: &App) -> gpui_kit::Div {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_col()
        .pl(ij_px(tokens.check_box_indent(), cx))
        .gap(ij_px(tokens.row_gap(), cx))
}

/// A non-editable combo box (`DarculaComboBoxUI`) showing `value` and an
/// optional dim `hint`, with the arrow at the end.
#[derive(IntoElement)]
pub(crate) struct ComboField {
    id: ElementId,
    value: SharedString,
    hint: Option<SharedString>,
    width: gpui_kit::Pixels,
    editable: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl ComboField {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        width: gpui_kit::Pixels,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            hint: None,
            width,
            editable: false,
            disabled: false,
            on_click: None,
        }
    }

    /// Draws the arrow in its own button, as an editable combo box does.
    pub(crate) fn editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    pub(crate) fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for ComboField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let component = *cx.ij_tokens().component();
        let text = *cx.ij_tokens().text();
        let margin = component.text_field_margin();
        let disabled = self.disabled;
        let editable = self.editable;
        let on_click = self.on_click;
        let border = if disabled {
            component.disabled_border_color()
        } else {
            component.border_color()
        };
        BaseButton::new(self.id)
            .accessibility_label(self.value.clone())
            .disabled(disabled)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .w(self.width)
            .h(ij_px(tokens.combo_height(), cx))
            .pl(ij_px(margin.left, cx))
            .when(!editable, |this| this.pr(ij_px(margin.right, cx)))
            .rounded(ij_radius(component.arc() * 2, cx))
            .border(ij_px_f(1., cx))
            .border_color(border)
            .when(!disabled, |this| this.bg(tokens.combo_background()))
            .text_color(if disabled {
                text.disabled_foreground()
            } else {
                text.foreground()
            })
            .whitespace_nowrap()
            .on_click(move |event, window, cx| {
                if !disabled && let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .child(self.value)
                    .when_some(self.hint, |this, hint| {
                        this.child(div().text_color(text.info_foreground()).child(hint))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h_full()
                    .items_center()
                    .when(editable, |this| {
                        this.px(ij_px(margin.right, cx))
                            .border_l(ij_px_f(1., cx))
                            .border_color(border)
                    })
                    .when(disabled, |this| this.opacity(DISABLED_OPACITY))
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN).size(IconSize::Small)),
            )
    }
}

/// A comment under a control: small, dim text, one child per line.
pub(crate) fn comment(lines: &[&'static str], cx: &App) -> AnyElement {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_col()
        .mt(ij_px(tokens.comment_top_gap(), cx))
        .mb(ij_px(tokens.comment_bottom_gap(), cx))
        .text_size(ui_font(tokens.comment_font_size_offset(), cx))
        .line_height(ij_px(tokens.comment_line_height(), cx))
        .text_color(cx.ij_tokens().text().info_foreground())
        .children(
            lines
                .iter()
                .map(|line| div().whitespace_nowrap().child(*line)),
        )
        .into_any_element()
}

/// `element` on a row of its own, at the start: a check box or radio
/// button in a column, which would otherwise stretch.
pub(crate) fn line(element: impl IntoElement) -> gpui_kit::Div {
    div().flex().flex_row().items_center().child(element)
}

/// A group title with the line after it (`TitledSeparator`).
pub(crate) fn group_title(title: &'static str, cx: &App) -> AnyElement {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(ij_px(tokens.group_title_height(), cx))
        .mb(ij_px(tokens.group_title_bottom_gap(), cx))
        .gap(ij_px(tokens.group_title_gap(), cx))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::NORMAL)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .h(ij_px_f(1., cx))
                .bg(cx.ij_tokens().separator().color()),
        )
        .into_any_element()
}
