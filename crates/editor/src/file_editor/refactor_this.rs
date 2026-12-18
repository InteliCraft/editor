//! Refactor This (`Refactorings.QuickListPopupAction`, Ctrl+Alt+Shift+T):
//! a numbered list popup titled "Refactor This" (`QuickSwitchSchemeAction`
//! with `ActionSelectionAid.NUMBERING`): Rename…, then the server's
//! `refactor.*` code actions at the caret (extract, inline, move).

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, IntoElement, MouseButton, RenderOnce, SharedString, WeakEntity, Window, div,
};
use ij_ui::{JbPopup, PopupList, PopupListRow, Separator};
use lang_api::Capability;
use lsp_types::{CodeAction, CodeActionContext, CodeActionKind, CodeActionOrCommand};

use super::FileEditor;

/// `RefactoringBundle` "refactor.this.title".
const TITLE: &str = "Refactor This";

#[derive(Clone, Debug)]
enum Item {
    Rename,
    Action(Box<CodeAction>),
}

/// The open popup.
pub(super) struct RefactorThis {
    items: Vec<Item>,
    selected: usize,
}

impl RefactorThis {
    pub(super) fn move_selection(&mut self, step: isize) {
        let count = self.items.len() as isize;
        if count > 0 {
            self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
        }
    }

    pub(super) fn view(&self, editor: WeakEntity<FileEditor>, cx: &App) -> RefactorThisView {
        let rename_shortcut = actions::ActiveKeymap::get(cx)
            .and_then(|keymap| keymap.shortcuts("RenameElement").first())
            .map(|shortcut| SharedString::from(actions::display_shortcut(shortcut)));
        RefactorThisView {
            titles: self.items.iter().map(title).collect(),
            selected: self.selected,
            rename_shortcut,
            editor,
        }
    }
}

fn title(item: &Item) -> SharedString {
    match item {
        Item::Rename => "Rename…".into(),
        Item::Action(action) => action.title.clone().into(),
    }
}

impl FileEditor {
    /// The titles Refactor This lists; empty while it is closed.
    pub fn refactor_this_titles(&self) -> Vec<SharedString> {
        self.insight
            .refactor_this
            .as_ref()
            .map(|popup| popup.items.iter().map(title).collect())
            .unwrap_or_default()
    }

    pub(super) fn show_refactor_this(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.state.read(cx).cursor();
        let request = self
            .request(cx)
            .filter(|request| request.service.supports(Capability::CodeActions));
        let Some(request) = request else {
            self.open_refactor_this(Vec::new(), offset, cx);
            return;
        };
        let selection = self.state.read(cx).selected_range();
        let range = lsp_types::Range::new(
            lang_lsp::bridge::offset_to_lsp_position(&request.text, selection.start),
            lang_lsp::bridge::offset_to_lsp_position(&request.text, selection.end),
        );
        let actions = request.service.code_actions(
            &request.document,
            range,
            CodeActionContext {
                diagnostics: Vec::new(),
                only: Some(vec![CodeActionKind::REFACTOR]),
                trigger_kind: Some(lsp_types::CodeActionTriggerKind::INVOKED),
            },
        );
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let actions = actions.await.unwrap_or_default();
            let refactorings = actions
                .into_iter()
                .filter_map(|item| match item {
                    CodeActionOrCommand::CodeAction(action)
                        if action.disabled.is_none()
                            && action.kind.as_ref().is_some_and(|kind| {
                                kind.as_str().starts_with(CodeActionKind::REFACTOR.as_str())
                            }) =>
                    {
                        Some(action)
                    }
                    _ => None,
                })
                .collect();
            let _ = this.update(cx, |this, cx| {
                if this.state.read(cx).cursor() == offset {
                    this.open_refactor_this(refactorings, offset, cx);
                }
            });
        }));
    }

    fn open_refactor_this(
        &mut self,
        actions: Vec<CodeAction>,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![Item::Rename];
        items.extend(
            actions
                .into_iter()
                .map(|action| Item::Action(Box::new(action))),
        );
        self.insight.refactor_this = Some(RefactorThis { items, selected: 0 });
        self.insight.caret = Some(offset);
        cx.notify();
    }

    /// Runs the selected item, or the one at `index`.
    pub(super) fn confirm_refactor_this(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.insight.refactor_this.take() else {
            return;
        };
        cx.notify();
        let Some(item) = popup.items.get(index.unwrap_or(popup.selected)).cloned() else {
            return;
        };
        match item {
            Item::Rename => self.rename_element(window, cx),
            Item::Action(action) => self.perform_refactoring(*action, window, cx),
        }
    }

    /// Resolves `action` if the server computes it lazily, applies its edit
    /// as one undo group named after it, and runs its command.
    fn perform_refactoring(
        &mut self,
        action: CodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.language_service() else {
            return;
        };
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let action = if action.edit.is_none() && service.supports(Capability::CodeActionResolve)
            {
                match service.resolve_code_action(action.clone()).await {
                    Ok(resolved) => resolved,
                    Err(_) => action,
                }
            } else {
                action
            };
            if let Some(edit) = action.edit.clone() {
                let _ = this.update(cx, |this, cx| this.ensure_tracked(cx));
                let label = SharedString::from(action.title.clone());
                if let Ok(apply) =
                    cx.update(|window, cx| crate::apply_workspace_edit(edit, label, window, cx))
                    && let Err(error) = apply.await
                {
                    log::debug!("refactoring failed: {error:#}");
                }
            }
            if let Some(command) = action.command {
                let run = service.execute_command(lsp_types::ExecuteCommandParams {
                    command: command.command,
                    arguments: command.arguments.unwrap_or_default(),
                    work_done_progress_params: Default::default(),
                });
                if let Err(error) = run.await {
                    log::debug!("refactoring command failed: {error:#}");
                }
            }
        }));
    }
}

/// The list popup.
#[derive(IntoElement)]
pub(super) struct RefactorThisView {
    titles: Vec<SharedString>,
    selected: usize,
    rename_shortcut: Option<SharedString>,
    editor: WeakEntity<FileEditor>,
}

impl RenderOnce for RefactorThisView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut list = PopupList::new();
        for (ix, title) in self.titles.into_iter().enumerate() {
            if ix == 1 {
                list = list.child(Separator::horizontal());
            }
            // `ActionSelectionAid.NUMBERING`: 1 to 9, then 0.
            let text: SharedString = match ix {
                0..=8 => format!("{}. {title}", ix + 1).into(),
                9 => format!("0. {title}").into(),
                _ => title,
            };
            let editor = self.editor.clone();
            let mut row =
                PopupListRow::new(("refactor-this", ix), text).selected(ix == self.selected);
            if ix == 0
                && let Some(shortcut) = &self.rename_shortcut
            {
                row = row.shortcut(shortcut.clone());
            }
            list = list.child(
                div()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = editor.update(cx, |editor, cx| {
                            editor.confirm_refactor_this(Some(ix), window, cx)
                        });
                    })
                    .child(row),
            );
        }
        div()
            .occlude()
            .child(JbPopup::new().title(TITLE).child(list))
    }
}
