//! [`LinkLabel`]: a clickable text link (`ActionLink`).

use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, ElementId, Hsla, Role, SharedString, TestSupportExt as _, Window, div,
};
use ij_theme::ActiveIjTheme as _;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A text link in `Link.activeForeground`, underlined only while hovered
/// (`ActionLink`, `LinkLabel`), such as the Notifications tool window's
/// "Clear all" and a notification's actions.
///
/// ```no_run
/// use ij_ui::LinkLabel;
///
/// let link = LinkLabel::new("clear-all", "Clear all").on_click(|_, _, _| {});
/// ```
#[derive(IntoElement)]
pub struct LinkLabel {
    id: ElementId,
    label: SharedString,
    color: Option<Hsla>,
    external: bool,
    on_click: Option<ClickHandler>,
}

impl LinkLabel {
    /// A link showing `label`.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            color: None,
            external: false,
            on_click: None,
        }
    }

    /// Ends the link with the external link arrow, for a link that opens a
    /// browser (`ActionLink.setExternalLinkIcon`:
    /// `AllIcons.Ide.External_link_arrow`).
    pub fn external(mut self, external: bool) -> Self {
        self.external = external;
        self
    }

    /// Overrides the link color, as a balloon's links take the balloon's.
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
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

impl RenderOnce for LinkLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = *cx.ij_tokens().text();
        let color = self.color.unwrap_or_else(|| text.link_foreground().into());
        let hover = self
            .color
            .unwrap_or_else(|| text.link_hover_foreground().into());
        let on_click = self.on_click;
        div()
            .id(self.id)
            .test_support()
            .role(Role::Link)
            .aria_label(self.label.clone())
            .flex_none()
            .cursor_pointer()
            .whitespace_nowrap()
            .flex()
            .flex_row()
            .items_center()
            .text_color(color)
            .hover(move |style| style.text_color(hover).underline())
            .child(self.label)
            .when(self.external, |this| {
                this.child(ij_assets::IjIcon::new(ij_assets::icons::ide::EXTERNAL_LINK))
            })
            .when_some(on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}
