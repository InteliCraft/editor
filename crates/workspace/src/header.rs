//! Pieces of the window header: the Islands frame gradient and the project
//! widget with its avatar.

use std::path::Path;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Decorations, ElementId, FontWeight, IntoElement, MouseButton, Pixels,
    SharedString, Window, WindowButton, WindowButtonLayout, div, linear_color_stop,
    linear_gradient, svg,
};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_radius};
use ij_ui::IjTooltip;

/// The number of project colors, `RecentProjectColorPalette.COLOR_COUNT`.
pub(crate) const PROJECT_COLOR_COUNT: i32 = 9;

/// Java's `String.hashCode` over UTF-16 code units.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// The palette entry of a project that has no stored entry and nowhere to
/// store one: `abs(id.hashCode() % ProjectIconPalette.gradients.size)` over
/// the system-independent path, as `RecentProjectIconHelper` colors the
/// icon of a project it cannot keep a color for (a non-local one).
///
/// A local project's color is not a function of its path: see
/// [`next_project_color_index`].
pub(crate) fn project_color_index(root: &Path) -> usize {
    let path = root.to_string_lossy().replace('\\', "/");
    (java_hash(&path) % PROJECT_COLOR_COUNT).unsigned_abs() as usize
}

/// The palette entry a newly opened project gets
/// (`ProjectWindowCustomizerService.getOrGenerateAssociatedColorIndex`):
/// one past the entry the previous new project got, kept application-wide
/// under `LAST_CALCULATED_COLOR_INDEX_KEY`, starting from a random entry.
/// The project then keeps its entry (`ProjectColorInfo.associatedIndex` in
/// its workspace file and `RecentProjectColorInfo` in the recent projects),
/// so the frame gradient and the avatar stay the same across sessions.
pub(crate) fn next_project_color_index(last: Option<usize>, random: usize) -> usize {
    let count = PROJECT_COLOR_COUNT as usize;
    (last.unwrap_or(random % count) + 1) % count
}

/// A stored entry, if it is one of the palette's
/// (`getAssociatedColorIndex`).
pub(crate) fn valid_color_index(index: Option<usize>) -> Option<usize> {
    index.filter(|&index| index < PROJECT_COLOR_COUNT as usize)
}

/// `AvatarUtils.initials`: camel-case capitals, else the first letters of
/// the first and last words.
pub(crate) fn project_initials(name: &str) -> SharedString {
    let camel: String = name
        .chars()
        .skip_while(|c| !c.is_alphabetic())
        .take_while(|c| c.is_alphanumeric())
        .enumerate()
        .filter(|(ix, c)| *ix == 0 || c.is_uppercase())
        .map(|(_, c)| c)
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if camel.chars().count() == 2 {
        return camel.into();
    }
    for delimiter in [' ', ',', '-', '_', '.'] {
        let words: Vec<String> = name
            .split(delimiter)
            .map(|word| word.chars().filter(|c| c.is_alphanumeric()).collect())
            .filter(|word: &String| !word.is_empty())
            .collect();
        if words.len() >= 2 {
            let first = words[0].chars().next();
            let last = words[words.len() - 1].chars().next();
            return first
                .into_iter()
                .chain(last)
                .collect::<String>()
                .to_uppercase()
                .into();
        }
    }
    camel.into()
}

/// The frame gradient of the Islands themes (`IslandsGradientPainter`):
/// a horizontal ramp from the frame color to the project color at
/// `center_x` and back over `RecentProject.MainToolbarGradient.width`,
/// fading into the frame color over its height.
///
/// IntelliJ renders it per pixel with dithering; this paints it with two
/// horizontal GPUI gradients and a vertical fade on top, which is the same
/// function up to 8-bit banding.
pub(crate) fn frame_gradient(center_x: Pixels, color_index: usize, cx: &App) -> impl IntoElement {
    let tokens = cx.ij_tokens();
    let colors = tokens.project_color();
    let main = tokens.main_window().background();
    let start = colors.gradient_starts()[color_index];
    // `ColorUtil.blendColorsInRgb(main, center, 0.85 * alpha)`.
    let ratio = colors.gradient_blend() * f32::from(start.alpha()) / 255.;
    let blended = start.with_alpha((ratio * 255.).round() as u8).over(main);
    let fade_to = main;
    let fade_from = main.with_alpha(0);
    let width = ij_px(colors.gradient_width(), cx);
    let height = ij_px(colors.gradient_height(), cx);
    div()
        .absolute()
        .top_0()
        .left_0()
        .h(height)
        .w(center_x + width)
        .flex()
        .flex_row()
        .child(div().h_full().w(center_x).bg(linear_gradient(
            90.,
            linear_color_stop(main, 0.),
            linear_color_stop(blended, 1.),
        )))
        .child(div().h_full().w(width).bg(linear_gradient(
            90.,
            linear_color_stop(blended, 0.),
            linear_color_stop(main, 1.),
        )))
        .child(div().absolute().inset_0().bg(linear_gradient(
            180.,
            linear_color_stop(fade_from, 0.),
            linear_color_stop(fade_to, 1.),
        )))
}

/// The product icon at the start of the header (`CustomHeader.productIcon`):
/// Intelicraft's mark, a rounded square in the accent colors with "IC", as on
/// the Welcome screen. It draws no vendor logo.
#[derive(IntoElement)]
pub(crate) struct ProductIcon;

impl RenderOnce for ProductIcon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let button = *cx.ij_tokens().button();
        let colors = *cx.ij_tokens().project_color();
        let size = ij_px(cx.ij_tokens().main_toolbar().product_icon_size(), cx);
        div()
            .id("product-icon")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(size * colors.avatar_arc_ratio() / 2.)
            .bg(button.default_background())
            .text_color(button.default_foreground())
            .text_size(size * colors.avatar_font_ratio())
            .line_height(size)
            .font_weight(FontWeight::BOLD)
            .child("IC")
    }
}

/// Which window buttons the header draws at its right end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameButtons {
    /// The buttons of the desktop's button layout, while the window is
    /// client-side decorated: IntelliJ's `LinuxResizableCustomFrameButtons`
    /// follows the desktop setting the same way. Linux only; macOS and
    /// Windows draw their own.
    #[default]
    Desktop,
    /// These buttons, always: a fixed set for a rendering that has no
    /// desktop to ask.
    Fixed(Vec<WindowButton>),
}

impl FrameButtons {
    /// The buttons to draw in `window`, left to right.
    fn resolve(&self, window: &Window, cx: &App) -> Vec<WindowButton> {
        match self {
            Self::Fixed(buttons) => buttons.clone(),
            Self::Desktop => {
                if !cfg!(target_os = "linux")
                    || !matches!(window.window_decorations(), Decorations::Client { .. })
                {
                    return Vec::new();
                }
                let layout = cx
                    .button_layout()
                    .unwrap_or_else(WindowButtonLayout::linux_default);
                let supported = window.window_controls();
                layout
                    .left
                    .into_iter()
                    .chain(layout.right)
                    .flatten()
                    .filter(|button| match button {
                        WindowButton::Minimize => supported.minimize,
                        WindowButton::Maximize => supported.maximize,
                        WindowButton::Close => true,
                    })
                    .collect()
            }
        }
    }
}

/// The window buttons of the header (`LinuxCustomFrameButtons`), drawn as
/// IntelliJ's KDE icon pack draws them: chevrons for minimize and maximize
/// and a disc with a cross for close. Each takes a
/// `TitlePane.Button.preferredSize` slot.
#[derive(IntoElement)]
pub(crate) struct FrameButtonRow {
    buttons: FrameButtons,
}

impl FrameButtonRow {
    pub(crate) fn new(buttons: FrameButtons) -> Self {
        Self { buttons }
    }
}

impl RenderOnce for FrameButtonRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().main_toolbar();
        let slot = tokens.window_button_size();
        let hover = tokens.window_button_hover_background();
        let disc = ij_px(tokens.window_close_disc_size(), cx);
        let mode = cx.theme().mode;
        let maximized = window.is_maximized();
        let buttons = self.buttons.resolve(window, cx);
        div()
            .id("frame-buttons")
            .flex()
            .flex_row()
            .flex_none()
            .h_full()
            .children(buttons.into_iter().map(|button| {
                let (id, label, glyph) = match button {
                    WindowButton::Minimize => {
                        ("minimize", "Minimize", icons::general::CHEVRON_DOWN)
                    }
                    WindowButton::Maximize if maximized => {
                        ("restore", "Restore", icons::general::CHEVRON_UP)
                    }
                    WindowButton::Maximize => ("maximize", "Maximize", icons::general::CHEVRON_UP),
                    WindowButton::Close => ("close", "Close", icons::general::CLOSE_SMALL),
                };
                let close = button == WindowButton::Close;
                let color = if close {
                    tokens.window_close_disc_foreground()
                } else {
                    tokens.window_button_foreground()
                };
                let glyph = svg()
                    .path(glyph.asset_path(ij_assets::IconSize::Small, mode))
                    .size(ij_assets::IconSize::Small.pixels(window.rem_size()))
                    .flex_none()
                    .text_color(color);
                BaseButton::new(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(ij_px(slot.width, cx))
                    .h_full()
                    .accessibility_label(label)
                    .when(!close, |this| this.hover(|style| style.bg(hover)))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match button {
                            WindowButton::Minimize => window.minimize_window(),
                            WindowButton::Maximize => window.zoom_window(),
                            WindowButton::Close => {
                                if crate::Workspace::can_close_window(window, cx) {
                                    window.remove_window();
                                }
                            }
                        }
                    })
                    .child(if close {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(disc)
                            .rounded(disc / 2.)
                            .bg(tokens.window_close_disc_background())
                            .child(glyph)
                            .into_any_element()
                    } else {
                        glyph.into_any_element()
                    })
            }))
    }
}

/// Keep the Home and project dropdowns on the same commands as File.
pub(crate) fn project_menu(home: bool, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    use ij_ui::MenuItem;
    ij_ui::open_context_menu(event.position(), window, cx, |menu, _, cx| {
        let menu = menu
            .item(MenuItem::run_action("NewProject", "New Project…", cx))
            .item(MenuItem::run_action("OpenFile", "Open…", cx));
        if home {
            menu
        } else {
            menu.separator()
                .item(MenuItem::run_action("CloseProject", "Close Project", cx))
        }
    });
}

/// The project widget of the main toolbar: the project avatar, the name and
/// a chevron, drawn as a `MainToolbar.Dropdown` combo.
#[derive(IntoElement)]
pub(crate) struct ProjectWidget {
    id: ElementId,
    name: SharedString,
    color_index: usize,
    root: std::path::PathBuf,
}

impl ProjectWidget {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        name: SharedString,
        color_index: usize,
        root: &Path,
    ) -> Self {
        Self {
            id: id.into(),
            name,
            color_index,
            root: root.to_owned(),
        }
    }
}

impl RenderOnce for ProjectWidget {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let toolbar = *cx.ij_tokens().main_toolbar();
        let colors = *cx.ij_tokens().project_color();
        let focus = cx.ij_tokens().component().focus_color();
        let ring = cx.ij_tokens().component().focus_width();
        let insets = toolbar.dropdown_insets();
        let hover = toolbar.dropdown_hover_background();
        let pressed = toolbar.dropdown_pressed_background();
        let avatar_size = toolbar.button_icon_size();
        let initials = project_initials(&self.name);
        let name = if ij_ui::AppearanceOptions::get(cx).full_path() {
            SharedString::from(self.root.display().to_string())
        } else {
            self.name
        };
        let label = name.clone();
        BaseButton::new(self.id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(toolbar.button_size().height, cx))
            .pl(ij_px(insets.left - ring, cx))
            .pr(ij_px(insets.right - ring, cx))
            .rounded(ij_radius(toolbar.dropdown_arc(), cx))
            .border(ij_px(ring, cx))
            .border_color(IjColor::TRANSPARENT)
            .hover(|style| style.bg(hover))
            .active(|style| style.bg(pressed))
            .focus_visible(|style| style.border_color(focus))
            .text_color(toolbar.foreground())
            .accessibility_label(name.clone())
            .tooltip(move |window, cx| {
                IjTooltip::new(SharedString::from(format!("Project: {name}"))).build(window, cx)
            })
            .on_click(|event, window, cx| project_menu(false, event, window, cx))
            .child(ProjectAvatar {
                initials,
                start: colors.avatar_starts()[self.color_index],
                end: colors.avatar_ends()[self.color_index],
                size: avatar_size,
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .ml(ij_px(toolbar.dropdown_icon_text_gap(), cx))
                    .max_w(window.viewport_size().width / 3.)
                    .truncate()
                    .child(label),
            )
            // `ToolbarComboButtonUI.BEFORE_CHEVRON_GAP`.
            .child(
                div()
                    .flex_none()
                    .ml(ij_px(toolbar.dropdown_chevron_gap(), cx))
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
            )
    }
}

/// `AvatarUtils.generateColoredAvatar`: a rounded square with a diagonal
/// gradient from the bottom-left (`Avatar.End`) to the top-right
/// (`Avatar.Start`) and white initials in JetBrains Mono semibold.
#[derive(IntoElement)]
struct ProjectAvatar {
    initials: SharedString,
    start: IjColor,
    end: IjColor,
    size: i32,
}

impl RenderOnce for ProjectAvatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *cx.ij_tokens().project_color();
        let size = ij_px(self.size, cx);
        let radius = size * colors.avatar_arc_ratio() / 2.;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(radius)
            .bg(linear_gradient(
                45.,
                linear_color_stop(self.end, 0.),
                linear_color_stop(self.start, 1.),
            ))
            .font_family(ij_assets::EDITOR_FONT_FAMILY)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(size * colors.avatar_font_ratio())
            .text_color(colors.avatar_foreground())
            .child(self.initials)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_follow_avatar_utils() {
        assert_eq!(project_initials("MyProject").as_ref(), "MP");
        assert_eq!(project_initials("my-project").as_ref(), "MP");
        assert_eq!(project_initials("John Smith Harris").as_ref(), "JH");
        assert_eq!(project_initials("intelicraft").as_ref(), "I");
    }

    #[test]
    fn project_color_follows_the_java_hash_of_the_path() {
        // "abc".hashCode() == 96354, and 96354 % 9 == 0.
        assert_eq!(java_hash("abc"), 96354);
        assert_eq!(project_color_index(Path::new("abc")), 0);
        // A negative hash: -1190100662 % 9 == -8 in Java, so entry 8.
        let path = "/home/user/projects/inventory";
        assert_eq!(java_hash(path), -1190100662);
        assert_eq!(project_color_index(Path::new(path)), 8);
    }

    #[test]
    fn new_projects_take_the_next_color_after_the_last_one() {
        // IDEA 2026.3.1's own record of the visual fixtures, in
        // `options/recentProjects.xml` and `options/other.xml`: the app
        // fixture opened as entry 6, the commit fixture right after it as 7,
        // and `LAST_CALCULATED_COLOR_INDEX_KEY` stayed at 7.
        assert_eq!(next_project_color_index(Some(6), 0), 7);
        // `(last + 1) % COLOR_COUNT`.
        assert_eq!(next_project_color_index(Some(8), 0), 0);
        // The first new project ever starts one past a random entry.
        assert_eq!(next_project_color_index(None, 4), 5);
        assert_eq!(next_project_color_index(None, 17), 0);
    }

    #[test]
    fn stored_colors_outside_the_palette_are_ignored() {
        assert_eq!(valid_color_index(Some(7)), Some(7));
        assert_eq!(valid_color_index(Some(9)), None);
        assert_eq!(valid_color_index(None), None);
    }
}
