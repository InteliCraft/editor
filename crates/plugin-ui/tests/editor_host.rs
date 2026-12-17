//! `WorkspaceEditorHost` against a real workspace and file editor.

use std::path::Path;
use std::rc::Rc;

use editor::FileEditor;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    SharedString, TestAppContext, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use plugin_host::{EditorHost, HostError, TextEdit, TextPosition, TextRange};
use plugin_ui::{PluginUiBridge, WorkspaceEditorHost, document_uri};
use workspace::{EditorItem, EditorItemView, ProjectInfo, Workspace};

/// An editor tab wrapping a file editor, as the application's tab does.
struct FileTab {
    editor: Entity<FileEditor>,
}

impl Render for FileTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

impl Focusable for FileTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl EditorItemView for FileTab {
    fn tab_title(&self, cx: &App) -> SharedString {
        self.editor.read(cx).title()
    }
}

fn pos(line: u32, column: u32) -> TextPosition {
    TextPosition::new(line, column)
}

#[gpui_kit::test]
async fn edits_the_files_of_the_workspace(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let file = root.join("main.txt");
    std::fs::write(&file, "first line\nsecond line\n").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        editor::init(cx);
        workspace::init(cx);
    });
    let manager =
        cx.new(|cx| plugin_host::PluginManager::new(plugin_host::PluginHostConfig::new(), cx));
    let bridge = cx.new(|cx| PluginUiBridge::new(manager, cx));
    let project = root.clone();
    let (_, workspace) = cx
        .update(|cx| {
            let bridge = bridge.clone();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1024.), px(768.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let workspace = cx.new(|cx| {
                        Workspace::new(ProjectInfo::new("sample", project), None, window, cx)
                    });
                    bridge.update(cx, |bridge, cx| {
                        bridge.attach_workspace(&workspace, window, cx)
                    });
                    workspace
                },
            )
        })
        .await
        .unwrap();
    let windows = cx.read(|cx| bridge.read(cx).workspace_windows());
    let host = WorkspaceEditorHost::new(windows)
        .with_open_file(Rc::new(|path: &Path, window: &mut Window, cx: &mut App| {
            let editor = cx.new(|cx| FileEditor::open(path, window, cx));
            Some(Rc::new(cx.new(|_| FileTab { editor })) as Rc<dyn EditorItem>)
        }))
        .with_file_editor_resolver(Rc::new(|item: &dyn EditorItem, cx: &App| {
            item.view()
                .downcast::<FileTab>()
                .ok()
                .map(|tab| tab.read(cx).editor.clone())
        }));
    let uri = document_uri(&file).unwrap();

    cx.update(|cx| {
        assert_eq!(host.active_document(cx), None);
        assert!(matches!(
            host.read_text(&uri, cx),
            Err(HostError::NotFound(_))
        ));
        host.open_file(&uri, Some(pos(1, 3)), cx).unwrap();
    });
    // The file loads in the background; the caret moves once it has.
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(workspace.read(cx).items(cx).len(), 1);
        assert_eq!(host.active_document(cx).as_deref(), Some(uri.as_str()));
        assert_eq!(
            host.read_text(&uri, cx).unwrap(),
            "first line\nsecond line\n"
        );
        assert_eq!(
            host.read_range(&uri, TextRange::new(pos(1, 0), pos(1, 6)), cx)
                .unwrap(),
            "second"
        );
        assert_eq!(
            host.selections(&uri, cx).unwrap(),
            vec![TextRange::new(pos(1, 3), pos(1, 3))]
        );

        // Two edits at once; the caret after them shifts by the insertion.
        host.apply_edits(
            &uri,
            &[
                TextEdit::new(TextRange::new(pos(0, 0), pos(0, 5)), "1st"),
                TextEdit::new(TextRange::new(pos(1, 0), pos(1, 0)), "> "),
            ],
            cx,
        )
        .unwrap();
        assert_eq!(
            host.read_text(&uri, cx).unwrap(),
            "1st line\n> second line\n"
        );
        assert_eq!(
            host.selections(&uri, cx).unwrap(),
            vec![TextRange::new(pos(1, 5), pos(1, 5))]
        );
        assert!(matches!(
            host.apply_edits(
                &uri,
                &[
                    TextEdit::new(TextRange::new(pos(0, 0), pos(0, 4)), "a"),
                    TextEdit::new(TextRange::new(pos(0, 2), pos(0, 6)), "b"),
                ],
                cx,
            ),
            Err(HostError::InvalidArgument(_))
        ));

        // Opening it again reuses the tab.
        host.open_file(&uri, Some(pos(0, 1)), cx).unwrap();
        assert_eq!(workspace.read(cx).items(cx).len(), 1);
        assert_eq!(
            host.selections(&uri, cx).unwrap(),
            vec![TextRange::new(pos(0, 1), pos(0, 1))]
        );
    });
}
