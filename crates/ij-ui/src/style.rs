//! Shared presentation helpers: font sizes, insets, and the button look.

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::*;
use gpui_kit::{App, Hsla, Pixels, Styled};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, IjColor, IjInsets, ij_px};

/// A pinned interaction look for a button.
///
/// IntelliJ keeps a button's hover or pressed look while its popup is open;
/// the same pinning shows a state in a static preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Highlight {
    /// Follow the pointer.
    #[default]
    None,
    /// Show the hover look.
    Hovered,
    /// Show the pressed look.
    Pressed,
}

/// The UI font size with an IntelliJ `fontSizeOffset` applied.
pub(crate) fn ui_font_size(offset: i32, cx: &App) -> Pixels {
    ij_px(UI_FONT_SIZE + offset, cx)
}

/// The top padding that puts the baseline of a vertically centered line of
/// label text where Swing draws it in a `height` box:
/// `(height - fontHeight) / 2 + ascent` with the label font's integer
/// metrics (`SimpleColoredComponent.getTextBaseLine`).
///
/// GPUI centers the line box on the font's own, fractional ascent and
/// descent, which leaves the baseline a fraction of a pixel higher.
/// Padding moves a centered box by half its amount.
pub(crate) fn label_baseline_padding(height: i32, cx: &App) -> Pixels {
    let text = cx.ij_tokens().text();
    let scale = ij_theme::scale(cx);
    let size = ui_font_size(0, cx);
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&gpui_kit::font(ij_assets::UI_FONT_FAMILY));
    let ascent = text_system.ascent(font_id, size).as_f32();
    let descent = text_system.descent(font_id, size).as_f32().abs();
    let height = height as f32 * scale;
    let centered = height / 2. - (ascent + descent) / 2. + ascent;
    let swing = ((height - text.label_font_height() as f32 * scale) / 2.).floor()
        + text.label_font_ascent() as f32 * scale;
    // A quarter pixel past the whole number keeps the result clear of the
    // rounding of the glyph origin, whichever way it goes.
    const CLEARANCE: f32 = 0.25;
    // Measured runtime geometry: the difference between two baselines.
    gpui_kit::px(((swing + CLEARANCE - centered) * 2.).max(0.))
}

/// Applies insets as padding.
pub(crate) fn padding<E: Styled>(element: E, insets: IjInsets, cx: &App) -> E {
    element
        .pt(ij_px(insets.top, cx))
        .pl(ij_px(insets.left, cx))
        .pb(ij_px(insets.bottom, cx))
        .pr(ij_px(insets.right, cx))
}

/// The colors and arc of a toolbar-like icon button.
#[derive(Clone, Copy)]
pub(crate) struct ButtonLook {
    pub hover: IjColor,
    pub pressed: IjColor,
    pub selected: IjColor,
    pub radius: Pixels,
}

/// Paints the `IdeaActionButtonLook` states on a base button: a rounded
/// fill for hover, pressed, and selected, and a focus ring for keyboard
/// focus. Disabled buttons do not react to the pointer.
pub(crate) fn apply_look(
    button: BaseButton,
    look: ButtonLook,
    highlight: Highlight,
    selected: bool,
    disabled: bool,
    cx: &App,
) -> BaseButton {
    let component = cx.ij_tokens().component();
    let focus: Hsla = component.focus_color().into();
    let pinned = match highlight {
        Highlight::None => None,
        Highlight::Hovered => Some(look.hover),
        Highlight::Pressed => Some(look.pressed),
    };
    let rest = if selected {
        Some(look.selected)
    } else {
        pinned
    };
    button
        .rounded(look.radius)
        .border(ij_px(component.focus_width(), cx))
        .border_color(IjColor::TRANSPARENT)
        .when_some(rest, |this, color| this.bg(color))
        .when(!disabled && !selected, |this| {
            this.hover(|style| style.bg(look.hover))
                .active(|style| style.bg(look.pressed))
        })
        .focus_visible(|style| style.border_color(focus))
}

/// Applies `defaults` to `base` underneath the styles the caller already set
/// on it, so caller refinements (direction, size, padding) win.
pub(crate) fn under_caller_style(
    mut base: gpui_kit::Div,
    defaults: impl FnOnce(gpui_kit::Div) -> gpui_kit::Div,
) -> gpui_kit::Div {
    use gpui_kit::Refineable as _;
    let caller = std::mem::take(base.style());
    let mut styled = defaults(base);
    styled.style().refine(&caller);
    styled
}
