//! [`ToolWindowHeader`]: the title row of a tool window.

use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, ElementId, FontWeight, SharedString, Window, div};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::style::ui_font_size;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A content tab in a [`ToolWindowHeader`], such as the run configurations
/// of the Run tool window.
#[derive(IntoElement)]
pub struct HeaderTab {
    id: ElementId,
    label: SharedString,
    selected: bool,
    hovered: bool,
    active: bool,
    on_click: Option<ClickHandler>,
}

impl HeaderTab {
    /// A tab labelled `label`.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            hovered: false,
            active: true,
            on_click: None,
        }
    }

    /// Marks the tab as the selected content.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Pins the hover look.
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// Runs `handler` on click.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for HeaderTab {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().tool_window();
        let insets = tokens.header_tab_insets();
        let underline = if self.active {
            tokens.header_tab_underline_color()
        } else {
            tokens.header_tab_inactive_underline_color()
        };
        let hover = tokens.header_tab_hover_background();
        div()
            .id(self.id)
            .relative()
            .h_full()
            .flex()
            .items_center()
            .flex_none()
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .when(self.hovered && !self.selected, |this| this.bg(hover))
            .when(!self.selected, |this| this.hover(|style| style.bg(hover)))
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(self.label)
            .when(self.selected, |this| {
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
    }
}

/// The header of a tool window (`ToolWindowHeader`): a bold title, an
/// optional title dropdown chevron, optional content tabs, and a row of
/// [`ActionButton`](crate::ActionButton)s on the right.
///
/// ```no_run
/// use ij_assets::icons;
/// use ij_ui::{ActionButton, ToolWindowHeader};
///
/// let header = ToolWindowHeader::new("project-header", "Project")
///     .title_dropdown(true)
///     .action(ActionButton::new("project-options", icons::general::MORE_VERTICAL).tooltip("Options"))
///     .action(ActionButton::new("project-hide", icons::general::HIDE).tooltip("Hide"));
/// ```
#[derive(IntoElement)]
pub struct ToolWindowHeader {
    id: ElementId,
    title: SharedString,
    title_dropdown: bool,
    active: bool,
    tabs: Vec<HeaderTab>,
    actions: Vec<AnyElement>,
}

impl ToolWindowHeader {
    /// A header titled `title`.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            title_dropdown: false,
            active: false,
            tabs: Vec::new(),
            actions: Vec::new(),
        }
    }

    /// Shows a chevron after the title, as when the title switches views.
    pub fn title_dropdown(mut self, dropdown: bool) -> Self {
        self.title_dropdown = dropdown;
        self
    }

    /// Whether the tool window has focus: the header uses the active
    /// background and tab underline.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Adds a content tab after the title.
    pub fn tab(mut self, tab: HeaderTab) -> Self {
        self.tabs.push(tab);
        self
    }

    /// Adds an element, normally an `ActionButton`, to the right toolbar.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for ToolWindowHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().tool_window();
        let foreground = cx.ij_tokens().text().foreground();
        let label = tokens.header_label_insets();
        let toolbar = tokens.header_toolbar_insets();
        let background = if self.active {
            tokens.header_background()
        } else {
            tokens.header_inactive_background()
        };
        let active = self.active;
        let islands = cx.ij_tokens().island().enabled();
        let island_radius = ij_radius(cx.ij_tokens().island().arc(), cx);
        div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.header_height(), cx))
            .bg(background)
            // The header is the top of its island: keep the island's corners.
            .when(islands, |this| this.rounded_t(island_radius))
            .text_color(foreground)
            .text_size(ui_font_size(tokens.header_font_size_offset(), cx))
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .pl(ij_px(label.left, cx))
                    .pr(ij_px(
                        if self.tabs.is_empty() { label.right } else { 0 },
                        cx,
                    ))
                    // The New UI draws the tool window title in bold; with
                    // Inter that is the semibold face.
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title)
                    .when(self.title_dropdown, |this| {
                        this.child(IjIcon::new(icons::general::CHEVRON_DOWN))
                    }),
            )
            .when(!self.tabs.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_row()
                        .h_full()
                        .min_w_0()
                        .overflow_hidden()
                        .children(
                            self.tabs
                                .into_iter()
                                .map(move |tab| HeaderTab { active, ..tab }),
                        ),
                )
            })
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .pl(ij_px(toolbar.left, cx))
                    .pr(ij_px(toolbar.right, cx))
                    .children(self.actions),
            )
    }
}
