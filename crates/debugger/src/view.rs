//! [`DebugToolWindow`]: the Debug tool window (`XDebugSessionTab`).

use std::ops::Range;

use dap::types::{EvaluateResponse, StackFrame};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, FontWeight,
    HighlightStyle, Hsla, IntoElement, MouseButton, Render, SharedString, StyledText, Subscription,
    Task, WeakEntity, Window, div, relative,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};
use ij_ui::{
    ActionButton, EditorTab, EmptyState, EmptyStateLine, LinkLabel, ListRow, Separator,
    TOOL_WINDOW_GROUP,
};

use crate::controller::DebuggerController;
use crate::session::{DebugSession, NodeKind, NodePath, SessionId, SessionState, VariableNode};

/// The key context of the Debug tool window.
const KEY_CONTEXT: &str = "DebugToolWindow";

/// Which of a session's layouts is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DebugLayout {
    /// The frames list and the variables tree.
    #[default]
    ThreadsAndVariables,
    /// The program's output.
    Console,
}

/// A session as the tool window draws it.
#[derive(Clone)]
struct TabSnapshot {
    id: SessionId,
    name: SharedString,
    icon: IconKey,
    live: bool,
    session: Entity<DebugSession>,
}

/// The value being edited by Set Value.
struct ValueEdit {
    path: NodePath,
    input: Entity<InputState>,
    error: Option<SharedString>,
    _subscription: Subscription,
}

/// The Debug tool window's content: a header with one content tab per
/// session, then a row with the layout tabs (Threads & Variables, Console)
/// and the debugger toolbar (Rerun, Stop, Resume, Pause, the steps, Run to
/// Cursor, Evaluate Expression, View Breakpoints, Mute Breakpoints, More),
/// then the selected layout.
///
/// It draws [`DebuggerController`] and [`DebugSession`] state; every
/// command goes to them.
pub struct DebugToolWindow {
    controller: WeakEntity<DebuggerController>,
    focus: FocusHandle,
    layout: DebugLayout,
    /// The field over the variables: evaluate, or add a watch.
    expression: Entity<InputState>,
    /// What the field last evaluated, shown as the first row.
    evaluation: Option<(SharedString, Result<EvaluateResponse, String>)>,
    selected_variable: Option<NodePath>,
    editing: Option<ValueEdit>,
    /// "Hide Frames from Libraries" (`XFramesView`), on by default.
    hide_library_frames: bool,
    _evaluate: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl DebugToolWindow {
    pub(crate) fn new(
        controller: WeakEntity<DebuggerController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let expression = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Evaluate expression (Enter) or add a watch (Ctrl+Shift+Enter)")
        });
        let subscriptions = vec![cx.subscribe_in(
            &expression,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = event {
                    if *secondary && *shift {
                        this.add_watch_from_field(window, cx);
                    } else {
                        this.evaluate_field(cx);
                    }
                }
            },
        )];
        // The controller is still being built: follow it once it exists.
        let weak = controller.clone();
        cx.defer_in(window, move |this, _, cx| {
            if let Some(controller) = weak.upgrade() {
                // The empty state names the selected run configuration.
                let runs = controller.read(cx).run_controller().clone();
                this._subscriptions
                    .push(cx.observe(&controller, |_, _, cx| cx.notify()));
                this._subscriptions
                    .push(cx.observe(&runs, |_, _, cx| cx.notify()));
            }
        });
        Self {
            controller,
            focus: cx.focus_handle(),
            layout: DebugLayout::default(),
            expression,
            evaluation: None,
            selected_variable: None,
            hide_library_frames: true,
            editing: None,
            _evaluate: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// The handle that takes focus when the tool window is activated.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The layout shown.
    pub fn layout(&self) -> DebugLayout {
        self.layout
    }

    /// Shows the frames and variables, or the console.
    pub fn set_layout(&mut self, layout: DebugLayout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            cx.notify();
        }
    }

    /// The selected row of the variables tree.
    pub fn selected_variable(&self) -> Option<&NodePath> {
        self.selected_variable.as_ref()
    }

    /// Selects a row of the variables tree.
    pub fn select_variable(&mut self, path: Option<NodePath>, cx: &mut Context<Self>) {
        if self.selected_variable != path {
            self.selected_variable = path;
            cx.notify();
        }
    }

    fn update_controller(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut DebuggerController, &mut Context<DebuggerController>),
    ) {
        if let Some(controller) = self.controller.upgrade() {
            controller.update(cx, f);
        }
    }

    fn session(&self, cx: &App) -> Option<Entity<DebugSession>> {
        self.controller
            .upgrade()?
            .read(cx)
            .selected_session(cx)
            .cloned()
    }

    // The expression field.

    /// The text of the field over the variables.
    pub fn expression(&self) -> &Entity<InputState> {
        &self.expression
    }

    /// Evaluates the field's text in the selected frame; the result
    /// becomes the first row of the variables.
    pub fn evaluate_field(&mut self, cx: &mut Context<Self>) {
        let expression = self.expression.read(cx).value().trim().to_owned();
        let Some(session) = self.session(cx).filter(|_| !expression.is_empty()) else {
            return;
        };
        let result = session.update(cx, |session, cx| session.evaluate(&expression, cx));
        self._evaluate = cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                this.evaluation = Some((expression.into(), result));
                cx.notify();
            });
        });
    }

    /// What the field last evaluated: the expression and its result or
    /// error.
    pub fn evaluation(&self) -> Option<(&SharedString, Result<&str, &str>)> {
        self.evaluation.as_ref().map(|(expression, result)| {
            (
                expression,
                result
                    .as_ref()
                    .map(|response| response.result.as_str())
                    .map_err(String::as_str),
            )
        })
    }

    /// Adds the field's text as a watch and empties the field.
    pub fn add_watch_from_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let expression = self.expression.read(cx).value().trim().to_owned();
        let Some(session) = self.session(cx).filter(|_| !expression.is_empty()) else {
            return;
        };
        session.update(cx, |session, cx| session.add_watch(&expression, cx));
        self.expression
            .update(cx, |field, cx| field.set_value("", window, cx));
    }

    // Set Value.

    /// Set Value (F2): edits the selected variable's value in its row.
    pub fn start_set_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected_variable.clone() else {
            return;
        };
        let Some(value) = self.session(cx).and_then(|session| {
            let session = session.read(cx);
            session
                .variable(&path)
                .filter(|node| node.kind() == NodeKind::Variable)
                .map(|node| node.value().to_string())
        }) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => this.commit_set_value(cx),
                    InputEvent::Blur => this.cancel_set_value(cx),
                    _ => {}
                },
            );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.editing = Some(ValueEdit {
            path,
            input,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Whether a value is being edited.
    pub fn is_setting_value(&self) -> bool {
        self.editing.is_some()
    }

    /// The field of the value being edited.
    pub fn value_editor(&self) -> Option<&Entity<InputState>> {
        self.editing.as_ref().map(|edit| &edit.input)
    }

    /// The adapter's refusal of the last Set Value, while its field is
    /// still open.
    pub fn set_value_error(&self) -> Option<&SharedString> {
        self.editing.as_ref().and_then(|edit| edit.error.as_ref())
    }

    /// Sends the edited value to the debugger. The field closes when the
    /// adapter accepts it and shows the error when it does not.
    pub fn commit_set_value(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        let value = edit.input.read(cx).value().to_string();
        let path = edit.path.clone();
        let Some(session) = self.session(cx) else {
            self.editing = None;
            return;
        };
        let result = session.update(cx, |session, cx| session.set_value(&path, &value, cx));
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.editing = None,
                    Err(error) => {
                        if let Some(edit) = &mut this.editing {
                            edit.error = Some(error.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Closes the value field without changing the value.
    pub fn cancel_set_value(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            cx.notify();
        }
    }

    /// Copy Value: the selected variable's value goes to the clipboard.
    pub fn copy_value(&self, path: &NodePath, cx: &mut App) {
        let value = self.session(cx).and_then(|session| {
            session
                .read(cx)
                .variable(path)
                .map(|n| n.value().to_string())
        });
        if let Some(value) = value {
            cx.write_to_clipboard(ClipboardItem::new_string(value));
        }
    }

    // Rendering.

    /// A content tab (`ContentTabLabel`), the same shape as the Run tool
    /// window's: the configuration's icon, the live indicator over it
    /// while the session lives, and the close button.
    fn render_tab(
        &self,
        tab: &TabSnapshot,
        selected: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = *cx.ij_tokens().editor_tabs();
        let run = *cx.ij_tokens().run();
        let id = tab.id;
        let label = EditorTab::new(
            SharedString::from(format!("debug-tab-{}", id.0)),
            tab.name.clone(),
        )
        .icon(tab.icon)
        .selected(selected)
        .active(active)
        .content_tab(true)
        .when(!tab.live, |this| this.icon_alpha(run.finished_icon_alpha()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.update_controller(cx, |controller, cx| controller.select_session(id, cx));
        }))
        .on_close(cx.listener(move |this, _, _, cx| {
            this.update_controller(cx, |controller, cx| controller.close_session(id, cx));
        }));
        let icon_size = IconSize::Small.base_size() as i32;
        let dot = run.live_indicator_size();
        let icon_left = tabs.tab_insets().left + tabs.content_insets().left;
        let icon_top = (tabs.height() - icon_size) / 2;
        div()
            .relative()
            .flex_none()
            .child(label)
            .when(tab.live, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(ij_px(icon_left + icon_size - dot, cx))
                        .top(ij_px(icon_top + icon_size - dot, cx))
                        .size(ij_px(dot, cx))
                        .rounded_full()
                        .bg(run.live_indicator_color())
                        .border(ij_px_f(0.5, cx))
                        .border_color(run.live_indicator_outline()),
                )
            })
            .into_any_element()
    }

    /// The header (`ToolWindowHeader` with content tabs).
    fn render_header(
        &self,
        tabs: &[TabSnapshot],
        selected: Option<SessionId>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let label = tokens.header_label_insets();
        let toolbar = tokens.header_toolbar_insets();
        let button_insets = tokens.toolbar_button_insets();
        let background = if active {
            tokens.header_background()
        } else {
            tokens.header_inactive_background()
        };
        let islands = cx.ij_tokens().island().enabled();
        let island_radius = ij_radius(cx.ij_tokens().island().arc(), cx);
        let tabs: Vec<AnyElement> = tabs
            .iter()
            .map(|tab| self.render_tab(tab, Some(tab.id) == selected, active, cx))
            .collect();
        let hide_focus = self.focus.clone();
        div()
            .id("debug-header")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.header_height(), cx))
            .bg(background)
            .when(islands, |this| this.rounded_t(island_radius))
            .border_b(ij_px_f(1., cx))
            .border_color(tokens.header_border_color())
            .text_color(cx.ij_tokens().text().foreground())
            .text_size(ij_px(UI_FONT_SIZE + tokens.header_font_size_offset(), cx))
            .whitespace_nowrap()
            .child(
                div()
                    .flex_none()
                    .pl(ij_px(label.left, cx))
                    .pr(ij_px(label.right, cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Debug"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .children(tabs),
            )
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .gap(ij_px(button_insets.left + button_insets.right, cx))
                    .pl(ij_px(toolbar.left + button_insets.left, cx))
                    .pr(ij_px(toolbar.right + button_insets.right, cx))
                    .when(!active, |this| {
                        this.invisible()
                            .group_hover(TOOL_WINDOW_GROUP, |style| style.visible())
                    })
                    .child(
                        ActionButton::new("debug-hide", icons::general::HIDE)
                            .action("HideActiveWindow")
                            .tooltip("Hide")
                            .on_click(move |_, window, cx| window.focus(&hide_focus, cx)),
                    ),
            )
            .into_any_element()
    }

    /// A layout tab: a pill like Search Everywhere's, filled and outlined
    /// when selected (`JBRunnerTabs` in the Islands theme).
    fn render_layout_tab(
        &self,
        layout: DebugLayout,
        name: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pills = *cx.ij_tokens().search_everywhere();
        let height = cx.ij_tokens().debugger().layout_tab_height();
        let selected = self.layout == layout;
        div()
            .id(SharedString::from(format!("debug-layout-{name}")))
            .flex()
            .flex_none()
            .items_center()
            .h(ij_px(height, cx))
            .px(ij_px(pills.tab_pill_padding(), cx))
            .rounded(ij_radius(pills.tab_pill_arc(), cx))
            .border(ij_px_f(1., cx))
            .border_color(IjColor::TRANSPARENT)
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .text_color(cx.ij_tokens().text().foreground())
            .when(selected, |this| {
                this.bg(cx.ij_tokens().editor_tabs().selected_background())
                    .border_color(pills.tab_selected_border())
            })
            .child(name)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.set_layout(layout, cx);
            }))
            .into_any_element()
    }

    /// The row under the header: the debugger toolbar, then the layout
    /// tabs (Threads & Variables, Console), then Layout Settings at the
    /// end (`XDebugSessionTab` puts the toolbar in the tab header in the
    /// New UI). Force Step Into, Run to Cursor and Evaluate Expression are
    /// not on IntelliJ's default toolbar; they stay in the menus and
    /// keymap.
    fn render_toolbar(
        &self,
        (live, stopped, running, rerunnable): (bool, bool, bool, bool),
        muted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let insets = tokens.horizontal_toolbar_insets();
        let pills = *cx.ij_tokens().search_everywhere();
        let focus = self.focus.clone();
        let button = move |id: &'static str, icon: IconKey, action: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .action(action)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let controller = self.controller.clone();
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .w_full()
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .border_b(ij_px_f(1., cx))
            .border_color(tokens.header_border_color())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .child(toolbar_slot(
                        button("debug-rerun", icons::run::RESTART_DEBUG, "Rerun")
                            .disabled(!rerunnable),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button("debug-stop", icons::run::STOP, "Stop").disabled(!live),
                        cx,
                    ))
                    .child(toolbar_separator(cx))
                    .child(toolbar_slot(
                        button("debug-resume", icons::run::RESUME, "Resume").disabled(!stopped),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button("debug-pause", icons::run::PAUSE, "Pause").disabled(!running),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button("debug-step-over", icons::run::STEP_OVER, "StepOver")
                            .disabled(!stopped),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button("debug-step-into", icons::run::STEP_INTO, "StepInto")
                            .disabled(!stopped),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button("debug-step-out", icons::run::STEP_OUT, "StepOut")
                            .disabled(!stopped),
                        cx,
                    ))
                    .child(toolbar_separator(cx))
                    .child(toolbar_slot(
                        button(
                            "debug-view-breakpoints",
                            icons::run::VIEW_BREAKPOINTS,
                            "ViewBreakpoints",
                        ),
                        cx,
                    ))
                    .child(toolbar_slot(
                        button(
                            "debug-mute-breakpoints",
                            icons::run::MUTE_BREAKPOINTS,
                            "XDebugger.MuteBreakpoints",
                        )
                        .selected(muted),
                        cx,
                    ))
                    .child(toolbar_slot(
                        ActionButton::new("debug-more", icons::general::MORE_VERTICAL)
                            .tooltip("More")
                            .popup_menu(move |menu, _, _| {
                                let close = controller.clone();
                                menu.item(
                                    PopupMenuItem::new("Force Step Into")
                                        .action(
                                            actions::RunAction::new("ForceStepInto").boxed_clone(),
                                        )
                                        .disabled(!stopped),
                                )
                                .item(
                                    PopupMenuItem::new("Run to Cursor")
                                        .action(
                                            actions::RunAction::new("RunToCursor").boxed_clone(),
                                        )
                                        .disabled(!stopped),
                                )
                                .item(
                                    PopupMenuItem::new("Evaluate Expression…")
                                        .action(
                                            actions::RunAction::new("EvaluateExpression")
                                                .boxed_clone(),
                                        )
                                        .disabled(!stopped),
                                )
                                .separator()
                                .item(
                                    PopupMenuItem::new("Close Tab").on_click(move |_, _, cx| {
                                        if let Some(controller) = close.upgrade() {
                                            controller.update(cx, |controller, cx| {
                                                if let Some(id) = controller.selected() {
                                                    controller.close_session(id, cx);
                                                }
                                            });
                                        }
                                    }),
                                )
                            }),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .w(ij_px(cx.ij_tokens().debugger().toolbar_gap(), cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(ij_px(pills.tab_pill_gap(), cx))
                    .child(self.render_layout_tab(
                        DebugLayout::ThreadsAndVariables,
                        "Threads & Variables",
                        cx,
                    ))
                    .child(self.render_layout_tab(DebugLayout::Console, "Console", cx)),
            )
            .child(div().flex_1())
            .child(toolbar_slot(
                ActionButton::new("debug-layout-settings", icons::general::LAYOUT)
                    .tooltip("Layout Settings"),
                cx,
            ))
            .into_any_element()
    }

    /// The thread selector and the frames list (`XFramesView`).
    fn render_frames(
        &self,
        session_entity: &Entity<DebugSession>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().debugger();
        let line = cx.ij_tokens().separator().border_color();
        let session = session_entity.read(cx);
        let threads = session.threads().to_vec();
        let selected_thread = session.selected_thread().cloned();
        let stopped = session.is_stopped();
        let thread_label: SharedString = match &selected_thread {
            Some(thread) => format!(
                "{}: {}",
                elide(
                    &format!("\"{}\"@{}", thread.name, thread.id),
                    tokens.thread_label_chars() as usize,
                ),
                thread_state(session)
            )
            .into(),
            None => thread_state(session).into(),
        };
        let weak = session_entity.downgrade();
        let selector = Button::new("debug-threads")
            .ghost()
            .small()
            .label(thread_label)
            .dropdown_menu(move |mut menu, _, _| {
                for thread in &threads {
                    let weak = weak.clone();
                    let id = thread.id;
                    menu = menu.item(
                        PopupMenuItem::new(format!("\"{}\"@{}", thread.name, thread.id))
                            .checked(selected_thread.as_ref().is_some_and(|t| t.id == id))
                            .on_click(move |_, _, cx| {
                                if let Some(session) = weak.upgrade() {
                                    session.update(cx, |session, cx| session.select_thread(id, cx));
                                }
                            }),
                    );
                }
                menu
            });
        let root = self
            .controller
            .upgrade()
            .map(|controller| controller.read(cx).root().to_path_buf());
        let hide = self.hide_library_frames;
        let selected_frame = session.selected_frame_index();
        let frames: Vec<AnyElement> = session
            .frames()
            .iter()
            .enumerate()
            .filter(|(ix, frame)| {
                !hide || *ix == selected_frame || !is_library_frame(frame, root.as_deref())
            })
            .map(|(ix, frame)| {
                let weak = session_entity.downgrade();
                let focus = self.focus.clone();
                div()
                    .id(SharedString::from(format!("debug-frame-{}", frame.id)))
                    .w_full()
                    .child(
                        ListRow::new(
                            SharedString::from(format!("debug-frame-row-{}", frame.id)),
                            frame_name(frame),
                        )
                        // An empty icon slot, as IntelliJ's frames list
                        // keeps one.
                        .icon(icons::EMPTY)
                        .secondary(frame_location(frame))
                        .selected(ix == session.selected_frame_index())
                        .focused(active),
                    )
                    .on_click(move |_, window, cx| {
                        window.focus(&focus, cx);
                        if let Some(session) = weak.upgrade() {
                            session.update(cx, |session, cx| session.select_frame(ix, cx));
                        }
                    })
                    .into_any_element()
            })
            .collect();
        let empty = frames.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(relative(tokens.frames_proportion()))
            .border_r(ij_px_f(1., cx))
            .border_color(line)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .h(ij_px(tokens.selector_height(), cx))
                    .pl(ij_px(tokens.selector_insets().left, cx))
                    .pr(ij_px(tokens.selector_insets().right, cx))
                    .border_b(ij_px_f(1., cx))
                    .border_color(line)
                    .child(IjIcon::new(if stopped {
                        icons::debugger::THREAD_CURRENT
                    } else {
                        icons::debugger::THREAD_RUNNING
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(selector),
                    )
                    .child(
                        ActionButton::new("debug-hide-library-frames", icons::general::FILTER)
                            .tooltip("Hide Frames from Libraries")
                            .selected(hide)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hide_library_frames = !this.hide_library_frames;
                                cx.notify();
                            })),
                    )
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
            )
            .child(
                div()
                    .id("debug-frames")
                    .flex()
                    .flex_col()
                    .px(ij_px(tokens.frames_inset(), cx))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(empty, |this| {
                        this.child(empty_text(if stopped {
                            "Collecting data…"
                        } else {
                            "Frames are not available"
                        }))
                    })
                    .children(frames),
            )
            .into_any_element()
    }

    /// One row of the variables tree (`XDebuggerTreeRenderer`).
    #[allow(clippy::too_many_arguments)]
    fn render_variable(
        &self,
        session: &Entity<DebugSession>,
        path: NodePath,
        depth: usize,
        expanded: bool,
        node: &VariableNode,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected_variable.as_ref() == Some(&path);
        let editing = self
            .editing
            .as_ref()
            .filter(|edit| edit.path == path)
            .map(|edit| (edit.input.clone(), edit.error.clone()));
        let (text, highlights) = variable_label(node, editing.is_some(), cx);
        let label = StyledText::new(text).with_highlights(highlights);
        let id = SharedString::from(format!("debug-var-{}", path.join("/")));
        let toggle = {
            let session = session.downgrade();
            let path = path.clone();
            move |cx: &mut App| {
                if let Some(session) = session.upgrade() {
                    session.update(cx, |session, cx| session.toggle_expanded(path.clone(), cx));
                }
            }
        };
        let chevron_toggle = toggle.clone();
        let is_watch = matches!(node.kind(), NodeKind::Watch | NodeKind::WatchError);
        let settable = node.kind() == NodeKind::Variable;
        let watch_expression = node.evaluate_name().map(str::to_owned);
        let expression = node.name().to_string();
        let view = cx.weak_entity();
        let menu_session = session.downgrade();
        let menu_path = path.clone();
        let select_path = path.clone();
        let error_color = cx.ij_tokens().debugger().error_message_foreground();
        tree_row(
            id,
            depth,
            node.has_children(),
            expanded,
            selected,
            active,
            variable_icon(node),
            cx,
            move |_, _, cx| chevron_toggle(cx),
        )
        .child(div().flex_none().child(label))
        .when_some(editing, |this, (input, error)| {
            this.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&input).appearance(false).small()),
            )
            .when_some(error, |this, error| {
                this.child(div().flex_none().text_color(error_color).child(error))
            })
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener({
                let path = path.clone();
                move |this, _, _, cx| this.select_variable(Some(path.clone()), cx)
            }),
        )
        .on_click(
            cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select_variable(Some(select_path.clone()), cx);
                if event.click_count() == 2 {
                    toggle(cx);
                }
            }),
        )
        .context_menu(move |menu, _, _| {
            let set_view = view.clone();
            let copy_view = view.clone();
            let copy_path = menu_path.clone();
            let watch_session = menu_session.clone();
            let watch_expression = watch_expression.clone();
            let remove_session = menu_session.clone();
            let remove_expression = expression.clone();
            let menu = menu
                .item(
                    PopupMenuItem::new("Set Value…")
                        .disabled(!settable)
                        .on_click(move |_, window, cx| {
                            if let Some(view) = set_view.upgrade() {
                                view.update(cx, |view, cx| view.start_set_value(window, cx));
                            }
                        }),
                )
                .item(PopupMenuItem::new("Copy Value").on_click(move |_, _, cx| {
                    if let Some(view) = copy_view.upgrade() {
                        view.update(cx, |view, cx| view.copy_value(&copy_path, cx));
                    }
                }));
            if is_watch {
                menu.item(
                    PopupMenuItem::new("Remove Watch").on_click(move |_, _, cx| {
                        if let Some(session) = remove_session.upgrade() {
                            session.update(cx, |session, cx| {
                                session.remove_watch(&remove_expression, cx)
                            });
                        }
                    }),
                )
            } else {
                menu.item(
                    PopupMenuItem::new("Add to Watches")
                        .disabled(watch_expression.is_none())
                        .on_click(move |_, _, cx| {
                            if let (Some(session), Some(expression)) =
                                (watch_session.upgrade(), &watch_expression)
                            {
                                session.update(cx, |session, cx| session.add_watch(expression, cx));
                            }
                        }),
                )
            }
            .separator()
            .item(
                PopupMenuItem::new("Evaluate Expression…")
                    .action(actions::RunAction::new("EvaluateExpression").boxed_clone()),
            )
        })
        .into_any_element()
    }

    /// The evaluate field and the variables tree (`XVariablesView` with
    /// the watches in it, as the New UI merges them).
    fn render_variables(
        &self,
        session_entity: &Entity<DebugSession>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().debugger();
        let line = cx.ij_tokens().separator().border_color();
        let session = session_entity.read(cx);
        let rows: Vec<(NodePath, usize, bool, VariableNode)> = session
            .variable_rows()
            .into_iter()
            .map(|row| (row.path, row.depth, row.expanded, row.node.clone()))
            .collect();
        let stopped = session.is_stopped();
        let loaded = session.variables_loaded();
        let status = match session.state() {
            SessionState::Starting(text) => Some(text.clone()),
            SessionState::Running => Some("The application is running".into()),
            SessionState::Stopped if !loaded => Some("Collecting data…".into()),
            SessionState::Stopped => None,
            _ => Some("Variables are not available".into()),
        };
        let evaluation =
            self.evaluation
                .as_ref()
                .filter(|_| stopped)
                .map(|(expression, result)| {
                    let node = evaluation_label(expression, result, cx);
                    tree_row(
                        "debug-evaluation".into(),
                        0,
                        false,
                        false,
                        false,
                        active,
                        Some(icons::debugger::EVALUATION_RESULT),
                        cx,
                        |_, _, _| {},
                    )
                    .child(div().flex_none().child(node))
                    .into_any_element()
                });
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .map(|(path, depth, expanded, node)| {
                self.render_variable(session_entity, path, depth, expanded, &node, active, cx)
            })
            .collect();
        let empty = rows.is_empty() && evaluation.is_none();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .h(ij_px(tokens.selector_height(), cx))
                    .pl(ij_px(tokens.selector_insets().left, cx))
                    .pr(ij_px(tokens.selector_insets().right, cx))
                    .border_b(ij_px_f(1., cx))
                    .border_color(line)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.expression)
                                .appearance(false)
                                .small()
                                .disabled(!stopped),
                        ),
                    )
                    .child(
                        ActionButton::new("debug-add-watch", icons::debugger::ADD_TO_WATCH)
                            .tooltip("Add to Watches")
                            .disabled(!stopped)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_watch_from_field(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("debug-variables")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(evaluation)
                    .children(rows)
                    .when_some(status.filter(|_| empty), |this, status| {
                        this.child(empty_text(status))
                    }),
            )
            .into_any_element()
    }

    /// IntelliJ's help when the debugger cannot start because its adapter
    /// is not installed.
    fn render_not_configured(
        &self,
        adapter: &SharedString,
        tool: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = *cx.ij_tokens().text();
        div()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .gap(ij_px(cx.ij_tokens().debugger().dialog_row_gap(), cx))
            .text_size(ij_px(UI_FONT_SIZE, cx))
            .child(
                div()
                    .text_color(text.foreground())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Debugger is not configured"),
            )
            .child(
                div()
                    .max_w(ij_px(cx.ij_tokens().debugger().message_width(), cx))
                    .text_center()
                    .text_color(text.info_foreground())
                    .child(format!(
                        "{adapter} is not installed. Run `cargo xtask setup-tools {tool}` \
                         in the Intelicraft checkout, or set the debugger's path in Settings \
                         | Build, Execution, Deployment | Debugger."
                    )),
            )
            .into_any_element()
    }

    fn render_content(
        &self,
        session_entity: &Entity<DebugSession>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = session_entity.read(cx);
        if let Some((adapter, tool)) = session.not_installed() {
            let (adapter, tool) = (adapter.clone(), tool.clone());
            return self.render_not_configured(&adapter, &tool, cx);
        }
        match self.layout {
            DebugLayout::Console => div()
                .size_full()
                .min_w_0()
                .child(session.console().clone())
                .into_any_element(),
            DebugLayout::ThreadsAndVariables => {
                let frames = self.render_frames(session_entity, active, cx);
                let variables = self.render_variables(session_entity, active, cx);
                div()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .size_full()
                    .child(frames)
                    .child(variables)
                    .into_any_element()
            }
        }
    }
}

/// What the thread selector says of the program.
fn thread_state(session: &DebugSession) -> &'static str {
    match session.state() {
        SessionState::Starting(_) => "STARTING",
        SessionState::Running => "RUNNING",
        SessionState::Stopped => "PAUSED",
        _ => "TERMINATED",
    }
}

/// A frame's function, without the module path that the location shows.
fn frame_name(frame: &StackFrame) -> SharedString {
    frame.name.clone().into()
}

/// `text` cut to `max` characters and "...", as IntelliJ's thread combo
/// shortens a thread before its state.
fn elide(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((ix, _)) => format!("{}...", &text[..ix]),
        None => text.to_owned(),
    }
}

/// Whether "Hide Frames from Libraries" hides `frame`: the adapter marks
/// it subtle, or its source is not under the project `root` (the standard
/// library, dependencies, frames without source).
fn is_library_frame(frame: &StackFrame, root: Option<&std::path::Path>) -> bool {
    if frame.presentation_hint.as_deref() == Some("subtle") {
        return true;
    }
    let Some(root) = root else {
        return false;
    };
    let path = frame
        .source
        .as_ref()
        .and_then(|source| source.path.as_deref());
    !path.is_some_and(|path| std::path::Path::new(path).starts_with(root))
}

/// A frame's `file:line`.
fn frame_location(frame: &StackFrame) -> SharedString {
    let file = frame
        .source
        .as_ref()
        .and_then(|source| source.name.clone().or_else(|| source.path.clone()));
    match file {
        Some(file) => format!("{file}:{}", frame.line).into(),
        None => SharedString::default(),
    }
}

/// A type without its module paths: `alloc::vec::Vec<i32,
/// alloc::alloc::Global>` reads `Vec<i32, Global>`.
pub(crate) fn short_type(type_name: &str) -> String {
    let mut short = String::with_capacity(type_name.len());
    let mut segment = String::new();
    let mut chars = type_name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            segment.push(c);
        } else if c == ':' && chars.peek() == Some(&':') && !segment.is_empty() {
            chars.next();
            segment.clear();
        } else {
            short.push_str(&segment);
            segment.clear();
            short.push(c);
        }
    }
    short.push_str(&segment);
    short
}

/// How a value's text is colored (`XValueTextRendererImpl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueKind {
    String,
    Number,
    Keyword,
    Other,
}

pub(crate) fn value_kind(value: &str) -> ValueKind {
    let value = value.trim();
    if value.starts_with('"') || value.starts_with('\'') {
        ValueKind::String
    } else if value.parse::<f64>().is_ok() {
        ValueKind::Number
    } else if matches!(
        value,
        "true" | "false" | "null" | "undefined" | "None" | "nil"
    ) {
        ValueKind::Keyword
    } else {
        ValueKind::Other
    }
}

fn variable_icon(node: &VariableNode) -> Option<IconKey> {
    match node.kind() {
        NodeKind::Scope => None,
        NodeKind::Watch | NodeKind::WatchError => Some(icons::debugger::WATCH),
        NodeKind::Variable if !node.has_children() => Some(icons::debugger::DB_PRIMITIVE),
        NodeKind::Variable => {
            let sequence = node.type_name().is_some_and(|type_name| {
                type_name.contains("Vec<") || type_name.contains('[') || type_name.contains("Array")
            });
            Some(if sequence {
                icons::debugger::DB_ARRAY
            } else {
                icons::debugger::VALUE
            })
        }
    }
}

fn color_style(color: impl Into<Hsla>) -> HighlightStyle {
    HighlightStyle {
        color: Some(color.into()),
        ..HighlightStyle::default()
    }
}

/// `name = {Type} value`, colored as IntelliJ's variables tree; without
/// the value while it is being edited.
fn variable_label(
    node: &VariableNode,
    editing: bool,
    cx: &App,
) -> (SharedString, Vec<(Range<usize>, HighlightStyle)>) {
    let tokens = *cx.ij_tokens().debugger();
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut push = |text: &mut String, part: &str, color: Option<Hsla>| {
        let start = text.len();
        text.push_str(part);
        if let Some(color) = color.filter(|_| !part.is_empty()) {
            highlights.push((start..text.len(), color_style(color)));
        }
    };
    if node.kind() == NodeKind::Scope {
        push(&mut text, node.name(), None);
        return (text.into(), highlights);
    }
    push(
        &mut text,
        node.name(),
        Some(tokens.value_name_foreground().into()),
    );
    push(&mut text, " = ", None);
    if editing {
        return (text.into(), highlights);
    }
    if node.kind() == NodeKind::WatchError {
        push(
            &mut text,
            node.value(),
            Some(tokens.error_message_foreground().into()),
        );
        return (text.into(), highlights);
    }
    if let Some(type_name) = node.type_name().filter(|_| node.has_children()) {
        push(
            &mut text,
            &format!("{{{}}} ", short_type(type_name)),
            Some(tokens.type_foreground().into()),
        );
    }
    let color: Option<Hsla> = if node.is_changed() {
        Some(tokens.changed_value_foreground().into())
    } else {
        match value_kind(node.value()) {
            ValueKind::String => Some(tokens.string_value_foreground().into()),
            ValueKind::Number => Some(tokens.number_value_foreground().into()),
            ValueKind::Keyword => Some(tokens.keyword_value_foreground().into()),
            ValueKind::Other => None,
        }
    };
    push(&mut text, node.value(), color);
    (text.into(), highlights)
}

/// `expression = result` for the evaluate field's result.
fn evaluation_label(
    expression: &str,
    result: &Result<EvaluateResponse, String>,
    cx: &App,
) -> StyledText {
    let tokens = *cx.ij_tokens().debugger();
    let (value, color): (&str, Option<Hsla>) = match result {
        Ok(response) => (response.result.as_str(), None),
        Err(error) => (
            error.as_str(),
            Some(tokens.error_message_foreground().into()),
        ),
    };
    let text = format!("{expression} = {value}");
    let mut highlights = vec![(
        0..expression.len(),
        color_style(tokens.value_name_foreground()),
    )];
    if let Some(color) = color {
        highlights.push((expression.len() + 3..text.len(), color_style(color)));
    }
    StyledText::new(text).with_highlights(highlights)
}

/// A tree row with room for colored text: the geometry of
/// `ij_ui::TreeRow` (`Tree.leftChildIndent`, `Tree.rightChildIndent`,
/// the expand control) around children the caller adds.
#[allow(clippy::too_many_arguments)]
fn tree_row(
    id: SharedString,
    depth: usize,
    expandable: bool,
    expanded: bool,
    selected: bool,
    focused: bool,
    icon: Option<IconKey>,
    cx: &App,
    on_toggle: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tokens = *cx.ij_tokens().tree();
    let control = IconSize::Small.base_size() as i32;
    let half = control / 2;
    let left = tokens.left_child_indent().max(half);
    let level = left + tokens.right_child_indent();
    let nested = depth as i32 * level;
    let control_offset = nested + left - half;
    let renderer_offset = nested + (control + left - half + tokens.expand_control_gap()).max(level);
    let (background, foreground): (Option<Hsla>, Hsla) = match (selected, focused) {
        (true, true) => (
            Some(tokens.selection_background().into()),
            tokens.selection_foreground().into(),
        ),
        (true, false) => (
            Some(tokens.selection_inactive_background().into()),
            tokens.selection_inactive_foreground().into(),
        ),
        (false, _) => (None, tokens.foreground().into()),
    };
    let hover: Hsla = if focused {
        tokens.hover_background().into()
    } else {
        tokens.hover_inactive_background().into()
    };
    let chevron = expandable.then(|| {
        div()
            .id("chevron")
            .flex_none()
            .w(ij_px(control, cx))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_toggle(event, window, cx);
            })
            .child(IjIcon::new(if expanded {
                icons::general::CHEVRON_DOWN
            } else {
                icons::general::CHEVRON_RIGHT
            }))
    });
    let lead = match chevron {
        Some(chevron) => div()
            .flex()
            .flex_none()
            .items_center()
            .pl(ij_px(control_offset, cx))
            .pr(ij_px(renderer_offset - control_offset - control, cx))
            .child(chevron),
        None => div().flex_none().pl(ij_px(renderer_offset, cx)),
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .w_full()
        .h(ij_px(tokens.row_height(), cx))
        .rounded(ij_radius(tokens.selection_arc(), cx))
        .text_size(ij_px(UI_FONT_SIZE, cx))
        .text_color(foreground)
        .whitespace_nowrap()
        .gap(ij_px(tokens.icon_text_gap(), cx))
        .map(|this| match background {
            Some(background) => this.bg(background),
            None => this.hover(|style| style.bg(hover)),
        })
        .child(lead)
        .when_some(icon, |this, icon| this.child(IjIcon::new(icon)))
}

/// The gray text of an empty list (`StatusText`).
fn empty_text(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    div()
        .flex()
        .flex_1()
        .child(EmptyState::new(gpui_kit::ElementId::Name(text.clone())).line(text))
        .into_any_element()
}

/// The Debug tool window without sessions (`ActivateDebugToolWindowAction`):
/// how to start one, with "Debug 'X'" for the selected run configuration
/// when it can be debugged.
fn empty_state(controller: &Entity<DebuggerController>, cx: &App) -> EmptyState {
    let runs = controller.read(cx).run_controller().read(cx);
    let selected = runs
        .configurations()
        .selected()
        .filter(|config| runs.is_debuggable(config))
        .map(|config| SharedString::from(config.name.clone()));
    let weak = controller.downgrade();
    EmptyState::new("debug-empty-state")
        .left_aligned()
        .line("To debug your code, do one of the following:")
        .line("\u{2014} Click the Run icon in the editor gutter")
        .line("\u{2014} Select \"Debug...\" in the editor context menu")
        .line_with(
            EmptyStateLine::new()
                .text("\u{2014} Launch a ")
                .link(
                    LinkLabel::new("debug-empty-configurations", "run configuration").on_click(
                        |_, window, cx| {
                            window.dispatch_action(
                                actions::RunAction::new("editRunConfigurations").boxed_clone(),
                                cx,
                            );
                        },
                    ),
                )
                .shortcut("ChooseDebugConfiguration", cx),
        )
        .when_some(selected, |this, name| {
            this.line_with(
                EmptyStateLine::new()
                    .text("\u{2014} ")
                    .link(
                        LinkLabel::new("debug-empty-selected", format!("Debug '{name}'")).on_click(
                            move |_, _, cx| {
                                if let Some(controller) = weak.upgrade() {
                                    controller.update(cx, |controller, cx| {
                                        controller.debug_selected(cx);
                                    });
                                }
                            },
                        ),
                    )
                    .shortcut("Debug", cx),
            )
        })
}

/// A toolbar button with the toolbar's button insets around it
/// (`Toolbar.Button.buttonInsets`).
fn toolbar_slot(button: ActionButton, cx: &App) -> AnyElement {
    let insets = cx.ij_tokens().tool_window().toolbar_button_insets();
    div()
        .flex_none()
        .pt(ij_px(insets.top, cx))
        .pb(ij_px(insets.bottom, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
        .child(button)
        .into_any_element()
}

/// A toolbar separator (`ActionToolbarImpl.MySeparator`).
fn toolbar_separator(cx: &App) -> AnyElement {
    let tokens = *cx.ij_tokens().tool_window();
    let gap = tokens.toolbar_separator_gap();
    div()
        .flex_none()
        .w(ij_px(tokens.toolbar_separator_width(), cx))
        .h(ij_px(tokens.toolbar_separator_height(), cx))
        .pl(ij_px(tokens.toolbar_separator_center(), cx))
        .pt(ij_px(gap, cx))
        .pb(ij_px(gap, cx))
        .child(Separator::vertical().color(cx.ij_tokens().action_button().separator_color()))
        .into_any_element()
}

impl Render for DebugToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(controller) = self.controller.upgrade() else {
            return div().into_any_element();
        };
        let active = self.focus.contains_focused(window, cx);
        let (tabs, selected, muted) = {
            let controller = controller.read(cx);
            let tabs: Vec<TabSnapshot> = controller
                .sessions()
                .map(|session| {
                    let read = session.read(cx);
                    TabSnapshot {
                        id: read.id(),
                        name: read.name().clone(),
                        icon: read.icon(),
                        live: read.is_live(),
                        session: session.clone(),
                    }
                })
                .collect();
            (
                tabs,
                controller.selected(),
                controller.breakpoints().read(cx).is_muted(),
            )
        };
        let header = self.render_header(&tabs, selected, active, cx);
        let selected = selected.and_then(|id| tabs.iter().find(|tab| tab.id == id));
        let body = match selected {
            Some(tab) => {
                let state = {
                    let session = tab.session.read(cx);
                    (
                        session.is_live(),
                        session.is_stopped(),
                        session.is_running(),
                        session.configuration().is_some(),
                    )
                };
                let toolbar = self.render_toolbar(state, muted, cx);
                let content = self.render_content(&tab.session, active, cx);
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(toolbar)
                    .child(div().flex_1().min_h_0().min_w_0().child(content))
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .min_h_0()
                .child(empty_state(&controller, cx))
                .into_any_element(),
        };
        div()
            .id("debug-tool-window")
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_lose_their_module_paths() {
        assert_eq!(
            short_type("alloc::vec::Vec<i32, alloc::alloc::Global>"),
            "Vec<i32, Global>"
        );
        assert_eq!(short_type("&str"), "&str");
        assert_eq!(short_type("i32"), "i32");
        assert_eq!(
            short_type("std::collections::HashMap<alloc::string::String, u8>"),
            "HashMap<String, u8>"
        );
        assert_eq!(short_type("[i32; 3]"), "[i32; 3]");
    }

    #[test]
    fn values_are_colored_by_what_they_are() {
        assert_eq!(value_kind("\"intelicraft\""), ValueKind::String);
        assert_eq!(value_kind("'c'"), ValueKind::String);
        assert_eq!(value_kind("42"), ValueKind::Number);
        assert_eq!(value_kind("-1.5"), ValueKind::Number);
        assert_eq!(value_kind("true"), ValueKind::Keyword);
        assert_eq!(value_kind("(3) vec![1, 2, 3]"), ValueKind::Other);
    }
}
