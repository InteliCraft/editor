//! [`ServicesView`]: the Services tool window (`ServiceView` in
//! `platform/execution.serviceView`), showing the runs of the window as the
//! Run Dashboard contributes them.
//!
//! - Left, under the tree toolbar (Expand All, Collapse All, Add Service):
//!   the runs grouped by configuration type (`RunDashboardGroupingRule` by
//!   type), each with its configuration's icon.
//! - Right, under the service toolbar (Run, Debug, Stop, Rerun): the
//!   selected run's console. It is the Run tool window's console entity;
//!   Run and Services share the bottom side, so only one shows it at once.
//! - Without runs, the tree's empty text: "No services configured." and
//!   "Add service" (`service.view.empty.tree.text`); without a selection,
//!   "Select service to view details".

use std::collections::{BTreeMap, HashSet};

use gpui_kit::Action as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    Role, SharedString, Subscription, WeakEntity, Window, div, relative,
};
use ij_assets::{IconKey, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, TreeRow};
use workspace::{ToolWindowAnchor, ToolWindowDescriptor};

use crate::controller::{RunController, RunId, RunStatus};
use crate::dialog::type_icon;

/// The Services tool window's id.
pub const SERVICES_TOOL_WINDOW: &str = "Services";

/// `ServiceViewState.contentProportion`: the tree's share of the width.
const TREE_PROPORTION: f32 = 0.3;

/// A configuration type and its runs, as the tree shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceGroup {
    type_name: &'static str,
    runs: Vec<ServiceRun>,
}

impl ServiceGroup {
    /// The configuration type, the group's label.
    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// The group's runs, in the Run tool window's order.
    pub fn runs(&self) -> &[ServiceRun] {
        &self.runs
    }
}

/// One run in the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceRun {
    id: RunId,
    name: SharedString,
    icon: IconKey,
    running: bool,
}

impl ServiceRun {
    /// The run.
    pub fn id(&self) -> RunId {
        self.id
    }

    /// The configuration's name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Whether its process is alive.
    pub fn is_running(&self) -> bool {
        self.running
    }
}

/// The runs of `controller`, grouped by configuration type in name order.
pub fn service_groups(controller: &RunController) -> Vec<ServiceGroup> {
    let mut groups: BTreeMap<&'static str, Vec<ServiceRun>> = BTreeMap::new();
    for (id, config, status) in controller.runs() {
        groups
            .entry(config.kind.type_name())
            .or_default()
            .push(ServiceRun {
                id,
                name: config.name.clone().into(),
                icon: config.icon(),
                running: *status == RunStatus::Running,
            });
    }
    groups
        .into_iter()
        .map(|(type_name, runs)| ServiceGroup { type_name, runs })
        .collect()
}

/// The Services tool window's content.
pub struct ServicesView {
    controller: WeakEntity<RunController>,
    selected: Option<RunId>,
    collapsed: HashSet<&'static str>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ServicesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ServicesView {
    /// The view of `controller`'s runs.
    pub fn new(controller: &Entity<RunController>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(controller, |this, controller, cx| {
            // A run that is gone takes its selection with it; without one,
            // the Run window's selected run shows
            // (`ServiceView.SelectActiveService`).
            let alive = this
                .selected
                .is_some_and(|id| controller.read(cx).status(id).is_some());
            if !alive {
                this.selected = controller.read(cx).selected_run();
            }
            cx.notify();
        })];
        Self {
            controller: controller.downgrade(),
            selected: controller.read(cx).selected_run(),
            collapsed: HashSet::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The Services tool window over `controller`: bottom, after Terminal.
    pub fn tool_window(controller: &Entity<RunController>, cx: &mut App) -> ToolWindowDescriptor {
        let view = cx.new(|cx| Self::new(controller, cx));
        let focus = view.read(cx).focus.clone();
        ToolWindowDescriptor::new(
            SERVICES_TOOL_WINDOW,
            "Services",
            icons::toolwindows::SERVICES,
            ToolWindowAnchor::Bottom,
            move |_, _| view.clone().into(),
        )
        .focus_target(focus)
    }

    /// The selected run.
    pub fn selected(&self) -> Option<RunId> {
        self.selected
    }

    /// Selects a run.
    pub fn select(&mut self, id: RunId, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            cx.notify();
        }
    }

    /// The tree's groups.
    pub fn groups(&self, cx: &App) -> Vec<ServiceGroup> {
        self.controller
            .upgrade()
            .map(|controller| service_groups(controller.read(cx)))
            .unwrap_or_default()
    }

    /// Stops the selected run (`Stop`).
    pub fn stop_selected(&mut self, cx: &mut Context<Self>) {
        if let (Some(id), Some(controller)) = (self.selected, self.controller.upgrade()) {
            controller.update(cx, |controller, cx| controller.stop(id, cx));
        }
    }

    /// Reruns the selected run (`Rerun`).
    pub fn rerun_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(id), Some(controller)) = (self.selected, self.controller.upgrade()) {
            controller.update(cx, |controller, cx| controller.rerun(id, window, cx));
        }
    }

    /// The selected run's configuration name.
    fn selected_name(&self, cx: &App) -> Option<String> {
        let id = self.selected?;
        let controller = self.controller.upgrade()?;
        controller
            .read(cx)
            .runs()
            .find(|(run, _, _)| *run == id)
            .map(|(_, config, _)| config.name.clone())
    }

    /// Runs the selected run's configuration, else the selected one.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(controller) = self.controller.upgrade() else {
            return;
        };
        match self.selected_name(cx) {
            Some(name) => {
                controller.update(cx, |controller, cx| {
                    controller.run_named(&name, window, cx);
                });
            }
            None => window.dispatch_action(actions::RunAction::new("Run").boxed_clone(), cx),
        }
    }

    /// Debugs the selected run's configuration, else the selected one.
    fn debug(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(controller) = self.controller.upgrade() else {
            return;
        };
        match self.selected_name(cx) {
            Some(name) => {
                controller.update(cx, |controller, cx| {
                    controller.debug_named(&name, cx);
                });
            }
            None => window.dispatch_action(actions::RunAction::new("Debug").boxed_clone(), cx),
        }
    }

    fn toolbar(&self, children: Vec<AnyElement>, cx: &App) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let insets = tokens.horizontal_toolbar_insets();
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
            .children(children)
            .into_any_element()
    }

    fn slot(button: ActionButton, cx: &App) -> AnyElement {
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

    /// The tree toolbar: `ServiceViewTreeToolbar` (Add Service, View
    /// Options, Open in New Tab), then the tree's Expand All and Collapse
    /// All.
    fn render_tree_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let children = vec![
            Self::slot(
                ActionButton::new("services-add", icons::general::ADD)
                    .tooltip("Add Service")
                    .action("editRunConfigurations"),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-view-options", icons::general::SHOW)
                    .tooltip("View Options"),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-open-in-new-tab", icons::general::OPEN_NEW_TAB)
                    .tooltip("Open in New Tab"),
                cx,
            ),
            crate::view::toolbar_separator(cx),
            Self::slot(
                ActionButton::new("services-expand-all", icons::general::EXPAND_ALL)
                    .tooltip("Expand All")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.collapsed.clear();
                        cx.notify();
                    })),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-collapse-all", icons::general::COLLAPSE_ALL)
                    .tooltip("Collapse All")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let groups = this.groups(cx);
                        this.collapsed = groups.iter().map(ServiceGroup::type_name).collect();
                        cx.notify();
                    })),
                cx,
            ),
        ];
        self.toolbar(children, cx)
    }

    /// The service toolbar of the selected run (`ServiceViewItemToolbar`
    /// with the Run Dashboard's actions).
    fn render_service_toolbar(&self, running: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_selection = self.selected.is_some();
        let children = vec![
            Self::slot(
                ActionButton::new("services-run", icons::run::RUN)
                    .tooltip("Run")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.run(window, cx))),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-debug", icons::run::DEBUG)
                    .tooltip("Debug")
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.debug(window, cx)),
                    ),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-stop", icons::run::STOP)
                    .tooltip("Stop")
                    .disabled(!running)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.stop_selected(cx))),
                cx,
            ),
            Self::slot(
                ActionButton::new("services-rerun", icons::run::RERUN)
                    .tooltip("Rerun")
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.rerun_selected(window, cx)
                    })),
                cx,
            ),
        ];
        self.toolbar(children, cx)
    }

    fn render_tree(
        &self,
        groups: &[ServiceGroup],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self.focus.contains_focused(window, cx);
        let insets = cx.ij_tokens().tree().content_insets();
        let mut rows: Vec<AnyElement> = Vec::new();
        for group in groups {
            let type_name = group.type_name;
            let expanded = !self.collapsed.contains(type_name);
            rows.push(
                div()
                    .id(SharedString::from(format!("services-type-{type_name}")))
                    .test_support()
                    .role(Role::TreeItem)
                    .aria_label(type_name)
                    .aria_expanded(expanded)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.collapsed.remove(type_name) {
                            this.collapsed.insert(type_name);
                        }
                        cx.notify();
                    }))
                    .child(
                        TreeRow::new("row", type_name)
                            .depth(0)
                            .expandable(true)
                            .expanded(expanded)
                            .focused(focused)
                            .icon(type_icon(type_name)),
                    )
                    .into_any_element(),
            );
            if !expanded {
                continue;
            }
            for run in &group.runs {
                let id = run.id;
                rows.push(
                    div()
                        .id(SharedString::from(format!("services-run-{id:?}")))
                        .test_support()
                        .role(Role::TreeItem)
                        .aria_label(run.name.clone())
                        .aria_selected(self.selected == Some(id))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select(id, cx);
                            window.focus(&this.focus, cx);
                        }))
                        .child(
                            TreeRow::new("row", run.name.clone())
                                .depth(1)
                                .selected(self.selected == Some(id))
                                .focused(focused)
                                .icon(run.icon),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .id("services-tree")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .pt(ij_px(insets.top, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .overflow_y_scrollbar()
            .children(rows)
            .into_any_element()
    }

    /// The details of the selected run: its toolbar and its console.
    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let controller = self.controller.upgrade();
        let selected = self.selected.and_then(|id| {
            let controller = controller.as_ref()?.read(cx);
            let console = controller.console(id)?.clone();
            let running = controller.status(id) == Some(&RunStatus::Running);
            Some((console, running))
        });
        let running = selected.as_ref().is_some_and(|(_, running)| *running);
        let toolbar = self.render_service_toolbar(running, cx);
        let body = match selected {
            Some((console, _)) => div()
                .id("services-console")
                .flex_1()
                .min_h_0()
                .child(console)
                .into_any_element(),
            None => empty_text("Select service to view details", None, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

/// `StatusText` centered in its panel, with an optional link line under it.
fn empty_text(
    text: &'static str,
    link: Option<(&'static str, &'static str)>,
    cx: &App,
) -> AnyElement {
    let tokens = cx.ij_tokens().text();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_color(tokens.info_foreground())
        .child(
            div()
                .id("services-empty-text")
                .test_support()
                .aria_label(text)
                .child(text),
        )
        .when_some(link, |this, (label, action)| {
            this.child(
                div()
                    .id("services-empty-link")
                    .test_support()
                    .aria_label(label)
                    .text_color(tokens.link_foreground())
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(actions::RunAction::new(action).boxed_clone(), cx);
                    })
                    .child(label),
            )
        })
        .into_any_element()
}

impl Render for ServicesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.groups(cx);
        let separator = cx.ij_tokens().separator().border_color();
        let content = if groups.is_empty() {
            empty_text(
                "No services configured.",
                Some(("Add service", "editRunConfigurations")),
                cx,
            )
        } else {
            div()
                .flex()
                .flex_row()
                .size_full()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(relative(TREE_PROPORTION))
                        .h_full()
                        .child(self.render_tree_toolbar(cx))
                        .child(self.render_tree(&groups, window, cx)),
                )
                // `OnePixelSplitter`.
                .child(div().flex_none().w(ij_px_f(1., cx)).h_full().bg(separator))
                .child(self.render_details(cx))
                .into_any_element()
        };
        div()
            .id("services")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.ij_tokens().tool_window().background())
            .child(content)
    }
}
