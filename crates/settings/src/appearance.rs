//! Appearance & Behavior > Appearance (`AppearanceConfigurable`).
//!
//! The theme, compact mode and the UI font size are real settings; the other
//! options are shown as IntelliJ lays them out and remembered while the
//! dialog is open, until Intelicraft acts on them.

use std::collections::HashMap;

use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, IntoElement, SharedString, div};
use ij_assets::icons;
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::ActionButton;

use crate::dialog::{SettingsDialog, TextSelect};
use crate::widgets::{CheckBox, ComboField, PushButton, comment, group_title, ui_font};

/// An option of the page and its default.
struct Option_ {
    id: &'static str,
    label: &'static str,
    default: bool,
    comment: &'static [&'static str],
}

const fn option(
    id: &'static str,
    label: &'static str,
    default: bool,
    comment: &'static [&'static str],
) -> Option_ {
    Option_ {
        id,
        label,
        default,
        comment,
    }
}

const SYNC_WITH_OS: &str = "sync-with-os";
const TOOL_WINDOW_BACKGROUND: &str = "tool-window-background";

/// "UI Options", left column. Compact mode is a real setting, drawn first.
const UI_OPTIONS_LEFT: &[Option_] = &[
    option(
        "full-path",
        "Always show full path in window header",
        false,
        &[],
    ),
    option(
        "project-colors",
        "Use project colors in main toolbar",
        true,
        &[
            "Distinguish projects with different toolbar",
            "colors at a glance.",
        ],
    ),
    option(
        "keep-popups",
        "Keep popups open for toggle items",
        true,
        &[],
    ),
];

/// "UI Options", right column.
const UI_OPTIONS_RIGHT: &[Option_] = &[
    option("alt-dnd", "Drag-and-drop with Alt pressed only", false, &[]),
    option("smooth-scrolling", "Smooth scrolling", true, &[]),
    option(
        "mnemonics-controls",
        "Enable mnemonics in controls",
        true,
        &[],
    ),
    option("mnemonics-menu", "Enable mnemonics in menu", true, &[]),
    option("menu-icons", "Display icons in menu items", true, &[]),
];

/// "Tree Views", left then right.
const TREE_VIEWS: [Option_; 2] = [
    option("indent-guides", "Show indent guides", false, &[]),
    option("smaller-indents", "Use smaller indents", false, &[]),
];

/// The options' starting values.
pub(crate) fn default_options() -> HashMap<&'static str, bool> {
    UI_OPTIONS_LEFT
        .iter()
        .chain(UI_OPTIONS_RIGHT)
        .chain(&TREE_VIEWS)
        .map(|option| (option.id, option.default))
        .chain([(SYNC_WITH_OS, false), (TOOL_WINDOW_BACKGROUND, false)])
        .collect()
}

impl SettingsDialog {
    fn option_value(&self, id: &'static str) -> bool {
        self.options.get(id).copied().unwrap_or_default()
    }

    fn option_box(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        CheckBox::new(SharedString::from(format!("settings-{id}")))
            .label(label)
            .checked(self.option_value(id))
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.options.insert(id, *checked);
                cx.notify();
            }))
    }

    fn option_row(&self, option: &Option_, cx: &mut Context<Self>) -> AnyElement {
        let help = option.id == "smooth-scrolling";
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                    .child(self.option_box(option.id, option.label, cx))
                    .when(help, |this| {
                        this.child(ij_assets::IjIcon::new(icons::general::HELP))
                    }),
            )
            .when(!option.comment.is_empty(), |this| {
                this.child(indented(comment(option.comment, cx), cx))
            })
            .into_any_element()
    }

    fn column(&self, options: &[Option_], cx: &mut Context<Self>) -> AnyElement {
        let row_gap = ij_px(cx.ij_tokens().settings().row_gap(), cx);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(row_gap)
            .children(options.iter().map(|option| self.option_row(option, cx)))
            .into_any_element()
    }

    fn combo(
        &self,
        select: &gpui_kit::Entity<TextSelect>,
        id: &'static str,
        width: i32,
        cx: &App,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let component = *cx.ij_tokens().component();
        div()
            .flex_none()
            .w(ij_px(width, cx))
            .child(
                Select::new(select)
                    .id(id)
                    .h(ij_px(tokens.combo_height(), cx))
                    .text_size(ui_font(0, cx))
                    .rounded(ij_radius(component.arc() * 2, cx))
                    .bg(tokens.combo_background())
                    .border_color(component.border_color()),
            )
            .into_any_element()
    }

    pub(crate) fn render_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let row = ij_px(tokens.combo_row_height(), cx);
        let gap = ij_px(tokens.row_gap(), cx);
        let small = ij_px(tokens.row_gap() + tokens.small_gap(), cx);
        let label_gap = ij_px(tokens.label_gap(), cx);
        let indent = ij_px(tokens.check_box_indent(), cx);
        let after_columns = ij_px(tokens.after_columns_gap(), cx);
        let default_gap = ij_px(tokens.group_indent(), cx);
        let custom_font = self.custom_font;
        let compact = self.pending.appearance.compact;
        let sync = self.option_value(SYNC_WITH_OS);
        let scheme = self.pending.appearance.theme_kind().id().to_owned();
        let size = self.pending.appearance.ui_font_size;

        let theme_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .gap(label_gap)
            .child("Theme:")
            .child(self.combo(
                &self.theme_select,
                "settings-theme",
                tokens.theme_combo_width(),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .ml(default_gap - label_gap)
                    .gap(label_gap)
                    .child(self.option_box(SYNC_WITH_OS, "Sync with OS", cx))
                    .child(
                        ActionButton::new("settings-sync-preferences", icons::general::SETTINGS)
                            .tooltip("Preferred themes")
                            .disabled(!sync),
                    ),
            );

        let scheme_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .mt(gap)
            .pl(indent)
            .gap(label_gap)
            .child("Editor color scheme:")
            .child(
                ComboField::new(
                    "settings-editor-scheme",
                    scheme_name(&scheme),
                    ij_px(tokens.scheme_combo_width(), cx),
                )
                .hint("Theme default"),
            )
            .child(
                ActionButton::new("settings-scheme-preferences", icons::general::SETTINGS)
                    .tooltip("Color Scheme Settings"),
            );

        let tool_window_row = div()
            .flex()
            .flex_col()
            .mt(small)
            .child(indented(
                self.option_box(
                    TOOL_WINDOW_BACKGROUND,
                    "Different tool window background",
                    cx,
                )
                .into_any_element(),
                cx,
            ))
            .child(indented(
                indented(
                    comment(
                        &["Use lighter color in the dark theme and darker color in the light theme as a background"],
                        cx,
                    ),
                    cx,
                ),
                cx,
            ));

        let size_control = if custom_font {
            self.combo(
                &self.ui_size_select,
                "settings-ui-font-size",
                tokens.size_combo_width(),
                cx,
            )
        } else {
            ComboField::new(
                "settings-ui-font-size",
                format_size(size),
                ij_px(tokens.size_combo_width(), cx),
            )
            .editable(true)
            .disabled(true)
            .into_any_element()
        };
        let font_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .mt(ij_px(tokens.group_gap() - tokens.comment_bottom_gap(), cx))
            .gap(label_gap)
            .child(
                CheckBox::new("settings-custom-font")
                    .label("Use custom font:")
                    .checked(custom_font)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.custom_font = *checked;
                        if !*checked {
                            this.pending.appearance.ui_font_size = UI_FONT_SIZE as f32;
                        }
                        cx.notify();
                    })),
            )
            .child(
                ComboField::new(
                    "settings-ui-font",
                    ij_assets::UI_FONT_FAMILY,
                    ij_px(tokens.font_combo_width(), cx),
                )
                .disabled(true),
            )
            .child(
                div()
                    .ml(default_gap - label_gap)
                    .text_color(if custom_font {
                        cx.ij_tokens().text().foreground()
                    } else {
                        cx.ij_tokens().text().disabled_foreground()
                    })
                    .child("Size:"),
            )
            .child(size_control);

        let compact_option = div()
            .flex()
            .flex_col()
            .items_start()
            .child(
                CheckBox::new("settings-compact")
                    .label("Compact mode")
                    .checked(compact)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.appearance.compact = *checked;
                        cx.notify();
                    })),
            )
            .child(indented(
                comment(&["UI elements take up less screen space"], cx),
                cx,
            ));

        let ui_options = div()
            .flex()
            .flex_row()
            .items_start()
            .child(indent_spacer(cx))
            .child(
                left_column(cx)
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .child(compact_option)
                    .child(self.column(UI_OPTIONS_LEFT, cx)),
            )
            .child(self.column(UI_OPTIONS_RIGHT, cx));

        let main_menu_row = div()
            .flex()
            .flex_row()
            .items_start()
            .mt(after_columns)
            .pl(indent)
            .gap(label_gap)
            .child(div().flex().items_center().h(row).child("Main menu:"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().flex().items_center().h(row).child(ComboField::new(
                        "settings-main-menu",
                        "Hide under Hamburger Button",
                        ij_px(tokens.main_menu_combo_width(), cx),
                    )))
                    .child(comment(&["Requires restart"], cx)),
            );

        let background_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .mt(after_columns)
            .child(indent_spacer(cx))
            .child(PushButton::new(
                "settings-background-image",
                "Background Image…",
            ));

        let tree_views = div()
            .flex()
            .flex_row()
            .items_start()
            .child(indent_spacer(cx))
            .child(left_column(cx).child(self.option_row(&TREE_VIEWS[0], cx)))
            .child(self.option_row(&TREE_VIEWS[1], cx));

        div()
            .flex()
            .flex_col()
            .whitespace_nowrap()
            .child(theme_row)
            .child(scheme_row)
            .child(tool_window_row)
            .child(font_row)
            .child(
                div()
                    .mt(ij_px(tokens.group_gap() + tokens.row_gap(), cx))
                    .child(group_title("UI Options", cx)),
            )
            .child(ui_options)
            .child(main_menu_row)
            .child(background_row)
            .child(
                div()
                    .mt(ij_px(tokens.group_gap() + tokens.row_gap(), cx))
                    .child(group_title("Tree Views", cx)),
            )
            .child(tree_views)
            .into_any_element()
    }
}

/// The DSL's `horizontalIndent`: the width of a check box and its gap.
fn indent_spacer(cx: &App) -> gpui_kit::Div {
    div()
        .flex_none()
        .w(ij_px(cx.ij_tokens().settings().check_box_indent(), cx))
}

/// The left cell of a `twoColumnsRow`, with the columns gap after it.
fn left_column(cx: &App) -> gpui_kit::Div {
    let tokens = *cx.ij_tokens().settings();
    div().flex_none().w(ij_px(
        tokens.two_columns_left_width() + tokens.columns_gap(),
        cx,
    ))
}

/// `element` one indent to the right.
fn indented(element: AnyElement, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .child(indent_spacer(cx))
        .child(element)
        .into_any_element()
}

/// The editor scheme each theme uses by default.
fn scheme_name(theme: &str) -> &'static str {
    if theme.contains("Light") {
        "Light"
    } else {
        "Islands Dark"
    }
}

fn format_size(size: f32) -> SharedString {
    SharedString::from(format!("{}", size.round() as i32))
}
