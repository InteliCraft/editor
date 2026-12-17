//! [`WorkspaceEditorHost`]: plugin editor access on top of the workspace's
//! file editors.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor::{FileEditor, FileEditorEvent, LoadState};
use gpui_kit::{AnyWindowHandle, App, Entity, Window};
use plugin_host::{
    EditorHost, HostError, TextEdit, TextPosition, TextRange, apply_text_edits, offset_of,
};
use url::Url;
use workspace::EditorItem;

use crate::windows::WorkspaceWindows;

/// Builds the editor tab for a file, for [`WorkspaceEditorHost::with_open_file`].
/// `None` when the file cannot be opened.
pub type OpenFileFn = Rc<dyn Fn(&Path, &mut Window, &mut App) -> Option<Rc<dyn EditorItem>>>;

/// Finds the [`FileEditor`] behind an editor tab, for
/// [`WorkspaceEditorHost::with_file_editor_resolver`].
pub type FileEditorResolver = Rc<dyn Fn(&dyn EditorItem, &App) -> Option<Entity<FileEditor>>>;

/// The URI plugins use for the file at `path`: `file:///…`.
pub fn document_uri(path: &Path) -> Option<String> {
    Url::from_file_path(path).ok().map(String::from)
}

/// The path of a `file:` URI.
pub fn document_path(document: &str) -> Result<PathBuf, HostError> {
    Url::parse(document)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .ok_or_else(|| HostError::InvalidArgument(format!("`{document}` is not a file URI")))
}

/// The [`TextPosition`] (line, UTF-16 column) of the byte `offset` in
/// `text`. The inverse of [`offset_of`].
pub fn position_of(text: &str, offset: usize) -> TextPosition {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column: usize = text[line_start..offset]
        .trim_end_matches('\r')
        .chars()
        .map(char::len_utf16)
        .sum();
    TextPosition::new(
        u32::try_from(line).unwrap_or(u32::MAX),
        u32::try_from(column).unwrap_or(u32::MAX),
    )
}

/// Moves `offset` across non-overlapping `edits` (byte ranges and their
/// replacement lengths, sorted by start): it shifts by the edits before it,
/// and an offset inside an edit lands at the end of its replacement.
fn map_offset(offset: usize, edits: &[(Range<usize>, usize)]) -> usize {
    let mut delta: isize = 0;
    for (range, len) in edits {
        if range.end <= offset && !(range.is_empty() && range.start == offset) {
            delta += *len as isize - range.len() as isize;
        } else if range.start < offset {
            return (range.start as isize + delta) as usize + len;
        } else {
            break;
        }
    }
    (offset as isize + delta) as usize
}

/// An [`EditorHost`] over the file editors of the attached workspaces.
///
/// - The active document is the file of the active editor tab of the active
///   workspace window.
/// - Reading, selections and edits reach any open [`FileEditor`] by its
///   file URI. Edits keep the selections where they were.
/// - [`open_file`](EditorHost::open_file) activates the tab already showing
///   the file, else opens one with the [`OpenFileFn`] the application
///   supplies, and moves the caret once the file has loaded.
///
/// It never reads the plugin manager, as the [`EditorHost`] contract
/// requires.
pub struct WorkspaceEditorHost {
    windows: WorkspaceWindows,
    open_file: Option<OpenFileFn>,
    resolve: FileEditorResolver,
}

impl WorkspaceEditorHost {
    /// A host over `windows`, usually
    /// [`PluginUiBridge::workspace_windows`](crate::PluginUiBridge::workspace_windows).
    ///
    /// Until [`Self::with_open_file`] is called, opening a file that has no
    /// tab fails, and tabs are found by downcasting their view to
    /// [`FileEditor`] (see [`Self::with_file_editor_resolver`]).
    pub fn new(windows: WorkspaceWindows) -> Self {
        Self {
            windows,
            open_file: None,
            resolve: Rc::new(|item: &dyn EditorItem, _: &App| item.view().downcast().ok()),
        }
    }

    /// Sets how a file without a tab is opened.
    pub fn with_open_file(mut self, open: OpenFileFn) -> Self {
        self.open_file = Some(open);
        self
    }

    /// Sets how the [`FileEditor`] of a tab is found, for tab views that wrap
    /// it.
    pub fn with_file_editor_resolver(mut self, resolve: FileEditorResolver) -> Self {
        self.resolve = resolve;
        self
    }

    fn resolve(&self, item: &Rc<dyn EditorItem>, cx: &App) -> Option<Entity<FileEditor>> {
        (self.resolve)(item.as_ref(), cx)
    }

    /// The editor showing `path` and the window it is in.
    fn find(&self, path: &Path, cx: &App) -> Option<(AnyWindowHandle, Entity<FileEditor>)> {
        self.windows
            .all()
            .into_iter()
            .rev()
            .find_map(|(window, workspace)| {
                let editor = workspace
                    .read(cx)
                    .items(cx)
                    .iter()
                    .filter_map(|(_, item)| self.resolve(item, cx))
                    .find(|editor| editor.read(cx).path() == Some(path))?;
                Some((window, editor))
            })
    }

    fn editor(
        &self,
        document: &str,
        cx: &App,
    ) -> Result<(AnyWindowHandle, Entity<FileEditor>), HostError> {
        let path = document_path(document)?;
        self.find(&path, cx)
            .ok_or_else(|| HostError::NotFound(format!("`{document}` is not open")))
    }
}

fn text_of(editor: &Entity<FileEditor>, cx: &App) -> String {
    editor.read(cx).editor_state().read(cx).text().to_string()
}

fn window_error(error: impl std::fmt::Display) -> HostError {
    HostError::Failed(format!("the editor window is gone: {error}"))
}

/// Puts the caret of `editor` at `position`, now or once the file loaded.
fn move_caret(editor: &Entity<FileEditor>, position: TextPosition, cx: &mut App) {
    fn apply(editor: &Entity<FileEditor>, position: TextPosition, cx: &mut App) {
        let text = text_of(editor, cx);
        let offset = offset_of(&text, position).unwrap_or(text.len());
        editor.update(cx, |editor, cx| editor.select(offset..offset, cx));
    }
    match editor.read(cx).load_state() {
        LoadState::Loaded => apply(editor, position, cx),
        LoadState::Failed(_) => {}
        LoadState::Loading => {
            let done = Rc::new(Cell::new(false));
            cx.subscribe(editor, move |editor, event: &FileEditorEvent, cx| {
                let finished = matches!(
                    event,
                    FileEditorEvent::Loaded | FileEditorEvent::LoadFailed { .. }
                );
                if finished && !done.replace(true) && matches!(event, FileEditorEvent::Loaded) {
                    apply(&editor, position, cx);
                }
            })
            .detach();
        }
    }
}

impl EditorHost for WorkspaceEditorHost {
    fn active_document(&self, cx: &App) -> Option<String> {
        let (_, workspace) = self.windows.active(cx)?;
        let item = workspace.read(cx).active_item(cx)?;
        let editor = self.resolve(&item, cx)?;
        document_uri(editor.read(cx).path()?)
    }

    fn read_text(&self, document: &str, cx: &App) -> Result<String, HostError> {
        let (_, editor) = self.editor(document, cx)?;
        Ok(text_of(&editor, cx))
    }

    fn selections(&self, document: &str, cx: &App) -> Result<Vec<TextRange>, HostError> {
        let (_, editor) = self.editor(document, cx)?;
        let text = text_of(&editor, cx);
        Ok(editor
            .read(cx)
            .editor_state()
            .read(cx)
            .selections()
            .into_iter()
            .map(|(range, _)| {
                TextRange::new(
                    position_of(&text, range.start),
                    position_of(&text, range.end),
                )
            })
            .collect())
    }

    fn apply_edits(
        &self,
        document: &str,
        edits: &[TextEdit],
        cx: &mut App,
    ) -> Result<(), HostError> {
        let (window, editor) = self.editor(document, cx)?;
        let text = text_of(&editor, cx);
        // Validates the ranges (in bounds, ordered, not overlapping).
        apply_text_edits(&text, edits)?;
        let mut spans = edits
            .iter()
            .map(|edit| {
                let start = offset_of(&text, edit.range().start())?;
                let end = offset_of(&text, edit.range().end())?;
                Ok((start..end, edit.new_text().to_owned()))
            })
            .collect::<Result<Vec<_>, HostError>>()?;
        spans.sort_by_key(|(range, _)| (range.start, range.end));
        let shifts: Vec<(Range<usize>, usize)> = spans
            .iter()
            .map(|(range, new_text)| (range.clone(), new_text.len()))
            .collect();
        let state = editor.read(cx).editor_state().clone();
        window
            .update(cx, |_, window, cx| {
                state.update(cx, |state, cx| {
                    let selections: Vec<(Range<usize>, bool)> = state
                        .selections()
                        .into_iter()
                        .map(|(range, reversed)| {
                            let start = map_offset(range.start, &shifts);
                            let end = map_offset(range.end, &shifts).max(start);
                            (start..end, reversed)
                        })
                        .collect();
                    // Last first, so earlier offsets stay valid.
                    for (range, new_text) in spans.into_iter().rev() {
                        state.set_selected_range(range, cx);
                        state.replace(new_text, window, cx);
                    }
                    state.set_selections(selections, cx);
                });
            })
            .map_err(window_error)
    }

    fn open_file(
        &self,
        document: &str,
        position: Option<TextPosition>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let path = document_path(document)?;
        let (window, workspace) = self
            .windows
            .active(cx)
            .ok_or_else(|| HostError::Failed("no workspace window is open".into()))?;
        let existing = workspace.read(cx).items(cx).into_iter().find(|(_, item)| {
            self.resolve(item, cx)
                .is_some_and(|editor| editor.read(cx).path() == Some(path.as_path()))
        });
        let editor = window
            .update(cx, |_, window, cx| -> Result<_, HostError> {
                match existing {
                    Some((tab, item)) => {
                        workspace.update(cx, |workspace, cx| {
                            workspace.activate_tab(tab, window, cx);
                        });
                        Ok(self.resolve(&item, cx))
                    }
                    None => {
                        let open = self.open_file.as_ref().ok_or_else(|| {
                            HostError::Failed("this window cannot open files".into())
                        })?;
                        let item = open(&path, window, cx).ok_or_else(|| {
                            HostError::NotFound(format!("cannot open `{}`", path.display()))
                        })?;
                        workspace.update(cx, |workspace, cx| {
                            workspace.open_item(item.clone(), window, cx);
                        });
                        Ok(self.resolve(&item, cx))
                    }
                }
            })
            .map_err(window_error)??;
        if let (Some(position), Some(editor)) = (position, editor) {
            move_caret(&editor, position, cx);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_round_trip_through_offsets() {
        let text = "fn main() {\r\n    let ü = \"𝄞\";\n}";
        for offset in [0, 3, 11, 13, 17, 20, 26, text.len()] {
            if !text.is_char_boundary(offset) {
                continue;
            }
            let position = position_of(text, offset);
            let back = offset_of(text, position).unwrap();
            // `\r` is not addressable: the end of a CRLF line maps before it.
            let expected = if text[..offset].ends_with('\r') {
                offset - 1
            } else {
                offset
            };
            assert_eq!(back, expected, "offset {offset} -> {position:?}");
        }
        // UTF-16 columns: `𝄞` is two units.
        let after_clef = text.find('𝄞').unwrap() + '𝄞'.len_utf8();
        let position = position_of(text, after_clef);
        assert_eq!((position.line(), position.column()), (1, 15));
    }

    #[test]
    fn offsets_shift_across_edits() {
        // "abcdef": replace 1..3 ("bc") by 4 bytes, insert 2 bytes at 5.
        let edits = vec![(1..3, 4), (5..5, 2)];
        assert_eq!(map_offset(0, &edits), 0);
        assert_eq!(map_offset(1, &edits), 1);
        assert_eq!(map_offset(2, &edits), 5);
        assert_eq!(map_offset(3, &edits), 5);
        assert_eq!(map_offset(4, &edits), 6);
        assert_eq!(map_offset(5, &edits), 7);
        assert_eq!(map_offset(6, &edits), 10);
    }

    #[test]
    fn uris_and_paths_convert() {
        let path = Path::new("/tmp/project/src/main.rs");
        let uri = document_uri(path).unwrap();
        assert_eq!(uri, "file:///tmp/project/src/main.rs");
        assert_eq!(document_path(&uri).unwrap(), path);
        assert!(matches!(
            document_path("https://example.com/a.rs"),
            Err(HostError::InvalidArgument(_))
        ));
    }
}
