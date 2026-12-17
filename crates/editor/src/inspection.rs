//! The inspection widget in the editor's top-right corner (IntelliJ's
//! traffic light, `EditorMarkupModelImpl.TrafficLightButton`): a green
//! check when the file has no problems, else an icon and a count per
//! severity.

use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
};
use ij_assets::{IconKey, IjIcon, UI_FONT_FAMILY, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};

/// Problem counts by severity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ProblemCounts {
    errors: usize,
    warnings: usize,
    weak_warnings: usize,
}

impl ProblemCounts {
    /// Counts of errors, warnings and weak warnings.
    pub fn new(errors: usize, warnings: usize, weak_warnings: usize) -> Self {
        Self {
            errors,
            warnings,
            weak_warnings,
        }
    }

    /// Errors.
    pub fn errors(&self) -> usize {
        self.errors
    }

    /// Warnings.
    pub fn warnings(&self) -> usize {
        self.warnings
    }

    /// Weak warnings (LSP information).
    pub fn weak_warnings(&self) -> usize {
        self.weak_warnings
    }

    /// Whether there is nothing to report.
    pub fn is_clean(&self) -> bool {
        self.errors == 0 && self.warnings == 0 && self.weak_warnings == 0
    }
}

/// The widget, drawn in the editor's top-right corner.
#[derive(IntoElement)]
pub struct InspectionWidget {
    counts: ProblemCounts,
}

impl InspectionWidget {
    /// A widget showing `counts`.
    pub fn new(counts: ProblemCounts) -> Self {
        Self { counts }
    }
}

fn group(icon: IconKey, count: usize, cx: &App) -> impl IntoElement {
    let tokens = cx.ij_tokens().code_editor();
    div()
        .flex()
        .items_center()
        .gap(ij_px(tokens.inspection_widget_icon_text_gap(), cx))
        .child(IjIcon::new(icon))
        .child(SharedString::from(count.to_string()))
}

impl RenderOnce for InspectionWidget {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().code_editor();
        let font_size = ij_px(
            ij_theme::tokens::UI_FONT_SIZE + tokens.inspection_widget_font_size_delta(),
            cx,
        );
        let row = div()
            .flex()
            .items_center()
            .font_family(UI_FONT_FAMILY)
            .text_size(font_size)
            .text_color(tokens.inspection_widget_foreground())
            .gap(ij_px(tokens.inspection_widget_group_gap(), cx));
        if self.counts.is_clean() {
            return row.child(IjIcon::new(icons::general::inspections::INSPECTIONS_OK));
        }
        let groups = [
            (icons::status::ERROR, self.counts.errors),
            (icons::status::WARNING, self.counts.warnings),
            (icons::status::WARNING_OUTLINE, self.counts.weak_warnings),
        ];
        row.px(ij_px(tokens.inspection_widget_side_indent(), cx))
            .children(
                groups
                    .into_iter()
                    .filter(|(_, count)| *count > 0)
                    .map(|(icon, count)| group(icon, count, cx)),
            )
    }
}
