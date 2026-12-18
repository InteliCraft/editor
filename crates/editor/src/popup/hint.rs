//! The editor's error hint (`HintManager.showErrorHint`): in the New UI a
//! status tooltip (`HintHint.Status.Error`) with the error icon, the text
//! on `Editor.ToolTip.errorBackground`.

use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div,
};
use ij_assets::{IjIcon, UI_FONT_FAMILY, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};

/// An error hint: "Cannot perform refactoring." and the reason, one line
/// each.
#[derive(IntoElement)]
pub(crate) struct ErrorHintView {
    text: SharedString,
}

impl ErrorHintView {
    pub(crate) fn new(text: SharedString) -> Self {
        Self { text }
    }
}

impl RenderOnce for ErrorHintView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().code_insight();
        let tooltip = *cx.ij_tokens().tooltip();
        let insets = tokens.hint_insets();
        let lines = self
            .text
            .split('\n')
            .map(|line| div().child(SharedString::from(line.to_owned())))
            .collect::<Vec<_>>();
        div().occlude().child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(ij_px(tokens.hint_icon_gap(), cx))
                .pt(ij_px(insets.top, cx))
                .pl(ij_px(insets.left, cx))
                .pb(ij_px(insets.bottom, cx))
                .pr(ij_px(insets.right, cx))
                .bg(tokens.error_hint_background())
                .border(ij_px_f(1., cx))
                .border_color(tokens.error_hint_border())
                .rounded(ij_px(tooltip.corner_radius(), cx))
                .shadow_md()
                .font_family(UI_FONT_FAMILY)
                .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx))
                .text_color(tokens.hint_foreground())
                .whitespace_nowrap()
                .child(IjIcon::new(icons::status::ERROR))
                .child(div().flex().flex_col().children(lines)),
        )
    }
}
