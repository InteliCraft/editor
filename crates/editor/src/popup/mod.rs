//! The editor's language popups, IntelliJ style: the completion list
//! (`LookupImpl`), the intentions list (`IntentionHintComponent`) with its
//! light bulb, and the documentation popup (`QuickDocPopup`).
//!
//! The gpui-base engine owns the behavior: it asks the providers, keeps the
//! open menus in [`EditorState`] (`completion_menu_state`,
//! `code_action_menu_state`, `hover_popover`), closes them on edits, caret
//! moves and blur, and routes Up, Down, Enter and Escape to the handler
//! installed with `set_overlay_action_handler` while a menu is open. Its own
//! popups are drawn by gpui-component's styled `Input`, crate-private, so the
//! editor draws these instead from the same public state.
//!
//! [`EditorPopups`] mirrors that state (selection, filtering, the hover
//! delay); the views are built by `FileEditor`'s render and placed by
//! [`anchored_popup`] from the engine's current-frame layout.

mod completion;
mod documentation;
mod hint;
mod intentions;
mod lookup;
mod targets;

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::input::{EditorState, Enter, Escape, InputOverlayKind, MoveDown, MoveUp};
use gpui_kit::{
    Action, AnyElement, AppContext as _, AvailableSpace, Bounds, Context, Entity, IntoElement,
    Pixels, Size, Styled as _, Task, WeakEntity, Window, canvas, deferred, point,
};
use lsp_types::Hover;

pub(crate) use documentation::{DocumentationView, highlighted};
pub(crate) use hint::ErrorHintView;
pub(crate) use intentions::{IntentionsView, bulb_icon};
pub(crate) use lookup::{Lookup, LookupView};
pub use targets::{TargetChooser, open_target_chooser};
pub(crate) use targets::{TargetRow, bind_keys as bind_chooser_keys};

use crate::popup::intentions::Intentions;

/// The delay the engine already waits before it asks the hover provider
/// (`handle_hover_popover`).
const ENGINE_HOVER_DELAY: Duration = Duration::from_millis(150);

/// The popups' state, mirrored from the engine's.
pub(crate) struct EditorPopups {
    file: WeakEntity<crate::FileEditor>,
    lookup: Lookup,
    intentions: Intentions,
    documentation: Option<Documentation>,
    /// Quick Documentation was asked for at this caret offset: a hover that
    /// arrives while the caret is still there shows at once.
    quick_doc_at: Option<usize>,
    tooltip_delay: Duration,
}

/// A hover answer and whether its delay has passed.
pub(crate) struct Documentation {
    symbol: Range<usize>,
    hover: Rc<Hover>,
    shown: bool,
    _delay: Task<()>,
}

impl Documentation {
    pub(crate) fn symbol(&self) -> &Range<usize> {
        &self.symbol
    }

    pub(crate) fn hover(&self) -> &Rc<Hover> {
        &self.hover
    }
}

impl EditorPopups {
    fn new(tooltip_delay: Duration, file: WeakEntity<crate::FileEditor>) -> Self {
        Self {
            file,
            lookup: Lookup::default(),
            intentions: Intentions::default(),
            documentation: None,
            quick_doc_at: None,
            tooltip_delay,
        }
    }

    /// The completion list, while it shows items.
    pub(crate) fn lookup(&self) -> Option<&Lookup> {
        self.lookup.is_shown().then_some(&self.lookup)
    }

    /// The intentions list, while it is open.
    pub(crate) fn intentions(&self) -> Option<&Intentions> {
        self.intentions.is_open().then_some(&self.intentions)
    }

    /// The documentation popup, once the hover delay passed.
    pub(crate) fn documentation(&self) -> Option<&Documentation> {
        self.documentation.as_ref().filter(|doc| doc.shown)
    }

    /// Documentation that arrives for the caret at `offset` shows without
    /// the hover delay.
    pub(crate) fn request_quick_doc(&mut self, offset: usize) {
        self.quick_doc_at = Some(offset);
    }

    /// Mirrors the engine's popup state. Call it whenever the editor state
    /// changed, outside of an update of the editor state.
    pub(crate) fn sync(&mut self, state: &Entity<EditorState>, cx: &mut Context<Self>) {
        let mut changed = self.lookup.sync(state, cx);
        changed |= self.intentions.sync(state.read(cx));
        changed |= self.sync_documentation(state, cx);
        if changed {
            cx.notify();
        }
        // The list filtered down to nothing: close the engine's menu too, so
        // Enter and the arrows go back to the text.
        if self.lookup.is_open() && !self.lookup.is_shown() {
            state.update(cx, |state, cx| state.dismiss_completion_overlay(cx));
        }
    }

    fn sync_documentation(&mut self, state: &Entity<EditorState>, cx: &mut Context<Self>) -> bool {
        let editor = state.read(cx);
        let cursor = editor.cursor();
        let hover = editor
            .hover_popover()
            .map(|popover| (popover.symbol_range.clone(), popover.hover.clone()));
        let Some((symbol, hover)) = hover else {
            return self.documentation.take().is_some();
        };
        if self
            .documentation
            .as_ref()
            .is_some_and(|doc| doc.symbol == symbol)
        {
            return false;
        }
        let explicit = self.quick_doc_at.take() == Some(cursor);
        let delay = self.tooltip_delay.saturating_sub(ENGINE_HOVER_DELAY);
        let shown = explicit || delay.is_zero();
        let delay_task = if shown {
            Task::ready(())
        } else {
            let symbol = symbol.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(doc) = this
                        .documentation
                        .as_mut()
                        .filter(|doc| doc.symbol == symbol)
                    {
                        doc.shown = true;
                        cx.notify();
                    }
                });
            })
        };
        self.documentation = Some(Documentation {
            symbol,
            hover: Rc::new(hover),
            shown,
            _delay: delay_task,
        });
        true
    }

    /// Handles an action the engine routes to an open menu. Returns whether
    /// the menu consumed it.
    pub(crate) fn handle_overlay_action(
        &mut self,
        kind: InputOverlayKind,
        action: &dyn Action,
        editor: Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let step = if action.partial_eq(&MoveUp) {
            Some(-1)
        } else if action.partial_eq(&MoveDown) {
            Some(1)
        } else {
            None
        };
        match kind {
            InputOverlayKind::Completion if self.lookup.is_shown() => {
                if let Some(step) = step {
                    self.lookup.move_selection(step);
                } else if Enter::is_primary(action) {
                    self.confirm_lookup(None, false, editor, window, cx);
                } else if action.partial_eq(&Escape) {
                    self.lookup.close();
                } else {
                    return false;
                }
            }
            InputOverlayKind::CodeAction if self.intentions.is_open() => {
                if let Some(step) = step {
                    self.intentions.move_selection(step);
                } else if Enter::is_primary(action) {
                    self.confirm_intention(None, editor, window, cx);
                } else if action.partial_eq(&Escape) {
                    self.intentions.close();
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Inserts the selected completion item, or the item at `index`.
    /// `replace` also replaces the rest of the identifier after the caret, as
    /// Tab does (`EditorChooseLookupItemReplace`).
    pub(crate) fn confirm_lookup(
        &mut self,
        index: Option<usize>,
        replace: bool,
        editor: Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((item, start)) = self.lookup.take_item(index) else {
            return false;
        };
        cx.notify();
        // The engine may be mid-update (the action came through it), so the
        // edit runs once it finished.
        let file = self.file.clone();
        window.defer(cx, move |window, cx| {
            let Some(file) = file.upgrade() else { return };
            let service = file.read(cx).language_service();
            editor.update(cx, |state, cx| {
                state.dismiss_completion_overlay(cx);
                completion::accept(state, service, item, start, replace, window, cx);
            });
        });
        true
    }

    /// Performs the selected intention, or the one at `index`.
    pub(crate) fn confirm_intention(
        &mut self,
        index: Option<usize>,
        editor: Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.intentions.take_item(index) else {
            return false;
        };
        cx.notify();
        window.defer(cx, move |window, cx| {
            editor.update(cx, |state, cx| {
                state.dismiss_code_action_overlay(cx);
                state.perform_code_action(&item, window, cx);
            });
        });
        true
    }

    /// Selects the completion item at `index`, as the pointer does.
    pub(crate) fn select_lookup_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.lookup.select(index) {
            cx.notify();
        }
    }
}

/// Installs the handler through which the engine gives open menus the arrow
/// keys, Enter and Escape.
pub(crate) fn install_action_handler(
    state: &Entity<EditorState>,
    popups: &Entity<EditorPopups>,
    cx: &mut gpui_kit::App,
) {
    let popups = popups.downgrade();
    state.update(cx, |state, _| {
        state.set_overlay_action_handler(move |kind, action, window, cx| {
            let Some(popups) = popups.upgrade() else {
                return false;
            };
            let editor = cx.entity();
            popups.update(cx, |popups, cx| {
                popups.handle_overlay_action(kind, action.as_ref(), editor, window, cx)
            })
        });
    });
}

/// Where a popup goes relative to its anchor in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    /// Below the anchor's line, above it when there is no room below
    /// (`LookupUi.calculatePosition`).
    BelowLine,
    /// Above the anchor's line, below it when there is no room above
    /// (`HintManager.ABOVE`, as Parameter Info and error hints prefer).
    AboveLine,
}

/// Places `content` at the text range `anchor`, from the engine's layout of
/// the current frame, above everything else in the window. `indent` moves
/// the popup left of the anchor, so that the popup's text lines up with the
/// anchor's (`LookupCellRenderer.textIndent`).
pub(crate) fn anchored_popup(
    state: &Entity<EditorState>,
    anchor: Range<usize>,
    indent: Pixels,
    placement: Placement,
    content: AnyElement,
) -> impl IntoElement {
    let state = state.downgrade();
    deferred(
        canvas(
            move |_, window, cx| {
                let state = state.upgrade()?;
                let anchor = state.read(cx).range_to_bounds(&anchor)?;
                let mut content = content;
                let size = content.layout_as_root(
                    Size {
                        width: AvailableSpace::MaxContent,
                        height: AvailableSpace::MaxContent,
                    },
                    window,
                    cx,
                );
                let room = Bounds::new(point(Pixels::ZERO, Pixels::ZERO), window.viewport_size());
                let origin = place(anchor, size, indent, placement, room);
                content.prepaint_at(origin, window, cx);
                Some(content)
            },
            |_, content: Option<AnyElement>, window, cx| {
                if let Some(mut content) = content {
                    content.paint(window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
    .with_priority(1)
}

/// [`anchored_popup`] without an indent.
pub(crate) fn anchored_popup_at(
    state: &Entity<EditorState>,
    anchor: Range<usize>,
    placement: Placement,
    content: AnyElement,
) -> impl IntoElement {
    anchored_popup(state, anchor, Pixels::ZERO, placement, content)
}

fn place(
    anchor: Bounds<Pixels>,
    size: Size<Pixels>,
    indent: Pixels,
    placement: Placement,
    room: Bounds<Pixels>,
) -> gpui_kit::Point<Pixels> {
    let below = anchor.bottom();
    let above = anchor.top() - size.height;
    let y = match placement {
        Placement::BelowLine if below + size.height > room.bottom() && above >= room.top() => above,
        Placement::BelowLine => below,
        Placement::AboveLine if above < room.top() => below,
        Placement::AboveLine => above,
    };
    let x = (anchor.left() - indent)
        .min(room.right() - size.width)
        .max(room.left());
    point(x, y)
}

/// Creates the popups entity.
pub(crate) fn new_popups(
    tooltip_delay: Duration,
    file: WeakEntity<crate::FileEditor>,
    cx: &mut gpui_kit::App,
) -> Entity<EditorPopups> {
    cx.new(|_| EditorPopups::new(tooltip_delay, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{px, size};

    #[test]
    fn popups_go_below_the_line_unless_there_is_no_room() {
        let room = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        let line = Bounds::new(point(px(100.), px(100.)), size(px(10.), px(20.)));
        let popup = size(px(200.), px(150.));
        assert_eq!(
            place(line, popup, px(30.), Placement::BelowLine, room),
            point(px(70.), px(120.))
        );
        let low = Bounds::new(point(px(700.), px(500.)), size(px(10.), px(20.)));
        assert_eq!(
            place(low, popup, px(0.), Placement::BelowLine, room),
            point(px(600.), px(350.))
        );
    }
}
