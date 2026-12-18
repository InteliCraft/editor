//! Reformat Code (`ReformatCode`, Ctrl+Alt+L), the Reformat File dialog
//! (`ShowReformatFileDialog`, Ctrl+Alt+Shift+L), Optimize Imports
//! (`OptimizeImports`, Ctrl+Alt+O) and the Actions on Save.
//!
//! Each runs the language service's request and applies the result as one
//! undo step named after the command (`ReformatCodeProcessor.getCommandName`,
//! `OptimizeImportsProcessor`): the server's `formatting`, its
//! `rangeFormatting` for a selection, and its `source.organizeImports` code
//! action, applied without prompting.

use std::collections::HashMap;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::radio::Radio;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Context, Global, IntoElement, Render, Task, WeakEntity, Window,
    div,
};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{CheckBox, PushButton};
use lang_api::Capability;
use lsp_types::{
    CodeActionContext, CodeActionKind, CodeActionOrCommand, CodeActionTriggerKind,
    FormattingOptions, WorkspaceEdit,
};

use super::FileEditor;
use super::insight::Request;

/// `ReformatCodeProcessor.getCommandName`.
const REFORMAT_CODE: &str = "Reformat Code";
/// `OptimizeImportsProcessor.getCommandName`.
const OPTIMIZE_IMPORTS: &str = "Optimize Imports";

/// Settings › Tools › Actions on Save: what a save does to the file first.
/// A GPUI global; none set means nothing runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveActions {
    reformat_code: bool,
    optimize_imports: bool,
}

impl Global for SaveActions {}

impl SaveActions {
    /// "Reformat code" and "Optimize imports".
    pub fn new(reformat_code: bool, optimize_imports: bool) -> Self {
        Self {
            reformat_code,
            optimize_imports,
        }
    }

    /// Whether a save reformats the file.
    pub fn reformat_code(&self) -> bool {
        self.reformat_code
    }

    /// Whether a save optimizes the file's imports.
    pub fn optimize_imports(&self) -> bool {
        self.optimize_imports
    }
}

/// Sets what a save does first.
pub fn set_save_actions(actions: SaveActions, cx: &mut App) {
    cx.set_global(actions);
}

/// What one run does: optimize imports, then reformat the selection or the
/// whole file.
#[derive(Clone, Copy, Debug)]
struct Steps {
    optimize_imports: bool,
    reformat: Option<Scope>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    WholeFile,
    /// The selection, or the whole file when nothing is selected.
    Selection,
}

impl FileEditor {
    pub(super) fn reformat_code(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.run_steps(
            Steps {
                optimize_imports: false,
                reformat: Some(Scope::Selection),
            },
            cx,
        );
    }

    pub(super) fn optimize_imports(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.run_steps(
            Steps {
                optimize_imports: true,
                reformat: None,
            },
            cx,
        );
    }

    fn run_steps(&mut self, steps: Steps, cx: &mut Context<Self>) {
        let window = self.window;
        self.insight.task = Some(cx.spawn(async move |this, cx| {
            if let Err(error) = run(this, window, steps, cx).await {
                log::debug!("formatting failed: {error:#}");
            }
        }));
    }

    /// Before a save: the Actions on Save, then the write.
    pub(super) fn save_with_actions(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Task<anyhow::Result<()>>> {
        let actions = cx.try_global::<SaveActions>().copied().unwrap_or_default();
        if !(actions.reformat_code || actions.optimize_imports) || self.lsp.is_none() {
            return None;
        }
        let steps = Steps {
            optimize_imports: actions.optimize_imports,
            reformat: actions.reformat_code.then_some(Scope::WholeFile),
        };
        let window = self.window;
        Some(cx.spawn(async move |this, cx| {
            if let Err(error) = run(this.clone(), window, steps, cx).await {
                log::debug!("actions on save failed: {error:#}");
            }
            this.update(cx, |this, cx| this.write_to_disk(cx))?.await
        }))
    }

    /// The formatting options IntelliJ's code style gives: the editor's
    /// indent, in spaces.
    fn formatting_options(cx: &App) -> FormattingOptions {
        FormattingOptions {
            tab_size: cx.ij_tokens().code_editor().tab_size().max(1) as u32,
            insert_spaces: true,
            ..FormattingOptions::default()
        }
    }

    /// The Reformat File dialog (`LayoutCodeDialog`).
    pub(super) fn show_reformat_file_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lsp.is_none() {
            return;
        }
        let has_selection = !self.state.read(cx).selected_range().is_empty();
        let title = format!("Reformat File: {}", self.title());
        let editor = cx.entity().downgrade();
        let view = cx.new(|_| ReformatFileDialog {
            editor,
            has_selection,
            selected_text: has_selection,
            optimize_imports: false,
        });
        let popup = *cx.ij_tokens().popup();
        window.open_dialog(cx, move |dialog, _, cx| {
            let run = view.downgrade();
            dialog
                .title(title.clone())
                // Enter runs, as the dialog's default button.
                .on_ok(move |_, window, cx| {
                    run.update(cx, |this, cx| this.run(window, cx)).ok();
                    false
                })
                .centered()
                .entrance(DialogEntrance::None)
                .bg(popup.background())
                .border(ij_px_f(popup.border_width(), cx))
                .border_color(popup.border_color())
                .rounded(ij_px(popup.corner_radius(), cx))
                .child(view.clone())
        });
    }
}

/// Runs `steps` on the editor's file, each applied before the next asks.
async fn run(
    editor: WeakEntity<FileEditor>,
    window: AnyWindowHandle,
    steps: Steps,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    if steps.optimize_imports {
        let request = editor.update(cx, |editor, cx| editor.organize_imports_request(cx))?;
        if let Some(request) = request
            && let Some(edit) = request.await?
        {
            apply(&editor, window, edit, OPTIMIZE_IMPORTS, cx).await?;
        }
    }
    if let Some(scope) = steps.reformat {
        let request = editor.update(cx, |editor, cx| editor.formatting_request(scope, cx))?;
        if let Some((uri, text, request)) = request {
            let edits = request.await?;
            let unchanged = editor.update(cx, |editor, cx| {
                *editor.state.read(cx).text() == *text.as_str()
            })?;
            if !edits.is_empty() && unchanged {
                let edit = WorkspaceEdit::new(HashMap::from([(uri, edits)]));
                apply(&editor, window, edit, REFORMAT_CODE, cx).await?;
            }
        }
    }
    Ok(())
}

/// Applies `edit` as one undo group named `label`.
async fn apply(
    editor: &WeakEntity<FileEditor>,
    window: AnyWindowHandle,
    edit: WorkspaceEdit,
    label: &'static str,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    editor.update(cx, |editor, cx| editor.ensure_tracked(cx))?;
    cx.update_window(window, |_, window, cx| {
        crate::apply_workspace_edit(edit, label, window, cx)
    })?
    .await
}

type FormattingRequest = (
    lsp_types::Uri,
    String,
    lang_api::LangFuture<Vec<lsp_types::TextEdit>>,
);

/// The organized imports' edit, once the code action is resolved.
type OrganizeRequest =
    std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<Option<WorkspaceEdit>>>>>;

impl FileEditor {
    fn formatting_request(&self, scope: Scope, cx: &App) -> Option<FormattingRequest> {
        let Request {
            service,
            document,
            text,
            ..
        } = self.request(cx)?;
        let selection = self.state.read(cx).selected_range();
        let options = Self::formatting_options(cx);
        let request = if scope == Scope::Selection
            && !selection.is_empty()
            && service.supports(Capability::RangeFormatting)
        {
            let range = lsp_types::Range::new(
                lang_lsp::bridge::offset_to_lsp_position(&text, selection.start),
                lang_lsp::bridge::offset_to_lsp_position(&text, selection.end),
            );
            service.range_formatting(&document, range, options)
        } else if service.supports(Capability::Formatting) {
            service.formatting(&document, options)
        } else {
            return None;
        };
        Some((document.uri().clone(), text.to_string(), request))
    }

    /// The `source.organizeImports` action's edit, resolved when the server
    /// computes it lazily. A command-only action runs on the server, which
    /// sends its edit back through `workspace/applyEdit`.
    fn organize_imports_request(&self, cx: &App) -> Option<OrganizeRequest> {
        let Request {
            service,
            document,
            text,
            ..
        } = self.request(cx)?;
        if !service.supports(Capability::CodeActions) {
            return None;
        }
        let whole = lsp_types::Range::new(
            lsp_types::Position::new(0, 0),
            lang_lsp::bridge::offset_to_lsp_position(&text, text.len()),
        );
        let request = service.code_actions(
            &document,
            whole,
            CodeActionContext {
                diagnostics: Vec::new(),
                only: Some(vec![CodeActionKind::SOURCE_ORGANIZE_IMPORTS]),
                trigger_kind: Some(CodeActionTriggerKind::INVOKED),
            },
        );
        Some(Box::pin(async move {
            let organize = request.await?.into_iter().find_map(|item| match item {
                CodeActionOrCommand::CodeAction(action)
                    if action.kind.as_ref().is_some_and(|kind| {
                        kind.as_str()
                            .starts_with(CodeActionKind::SOURCE_ORGANIZE_IMPORTS.as_str())
                    }) =>
                {
                    Some(action)
                }
                _ => None,
            });
            let Some(mut action) = organize else {
                return Ok(None);
            };
            if action.edit.is_none() && service.supports(Capability::CodeActionResolve) {
                action = service.resolve_code_action(action).await?;
            }
            if action.edit.is_none()
                && let Some(command) = action.command.clone()
            {
                service
                    .execute_command(lsp_types::ExecuteCommandParams {
                        command: command.command,
                        arguments: command.arguments.unwrap_or_default(),
                        work_done_progress_params: Default::default(),
                    })
                    .await?;
            }
            Ok(action.edit)
        }))
    }
}

/// The Reformat File dialog: the scope (selected text or whole file) and
/// Optimize imports, then Run.
struct ReformatFileDialog {
    editor: WeakEntity<FileEditor>,
    has_selection: bool,
    selected_text: bool,
    optimize_imports: bool,
}

impl ReformatFileDialog {
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let steps = Steps {
            optimize_imports: self.optimize_imports,
            reformat: Some(if self.selected_text {
                Scope::Selection
            } else {
                Scope::WholeFile
            }),
        };
        window.close_dialog(cx);
        let _ = self
            .editor
            .update(cx, |editor, cx| editor.run_steps(steps, cx));
    }
}

impl Render for ReformatFileDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let gap = ij_px(cx.ij_tokens().vcs().dialog_gap(), cx);
        let this = cx.entity().downgrade();
        let scope = this.clone();
        let optimize = this.clone();
        let run = this.clone();
        let group = |title: &'static str| div().text_color(text.foreground()).child(title);
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .text_color(text.foreground())
            .child(group("Scope"))
            .child(
                div()
                    .pl(ij_px(settings.check_box_indent(), cx))
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .child(
                        Radio::new("reformat-selected-text")
                            .label("Selected text")
                            .checked(self.selected_text)
                            .disabled(!self.has_selection)
                            .on_click({
                                let scope = scope.clone();
                                move |_, _, cx| {
                                    let _ = scope.update(cx, |this, cx| {
                                        this.selected_text = true;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Radio::new("reformat-whole-file")
                            .label("Whole file")
                            .checked(!self.selected_text)
                            .on_click(move |_, _, cx| {
                                let _ = scope.update(cx, |this, cx| {
                                    this.selected_text = false;
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .child(group("Options"))
            .child(
                div().pl(ij_px(settings.check_box_indent(), cx)).child(
                    CheckBox::new("reformat-optimize-imports")
                        .label("Optimize imports")
                        .checked(self.optimize_imports)
                        .on_click(move |checked, _, cx| {
                            let checked = *checked;
                            let _ = optimize.update(cx, |this, cx| {
                                this.optimize_imports = checked;
                                cx.notify();
                            });
                        }),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(ij_px(cx.ij_tokens().vcs().commit_button_gap(), cx))
                    .pt(gap)
                    .child(
                        PushButton::new("reformat-file-run", "Run")
                            .default_button(true)
                            .on_click(move |_, window, cx| {
                                let _ = run.update(cx, |this, cx| this.run(window, cx));
                            }),
                    )
                    .child(
                        PushButton::new("reformat-file-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}
