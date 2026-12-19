//! [`JbPopup`], [`PopupList`] and [`PopupListRow`].

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, SharedString, StyleRefinement, Window, div,
};
use ij_assets::{IconKey, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};

use crate::style::{padding, ui_font_size, under_caller_style};

/// The surface of an IntelliJ popup: `Popup.background`, a
/// `Popup.borderColor` outline, `PopupMenu.borderCornerRadius` corners, a
/// drop shadow, and an optional header.
///
/// Use it as the content of a gpui-kit `Popover` or any overlay:
///
/// ```no_run
/// use gpui_kit::ParentElement as _;
/// use ij_ui::{JbPopup, PopupList, PopupListRow};
///
/// let popup = JbPopup::new()
///     .title("Recent Files")
///     .child(PopupList::new().child(PopupListRow::new("main", "main.rs").selected(true)));
/// ```
#[derive(IntoElement)]
pub struct JbPopup {
    title: Option<SharedString>,
    active: bool,
    base: Div,
}

impl JbPopup {
    /// An empty popup.
    pub fn new() -> Self {
        Self {
            title: None,
            active: true,
            base: div(),
        }
    }

    /// Shows a header with `title`.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Whether the popup has focus; an inactive popup uses the inactive
    /// border and header colors. Default `true`.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }
}

impl Default for JbPopup {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for JbPopup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for JbPopup {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for JbPopup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().popup();
        let (border, header_bg, header_fg) = if self.active {
            (
                tokens.border_color(),
                tokens.header_background(),
                tokens.header_foreground(),
            )
        } else {
            (
                tokens.inactive_border_color(),
                tokens.header_inactive_background(),
                tokens.header_inactive_foreground(),
            )
        };
        let radius = ij_px(tokens.corner_radius(), cx);
        let header = self.title.map(|title| {
            padding(div(), tokens.header_insets(), cx)
                .flex()
                .flex_row()
                .items_center()
                .flex_none()
                .bg(header_bg)
                .text_color(header_fg)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
        });
        // Caller styles (size, position) belong to the frame, children to the
        // body.
        let mut body = self.base;
        let mut frame = div();
        *frame.style() = std::mem::take(body.style());
        under_caller_style(frame, |frame| {
            frame
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(tokens.background())
                .border(ij_px_f(tokens.border_width(), cx))
                .border_color(border)
                .rounded(radius)
                .shadow_lg()
                .text_size(ui_font_size(0, cx))
                .text_color(cx.ij_tokens().list().foreground())
        })
        .children(header)
        .child(body.flex().flex_col())
    }
}

/// The rows of a popup list, padded by `Popup.Body.topInsetNoHeader` and
/// `Popup.Body.bottomInsetNoAd`.
#[derive(IntoElement)]
pub struct PopupList {
    base: Div,
}

impl PopupList {
    /// An empty list.
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl Default for PopupList {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for PopupList {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for PopupList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().popup();
        self.base
            .flex()
            .flex_col()
            .pt(ij_px(tokens.body_top_inset(), cx))
            .pb(ij_px(tokens.body_bottom_inset(), cx))
    }
}

/// A row of a popup list: the selection is a rounded shape inset from the
/// popup edges by `Popup.Selection.leftRightInset`, with
/// `Popup.Selection.innerInsets` inside it and `ActionsList.icon.gap`
/// between icon and text. An optional shortcut sits on the right.
#[derive(IntoElement)]
pub struct PopupListRow {
    id: ElementId,
    text: SharedString,
    icon: Option<IconKey>,
    /// An icon's room without the icon, lining the text up with rows that
    /// have one (`EmptyIcon` of the list's largest icon).
    icon_space: Option<IconKey>,
    shortcut: Option<SharedString>,
    selected: bool,
    disabled: bool,
}

impl PopupListRow {
    /// A row showing `text`.
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            icon: None,
            icon_space: None,
            shortcut: None,
            selected: false,
            disabled: false,
        }
    }

    /// Room for an icon the size of `like` before the text, left empty.
    pub fn icon_space(mut self, like: IconKey) -> Self {
        self.icon_space = Some(like);
        self
    }

    /// An icon before the text.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A shortcut shown at the end of the row.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Marks the row selected.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Shows the row disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for PopupListRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().popup();
        let list = *cx.ij_tokens().list();
        let text = cx.ij_tokens().text();
        let inner = tokens.selection_inner_insets();
        let foreground = if self.disabled {
            text.disabled_foreground()
        } else if self.selected {
            list.selection_foreground()
        } else {
            list.foreground()
        };
        let shortcut_color = if self.selected {
            list.selection_foreground()
        } else {
            text.info_foreground()
        };
        div().px(ij_px(tokens.selection_inset(), cx)).child(
            div()
                .id(self.id)
                .flex()
                .flex_row()
                .items_center()
                .h(ij_px(list.row_height(), cx))
                .pl(ij_px(inner.left, cx))
                .pr(ij_px(inner.right, cx))
                .gap(ij_px(tokens.icon_gap(), cx))
                .rounded(ij_radius(tokens.selection_arc(), cx))
                .whitespace_nowrap()
                .text_color(foreground)
                .when(self.selected, |this| this.bg(list.selection_background()))
                .when_some(self.icon, |this, icon| this.child(IjIcon::new(icon)))
                .when(self.icon.is_none(), |this| {
                    this.when_some(self.icon_space, |this, like| {
                        this.child(div().invisible().child(IjIcon::new(like)))
                    })
                })
                .child(div().flex_1().min_w_0().overflow_hidden().child(self.text))
                .when_some(self.shortcut, |this, shortcut| {
                    this.child(div().flex_none().text_color(shortcut_color).child(shortcut))
                }),
        )
    }
}
