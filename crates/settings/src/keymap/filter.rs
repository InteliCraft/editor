//! The Find Shortcut popup of Find Actions by Shortcut
//! (`ShortcutFilteringPanel`): a first-stroke field, a "Second stroke"
//! check box and a second-stroke field. Every keystroke is recorded, Escape
//! included; Escape pressed twice closes the popup.

use std::rc::Rc;

use actions::{KeyboardShortcut, Shortcut};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, FocusHandle, IntoElement, Keystroke, Render, Subscription, Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::JbPopup;

use super::strokes::{ModifierTaps, Recorded, StrokeField, is_plain, stroke_field};
use crate::widgets::CheckBox;

/// What a change of the filter does.
pub(crate) type FilterChanged = Rc<dyn Fn(Option<Shortcut>, &mut Window, &mut App)>;

/// The Find Shortcut popup's content.
pub struct ShortcutFilterPopup {
    first: StrokeField,
    second: StrokeField,
    second_enabled: bool,
    taps: ModifierTaps,
    escape_pressed: bool,
    on_change: FilterChanged,
    _intercept: Subscription,
}

impl ShortcutFilterPopup {
    pub(crate) fn new(
        current: Option<Shortcut>,
        on_change: FilterChanged,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |event, window, cx| {
            weak.update(cx, |this, cx| this.intercept(&event.keystroke, window, cx))
                .ok();
        });
        let mut first = StrokeField::new(cx);
        let mut second = StrokeField::new(cx);
        let mut second_enabled = false;
        match current {
            Some(Shortcut::Keyboard(keyboard)) => {
                first.set_stroke(Some(keyboard.first().clone()));
                second_enabled = keyboard.second().is_some();
                second.set_stroke(keyboard.second().cloned());
            }
            Some(Shortcut::DoubleModifier(key)) => first.set_gesture(key),
            _ => {}
        }
        Self {
            first,
            second,
            second_enabled,
            taps: ModifierTaps::default(),
            escape_pressed: false,
            on_change,
            _intercept: intercept,
        }
    }

    /// The first-stroke field's focus, focused when the popup opens.
    pub fn focus_handle(&self) -> &FocusHandle {
        self.first.focus_handle()
    }

    /// The shortcut the fields make.
    pub fn shortcut(&self) -> Option<Shortcut> {
        if let Some(gesture) = self.first.gesture() {
            return Some(Shortcut::DoubleModifier(gesture));
        }
        let first = self.first.stroke()?.clone();
        let second = self
            .second_enabled
            .then(|| self.second.stroke().cloned())
            .flatten();
        Some(Shortcut::Keyboard(KeyboardShortcut::new(first, second)))
    }

    fn intercept(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let in_first = self.first.focus_handle().is_focused(window);
        let in_second = self.second_enabled && self.second.focus_handle().is_focused(window);
        if !in_first && !in_second {
            return;
        }
        cx.stop_propagation();
        let escape = is_plain(keystroke, "escape");
        if escape && self.escape_pressed {
            window.close_dialog(cx);
            return;
        }
        self.escape_pressed = escape;
        match self.taps.read(keystroke) {
            Recorded::Stroke(stroke) if in_second => self.second.set_stroke(Some(stroke)),
            Recorded::Stroke(stroke) => {
                self.first.set_stroke(Some(stroke));
                if self.second_enabled {
                    self.second.focus_handle().clone().focus(window, cx);
                }
            }
            Recorded::Gesture(key) if in_first => {
                self.second_enabled = false;
                self.first.set_gesture(key);
            }
            _ => return,
        }
        self.changed(window, cx);
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_change)(self.shortcut(), window, cx);
        cx.notify();
    }

    fn set_second_enabled(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.second_enabled = enabled;
        if enabled && self.first.gesture().is_some() {
            self.first.set_stroke(None);
        }
        let target = if enabled && self.first.stroke().is_some() {
            self.second.focus_handle().clone()
        } else {
            self.first.focus_handle().clone()
        };
        target.focus(window, cx);
        self.changed(window, cx);
    }
}

impl Render for ShortcutFilterPopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().keymap();
        let toggle = cx.entity().downgrade();
        JbPopup::new().title("Find Shortcut").child(
            div()
                .id("keymap-find-shortcut")
                .test_support()
                .flex()
                .flex_col()
                .gap(ij_px(tokens.filter_gap(), cx))
                .p(ij_px(tokens.filter_inset(), cx))
                .w(ij_px(
                    tokens.filter_field_width() + tokens.filter_inset() * 2,
                    cx,
                ))
                .child(div().flex().child(stroke_field(
                    "keymap-find-first",
                    &self.first,
                    true,
                    true,
                    None,
                    window,
                    cx,
                )))
                .child(
                    CheckBox::new("keymap-find-second-enabled")
                        .label("Second stroke")
                        .checked(self.second_enabled)
                        .on_click(move |checked, window, cx| {
                            toggle
                                .update(cx, |this, cx| {
                                    this.set_second_enabled(*checked, window, cx)
                                })
                                .ok();
                        }),
                )
                .when(self.second_enabled, |this| {
                    this.child(div().flex().child(stroke_field(
                        "keymap-find-second",
                        &self.second,
                        true,
                        true,
                        None,
                        window,
                        cx,
                    )))
                }),
        )
    }
}
