//! Keystroke recording, as IntelliJ's `ShortcutTextField` does it: the
//! field shows the last keystroke pressed while it has the focus.
//!
//! Recording happens in a keystroke interceptor (`App::intercept_keystrokes`),
//! which runs before GPUI matches key bindings, so a keystroke bound to an
//! action, or the start of a two-stroke binding, is recorded rather than
//! run.

use std::rc::Rc;
use std::time::{Duration, Instant};

use actions::{KeyStroke, ModifierKey, Shortcut, display_shortcut};
use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, Keystroke, MouseButton, SharedString,
    Window, div, svg,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_radius};
use ij_ui::IjTooltip;

use crate::widgets::ui_font;

/// The longest gap between the two taps of a double-modifier gesture
/// (`ModifierDoubleClickShortcutDetector.DOUBLE_CLICK_TIMEOUT_MS`).
const DOUBLE_TAP: Duration = Duration::from_millis(300);

/// A field that records one keystroke.
pub(crate) struct StrokeField {
    focus: FocusHandle,
    stroke: Option<KeyStroke>,
    gesture: Option<ModifierKey>,
}

impl StrokeField {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            stroke: None,
            gesture: None,
        }
    }

    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn stroke(&self) -> Option<&KeyStroke> {
        self.stroke.as_ref()
    }

    pub(crate) fn gesture(&self) -> Option<ModifierKey> {
        self.gesture
    }

    pub(crate) fn set_stroke(&mut self, stroke: Option<KeyStroke>) {
        self.stroke = stroke;
        self.gesture = None;
    }

    pub(crate) fn set_gesture(&mut self, gesture: ModifierKey) {
        self.stroke = None;
        self.gesture = Some(gesture);
    }

    /// What the field shows: the keystroke, or the gesture as
    /// `KeymapUtil.getShortcutText` writes it ("Shift Shift").
    pub(crate) fn text(&self) -> Option<SharedString> {
        if let Some(gesture) = self.gesture {
            return Some(display_shortcut(&Shortcut::DoubleModifier(gesture)).into());
        }
        self.stroke.as_ref().map(|stroke| stroke.display().into())
    }
}

/// What a keystroke means to a focused stroke field.
pub(crate) enum Recorded {
    /// A keystroke to show.
    Stroke(KeyStroke),
    /// A modifier tapped twice.
    Gesture(ModifierKey),
    /// A first modifier tap, or a key without a name: swallow it.
    Nothing,
}

/// Tracks lone modifier taps to detect double-modifier gestures.
#[derive(Default)]
pub(crate) struct ModifierTaps {
    last: Option<(ModifierKey, Instant)>,
}

impl ModifierTaps {
    /// Reads a keystroke. GPUI reports a modifier pressed and released alone
    /// as a keystroke of that key without modifiers.
    pub(crate) fn read(&mut self, keystroke: &Keystroke) -> Recorded {
        let lone = match keystroke.key.as_str() {
            "shift" => Some(ModifierKey::Shift),
            "control" => Some(ModifierKey::Control),
            "alt" => Some(ModifierKey::Alt),
            "platform" => Some(ModifierKey::Meta),
            _ => None,
        };
        let Some(key) = lone else {
            self.last = None;
            return KeyStroke::from_gpui(keystroke).map_or(Recorded::Nothing, Recorded::Stroke);
        };
        let now = Instant::now();
        match self.last.take() {
            Some((previous, at)) if previous == key && now.duration_since(at) <= DOUBLE_TAP => {
                Recorded::Gesture(key)
            }
            _ => {
                self.last = Some((key, now));
                Recorded::Nothing
            }
        }
    }
}

/// Whether `keystroke` has no modifiers and is `key`.
pub(crate) fn is_plain(keystroke: &Keystroke, key: &str) -> bool {
    keystroke.key == key && keystroke.modifiers.number_of_modifiers() == 0
}

/// The keystrokes a stroke field cannot record, because they confirm,
/// cancel or move the focus; its "+" button sets them
/// (`ShortcutTextField.getKeyStrokes`: Enter, Escape, then Swing's forward
/// and backward focus traversal keys).
const SPECIAL_KEYS: [&str; 6] = [
    "ENTER",
    "ESCAPE",
    "TAB",
    "control TAB",
    "shift TAB",
    "control shift TAB",
];

/// The special keystrokes, in the order of the "+" button's menu.
pub(crate) fn special_keystrokes() -> Vec<KeyStroke> {
    SPECIAL_KEYS
        .iter()
        .filter_map(|key| KeyStroke::parse(key).ok())
        .collect()
}

/// What picking a special keystroke does.
pub(crate) type SpecialKeyPicked = Rc<dyn Fn(KeyStroke, &mut Window, &mut App)>;

/// The "+" at the right of a stroke field (`ShortcutTextField`'s
/// `General.InlineAdd` extension): a menu of "Set Enter", "Set Escape",
/// "Set Tab" and the other keystrokes the field cannot record.
pub(crate) fn special_keys_button(
    id: impl Into<ElementId>,
    enabled: bool,
    on_pick: SpecialKeyPicked,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let icon = icons::inline::INLINE_ADD;
    if !enabled {
        // A disabled field's extension is its grayed icon.
        return svg()
            .path(icon.asset_path(
                IconSize::Small,
                gpui_kit::component::ActiveTheme::theme(cx).mode,
            ))
            .size(IconSize::Small.pixels(window.rem_size()))
            .flex_none()
            .text_color(cx.ij_tokens().action_button().disabled_icon_color())
            .into_any_element();
    }
    // `tooltip.text.add.shortcut.with.special.keys`, with the keystrokes
    // that have no modifiers.
    let plain: Vec<String> = special_keystrokes()
        .iter()
        .filter(|stroke| stroke.modifiers().is_empty())
        .map(KeyStroke::display)
        .collect();
    let tooltip = SharedString::from(format!("Set shortcuts with {} keys", plain.join(", ")));
    div()
        .id(id.into())
        .test_support()
        .flex_none()
        .cursor_pointer()
        .tooltip(move |window, cx| IjTooltip::new(tooltip.clone()).build(window, cx))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            let on_pick = on_pick.clone();
            ij_ui::open_context_menu(event.position(), window, cx, move |mut menu, _, _| {
                for stroke in special_keystrokes() {
                    let on_pick = on_pick.clone();
                    // `button.set.0`.
                    menu = menu.item(
                        ij_ui::MenuItem::new(format!("Set {}", stroke.display()))
                            .on_click(move |window, cx| on_pick(stroke.clone(), window, cx)),
                    );
                }
                menu
            });
        })
        .child(IjIcon::new(icon))
        .into_any_element()
}

/// A stroke field: a read-only text field without a caret, showing the
/// recorded keystroke; clicking it focuses it. `search` gives it the search
/// field's magnifier, as the Find Shortcut popup's fields have; `extension`
/// goes at its right end, as [`special_keys_button`].
pub(crate) fn stroke_field(
    id: impl Into<ElementId>,
    field: &StrokeField,
    enabled: bool,
    search: bool,
    extension: Option<AnyElement>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let component = *cx.ij_tokens().component();
    let settings = *cx.ij_tokens().settings();
    let text_tokens = *cx.ij_tokens().text();
    let focused = enabled && field.focus.is_focused(window);
    let margin = component.text_field_margin();
    let focus = field.focus.clone();
    let text = field.text();
    // The field's box is the text field's 28 high; the focus ring is drawn
    // in the room every Swing control keeps around it (3, of which the ring
    // takes `focus_width`).
    let ring_room = settings.control_outer_inset() - component.focus_width();
    div()
        .id(id.into())
        .test_support()
        .track_focus(&field.focus)
        .flex_1()
        .min_w_0()
        .m(ij_px(ring_room.max(0), cx))
        .rounded(ij_radius(
            component.arc() * 2 + component.focus_width() * 2,
            cx,
        ))
        .border(ij_px(component.focus_width(), cx))
        .border_color(if focused {
            component.focus_color()
        } else {
            IjColor::TRANSPARENT
        })
        .when(enabled, |this| {
            this.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                focus.focus(window, cx);
            })
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(component.text_field_icon_gap() * 2, cx))
                .h(ij_px(settings.combo_height(), cx))
                .pl(ij_px(margin.left - component.focus_width(), cx))
                .pr(ij_px(margin.right - component.focus_width(), cx))
                .rounded(ij_radius(component.arc() * 2, cx))
                .border_1()
                .text_size(ui_font(0, cx))
                .whitespace_nowrap()
                .overflow_hidden()
                .map(|this| {
                    if enabled {
                        this.bg(component.text_field_background())
                            .border_color(if focused {
                                component.focused_border_color()
                            } else {
                                component.border_color()
                            })
                            .text_color(text_tokens.foreground())
                    } else {
                        this.bg(IjColor::TRANSPARENT)
                            .border_color(component.disabled_border_color())
                            .text_color(text_tokens.disabled_foreground())
                    }
                })
                .when(search, |this| {
                    this.child(IjIcon::new(icons::general::SEARCH))
                })
                .child(div().flex_1().min_w_0().overflow_hidden().children(text))
                .children(extension),
        )
}
