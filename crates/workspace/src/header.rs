//! Pieces of the window header: the Islands frame gradient and the project
//! widget with its avatar.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, IntoElement, Pixels, SharedString, Window, div,
    linear_color_stop, linear_gradient,
};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_radius};
use ij_ui::IjTooltip;

/// The palette entry of a project. IntelliJ assigns entries in turn and
/// remembers them; a hash of the project root gives a stable entry without
/// that state.
pub(crate) fn project_color_index(root: &Path) -> usize {
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    (hasher.finish() % 9) as usize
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

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The project widget of the main toolbar: the project avatar, the name and
/// a chevron, drawn as a `MainToolbar.Dropdown` combo.
#[derive(IntoElement)]
pub(crate) struct ProjectWidget {
    id: ElementId,
    name: SharedString,
    color_index: usize,
    on_click: Option<ClickHandler>,
}

impl ProjectWidget {
    pub(crate) fn new(id: impl Into<ElementId>, name: SharedString, color_index: usize) -> Self {
        Self {
            id: id.into(),
            name,
            color_index,
            on_click: None,
        }
    }
}

impl RenderOnce for ProjectWidget {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let toolbar = *cx.ij_tokens().main_toolbar();
        let colors = *cx.ij_tokens().project_color();
        let focus = cx.ij_tokens().component().focus_color();
        let ring = cx.ij_tokens().component().focus_width();
        let insets = toolbar.dropdown_insets();
        let hover = toolbar.dropdown_hover_background();
        let pressed = toolbar.dropdown_pressed_background();
        let avatar_size = toolbar.button_icon_size();
        let initials = project_initials(&self.name);
        let name = self.name.clone();
        let on_click = self.on_click;
        BaseButton::new(self.id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(toolbar.button_size().height, cx))
            .pl(ij_px(insets.left - ring, cx))
            .pr(ij_px(insets.right - ring, cx))
            .gap(ij_px(toolbar.dropdown_icon_text_gap(), cx))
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
            .when_some(on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(ProjectAvatar {
                initials,
                start: colors.avatar_starts()[self.color_index],
                end: colors.avatar_ends()[self.color_index],
                size: avatar_size,
            })
            .child(div().whitespace_nowrap().child(self.name))
            .child(IjIcon::new(icons::general::CHEVRON_DOWN))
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
}
