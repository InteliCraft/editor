//! [`RunToolWindow`]: the Run tool window (`RunContentManagerImpl`).

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, FontWeight, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, div, relative,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, Separator, TOOL_WINDOW_GROUP};

use crate::controller::{RunController, RunId, TabSnapshot};

/// The key context of the Run tool window.
const KEY_CONTEXT: &str = "RunToolWindow";

/// The Run tool window's content: a header with one content tab per run
/// (icon with the live indicator, name, close button), the run toolbar on
/// the left (Rerun, Stop, Soft-Wrap, Scroll to End, Clear All, Pin), and
/// the console, with the test tree and status line for Cargo test runs.
///
/// It draws [`RunController`] state; every command goes to the controller.
pub struct RunToolWindow {
    controller: WeakEntity<RunController>,
    focus: FocusHandle,
    _observe: Option<Subscription>,
}

impl RunToolWindow {
    pub(crate) fn new(
        controller: WeakEntity<RunController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The controller is still being built: follow it once it exists.
        let weak = controller.clone();
        cx.defer_in(window, move |this, _, cx| {
            if let Some(controller) = weak.upgrade() {
                this._observe = Some(cx.observe(&controller, |_, _, cx| cx.notify()));
            }
        });
        Self {
            controller,
            focus: cx.focus_handle(),
            _observe: None,
        }
    }

    /// The handle that takes focus when the tool window is activated.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn update_controller(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut RunController, &mut Context<RunController>),
    ) {
        if let Some(controller) = self.controller.upgrade() {
            controller.update(cx, f);
        }
    }

    fn render_tab(
        &self,
        tab: &TabSnapshot,
        selected: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let run = *cx.ij_tokens().run();
        let insets = tokens.header_tab_insets();
        let id = tab.id;
        let hover = tokens.header_tab_hover_background();
        let underline = if active {
            tokens.header_tab_underline_color()
        } else {
            tokens.header_tab_inactive_underline_color()
        };
        let dot = ij_px(run.live_indicator_size(), cx);
        let icon = div()
            .relative()
            .flex_none()
            .child(IjIcon::new(tab.icon).size(IconSize::Small))
            .when(tab.running, |this| {
                this.child(
                    div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .size(dot)
                        .rounded_full()
                        .bg(run.live_indicator_color())
                        .border(ij_px_f(0.5, cx))
                        .border_color(run.live_indicator_outline()),
                )
            });
        let name = tab.name.clone();
        div()
            .id(SharedString::from(format!("run-tab-{}", id_text(id))))
            .test_support()
            .relative()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(run.tab_gap(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right / 2, cx))
            .when(!selected, |this| this.hover(|style| style.bg(hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.update_controller(cx, |controller, cx| controller.select_run(id, cx));
            }))
            .child(icon)
            .child(name)
            .child(
                ActionButton::new(
                    SharedString::from(format!("run-tab-close-{}", id_text(id))),
                    icons::general::CLOSE_SMALL,
                )
                .tooltip("Close")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_controller(cx, |controller, cx| controller.close(id, cx));
                })),
            )
            .when(selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(ij_px(tokens.header_tab_underline_height(), cx))
                        .rounded_t(ij_radius(tokens.header_tab_underline_arc(), cx))
                        .bg(underline),
                )
            })
            .into_any_element()
    }

    /// The header (`ToolWindowHeader` with content tabs).
    fn render_header(
        &self,
        tabs: &[TabSnapshot],
        selected: Option<RunId>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let label = tokens.header_label_insets();
        let toolbar = tokens.header_toolbar_insets();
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
            .id("run-header")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.header_height(), cx))
            .bg(background)
            .when(islands, |this| this.rounded_t(island_radius))
            .text_color(cx.ij_tokens().text().foreground())
            .text_size(ij_px(UI_FONT_SIZE + tokens.header_font_size_offset(), cx))
            .whitespace_nowrap()
            .child(
                div()
                    .flex_none()
                    .pl(ij_px(label.left, cx))
                    .pr(ij_px(if tabs.is_empty() { label.right } else { 0 }, cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Run"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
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
                    .pl(ij_px(toolbar.left, cx))
                    .pr(ij_px(toolbar.right, cx))
                    .when(!active, |this| {
                        this.invisible()
                            .group_hover(TOOL_WINDOW_GROUP, |style| style.visible())
                    })
                    .child(
                        ActionButton::new("run-hide", icons::general::HIDE)
                            .action("HideActiveWindow")
                            .tooltip("Hide")
                            .on_click(move |_, window, cx| window.focus(&hide_focus, cx)),
                    ),
            )
            .into_any_element()
    }

    /// The vertical run toolbar (`RunContentBuilder`'s actions and the
    /// console's).
    fn render_toolbar(&self, tab: &TabSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let insets = cx.ij_tokens().tool_window().vertical_toolbar_insets();
        let id = tab.id;
        let focus = self.focus.clone();
        let focused = move |button: ActionButton| {
            let focus = focus.clone();
            button.on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let toggle = |button_id: &'static str, icon: IconKey, tooltip: &'static str, on: bool| {
            ActionButton::new(button_id, icon)
                .tooltip(tooltip)
                .selected(on)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(focused(
                ActionButton::new("run-rerun", icons::run::RESTART).action("Rerun"),
            ))
            .child(focused(
                ActionButton::new("run-stop", icons::run::STOP)
                    .action("Stop")
                    .disabled(!tab.running),
            ))
            .child(Separator::horizontal())
            .child(
                toggle(
                    "run-soft-wrap",
                    icons::general::SOFT_WRAP,
                    "Soft-Wrap",
                    tab.soft_wrap,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_controller(cx, |c, cx| c.toggle_soft_wrap(id, cx))
                })),
            )
            .child(
                toggle(
                    "run-scroll-to-end",
                    icons::general::SCROLL_DOWN,
                    "Scroll to the End",
                    tab.scroll_to_end,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_controller(cx, |c, cx| c.toggle_scroll_to_end(id, cx))
                })),
            )
            .child(
                ActionButton::new("run-clear-all", icons::general::DELETE)
                    .tooltip("Clear All")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_controller(cx, |c, cx| c.clear(id, cx))
                    })),
            )
            .child(Separator::horizontal())
            .child(
                toggle(
                    "run-pin",
                    if tab.pinned {
                        icons::general::PIN_SELECTED
                    } else {
                        icons::general::PIN
                    },
                    if tab.pinned { "Unpin Tab" } else { "Pin Tab" },
                    tab.pinned,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_controller(cx, |c, cx| c.toggle_pin(id, cx))
                })),
            )
            .into_any_element()
    }

    /// The console, with the test results around it for a Cargo test run
    /// (`TestResultsPanel`: the tree left, the status line over the
    /// console).
    fn render_content(&self, tab: &TabSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let console = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(tab.console.clone());
        let Some(tests) = &tab.tests else {
            return console.into_any_element();
        };
        let run = *cx.ij_tokens().run();
        let line = cx.ij_tokens().separator().border_color();
        let status = tests.read(cx).render_status_line(cx);
        div()
            .flex()
            .flex_row()
            .items_stretch()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .w(relative(run.test_tree_proportion()))
                    .border_r(ij_px_f(1., cx))
                    .border_color(line)
                    .child(tests.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(status)
                    .child(console),
            )
            .into_any_element()
    }
}

fn id_text(id: RunId) -> String {
    format!("{id:?}")
}

impl Render for RunToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(controller) = self.controller.upgrade() else {
            return div().into_any_element();
        };
        let active = self.focus.contains_focused(window, cx);
        let (tabs, selected) = {
            let controller = controller.read(cx);
            let tabs: Vec<TabSnapshot> = controller.tabs().iter().map(|t| t.snapshot()).collect();
            (tabs, controller.selected_run())
        };
        let header = self.render_header(&tabs, selected, active, cx);
        let selected = selected.and_then(|id| tabs.iter().find(|tab| tab.id == id));
        let body = match selected {
            Some(tab) => {
                let toolbar = self.render_toolbar(tab, cx);
                let content = self.render_content(tab, cx);
                div()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(toolbar)
                    .child(div().flex_1().min_w_0().h_full().child(content))
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.ij_tokens().text().info_foreground())
                .child("Nothing to show")
                .into_any_element(),
        };
        div()
            .id("run-tool-window")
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
