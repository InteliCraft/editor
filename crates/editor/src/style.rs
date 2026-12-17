//! The editor's look, resolved from the active IntelliJ theme: the engine's
//! [`InputEditorStyle`], typography, the gutter's line numbers, and the
//! attributes of diagnostics, matched braces and folded text.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::input::{
    DiagnosticColors, DiagnosticSeverity, EditorLineNumberRenderer, InputEditorStyle,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{
    App, Font, HighlightStyle, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, ShapedLine, SharedString, Styled as _, TextRun, TextStyle, Window, div, svg,
};
use ij_assets::{EDITOR_FONT_FAMILY, IconSize, icons};
use ij_theme::{ActiveIjTheme as _, EditorColorScheme, IjColor, IjTheme, ij_px};

use crate::highlight::{EffectMetrics, SchemeHighlightStyles, attributes_style};

/// Everything the editor paints with, resolved for one theme and UI scale.
#[derive(Clone)]
pub struct EditorLook {
    theme: Arc<IjTheme>,
    scale: f32,
    highlight: Arc<SchemeHighlightStyles>,
    style: InputEditorStyle,
    background: Hsla,
    foreground: Hsla,
    caret: Hsla,
    line_numbers: Hsla,
    line_number_on_caret_row: Hsla,
    right_margin: Option<Hsla>,
    matched_brace: HighlightStyle,
    folded_text: HighlightStyle,
    errors: SeverityLook,
    warnings: SeverityLook,
    weak_warnings: SeverityLook,
    information: SeverityLook,
}

/// How one diagnostic severity looks.
#[derive(Clone, Copy, Debug, Default)]
pub struct SeverityLook {
    /// The engine paints a wavy underline in this color; transparent when
    /// the scheme draws no underline for the severity.
    underline: Hsla,
    /// What the scheme adds beyond the underline (a background, a font).
    extra: HighlightStyle,
    /// The mark on the error stripe.
    stripe: Option<Hsla>,
}

impl SeverityLook {
    fn new(scheme: &EditorColorScheme, key: &str, metrics: EffectMetrics) -> Self {
        let Some(attributes) = scheme.attributes(key) else {
            return Self::default();
        };
        let mut extra = attributes_style(&attributes, metrics);
        let underline = extra
            .underline
            .take()
            .and_then(|underline| underline.color)
            .unwrap_or_default();
        Self {
            underline,
            extra,
            stripe: attributes.error_stripe_color().map(Hsla::from),
        }
    }

    /// The style a diagnostic range gets on top of the engine's underline.
    pub fn extra(&self) -> HighlightStyle {
        self.extra
    }

    /// Whether the extra style changes anything.
    pub fn has_extra(&self) -> bool {
        self.extra != HighlightStyle::default()
    }

    /// The error stripe color.
    pub fn stripe(&self) -> Option<Hsla> {
        self.stripe
    }
}

fn color(scheme: &EditorColorScheme, key: &str) -> Option<Hsla> {
    scheme.color(key).map(Hsla::from)
}

/// A color that, painted at `alpha` over `backdrop`, shows as `target`.
///
/// The engine paints indent guides at fixed opacities (0.85 and 0.6); this
/// undoes that so they come out in the scheme's exact colors.
fn unblend(target: IjColor, backdrop: IjColor, alpha: f32) -> IjColor {
    let channel = |target: u8, backdrop: u8| {
        let value = f32::from(backdrop) + (f32::from(target) - f32::from(backdrop)) / alpha;
        value.round().clamp(0., 255.) as u8
    };
    IjColor::from_rgb(
        channel(target.red(), backdrop.red()),
        channel(target.green(), backdrop.green()),
        channel(target.blue(), backdrop.blue()),
    )
}

/// The engine's opacity for indent guides (`editor_style.border.opacity(0.85)`).
const GUIDE_OPACITY: f32 = 0.85;
/// The engine's opacity for the caret's indent guide
/// (`editor_style.muted_foreground.opacity(0.6)`).
const ACTIVE_GUIDE_OPACITY: f32 = 0.6;

impl EditorLook {
    /// Resolves the look of the active theme.
    pub fn resolve(cx: &App) -> Self {
        let theme = cx.ij_theme().clone();
        let scale = ij_theme::scale(cx);
        let scheme = theme.scheme();
        let metrics = EffectMetrics::new(ij_px(1, cx), ij_px(2, cx));
        let highlight = Arc::new(SchemeHighlightStyles::new(scheme, metrics));
        let tokens = *cx.ij_tokens().code_editor();

        let background_color = scheme
            .default_background()
            .unwrap_or(cx.ij_tokens().editor().background());
        let foreground_color = scheme
            .default_foreground()
            .unwrap_or(cx.ij_tokens().editor().foreground());
        let background = Hsla::from(background_color);
        let foreground = Hsla::from(foreground_color);
        let guide = scheme
            .color("INDENT_GUIDE")
            .map(|guide| unblend(guide, background_color, GUIDE_OPACITY));
        let selected_guide = scheme
            .color("SELECTED_INDENT_GUIDE")
            .map(|guide| unblend(guide, background_color, ACTIVE_GUIDE_OPACITY));

        let errors = SeverityLook::new(scheme, "ERRORS_ATTRIBUTES", metrics);
        let warnings = SeverityLook::new(scheme, "WARNING_ATTRIBUTES", metrics);
        let weak_warnings = SeverityLook::new(scheme, "WEAK_WARNING_ATTRIBUTES", metrics);
        let information = SeverityLook::new(scheme, "INFORMATION_ATTRIBUTES", metrics);

        let fold_size = ij_px(tokens.fold_icon_size(), cx);
        let fold_color = Hsla::from(tokens.fold_icon_color());
        let mode = if theme.is_dark() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let fold_path: SharedString = icons::gutter::FOLD.asset_path(IconSize::Small, mode).into();
        let unfold_path: SharedString = icons::gutter::UNFOLD
            .asset_path(IconSize::Small, mode)
            .into();

        let caret = color(scheme, "CARET_COLOR").unwrap_or(foreground);
        let style = InputEditorStyle {
            foreground,
            muted_foreground: selected_guide.map(Hsla::from).unwrap_or(foreground),
            background,
            border: guide.map(Hsla::from).unwrap_or(background),
            selection: color(scheme, "SELECTION_BACKGROUND").unwrap_or_default(),
            // The engine's caret is a fixed 1px bar; the editor paints
            // IntelliJ's own (`caret.rs`) and keeps the engine's invisible.
            // A zero alpha would read as "unset" and fall back to the text
            // color, so the alpha is the smallest positive one.
            caret: caret.opacity(f32::MIN_POSITIVE),
            diagnostics: DiagnosticColors {
                error: errors.underline,
                warning: warnings.underline,
                info: weak_warnings.underline,
                hint: information.underline,
            },
            highlight_styles: highlight.clone(),
            editor_invisible: color(scheme, "WHITESPACES"),
            editor_active_line: color(scheme, "CARET_ROW_COLOR"),
            editor_gutter_background: color(scheme, "EDITOR_GUTTER_BACKGROUND")
                .or(Some(background)),
            fold_icon_renderer: Some(Rc::new(move |row, folded| {
                let path = if folded {
                    unfold_path.clone()
                } else {
                    fold_path.clone()
                };
                div()
                    .id(("fold-marker", row))
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(svg().path(path).size(fold_size).text_color(fold_color))
                    .into_any_element()
            })),
        };

        let matched_brace = scheme
            .attributes("MATCHED_BRACE_ATTRIBUTES")
            .map(|attributes| attributes_style(&attributes, metrics))
            .unwrap_or_default();
        let folded_text = scheme
            .attributes("FOLDED_TEXT_ATTRIBUTES")
            .map(|attributes| attributes_style(&attributes, metrics))
            .unwrap_or_default();

        Self {
            scale,
            highlight,
            style,
            background,
            foreground,
            caret,
            line_numbers: color(scheme, "LINE_NUMBERS_COLOR").unwrap_or(foreground),
            line_number_on_caret_row: color(scheme, "LINE_NUMBER_ON_CARET_ROW_COLOR")
                .unwrap_or(foreground),
            right_margin: color(scheme, "RIGHT_MARGIN_COLOR"),
            matched_brace,
            folded_text,
            errors,
            warnings,
            weak_warnings,
            information,
            theme,
        }
    }

    /// Whether this look still matches the active theme and scale.
    pub fn is_current(&self, cx: &App) -> bool {
        Arc::ptr_eq(&self.theme, cx.ij_theme()) && self.scale == ij_theme::scale(cx)
    }

    /// The engine style.
    pub fn editor_style(&self) -> InputEditorStyle {
        self.style.clone()
    }

    /// The scheme's syntax styles.
    pub fn highlight_styles(&self) -> &Arc<SchemeHighlightStyles> {
        &self.highlight
    }

    /// The editor background, the `TEXT` attributes' background.
    pub fn background(&self) -> Hsla {
        self.background
    }

    /// The default text color.
    pub fn foreground(&self) -> Hsla {
        self.foreground
    }

    /// `CARET_COLOR`.
    pub fn caret(&self) -> Hsla {
        self.caret
    }

    /// `RIGHT_MARGIN_COLOR`.
    pub fn right_margin(&self) -> Option<Hsla> {
        self.right_margin
    }

    /// `MATCHED_BRACE_ATTRIBUTES`.
    pub fn matched_brace(&self) -> HighlightStyle {
        self.matched_brace
    }

    /// `FOLDED_TEXT_ATTRIBUTES`.
    pub fn folded_text(&self) -> HighlightStyle {
        self.folded_text
    }

    /// The look of a diagnostic severity: errors, warnings, weak warnings
    /// (LSP information) and information (LSP hints), as IntelliJ's LSP
    /// client maps them.
    pub fn severity(&self, severity: DiagnosticSeverity) -> &SeverityLook {
        match severity {
            DiagnosticSeverity::Error => &self.errors,
            DiagnosticSeverity::Warning => &self.warnings,
            DiagnosticSeverity::Info => &self.weak_warnings,
            DiagnosticSeverity::Hint => &self.information,
        }
    }

    /// The line number renderer for this look. Rows in `covered` keep their
    /// place but show no number: a breakpoint is drawn over it. The renderer
    /// records the width of the numbers' lane in `lane`.
    pub(crate) fn line_numbers(
        &self,
        metrics: &EditorMetrics,
        covered: Rc<dyn Fn(usize) -> bool>,
        lane: LineNumberLane,
    ) -> LineNumbers {
        LineNumbers {
            font_size: metrics.line_number_font_size,
            gap: metrics.gutter_gap,
            color: self.line_numbers,
            active_color: self.line_number_on_caret_row,
            covered,
            lane,
        }
    }
}

/// The editor's typography and gutter geometry at the current UI scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorMetrics {
    font_size: Pixels,
    line_number_font_size: Pixels,
    line_spacing: f32,
    gutter_gap: Pixels,
    gutter_outer_margin: Pixels,
}

impl EditorMetrics {
    /// Reads the editor tokens.
    pub fn resolve(cx: &App) -> Self {
        let tokens = cx.ij_tokens().code_editor();
        Self {
            font_size: ij_px(tokens.font_size(), cx),
            line_number_font_size: ij_px(
                tokens.font_size() + tokens.line_number_font_size_delta(),
                cx,
            ),
            line_spacing: tokens.line_spacing(),
            gutter_gap: ij_px(tokens.gutter_gap_after_icons(), cx),
            gutter_outer_margin: ij_px(tokens.gutter_gap_between_areas(), cx),
        }
    }

    /// The editor font size.
    pub fn font_size(&self) -> Pixels {
        self.font_size
    }

    /// The editor font.
    pub fn font() -> Font {
        gpui_kit::font(EDITOR_FONT_FAMILY)
    }

    /// The margin at the outer edge of the gutter, before the line numbers.
    pub fn gutter_outer_margin(&self) -> Pixels {
        self.gutter_outer_margin
    }

    /// The editor font's metrics height: the rounded ascent plus the rounded
    /// descent. IntelliJ's line caret is this tall, centered in the line
    /// (`EditorView` caret height without `fullLineHeightCursor`).
    pub fn font_height(&self, window: &Window) -> Pixels {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&Self::font());
        let ascent = text_system.ascent(font_id, self.font_size).as_f32().round();
        let descent = text_system
            .descent(font_id, self.font_size)
            .as_f32()
            .abs()
            .round();
        // Measured runtime geometry, as in `line_height`.
        gpui_kit::px(ascent + descent)
    }

    /// IntelliJ's line height: `ceil(fontMetricsHeight * lineSpacing)`
    /// (`EditorView.getLineHeight`), where the font metrics height is the
    /// rounded ascent plus the rounded descent.
    pub fn line_height(&self, window: &Window) -> Pixels {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&Self::font());
        let ascent = text_system.ascent(font_id, self.font_size).as_f32().round();
        let descent = text_system
            .descent(font_id, self.font_size)
            .as_f32()
            .abs()
            .round();
        // Measured runtime geometry: the line box follows the shaped font,
        // which already carries the UI scale through the font size.
        gpui_kit::px(((ascent + descent) * self.line_spacing).ceil())
    }
}

/// The width of the gutter's line-number lane, as the line number renderer
/// last measured it. The lane starts at the left edge of the engine's input
/// bounds (`gutter_order` puts the numbers outermost), so its right edge is
/// where a breakpoint drawn over the numbers ends.
#[derive(Clone, Default)]
pub(crate) struct LineNumberLane(Rc<Cell<Pixels>>);

impl LineNumberLane {
    pub(crate) fn width(&self) -> Pixels {
        self.0.get()
    }
}

/// IntelliJ's gutter line numbers: the editor font one point smaller,
/// right-aligned, `LINE_NUMBERS_COLOR` with the caret row's number in
/// `LINE_NUMBER_ON_CARET_ROW_COLOR`.
pub struct LineNumbers {
    font_size: Pixels,
    gap: Pixels,
    color: Hsla,
    active_color: Hsla,
    covered: Rc<dyn Fn(usize) -> bool>,
    lane: LineNumberLane,
}

impl LineNumbers {
    fn font(body_style: &TextStyle) -> Font {
        let mut font = body_style.font();
        font.family = EDITOR_FONT_FAMILY.into();
        font
    }
}

impl EditorLineNumberRenderer for LineNumbers {
    fn measure_line_numbers(
        &self,
        digit_count: usize,
        body_style: &TextStyle,
        window: &Window,
    ) -> (Pixels, Pixels) {
        if digit_count == 0 {
            return (Pixels::ZERO, self.gap);
        }
        let font_id = window.text_system().resolve_font(&Self::font(body_style));
        let width = "0123456789"
            .chars()
            .map(|digit| {
                window
                    .text_system()
                    .layout_width(font_id, self.font_size, digit)
            })
            .fold(Pixels::ZERO, Pixels::max)
            * digit_count;
        self.lane.0.set(width);
        (width, self.gap)
    }

    fn resolve_line_number_baseline_offset(
        &self,
        body_style: &TextStyle,
        window: &Window,
    ) -> Pixels {
        // Center both lines in the row, then move the numbers so their
        // baseline meets the text's.
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&Self::font(body_style));
        let body_size = body_style.font_size.to_pixels(window.rem_size());
        let metrics = |size: Pixels| {
            (
                text_system.ascent(font_id, size),
                text_system.descent(font_id, size).abs(),
            )
        };
        let (body_ascent, body_descent) = metrics(body_size);
        let (ascent, descent) = metrics(self.font_size);
        (body_ascent - ascent) - ((body_ascent + body_descent) - (ascent + descent)) / 2.
    }

    fn shape_line_number(
        &self,
        number: usize,
        is_active: bool,
        body_style: &TextStyle,
        window: &Window,
        _: &App,
    ) -> ShapedLine {
        let label: SharedString = number.to_string().into();
        let color = if is_active {
            self.active_color
        } else {
            self.color
        };
        // A breakpoint over the line numbers hides the number
        // (`EditorGutterComponentImpl.paintLineNumbers`).
        let covered = number.checked_sub(1).is_some_and(|row| (self.covered)(row));
        let run = TextRun {
            len: label.len(),
            font: Self::font(body_style),
            color: if covered { color.opacity(0.) } else { color },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(label, self.font_size, &[run], None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unblend_inverts_the_engine_opacity() {
        let backdrop = IjColor::from_rgb_u32(0x191A1C);
        let target = IjColor::from_rgb_u32(0x323438);
        let painted = unblend(target, backdrop, GUIDE_OPACITY)
            .with_alpha((GUIDE_OPACITY * 255.).round() as u8)
            .over(backdrop);
        let close = |a: u8, b: u8| a.abs_diff(b) <= 1;
        assert!(close(painted.red(), target.red()));
        assert!(close(painted.green(), target.green()));
        assert!(close(painted.blue(), target.blue()));
    }
}
