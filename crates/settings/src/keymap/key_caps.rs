//! [`KeyCaps`]: shortcuts drawn as IntelliJ's New UI draws them in the
//! actions tree (`ShortcutTextList` in `ShortcutTextUi.kt`): each key in a
//! rounded outline, shortcuts joined by "or".

use actions::{KeyStroke, ModifierSet, Shortcut, display_shortcut, mouse_click_text};
use gpui_kit::prelude::*;
use gpui_kit::{App, FontWeight, IntoElement, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::widgets::ui_font;

/// The key caps of an action's shortcuts, right-aligned by the caller.
#[derive(IntoElement)]
pub(crate) struct KeyCaps {
    shortcuts: Vec<Shortcut>,
}

impl KeyCaps {
    pub(crate) fn new(shortcuts: Vec<Shortcut>) -> Self {
        Self { shortcuts }
    }
}

/// The texts of a shortcut's caps: each modifier, then the key, for each
/// stroke (`ShortcutTextList.getShortcutTexts`).
fn cap_texts(shortcut: &Shortcut) -> Vec<SharedString> {
    let stroke_texts = |stroke: &KeyStroke, out: &mut Vec<SharedString>| {
        for modifier in stroke.modifiers().iter() {
            out.push(modifier.label().into());
        }
        out.push(
            KeyStroke::new(ModifierSet::none(), stroke.key().to_owned())
                .display()
                .into(),
        );
    };
    let mut out = Vec::new();
    match shortcut {
        Shortcut::Keyboard(keyboard) => {
            stroke_texts(keyboard.first(), &mut out);
            if let Some(second) = keyboard.second() {
                stroke_texts(second, &mut out);
            }
        }
        Shortcut::Mouse(mouse) if !mouse.modifiers().is_empty() => {
            for modifier in mouse.modifiers().iter() {
                out.push(modifier.label().into());
            }
            out.push(mouse_click_text(mouse).into());
        }
        other => out.push(display_shortcut(other).into()),
    }
    out
}

impl RenderOnce for KeyCaps {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().keymap();
        let text = *cx.ij_tokens().text();
        let font = ui_font(tokens.shortcut_font_delta(), cx);
        let cap = |label: SharedString| {
            let single = label.chars().count() == 1;
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(ij_px(tokens.shortcut_height(), cx))
                .when(single, |this| {
                    this.w(ij_px(tokens.shortcut_min_width(), cx))
                })
                .when(!single, |this| {
                    this.px(ij_px(tokens.shortcut_text_gap(), cx))
                })
                .rounded(ij_radius(tokens.shortcut_arc(), cx))
                .border_1()
                .border_color(tokens.shortcut_border())
                .bg(tokens.shortcut_background())
                .text_color(tokens.shortcut_foreground())
                .font_weight(FontWeight::MEDIUM)
                .child(label)
        };
        let mut row = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .text_size(font)
            .whitespace_nowrap();
        for (index, shortcut) in self.shortcuts.iter().enumerate() {
            if index > 0 {
                row = row.child(
                    div()
                        .px(ij_px(tokens.shortcut_separator_gap(), cx))
                        .text_color(text.foreground())
                        .child("or"),
                );
            }
            for (cap_index, label) in cap_texts(shortcut).into_iter().enumerate() {
                if cap_index > 0 {
                    row = row.child(div().w(ij_px(tokens.shortcut_gap(), cx)));
                }
                row = row.child(cap(label));
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_split_modifiers_and_keys() {
        let shortcut = Shortcut::keyboard("control shift A", Some("control C")).unwrap();
        assert_eq!(cap_texts(&shortcut), ["Ctrl", "Shift", "A", "Ctrl", "C"]);
        let gesture = Shortcut::gesture("shift SHIFT", "dblClick").unwrap();
        assert_eq!(cap_texts(&gesture), ["Shift Shift"]);
        let click = Shortcut::mouse("control alt button1").unwrap();
        assert_eq!(cap_texts(&click), ["Ctrl", "Alt", "Click"]);
        let back = Shortcut::mouse("button4").unwrap();
        assert_eq!(cap_texts(&back), ["Button 4 Click"]);
    }
}
