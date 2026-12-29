//! The editor's refactoring and code insight actions, IntelliJ's ids:
//!
//! | Action | What it does |
//! | --- | --- |
//! | `RenameElement` (Shift+F6) | In-place rename; again for the Rename dialog ([`super::rename`]). |
//! | `Refactorings.QuickListPopupAction` | The Refactor This popup ([`super::refactor_this`]). |
//! | `ReformatCode`, `ShowReformatFileDialog`, `OptimizeImports` | Formatting ([`super::format`]). |
//! | `ParameterInfo` (Ctrl+P) | The Parameter Info hint ([`super::parameter_info`]). |
//! | `QuickImplementations` (Ctrl+Shift+I) | Quick Definition ([`super::quick_definition`]). |
//!
//! They all ask the language service the editor is attached to.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{Enter, Escape, InputEditsEvent, MoveDown, MoveUp, Rope};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, SharedString, Stateful, Task,
    Window,
};
use lang_api::{DocumentId, SharedLanguageService};
use lsp_types::{Position, WorkspaceEdit};

use super::FileEditor;
use super::parameter_info::ParameterInfo;
use super::quick_definition::QuickDefinition;
use super::refactor_this::RefactorThis;
use super::rename::{InplaceRename, rename_key_handlers};
use crate::popup::{ErrorHintView, Placement, anchored_popup_at};
use crate::style::EditorMetrics;

/// The action ids the editor handles here.
pub(super) const ACTIONS: &[&str] = &[
    "RenameElement",
    "Refactorings.QuickListPopupAction",
    "IntroduceVariable",
    "IntroduceConstant",
    "IntroduceParameter",
    "ExtractMethod",
    "Inline",
    "Move",
    "CopyElement",
    "SafeDelete",
    "ChangeSignature",
    "OverrideMethods",
    "ImplementMethods",
    "Generate",
    "ReformatCode",
    "ShowReformatFileDialog",
    "OptimizeImports",
    "ParameterInfo",
    "QuickImplementations",
];

/// Whether `id` is one of the actions of this module.
pub(super) fn handles(id: &str) -> bool {
    ACTIONS.contains(&id)
}

/// Shows a refactoring's edit for review before it is applied, as
/// IntelliJ's refactoring preview in the Find tool window ("Do
/// Refactor"). The Rename dialog shows its Preview button when a host is
/// set; the host applies the edit itself once the user confirms.
#[derive(Clone)]
pub struct RefactoringPreviewHost(
    #[allow(clippy::type_complexity)]
    pub  Rc<dyn Fn(WorkspaceEdit, SharedString, &mut Window, &mut App)>,
);

impl gpui_kit::Global for RefactoringPreviewHost {}

/// An error hint over the caret (`HintManager.showErrorHint`): it closes on
/// the next caret move, edit or Escape.
pub(super) struct ErrorHint {
    pub(super) text: SharedString,
    pub(super) anchor: usize,
}

/// The state of the popups and sessions of this module.
#[derive(Default)]
pub(super) struct CodeInsight {
    pub(super) rename: Option<InplaceRename>,
    pub(super) hint: Option<ErrorHint>,
    pub(super) parameter_info: Option<ParameterInfo>,
    pub(super) quick_definition: Option<QuickDefinition>,
    pub(super) refactor_this: Option<RefactorThis>,
    /// The caret offset the open popups were opened or last updated at.
    pub(super) caret: Option<usize>,
    /// The pending request of the action last run.
    pub(super) task: Option<Task<()>>,
    /// The pending Parameter Info request.
    pub(super) parameter_info_task: Option<Task<()>>,
}

/// What a request at the caret needs.
pub(super) struct Request {
    pub(super) service: SharedLanguageService,
    pub(super) document: DocumentId,
    pub(super) position: Position,
    pub(super) text: Rope,
    pub(super) offset: usize,
}

impl FileEditor {
    /// The language service the editor is attached to, if any.
    pub fn language_service(&self) -> Option<SharedLanguageService> {
        self.lsp.as_ref().map(|lsp| lsp.service())
    }

    /// The attached service, the document and the caret's LSP position,
    /// for a request at the caret. The service has the current text.
    pub fn caret_request(&self, cx: &App) -> Option<(SharedLanguageService, DocumentId, Position)> {
        self.request(cx)
            .map(|request| (request.service, request.document, request.position))
    }

    pub(super) fn request(&self, cx: &App) -> Option<Request> {
        let lsp = self.lsp.as_ref()?;
        let state = self.state.read(cx);
        let text = state.text().clone();
        lsp.sync_text(&text);
        let offset = state.cursor();
        Some(Request {
            service: lsp.service(),
            document: lsp.document(),
            position: lang_lsp::bridge::offset_to_lsp_position(&text, offset),
            text,
            offset,
        })
    }

    /// The error hint's text, while one shows.
    pub fn error_hint(&self) -> Option<SharedString> {
        self.insight.hint.as_ref().map(|hint| hint.text.clone())
    }

    /// Shows `text` in an error hint at the caret.
    pub(crate) fn show_error_hint(
        &mut self,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let anchor = self.state.read(cx).cursor();
        self.insight.hint = Some(ErrorHint {
            text: text.into(),
            anchor,
        });
        self.insight.caret = Some(anchor);
        cx.notify();
    }

    pub(super) fn run_insight_action(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insight.hint = None;
        match id {
            "RenameElement" => self.rename_element(window, cx),
            "ReformatCode" => self.reformat_code(window, cx),
            "ShowReformatFileDialog" => self.show_reformat_file_dialog(window, cx),
            "OptimizeImports" => self.optimize_imports(window, cx),
            "ParameterInfo" => self.show_parameter_info(None, window, cx),
            "QuickImplementations" => self.show_quick_definition(window, cx),
            _ => self.show_refactor_this(id, window, cx),
        }
        cx.notify();
    }

    /// Follows edits: the in-place rename's ranges, Parameter Info's trigger
    /// characters, and the popups an edit closes.
    pub(super) fn insight_on_edits(&mut self, event: &InputEditsEvent, cx: &mut Context<Self>) {
        self.rename_on_edits(event, cx);
        let closed = self.insight.hint.take().is_some()
            | self.insight.quick_definition.take().is_some()
            | self.insight.refactor_this.take().is_some();
        if closed {
            cx.notify();
        }
        self.parameter_info_on_edits(event, cx);
    }

    /// Follows the caret: leaving the renamed identifier finishes the
    /// rename, and a moved caret closes the popups or updates Parameter
    /// Info.
    pub(super) fn insight_on_state_changed(&mut self, cx: &mut Context<Self>) {
        let cursor = self.state.read(cx).cursor();
        self.rename_on_caret(cursor, cx);
        if self.insight.caret.is_some_and(|caret| caret != cursor) {
            self.insight.caret = Some(cursor);
            let closed = self.insight.hint.take().is_some()
                | self.insight.quick_definition.take().is_some()
                | self.insight.refactor_this.take().is_some();
            if closed {
                cx.notify();
            }
            self.parameter_info_on_caret(cx);
        }
    }

    /// Enter, Escape and the arrows go to the open popup or the in-place
    /// rename before the text.
    pub(super) fn insight_key_handlers(
        &self,
        this: Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui_kit::Div> {
        let this = this
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if this.insight.refactor_this.is_some() {
                    cx.stop_propagation();
                    this.confirm_refactor_this(None, window, cx);
                } else if this.insight.rename.is_some() {
                    cx.stop_propagation();
                    this.finish_rename(true, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                let insight = &mut this.insight;
                if insight.refactor_this.take().is_some()
                    || insight.quick_definition.take().is_some()
                    || insight.hint.take().is_some()
                    || insight.parameter_info.take().is_some()
                {
                    cx.stop_propagation();
                    cx.notify();
                } else if insight.rename.is_some() {
                    cx.stop_propagation();
                    this.finish_rename(false, window, cx);
                }
            }));
        rename_key_handlers(this, cx)
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if let Some(popup) = this.insight.refactor_this.as_mut() {
                    cx.stop_propagation();
                    popup.move_selection(-1);
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if let Some(popup) = this.insight.refactor_this.as_mut() {
                    cx.stop_propagation();
                    popup.move_selection(1);
                    cx.notify();
                }
            }))
    }

    /// The popups of this module, placed over the text.
    pub(super) fn render_insight(
        &self,
        metrics: EditorMetrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if let Some(hint) = &self.insight.hint {
            let anchor = hint.anchor..hint.anchor;
            elements.push(
                anchored_popup_at(
                    &self.state,
                    anchor,
                    Placement::AboveLine,
                    ErrorHintView::new(hint.text.clone()).into_any_element(),
                )
                .into_any_element(),
            );
        }
        if let Some(info) = &self.insight.parameter_info {
            elements.push(
                anchored_popup_at(
                    &self.state,
                    info.anchor()..info.anchor(),
                    Placement::AboveLine,
                    info.view(&self.look, metrics, cx).into_any_element(),
                )
                .into_any_element(),
            );
        }
        if let Some(definition) = &self.insight.quick_definition {
            let caret = self.state.read(cx).cursor();
            elements.push(
                anchored_popup_at(
                    &self.state,
                    caret..caret,
                    Placement::BelowLine,
                    definition
                        .view(self.look.clone(), metrics, window, cx)
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        if let Some(popup) = &self.insight.refactor_this {
            let caret = self.state.read(cx).cursor();
            let editor = cx.entity().downgrade();
            elements.push(
                anchored_popup_at(
                    &self.state,
                    caret..caret,
                    Placement::BelowLine,
                    popup.view(editor, cx).into_any_element(),
                )
                .into_any_element(),
            );
        }
        elements
    }

    /// Runs `f` on this editor in its window once the current update is
    /// over, as work that needs a window (editing the text, applying an
    /// edit) after an event that has none.
    pub(super) fn defer_in_window(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let editor = cx.entity().downgrade();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = editor.update(cx, |editor, cx| f(editor, window, cx));
            });
        });
    }
}

/// The identifier around `offset` in `text`: letters, digits and `_`.
pub(super) fn word_at(text: &Rope, offset: usize) -> Option<Range<usize>> {
    let full = text.to_string();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    let offset = offset.min(full.len());
    let start = full[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_word(*ch))
        .last()
        .map_or(offset, |(ix, _)| ix);
    let end = full[offset..]
        .char_indices()
        .find(|(_, ch)| !is_word(*ch))
        .map_or(full.len(), |(ix, _)| offset + ix);
    (start < end).then_some(start..end)
}

/// `RefactoringBundle.getCannotRefactorMessage`: the title line, then why.
pub(super) fn cannot_refactor(message: &str) -> SharedString {
    format!("Cannot perform refactoring.\n{message}").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stop_at_punctuation() {
        let text = Rope::from("let old_name = x;");
        assert_eq!(word_at(&text, 6), Some(4..12));
        assert_eq!(word_at(&text, 12), Some(4..12));
        assert_eq!(word_at(&text, 13), None);
    }
}
