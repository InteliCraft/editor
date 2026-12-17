//! [`ChangePopup`]: what a click on a change marker opens, as IntelliJ's
//! `LineStatusMarkerPopupPanel`: a toolbar (previous and next change,
//! Rollback, Show Diff, Copy) over the `HEAD` text of the change.

use actions::RunAction;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, WeakEntity, Window, div,
};
use ij_assets::{EDITOR_FONT_FAMILY, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, Separator};

use crate::git::line_status::{LineChange, byte_range, line_starts};
use crate::line_status::LineStatusTracker;
use crate::session::VcsSession;

/// The key context of the popup.
pub const KEY_CONTEXT: &str = "LineStatusMarkerPopup";

/// The popup's content: one change of the tracked editor.
pub struct ChangePopup {
    tracker: Entity<LineStatusTracker>,
    session: WeakEntity<VcsSession>,
    range_ix: usize,
    focus: FocusHandle,
    _tracker: Subscription,
}

impl ChangePopup {
    pub fn new(
        tracker: Entity<LineStatusTracker>,
        session: WeakEntity<VcsSession>,
        range_ix: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&tracker, |_, _, cx| cx.notify());
        Self {
            tracker,
            session,
            range_ix,
            focus: cx.focus_handle(),
            _tracker: subscription,
        }
    }

    /// The index of the change shown, in the tracker's ranges.
    pub fn range_ix(&self) -> usize {
        self.range_ix
    }

    /// The `HEAD` lines of the change; empty for an added range.
    pub fn base_text(&self, cx: &App) -> String {
        self.tracker
            .read(cx)
            .base_text(self.range_ix)
            .unwrap_or_default()
    }

    /// Shows the next (or previous) change and moves the caret to it
    /// (`LineStatusMarkerPopupActions.ShowNextChangeMarkerAction`).
    pub fn show_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tracker.read(cx).ranges().len();
        if count == 0 {
            return;
        }
        let next = if forward {
            (self.range_ix + 1).min(count - 1)
        } else {
            self.range_ix.saturating_sub(1)
        };
        self.range_ix = next;
        let tracker = self.tracker.read(cx);
        if let (Some(editor), Some(text), Some(range)) = (
            tracker.editor(),
            tracker.current_text(cx),
            tracker.ranges().get(next).cloned(),
        ) {
            let offset = byte_range(&line_starts(&text), range.current()).start;
            editor.update(cx, |editor, cx| editor.navigate_to(offset, cx));
        }
        let _ = window;
        cx.notify();
    }

    /// Rollback: the `HEAD` lines go back into the editor; the popup
    /// closes.
    pub fn rollback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.range_ix;
        self.tracker
            .update(cx, |tracker, cx| tracker.rollback(ix, window, cx));
        window.close_dialog(cx);
    }

    /// Show Diff: the file's diff, scrolled to this change.
    pub fn show_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.range_ix;
        window.close_dialog(cx);
        if let Some(session) = self.session.upgrade() {
            session.update(cx, |session, cx| session.show_editor_diff(ix, window, cx));
        }
    }

    /// Copy: the `HEAD` lines to the clipboard.
    pub fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.base_text(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.close_dialog(cx);
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "VcsShowNextChangeMarker" => self.show_change(true, window, cx),
            "VcsShowPrevChangeMarker" => self.show_change(false, window, cx),
            "Vcs.RollbackChangedLines" => self.rollback(window, cx),
            "Diff.ShowDiff" | "Compare.SameVersion" => self.show_diff(window, cx),
            _ => cx.propagate(),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let vcs = *cx.ij_tokens().vcs();
        let insets = cx.ij_tokens().tool_window().header_toolbar_insets();
        let tracker = self.tracker.read(cx);
        let count = tracker.ranges().len();
        let has_base = !self.base_text(cx).is_empty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .bg(vcs.marker_popup_toolbar_background())
            .child(
                ActionButton::new("change-popup-previous", icons::general::UP)
                    .tooltip("Previous Change")
                    .disabled(self.range_ix == 0)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_change(false, window, cx)),
                    ),
            )
            .child(
                ActionButton::new("change-popup-next", icons::general::DOWN)
                    .tooltip("Next Change")
                    .disabled(self.range_ix + 1 >= count)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_change(true, window, cx)),
                    ),
            )
            .child(
                ActionButton::new("change-popup-rollback", icons::vcs::REVERT)
                    .tooltip("Rollback Lines")
                    .on_click(cx.listener(|this, _, window, cx| this.rollback(window, cx))),
            )
            .child(
                ActionButton::new("change-popup-diff", icons::vcs::DIFF)
                    .tooltip("Show Diff")
                    .on_click(cx.listener(|this, _, window, cx| this.show_diff(window, cx))),
            )
            .child(
                ActionButton::new("change-popup-copy", icons::general::COPY)
                    .tooltip("Copy")
                    .disabled(!has_base)
                    .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
            )
            .into_any_element()
    }
}

impl Focusable for ChangePopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ChangePopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let vcs = *tokens.vcs();
        let popup = *tokens.popup();
        let scheme = cx.ij_theme().scheme();
        let background = scheme
            .default_background()
            .unwrap_or_else(|| tokens.editor().background());
        let foreground = scheme
            .default_foreground()
            .unwrap_or_else(|| tokens.editor().foreground());
        let kind = self
            .tracker
            .read(cx)
            .ranges()
            .get(self.range_ix)
            .map(|range| range.kind());
        let highlight = match kind {
            Some(LineChange::Deleted) => Some(vcs.diff_deleted()),
            Some(LineChange::Modified) => Some(vcs.diff_modified()),
            _ => None,
        };
        let base = self.base_text(cx);
        let insets = vcs.marker_popup_text_insets();
        let lines: Vec<AnyElement> = base
            .lines()
            .enumerate()
            .map(|(ix, line)| {
                div()
                    .id(SharedString::from(format!("change-popup-line-{ix}")))
                    .px(ij_px(insets.left, cx))
                    .when_some(highlight, |this, color| this.bg(color))
                    .child(SharedString::from(line.to_owned()))
                    .into_any_element()
            })
            .collect();
        let toolbar = self.render_toolbar(cx);
        let tokens = cx.ij_tokens();
        let editor = *tokens.code_editor();
        div()
            .id("change-popup")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_run_action))
            .flex()
            .flex_col()
            .max_w(ij_px(vcs.marker_popup_max_width(), cx))
            .overflow_hidden()
            .bg(background)
            .border(ij_px_f(vcs.marker_popup_border_width(), cx))
            .border_color(vcs.marker_popup_border_color())
            .rounded(ij_radius(popup.selection_arc(), cx))
            .shadow_lg()
            .child(toolbar)
            .when(!lines.is_empty(), |this| {
                this.child(Separator::horizontal()).child(
                    div()
                        .py(ij_px(insets.top, cx))
                        .font_family(EDITOR_FONT_FAMILY)
                        .text_size(ij_px(editor.font_size(), cx))
                        .text_color(foreground)
                        .whitespace_nowrap()
                        .children(lines),
                )
            })
    }
}
