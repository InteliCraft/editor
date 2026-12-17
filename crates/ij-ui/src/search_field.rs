//! [`SearchField`]: IntelliJ's search text field.

use gpui_kit::IntoElement;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Window, div};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};

use crate::style::ui_font_size;

/// A search field: a gpui-kit `Input` drawn as an IntelliJ text field with a
/// magnifier before the text and a clear button after it while there is
/// text (`SearchTextField`).
///
/// The owner keeps the `Entity<InputState>`, sets its placeholder, and
/// subscribes to its events:
///
/// ```no_run
/// # use gpui_kit::{Context, Entity, Window, AppContext as _};
/// # use gpui_kit::component::input::InputState;
/// # fn build(window: &mut Window, cx: &mut gpui_kit::App) -> Entity<InputState> {
/// let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
/// # query }
/// // in render: ij_ui::SearchField::new(&self.query)
/// ```
#[derive(IntoElement)]
pub struct SearchField {
    state: Entity<InputState>,
}

impl SearchField {
    /// A field editing `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
        }
    }
}

impl RenderOnce for SearchField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let component = *cx.ij_tokens().component();
        let margin = component.text_field_margin();
        let has_text = !self.state.read(cx).value().is_empty();
        let state = self.state.clone();
        let clear = has_text.then(|| {
            div()
                .id("clear")
                .group("search-field-clear")
                .relative()
                .flex_none()
                .on_click(move |_, window, cx| {
                    state.update(cx, |state, cx| {
                        state.clean(window, cx);
                        state.focus(window, cx);
                    });
                })
                .child(IjIcon::new(icons::general::CLOSE_SMALL))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .invisible()
                        .group_hover("search-field-clear", |style| style.visible())
                        .child(IjIcon::new(icons::general::CLOSE_SMALL_HOVERED)),
                )
        });
        Input::new(&self.state)
            .prefix(IjIcon::new(icons::general::SEARCH))
            .when_some(clear, |input, clear| input.suffix(clear))
            .h(ij_px(component.text_field_minimum_size().height, cx))
            // The visible box starts inside the focus ring, so the text
            // margin is all the padding it needs.
            .pl(ij_px(margin.right, cx))
            .pr(ij_px(margin.right, cx))
            .gap(ij_px(component.text_field_icon_gap() * 2, cx))
            .bg(component.text_field_background())
            .border_color(component.border_color())
            .rounded(ij_radius(component.arc(), cx))
            .text_size(ui_font_size(0, cx))
    }
}
