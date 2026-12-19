//! [`RunToolWindow`]: the Run tool window (`RunContentManagerImpl`).

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, EntityId, FocusHandle, FontWeight, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, div, relative,
};
use ij_assets::{IconSize, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{
    ActionButton, EditorTab, EmptyState, EmptyStateLine, LinkLabel, Separator, TOOL_WINDOW_GROUP,
};

use crate::controller::{RunController, RunId, TabSnapshot};

/// The key context of the Run tool window.
const KEY_CONTEXT: &str = "RunToolWindow";

/// The Run tool window's content: a header with one content tab per run
/// (icon with the live indicator, name, close button), the run toolbar
/// under it (Rerun, Stop, Scroll to the End, Clear All, and More with
/// Soft-Wrap and Pin Tab), and the console, with the test tree and status
/// line for Cargo test runs.
///
/// It draws [`RunController`] state; every command goes to the controller.
pub struct RunToolWindow {
    controller: WeakEntity<RunController>,
    focus: FocusHandle,
    /// The selected console's grid, observed for its scroll position.
    observed: Option<(EntityId, Subscription)>,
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
            observed: None,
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

    /// A content tab (`ContentTabLabel`): in the Islands themes the same
    /// rounded shape as an editor tab (`IslandsTabPainter`), with the
    /// configuration's icon, the live indicator over it while the process
    /// runs, and the close button.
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
            SharedString::from(format!("run-tab-{}", id_text(id))),
            tab.name.clone(),
        )
        .icon(tab.icon)
        .selected(selected)
        .active(active)
        .content_tab(true)
        .when(tab.terminated, |this| {
            this.icon_alpha(run.finished_icon_alpha())
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.update_controller(cx, |controller, cx| controller.select_run(id, cx));
        }))
        .on_close(cx.listener(move |this, _, _, cx| {
            this.update_controller(cx, |controller, cx| controller.close(id, cx));
        }));
        // The icon sits at the tab's left insets, centered in its height.
        let icon_size = IconSize::Small.base_size() as i32;
        let dot = run.live_indicator_size();
        let icon_left = tabs.tab_insets().left + tabs.content_insets().left;
        let icon_top = (tabs.height() - icon_size) / 2;
        div()
            .relative()
            .flex_none()
            .child(label)
            .when(tab.running, |this| {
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

    /// The header (`ToolWindowHeader` with content tabs), with the header
    /// border under it.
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
            .id("run-header")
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
                    .child("Run"),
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
                    // Each button keeps `Toolbar.Button.buttonInsets`.
                    .gap(ij_px(button_insets.left + button_insets.right, cx))
                    .pl(ij_px(toolbar.left + button_insets.left, cx))
                    .pr(ij_px(toolbar.right + button_insets.right, cx))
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

    /// The run toolbar, a row under the tabs as in the New UI
    /// (`RunContentBuilder` with the toolbar moved to the top): Rerun and
    /// Stop, the console's Scroll to the End and Clear All, and More with
    /// Soft-Wrap and Pin Tab. The border under it is the header's.
    fn render_toolbar(&self, tab: &TabSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let insets = tokens.horizontal_toolbar_insets();
        let id = tab.id;
        let focus = self.focus.clone();
        let focused = move |button: ActionButton| {
            let focus = focus.clone();
            button.on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let at_end = tab.console.read(cx).is_at_end(cx);
        let (soft_wrap, pinned) = (tab.soft_wrap, tab.pinned);
        let controller = self.controller.clone();
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .w_full()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .border_b(ij_px_f(1., cx))
            .border_color(tokens.header_border_color())
            .child(toolbar_slot(
                focused(ActionButton::new("run-rerun", icons::run::RERUN).action("Rerun")),
                cx,
            ))
            .child(toolbar_slot(
                focused(
                    ActionButton::new("run-stop", icons::run::STOP)
                        .action("Stop")
                        .disabled(!tab.running),
                ),
                cx,
            ))
            .child(toolbar_separator(cx))
            .child(toolbar_slot(
                ActionButton::new("run-scroll-to-end", icons::general::SCROLL_DOWN)
                    .tooltip("Scroll to the End")
                    .disabled(at_end)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_controller(cx, |c, cx| c.scroll_to_end(id, cx))
                    })),
                cx,
            ))
            .child(toolbar_slot(
                ActionButton::new("run-clear-all", icons::general::DELETE)
                    .tooltip("Clear All")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_controller(cx, |c, cx| c.clear(id, cx))
                    })),
                cx,
            ))
            .child(toolbar_separator(cx))
            .child(toolbar_slot(
                ActionButton::new("run-more", icons::general::MORE_VERTICAL)
                    .tooltip("More")
                    .popup_menu(move |menu, _, _| {
                        let wrap = controller.clone();
                        let pin = controller.clone();
                        menu.item(PopupMenuItem::new("Soft-Wrap").checked(soft_wrap).on_click(
                            move |_, _, cx| {
                                if let Some(controller) = wrap.upgrade() {
                                    controller.update(cx, |c, cx| c.toggle_soft_wrap(id, cx));
                                }
                            },
                        ))
                        .item(
                            PopupMenuItem::new(if pinned { "Unpin Tab" } else { "Pin Tab" })
                                .on_click(move |_, _, cx| {
                                    if let Some(controller) = pin.upgrade() {
                                        controller.update(cx, |c, cx| c.toggle_pin(id, cx));
                                    }
                                }),
                        )
                    }),
                cx,
            ))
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
            return div()
                .flex()
                .flex_col()
                .size_full()
                .child(console)
                .into_any_element();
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

    /// Re-renders when the selected console scrolls, for Scroll to the End.
    fn observe_console(&mut self, tab: Option<&TabSnapshot>, cx: &mut Context<Self>) {
        let grid = tab.map(|tab| tab.console.read(cx).grid().clone());
        let id = grid.as_ref().map(|grid| grid.entity_id());
        if self.observed.as_ref().map(|(id, _)| *id) == id {
            return;
        }
        self.observed =
            grid.map(|grid| (grid.entity_id(), cx.observe(&grid, |_, _, cx| cx.notify())));
    }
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

/// A toolbar separator (`ActionToolbarImpl.MySeparator`): a one pixel line
/// in `ToolBar.separatorColor`, with gaps at both ends.
pub(crate) fn toolbar_separator(cx: &App) -> AnyElement {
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
        self.observe_console(selected, cx);
        let body = match selected {
            Some(tab) => {
                let toolbar = self.render_toolbar(tab, cx);
                let content = self.render_content(tab, cx);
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
                .child(empty_state(cx))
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

/// The Run tool window without runs (`ActivateRunToolWindowAction`): how
/// to start one, with a link to Edit Configurations.
fn empty_state(cx: &App) -> EmptyState {
    EmptyState::new("run-empty-state")
        .left_aligned()
        .line("To run your code, do one of the following:")
        .line("\u{2014} Click the Run icon in the editor gutter")
        .line("\u{2014} Select \"Run\u{2026}\" in the editor context menu")
        .line_with(
            EmptyStateLine::new()
                .text("\u{2014} Launch a ")
                .link(
                    LinkLabel::new("run-empty-configurations", "run configuration").on_click(
                        |_, window, cx| {
                            window.dispatch_action(
                                gpui_kit::Action::boxed_clone(&actions::RunAction::new(
                                    "editRunConfigurations",
                                )),
                                cx,
                            );
                        },
                    ),
                )
                .shortcut("ChooseRunConfiguration", cx),
        )
}
