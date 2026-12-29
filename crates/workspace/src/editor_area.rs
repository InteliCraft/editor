//! The editor area skin: gpui-base's dock draws editor tab groups through
//! [`IjDockRenderer`] and [`IjTabGroupRenderer`], as IntelliJ editor tab
//! strips on Islands.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::ResizeHandleContext;
use gpui_kit::base::dock::{
    DockAreaRenderer, DragPanel, DropIndicator, PanelId, PanelView, TabGroupContext,
    TabGroupRenderer,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Div, Entity, IntoElement, Render, SharedString, Stateful,
    Window, div,
};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::{ActionButton, EditorTab, island_insets};

use crate::editor_item::EditorPanel;

/// The editor panel behind a dock panel handle, when it is one.
pub(crate) fn editor_panel(panel: &Arc<dyn PanelView>) -> Option<&Entity<EditorPanel>> {
    panel.as_any().downcast_ref::<Entity<EditorPanel>>()
}

/// The dock skin of the editor area: transparent frames, gaps between
/// groups instead of drawn dividers.
pub(crate) struct IjDockRenderer;

impl DockAreaRenderer for IjDockRenderer {
    fn frame(&self, _: &mut Window, _: &mut App) -> Stateful<Div> {
        div().id("editor-dock-area").size_full()
    }

    fn center_frame(&self, _: &mut Window, _: &mut App) -> Stateful<Div> {
        div().id("editor-dock-center").size_full()
    }

    fn render_split_handle(
        &self,
        _: &ResizeHandleContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<AnyElement> {
        // Islands separate editor splits by the frame gap; the divider is
        // only a hit area.
        Some(div().into_any_element())
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(IjTabGroupRenderer)
    }
}

/// One editor tab group: an island with an editor tab strip on top.
///
/// The group frame is padded by the island insets, as every island's
/// component is, so its edges line up with the tool window islands.
pub(crate) struct IjTabGroupRenderer;

impl TabGroupRenderer for IjTabGroupRenderer {
    fn frame(&self, group: &TabGroupContext, _: &mut Window, cx: &mut App) -> Stateful<Div> {
        let insets = island_insets(cx);
        div()
            .id(("editor-group", group.node().as_u64()))
            .pt(ij_px(insets.top, cx))
            .pl(ij_px(insets.left, cx))
            .pb(ij_px(insets.bottom, cx))
            .pr(ij_px(insets.right, cx))
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let tokens = cx.ij_tokens();
        let background = cx
            .ij_theme()
            .scheme()
            .default_background()
            .unwrap_or_else(|| tokens.editor().background());
        div()
            .id(("editor-group-content", group.node().as_u64()))
            .relative()
            .bg(background)
            .rounded_b(ij_radius(tokens.island().arc(), cx))
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        render_tab_strip(group, window, cx).into_any_element()
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        _: &TabGroupContext,
        _: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // The editor's component starts at `Island.Editor.insets` (2), one
        // pixel left of the island's edge, and `paintIslandBorder` paints
        // the frame over that column: the content begins a pixel early and
        // is cut off at the island.
        let outline = ij_px(cx.ij_tokens().island().border_line_width(), cx);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(-outline)
                    .child(panel),
            )
            .into_any_element()
    }

    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let to = indicator.to();
        Some(
            div()
                .absolute()
                .left(to.origin().x)
                .top(to.origin().y)
                .w(to.size().width)
                .h(to.size().height)
                .bg(cx.ij_tokens().editor().drop_area_background())
                .into_any_element(),
        )
    }
}

/// The tab strip of one group: `EditorTabs` in Islands (`IslandsTabPainter`),
/// with drag sources and drop targets on every tab.
fn render_tab_strip(
    group: &TabGroupContext,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let tokens = *cx.ij_tokens().editor_tabs();
    let islands = cx.ij_tokens().island().enabled();
    let drop_border = cx.ij_tokens().editor().drop_border_color();
    let drop_width = ij_px(cx.ij_tokens().component().focus_width(), cx);
    let node = group.node().as_u64();
    let displayed = group.active_panel().map(|panel| panel.panel_id(cx));
    let focused = group
        .active_panel()
        .is_some_and(|panel| panel.focus_handle(cx).contains_focused(window, cx));
    let draggable = group.is_draggable();
    let droppable = group.is_droppable();

    let mut tabs: Vec<AnyElement> = Vec::new();
    for (ix, panel) in group.panels().iter().enumerate() {
        if !panel.visible(cx) {
            continue;
        }
        let panel_id = panel.panel_id(cx);
        let Some(editor) = editor_panel(panel) else {
            continue;
        };
        let item = editor.read(cx).item().clone();
        let title = item.tab_title(cx);
        let selected = Some(panel_id) == displayed;
        let tab = EditorTab::new(("editor-tab", panel_id.as_u64()), title.clone())
            .selected(selected)
            .active(focused)
            .modified(item.is_modified(cx))
            .when_some(item.tab_title_color(cx), EditorTab::name_color)
            .when_some(item.tab_background(cx), EditorTab::file_color)
            .when_some(item.tab_icon(cx), EditorTab::icon)
            .on_click({
                let group = group.clone();
                move |_, window, cx| {
                    group.select_tab(ix, window, cx);
                    // Clicking a tab makes it the workspace's active tab and
                    // moves focus into it, even when it was displayed.
                    crate::workspace::with_workspace(window, cx, |workspace, window, cx| {
                        workspace.activate_tab(panel_id, window, cx);
                    });
                }
            })
            .when(group.is_panel_closable(panel_id, cx), |tab| {
                tab.on_close(move |_, window, cx| {
                    crate::workspace::with_workspace(window, cx, |workspace, window, cx| {
                        workspace.close_tab(panel_id, window, cx);
                    });
                })
            });
        let drag = draggable.then(|| group.drag_panel(ix, cx)).flatten();
        let slot = div()
            .id(("editor-tab-slot", panel_id.as_u64()))
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .when_some(drag, |this, drag| {
                this.on_drag(drag, move |drag, offset, _, cx| {
                    drag.set_drag_offset(offset);
                    let title = title.clone();
                    cx.new(|_| TabDragPreview { title })
                })
            })
            .when(droppable, |this| {
                this.drag_over::<DragPanel>(move |style, _, _, _| {
                    style.border_l(drop_width).border_color(drop_border)
                })
                .on_drop({
                    let group = group.clone();
                    move |drag: &DragPanel, window, cx| {
                        group.drop_panel(drag.clone(), Some(ix), true, window, cx);
                    }
                })
            })
            .child(tab);
        tabs.push(slot.into_any_element());
    }

    let tail_drop =
        div()
            .id(("editor-tabs-tail", node))
            .flex_1()
            .h_full()
            .when(droppable, |this| {
                let count = group.panels().len();
                let own = group.node();
                this.drag_over::<DragPanel>(move |style, _, _, _| {
                    style.border_l(drop_width).border_color(drop_border)
                })
                .on_drop({
                    let group = group.clone();
                    move |drag: &DragPanel, window, cx| {
                        let ix = (drag.source() == own).then(|| count.saturating_sub(1));
                        group.drop_panel(drag.clone(), ix, true, window, cx);
                    }
                })
            });

    div()
        .id(("editor-tab-strip", node))
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .flex_none()
        .h(ij_px(
            tokens.height() + tokens.under_tabs_border_width(),
            cx,
        ))
        .bg(tokens.background())
        .when(islands, |this| {
            this.rounded_t(ij_radius(cx.ij_tokens().island().arc(), cx))
        })
        .border_b_1()
        .border_color(tokens.under_tabs_border_color())
        .child(
            div()
                .id(("editor-tab-scroll", node))
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scroll()
                .when(islands, |this| {
                    // The editor's content starts at `Island.Editor.insets`
                    // (2), one pixel left of the island's edge, so the first
                    // tab is that much closer to it.
                    let outline = cx.ij_tokens().island().border_line_width();
                    this.pl(ij_px(tokens.first_tab_offset() - outline, cx))
                })
                .children(tabs)
                .child(tail_drop),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pr(ij_px(tokens.shape_horizontal_offset(), cx))
                .child(
                    ActionButton::new(("editor-tabs-more", node), icons::general::MORE_VERTICAL)
                        .tooltip("Show Hidden Tabs"),
                ),
        )
}

/// The drag image of a tab: the tab, unselected.
struct TabDragPreview {
    title: SharedString,
}

impl Render for TabDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        EditorTab::new("editor-tab-drag", self.title.clone()).hovered(true)
    }
}

/// The id of the panel a dock panel handle stands for.
pub(crate) fn panel_id_of(panel: &Entity<EditorPanel>) -> PanelId {
    PanelId::from(panel.entity_id())
}
