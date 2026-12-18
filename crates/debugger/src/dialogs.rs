//! The debugger's dialogs: Evaluate Expression
//! (`XDebuggerEvaluationDialog`) and Breakpoints (`BreakpointsDialog`).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use dap::types::EvaluateResponse;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Task, Window, div,
};
use ij_assets::icons;
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, ListRow};

use crate::controller::DebuggerController;
use crate::view::short_type;

/// The Evaluate Expression dialog's content: an expression field, the
/// result, and Evaluate / Close.
pub struct EvaluateDialog {
    controller: Entity<DebuggerController>,
    expression: Entity<InputState>,
    result: Option<Result<EvaluateResponse, String>>,
    evaluating: bool,
    _evaluate: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EvaluateDialog {
    fn new(
        controller: Entity<DebuggerController>,
        expression: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field =
            cx.new(|cx| InputState::new(window, cx).default_value(expression.unwrap_or_default()));
        let subscriptions = vec![cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.evaluate(cx);
            }
        })];
        field.update(cx, |field, cx| field.focus(window, cx));
        Self {
            controller,
            expression: field,
            result: None,
            evaluating: false,
            _evaluate: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// The expression field.
    pub fn expression(&self) -> &Entity<InputState> {
        &self.expression
    }

    /// Replaces the expression.
    pub fn set_expression(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_owned();
        self.expression
            .update(cx, |field, cx| field.set_value(text, window, cx));
    }

    /// Evaluates the expression in the selected frame of the selected
    /// session.
    pub fn evaluate(&mut self, cx: &mut Context<Self>) {
        let expression = self.expression.read(cx).value().trim().to_owned();
        if expression.is_empty() {
            return;
        }
        let Some(session) = self.controller.read(cx).selected_session(cx).cloned() else {
            self.result = Some(Err("There is no debug session".to_owned()));
            cx.notify();
            return;
        };
        let result = session.update(cx, |session, cx| session.evaluate(&expression, cx));
        self.evaluating = true;
        self._evaluate = cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                this.result = Some(result);
                this.evaluating = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The last result: the value, or the debugger's error.
    pub fn result(&self) -> Option<Result<&str, &str>> {
        self.result.as_ref().map(|result| {
            result
                .as_ref()
                .map(|response| response.result.as_str())
                .map_err(String::as_str)
        })
    }

    fn render_result(&self, cx: &App) -> AnyElement {
        let tokens = *cx.ij_tokens().debugger();
        let text = *cx.ij_tokens().text();
        let row = div().flex().flex_row().whitespace_nowrap();
        match &self.result {
            _ if self.evaluating => row
                .text_color(tokens.collecting_data_foreground())
                .child("Evaluating…")
                .into_any_element(),
            None => row
                .text_color(text.info_foreground())
                .child("Press Enter to evaluate")
                .into_any_element(),
            Some(Err(error)) => row
                .text_color(tokens.error_message_foreground())
                .child(error.clone())
                .into_any_element(),
            Some(Ok(response)) => row
                .child(
                    div()
                        .text_color(tokens.value_name_foreground())
                        .child("result"),
                )
                .child(" = ")
                .when_some(response.type_name.as_deref(), |this, type_name| {
                    this.child(
                        div()
                            .text_color(tokens.type_foreground())
                            .child(format!("{{{}}} ", short_type(type_name))),
                    )
                })
                .child(response.result.clone())
                .into_any_element(),
        }
    }
}

impl Render for EvaluateDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().debugger();
        let insets = tokens.dialog_insets();
        let gap = ij_px(tokens.dialog_row_gap(), cx);
        let line = cx.ij_tokens().separator().border_color();
        div()
            .id("evaluate-expression")
            .flex()
            .flex_col()
            .w_full()
            .h(ij_px(tokens.evaluate_dialog_size().height, cx))
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .text_color(cx.ij_tokens().text().foreground())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(gap)
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .child("Expression:")
                    .child(Input::new(&self.expression))
                    .child("Result:")
                    .child(
                        div()
                            .id("evaluate-result")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .border(ij_px_f(1., cx))
                            .border_color(line)
                            .p(gap)
                            .child(self.render_result(cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .justify_end()
                    .gap(gap)
                    .pb(ij_px(insets.bottom, cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .child(
                        Button::new("evaluate-close")
                            .label("Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("evaluate-run")
                            .label("Evaluate")
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.evaluate(cx))),
                    ),
            )
    }
}

/// Opens the Evaluate Expression dialog over `window`, with `expression`
/// in its field.
pub(crate) fn open_evaluate(
    controller: Entity<DebuggerController>,
    expression: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<EvaluateDialog> {
    let view = cx.new(|cx| EvaluateDialog::new(controller, expression, window, cx));
    let width = ij_px(cx.ij_tokens().debugger().evaluate_dialog_size().width, cx);
    // Enter evaluates and keeps the dialog open, as IntelliJ's does.
    let evaluate = view.downgrade();
    let on_confirm: OnConfirm = Rc::new(move |_, cx| {
        evaluate.update(cx, |dialog, cx| dialog.evaluate(cx)).ok();
    });
    open(
        view.clone(),
        "Evaluate",
        width,
        Some(on_confirm),
        window,
        cx,
    );
    view
}

/// The Breakpoints dialog's content: the breakpoints with their enable
/// check boxes on the left, the selected one's settings on the right.
pub struct BreakpointsDialog {
    controller: Entity<DebuggerController>,
    selected: Option<(PathBuf, u32)>,
    condition: Entity<InputState>,
    log_message: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl BreakpointsDialog {
    fn new(
        controller: Entity<DebuggerController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let condition = cx.new(|cx| InputState::new(window, cx));
        let log_message = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Evaluate and log, e.g. count is {count}")
        });
        let subscriptions = vec![
            cx.observe(&controller, |_, _, cx| cx.notify()),
            cx.subscribe(&condition, |this, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.edit_selected(cx, |store, path, line| {
                        store.set_condition(path, line, &text)
                    });
                }
            }),
            cx.subscribe(&log_message, |this, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.edit_selected(cx, |store, path, line| {
                        store.set_log_message(path, line, &text)
                    });
                }
            }),
        ];
        let first = controller
            .read(cx)
            .breakpoints()
            .read(cx)
            .all()
            .next()
            .map(|(path, breakpoint)| (path.to_path_buf(), breakpoint.line()));
        let mut this = Self {
            controller,
            selected: None,
            condition,
            log_message,
            _subscriptions: subscriptions,
        };
        if let Some((path, line)) = first {
            this.select(&path, line, window, cx);
        }
        this
    }

    fn edit_selected(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut crate::BreakpointStore, &Path, u32) -> bool,
    ) {
        let Some((path, line)) = self.selected.clone() else {
            return;
        };
        self.controller.update(cx, |controller, cx| {
            controller.update_breakpoints(cx, |store| edit(store, &path, line))
        });
    }

    /// The selected breakpoint: its file and one-based line.
    pub fn selected(&self) -> Option<(&Path, u32)> {
        self.selected
            .as_ref()
            .map(|(path, line)| (path.as_path(), *line))
    }

    /// Selects a breakpoint and shows its settings.
    pub fn select(&mut self, path: &Path, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        let (condition, log_message) = {
            let store = self.controller.read(cx).breakpoints().read(cx);
            let Some(breakpoint) = store.get(path, line) else {
                return;
            };
            (
                breakpoint.condition().unwrap_or_default().to_owned(),
                breakpoint.log_message().unwrap_or_default().to_owned(),
            )
        };
        self.selected = Some((path.to_path_buf(), line));
        self.condition
            .update(cx, |field, cx| field.set_value(condition, window, cx));
        self.log_message
            .update(cx, |field, cx| field.set_value(log_message, window, cx));
        cx.notify();
    }

    /// Turns a breakpoint on or off.
    pub fn set_enabled(&mut self, path: &Path, line: u32, enabled: bool, cx: &mut Context<Self>) {
        self.controller.update(cx, |controller, cx| {
            controller.update_breakpoints(cx, |store| store.set_enabled(path, line, enabled))
        });
    }

    /// The condition field of the selected breakpoint.
    pub fn condition(&self) -> &Entity<InputState> {
        &self.condition
    }

    /// The log message field of the selected breakpoint.
    pub fn log_message(&self) -> &Entity<InputState> {
        &self.log_message
    }

    /// Removes the selected breakpoint.
    pub fn remove_selected(&mut self, cx: &mut Context<Self>) {
        let Some((path, line)) = self.selected.take() else {
            return;
        };
        self.controller.update(cx, |controller, cx| {
            controller.remove_breakpoint(&path, line, cx)
        });
        cx.notify();
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().debugger();
        let line_color = cx.ij_tokens().separator().border_color();
        let entries: Vec<(PathBuf, u32, bool)> = self
            .controller
            .read(cx)
            .breakpoints()
            .read(cx)
            .all()
            .map(|(path, b)| (path.to_path_buf(), b.line(), b.is_enabled()))
            .collect();
        let gap = ij_px(cx.ij_tokens().list().icon_text_gap(), cx);
        let rows: Vec<AnyElement> = entries
            .into_iter()
            .map(|(path, line, enabled)| {
                let selected = self.selected() == Some((path.as_path(), line));
                let key = format!("{}:{line}", path.display());
                let toggle_path = path.clone();
                let select_path = path.clone();
                div()
                    .id(SharedString::from(format!("breakpoint-{key}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .gap(gap)
                    .child(
                        Checkbox::new(SharedString::from(format!("breakpoint-enabled-{key}")))
                            .checked(enabled)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.set_enabled(&toggle_path, line, *checked, cx);
                            })),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            ListRow::new(
                                SharedString::from(format!("breakpoint-row-{key}")),
                                breakpoint_title(&path, line),
                            )
                            .icon(if enabled {
                                icons::breakpoints::BREAKPOINT
                            } else {
                                icons::breakpoints::BREAKPOINT_DISABLED
                            })
                            .selected(selected),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(&select_path, line, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(ij_px(tokens.breakpoints_list_width(), cx))
            .border_r(ij_px_f(1., cx))
            .border_color(line_color)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .p(ij_px(tokens.dialog_row_gap() / 2, cx))
                    .border_b(ij_px_f(1., cx))
                    .border_color(line_color)
                    .child(
                        ActionButton::new("breakpoint-remove", icons::general::REMOVE)
                            .tooltip("Remove Breakpoint")
                            .disabled(self.selected.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx))),
                    ),
            )
            .child(
                div()
                    .id("breakpoints-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pl(ij_px(tokens.dialog_row_gap(), cx))
                    .when(empty, |this| {
                        this.items_center()
                            .justify_center()
                            .text_color(cx.ij_tokens().text().info_foreground())
                            .child("No breakpoints")
                    })
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().debugger();
        let insets = tokens.dialog_insets();
        let gap = ij_px(tokens.dialog_row_gap(), cx);
        let details = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(gap)
            .pt(ij_px(insets.top, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx));
        let Some((path, line)) = self.selected.clone() else {
            return details
                .items_center()
                .justify_center()
                .text_color(cx.ij_tokens().text().info_foreground())
                .child("Select a breakpoint to see its settings")
                .into_any_element();
        };
        let enabled = self
            .controller
            .read(cx)
            .breakpoints()
            .read(cx)
            .get(&path, line)
            .is_some_and(|breakpoint| breakpoint.is_enabled());
        let toggle_path = path.clone();
        details
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(breakpoint_title(&path, line)),
            )
            .child(
                Checkbox::new("breakpoint-enabled")
                    .label("Enabled")
                    .checked(enabled)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_enabled(&toggle_path, line, *checked, cx);
                    })),
            )
            .child("Condition:")
            .child(Input::new(&self.condition))
            .child("Log message:")
            .child(Input::new(&self.log_message))
            .into_any_element()
    }
}

/// `main.rs:4`, as the Breakpoints dialog lists a line breakpoint.
fn breakpoint_title(path: &Path, line: u32) -> SharedString {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    format!("{file}:{line}").into()
}

impl Render for BreakpointsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().debugger();
        let insets = tokens.dialog_insets();
        let line = cx.ij_tokens().separator().border_color();
        let list = self.render_list(cx);
        let details = self.render_details(cx);
        div()
            .id("breakpoints-dialog")
            .flex()
            .flex_col()
            .w_full()
            .h(ij_px(tokens.breakpoints_dialog_size().height, cx))
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .text_color(cx.ij_tokens().text().foreground())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .border_t(ij_px_f(1., cx))
                    .border_b(ij_px_f(1., cx))
                    .border_color(line)
                    .child(list)
                    .child(details),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .justify_end()
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pr(ij_px(insets.right, cx))
                    .child(
                        Button::new("breakpoints-done")
                            .label("Done")
                            .primary()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}

/// Opens the Breakpoints dialog over `window`.
pub(crate) fn open_breakpoints(
    controller: Entity<DebuggerController>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<BreakpointsDialog> {
    let view = cx.new(|cx| BreakpointsDialog::new(controller, window, cx));
    let width = ij_px(
        cx.ij_tokens().debugger().breakpoints_dialog_size().width,
        cx,
    );
    open(view.clone(), "Breakpoints", width, None, window, cx);
    view
}

/// What Enter (the dialog's Confirm) runs instead of closing the dialog.
type OnConfirm = Rc<dyn Fn(&mut Window, &mut App)>;

fn open<V: Render>(
    content: Entity<V>,
    title: &'static str,
    width: gpui_kit::Pixels,
    on_confirm: Option<OnConfirm>,
    window: &mut Window,
    cx: &mut App,
) {
    let popup = *cx.ij_tokens().popup();
    window.open_dialog(cx, move |dialog, _, cx| {
        let dialog = match on_confirm.clone() {
            Some(on_confirm) => dialog.on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                false
            }),
            None => dialog,
        };
        dialog
            .title(title)
            .w(width)
            .centered()
            .entrance(DialogEntrance::None)
            .bg(cx.ij_tokens().component().panel_background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
}
