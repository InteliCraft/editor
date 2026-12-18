//! IntelliJ's line caret: a `CARET_COLOR` bar as wide as the
//! `editor.caret.width` registry key (2px in the New UI), as tall as the font,
//! centered in the line, blinking every `CARET_BLINKING_PERIOD`.
//!
//! The gpui-base engine paints its own caret 1px wide, from a private
//! constant. The editor keeps that caret invisible (`EditorLook` gives it the
//! smallest positive alpha) and paints this one over the text instead, from
//! the engine's current-frame layout: [`EditorState::range_to_bounds`] at each
//! selection head, clipped to the text area.

use std::time::Duration;

use gpui_kit::base::input::EditorState;
use gpui_kit::{
    App, Bounds, ContentMask, Context, Focusable as _, Hsla, IntoElement, Pixels, Styled as _,
    Task, WeakEntity, Window, canvas, fill, point, px, size,
};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::style::{EditorLook, EditorMetrics};

/// The caret's blink phase. Typing and caret moves restart it visible, as
/// IntelliJ's `EditorImpl.CaretCursor.activate` does.
pub(crate) struct CaretBlink {
    period: Duration,
    visible: bool,
    active: bool,
    epoch: u64,
    _task: Task<()>,
}

impl CaretBlink {
    pub(crate) fn new(period: Duration) -> Self {
        Self {
            period,
            visible: false,
            active: false,
            epoch: 0,
            _task: Task::ready(()),
        }
    }

    /// Changes the blink period (zero keeps the caret shown) and restarts
    /// the phase.
    pub(crate) fn set_period(&mut self, period: Duration, cx: &mut Context<Self>) {
        if self.period != period {
            self.period = period;
            self.restart(cx);
        }
    }

    /// The blink period.
    pub(crate) fn period(&self) -> Duration {
        self.period
    }

    /// Whether the caret is in its visible phase.
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }

    /// Starts blinking from the visible phase: the editor got focus.
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) {
        self.active = true;
        self.restart(cx);
    }

    /// Stops blinking and hides the caret: the editor lost focus.
    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        self.active = false;
        self.epoch = self.epoch.wrapping_add(1);
        self._task = Task::ready(());
        if self.visible {
            self.visible = false;
            cx.notify();
        }
    }

    /// Shows the caret and restarts the phase, after an edit or a caret move.
    pub(crate) fn restart(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        if !self.visible {
            self.visible = true;
            cx.notify();
        }
        if self.period.is_zero() {
            return;
        }
        let (epoch, period) = (self.epoch, self.period);
        self._task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(period).await;
                let toggled = this.update(cx, |this, cx| {
                    if this.epoch != epoch {
                        return false;
                    }
                    this.visible = !this.visible;
                    cx.notify();
                    true
                });
                if !matches!(toggled, Ok(true)) {
                    break;
                }
            }
        });
    }
}

/// What the caret painter needs, resolved in the view's render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaretLook {
    /// `CARET_COLOR`.
    color: Hsla,
    /// `editor.caret.width`, scaled.
    width: Pixels,
    /// The editor font's metrics height.
    height: Pixels,
}

impl CaretLook {
    pub(crate) fn resolve(
        look: &EditorLook,
        metrics: &EditorMetrics,
        window: &Window,
        cx: &App,
    ) -> Self {
        Self {
            color: look.caret(),
            width: ij_px(cx.ij_tokens().code_editor().caret_width(), cx),
            height: metrics.font_height(window),
        }
    }

    /// The caret's width.
    #[cfg(test)]
    pub(crate) fn width(&self) -> Pixels {
        self.width
    }
}

/// An overlay that paints the carets of `state`, one per selection, at the
/// selection head. Place it after the editor element so it paints over the
/// text.
pub(crate) fn caret_overlay(state: WeakEntity<EditorState>, look: CaretLook) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let Some(state) = state.upgrade() else {
                return;
            };
            paint_carets(state.read(cx), look, window, cx);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn paint_carets(state: &EditorState, look: CaretLook, window: &mut Window, cx: &App) {
    if !state.focus_handle(cx).is_focused(window) || !window.is_window_active() {
        return;
    }
    let input = state.input_bounds();
    let text_left = input.origin.x + state.line_number_width();
    if text_left >= input.right() {
        return;
    }
    let clip = Bounds::from_corners(point(text_left, input.top()), input.bottom_right());
    // `EditorCaretPainter.paintCaret`: a caret wider than one pixel moves left
    // by one device pixel, to cover the antialiased edge of the glyph before.
    let device_pixel = px(1. / window.scale_factor());
    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
        for (range, reversed) in state.selections() {
            let head = if reversed { range.start } else { range.end };
            let Some(line) = state.range_to_bounds(&(head..head)) else {
                continue;
            };
            let shift = if look.width > device_pixel && line.left() > text_left {
                device_pixel
            } else {
                Pixels::ZERO
            };
            let top = line.top() + (line.size.height - look.height) / 2.;
            window.paint_quad(fill(
                Bounds::new(
                    point(line.left() - shift, top),
                    size(look.width, look.height),
                ),
                look.color,
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn the_caret_is_as_wide_as_the_registry_says(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            ij_theme::init(cx);
        });
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let look = EditorLook::resolve(cx);
            let metrics = EditorMetrics::resolve(cx);
            let caret = CaretLook::resolve(&look, &metrics, window, cx);
            // `editor.caret.width=2`, not the engine's 1px.
            assert_eq!(caret.width(), ij_px(2, cx));
            assert!(caret.width() > px(1.));
            assert_eq!(caret.color, look.caret());
            assert_eq!(caret.height, metrics.font_height(window));
            // The engine's own caret is painted invisible.
            assert!(look.editor_style().caret.a < 1e-6);
        });
    }
}
