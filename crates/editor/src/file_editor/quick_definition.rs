//! Quick Definition (`QuickImplementations`, Ctrl+Shift+I): a popup with
//! the definition's source, read-only, highlighted as the editor
//! highlights it, under a header with the file's name
//! (`ImplementationViewComponent`).

use std::path::PathBuf;

use gpui_kit::base::input::Rope;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, IntoElement, RenderOnce, SharedString, Window, div};
use ij_assets::{EDITOR_FONT_FAMILY, IjIcon, UI_FONT_FAMILY};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::JbPopup;
use lang_api::Capability;
use lang_lsp::bridge::{definition_links, lsp_position_to_offset};

use super::FileEditor;
use crate::style::{EditorLook, EditorMetrics};

/// What the popup shows.
pub(super) struct QuickDefinition {
    path: PathBuf,
    /// The definition's lines.
    code: String,
    /// The grammar that highlights them.
    grammar: SharedString,
    /// The one-based line the code starts on.
    line: usize,
}

impl QuickDefinition {
    pub(super) fn view(
        &self,
        look: EditorLook,
        metrics: EditorMetrics,
        _: &mut Window,
        _: &App,
    ) -> QuickDefinitionView {
        QuickDefinitionView {
            name: self
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            location: self
                .path
                .parent()
                .map(|dir| format!("{}:{}", dir.display(), self.line))
                .unwrap_or_default()
                .into(),
            code: self.code.clone(),
            grammar: self.grammar.clone(),
            look,
            metrics,
        }
    }
}

/// The lines of `text` from the start of `range`'s first line through its
/// last. A definition the server gave as its name alone extends to the
/// end of its block: the lines below that are indented deeper, then the
/// line that closes them.
fn definition_lines(text: &Rope, range: lsp_types::Range) -> (String, usize) {
    let full = text.to_string();
    let lines: Vec<&str> = full.lines().collect();
    let first = (range.start.line as usize).min(lines.len().saturating_sub(1));
    let mut last = (range.end.line as usize).clamp(first, lines.len().saturating_sub(1));
    if last == first && !lines.is_empty() {
        let indent = |line: &str| line.len() - line.trim_start().len();
        let base = indent(lines[first]);
        let mut ix = first + 1;
        while ix < lines.len() && (lines[ix].trim().is_empty() || indent(lines[ix]) > base) {
            ix += 1;
        }
        let closes = ix < lines.len() && indent(lines[ix]) == base && {
            let line = lines[ix].trim_start();
            line.starts_with('}') || line.starts_with(')') || line.starts_with(']')
        };
        last = if closes { ix } else { ix - 1 };
        while last > first && lines[last].trim().is_empty() {
            last -= 1;
        }
    }
    let code = lines
        .get(first..=last)
        .map(|lines| lines.join("\n"))
        .unwrap_or_default();
    (code, first + 1)
}

impl FileEditor {
    /// The file and code Quick Definition shows, while it is open.
    pub fn quick_definition(&self) -> Option<(PathBuf, String)> {
        self.insight
            .quick_definition
            .as_ref()
            .map(|definition| (definition.path.clone(), definition.code.clone()))
    }

    pub(super) fn show_quick_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.request(cx) else {
            return;
        };
        if !request.service.supports(Capability::Definition) {
            return;
        }
        let definition = request
            .service
            .definition(&request.document, request.position);
        let offset = request.offset;
        self.insight.task = Some(cx.spawn_in(window, async move |this, cx| {
            let links = definition_links(definition.await.ok().flatten());
            let Some(link) = links.into_iter().next() else {
                return;
            };
            let Some(path) = lang_api::uri_to_path(&link.target_uri) else {
                return;
            };
            // The open editor's text, else the file on disk.
            let open = cx
                .update(|_, cx| {
                    crate::open_editor(&path, cx)
                        .map(|editor| editor.read(cx).editor_state().read(cx).text().clone())
                })
                .ok()
                .flatten();
            let text = match open {
                Some(text) => text,
                None => {
                    let read = path.clone();
                    let Ok(contents) = cx
                        .background_executor()
                        .spawn(async move { std::fs::read_to_string(read) })
                        .await
                    else {
                        return;
                    };
                    Rope::from(contents.as_str())
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.state.read(cx).cursor() != offset {
                    return;
                }
                let own = this.path.as_deref() == Some(path.as_path());
                let current = this.state.read(cx).text().clone();
                let text = if own { current } else { text };
                // Guard against a range past the end of a changed file.
                let start = lsp_position_to_offset(&text, link.target_range.start);
                if start > text.len() {
                    return;
                }
                let (code, line) = definition_lines(&text, link.target_range);
                let grammar = crate::language_for_path(&path, cx)
                    .as_ref()
                    .map(|language| crate::grammar_for(Some(language)).to_owned())
                    .unwrap_or_else(|| crate::PLAIN_TEXT.to_owned());
                this.insight.quick_definition = Some(QuickDefinition {
                    path,
                    code,
                    grammar: grammar.into(),
                    line,
                });
                this.insight.caret = Some(offset);
                cx.notify();
            });
        }));
    }
}

/// The popup.
#[derive(IntoElement)]
pub(super) struct QuickDefinitionView {
    name: SharedString,
    location: SharedString,
    code: String,
    grammar: SharedString,
    look: EditorLook,
    metrics: EditorMetrics,
}

impl RenderOnce for QuickDefinitionView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().code_insight();
        let documentation = *cx.ij_tokens().documentation();
        let text = *cx.ij_tokens().text();
        let header = ij_px(tokens.quick_definition_header_padding(), cx);
        let entry = tokens.quick_definition_entry_insets();
        let editor = tokens.quick_definition_editor_insets();
        let icon = project::file_icon(&self.name);
        let code = crate::popup::highlighted(&self.grammar, &self.code, &self.look);
        div().occlude().child(
            JbPopup::new()
                .max_w(ij_px(tokens.quick_definition_width(), cx))
                .max_h(ij_px(tokens.quick_definition_height(), cx))
                .child(
                    div().p(header).child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
                            .pt(ij_px(entry.top, cx))
                            .pb(ij_px(entry.bottom, cx))
                            .pl(ij_px(entry.left, cx))
                            .pr(ij_px(entry.right, cx))
                            .font_family(UI_FONT_FAMILY)
                            .whitespace_nowrap()
                            .child(IjIcon::new(icon))
                            .child(div().flex_1().child(self.name))
                            .child(
                                div()
                                    .text_color(text.info_foreground())
                                    .child(self.location),
                            ),
                    ),
                )
                .child(
                    div()
                        .id("quick-definition-source")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .bg(documentation.background())
                        .pt(ij_px(editor.top, cx))
                        .pb(ij_px(editor.bottom, cx))
                        .pl(ij_px(editor.left, cx))
                        .pr(ij_px(editor.right, cx))
                        .font_family(EDITOR_FONT_FAMILY)
                        .text_size(self.metrics.font_size())
                        .text_color(self.look.foreground())
                        .whitespace_nowrap()
                        .child(code),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{Position, Range};

    #[test]
    fn a_name_range_extends_to_the_end_of_its_block() {
        let text = Rope::from("fn add(a: i32) -> i32 {\n    a + 1\n}\n\nfn next() {}\n");
        let name = Range::new(Position::new(0, 3), Position::new(0, 6));
        assert_eq!(
            definition_lines(&text, name),
            ("fn add(a: i32) -> i32 {\n    a + 1\n}".to_owned(), 1)
        );
        let full = Range::new(Position::new(4, 0), Position::new(4, 12));
        assert_eq!(
            definition_lines(&text, full),
            ("fn next() {}".to_owned(), 5)
        );
    }
}
