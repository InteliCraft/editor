//! The tool windows that follow the active code editor.
//!
//! | View | What it is |
//! | --- | --- |
//! | [`StructureView`] | The Structure tool window (`Alt+7`): the document symbols of the active file. |
//! | [`HierarchyView`] | The Hierarchy tool window: Call Hierarchy (`Ctrl+Alt+H`) and Type Hierarchy (`Ctrl+H`). |
//! | [`ProblemsView`] | The Problems tool window (`Alt+6`): the "File" tab with the active file's diagnostics. |
//!
//! Both views draw their own tool window header and are told which
//! [`FileEditor`](editor::FileEditor) is active by their host with
//! `set_editor`. They hold the editor weakly and navigate it directly:
//! selecting a symbol or a problem moves the editor's caret.
//!
//! The Structure view asks the best [`LanguageService`](lang_api::LanguageService)
//! that answers [`Capability::DocumentSymbols`](lang_api::Capability) for the
//! file's language, from the [`ServiceRegistry`](lang_api::ServiceRegistry)
//! unless the host supplies its own lookup with
//! [`StructureView::set_service_lookup`].

mod hierarchy;
mod problems;
mod structure;

use gpui_kit::prelude::*;
use gpui_kit::{App, IntoElement, SharedString, div};
use ij_theme::ActiveIjTheme as _;

pub use hierarchy::{
    CALLEE_HIERARCHY, CALLER_HIERARCHY, HierarchyKind, HierarchyNodeId, HierarchyTree,
    HierarchyView, REFRESH as HIERARCHY_REFRESH,
    SORT_ALPHABETICALLY as HIERARCHY_SORT_ALPHABETICALLY, SUBTYPES_HIERARCHY, SUPERTYPES_HIERARCHY,
};
pub use problems::{
    AUTOSCROLL_TO_SOURCE as PROBLEMS_AUTOSCROLL_TO_SOURCE, Problem, ProblemNodeId, ProblemsTree,
    ProblemsView,
};
pub use structure::{
    AUTOSCROLL_FROM_SOURCE as STRUCTURE_AUTOSCROLL_FROM_SOURCE,
    AUTOSCROLL_TO_SOURCE as STRUCTURE_AUTOSCROLL_TO_SOURCE,
    SORT_ALPHABETICALLY as STRUCTURE_SORT_ALPHABETICALLY, ServiceLookup, StructureNodeId,
    StructureTree, StructureView,
};

/// The id of the Structure tool window, as in IntelliJ
/// (`ToolWindowId.STRUCTURE_VIEW`); `ActivateStructureToolWindow` opens it.
pub const STRUCTURE_TOOL_WINDOW: &str = "Structure";

/// The id of the Hierarchy tool window, as in IntelliJ
/// (`ToolWindowId.HIERARCHY`); Call Hierarchy and Type Hierarchy open it.
pub const HIERARCHY_TOOL_WINDOW: &str = "Hierarchy";

/// The id of the Problems tool window, as in IntelliJ
/// (`ProblemsView.ID`); `ActivateProblemsViewToolWindow` opens it.
pub const PROBLEMS_TOOL_WINDOW: &str = "Problems View";

/// The text a tree shows when it has no rows (`StatusText`): centered over
/// the tree in the inactive text color.
fn empty_text(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(cx.ij_tokens().text().info_foreground())
        .child(text.into())
}
