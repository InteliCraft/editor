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
const ALL: &str = "Refactorings.QuickListPopupAction";

/// Servers usually return a broad LSP kind such as refactor.extract.
/// Use a specific kind when available and the title to distinguish the
/// operations that share a kind. Always let the user choose the result.
fn offered(id: &str, action: &CodeAction) -> bool {
    if action.disabled.is_some() {
        return false;
    }
    let kind = action.kind.as_ref().map_or("", CodeActionKind::as_str);
    let title = action.title.to_lowercase();
    let extract = kind.starts_with("refactor.extract")
        || title.contains("extract")
        || title.contains("introduce");
    let matches = |words: &[&str]| {
        words
            .iter()
            .any(|word| title.contains(word) || kind.ends_with(word))
    };
    match id {
        ALL => kind.starts_with("refactor"),
        "ExtractMethod" => extract && matches(&["function", "method"]),
        "IntroduceVariable" => extract && matches(&["variable", "local", "binding"]),
        "IntroduceConstant" => extract && matches(&["constant", "const"]),
        "IntroduceParameter" => extract && matches(&["parameter", "argument"]),
        "Inline" => kind.starts_with("refactor.inline") || title.starts_with("inline "),
        "ChangeSignature" => matches(&["change signature", "changeSignature"]),
        "Move" => kind.starts_with("refactor.move") || title.starts_with("move "),
        "CopyElement" => title.starts_with("copy ") || title.starts_with("duplicate "),
        "SafeDelete" => matches(&["safe delete", "safeDelete"]),
        "ImplementMethods" => matches(&["implement", "missing members", "missing methods"]),
        "OverrideMethods" => matches(&["override"]),
        "Generate" => matches(&[
            "generate",
            "implement",
            "override",
            "derive ",
            "add missing",
        ]),
        _ => false,
    }
}

#[derive(Clone, Debug)]
enum Item {
    Rename,
    Action(Box<CodeAction>),
}

/// The open popup.
pub(super) struct RefactorThis {
    title: SharedString,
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
            title: self.title.clone(),
            has_rename: matches!(self.items.first(), Some(Item::Rename)),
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

    pub(super) fn show_refactor_this(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.state.read(cx).cursor();
        let title = if id == ALL {
            SharedString::from(TITLE)
        } else {
            actions::action_text(id, cx).unwrap_or_else(|| SharedString::from(id.to_owned()))
        };
        self.insight.refactor_this = None;
        let request = self
            .request(cx)
            .filter(|request| request.service.supports(Capability::CodeActions));
        let Some(request) = request else {
            if id == ALL {
                self.open_refactor_this(title, true, Vec::new(), offset, cx);
            } else {
                self.show_error_hint("No language service offers code actions in this file", cx);
            }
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
                only: match id {
                    "OverrideMethods" | "ImplementMethods" | "Generate" => None,
                    _ => Some(vec![CodeActionKind::REFACTOR]),
                },
                trigger_kind: Some(lsp_types::CodeActionTriggerKind::INVOKED),
            },
        );
        let id = id.to_owned();
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let actions = actions.await.unwrap_or_default();
            let refactorings = actions
                .into_iter()
                .filter_map(|item| match item {
                    CodeActionOrCommand::CodeAction(action) if offered(&id, &action) => {
                        Some(action)
                    }
                    _ => None,
                })
                .collect();
            let _ = this.update(cx, |this, cx| {
                let state = this.state.read(cx);
                if state.cursor() == offset
                    && state.selected_range() == selection
                    && *state.text() == request.text
                {
                    this.open_refactor_this(title, id == ALL, refactorings, offset, cx);
                }
            });
        }));
    }

    fn open_refactor_this(
        &mut self,
        title: SharedString,
        has_rename: bool,
        actions: Vec<CodeAction>,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        if actions.is_empty() && !has_rename {
            self.show_error_hint(
                "The language service offers no matching action at this selection",
                cx,
            );
            return;
        }
        let mut items = Vec::new();
        if has_rename {
            items.push(Item::Rename);
        }
        items.extend(
            actions
                .into_iter()
                .map(|action| Item::Action(Box::new(action))),
        );
        self.insight.refactor_this = Some(RefactorThis {
            title,
            items,
            selected: 0,
        });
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
    title: SharedString,
    has_rename: bool,
    titles: Vec<SharedString>,
    selected: usize,
    rename_shortcut: Option<SharedString>,
    editor: WeakEntity<FileEditor>,
}

impl RenderOnce for RefactorThisView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut list = PopupList::new();
        for (ix, title) in self.titles.into_iter().enumerate() {
            if self.has_rename && ix == 1 {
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
            if self.has_rename
                && ix == 0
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
            .child(JbPopup::new().title(self.title).child(list))
    }
}
