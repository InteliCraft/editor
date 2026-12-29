//! Find Usages, Show Usages and Find in Files, as IntelliJ IDEA's New UI
//! shows them.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`FindToolWindow`], [`UsageView`] | The Find tool window (Alt+3): one tab per search, a usage tree grouped by module, directory and file, and a preview. |
//! | [`ShowUsagesPopup`] | Show Usages (Ctrl+Alt+F7): the usages table at the caret. |
//! | [`FindPopup`] | Find in Files (Ctrl+Shift+F) and Replace in Files (Ctrl+Shift+R). |
//! | [`search_text`], [`FindModel`] | Text search over the project on the ripgrep crates. |
//!
//! Call [`init`] once after `editor::init`: it shows the editor's Find
//! Usages and Show Usages here, and handles `FindInPath`, `ReplaceInPath`,
//! `NextOccurence` and `PreviousOccurence`.

mod popup;
mod search;
mod show_usages;
mod tree;
mod usage;
mod view;
mod windows;

use actions::ActionRegistry;
use editor::UsagesMode;
use gpui_kit::App;

pub use popup::{FindPopup, open_find_popup, open_find_popup_in};
pub use search::{FindModel, FindScope, search_text};
pub use show_usages::{
    ShowUsagesPopup, open_show_usages, show_usages_list_popup, show_usages_popup,
};
pub use tree::{Grouping, UsageNode, UsageTree};
pub use usage::{Usage, usages_from_locations};
pub use view::{FIND_TOOL_WINDOW, FindToolWindow, FindToolWindowEvent, UsageSource, UsageView};
pub use windows::{
    find_tool_window, find_usages, open_tab, set_find_tool_window, show_refactoring_preview,
    show_usages_in_find_window,
};

/// Installs the usages host and the Find in Files actions.
pub fn init(cx: &mut App) {
    editor::set_usages_host(cx, |query, mode, window, cx| match mode {
        UsagesMode::Popup => show_usages_popup(query, window, cx),
        UsagesMode::CurrentFile => find_usages(query.with_scope(true, false), window, cx),
        UsagesMode::ChooseScope => {
            let position = query.anchor().unwrap_or_else(|| {
                let size = window.viewport_size();
                gpui_kit::point(size.width / 3., size.height / 5.)
            });
            ij_ui::open_context_menu(position, window, cx, |mut menu, _, _| {
                for (title, file_only, include) in [
                    ("Project Files", false, false),
                    ("Project Files Including Declaration", false, true),
                    ("Current File", true, false),
                    ("Current File Including Declaration", true, true),
                ] {
                    let query = query.clone().with_scope(file_only, include);
                    menu = menu.item(ij_ui::MenuItem::new(title).on_click(move |window, cx| {
                        find_usages(query.clone(), window, cx);
                    }));
                }
                menu
            });
        }
        _ => find_usages(query, window, cx),
    });
    cx.set_global(editor::RefactoringPreviewHost(std::rc::Rc::new(
        windows::show_refactoring_preview,
    )));
    popup::init(cx);
    let registry = ActionRegistry::global_mut(cx);
    registry.on_run("FindInPath", |window, cx| {
        open_find_popup(false, window, cx)
    });
    registry.on_run("ReplaceInPath", |window, cx| {
        open_find_popup(true, window, cx)
    });
    registry.on_run("NextOccurence", |window, cx| {
        windows::go_to_occurrence(true, window, cx)
    });
    registry.on_run("PreviousOccurence", |window, cx| {
        windows::go_to_occurrence(false, window, cx)
    });
}
