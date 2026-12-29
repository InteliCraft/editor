//! Search Everywhere for Intelicraft (IntelliJ New UI).
//!
//! - [`SearchEverywhere`]: the popup with the All / Classes / Files /
//!   Symbols / Actions / Text tabs, the search field and one mixed list of
//!   results. Double
//!   Shift opens it on All, `Ctrl+Shift+A` (Find Action) on Actions,
//!   `Ctrl+Shift+N` (Go to File) on Files; reopening keeps the last pattern.
//! - [`SearchContributor`]: a source of results. Matching runs on the
//!   background executor and a keystroke cancels the previous search.
//!   Built in: [`ActionsContributor`] (registered by [`init`]),
//!   [`FilesContributor`], [`RecentFilesContributor`] and
//!   [`TextContributor`] over a [`FileProvider`] (registered by
//!   [`set_file_provider`]), and
//!   [`SymbolsContributor`] over a `lang_api::SymbolIndex`.
//! - [`RecentFilesPopup`], the `Ctrl+E` popup.
//!
//! ```no_run
//! # fn setup(cx: &mut gpui_kit::App) {
//! // after actions::init, ij_theme::init and the keymap:
//! search::init(cx);
//! // search::set_file_provider(Rc::new(MyProjectFiles), cx);
//! // search::register_contributor(Rc::new(SymbolsContributor::classes(index, navigate)), cx);
//! # }
//! ```
//!
//! `init` registers the handlers of the `SearchEverywhere`, `GotoAction`,
//! `GotoFile`, `GotoClass`, `GotoSymbol` and `RecentFiles` action ids, so the
//! keymap and the workspace's Double Shift detector reach the popup through
//! the `actions` registry.

mod contributor;
mod contributors;
mod item;
pub mod matcher;
mod popup;
mod recent;
mod state;

use std::cell::Cell;
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Focusable as _, Global, Window};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};

pub use contributor::{
    SearchContributor, SearchContributors, SearchFuture, register_contributor,
    unregister_contributor,
};
pub use contributors::{
    ActionsContributor, FileEntry, FileProvider, FilesContributor, RecentFilesContributor,
    SymbolNavigator, SymbolsContributor, TextContributor, ToolWindowEntry, symbol_icon,
};
pub use item::{CancelFlag, SearchItem, SearchQuery, SearchTab, SearchTarget};
pub use popup::{REBUILD_DELAY, SearchEverywhere};
pub use recent::RecentFilesPopup;
pub use state::{last_query, last_tab};

/// The key context of the Search Everywhere popup.
pub const KEY_CONTEXT: &str = popup::KEY_CONTEXT;

/// The action ids whose handlers [`init`] registers, with the tab each
/// opens.
pub const TAB_ACTIONS: [(&str, SearchTab); 5] = [
    ("SearchEverywhere", SearchTab::All),
    ("GotoClass", SearchTab::Classes),
    ("GotoFile", SearchTab::Files),
    ("GotoSymbol", SearchTab::Symbols),
    ("GotoAction", SearchTab::Actions),
];

/// The file provider set by [`set_file_provider`], for Recent Files.
struct FileProviderSlot(Rc<dyn FileProvider>);

impl Global for FileProviderSlot {}

/// Binds the popup keys, registers [`ActionsContributor`], and sets the
/// handlers (and, if missing, the specs) of the search action ids.
///
/// Call after `actions::init` and `ij_theme::init`. It replaces any handler
/// already set for these ids, such as the workspace's stand-in.
pub fn init(cx: &mut App) {
    actions::init(cx);
    popup::bind_keys(cx);
    recent::bind_keys(cx);
    register_contributor(Rc::new(ActionsContributor::new()), cx);

    let specs = [
        (
            "SearchEverywhere",
            "Search Everywhere",
            "Search for files, actions, classes, and symbols",
        ),
        ("GotoAction", "Find Action…", "Find an action by name"),
        ("GotoFile", "File…", "Navigate to a file by name"),
        ("GotoClass", "Class…", "Navigate to a class by name"),
        ("GotoSymbol", "Symbol…", "Navigate to a symbol by name"),
        (
            "RecentFiles",
            "Recent Files",
            "Show the files opened recently",
        ),
    ];
    let registry = ActionRegistry::global_mut(cx);
    for (id, text, description) in specs {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(id, text).with_description(description));
        }
    }
    for (id, tab) in TAB_ACTIONS {
        registry.on_run(id, move |window, cx| open_search_tab(tab, window, cx));
    }
    registry.on_run("RecentFiles", open_recent_files);
    registry.on_run("RecentChangedFiles", |window, cx| {
        show_recent(true, window, cx)
    });
}

/// Sets the project's files: registers [`FilesContributor`],
/// [`RecentFilesContributor`] and [`TextContributor`] over `provider`, and
/// lets `Ctrl+E` show its recent files.
pub fn set_file_provider(provider: Rc<dyn FileProvider>, cx: &mut App) {
    register_contributor(Rc::new(FilesContributor::new(provider.clone())), cx);
    register_contributor(Rc::new(RecentFilesContributor::new(provider.clone())), cx);
    register_contributor(Rc::new(TextContributor::new(provider.clone())), cx);
    cx.set_global(FileProviderSlot(provider));
}

/// Opens Search Everywhere on the All tab (Double Shift).
pub fn open_search_everywhere(window: &mut Window, cx: &mut App) {
    open_search_tab(SearchTab::All, window, cx);
}

/// The Search Everywhere popup open in `window`, if any.
pub fn search_everywhere_in(window: &mut Window, cx: &mut App) -> Option<Entity<SearchEverywhere>> {
    if !window.has_active_dialog(cx) {
        return None;
    }
    state::open_popup(window.window_handle(), cx)
}

/// Opens Search Everywhere on `tab` with the last pattern selected.
///
/// When the popup is already open it switches to `tab`; asking for the tab
/// it already shows toggles "Include non-project items", as pressing the
/// shortcut again does in IntelliJ.
pub fn open_search_tab(tab: SearchTab, window: &mut Window, cx: &mut App) {
    let query = last_query(cx);
    open_search_with_query(tab, query, window, cx);
}

/// Opens Search Everywhere on `tab` with `query` in the field, selected,
/// for example the editor's selected text. When the popup is already open
/// it behaves as [`open_search_tab`] and keeps its pattern.
pub fn open_search_with_query(
    tab: SearchTab,
    query: impl Into<gpui_kit::SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(view) = search_everywhere_in(window, cx) {
        view.update(cx, |view, cx| {
            if view.tab() == tab {
                let everywhere = !view.is_everywhere();
                view.set_everywhere(everywhere, cx);
            } else {
                view.set_tab(tab, window, cx);
            }
        });
        return;
    }
    let query = query.into();
    let view = cx.new(|cx| SearchEverywhere::new(tab, query, window, cx));
    let popup = *cx.ij_tokens().popup();
    let width = ij_px(cx.ij_tokens().search_everywhere().min_width(), cx);
    let top = popup::popup_top(window, cx);
    let focus_input = Cell::new(true);
    let content = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, window, cx| {
        if focus_input.replace(false) {
            let input = content.read(cx).query_input().clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        // No backdrop: IntelliJ's popup leaves the frame undimmed.
        dialog
            .w(width)
            .margin_top(top)
            .overlay(false)
            .close_button(false)
            .entrance(DialogEntrance::None)
            .p_0()
            .shadow(vec![gpui_kit::BoxShadow {
                color: popup.shadow_color().into(),
                offset: gpui_kit::point(
                    ij_px(popup.shadow_offset(), cx),
                    ij_px(popup.shadow_offset(), cx),
                ),
                blur_radius: ij_px(popup.shadow_blur(), cx),
                spread_radius: gpui_kit::px(0.),
                inset: false,
            }])
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
    view.update(cx, |view, _| view.set_dialog(dialog));
    state::set_open_popup(window.window_handle(), view.downgrade(), cx);
}

/// Opens the Recent Files popup (`Ctrl+E`). Without a [`FileProvider`] the
/// list is empty.
pub fn open_recent_files(window: &mut Window, cx: &mut App) {
    show_recent(false, window, cx)
}

fn show_recent(edited: bool, window: &mut Window, cx: &mut App) {
    let Some(provider) = cx
        .try_global::<FileProviderSlot>()
        .map(|slot| slot.0.clone())
    else {
        return;
    };
    let view = cx.new(|cx| RecentFilesPopup::new(provider, cx));
    if edited {
        view.update(cx, |popup, cx| popup.set_edited_only(true, cx));
    }
    let popup = *cx.ij_tokens().popup();
    let width = ij_px(cx.ij_tokens().switcher().width(), cx);
    let focus = Cell::new(true);
    let content = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus.replace(false) {
            content.read(cx).focus_handle(cx).focus(window, cx);
        }
        dialog
            .w(width)
            .centered()
            .overlay(false)
            .close_button(false)
            .entrance(DialogEntrance::None)
            .p_0()
            .bg(popup.background())
            .border_0()
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
}
