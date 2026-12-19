//! The Find tool window of each project window. IntelliJ registers it the
//! first time a search shows results there (`UsageViewContentManagerImpl`),
//! so its stripe button appears then.

use std::collections::HashMap;

use editor::UsageQuery;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Global, SharedString, Window};
use ij_assets::icons;
use workspace::{ToolWindowAnchor, ToolWindowDescriptor, Workspace};

use crate::usage::Usage;
use crate::view::{FIND_TOOL_WINDOW, FindToolWindow, FindToolWindowEvent, UsageSource, UsageView};

#[derive(Default)]
struct FindWindows(HashMap<AnyWindowHandle, Entity<FindToolWindow>>);

impl Global for FindWindows {}

/// The Find tool window of `window`, if a search created it.
pub fn find_tool_window(window: &Window, cx: &App) -> Option<Entity<FindToolWindow>> {
    cx.try_global::<FindWindows>()?
        .0
        .get(&window.window_handle())
        .cloned()
}

/// Uses `view` as the Find tool window of `window`, as a window without a
/// workspace (a test) needs.
pub fn set_find_tool_window(window: &Window, view: Entity<FindToolWindow>, cx: &mut App) {
    cx.default_global::<FindWindows>()
        .0
        .insert(window.window_handle(), view);
}

/// The Find tool window of `window`, registered with its workspace the
/// first time.
fn ensure_find_tool_window(window: &mut Window, cx: &mut App) -> Option<Entity<FindToolWindow>> {
    if let Some(view) = find_tool_window(window, cx) {
        return Some(view);
    }
    let workspace = Workspace::for_window(window, cx)?;
    let root = workspace.read(cx).project().root().to_path_buf();
    let view = cx.new(|cx| FindToolWindow::new(root, cx));
    let content = view.clone();
    let descriptor = ToolWindowDescriptor::new(
        FIND_TOOL_WINDOW,
        "Find",
        icons::toolwindows::FIND,
        ToolWindowAnchor::Bottom,
        move |_, _| content.clone().into(),
    )
    .own_header(true);
    workspace.update(cx, |workspace, cx| {
        workspace.register_tool_window(descriptor, window, cx)
    });
    // The last tab closed: the tool window hides.
    let handle = window.window_handle();
    let weak = workspace.downgrade();
    cx.subscribe(&view, move |_, event: &FindToolWindowEvent, cx| {
        if *event != FindToolWindowEvent::Empty {
            return;
        }
        let Some(workspace) = weak.upgrade() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            let manager = workspace.read(cx).tool_windows().clone();
            manager.update(cx, |manager, cx| manager.hide(FIND_TOOL_WINDOW, window, cx));
        });
    })
    .detach();
    set_find_tool_window(window, view.clone(), cx);
    Some(view)
}

/// Shows the Find tool window with `tab` selected and focuses its tree.
fn activate(tab: &Entity<UsageView>, window: &mut Window, cx: &mut App) {
    if let Some(workspace) = Workspace::for_window(window, cx) {
        let manager = workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.activate(FIND_TOOL_WINDOW, window, cx)
        });
    }
    let focus = tab.read(cx).tree().read(cx).focus_handle().clone();
    window.focus(&focus, cx);
}

/// Find Usages (Alt+F7): a new Find tool window tab with the usages of
/// `query`.
pub fn find_usages(query: UsageQuery, window: &mut Window, cx: &mut App) {
    open_tab(UsageSource::References(query), window, cx);
}

/// A new Find tool window tab searching `source`.
pub fn open_tab(
    source: UsageSource,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<UsageView>> {
    let view = ensure_find_tool_window(window, cx)?;
    let tab = view.update(cx, |view, cx| view.add_search(source, window, cx));
    activate(&tab, window, cx);
    Some(tab)
}

/// A Find tool window tab searching `source`: a new one with `new_tab`,
/// else the selected search tab, reused.
pub fn open_search(
    source: UsageSource,
    new_tab: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<UsageView>> {
    if new_tab {
        return open_tab(source, window, cx);
    }
    let view = ensure_find_tool_window(window, cx)?;
    let tab = view.update(cx, |view, cx| view.replace_search(source, window, cx));
    activate(&tab, window, cx);
    Some(tab)
}

/// The usages of `symbol` found already, in a new tab, as Show Usages'
/// "Open in Find Window" does; Rerun searches again with `query`.
pub fn show_usages_in_find_window(
    symbol: SharedString,
    query: Option<UsageQuery>,
    usages: Vec<Usage>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(view) = ensure_find_tool_window(window, cx) else {
        return;
    };
    let tab = view.update(cx, |view, cx| {
        view.add_usages(symbol, query, usages, window, cx)
    });
    activate(&tab, window, cx);
}

/// Next or Previous Occurrence outside the Find tool window: in its
/// selected tab.
pub(crate) fn go_to_occurrence(forward: bool, window: &mut Window, cx: &mut App) {
    let Some(tab) = find_tool_window(window, cx).and_then(|view| view.read(cx).selected_tab(cx))
    else {
        return;
    };
    tab.update(cx, |tab, cx| tab.go_to_occurrence(forward, window, cx));
}

/// The locations a workspace edit changes, for its preview.
fn edit_locations(edit: &lsp_types::WorkspaceEdit) -> Vec<lsp_types::Location> {
    use lsp_types::{DocumentChangeOperation, DocumentChanges, Location, OneOf};
    let mut locations = Vec::new();
    for (uri, edits) in edit.changes.iter().flatten() {
        locations.extend(edits.iter().map(|e| Location::new(uri.clone(), e.range)));
    }
    let document_edits: Vec<_> = match &edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => edits.iter().collect(),
        Some(DocumentChanges::Operations(operations)) => operations
            .iter()
            .filter_map(|operation| match operation {
                DocumentChangeOperation::Edit(edit) => Some(edit),
                DocumentChangeOperation::Op(_) => None,
            })
            .collect(),
        None => Vec::new(),
    };
    for document in document_edits {
        let uri = &document.text_document.uri;
        locations.extend(document.edits.iter().map(|edit| {
            let range = match edit {
                OneOf::Left(edit) => edit.range,
                OneOf::Right(annotated) => annotated.text_edit.range,
            };
            Location::new(uri.clone(), range)
        }));
    }
    locations
}

/// The Rename dialog's Preview: a Find tool window tab listing what `edit`
/// changes, with Do Refactor and Cancel (`BaseRefactoringProcessor.previewRefactoring`).
pub fn show_refactoring_preview(
    edit: lsp_types::WorkspaceEdit,
    label: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let usages = crate::usage::usages_from_locations(edit_locations(&edit), cx);
    let Some(view) = ensure_find_tool_window(window, cx) else {
        return;
    };
    let tab = view.update(cx, |view, cx| {
        view.add_usages(label.clone(), None, usages, window, cx)
    });
    tab.update(cx, |tab, cx| tab.set_refactoring(edit, label, cx));
    activate(&tab, window, cx);
}
