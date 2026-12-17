//! The `editor` scene: a Rust file in the code editor, with a selection, the
//! caret row, an error and a warning, a breakpoint, and a folded method.
//!
//! The `editor-popups` scene: the same file while typing `self.va`, with the
//! completion list open under the caret and the documentation of
//! `MAX_VALUE_LEN` above it.

use std::path::PathBuf;

use editor::FileEditor;
use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
use gpui_kit::{AnyView, App, AppContext as _, Focusable as _, Window};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, Hover, HoverContents,
    MarkupContent, MarkupKind,
};

/// About sixty lines of ordinary Rust.
const SAMPLE: &str = include_str!("../fixtures/editor_sample.rs.txt");

/// The zero-based row and the byte range of `needle` on the first line
/// containing it.
fn locate(needle: &str) -> (usize, usize, usize) {
    let mut offset = 0;
    for (row, line) in SAMPLE.split_inclusive('\n').enumerate() {
        if let Some(column) = line.find(needle) {
            return (row, offset + column, column);
        }
        offset += line.len();
    }
    panic!("{needle:?} is not in the sample");
}

fn diagnostic(needle: &str, word: &str, severity: DiagnosticSeverity, message: &str) -> Diagnostic {
    let (row, _, column) = locate(needle);
    let column = column + needle.find(word).expect("word in needle");
    let start = Position::new(row as u32, column as u32);
    let end = Position::new(row as u32, (column + word.len()) as u32);
    Diagnostic::new(start..end, message.to_owned()).with_severity(severity)
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    editor::init(cx);
    let view = cx.new(|cx| {
        let mut file =
            FileEditor::from_text(Some(PathBuf::from("src/store.rs")), SAMPLE, window, cx);
        // The caret row, with `entry` selected.
        let (_, push, _) = locate("self.log.push(entry)");
        let entry = push + "self.log.push(".len();
        file.select(entry..entry + "entry".len(), cx);
        // A breakpoint on the insert.
        let (breakpoint_row, _, _) = locate("self.values.insert(key.to_owned()");
        file.toggle_breakpoint(breakpoint_row, cx);
        // An unused variable and an unresolved name.
        file.set_diagnostics(
            [
                diagnostic(
                    "let checksum",
                    "checksum",
                    DiagnosticSeverity::Warning,
                    "unused variable: `checksum`",
                ),
                diagnostic(
                    "written += ",
                    "written",
                    DiagnosticSeverity::Error,
                    "cannot find value `written` in this scope",
                ),
            ],
            cx,
        );
        // `delete` folded.
        let (delete_row, _, _) = locate("pub fn delete");
        // `Entry` and `Store` folded too, so the method fits the window.
        let (entry_row, _, _) = locate("pub enum Entry");
        let (store_row, _, _) = locate("pub struct Store");
        file.fold_rows([entry_row, store_row, delete_row], cx);
        file
    });
    // Focused, in the active window, as the editor being worked in: the
    // caret and the selection show.
    let focus = view.focus_handle(cx);
    window.activate_window();
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    view.into()
}

/// A completion item as rust-analyzer sends it.
fn completion(
    label: &str,
    kind: CompletionItemKind,
    tail: Option<&str>,
    ty: &str,
) -> CompletionItem {
    CompletionItem {
        label: label.to_owned(),
        kind: Some(kind),
        label_details: Some(CompletionItemLabelDetails {
            detail: tail.map(str::to_owned),
            description: Some(ty.to_owned()),
        }),
        ..CompletionItem::default()
    }
}

pub fn build_popups(window: &mut Window, cx: &mut App) -> AnyView {
    editor::init(cx);
    let view = cx.new(|cx| {
        let mut file =
            FileEditor::from_text(Some(PathBuf::from("src/store.rs")), SAMPLE, window, cx);
        let (breakpoint_row, _, _) = locate("self.values.insert(key.to_owned()");
        file.toggle_breakpoint(breakpoint_row, cx);
        let (entry_row, _, _) = locate("pub enum Entry");
        let (store_row, _, _) = locate("pub struct Store");
        file.fold_rows([entry_row, store_row], cx);
        file
    });
    let focus = view.focus_handle(cx);
    window.activate_window();
    let file = view.clone();
    window.defer(cx, move |window, cx| {
        window.focus(&focus, cx);
        file.update(cx, |file, cx| {
            // Typing `self.va` on the insert's line: the caret after `va`.
            let (_, insert, _) = locate("self.values.insert(key.to_owned()");
            let word = insert + "self.".len();
            let caret = word + "va".len();
            file.select(caret..caret, cx);
            file.editor_state().update(cx, |state, cx| {
                state.present_completion_items(
                    word,
                    "va",
                    vec![
                        completion(
                            "values",
                            CompletionItemKind::FIELD,
                            None,
                            "HashMap<String, Vec<u8>>",
                        ),
                        completion(
                            "validate",
                            CompletionItemKind::METHOD,
                            Some("(&self, value)"),
                            "Result<(), String>",
                        ),
                        completion("value_len", CompletionItemKind::METHOD, Some("(&self)"), "usize"),
                        completion("log", CompletionItemKind::FIELD, None, "Vec<Entry>"),
                        completion("name", CompletionItemKind::FIELD, None, "&'a str"),
                        completion("save", CompletionItemKind::METHOD, Some("(&mut self)"), "()"),
                    ],
                    cx,
                );
            });
            // The documentation of the constructor further up.
            let (_, new, _) = locate("pub fn new(name");
            let symbol = new + "pub fn ".len();
            file.show_documentation(
                symbol..symbol + "new".len(),
                Hover {
                    contents: HoverContents::Markup(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: "```rust\nstore::Store\n```\n\n```rust\npub fn new(name: &'a str) -> Self\n```\n\n---\n\nCreates an empty store called `name`, with no values and an empty log.".to_owned(),
                    }),
                    range: None,
                },
                cx,
            );
        });
    });
    view.into()
}
