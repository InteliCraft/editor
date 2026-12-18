//! Appearance & Behavior › File Colors (`FileColorsConfigurable`): a
//! background per scope for the Project view and the editor tabs.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, Window, div};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::ActionButton;

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::sections::{FileColor, FileColorRule, FileColorSettings};
use crate::widgets::{CheckBox, PushButton, comment, line};

/// The field a new scope is typed into.
pub(crate) const NEW_SCOPE: &str = "settings-file-colors-new-scope";

/// The color combo box of the rule at `index`.
pub fn rule_color_id(index: usize) -> SharedString {
    element_id("settings-file-color", &index.to_string())
}

impl SettingsDialog {
    pub(crate) fn create_file_color_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text_input(NEW_SCOPE, "", window, cx, |_, _| {});
        if let Some(input) = self.input(NEW_SCOPE) {
            input.update(cx, |input, cx| {
                input.set_placeholder(
                    "Tests, Non-Project Files, or a pattern such as docs/**",
                    window,
                    cx,
                )
            });
        }
        self.rebuild_file_color_choices(window, cx);
    }

    /// One color combo box per rule, after the rules changed.
    fn rebuild_file_color_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<SharedString> = FileColor::ALL
            .iter()
            .map(|color| SharedString::from(color.name()))
            .collect();
        let rules = self.pending.file_colors.rules.clone();
        for (index, rule) in rules.iter().enumerate() {
            let selected = FileColor::ALL.iter().position(|color| *color == rule.color);
            self.choice(
                rule_color_id(index),
                labels.clone(),
                selected,
                window,
                cx,
                move |settings, picked| {
                    if let Some(rule) = settings.file_colors.rules.get_mut(index) {
                        rule.color = FileColor::ALL[picked.min(FileColor::ALL.len() - 1)];
                    }
                },
            );
        }
    }

    /// Add: a rule for the scope typed in the field, yellow.
    pub fn add_file_color_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.input(NEW_SCOPE).cloned() else {
            return;
        };
        let scope = input.read(cx).value().trim().to_owned();
        if scope.is_empty()
            || self
                .pending
                .file_colors
                .rules
                .iter()
                .any(|rule| rule.scope == scope)
        {
            return;
        }
        self.pending
            .file_colors
            .rules
            .push(FileColorRule::new(scope, FileColor::Yellow));
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.rebuild_file_color_choices(window, cx);
        cx.notify();
    }

    fn file_colors_box(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        disabled: bool,
        cx: &mut Context<Self>,
        set: fn(&mut FileColorSettings, bool),
    ) -> CheckBox {
        CheckBox::new(id)
            .label(label)
            .checked(checked)
            .disabled(disabled)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                set(&mut this.pending.file_colors, *checked);
                cx.notify();
            }))
    }

    pub(crate) fn render_file_colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let colors = self.pending.file_colors.clone();
        let off = !colors.enabled;
        let combo = ij_px(tokens.combo_width(), cx) / 2.;
        let indent = ij_px(tokens.check_box_indent(), cx);
        let row = |cx: &Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                .py(ij_px(cx.ij_tokens().settings().small_gap(), cx))
                .px(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                .border_b_1()
                .border_color(cx.ij_tokens().settings().grid_color())
        };
        let mut table = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(cx.ij_tokens().separator().color())
            .child(
                row(cx)
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().flex_1().child("Scope"))
                    .child(div().flex_none().w(combo).child("Color"))
                    .child(div().flex_none().w(indent)),
            );
        for (index, rule) in colors.rules.iter().enumerate() {
            let swatch = project_swatch(rule.color, cx);
            let id = rule_color_id(index);
            table = table.child(
                row(cx)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .gap(ij_px(tokens.label_gap(), cx))
                            .child(
                                div()
                                    .flex_none()
                                    .size(ij_px(tokens.check_box_size(), cx))
                                    .bg(swatch),
                            )
                            .child(rule.scope.clone()),
                    )
                    .child(self.combo_box(&id, combo, cx))
                    .child(
                        ActionButton::new(
                            element_id("settings-file-color-remove", &index.to_string()),
                            icons::general::REMOVE,
                        )
                        .tooltip("Remove")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if index < this.pending.file_colors.rules.len() {
                                    this.pending.file_colors.rules.remove(index);
                                    this.rebuild_file_color_choices(window, cx);
                                    cx.notify();
                                }
                            },
                        )),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(line(self.file_colors_box(
                "settings-file-colors-enabled",
                "Enable file colors",
                colors.enabled,
                false,
                cx,
                |colors, on| colors.enabled = on,
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pl(indent)
                    .gap(ij_px(tokens.row_gap(), cx))
                    .child(line(self.file_colors_box(
                        "settings-file-colors-tabs",
                        "Use in editor tabs",
                        colors.use_in_editor_tabs,
                        off,
                        cx,
                        |colors, on| colors.use_in_editor_tabs = on,
                    )))
                    .child(line(self.file_colors_box(
                        "settings-file-colors-project-view",
                        "Use in project view",
                        colors.use_in_project_view,
                        off,
                        cx,
                        |colors, on| colors.use_in_project_view = on,
                    ))),
            )
            .child(table)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .child(
                        div().flex_1().children(
                            self.input(NEW_SCOPE)
                                .map(|input| Input::new(input).id(NEW_SCOPE)),
                        ),
                    )
                    .child(PushButton::new("settings-file-colors-add", "Add").on_click(
                        cx.listener(|this, _, window, cx| this.add_file_color_rule(window, cx)),
                    )),
            )
            .child(comment(
                &[
                    "Scopes: Tests, Non-Project Files, or a pattern over the project path",
                    "(* within a name, ** across folders). The first matching scope wins.",
                ],
                cx,
            ))
            .into_any_element()
    }
}

/// The theme's color for `color`.
fn project_swatch(color: FileColor, cx: &gpui_kit::App) -> gpui_kit::Hsla {
    let tokens = cx.ij_tokens().file_color();
    match color {
        FileColor::Yellow => tokens.yellow(),
        FileColor::Green => tokens.green(),
        FileColor::Orange => tokens.orange(),
        FileColor::Rose => tokens.rose(),
        FileColor::Violet => tokens.violet(),
        FileColor::Blue => tokens.blue(),
        FileColor::Gray => tokens.gray(),
    }
    .into()
}
