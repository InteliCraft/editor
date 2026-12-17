//! The `editor` scene: a Rust file in the code editor, with a selection, the
//! caret row, an error and a warning, a breakpoint, and a folded method.

use std::path::PathBuf;

use editor::FileEditor;
use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
use gpui_kit::{AnyView, App, AppContext as _, Focusable as _, Window};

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
    // Focused, as the editor being worked in: the caret and the selection
    // show.
    let focus = view.focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    view.into()
}
