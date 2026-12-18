//! Editor › General (`EditorOptionsPanel`) and Editor › Color Scheme
//! (`ColorAndFontOptions`): the options the editor follows. Soft Wraps,
//! the smart Home key, caret blinking and On Save on General; the scheme
//! and its font on Color Scheme.

use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::dialog::{SettingsDialog, form_row};
use crate::sections::StripTrailingSpaces;
use crate::widgets::{CheckBox, comment, group_title, line, ui_font};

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
        let names = ij_theme::editor_scheme_names();
        let current = match self.pending.color_scheme.scheme.as_str() {
            "" => cx
                .ij_theme()
                .default_scheme_name()
                .unwrap_or_default()
                .to_owned(),
            name => name.to_owned(),
        };
        let selected = names.iter().position(|name| *name == current);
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

    fn field(&self, id: &'static str, width: gpui_kit::Pixels) -> AnyElement {
        div()
            .flex_none()
            .w(width)
            .children(self.input(id).map(|input| Input::new(input).id(id)))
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
        let gap = ij_px(tokens.row_gap(), cx);
        let label_gap = ij_px(tokens.label_gap(), cx);
        let indent = ij_px(tokens.check_box_indent(), cx);
        let combo = ij_px(tokens.combo_width(), cx);
        let row = |cx: &Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
        };
        let group = |title: &'static str, cx: &Context<Self>| {
            div()
                .flex()
                .flex_col()
                .gap(gap)
                .pb(ij_px(cx.ij_tokens().settings().group_gap(), cx))
                .child(group_title(title, cx))
        };
        let strip = general.strip_trailing_spaces != StripTrailingSpaces::None;
        div()
            .flex()
            .flex_col()
            .child(
                group("Soft Wraps", cx)
                    .child(
                        row(cx)
                            .child(line(self.general_box(
                                "settings-soft-wraps",
                                "Soft-wrap these files:",
                                general.soft_wraps,
                                cx,
                                |general, on| general.soft_wraps = on,
                            )))
                            .child(self.field(SOFT_WRAP_FILES, combo)),
                    )
                    .child(div().pl(indent).child(comment(
                        &["Use * and ? as wildcards and ; to separate patterns"],
                        cx,
                    ))),
            )
            .child(group("Caret Movement", cx).child(line(self.general_box(
                "settings-smart-home",
                "Home moves caret to first non-whitespace character",
                general.smart_home,
                cx,
                |general, on| general.smart_home = on,
            ))))
            .child(
                group("Appearance", cx).child(
                    row(cx)
                        .child(line(self.general_box(
                            "settings-caret-blinking",
                            "Caret blinking (ms):",
                            general.caret_blinking,
                            cx,
                            |general, on| general.caret_blinking = on,
                        )))
                        .child(self.field(BLINK_PERIOD, combo / 4.)),
                ),
            )
            .child(
                group("On Save", cx)
                    .child(
                        row(cx)
                            .gap(label_gap)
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
                    .child(line(
                        div().pl(indent).child(
                            self.general_box(
                                "settings-keep-caret-line-spaces",
                                "Keep trailing spaces on caret line",
                                general.keep_trailing_spaces_on_caret_line,
                                cx,
                                |general, on| general.keep_trailing_spaces_on_caret_line = on,
                            )
                            .disabled(!strip),
                        ),
                    ))
                    .child(line(self.general_box(
                        "settings-remove-trailing-blank-lines",
                        "Remove trailing blank lines at the end of saved files",
                        general.remove_trailing_blank_lines,
                        cx,
                        |general, on| general.remove_trailing_blank_lines = on,
                    )))
                    .child(line(self.general_box(
                        "settings-ensure-line-feed",
                        "Ensure every saved file ends with a line break",
                        general.ensure_line_feed,
                        cx,
                        |general, on| general.ensure_line_feed = on,
                    ))),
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
