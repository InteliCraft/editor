//! [`ToolWindowHeader`]: the title row of a tool window.

use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::base::Selectable;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, FontWeight, SharedString, Window, div,
};
use gpui_kit::{Role, TestSupportExt as _};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};

use crate::action_button::ActionButton;
use crate::menu::{MenuBuilder, menu_popover};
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
    on_close: Option<ClickHandler>,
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
            on_close: None,
        }
    }

    /// Shows a close button after the label, as closable content tabs do
    /// (`ContentTabLabel` with `TabbedContent` close), which runs `handler`.
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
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
    /// The Islands theme's tool window tab (`IslandsUICustomization`'s
    /// `toolWindowTabPainter`): a pill inset from the tab's bounds, filled
    /// and outlined when selected, filled when hovered.
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let insets = cx.ij_tokens().tool_window().header_tab_insets();
        let pill = *cx.ij_tokens().editor_tabs();
        let offset = pill.shape_horizontal_offset();
        let (selected_fill, selected_border) = if self.active {
            (pill.selected_background(), pill.selected_border_color())
        } else if self.hovered {
            (
                pill.hover_background(),
                pill.selected_inactive_border_color(),
            )
        } else {
            (
                pill.selected_inactive_background(),
                pill.selected_inactive_border_color(),
            )
        };
        let hover = pill.hover_background();
        div()
            .id(self.id)
            .h_full()
            .flex()
            .items_center()
            .flex_none()
            .px(ij_px(offset, cx))
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(ij_px(pill.shape_height(), cx))
                    .pl(ij_px(insets.left - offset, cx))
                    .pr(ij_px(insets.right - offset, cx))
                    .rounded(ij_radius(pill.shape_arc(), cx))
                    .border(ij_px_f(1., cx))
                    .border_color(IjColor::TRANSPARENT)
                    .when(self.selected, |this| {
                        this.bg(selected_fill).border_color(selected_border)
                    })
                    .when(!self.selected && self.hovered, |this| this.bg(hover))
                    .when(!self.selected, |this| this.hover(|style| style.bg(hover)))
                    .gap(ij_px(cx.ij_tokens().run().tab_gap(), cx))
                    .child(self.label)
                    .when_some(self.on_close, |this, handler| {
                        this.child(
                            div()
                                .id("close")
                                .flex_none()
                                .on_click(move |event, window, cx| {
                                    cx.stop_propagation();
                                    handler(event, window, cx);
                                })
                                .child(IjIcon::new(icons::general::CLOSE_SMALL)),
                        )
                    }),
            )
    }
}

/// The header's title and its dropdown chevron: the trigger of the title
/// menu.
#[derive(IntoElement)]
struct HeaderTitle {
    title: SharedString,
    dropdown: bool,
    open: bool,
    on_click: Option<ClickHandler>,
}

impl Selectable for HeaderTitle {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for HeaderTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let clickable = self.dropdown || self.on_click.is_some();
        div()
            .id("tool-window-title")
            .test_support()
            .when(clickable, |this| this.role(Role::Button))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .when(clickable, |this| this.cursor_pointer())
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(self.title)
            .when(self.dropdown, |this| {
                this.child(IjIcon::new(icons::general::CHEVRON_DOWN))
            })
    }
}

/// The hover group of a tool window. Put it on the element that bounds the
/// whole tool window (`.group(TOOL_WINDOW_GROUP)`): the header's toolbar
/// shows while the pointer is anywhere over it.
pub const TOOL_WINDOW_GROUP: &str = "ij-tool-window";

/// An entry of the header's right toolbar.
enum HeaderAction {
    Element(AnyElement),
    Options(MenuBuilder),
}

/// The header of a tool window (`ToolWindowHeader`): a bold title, an
/// optional title dropdown chevron, optional content tabs, and a row of
/// [`ActionButton`](crate::ActionButton)s on the right.
///
/// The New UI shows the toolbar only while the tool window is in use
/// (`InternalDecoratorImpl.updateActiveAndHoverState`): when it is
/// [`active`](Self::active), or while the pointer is over the tool window's
/// [`TOOL_WINDOW_GROUP`].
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
    actions: Vec<HeaderAction>,
    on_title_click: Option<ClickHandler>,
    title_menu: Option<MenuBuilder>,
    always_show_actions: bool,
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
            on_title_click: None,
            title_menu: None,
            always_show_actions: false,
        }
    }

    /// Shows the right toolbar also while the tool window is not in use,
    /// as IntelliJ does with `ide.always.show.tool.window.header.icons`
    /// (`InternalDecoratorImpl.showsHeaderIconsAlways`).
    pub fn always_show_actions(mut self, always: bool) -> Self {
        self.always_show_actions = always;
        self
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
        self.actions
            .push(HeaderAction::Element(action.into_any_element()));
        self
    }

    /// Runs `handler` when the title (or its chevron) is clicked.
    pub fn on_title_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_title_click = Some(Rc::new(handler));
        self
    }

    /// Opens a popup menu under the title on click, as the Project tool
    /// window's title switches between views. It is built each time it
    /// opens, and implies [`Self::title_dropdown`].
    pub fn title_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.title_dropdown = true;
        self.title_menu = Some(Rc::new(builder));
        self
    }

    /// Adds the Options button (⋮, id `tool-window-options`) to the right
    /// toolbar at this position. It opens a popup menu built by `builder`
    /// each time, and looks pressed while the menu is open.
    pub fn options_menu(
        mut self,
        builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.actions.push(HeaderAction::Options(Rc::new(builder)));
        self
    }
}

impl RenderOnce for ToolWindowHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
        let show_actions = active || self.always_show_actions;
        let islands = cx.ij_tokens().island().enabled();
        let island_radius = ij_radius(cx.ij_tokens().island().arc(), cx);
        let title = HeaderTitle {
            title: self.title,
            dropdown: self.title_dropdown,
            open: false,
            on_click: self.on_title_click,
        };
        let title = match self.title_menu {
            Some(builder) => menu_popover(
                "tool-window-title".into(),
                Anchor::TopLeft,
                title,
                builder,
                window,
                cx,
            )
            .into_any_element(),
            None => title.into_any_element(),
        };
        let actions: Vec<AnyElement> = self
            .actions
            .into_iter()
            .map(|action| match action {
                HeaderAction::Element(element) => element,
                HeaderAction::Options(builder) => {
                    ActionButton::new("tool-window-options", icons::general::MORE_VERTICAL)
                        .tooltip("Options")
                        .popup_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                            builder(menu, window, cx)
                        })
                        .into_any_element()
                }
            })
            .collect();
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
                    .child(title),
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
                    .when(!show_actions, |this| {
                        this.invisible()
                            .group_hover(TOOL_WINDOW_GROUP, |style| style.visible())
                    })
                    .children(actions),
            )
    }
}
