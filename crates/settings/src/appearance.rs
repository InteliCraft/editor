//! Appearance & Behavior > Appearance (`AppearanceConfigurable`).
//! Only effective preferences are interactive. Unavailable controls have
//! no local state that would disappear when the dialog is closed.

use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, IntoElement, SharedString, div};
use ij_assets::icons;
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{ActionButton, AppearanceOption};

use crate::dialog::{SettingsDialog, TextSelect};
use crate::widgets::{CheckBox, ComboField, PushButton, comment, group_title, ui_font};

/// A row, with its backing preference or a disabled placeholder.
struct OptionRow {
    id: &'static str,
    label: &'static str,
    setting: Option<AppearanceOption>,
    comment: &'static [&'static str],
}

const fn option(
    id: &'static str,
    label: &'static str,
    setting: Option<AppearanceOption>,
    comment: &'static [&'static str],
) -> OptionRow {
    OptionRow {
        id,
        label,
        setting,
        comment,
    }
}

const UI_OPTIONS_LEFT: &[OptionRow] = &[
    option(
        "full-path",
        "Always show full path in window header",
        Some(AppearanceOption::FullPath),
        &[],
    ),
    option(
        "project-colors",
        "Use project colors in main toolbar",
        Some(AppearanceOption::ProjectColors),
        &[
            "Distinguish projects with different toolbar",
            "colors at a glance.",
        ],
    ),
    option(
        "keep-popups",
        "Keep popups open for toggle items",
        None,
        &[],
    ),
];

const UI_OPTIONS_RIGHT: &[OptionRow] = &[
    option("alt-dnd", "Drag-and-drop with Alt pressed only", None, &[]),
    option("smooth-scrolling", "Smooth scrolling", None, &[]),
    option(
        "mnemonics-controls",
        "Enable mnemonics in controls",
        None,
        &[],
    ),
    option("mnemonics-menu", "Enable mnemonics in menu", None, &[]),
    option(
        "menu-icons",
        "Display icons in menu items",
        Some(AppearanceOption::MenuIcons),
        &[],
    ),
];

const TREE_VIEWS: [OptionRow; 2] = [
    option(
        "indent-guides",
        "Show indent guides",
        Some(AppearanceOption::IndentGuides),
        &[],
    ),
    option(
        "smaller-indents",
        "Use smaller indents",
        Some(AppearanceOption::SmallerIndents),
        &[],
    ),
];

const BACKGROUND: OptionRow = option(
    "tool-window-background",
    "Different tool window background",
    Some(AppearanceOption::ToolWindowBackground),
    &[],
);

pub(crate) fn matches_option(query: &str) -> bool {
    UI_OPTIONS_LEFT
        .iter()
        .chain(UI_OPTIONS_RIGHT)
        .chain(&TREE_VIEWS)
        .chain([&BACKGROUND])
        .any(|option| option.label.to_lowercase().contains(query))
}

impl SettingsDialog {
    fn option_box(&self, option: &OptionRow, cx: &mut Context<Self>) -> CheckBox {
        let control = CheckBox::new(SharedString::from(format!("settings-{}", option.id)))
            .label(option.label);
        let Some(setting) = option.setting else {
            return control.disabled(true);
        };
        control
            .checked(self.pending.appearance.options.enabled(setting))
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.pending.appearance.options.set(setting, *checked);
                cx.notify();
            }))
    }

    fn option_row(&self, option: &OptionRow, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                    .child(self.option_box(option, cx)),
            )
            .when(!option.comment.is_empty(), |this| {
                this.child(indented(comment(option.comment, cx), cx))
            })
            .into_any_element()
    }

    fn column(&self, options: &[OptionRow], cx: &mut Context<Self>) -> AnyElement {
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
                    .child(
                        CheckBox::new("settings-sync-with-os")
                            .label("Sync with OS")
                            .disabled(true),
                    )
                    .child(
                        ActionButton::new("settings-sync-preferences", icons::general::SETTINGS)
                            .tooltip("Preferred themes")
                            .disabled(true),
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
                .hint("Theme default")
                .disabled(true),
            )
            .child(
                ActionButton::new("settings-scheme-preferences", icons::general::SETTINGS)
                    .tooltip("Color Scheme Settings")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_page(crate::SettingsPage::ColorScheme, cx)
                    })),
            );

        let tool_window_row = div()
            .flex()
            .flex_col()
            .mt(small)
            .child(indented(
                self.option_box(&BACKGROUND,cx)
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
                    .child(
                        div().flex().items_center().h(row).child(
                            ComboField::new(
                                "settings-main-menu",
                                "Hide under Hamburger Button",
                                ij_px(tokens.main_menu_combo_width(), cx),
                            )
                            .disabled(true),
                        ),
                    )
                    .child(comment(&["Main menu customization is unavailable"], cx)),
            );

        let background_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .mt(after_columns)
            .child(indent_spacer(cx))
            .child(
                PushButton::new("settings-background-image", "Background Image…").disabled(true),
            );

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
