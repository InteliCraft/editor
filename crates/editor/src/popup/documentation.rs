//! The documentation popup (Ctrl+Q, and the hover over a symbol): the
//! definition in the editor font with the scheme's highlighting, then the
//! documentation text, on `DOCUMENTATION_COLOR` (`DocumentationHtmlUtil`).

use std::ops::Range;

use gpui_kit::base::input::Rope;
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::{
    App, Font, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, TextRun,
    Window, div, rems,
};
use ij_assets::{EDITOR_FONT_FAMILY, UI_FONT_FAMILY};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::JbPopup;
use lsp_types::{Hover, HoverContents, MarkedString};

use crate::style::{EditorLook, EditorMetrics};

/// A hover answer split the way IntelliJ lays out documentation: the
/// leading code blocks are the definition, the rest is the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DocumentationContent {
    /// `(language, code)` of each definition block.
    definition: Vec<(String, String)>,
    /// The documentation text, as markdown.
    text: String,
}

impl DocumentationContent {
    pub(crate) fn from_hover(hover: &Hover) -> Self {
        let mut content = Self::default();
        let markdown = match &hover.contents {
            HoverContents::Scalar(MarkedString::LanguageString(code)) => {
                content
                    .definition
                    .push((code.language.clone(), code.value.clone()));
                return content;
            }
            HoverContents::Scalar(MarkedString::String(text)) => text.clone(),
            HoverContents::Array(parts) => {
                let mut text = String::new();
                for part in parts {
                    match part {
                        MarkedString::LanguageString(code) if text.is_empty() => content
                            .definition
                            .push((code.language.clone(), code.value.clone())),
                        MarkedString::LanguageString(code) => {
                            text.push_str(&format!("\n\n```{}\n{}\n```", code.language, code.value))
                        }
                        MarkedString::String(part) => {
                            text.push_str("\n\n");
                            text.push_str(part);
                        }
                    }
                }
                text
            }
            HoverContents::Markup(markup) => markup.value.clone(),
        };
        content.split_markdown(&markdown);
        content
    }

    /// Moves the leading fenced code blocks of `markdown` into the
    /// definition; a rule right after them is the definition's end.
    fn split_markdown(&mut self, markdown: &str) {
        let mut lines = markdown.lines().peekable();
        loop {
            while lines.peek().is_some_and(|line| line.trim().is_empty()) {
                lines.next();
            }
            let Some(fence) = lines
                .peek()
                .and_then(|line| line.trim().strip_prefix("```"))
            else {
                break;
            };
            let language = fence.trim().to_owned();
            lines.next();
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            self.definition.push((language, code.join("\n")));
        }
        if lines.peek().is_some_and(|line| is_rule(line)) {
            lines.next();
        }
        let text: Vec<&str> = lines.collect();
        self.text = text.join("\n").trim().to_owned();
    }

    fn is_empty(&self) -> bool {
        self.definition.is_empty() && self.text.is_empty()
    }
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && (line.chars().all(|ch| ch == '-') || line.chars().all(|ch| ch == '*'))
}

/// `code` highlighted with the scheme, as the editor highlights `language`.
pub(crate) fn highlighted(language: &str, code: &str, look: &EditorLook) -> StyledText {
    let text = Rope::from(code);
    let mut highlighter = SyntaxHighlighter::new(language);
    highlighter.update(None, &text, None);
    let mut end = 0;
    let highlights: Vec<(Range<usize>, HighlightStyle)> = highlighter
        .styles(&(0..code.len()), look.highlight_styles().as_ref())
        .into_iter()
        .filter(|(range, style)| {
            let keep = range.start >= end
                && range.start < range.end
                && *style != HighlightStyle::default();
            if keep {
                end = range.end;
            }
            keep
        })
        .collect();
    StyledText::new(SharedString::from(code.to_owned())).with_highlights(highlights)
}

/// The documentation popup.
#[derive(IntoElement)]
pub(crate) struct DocumentationView {
    content: DocumentationContent,
    look: EditorLook,
    metrics: EditorMetrics,
}

impl DocumentationView {
    /// `None` when the hover has nothing to show.
    pub(crate) fn new(hover: &Hover, look: EditorLook, metrics: EditorMetrics) -> Option<Self> {
        let content = DocumentationContent::from_hover(hover);
        (!content.is_empty()).then_some(Self {
            content,
            look,
            metrics,
        })
    }

    /// The content width: the longest definition or text line, between the
    /// preferred minimum and maximum (`docPopupPreferredMinWidth`/`MaxWidth`).
    fn width(&self, window: &Window, cx: &App) -> Pixels {
        let tokens = *cx.ij_tokens().documentation();
        let text_system = window.text_system();
        let code_font = text_system.resolve_font(&EditorMetrics::font());
        let advance = text_system.layout_width(code_font, self.metrics.font_size(), 'W');
        let code = self
            .content
            .definition
            .iter()
            .flat_map(|(_, code)| code.lines())
            .map(|line| advance * line.chars().count())
            .fold(Pixels::ZERO, Pixels::max);
        let font_size = ij_px(ij_theme::tokens::UI_FONT_SIZE, cx);
        let font: Font = gpui_kit::font(UI_FONT_FAMILY);
        let text = self
            .content
            .text
            .lines()
            .map(|line| {
                let line: SharedString = line.to_owned().into();
                let run = TextRun {
                    len: line.len(),
                    font: font.clone(),
                    color: self.look.foreground(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                text_system.shape_line(line, font_size, &[run], None).width
            })
            .fold(Pixels::ZERO, Pixels::max);
        // Both sides: the content padding, and the popup border.
        let padding = ij_px(tokens.outer_padding() + tokens.inner_padding(), cx) * 2.
            + gpui_kit::px(cx.ij_tokens().popup().border_width()) * ij_theme::scale(cx) * 2.;
        // Shaped widths are fractional; one more character keeps the longest
        // line from wrapping.
        (code.max(text) + advance + padding)
            .clamp(ij_px(tokens.min_width(), cx), ij_px(tokens.max_width(), cx))
    }
}

impl RenderOnce for DocumentationView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().documentation();
        let width = self.width(window, cx);
        let outer = ij_px(tokens.outer_padding(), cx);
        let inner = ij_px(tokens.inner_padding(), cx);
        let space = ij_px(tokens.paragraph_space(), cx);
        let font_size = ij_px(ij_theme::tokens::UI_FONT_SIZE, cx);
        let definitions = self.content.definition.iter().map(|(language, code)| {
            div()
                .px(inner)
                .py(space)
                .font_family(EDITOR_FONT_FAMILY)
                .text_size(self.metrics.font_size())
                .whitespace_normal()
                .child(highlighted(language, code, &self.look))
        });
        let text = (!self.content.text.is_empty()).then(|| {
            let gap = rems(space.as_f32() / window.rem_size().as_f32());
            div()
                .px(inner)
                .py(space)
                .font_family(UI_FONT_FAMILY)
                .text_size(font_size)
                .child(
                    TextView::markdown("documentation-text", self.content.text.clone())
                        .style(TextViewStyle::default().paragraph_gap(gap))
                        .selectable(true),
                )
        });
        div().occlude().child(
            JbPopup::new()
                .w(width)
                .bg(tokens.background())
                .text_color(self.look.foreground())
                .child(
                    div()
                        .id("documentation-popup")
                        .max_h(ij_px(tokens.max_height(), cx))
                        .overflow_y_scroll()
                        .px(outer)
                        .py(space)
                        .children(definitions)
                        .children(text),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{MarkupContent, MarkupKind};

    #[test]
    fn leading_code_blocks_are_the_definition() {
        let hover = Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: "```rust\nstore::Store\n```\n\n```rust\npub fn put(&mut self)\n```\n\n---\n\nInserts `value` under `key`.".to_owned(),
            }),
            range: None,
        };
        let content = DocumentationContent::from_hover(&hover);
        assert_eq!(
            content.definition,
            [
                ("rust".to_owned(), "store::Store".to_owned()),
                ("rust".to_owned(), "pub fn put(&mut self)".to_owned())
            ]
        );
        assert_eq!(content.text, "Inserts `value` under `key`.");
    }
}
