//! Editor › General (`EditorOptionsPanel`) and Editor › Color Scheme
//! (`ColorAndFontOptions`): the options the editor follows. Soft Wraps,
//! the smart Home key, caret blinking and On Save on General; the scheme
//! and its font on Color Scheme.

use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::dialog::{SettingsDialog, form_row};
use crate::sections::StripTrailingSpaces;
use crate::widgets::{
    CheckBox, check_row, comment, field_row, group, group_title, indented_rows, text_field, ui_font,
};

pub(crate) const SOFT_WRAP_FILES: &str = "settings-soft-wrap-files";
pub(crate) const BLINK_PERIOD: &str = "settings-caret-blink-period";
pub(crate) const STRIP_ON: &str = "settings-strip-trailing-on";
pub(crate) const SCHEME: &str = "settings-color-scheme";

/// "Modified lines" and "All lines".
const STRIP_MODES: [StripTrailingSpaces; 2] =
    [StripTrailingSpaces::Modified, StripTrailingSpaces::All];

/// The text a scheme is shown with: IntelliJ calls the `Default` scheme
/// "Classic Light".
fn scheme_label(name: &str) -> String {
    match name {
        "" => "Theme default".to_owned(),
        "Default" => "Classic Light".to_owned(),
        other => other.to_owned(),
    }
}

impl SettingsDialog {
    pub(crate) fn create_editor_general_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let general = self.pending.editor_general.clone();
        self.text_input(
            SOFT_WRAP_FILES,
            &general.soft_wrap_files,
            window,
            cx,
            |settings, text| settings.editor_general.soft_wrap_files = text.to_owned(),
        );
        self.text_input(
            BLINK_PERIOD,
            &general.caret_blink_period_ms.to_string(),
            window,
            cx,
            |settings, text| {
                if let Ok(period) = text.trim().parse::<u32>()
                    && (100..=2000).contains(&period)
                {
                    settings.editor_general.caret_blink_period_ms = period;
                }
            },
        );
        let selected = STRIP_MODES
            .iter()
            .position(|mode| *mode == general.strip_trailing_spaces)
            .unwrap_or(0);
        self.choice(
            STRIP_ON,
            vec!["Modified lines".into(), "All lines".into()],
            Some(selected),
            window,
            cx,
            |settings, index| {
                if settings.editor_general.strip_trailing_spaces != StripTrailingSpaces::None {
                    settings.editor_general.strip_trailing_spaces = STRIP_MODES[index.min(1)];
                }
            },
        );
    }

    pub(crate) fn create_color_scheme_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names = ij_theme::editor_scheme_names(cx);
        // Keep the theme default distinct from an explicit override so
        // users can opt back into following theme and system changes.
        let mut names = names;
        names.push(String::new());
        let selected = names
            .iter()
            .position(|name| *name == self.pending.color_scheme.scheme);
        let labels = names
            .iter()
            .map(|name| SharedString::from(scheme_label(name)))
            .collect();
        self.choice(
            SCHEME,
            labels,
            selected,
            window,
            cx,
            move |settings, index| {
                if let Some(name) = names.get(index) {
                    settings.color_scheme.scheme = name.clone();
                }
            },
        );
    }

    fn general_box(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        cx: &mut Context<Self>,
        set: fn(&mut crate::EditorGeneralSettings, bool),
    ) -> CheckBox {
        CheckBox::new(id)
            .label(label)
            .checked(checked)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                set(&mut this.pending.editor_general, *checked);
                cx.notify();
            }))
    }

    /// The text field `id`, `width` wide or filling the row.
    fn field(&self, id: &'static str, width: Option<gpui_kit::Pixels>, cx: &App) -> AnyElement {
        div()
            .map(|this| match width {
                Some(width) => this.flex_none().w(width),
                None => this.flex_1().min_w_0(),
            })
            .children(self.input(id).map(|input| text_field(input, id, true, cx)))
            .into_any_element()
    }

    pub(crate) fn combo_box(
        &self,
        id: &str,
        width: gpui_kit::Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let component = *cx.ij_tokens().component();
        div()
            .flex_none()
            .w(width)
            .children(self.choice_select(id).map(|select| {
                Select::new(select)
                    .id(SharedString::from(id.to_owned()))
                    .h(ij_px(tokens.combo_height(), cx))
                    .text_size(ui_font(0, cx))
                    .rounded(ij_radius(component.arc() * 2, cx))
                    .bg(tokens.combo_background())
                    .border_color(component.border_color())
            }))
            .into_any_element()
    }

    pub(crate) fn render_editor_general(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let general = self.pending.editor_general.clone();
        let combo = ij_px(tokens.combo_width(), cx);
        let strip = general.strip_trailing_spaces != StripTrailingSpaces::None;
        // `textField().align(AlignX.FILL)` with its comment under it: the
        // check box keeps the field row's height, the field and the
        // comment fill the rest of the row.
        let soft_wraps = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(ij_px(tokens.label_gap(), cx))
            .child(field_row(cx).child(self.general_box(
                "settings-soft-wraps",
                "Soft-wrap these files:",
                general.soft_wraps,
                cx,
                |general, on| general.soft_wraps = on,
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(field_row(cx).child(self.field(SOFT_WRAP_FILES, None, cx)))
                    .child(comment(
                        &["Use * and ? as wildcards and ; to separate patterns"],
                        cx,
                    )),
            );
        div()
            .flex()
            .flex_col()
            .child(group("Soft Wraps", true, cx).child(indented_rows(cx).child(soft_wraps)))
            .child(
                group("Caret Movement", false, cx).child(indented_rows(cx).child(
                    check_row(cx).child(self.general_box(
                        "settings-smart-home",
                        "Home moves caret to first non-whitespace character",
                        general.smart_home,
                        cx,
                        |general, on| general.smart_home = on,
                    )),
                )),
            )
            .child(
                group("Appearance", false, cx).child(
                    indented_rows(cx).child(
                        field_row(cx)
                            .child(self.general_box(
                                "settings-caret-blinking",
                                "Caret blinking (ms):",
                                general.caret_blinking,
                                cx,
                                |general, on| general.caret_blinking = on,
                            ))
                            .child(self.field(BLINK_PERIOD, Some(combo / 3.), cx)),
                    ),
                ),
            )
            .child(
                group("On Save", false, cx).child(
                    indented_rows(cx)
                        .child(
                            field_row(cx)
                                .child(
                                    CheckBox::new("settings-strip-trailing")
                                        .label("Remove trailing spaces on:")
                                        .checked(strip)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.pending.editor_general.strip_trailing_spaces =
                                                if *checked {
                                                    StripTrailingSpaces::Modified
                                                } else {
                                                    StripTrailingSpaces::None
                                                };
                                            cx.notify();
                                        })),
                                )
                                .child(self.combo_box(STRIP_ON, combo / 1.5, cx)),
                        )
                        .child(
                            indented_rows(cx).child(
                                check_row(cx).child(
                                    self.general_box(
                                        "settings-keep-caret-line-spaces",
                                        "Keep trailing spaces on caret line",
                                        general.keep_trailing_spaces_on_caret_line,
                                        cx,
                                        |general, on| {
                                            general.keep_trailing_spaces_on_caret_line = on
                                        },
                                    )
                                    .disabled(!strip),
                                ),
                            ),
                        )
                        .child(check_row(cx).child(self.general_box(
                            "settings-remove-trailing-blank-lines",
                            "Remove trailing blank lines at the end of saved files",
                            general.remove_trailing_blank_lines,
                            cx,
                            |general, on| general.remove_trailing_blank_lines = on,
                        )))
                        .child(check_row(cx).child(self.general_box(
                            "settings-local-history",
                            "Keep the last 20 saved versions in Local History (plain text, up to 2 MiB each)",
                            general.local_history,
                            cx,
                            |general, on| general.local_history = on,
                        )))
                        .child(check_row(cx).child(self.general_box(
                            "settings-ensure-line-feed",
                            "Ensure every saved file ends with a line break",
                            general.ensure_line_feed,
                            cx,
                            |general, on| general.ensure_line_feed = on,
                        ))),
                ),
            )
            .into_any_element()
    }

    pub(crate) fn render_color_scheme(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(form_row(
                "Scheme:",
                self.combo_box(SCHEME, ij_px(tokens.combo_width(), cx), cx),
                cx,
            ))
            .child(
                div()
                    .pt(ij_px(tokens.group_gap(), cx))
                    .child(group_title("Color Scheme Font", cx)),
            )
            .child(self.render_font(cx))
            .into_any_element()
    }
}
