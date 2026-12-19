//! IntelliJ's Keyboard Shortcut dialog (`KeyboardShortcutDialog` on
//! `ShortcutDialog`): the action, the first stroke, an optional second
//! stroke, and the actions already using the shortcut; and the Warning it
//! leads to when OK is pressed with conflicts (`KeymapPanel.addKeyboardShortcut`).

use std::rc::Rc;

use actions::{ActionId, DesktopShortcuts, KeyboardShortcut, ResolvedKeymap, RunAction, Shortcut};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};

use super::strokes::{ModifierTaps, Recorded, StrokeField, is_plain, stroke_field};
use super::tree::ActionTree;
use crate::widgets::{CheckBox, PushButton};

/// `keyboard.shortcut.dialog.title`.
pub const KEYBOARD_SHORTCUT_TITLE: &str = "Keyboard Shortcut";

/// What OK does with the shortcut: `(shortcut, has conflicts)`.
pub(crate) type ShortcutChosen = Rc<dyn Fn(Shortcut, bool, &mut Window, &mut App)>;

/// The Keyboard Shortcut dialog's content.
pub struct KeyboardShortcutDialog {
    action: ActionId,
    labels: Rc<ActionTree>,
    keymap: ResolvedKeymap,
    desktop: Option<DesktopShortcuts>,
    first: StrokeField,
    second: StrokeField,
    second_enabled: bool,
    taps: ModifierTaps,
    on_ok: Option<ShortcutChosen>,
    _intercept: Subscription,
}

/// One line of "Already assigned to:".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictLine {
    text: SharedString,
    group: Option<SharedString>,
}

impl ConflictLine {
    /// The action's text, or the desktop action's name.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// The group path after "in", `"Main Menu | Navigate"`.
    pub fn group(&self) -> Option<&SharedString> {
        self.group.as_ref()
    }
}

impl KeyboardShortcutDialog {
    pub(crate) fn new(
        action: ActionId,
        labels: Rc<ActionTree>,
        keymap: ResolvedKeymap,
        on_ok: Option<ShortcutChosen>,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |event, window, cx| {
            weak.update(cx, |this, cx| this.intercept(&event.keystroke, window, cx))
                .ok();
        });
        let mut first = StrokeField::new(cx);
        let mut second = StrokeField::new(cx);
        // The action's first keyboard shortcut is shown to begin with
        // (`ShortcutDialog.showAndGet`).
        let mut second_enabled = false;
        for shortcut in keymap.shortcuts(&action) {
            match shortcut {
                Shortcut::Keyboard(keyboard) => {
                    first.set_stroke(Some(keyboard.first().clone()));
                    second.set_stroke(keyboard.second().cloned());
                    second_enabled = keyboard.second().is_some();
                    break;
                }
                Shortcut::DoubleModifier(key) => {
                    first.set_gesture(*key);
                    break;
                }
                _ => {}
            }
        }
        Self {
            action,
            labels,
            keymap,
            desktop: cx.try_global::<DesktopShortcuts>().cloned(),
            first,
            second,
            second_enabled,
            taps: ModifierTaps::default(),
            on_ok,
            _intercept: intercept,
        }
    }

    /// The shortcut the fields make, if any.
    pub fn shortcut(&self) -> Option<Shortcut> {
        if !self.second_enabled
            && let Some(gesture) = self.first.gesture()
        {
            return Some(Shortcut::DoubleModifier(gesture));
        }
        let first = self.first.stroke()?.clone();
        let second = self
            .second_enabled
            .then(|| self.second.stroke().cloned())
            .flatten();
        Some(Shortcut::Keyboard(KeyboardShortcut::new(first, second)))
    }

    /// The other actions using the shortcut.
    fn action_conflicts(&self) -> Vec<ConflictLine> {
        match self.shortcut() {
            Some(Shortcut::Keyboard(keyboard)) => self
                .keymap
                .conflicts(&self.action, &keyboard)
                .into_iter()
                .map(|(id, _)| self.line(&id))
                .collect(),
            Some(other) => self
                .keymap
                .actions_for(&other)
                .filter(|id| **id != self.action)
                .map(|id| self.line(id))
                .collect(),
            None => Vec::new(),
        }
    }

    /// The desktop action that grabs the shortcut's first keystroke, so the
    /// application would never see it.
    pub fn desktop_conflict(&self) -> Option<ConflictLine> {
        let Some(Shortcut::Keyboard(keyboard)) = self.shortcut() else {
            return None;
        };
        let desktop = self.desktop.as_ref()?;
        let name = desktop.action_for(keyboard.first())?;
        Some(ConflictLine {
            text: name.clone(),
            group: Some(format!("{} shortcuts", desktop.desktop()).into()),
        })
    }

    /// The lines under "Already assigned to:": the other actions using the
    /// shortcut, then the desktop action grabbing its first keystroke.
    pub fn conflicts(&self) -> Vec<ConflictLine> {
        let mut lines = self.action_conflicts();
        lines.extend(self.desktop_conflict());
        lines
    }

    fn line(&self, id: &ActionId) -> ConflictLine {
        ConflictLine {
            text: self.labels.text(id),
            group: self.labels.group_path(id).cloned(),
        }
    }

    /// Records `stroke` in the focused field, as typing it does.
    pub fn record(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let second = self.second_enabled && self.second.focus_handle().is_focused(window);
        match self.taps.read(keystroke) {
            Recorded::Stroke(stroke) => {
                if second {
                    self.second.set_stroke(Some(stroke));
                } else {
                    self.first.set_stroke(Some(stroke));
                    if self.second_enabled && self.second.stroke().is_none() {
                        self.second.focus_handle().clone().focus(window, cx);
                    }
                }
            }
            Recorded::Gesture(key) if !second && !self.second_enabled => {
                self.first.set_gesture(key)
            }
            _ => {}
        }
        cx.notify();
    }

    fn intercept(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_first = self.first.focus_handle().is_focused(window);
        let in_second = self.second_enabled && self.second.focus_handle().is_focused(window);
        if !in_first && !in_second {
            return;
        }
        // Plain Escape cancels and plain Enter confirms once there is a
        // keystroke; plain Tab moves the focus (`ShortcutTextField`).
        if is_plain(keystroke, "escape")
            || is_plain(keystroke, "tab")
            || (is_plain(keystroke, "enter") && self.shortcut().is_some())
        {
            return;
        }
        cx.stop_propagation();
        self.record(keystroke, window, cx);
    }

    /// Ticks or clears "Second stroke:".
    pub fn set_second_stroke_enabled(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.second_enabled = enabled;
        let target = if enabled && self.first.stroke().is_some() {
            self.second.focus_handle().clone()
        } else {
            self.first.focus_handle().clone()
        };
        target.focus(window, cx);
        cx.notify();
    }

    /// OK: closes the dialog and hands the shortcut on.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shortcut) = self.shortcut() else {
            return;
        };
        // Only other actions' assignments can be removed; a desktop
        // shortcut is a warning.
        let conflicts = !self.action_conflicts().is_empty();
        window.close_dialog(cx);
        if let Some(on_ok) = self.on_ok.clone() {
            on_ok(shortcut, conflicts, window, cx);
        }
    }

    fn action_line(&self, cx: &App) -> impl IntoElement {
        let text = *cx.ij_tokens().text();
        let label = self.line(&self.action);
        div()
            .flex()
            .flex_row()
            .whitespace_nowrap()
            .overflow_hidden()
            .child(label.text)
            .when_some(label.group, |this, group| {
                this.child(
                    div()
                        .text_color(text.info_foreground())
                        .child(SharedString::from(format!("\u{a0}in {group}"))),
                )
            })
    }
}

impl Focusable for KeyboardShortcutDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.first.focus_handle().clone()
    }
}

impl Render for KeyboardShortcutDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().keymap();
        let text = *cx.ij_tokens().text();
        let settings = *cx.ij_tokens().settings();
        let action_insets = tokens.dialog_action_insets();
        let conflicts_insets = tokens.dialog_conflicts_insets();
        let south = tokens.dialog_south_insets();
        let conflicts = self.conflicts();
        let ok = cx.entity().downgrade();
        let toggle = ok.clone();
        div()
            .id("keyboard-shortcut-dialog")
            .test_support()
            .flex()
            .flex_col()
            .w(ij_px(tokens.dialog_width(), cx))
            .text_color(text.foreground())
            .child(
                div()
                    .pt(ij_px(action_insets.top, cx))
                    .pl(ij_px(action_insets.left, cx))
                    .pr(ij_px(action_insets.right, cx))
                    .pb(ij_px(action_insets.bottom, cx))
                    .child(self.action_line(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(ij_px(tokens.dialog_strokes_inset(), cx))
                    .child(div().flex().child(stroke_field(
                        "keyboard-shortcut-first",
                        &self.first,
                        true,
                        false,
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .pt(ij_px(tokens.dialog_second_stroke_gap(), cx))
                            .child(
                                CheckBox::new("keyboard-shortcut-second-enabled")
                                    .label("Second stroke:")
                                    .checked(self.second_enabled)
                                    .on_click(move |checked, window, cx| {
                                        toggle
                                            .update(cx, |this, cx| {
                                                this.set_second_stroke_enabled(*checked, window, cx)
                                            })
                                            .ok();
                                    }),
                            )
                            .child(stroke_field(
                                "keyboard-shortcut-second",
                                &self.second,
                                self.second_enabled,
                                false,
                                window,
                                cx,
                            )),
                    ),
            )
            .when(!conflicts.is_empty(), |this| {
                this.child(
                    div()
                        .id("keyboard-shortcut-conflicts")
                        .test_support()
                        .flex()
                        .flex_row()
                        .gap(ij_px(2, cx))
                        .h(ij_px(tokens.dialog_conflicts_height(), cx))
                        .pt(ij_px(conflicts_insets.top, cx))
                        .pl(ij_px(conflicts_insets.left, cx))
                        .pr(ij_px(conflicts_insets.right, cx))
                        .child(IjIcon::new(icons::status::WARNING))
                        .child(
                            div()
                                .id("keyboard-shortcut-conflict-list")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .overflow_y_scroll()
                                .child(div().pl(ij_px(2, cx)).child("Already assigned to:"))
                                .children(conflicts.into_iter().map(|line| {
                                    div()
                                        .flex()
                                        .flex_row()
                                        .whitespace_nowrap()
                                        .child(line.text)
                                        .when_some(line.group, |this, group| {
                                            this.child(
                                                div().text_color(text.info_foreground()).child(
                                                    SharedString::from(format!("\u{a0}in {group}")),
                                                ),
                                            )
                                        })
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(settings.button_gap(), cx))
                    .pt(ij_px(south.top, cx))
                    .pb(ij_px(south.bottom, cx))
                    .pl(ij_px(south.left, cx))
                    .pr(ij_px(south.right, cx))
                    .child(help_button(cx))
                    .child(div().flex_1())
                    .child(
                        PushButton::new("keyboard-shortcut-ok", "OK")
                            .default_button()
                            .disabled(self.shortcut().is_none())
                            .on_click(move |_, window, cx| {
                                ok.update(cx, |this, cx| this.confirm(window, cx)).ok();
                            }),
                    )
                    .child(
                        PushButton::new("keyboard-shortcut-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}

/// The dialog's round help button (`DialogWrapper` with a help id).
fn help_button(cx: &App) -> impl IntoElement {
    let settings = *cx.ij_tokens().settings();
    let button = *cx.ij_tokens().button();
    gpui_kit::base::Button::new("keyboard-shortcut-help")
        .accessibility_label("Help")
        .flex()
        .items_center()
        .justify_center()
        .size(ij_px(settings.help_button_size(), cx))
        .rounded_full()
        .border(ij_px_f(1., cx))
        .border_color(button.border_color())
        .bg(button.background())
        .on_click(|_, window, cx| {
            window.dispatch_action(RunAction::new("HelpTopics").boxed_clone(), cx)
        })
        .child(IjIcon::new(icons::general::QUESTION_MARK))
}

/// Opens a dialog styled like IntelliJ's with `title` over the window.
/// Enter runs `on_ok`, Escape closes it.
pub(crate) fn open_ij_dialog<V: Render + Focusable + 'static>(
    title: impl Into<SharedString>,
    view: Entity<V>,
    window: &mut Window,
    cx: &mut App,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let popup = *cx.ij_tokens().popup();
    let panel = cx.ij_tokens().component().panel_background();
    let title = title.into();
    let on_ok = Rc::new(on_ok);
    let focus_once = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus_once.replace(false) {
            let focus = view.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        }
        let on_ok = on_ok.clone();
        // The content carries IntelliJ's own insets, so the dialog has no
        // padding; the title keeps the content's left inset.
        let insets = cx.ij_tokens().keymap().dialog_action_insets();
        dialog
            .title(
                div()
                    .pt(ij_px(insets.top, cx))
                    .pl(ij_px(insets.left, cx))
                    .child(title.clone()),
            )
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                false
            })
            .centered()
            .entrance(DialogEntrance::None)
            .p_0()
            .bg(panel)
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(view.clone())
    });
}

/// Opens the Keyboard Shortcut dialog for `action` over the window; OK
/// hands the shortcut and whether it conflicts to `on_ok`.
pub(crate) fn open_keyboard_shortcut_dialog(
    action: ActionId,
    labels: Rc<ActionTree>,
    keymap: ResolvedKeymap,
    on_ok: ShortcutChosen,
    window: &mut Window,
    cx: &mut App,
) -> Entity<KeyboardShortcutDialog> {
    let view = cx.new(|cx| KeyboardShortcutDialog::new(action, labels, keymap, Some(on_ok), cx));
    let confirm = view.downgrade();
    open_ij_dialog(
        KEYBOARD_SHORTCUT_TITLE,
        view.clone(),
        window,
        cx,
        move |window, cx| {
            confirm.update(cx, |this, cx| this.confirm(window, cx)).ok();
        },
    );
    view
}

/// The answer to the Warning about conflicting assignments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConflictChoice {
    /// Remove the other assignments.
    Remove,
    /// Keep them.
    Keep,
}

/// What the Warning's answer does.
type ConflictChosen = Rc<dyn Fn(ConflictChoice, &mut Window, &mut App)>;

/// IntelliJ's Warning (`KeymapPanel.showConfirmationDialog`): Remove, Keep
/// or Cancel.
pub struct ConflictWarning {
    focus: FocusHandle,
    on_choice: ConflictChosen,
}

impl Focusable for ConflictWarning {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConflictWarning {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = *cx.ij_tokens().settings();
        let keymap = *cx.ij_tokens().keymap();
        let text = *cx.ij_tokens().text();
        let south = keymap.dialog_south_insets();
        let remove = cx.entity().downgrade();
        let keep = remove.clone();
        div()
            .id("keymap-conflict-warning")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .w(ij_px(
                keymap.dialog_width() + settings.group_indent() * 6,
                cx,
            ))
            .text_color(text.foreground())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(ij_px(settings.group_indent(), cx))
                    .p(ij_px(south.left, cx))
                    .child(IjIcon::new(icons::general::WARNING_DIALOG))
                    .child(div().flex_1().child(
                        "This shortcut is already assigned to other actions. \
                         Do you want to remove the other assignments?",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(ij_px(settings.button_gap(), cx))
                    .pt(ij_px(south.top, cx))
                    .pb(ij_px(south.bottom, cx))
                    .px(ij_px(south.left, cx))
                    .child(
                        PushButton::new("keymap-conflict-remove", "Remove")
                            .default_button()
                            .on_click(move |_, window, cx| {
                                if let Some(this) = remove.upgrade() {
                                    let this = this.read(cx).on_choice.clone();
                                    window.close_dialog(cx);
                                    this(ConflictChoice::Remove, window, cx);
                                }
                            }),
                    )
                    .child(PushButton::new("keymap-conflict-keep", "Keep").on_click(
                        move |_, window, cx| {
                            if let Some(this) = keep.upgrade() {
                                let this = this.read(cx).on_choice.clone();
                                window.close_dialog(cx);
                                this(ConflictChoice::Keep, window, cx);
                            }
                        },
                    ))
                    .child(
                        PushButton::new("keymap-conflict-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}

/// Asks whether to remove the other assignments of a shortcut.
pub(crate) fn open_conflict_warning(
    on_choice: impl Fn(ConflictChoice, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| ConflictWarning {
        focus: cx.focus_handle(),
        on_choice: Rc::new(on_choice),
    });
    let remove = view.downgrade();
    open_ij_dialog("Warning", view, window, cx, move |window, cx| {
        if let Some(view) = remove.upgrade() {
            let on_choice = view.read(cx).on_choice.clone();
            window.close_dialog(cx);
            on_choice(ConflictChoice::Remove, window, cx);
        }
    });
}
