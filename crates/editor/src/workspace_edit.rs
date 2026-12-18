//! Applying an LSP [`WorkspaceEdit`] across files, with IntelliJ's global
//! undo: one Undo in any file the edit touched reverts it in all of them.
//!
//! Open files are edited in their editor, so the change is unsaved and on
//! the editor's undo stack. Files that are not open are edited on disk.
//!
//! The engine's undo history is private, and it records one step per text
//! edit. The [`UndoJournal`] therefore remembers, for each file of an edit,
//! its text before and after and how many engine steps the edit added. When
//! Undo reaches a [`FileEditor`](crate::FileEditor) whose text is a group's
//! "after" text, the editor replays that many engine steps, and the other
//! files get the inverse edit. A file reverted that way carries both steps
//! on its stack; its next Undo skips them before undoing the user's own
//! edit, so history stays in order.

use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::base::input::Rope;
use gpui_kit::{App, AppContext as _, Entity, Global, SharedString, Task, WeakEntity, Window};
use lang_lsp::bridge::{apply_text_edits, lsp_position_to_offset, offset_to_lsp_position};
use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, ResourceOp, TextEdit, Uri, WorkspaceEdit,
};

use crate::FileEditor;

/// How many edit groups the journal keeps.
const JOURNAL_LIMIT: usize = 64;

/// The editors files are open in for editing (file tabs), so workspace
/// edits go to their buffers rather than to disk.
#[derive(Default)]
pub struct OpenEditors {
    editors: Vec<WeakEntity<FileEditor>>,
}

impl Global for OpenEditors {}

/// Register `editor` as the editor its file is open in. Dropped editors
/// leave the registry on their own.
pub fn track_open_editor(editor: &Entity<FileEditor>, cx: &mut App) {
    let registry = cx.default_global::<OpenEditors>();
    registry.editors.retain(|editor| editor.upgrade().is_some());
    registry.editors.push(editor.downgrade());
}

/// Whether the editor `id` is registered with [`track_open_editor`].
pub(crate) fn is_tracked(id: gpui_kit::EntityId, cx: &App) -> bool {
    cx.try_global::<OpenEditors>().is_some_and(|registry| {
        registry
            .editors
            .iter()
            .any(|editor| editor.entity_id() == id && editor.upgrade().is_some())
    })
}

/// The editor `path` is open in, if any.
pub fn open_editor(path: &Path, cx: &App) -> Option<Entity<FileEditor>> {
    cx.try_global::<OpenEditors>()?
        .editors
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|editor| editor.read(cx).path() == Some(path))
}

/// Every editor a file is open in for editing.
pub fn open_editors(cx: &App) -> Vec<Entity<FileEditor>> {
    cx.try_global::<OpenEditors>()
        .map(|registry| {
            registry
                .editors
                .iter()
                .filter_map(WeakEntity::upgrade)
                .collect()
        })
        .unwrap_or_default()
}

/// One file's part of an applied edit.
#[derive(Debug, Clone)]
struct FileChange {
    path: PathBuf,
    before: String,
    after: String,
    /// The edit, as byte ranges of `before` and their replacements, sorted.
    edits: Vec<(Range<usize>, String)>,
    /// Engine undo steps the journal added to the file's editor and has not
    /// yet replayed.
    pending: usize,
}

impl FileChange {
    /// The edits that turn `after` back into `before`, as byte ranges of
    /// `after`.
    fn inverse(&self) -> Vec<(Range<usize>, String)> {
        let mut delta: isize = 0;
        self.edits
            .iter()
            .map(|(range, new_text)| {
                let start = (range.start as isize + delta) as usize;
                delta += new_text.len() as isize - range.len() as isize;
                (
                    start..start + new_text.len(),
                    self.before[range.clone()].to_owned(),
                )
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
struct EditGroup {
    label: SharedString,
    files: Vec<FileChange>,
    undone: bool,
}

/// What Undo in one editor should do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UndoPlan {
    /// Revert group `group`: replay `own` engine steps here (applying the
    /// inverse when there are none), and revert the other files.
    Revert { group: usize, own: usize },
    /// Skip `steps` journal steps, then undo the user's previous edit.
    Skip { steps: usize },
}

/// The edit groups that global undo can revert.
#[derive(Default)]
pub struct UndoJournal {
    groups: Vec<EditGroup>,
}

impl Global for UndoJournal {}

impl UndoJournal {
    fn push(&mut self, group: EditGroup) {
        self.groups.push(group);
        if self.groups.len() > JOURNAL_LIMIT {
            self.groups.remove(0);
        }
    }

    /// The labels of the groups, oldest first, for tests and menus.
    pub fn labels(&self) -> Vec<SharedString> {
        self.groups
            .iter()
            .map(|group| group.label.clone())
            .collect()
    }

    /// Decide what Undo does in the editor of `path`, whose text is `text`,
    /// and update the journal for it.
    pub(crate) fn plan_undo(&mut self, path: &Path, text: &str) -> Option<UndoPlan> {
        let (index, group) = self
            .groups
            .iter_mut()
            .enumerate()
            .rev()
            .find(|(_, group)| group.files.iter().any(|file| file.path == path))?;
        let file = group.files.iter_mut().find(|file| file.path == path)?;
        if !group.undone && file.after == text {
            let own = std::mem::take(&mut file.pending);
            group.undone = true;
            return Some(UndoPlan::Revert { group: index, own });
        }
        if group.undone && file.pending > 0 && file.before == text {
            return Some(UndoPlan::Skip {
                steps: std::mem::take(&mut file.pending),
            });
        }
        None
    }

    fn file_mut(&mut self, group: usize, path: &Path) -> Option<&mut FileChange> {
        self.groups
            .get_mut(group)?
            .files
            .iter_mut()
            .find(|file| file.path == path)
    }
}

/// Apply `edits` (byte ranges of the editor's current text) to `editor` as
/// engine steps, returning how many steps were recorded.
fn apply_to_editor(
    editor: &Entity<FileEditor>,
    edits: &[(Range<usize>, String)],
    window: &mut Window,
    cx: &mut App,
) -> usize {
    let state = editor.read(cx).editor_state().clone();
    state.update(cx, |state, cx| {
        let text = state.text().clone();
        let lsp_edits: Vec<TextEdit> = edits
            .iter()
            .filter(|(range, new_text)| !text.slice(range.clone()).chars().eq(new_text.chars()))
            .map(|(range, new_text)| {
                TextEdit::new(
                    lsp_types::Range::new(
                        offset_to_lsp_position(&text, range.start),
                        offset_to_lsp_position(&text, range.end),
                    ),
                    new_text.clone(),
                )
            })
            .collect();
        let steps = lsp_edits.len();
        apply_text_edits(state, lsp_edits, window, cx);
        steps
    })
}

/// LSP edits of `text` as sorted byte edits. Overlapping edits are an error,
/// as the protocol requires.
fn byte_edits(text: &str, edits: &[TextEdit]) -> Result<Vec<(Range<usize>, String)>> {
    let rope = Rope::from(text);
    let mut out: Vec<(Range<usize>, String)> = edits
        .iter()
        .map(|edit| {
            let start = lsp_position_to_offset(&rope, edit.range.start);
            let end = lsp_position_to_offset(&rope, edit.range.end).max(start);
            (start..end, edit.new_text.clone())
        })
        .collect();
    // Stable, so inserts at one offset keep their LSP order.
    out.sort_by_key(|(range, _)| range.start);
    if out.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err(anyhow!("the edit has overlapping ranges"));
    }
    Ok(out)
}

fn splice(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new_text) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(new_text);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// One step of a workspace edit, in protocol order.
enum Step {
    Text(PathBuf, Vec<TextEdit>),
    Resource(ResourceOp),
}

fn uri_path(uri: &Uri) -> Result<PathBuf> {
    lang_api::uri_to_path(uri).ok_or_else(|| anyhow!("not a file URI: {}", uri.as_str()))
}

fn steps(edit: WorkspaceEdit) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    match edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => {
            for edit in edits {
                steps.push(Step::Text(
                    uri_path(&edit.text_document.uri)?,
                    edit.edits.into_iter().map(plain_edit).collect(),
                ));
            }
        }
        Some(DocumentChanges::Operations(operations)) => {
            for operation in operations {
                steps.push(match operation {
                    DocumentChangeOperation::Edit(edit) => Step::Text(
                        uri_path(&edit.text_document.uri)?,
                        edit.edits.into_iter().map(plain_edit).collect(),
                    ),
                    DocumentChangeOperation::Op(op) => Step::Resource(op),
                });
            }
        }
        None => {
            let mut changes: Vec<_> = edit.changes.unwrap_or_default().into_iter().collect();
            // A stable order for a map the protocol leaves unordered.
            changes.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
            for (uri, edits) in changes {
                steps.push(Step::Text(uri_path(&uri)?, edits));
            }
        }
    }
    Ok(steps)
}

fn plain_edit(edit: OneOf<TextEdit, lsp_types::AnnotatedTextEdit>) -> TextEdit {
    match edit {
        OneOf::Left(edit) => edit,
        OneOf::Right(annotated) => annotated.text_edit,
    }
}

fn resource_op(op: &ResourceOp) -> Result<()> {
    match op {
        ResourceOp::Create(create) => {
            let path = uri_path(&create.uri)?;
            let options = create.options.as_ref();
            if path.exists() {
                if options.and_then(|o| o.ignore_if_exists) == Some(true) {
                    return Ok(());
                }
                if options.and_then(|o| o.overwrite) != Some(true) {
                    return Err(anyhow!("{} already exists", path.display()));
                }
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, "").with_context(|| format!("create {}", path.display()))
        }
        ResourceOp::Rename(rename) => {
            let (from, to) = (uri_path(&rename.old_uri)?, uri_path(&rename.new_uri)?);
            let options = rename.options.as_ref();
            if to.exists() {
                if options.and_then(|o| o.ignore_if_exists) == Some(true) {
                    return Ok(());
                }
                if options.and_then(|o| o.overwrite) != Some(true) {
                    return Err(anyhow!("{} already exists", to.display()));
                }
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&from, &to)
                .with_context(|| format!("rename {} to {}", from.display(), to.display()))
        }
        ResourceOp::Delete(delete) => {
            let path = uri_path(&delete.uri)?;
            let options = delete.options.as_ref();
            if !path.exists() {
                return if options.and_then(|o| o.ignore_if_not_exists) == Some(true) {
                    Ok(())
                } else {
                    Err(anyhow!("{} does not exist", path.display()))
                };
            }
            if path.is_dir() {
                if options.and_then(|o| o.recursive) == Some(true) {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_dir(&path)
                }
            } else {
                std::fs::remove_file(&path)
            }
            .with_context(|| format!("delete {}", path.display()))
        }
    }
}

/// Apply `edit` in protocol order: text edits to open editors or to disk,
/// and file creations, renames and deletions on disk. The text changes form
/// one undo group named `label`. Fails, without applying the rest, at the
/// first step that cannot be applied.
pub fn apply_workspace_edit(
    edit: WorkspaceEdit,
    label: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<()>> {
    let label = label.into();
    let steps = match steps(edit) {
        Ok(steps) => steps,
        Err(error) => return Task::ready(Err(error)),
    };
    window.spawn(cx, async move |cx| {
        let mut files: Vec<FileChange> = Vec::new();
        let mut result = Ok(());
        for step in steps {
            let applied = match step {
                Step::Resource(op) => cx.background_spawn(async move { resource_op(&op) }).await,
                Step::Text(path, edits) => {
                    let editor = cx.update(|_, cx| open_editor(&path, cx))?;
                    match editor {
                        Some(editor) => cx.update(|window, cx| {
                            let before = editor.read(cx).editor_state().read(cx).text().to_string();
                            let edits = byte_edits(&before, &edits)?;
                            let after = splice(&before, &edits);
                            let pending = apply_to_editor(&editor, &edits, window, cx);
                            push_change(&mut files, path, before, after, edits, pending);
                            anyhow::Ok(())
                        })?,
                        None => {
                            let disk_path = path.clone();
                            let change = cx
                                .background_spawn(async move {
                                    let before = std::fs::read_to_string(&disk_path)
                                        .with_context(|| format!("read {}", disk_path.display()))?;
                                    let edits = byte_edits(&before, &edits)?;
                                    let after = splice(&before, &edits);
                                    std::fs::write(&disk_path, &after).with_context(|| {
                                        format!("write {}", disk_path.display())
                                    })?;
                                    anyhow::Ok((before, after, edits))
                                })
                                .await;
                            change.map(|(before, after, edits)| {
                                push_change(&mut files, path, before, after, edits, 0)
                            })
                        }
                    }
                }
            };
            if let Err(error) = applied {
                result = Err(error);
                break;
            }
        }
        if !files.is_empty() {
            cx.update(|_, cx| {
                cx.default_global::<UndoJournal>().push(EditGroup {
                    label,
                    files,
                    undone: false,
                });
            })?;
        }
        result
    })
}

/// Record a file's change, merging with an earlier step on the same file.
fn push_change(
    files: &mut Vec<FileChange>,
    path: PathBuf,
    before: String,
    after: String,
    edits: Vec<(Range<usize>, String)>,
    pending: usize,
) {
    if before == after {
        return;
    }
    if let Some(file) = files.iter_mut().find(|file| file.path == path) {
        // Several edits of one file: keep the first "before" and describe
        // the whole change as one replacement of the differing middle.
        file.after = after;
        file.pending += pending;
        file.edits = vec![middle_diff(&file.before, &file.after)];
        return;
    }
    files.push(FileChange {
        path,
        before,
        after,
        edits,
        pending,
    });
}

/// The single replacement that turns `before` into `after`.
fn middle_diff(before: &str, after: &str) -> (Range<usize>, String) {
    let prefix = before
        .char_indices()
        .zip(after.chars())
        .find(|((_, a), b)| a != b)
        .map_or(before.len().min(after.len()), |((i, _), _)| i);
    let max_suffix = (before.len() - prefix).min(after.len() - prefix);
    let suffix = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>()
        .min(max_suffix);
    (
        prefix..before.len() - suffix,
        after[prefix..after.len() - suffix].to_owned(),
    )
}

/// Revert the files of `group` other than `except`: open files get the
/// inverse edit, files on disk their old text when they still hold the new.
pub(crate) fn revert_others(group: usize, except: &Path, window: &mut Window, cx: &mut App) {
    let Some(files) = cx
        .try_global::<UndoJournal>()
        .and_then(|journal| journal.groups.get(group))
        .map(|group| group.files.clone())
    else {
        return;
    };
    for file in files.into_iter().filter(|file| file.path != except) {
        match open_editor(&file.path, cx) {
            Some(editor) => {
                let text = editor.read(cx).editor_state().read(cx).text().to_string();
                if text != file.after {
                    log::warn!(
                        "{} changed since the edit; not reverted",
                        file.path.display()
                    );
                    continue;
                }
                let steps = apply_to_editor(&editor, &file.inverse(), window, cx);
                if let Some(change) = cx
                    .default_global::<UndoJournal>()
                    .file_mut(group, &file.path)
                {
                    change.pending += steps;
                }
            }
            None => {
                cx.background_spawn(async move {
                    match std::fs::read_to_string(&file.path) {
                        Ok(text) if text == file.after => {
                            if let Err(error) = std::fs::write(&file.path, &file.before) {
                                log::warn!("revert {}: {error}", file.path.display());
                            }
                        }
                        _ => log::warn!(
                            "{} changed since the edit; not reverted",
                            file.path.display()
                        ),
                    }
                })
                .detach();
            }
        }
    }
}

/// The inverse of `group`'s change to `path`, for an editor that has no
/// journal steps of its own (the file was not open when the edit ran).
pub(crate) fn inverse_for(group: usize, path: &Path, cx: &App) -> Vec<(Range<usize>, String)> {
    cx.try_global::<UndoJournal>()
        .and_then(|journal| journal.groups.get(group))
        .and_then(|group| group.files.iter().find(|file| file.path == path))
        .map(FileChange::inverse)
        .unwrap_or_default()
}

/// Apply `edits` to `editor` and count the steps toward `group`'s pending
/// steps for `path`.
pub(crate) fn apply_journaled(
    group: usize,
    path: &Path,
    editor: &Entity<FileEditor>,
    edits: &[(Range<usize>, String)],
    window: &mut Window,
    cx: &mut App,
) {
    let steps = apply_to_editor(editor, edits, window, cx);
    if let Some(change) = cx.default_global::<UndoJournal>().file_mut(group, path) {
        change.pending += steps;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_restores_before() {
        let change = FileChange {
            path: "a".into(),
            before: "let old = old + 1;".into(),
            after: "let fresh = fresh + 1;".into(),
            edits: vec![(4..7, "fresh".into()), (10..13, "fresh".into())],
            pending: 2,
        };
        assert_eq!(splice(&change.before, &change.edits), change.after);
        assert_eq!(splice(&change.after, &change.inverse()), change.before);
    }

    #[test]
    fn middle_diff_finds_the_changed_span() {
        assert_eq!(middle_diff("abcXdef", "abcYYdef"), (3..4, "YY".into()));
        assert_eq!(middle_diff("aaa", "aaaa"), (3..3, "a".into()));
        assert_eq!(middle_diff("é1é", "é2é"), (2..3, "2".into()));
    }

    #[test]
    fn overlapping_edits_are_rejected() {
        let edit = |s: u32, e: u32| {
            TextEdit::new(
                lsp_types::Range::new(
                    lsp_types::Position::new(0, s),
                    lsp_types::Position::new(0, e),
                ),
                "x".into(),
            )
        };
        assert!(byte_edits("abcdef", &[edit(0, 3), edit(2, 4)]).is_err());
        assert_eq!(
            byte_edits("abcdef", &[edit(4, 5), edit(0, 1)]).unwrap(),
            [(0..1, "x".to_owned()), (4..5, "x".to_owned())]
        );
    }

    #[test]
    fn the_journal_plans_revert_then_skip() {
        let mut journal = UndoJournal::default();
        journal.push(EditGroup {
            label: "Rename".into(),
            files: vec![FileChange {
                path: "a.rs".into(),
                before: "old".into(),
                after: "new".into(),
                edits: vec![(0..3, "new".into())],
                pending: 1,
            }],
            undone: false,
        });
        let path = Path::new("a.rs");
        assert_eq!(journal.plan_undo(path, "typed"), None);
        assert_eq!(
            journal.plan_undo(path, "new"),
            Some(UndoPlan::Revert { group: 0, own: 1 })
        );
        // Reverted from elsewhere: two steps to skip.
        journal.file_mut(0, path).unwrap().pending = 2;
        assert_eq!(
            journal.plan_undo(path, "old"),
            Some(UndoPlan::Skip { steps: 2 })
        );
        assert_eq!(journal.plan_undo(path, "old"), None);
    }
}
