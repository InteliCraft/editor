//! The intentions list (Alt+Enter) and its light bulb: IntelliJ's
//! `IntentionHintComponent` and `IntentionListStep`, a popup list of the
//! code actions at the caret.

use gpui_kit::base::input::{CodeActionItem, EditorState};
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    RenderOnce, SharedString, Styled as _, WeakEntity, Window, div,
};
use ij_assets::{IconKey, UI_FONT_FAMILY, icons};
use ij_ui::{JbPopup, PopupList, PopupListRow};
use lsp_types::{CodeAction, CodeActionKind};

use super::EditorPopups;

/// The open intentions list.
#[derive(Default)]
pub(crate) struct Intentions {
    /// The engine menu's `(open, revision)` last mirrored.
    engine: (bool, u64),
    open: bool,
    items: Vec<CodeActionItem>,
    selected: usize,
}

impl Intentions {
    pub(crate) fn is_open(&self) -> bool {
        self.open && !self.items.is_empty()
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    /// The titles of the listed actions.
    pub(crate) fn titles(&self) -> Vec<SharedString> {
        self.items
            .iter()
            .map(|item| SharedString::from(item.action.title.clone()))
            .collect()
    }

    /// Mirrors the engine's code action menu. Returns whether it changed.
    pub(crate) fn sync(&mut self, state: &EditorState) -> bool {
        let menu = state.code_action_menu_state();
        let engine = (menu.open, menu.revision());
        if engine == self.engine {
            return false;
        }
        self.engine = engine;
        self.open = menu.open;
        if menu.open {
            self.items = menu.items.clone();
            self.selected = 0;
        }
        true
    }

    /// Moves the selection, wrapping around at the ends.
    pub(crate) fn move_selection(&mut self, step: isize) {
        let count = self.items.len() as isize;
        if count > 0 {
            self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
        }
    }

    /// The selected item, or the one at `index`; closes the list.
    pub(crate) fn take_item(&mut self, index: Option<usize>) -> Option<CodeActionItem> {
        if !self.is_open() {
            return None;
        }
        let item = self.items.get(index.unwrap_or(self.selected))?.clone();
        self.open = false;
        Some(item)
    }
}

/// Whether a code action fixes a problem: a quick fix, or an action tied to
/// diagnostics. IntelliJ marks those with the red bulb.
fn is_quick_fix(action: &CodeAction) -> bool {
    action
        .kind
        .as_ref()
        .is_some_and(|kind| kind.as_str().starts_with(CodeActionKind::QUICKFIX.as_str()))
        || action
            .diagnostics
            .as_ref()
            .is_some_and(|diagnostics| !diagnostics.is_empty())
}

/// The light bulb for a set of code actions: `quickfixBulb` when one of them
/// is a quick fix, else `intentionBulb` (`LightBulbUtil.getIcon`). `None`
/// when there are none.
pub(crate) fn bulb_icon<'a>(actions: impl IntoIterator<Item = &'a CodeAction>) -> Option<IconKey> {
    let mut any = false;
    for action in actions {
        if is_quick_fix(action) {
            return Some(icons::code_insight::QUICKFIX_BULB);
        }
        any = true;
    }
    any.then_some(icons::code_insight::INTENTION_BULB)
}

/// The intentions popup.
#[derive(IntoElement)]
pub(crate) struct IntentionsView {
    /// Each action's title, and the red bulb for quick fixes.
    rows: Vec<(SharedString, Option<IconKey>)>,
    selected: usize,
    popups: WeakEntity<EditorPopups>,
    state: WeakEntity<EditorState>,
}

impl IntentionsView {
    pub(crate) fn new(
        intentions: &Intentions,
        popups: WeakEntity<EditorPopups>,
        state: WeakEntity<EditorState>,
    ) -> Self {
        let rows = intentions
            .items
            .iter()
            .map(|item| {
                // The New UI shows the bulb only on fixes for errors
                // (`CachedIntentions.getIcon`): plain intentions get none.
                let icon = is_quick_fix(&item.action).then_some(icons::code_insight::QUICKFIX_BULB);
                (SharedString::from(item.action.title.clone()), icon)
            })
            .collect();
        Self {
            rows,
            selected: intentions.selected,
            popups,
            state,
        }
    }
}

impl RenderOnce for IntentionsView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Rows line up with the iconed ones once any row has an icon.
        let any_icon = self.rows.iter().find_map(|(_, icon)| *icon);
        let rows = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(ix, (title, icon))| {
                let popups = self.popups.clone();
                let state = self.state.clone();
                div()
                    .id(ElementId::NamedInteger(title.clone(), ix as u64))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        let (Some(popups), Some(state)) = (popups.upgrade(), state.upgrade())
                        else {
                            return;
                        };
                        popups.update(cx, |popups, cx| {
                            popups.confirm_intention(Some(ix), state, window, cx);
                        });
                    })
                    .child({
                        let row =
                            PopupListRow::new(ElementId::NamedInteger(title.clone(), 0), title);
                        let row = match (icon, any_icon) {
                            (Some(icon), _) => row.icon(icon),
                            (None, Some(like)) => row.icon_space(like),
                            (None, None) => row,
                        };
                        row.selected(ix == self.selected)
                    })
            });
        div().occlude().child(
            JbPopup::new()
                .font_family(UI_FONT_FAMILY)
                .child(PopupList::new().children(rows)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_fixes_get_the_red_bulb() {
        let intention = CodeAction {
            title: "Add explicit type".to_owned(),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            ..CodeAction::default()
        };
        let fix = CodeAction {
            title: "Import HashMap".to_owned(),
            kind: Some(CodeActionKind::QUICKFIX),
            ..CodeAction::default()
        };
        assert_eq!(
            bulb_icon([&intention]),
            Some(icons::code_insight::INTENTION_BULB)
        );
        assert_eq!(
            bulb_icon([&intention, &fix]),
            Some(icons::code_insight::QUICKFIX_BULB)
        );
        assert_eq!(bulb_icon([]), None);
    }
}
