//! [`EditorTab`] and [`EditorTabStrip`].

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Hsla, ScrollHandle, SharedString, Window, div,
};
use gpui_kit::{IntoElement, Role, TestSupportExt as _};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_radius};

use crate::style::{label_baseline_padding, ui_font_size};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One editor tab.
///
/// In the Islands themes a tab is a rounded shape (`IslandsTabPainter`): the
/// selected tab is filled and outlined, a hovered tab is filled, and the
/// others are bare. Themes without islands draw the selected tab with an
/// underline instead. The close button shows on the selected and the hovered
/// tab; a pinned tab shows a pin in its place.
///
/// ```no_run
/// use ij_assets::icons;
/// use ij_ui::EditorTab;
///
/// let tab = EditorTab::new("tab-main", "main.rs").icon(icons::file_types::TEXT).selected(true);
/// ```
#[derive(IntoElement)]
pub struct EditorTab {
    id: ElementId,
    name: SharedString,
    icon: Option<IconKey>,
    name_color: Option<Hsla>,
    file_color: Option<Hsla>,
    selected: bool,
    active: bool,
    hovered: bool,
    modified: bool,
    pinned: bool,
    content_tab: bool,
    icon_alpha: Option<f32>,
    on_click: Option<ClickHandler>,
    on_close: Option<ClickHandler>,
}

impl EditorTab {
    /// A tab for the file called `name`.
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            icon: None,
            name_color: None,
            file_color: None,
            selected: false,
            active: true,
            hovered: false,
            modified: false,
            pinned: false,
            content_tab: false,
            icon_alpha: None,
            on_click: None,
            on_close: None,
        }
    }

    /// Draws a tool window's content tab (`ContentTabLabel`), which the
    /// Islands themes paint as an editor tab: its close button shows on
    /// every tab, after a wider gap
    /// (`tool_window().header_tab_close_gap()`).
    pub fn content_tab(mut self, content_tab: bool) -> Self {
        self.content_tab = content_tab;
        self
    }

    /// Draws the icon at `alpha`, as a content tab draws the icon of a
    /// finished run (`IconLoader.getTransparentIcon`).
    pub fn icon_alpha(mut self, alpha: f32) -> Self {
        self.icon_alpha = Some(alpha);
        self
    }

    /// The file type icon.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Colors the name, as IntelliJ does with a file's VCS status color.
    /// The file color of the file's scope (Settings › File Colors), drawn
    /// behind the tab (`EditorTabColorProvider`).
    pub fn file_color(mut self, color: impl Into<Hsla>) -> Self {
        self.file_color = Some(color.into());
        self
    }

    pub fn name_color(mut self, color: impl Into<Hsla>) -> Self {
        self.name_color = Some(color.into());
        self
    }

    /// Marks the tab as the selected one of its strip.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the strip's editor has focus. A selected tab of an unfocused
    /// editor uses the inactive colors. Default `true`.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Pins the hover look.
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// Marks unsaved changes with an asterisk before the name, as the
    /// "Mark modified (*)" editor tab option does.
    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    /// Shows a pin instead of the close button.
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    /// Runs `handler` when the tab is clicked.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Runs `handler` when the close (or pin) button is clicked.
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for EditorTab {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().editor_tabs();
        let islands = cx.ij_tokens().island().enabled();
        let foreground = cx.ij_tokens().text().foreground();
        let group: SharedString = format!("editor-tab-{}", self.id).into();
        let close_group: SharedString = format!("editor-tab-close-{}", self.id).into();

        // `IslandsTabPainter.getColors`.
        let (fill, outline) = match (self.selected, self.active, self.hovered) {
            (true, true, _) => (tokens.selected_background(), tokens.selected_border_color()),
            (true, false, true) => (
                tokens.hover_background(),
                tokens.selected_inactive_border_color(),
            ),
            (true, false, false) => (
                tokens.selected_inactive_background(),
                tokens.selected_inactive_border_color(),
            ),
            (false, _, true) => (tokens.hover_background(), IjColor::TRANSPARENT),
            (false, _, false) => (IjColor::TRANSPARENT, IjColor::TRANSPARENT),
        };
        let (fill, outline) = if islands {
            (fill, outline)
        } else {
            (IjColor::TRANSPARENT, IjColor::TRANSPARENT)
        };
        let name_color = self.name_color.unwrap_or_else(|| {
            if self.selected {
                tokens.selected_foreground().into()
            } else {
                foreground.into()
            }
        });

        let offset = if islands {
            tokens.shape_horizontal_offset()
        } else {
            0
        };
        let insets = tokens.tab_insets();
        let content = tokens.content_insets();
        let show_close = self.selected || self.hovered || self.content_tab;
        let close_gap = if self.content_tab {
            cx.ij_tokens().tool_window().header_tab_close_gap()
        } else {
            tokens.close_button_gap()
        };
        let trailing_icon = if self.pinned {
            icons::general::PIN
        } else {
            icons::general::CLOSE_SMALL
        };
        let on_close = self.on_close;

        let close = div()
            .id("close")
            .test_support()
            .role(Role::Button)
            .group(close_group.clone())
            .relative()
            .flex_none()
            .when(!show_close && !self.pinned, |this| {
                this.invisible()
                    .group_hover(group.clone(), |style| style.visible())
            })
            .when_some(on_close, |this, handler| {
                this.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx);
                })
            })
            .child(IjIcon::new(trailing_icon))
            .when(!self.pinned, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .invisible()
                        .group_hover(close_group, |style| style.visible())
                        .child(IjIcon::new(icons::general::CLOSE_SMALL_HOVERED)),
                )
            });

        let hover = tokens.hover_background();
        let file_color = self.file_color;
        let shape = div()
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(tokens.shape_height(), cx))
            // The outline is drawn inside the shape, so the 1px border is
            // part of the insets.
            .pl(ij_px(insets.left + content.left - offset - 1, cx))
            .pr(ij_px(tokens.close_button_gap() - 1, cx))
            .rounded(ij_radius(tokens.shape_arc(), cx))
            .bg(fill)
            .when_some(
                file_color.filter(|_| fill == IjColor::TRANSPARENT),
                |this, color| this.bg(color),
            )
            .border_1()
            .border_color(outline)
            .when(islands && !self.selected && !self.hovered, |this| {
                this.group_hover(group.clone(), |style| style.bg(hover))
            })
            .when_some(self.icon, |this, icon| {
                this.child(
                    div()
                        .when(!self.selected, |this| {
                            this.opacity(tokens.unselected_alpha())
                        })
                        .when_some(self.icon_alpha, |this, alpha| this.opacity(alpha))
                        .child(IjIcon::new(icon)),
                )
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .when(self.icon.is_some(), |this| {
                        this.ml(ij_px(tokens.icon_text_gap(), cx))
                    })
                    .mr(ij_px(close_gap, cx))
                    .pt(label_baseline_padding(tokens.height(), cx))
                    .text_color(name_color)
                    .child(if self.modified {
                        SharedString::from(format!("*{}", self.name))
                    } else {
                        self.name.clone()
                    }),
            )
            .child(close);

        div()
            .id(self.id)
            .test_support()
            .role(Role::Tab)
            .aria_label(self.name.clone())
            .aria_selected(self.selected)
            .group(group)
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.height(), cx))
            .px(ij_px(offset, cx))
            .text_size(ui_font_size(tokens.font_size_offset(), cx))
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(shape)
            .when(!islands && self.selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(ij_px(tokens.underline_height(), cx))
                        .rounded_t(ij_radius(tokens.underline_arc(), cx))
                        .bg(if self.active {
                            tokens.underline_color()
                        } else {
                            tokens.inactive_underline_color()
                        }),
                )
            })
    }
}

/// A horizontal strip of [`EditorTab`]s that scrolls when they overflow,
/// with an optional trailing toolbar that stays in place.
#[derive(IntoElement)]
pub struct EditorTabStrip {
    id: ElementId,
    tabs: Vec<AnyElement>,
    trailing: Vec<AnyElement>,
    scroll_handle: Option<ScrollHandle>,
}

impl EditorTabStrip {
    /// An empty strip.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            trailing: Vec::new(),
            scroll_handle: None,
        }
    }

    /// Adds a tab.
    pub fn tab(mut self, tab: EditorTab) -> Self {
        self.tabs.push(tab.into_any_element());
        self
    }

    /// Adds tabs.
    pub fn tabs(mut self, tabs: impl IntoIterator<Item = EditorTab>) -> Self {
        self.tabs
            .extend(tabs.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// Adds an element, such as an `ActionButton`, after the scrolling
    /// tabs.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    /// Tracks the horizontal scroll position with `handle`, so the owner
    /// can scroll a tab into view.
    pub fn scroll_handle(mut self, handle: &ScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }
}

impl RenderOnce for EditorTabStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().editor_tabs();
        let islands = cx.ij_tokens().island().enabled();
        let scroll_id = ElementId::from(SharedString::from(format!("{}-tabs", self.id)));
        div()
            .id(self.id)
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
            // The strip is the top of the editor island: keep its corners.
            .when(islands, |this| {
                this.rounded_t(ij_radius(cx.ij_tokens().island().arc(), cx))
            })
            .border_b_1()
            .border_color(tokens.under_tabs_border_color())
            .child(
                div()
                    .id(scroll_id)
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .when_some(self.scroll_handle, |this, handle| {
                        this.track_scroll(&handle)
                    })
                    .when(islands, |this| {
                        this.pl(ij_px(tokens.first_tab_offset(), cx))
                    })
                    .children(self.tabs),
            )
            .children(self.trailing)
    }
}
