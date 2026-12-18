//! GPUI tests of multi-file edits: a workspace edit changes open editors and
//! files on disk, and one Undo in any edited file reverts all of them.

use std::path::{Path, PathBuf};

use editor::{FileEditor, apply_workspace_edit, track_open_editor};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use lsp_types::{Position, Range, TextEdit, WorkspaceEdit};

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        editor::init(cx);
    });
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "intelicraft-workspace-edit-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Two editors side by side, so both are rendered and focusable.
struct Pair {
    a: Entity<FileEditor>,
    b: Entity<FileEditor>,
}

impl Render for Pair {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(div().size_full().child(self.a.clone()))
            .child(div().size_full().child(self.b.clone()))
    }
}

fn text(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    })
}

fn focus(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let handle = editor.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
}

/// Every whole-line occurrence edit renaming `old` to `new` at `(line, col)`.
fn rename(path: &Path, at: &[(u32, u32)]) -> (lsp_types::Uri, Vec<TextEdit>) {
    let uri = lang_api::path_to_uri(path).unwrap();
    let edits = at
        .iter()
        .map(|&(line, character)| {
            TextEdit::new(
                Range::new(
                    Position::new(line, character),
                    Position::new(line, character + 3),
                ),
                "new".into(),
            )
        })
        .collect();
    (uri, edits)
}

#[gpui_kit::test]
fn one_undo_reverts_a_rename_in_every_file(cx: &mut TestAppContext) {
    setup(cx);
    let dir = scratch_dir("rename");
    let (a_path, b_path, c_path) = (dir.join("a.rs"), dir.join("b.rs"), dir.join("c.rs"));
    std::fs::write(&c_path, "use crate::old;\n").unwrap();

    let (a_text, b_text) = ("fn old() {}\nold();\n", "old();\n");
    let (pair, cx) = cx.add_window_view({
        let (a_path, b_path) = (a_path.clone(), b_path.clone());
        move |window, cx| Pair {
            a: cx.new(|cx| FileEditor::from_text(Some(a_path), a_text, window, cx)),
            b: cx.new(|cx| FileEditor::from_text(Some(b_path), b_text, window, cx)),
        }
    });
    let (a, b) = pair.read_with(cx, |pair, _| (pair.a.clone(), pair.b.clone()));
    cx.update(|_, cx| {
        track_open_editor(&a, cx);
        track_open_editor(&b, cx);
    });
    cx.run_until_parked();

    // A user edit in b before the rename, which Undo must still reach.
    focus(&b, cx);
    cx.simulate_input("// ");
    cx.run_until_parked();
    assert_eq!(text(&b, cx), "// old();\n");

    let changes = [
        rename(&a_path, &[(0, 3), (1, 0)]),
        rename(&b_path, &[(0, 3)]),
        rename(&c_path, &[(0, 11)]),
    ];
    let edit = WorkspaceEdit::new(changes.into_iter().collect());
    let task = cx.update(|window, cx| apply_workspace_edit(edit, "Rename", window, cx));
    cx.run_until_parked();
    cx.background_executor.run_until_parked();
    cx.run_until_parked();
    futures::executor::block_on(task).unwrap();

    assert_eq!(text(&a, cx), "fn new() {}\nnew();\n");
    assert_eq!(text(&b, cx), "// new();\n");
    assert_eq!(
        std::fs::read_to_string(&c_path).unwrap(),
        "use crate::new;\n"
    );

    // One Undo in a reverts all three files.
    focus(&a, cx);
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    cx.background_executor.run_until_parked();
    assert_eq!(text(&a, cx), a_text);
    assert_eq!(text(&b, cx), "// old();\n");
    assert_eq!(
        std::fs::read_to_string(&c_path).unwrap(),
        "use crate::old;\n"
    );

    // In b, the next Undo skips the rename and its revert and undoes the
    // user's own edit.
    focus(&b, cx);
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    assert_eq!(text(&b, cx), b_text);
}

#[gpui_kit::test]
fn resource_operations_run_in_order(cx: &mut TestAppContext) {
    use lsp_types::{
        CreateFile, DeleteFile, DocumentChangeOperation, DocumentChanges, OneOf,
        OptionalVersionedTextDocumentIdentifier, RenameFile, ResourceOp, TextDocumentEdit,
    };
    setup(cx);
    let dir = scratch_dir("resources");
    let created = dir.join("created.rs");
    let moved = dir.join("moved.rs");
    let doomed = dir.join("doomed.rs");
    std::fs::write(&doomed, "gone").unwrap();
    let uri = |path: &Path| lang_api::path_to_uri(path).unwrap();

    let operations = vec![
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: uri(&created),
            options: None,
            annotation_id: None,
        })),
        DocumentChangeOperation::Edit(TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri: uri(&created),
                version: None,
            },
            edits: vec![OneOf::Left(TextEdit::new(
                Range::new(Position::new(0, 0), Position::new(0, 0)),
                "fn made() {}\n".into(),
            ))],
        }),
        DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
            old_uri: uri(&created),
            new_uri: uri(&moved),
            options: None,
            annotation_id: None,
        })),
        DocumentChangeOperation::Op(ResourceOp::Delete(DeleteFile {
            uri: uri(&doomed),
            options: None,
        })),
    ];
    let edit = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(operations)),
        ..Default::default()
    };
    let window = cx.add_empty_window();
    let task = window.update(|window, cx| apply_workspace_edit(edit, "Move", window, cx));
    window.run_until_parked();
    window.background_executor.run_until_parked();
    window.run_until_parked();
    futures::executor::block_on(task).unwrap();

    assert!(!created.exists());
    assert_eq!(std::fs::read_to_string(&moved).unwrap(), "fn made() {}\n");
    assert!(!doomed.exists());
}
