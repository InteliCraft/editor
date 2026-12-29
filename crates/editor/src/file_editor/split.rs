//! A split keeps separate engine views (selection, scrolling, focus) of
//! one document, including when a saved layout restores the views.

use std::cell::RefCell;

use gpui_kit::WeakEntity;

use super::*;

#[derive(Default)]
pub(super) struct DocumentViews {
    editors: RefCell<Vec<WeakEntity<FileEditor>>>,
    pub(super) saving: futures::lock::Mutex<()>,
}

impl FileEditor {
    /// Adopt an existing view's current text and saved baseline, when loaded.
    pub(super) fn join_views(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let source = crate::open_editors(cx).into_iter().find(|editor| {
            let editor = editor.read(cx);
            editor.window == self.window && editor.path == self.path
        });
        if let Some(source) = &source {
            self.views = source.read(cx).views.clone();
        }
        self.views.editors.borrow_mut().push(cx.weak_entity());
        let Some(source) = source else { return false };
        let source = source.read(cx);
        if source.load_state != LoadState::Loaded {
            return false;
        }
        let current = source.state.read(cx);
        let text = current.text().to_string();
        let selection = current.selected_range();
        self.document = source.document.clone();
        self.saved_text = source.saved_text.clone();
        self.state.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_selected_range(selection, cx);
        });
        self.refresh_language(cx);
        self.update_dirty(cx);
        // The tab subscribes after this synchronous constructor returns.
        cx.defer_in(window, |_, _, cx| cx.emit(FileEditorEvent::Loaded));
        true
    }

    pub(super) fn other_views(&self, cx: &Context<Self>) -> Vec<Entity<Self>> {
        let mut editors = self.views.editors.borrow_mut();
        editors.retain(|editor| editor.upgrade().is_some());
        editors
            .iter()
            .filter(|editor| editor.entity_id() != cx.entity_id())
            .filter_map(WeakEntity::upgrade)
            .collect()
    }

    pub(super) fn mirror_edits(
        &self,
        event: &InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for view in self.other_views(cx) {
            let peer = view.read(cx);
            // The engine also emits edits when applying a mirrored change.
            // Comparing the current ropes prevents echoing those changes.
            if peer.state.read(cx).text() == self.state.read(cx).text() {
                continue;
            }
            view.update(cx, |peer, cx| {
                if peer.load_state != LoadState::Loaded {
                    peer._load = None;
                    peer.finish_load(Ok(self.document.clone()), window, cx);
                }
                for (edit, text) in event.edits() {
                    let selection = peer.state.read(cx).selected_range();
                    let shift = |offset: usize| {
                        if offset <= edit.start_byte {
                            offset
                        } else {
                            edit.new_end_byte + offset.saturating_sub(edit.old_end_byte)
                        }
                    };
                    peer.apply_text_edit(
                        TextEdit {
                            range: edit.start_byte..edit.old_end_byte,
                            text: text.slice(edit.start_byte..edit.new_end_byte).to_string(),
                            selection: shift(selection.start)..shift(selection.end),
                        },
                        window,
                        cx,
                    );
                }
                peer.update_dirty(cx);
            });
        }
    }
}
