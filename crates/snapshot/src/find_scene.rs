//! The usage views over the composed IDE frame of the `app` scene:
//!
//! - `find-usages`: the Find tool window with the usages of `Store`;
//! - `show-usages`: the Show Usages popup at the caret in `store.rs`;
//! - `find-in-files`: the Find in Files popup searching for "store".
//!
//! No language server runs in the scenes, so the usages of `Store` are its
//! whole-word, case-sensitive occurrences, as rust-analyzer would report
//! them in this fixture.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use find::{FindModel, Usage};
use gpui_kit::{AnyView, App, Window};
use intelicraft::Intelicraft;

fn project_root(window: &Window, cx: &App) -> Option<PathBuf> {
    Intelicraft::session(window.window_handle(), cx)
        .map(|session| session.read(cx).root().to_path_buf())
}

/// The occurrences of `Store` in the fixture.
fn usages_of_store(root: &Path) -> Vec<Usage> {
    let mut model = FindModel::new("Store");
    model.set_case_sensitive(true);
    model.set_whole_words(true);
    let mut usages = Vec::new();
    let searched = find::search_text(
        root,
        &model,
        &HashMap::new(),
        &Arc::new(AtomicBool::new(false)),
        |batch| {
            usages.extend(batch);
            true
        },
    );
    if let Err(error) = searched {
        eprintln!("snapshot: cannot search the fixture: {error:#}");
    }
    usages
}

pub fn build_find_usages(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(root) = project_root(window, cx) {
        let usages = usages_of_store(&root);
        window.defer(cx, move |window, cx| {
            find::show_usages_in_find_window("Store".into(), None, usages, window, cx);
        });
    }
    view
}

/// Opens the popup under the caret of `store.rs` once its editor is laid
/// out.
fn open_show_usages(root: PathBuf, usages: Vec<Usage>, window: &mut Window, cx: &mut App) {
    let anchor = editor::open_editor(&root.join("src/store.rs"), cx).and_then(|editor| {
        let state = editor.read(cx).editor_state().read(cx);
        let cursor = state.cursor();
        state
            .range_to_bounds(&(cursor..cursor))
            .map(|bounds| bounds.bottom_left())
    });
    match anchor {
        Some(anchor) => find::show_usages_list_popup("Store", usages, anchor, window, cx),
        None => window.on_next_frame(move |window, cx| open_show_usages(root, usages, window, cx)),
    }
}

pub fn build_show_usages(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(root) = project_root(window, cx) {
        let usages = usages_of_store(&root);
        window.defer(cx, move |window, cx| {
            open_show_usages(root, usages, window, cx)
        });
    }
    view
}

pub fn build_find_in_files(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(root) = project_root(window, cx) {
        window.defer(cx, move |window, cx| {
            let popup = find::open_find_popup_in(root, false, window, cx);
            popup.update(cx, |popup, cx| popup.set_query("store", window, cx));
        });
    }
    view
}
