//! Projects an [`IjTheme`] onto the GPUI Kit component theme, so stock
//! components (buttons, inputs, lists, menus, scrollbars) match the IntelliJ
//! chrome drawn from [`crate::tokens`].
//!
//! The projection is a [`ThemeConfig`]: the same shape GPUI Kit loads from a
//! theme file. Installing it through `Theme::apply_config` registers it as
//! the theme of its mode, so a later `Theme::change` to the same mode loads
//! the IntelliJ colors again instead of the Kit defaults.

use gpui_kit::component::highlighter::{HighlightThemeStyle, StatusColors, ThemeStyle};
use gpui_kit::component::{Theme, ThemeConfig, ThemeConfigColors, ThemeMode};
use gpui_kit::{Background, Fill, Hsla, Rgba, SharedString};
use serde_json::json;

use crate::active::IjTheme;
use crate::scheme::{EditorColorScheme, TextAttributes};
use crate::tokens::{EDITOR_FONT_FAMILY, EDITOR_FONT_SIZE, UI_FONT_FAMILY, UI_FONT_SIZE};
use crate::value::{IjColor, IjDensity};

impl From<IjColor> for Rgba {
    fn from(color: IjColor) -> Self {
        Rgba {
            r: f32::from(color.red()) / 255.,
            g: f32::from(color.green()) / 255.,
            b: f32::from(color.blue()) / 255.,
            a: f32::from(color.alpha()) / 255.,
        }
    }
}

impl From<IjColor> for Hsla {
    fn from(color: IjColor) -> Self {
        Rgba::from(color).into()
    }
}

impl From<IjColor> for Background {
    fn from(color: IjColor) -> Self {
        Rgba::from(color).into()
    }
}

impl From<IjColor> for Fill {
    fn from(color: IjColor) -> Self {
        Rgba::from(color).into()
    }
}

fn hex(color: IjColor) -> Option<SharedString> {
    Some(color.to_hex_with_alpha().into())
}

/// Half of an arc, rounded up: the corner radius of a Swing arc diameter.
fn radius(arc: i32) -> usize {
    usize::try_from((arc + 1) / 2).unwrap_or(0)
}

/// The component theme for `theme` at `density`.
pub(crate) fn theme_config(theme: &IjTheme, density: IjDensity) -> ThemeConfig {
    let tokens = theme.tokens(density);
    let resolved = theme.resolved();
    let scheme = theme.scheme();
    let color = |key: &str| resolved.color(key, density);

    let text = tokens.text();
    let list = tokens.list();
    let tree = tokens.tree();
    let popup = tokens.popup();
    let button = tokens.button();
    let component = tokens.component();
    let action = tokens.action_button();
    let scrollbar = tokens.scrollbar();
    let tabs = tokens.editor_tabs();
    let tool_window = tokens.tool_window();
    let main_toolbar = tokens.main_toolbar();
    let status_bar = tokens.status_bar();
    let separator = tokens.separator();

    // Stock components mostly sit in dialogs, settings pages, and popups,
    // whose surface is the panel background. Tool windows paint their own
    // background from the tokens.
    let background = component.panel_background();
    let foreground = text.foreground();
    // IntelliJ hover and pressed fills are translucent overlays. The Kit
    // derives further colors from `accent` and `secondary`, so they are
    // flattened onto the surface they are painted on.
    let hover = action.hover_background().over(background);
    let pressed = action.pressed_background().over(background);
    let stripe = color("Table.stripeColor").unwrap_or(hover);
    let table_background = color("Table.background").unwrap_or(background);

    let mut colors = ThemeConfigColors::default();
    colors.background = hex(background);
    colors.foreground = hex(foreground);
    colors.border = hex(separator.border_color());
    colors.input = hex(component.border_color());
    colors.ring = hex(component.focus_color());
    colors.muted = hex(stripe);
    colors.muted_foreground = hex(text.info_foreground());
    colors.accent = hex(hover);
    colors.accent_foreground = hex(foreground);
    colors.secondary = hex(list.selection_inactive_background());
    colors.secondary_foreground = hex(foreground);
    colors.secondary_hover = hex(hover);
    colors.secondary_active = hex(pressed);

    colors.primary = hex(button.default_background());
    colors.primary_foreground = hex(button.default_foreground());
    colors.button = hex(button.background());
    colors.button_foreground = hex(button.foreground());
    colors.button_hover = hex(action.hover_background());
    colors.button_active = hex(action.pressed_background());
    colors.button_primary = hex(button.default_background());
    colors.button_primary_foreground = hex(button.default_foreground());

    colors.danger = hex(component.error_focus_color());
    colors.danger_foreground = hex(button.default_foreground());
    colors.warning = hex(component.warning_focus_color());
    colors.warning_foreground = hex(button.default_foreground());
    colors.success = color("ProgressBar.passedColor").and_then(hex);
    colors.success_foreground = hex(button.default_foreground());
    colors.info = hex(button.default_background());
    colors.info_foreground = hex(button.default_foreground());

    colors.link = hex(text.link_foreground());
    colors.link_hover = hex(text.link_hover_foreground());
    colors.link_active = hex(text.link_hover_foreground());

    colors.list = hex(list.background());
    colors.list_even = hex(list.background());
    colors.list_head = hex(list.background());
    colors.list_hover = hex(list.hover_background());
    colors.list_active = hex(list.selection_background());
    colors.list_active_border = hex(list.selection_background());
    colors.list_highlight_foreground = hex(text.link_foreground());

    colors.table = hex(table_background);
    colors.table_even = hex(stripe);
    colors.table_head = hex(table_background);
    colors.table_head_foreground = hex(text.info_foreground());
    colors.table_foot = hex(table_background);
    colors.table_foot_foreground = hex(text.info_foreground());
    colors.table_hover = hex(color("Table.hoverBackground").unwrap_or(list.hover_background()));
    colors.table_active = hex(tree.selection_background());
    colors.table_active_border = hex(tree.selection_background());
    colors.table_row_border = hex(color("Table.gridColor").unwrap_or(separator.border_color()));

    colors.popover = hex(popup.background());
    colors.popover_foreground = hex(foreground);

    colors.scrollbar = hex(scrollbar.track_color());
    colors.scrollbar_thumb = hex(scrollbar.thumb_color());
    colors.scrollbar_thumb_hover = hex(scrollbar.hover_thumb_color());

    colors.title_bar = hex(main_toolbar.background());
    colors.title_bar_border = hex(main_toolbar.border_color());
    colors.status_bar = hex(status_bar.background());
    colors.status_bar_border = hex(status_bar.border_color());

    colors.tab_bar = hex(tabs.background());
    colors.tab_bar_segmented = hex(stripe);
    colors.tab = hex(tabs.background());
    colors.tab_foreground = hex(foreground);
    colors.tab_active = hex(tabs.selected_background());
    colors.tab_active_foreground = hex(tabs.selected_foreground());

    colors.sidebar = hex(tool_window.background());
    colors.sidebar_foreground = hex(foreground);
    colors.sidebar_border = hex(tool_window.header_border_color());
    colors.sidebar_accent = hex(hover);
    colors.sidebar_accent_foreground = hex(foreground);
    colors.sidebar_primary = hex(button.default_background());
    colors.sidebar_primary_foreground = hex(button.default_foreground());

    colors.progress_bar = color("ProgressBar.progressColor").and_then(hex);
    colors.drag_border = color("DragAndDrop.borderColor").and_then(hex);
    colors.drop_target = color("DragAndDrop.areaBackground").and_then(hex);
    colors.window_border = hex(separator.border_color());

    colors.caret = scheme.color("CARET_COLOR").and_then(hex);
    colors.selection = scheme.color("SELECTION_BACKGROUND").and_then(hex);

    let mut config = ThemeConfig::default();
    config.name = theme.name().to_owned().into();
    config.mode = if theme.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    config.font_family = Some(UI_FONT_FAMILY.into());
    config.font_size = Some(UI_FONT_SIZE as f32);
    config.mono_font_family = Some(EDITOR_FONT_FAMILY.into());
    config.mono_font_size = Some(EDITOR_FONT_SIZE as f32);
    config.radius = Some(radius(component.arc()));
    config.radius_lg = Some(usize::try_from(popup.corner_radius()).unwrap_or(0));
    config.window_radius = Some(0);
    // IntelliJ controls are flat: `Button.shadowColor` is transparent in the
    // New UI themes.
    config.shadow = Some(false);
    config.colors = colors;
    config.highlight = Some(highlight_style(scheme));
    config
}

/// Colors the theme file format cannot carry, written onto the component
/// theme right after its config was applied.
pub(crate) struct ColorOverrides {
    list_active: Hsla,
    table_active: Hsla,
    red: Hsla,
    yellow: Hsla,
    green: Hsla,
    blue: Hsla,
}

impl ColorOverrides {
    pub(crate) fn new(theme: &IjTheme, density: IjDensity) -> Self {
        let tokens = theme.tokens(density);
        let text = tokens.text();
        Self {
            // `Theme::apply_config` clamps these two to 20% alpha, which
            // suits the Kit's own themes but not IntelliJ's opaque selection.
            list_active: tokens.list().selection_background().into(),
            table_active: tokens.tree().selection_background().into(),
            // The base palette has no public config field.
            red: text.error_foreground().into(),
            yellow: text.warning_foreground().into(),
            green: text.success_foreground().into(),
            blue: text.link_foreground().into(),
        }
    }

    pub(crate) fn apply(&self, theme: &mut Theme) {
        theme.list_active = self.list_active;
        theme.table_active = self.table_active;
        theme.red = self.red;
        theme.yellow = self.yellow;
        theme.green = self.green;
        theme.blue = self.blue;
    }
}

/// A syntax style from scheme attributes. `None` when the attributes change
/// nothing a highlight style can express.
fn theme_style(attributes: TextAttributes) -> Option<ThemeStyle> {
    let mut style = serde_json::Map::new();
    if let Some(color) = attributes.foreground() {
        style.insert("color".into(), json!(color.to_hex_with_alpha()));
    }
    if attributes.is_italic() {
        style.insert("font_style".into(), json!("italic"));
    }
    if attributes.is_bold() {
        style.insert("font_weight".into(), json!(700));
    }
    if style.is_empty() {
        return None;
    }
    // `ThemeStyle` has no public constructor; its serde form is its public
    // construction path (the Zed theme format).
    serde_json::from_value(style.into()).ok()
}

/// Maps the editor color scheme onto the Kit's highlight theme.
///
/// Scheme keys are IntelliJ's language-independent `DEFAULT_*` keys
/// (`DefaultLanguageHighlighterColors`); the targets are the tree-sitter
/// capture names the Kit's editor resolves.
fn highlight_style(scheme: &EditorColorScheme) -> HighlightThemeStyle {
    let style = |key: &str| scheme.attributes(key).and_then(theme_style);
    let hsla = |color: Option<IjColor>| color.map(Hsla::from);
    let effect = |key: &str| {
        scheme
            .attributes(key)
            .and_then(|attributes| attributes.effect_color())
    };

    let mut highlight = HighlightThemeStyle::default();
    highlight.editor_background = hsla(scheme.default_background());
    highlight.editor_foreground = hsla(scheme.default_foreground());
    highlight.editor_active_line = hsla(scheme.color("CARET_ROW_COLOR"));
    highlight.editor_line_number = hsla(scheme.color("LINE_NUMBERS_COLOR"));
    highlight.editor_active_line_number = hsla(scheme.color("LINE_NUMBER_ON_CARET_ROW_COLOR"));
    highlight.editor_invisible = hsla(scheme.color("WHITESPACES"));
    // The New UI gutter uses `EDITOR_GUTTER_BACKGROUND`; when the scheme
    // leaves it empty the gutter takes the editor background.
    highlight.editor_gutter_background = hsla(
        scheme
            .color("EDITOR_GUTTER_BACKGROUND")
            .or_else(|| scheme.default_background()),
    );

    let mut status = serde_json::Map::new();
    for (name, color) in [
        ("error", effect("ERRORS_ATTRIBUTES")),
        ("warning", effect("WARNING_ATTRIBUTES")),
        ("info", effect("INFO_ATTRIBUTES")),
        ("hint", effect("INFORMATION_ATTRIBUTES")),
        ("created", scheme.color("ADDED_LINES_COLOR")),
        ("modified", scheme.color("MODIFIED_LINES_COLOR")),
        ("deleted", scheme.color("DELETED_LINES_COLOR")),
    ] {
        if let Some(color) = color {
            status.insert(name.into(), json!(color.to_hex_with_alpha()));
        }
    }
    // `StatusColors` keeps its fields private; serde is its construction
    // path too.
    if let Ok(status) = serde_json::from_value::<StatusColors>(status.into()) {
        highlight.status = status;
    }

    let syntax = &mut highlight.syntax;
    syntax.attribute = style("DEFAULT_METADATA");
    syntax.boolean = style("DEFAULT_KEYWORD");
    syntax.comment = style("DEFAULT_LINE_COMMENT");
    syntax.comment_doc = style("DEFAULT_DOC_COMMENT");
    syntax.constant = style("DEFAULT_CONSTANT");
    syntax.constructor = style("DEFAULT_FUNCTION_DECLARATION");
    syntax.enum_ = style("DEFAULT_CLASS_NAME");
    syntax.function = style("DEFAULT_FUNCTION_DECLARATION");
    syntax.keyword = style("DEFAULT_KEYWORD");
    syntax.label = style("DEFAULT_LABEL");
    syntax.number = style("DEFAULT_NUMBER");
    syntax.operator = style("DEFAULT_OPERATION_SIGN");
    syntax.preproc = style("DEFAULT_METADATA");
    syntax.property = style("DEFAULT_INSTANCE_FIELD");
    syntax.punctuation = style("DEFAULT_DOT");
    syntax.punctuation_bracket = style("DEFAULT_BRACKETS");
    syntax.punctuation_delimiter = style("DEFAULT_COMMA");
    syntax.punctuation_special = style("DEFAULT_SEMICOLON");
    syntax.string = style("DEFAULT_STRING");
    syntax.string_escape = style("DEFAULT_VALID_STRING_ESCAPE");
    syntax.string_regex = style("DEFAULT_STRING");
    syntax.string_special = style("DEFAULT_VALID_STRING_ESCAPE");
    syntax.tag = style("DEFAULT_TAG");
    syntax.tag_doctype = style("DEFAULT_METADATA");
    syntax.type_ = style("DEFAULT_CLASS_NAME");
    syntax.variable = style("DEFAULT_LOCAL_VARIABLE");
    syntax.variable_special = style("DEFAULT_KEYWORD");
    syntax.variant = style("DEFAULT_CONSTANT");
    highlight
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::{Hsla, TestAppContext, px};

    use crate::value::IjColor;
    use crate::{ActiveIjTheme as _, IjDensity, IjThemeKind};

    fn hsla(hex: &str) -> Hsla {
        IjColor::parse_hex(hex).unwrap().into()
    }

    #[gpui_kit::test]
    fn init_projects_islands_dark_onto_the_component_theme(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(crate::init);
        cx.update(|cx| {
            assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsDark);
            assert_eq!(cx.ij_density(), IjDensity::Default);
            assert_eq!(cx.ij_tokens().island().arc(), 20);

            let theme = cx.theme();
            assert_eq!(theme.mode, ThemeMode::Dark);
            assert_eq!(theme.theme_name().as_ref(), "Islands Dark");
            assert_eq!(theme.font_family.as_ref(), "Inter");
            assert_eq!(theme.mono_font_family.as_ref(), "JetBrains Mono");
            assert_eq!(theme.font_size, px(13.));
            assert_eq!(theme.mono_font_size, px(13.));
            // "Component.arc": 8 is a diameter.
            assert_eq!(theme.radius, px(4.));
            assert_eq!(theme.radius_lg, px(8.));
            assert!(!theme.shadow);

            assert_eq!(theme.background, hsla("#191A1C"));
            assert_eq!(theme.foreground, hsla("#D1D3D9"));
            assert_eq!(theme.border, hsla("#26282C"));
            assert_eq!(theme.input, hsla("#40434A"));
            assert_eq!(theme.ring, hsla("#3871E1"));
            assert_eq!(theme.primary, hsla("#3871E1"));
            assert_eq!(theme.primary_foreground, hsla("#FFFFFF"));
            assert_eq!(theme.muted_foreground, hsla("#73767C"));
            assert_eq!(theme.popover, hsla("#26282C"));
            assert_eq!(theme.title_bar, hsla("#26282C"));
            assert_eq!(theme.status_bar, hsla("#26282C"));
            assert_eq!(theme.sidebar, hsla("#191A1C"));
            assert_eq!(theme.tab_active, hsla("#233558"));
            // From the Darcula scheme's "ScrollBar.thumbColor".
            assert_eq!(theme.scrollbar_thumb, hsla("#A6A6A647"));
            // The selection stays opaque despite the config clamp.
            assert_eq!(theme.list_active, hsla("#2A4371"));
            assert_eq!(theme.table_active, hsla("#2A4371"));
            // From the editor scheme: CARET_COLOR and Darcula's
            // SELECTION_BACKGROUND.
            assert_eq!(theme.caret, hsla("#CED0D6"));
            assert_eq!(theme.selection, hsla("#214283"));
            // Colors and tokens stay in step through `Theme::update`.
            assert_eq!(theme.tokens.background.color, theme.background);
            assert_eq!(theme.tokens.list_active.color, theme.list_active);

            let highlight = &theme.highlight_theme;
            assert_eq!(highlight.name, "Islands Dark");
            assert_eq!(highlight.style.editor_background, Some(hsla("#191A1C")));
            assert_eq!(highlight.style.editor_foreground, Some(hsla("#BCBEC4")));
            assert_eq!(highlight.style.editor_active_line, Some(hsla("#1F2024")));
            assert_eq!(highlight.style.editor_line_number, Some(hsla("#4B5059")));
            let keyword = highlight.style.syntax.style("keyword").unwrap();
            assert_eq!(keyword.color, Some(hsla("#CF8E6D")));
            let doc_comment = highlight.style.syntax.style("comment.doc").unwrap();
            assert_eq!(doc_comment.color, Some(hsla("#5F826B")));
            assert_eq!(doc_comment.font_style, Some(gpui_kit::FontStyle::Italic));
            assert!(highlight.style.syntax.style("string").is_some());
            assert!(highlight.style.syntax.style("number").is_some());
            assert!(highlight.style.syntax.style("function").is_some());

            assert_eq!(crate::scale(cx), 1.);
            assert_eq!(crate::ij_px(40, cx), px(40.));
            assert_eq!(crate::ij_radius(20, cx), px(10.));
        });
    }

    #[gpui_kit::test]
    fn switching_theme_and_density_reprojects_and_keeps_the_zoom(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(crate::init);

        // Zoom the application: the base font is the zoom control.
        cx.update(|cx| Theme::update(cx, |theme| theme.font_size = px(19.5)));
        cx.update(|cx| {
            assert_eq!(crate::scale(cx), 1.5);
            assert_eq!(crate::ij_px(40, cx), px(60.));
            assert_eq!(crate::ij_px_f(0.5, cx), px(0.75));
            assert_eq!(crate::ij_radius(20, cx), px(15.));
        });

        cx.update(|cx| crate::set_active(IjThemeKind::IslandsLight, cx));
        cx.update(|cx| {
            assert_eq!(cx.ij_theme().kind(), IjThemeKind::IslandsLight);
            assert!(!cx.ij_theme().is_dark());
            let theme = cx.theme();
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(theme.theme_name().as_ref(), "Islands Light");
            assert_eq!(theme.background, hsla("#F7F8F9"));
            assert_eq!(theme.title_bar, hsla("#E9EAEE"));
            assert_eq!(theme.sidebar, hsla("#FFFFFF"));
            assert_eq!(theme.tokens.background.color, theme.background);
            assert_eq!(theme.highlight_theme.name, "Islands Light");
            assert_eq!(
                theme.highlight_theme.style.editor_background,
                Some(hsla("#FFFFFF"))
            );
            // The zoom survives the theme change.
            assert_eq!(theme.font_size, px(19.5));
            assert_eq!(crate::scale(cx), 1.5);
        });

        cx.update(|cx| crate::set_density(IjDensity::Compact, cx));
        cx.update(|cx| {
            assert_eq!(cx.ij_density(), IjDensity::Compact);
            assert_eq!(cx.ij_tokens().main_toolbar().height(), 32);
            assert_eq!(cx.ij_tokens().island().arc(), 16);
            // "Component.arc.compact": 6.
            assert_eq!(cx.theme().radius, px(3.));
            assert_eq!(cx.theme().font_size, px(19.5));
        });

        // Asking the Kit for the dark mode loads the registered dark theme,
        // which is still Islands Dark from `init`, not the Kit default.
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        cx.update(|cx| {
            assert_eq!(cx.theme().theme_name().as_ref(), "Islands Dark");
            assert_eq!(cx.theme().background, hsla("#191A1C"));
        });
    }

    #[gpui_kit::test]
    fn themes_registry_holds_every_builtin(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(crate::init);
        cx.update(|cx| {
            let themes = crate::themes(cx);
            let ids: Vec<&str> = themes.iter().map(|theme| theme.id()).collect();
            assert_eq!(ids, ["Islands Dark", "Islands Light"]);
            for kind in IjThemeKind::ALL {
                let theme = themes.get(kind);
                assert_eq!(theme.kind(), kind);
                assert_eq!(theme.is_dark(), kind.is_dark());
                assert_eq!(theme.resolved().unresolved(), &[]);
                assert!(theme.scheme().default_background().is_some());
            }
        });
    }
}
