//! Appearance & Behavior > Appearance (`AppearanceConfigurable`).

use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, IntoElement, SharedString, div};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{ActionButton, AppearanceOption};

use crate::dialog::{SettingsDialog, TextSelect};
use crate::widgets::{CheckBox, comment, group_title, ui_font};

/// A row and its backing preference.
struct OptionRow {
    id: &'static str,
    label: &'static str,
    setting: AppearanceOption,
    comment: &'static [&'static str],
}

const fn option(
    id: &'static str,
    label: &'static str,
    setting: AppearanceOption,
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
        AppearanceOption::FullPath,
        &[],
    ),
    option(
        "project-colors",
        "Use project colors in main toolbar",
        AppearanceOption::ProjectColors,
        &[
            "Distinguish projects with different toolbar",
            "colors at a glance.",
        ],
    ),
    option(
        "keep-popups",
        "Keep popups open for toggle items",
        AppearanceOption::KeepPopups,
        &[],
    ),
];

const UI_OPTIONS_RIGHT: &[OptionRow] = &[
    option(
        "main-menu",
        "Always show the main menu bar",
        AppearanceOption::MainMenuBar,
        &[],
    ),
    option(
        "menu-icons",
        "Display icons in menu items",
        AppearanceOption::MenuIcons,
        &[],
    ),
];

const TREE_VIEWS: [OptionRow; 2] = [
    option(
        "indent-guides",
        "Show indent guides",
        AppearanceOption::IndentGuides,
        &[],
    ),
    option(
        "smaller-indents",
        "Use smaller indents",
        AppearanceOption::SmallerIndents,
        &[],
    ),
];

const BACKGROUND: OptionRow = option(
    "tool-window-background",
    "Different tool window background",
    AppearanceOption::ToolWindowBackground,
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
        let setting = option.setting;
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

    pub(crate) fn create_appearance_controls(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        for (dark, id) in [
            (false, "settings-light-theme"),
            (true, "settings-dark-theme"),
        ] {
            let names: Vec<_> = ij_theme::themes(cx)
                .iter()
                .filter(|theme| theme.is_dark() == dark)
                .map(|theme| SharedString::from(theme.id().to_owned()))
                .collect();
            let appearance = &self.pending.appearance;
            let preference = if dark {
                &appearance.dark_theme
            } else {
                &appearance.light_theme
            };
            let selected = names
                .iter()
                .position(|name| name.as_ref() == preference.as_str())
                .or(Some(0));
            self.choice(
                id,
                names.clone(),
                selected,
                window,
                cx,
                move |settings, index| {
                    if let Some(name) = names.get(index) {
                        if dark {
                            settings.appearance.dark_theme = name.to_string();
                        } else {
                            settings.appearance.light_theme = name.to_string();
                        }
                    }
                },
            );
        }
    }

    pub(crate) fn render_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let row = ij_px(tokens.combo_row_height(), cx);
        let gap = ij_px(tokens.row_gap(), cx);
        let small = ij_px(tokens.row_gap() + tokens.small_gap(), cx);
        let label_gap = ij_px(tokens.label_gap(), cx);
        let indent = ij_px(tokens.check_box_indent(), cx);
        let compact = self.pending.appearance.compact;
        let sync = self.pending.appearance.sync_with_os;
        let theme = if sync {
            self.combo_box(
                "settings-light-theme",
                ij_px(tokens.theme_combo_width(), cx),
                cx,
            )
        } else {
            self.combo(
                &self.theme_select,
                "settings-theme",
                tokens.theme_combo_width(),
                cx,
            )
        };
        let theme_row = div()
            .flex()
            .items_center()
            .h(row)
            .gap(label_gap)
            .child(if sync { "Light theme:" } else { "Theme:" })
            .child(theme)
            .child(
                CheckBox::new("settings-sync-with-os")
                    .label("Sync with OS")
                    .checked(sync)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.appearance.sync_with_os = *checked;
                        cx.notify();
                    })),
            );
        let dark_row = sync.then(|| {
            div()
                .flex()
                .items_center()
                .h(row)
                .mt(gap)
                .gap(label_gap)
                .child("Dark theme:")
                .child(self.combo_box(
                    "settings-dark-theme",
                    ij_px(tokens.theme_combo_width(), cx),
                    cx,
                ))
        });

        let scheme_row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(row)
            .mt(gap)
            .pl(indent)
            .gap(label_gap)
            .child("Editor color scheme:")
            .child(self.combo_box(
                crate::editor_general::SCHEME,
                ij_px(tokens.scheme_combo_width(), cx),
                cx,
            ))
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

        let font_row = div()
            .flex()
            .items_center()
            .h(row)
            .mt(ij_px(tokens.group_gap() - tokens.comment_bottom_gap(), cx))
            .gap(label_gap)
            .child("UI font size:")
            .child(self.combo(
                &self.ui_size_select,
                "settings-ui-font-size",
                tokens.size_combo_width(),
                cx,
            ));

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
            .children(dark_row)
            .child(scheme_row)
            .child(tool_window_row)
            .child(font_row)
            .child(
                div()
                    .mt(ij_px(tokens.group_gap() + tokens.row_gap(), cx))
                    .child(group_title("UI Options", cx)),
            )
            .child(ui_options)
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

impl SettingsDialog {
    pub(crate) fn render_accessibility(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(group_title("Interface", cx))
            .child(crate::dialog::form_row(
                "UI font size:",
                self.combo(
                    &self.ui_size_select,
                    "settings-ui-font-size",
                    tokens.size_combo_width(),
                    cx,
                ),
                cx,
            ))
            .child(crate::widgets::line(
                CheckBox::new("settings-caret-blinking")
                    .label("Blink the editor caret")
                    .checked(self.pending.editor_general.caret_blinking)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.editor_general.caret_blinking = *checked;
                        cx.notify();
                    })),
            ))
            .child(self.option_row(&TREE_VIEWS[0], cx))
            .child(group_title("Editor text", cx))
            .child(self.render_font(cx))
            .into_any_element()
    }

    pub(crate) fn render_menus_toolbars(&self, cx: &mut Context<Self>) -> AnyElement {
        const NAVIGATION: OptionRow = option(
            "navigation-bar",
            "Show the navigation bar",
            AppearanceOption::NavigationBar,
            &[],
        );
        let gap = ij_px(cx.ij_tokens().settings().row_gap(), cx);
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(group_title("Main Menu", cx))
            .child(self.column(UI_OPTIONS_RIGHT, cx))
            .child(self.option_row(&UI_OPTIONS_LEFT[2], cx))
            .child(group_title("Main Toolbar", cx))
            .child(self.column(&UI_OPTIONS_LEFT[..2], cx))
            .child(group_title("Status Bar", cx))
            .child(self.option_row(&NAVIGATION, cx))
            .into_any_element()
    }

    pub(crate) fn render_build_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let build = self.pending.build_tools;
        let mut page = div()
            .flex()
            .flex_col()
            .gap(ij_px(cx.ij_tokens().settings().row_gap(), cx))
            .child(group_title("Cargo", cx))
            .child(comment(
                &["Applies to Build Project and Rebuild Project."],
                cx,
            ));
        type Setter = fn(&mut crate::BuildToolSettings, bool);
        let controls: [(&str, &str, bool, Setter); 3] = [
            (
                "settings-cargo-release",
                "Build in release mode",
                build.release,
                |settings, value| settings.release = value,
            ),
            (
                "settings-cargo-workspace",
                "Build all workspace packages",
                build.workspace,
                |settings, value| settings.workspace = value,
            ),
            (
                "settings-cargo-offline",
                "Resolve dependencies offline",
                build.offline,
                |settings, value| settings.offline = value,
            ),
        ];
        for (id, label, checked, set) in controls {
            page = page.child(crate::widgets::line(
                CheckBox::new(id)
                    .label(label)
                    .checked(checked)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        set(&mut this.pending.build_tools, *checked);
                        cx.notify();
                    })),
            ));
        }
        page.into_any_element()
    }
}
