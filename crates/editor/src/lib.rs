//! The Intelicraft code editor: IntelliJ IDEA's editor look and behavior on
//! the gpui-base editing engine.
//!
//! - [`FileEditor`] is the view a workspace tab hosts: it loads and saves a
//!   file, tracks the dirty state, and emits [`FileEditorEvent`]s for the tab
//!   marker, the status bar and the breadcrumbs.
//! - Highlighting is driven by the active IntelliJ editor color scheme:
//!   tree-sitter captures and LSP semantic token types map to IntelliJ's
//!   `DefaultLanguageHighlighterColors` keys ([`highlight`]).
//! - The completion list, the documentation popup and the intentions list
//!   with its light bulb are drawn over the engine from its public popup
//!   state; so are IntelliJ's 2px caret and the full-color gutter icons
//!   (see `docs/editor-fork-gate.md`).
//! - Call [`init`] once at startup, after `ij_theme::init`.

mod annotations;
mod caret;
mod changes;
mod debug;
mod document;
mod file_editor;
mod find_settings;
mod goto;
mod goto_line;
mod grammar;
mod gutter;
pub mod highlight;
mod indent_guides;
mod inspection;
mod languages;
mod navigation;
mod options;
mod popup;
mod queries;
mod style;
mod syntax;
mod usages;
mod wasm_grammar;
mod workspace_edit;

pub use annotations::{ANNOTATE_ACTION, AnnotationLine, AnnotationMenuBuilder, GutterAnnotations};
pub use changes::{ChangeColors, ChangeKind, ChangeMarker};
pub use debug::{BreakpointState, ExecutionPoint, InlineValue};
pub use document::{LineSeparator, TextDocument};
pub use file_editor::{
    FILE_EDITOR_CONTEXT, FileEditor, FileEditorEvent, LoadState, RefactoringPreviewHost,
    SaveActions, ScrollType, TextEdit, duplicate, file_editor_actions, init_templates, join_lines,
    recently_changed, set_history_directory, set_save_actions, toggle_block_comment,
    toggle_line_comment,
};
pub use find_settings::{FindSettings, TOGGLE_SCROLL_TO_RESULTS};
pub use goto_line::{GOTO_LINE_TITLE, open_goto_line, parse_coordinates};
pub use gutter::Breakpoints;
pub use inspection::{InspectionWidget, ProblemCounts};
pub use languages::{
    PLAIN_TEXT, apply_language_editing, builtin_languages, grammar_for, language_for_file,
    language_for_path,
};
pub use navigation::{
    NavigationHistory, NavigationHost, Place, go_back, go_forward, go_to_last_edit, navigate,
    open_place, set_current_place_host, set_navigation_host,
};
pub use options::{
    DEFAULT_SOFT_WRAP_FILES, EditorOptions, StripTrailingSpaces, clean_up_on_save,
    set_editor_options, smart_home_target,
};
pub use popup::{TargetChooser, open_target_chooser};
pub use queries::{LanguageQuerySources, register_language_queries, unregister_language_queries};
pub use style::{EditorLook, EditorMetrics, LineNumbers, SeverityLook};
pub use syntax::{Breadcrumb, BreadcrumbKind};
pub use usages::{UsageQuery, UsagesHost, UsagesMode, set_usages_host, show_usages};
pub use wasm_grammar::{
    is_wasm_grammar, register_grammar_alias, register_wasm_grammar, unregister_wasm_grammar,
};
pub use workspace_edit::{
    OpenEditors, UndoJournal, apply_workspace_edit, open_editor, open_editors, track_open_editor,
};

/// Registers the built-in languages and the editor's grammar refinements.
/// Call once, after `gpui_kit::init`.
pub fn init(cx: &mut gpui_kit::App) {
    languages::register_builtin_languages(cx);
    popup::bind_chooser_keys(cx);
    actions::init(cx);
    find_settings::register(cx);
    actions::ActionRegistry::global_mut(cx).handle_in_view(
        file_editor::FILE_EDITOR_CONTEXT,
        file_editor::file_editor_actions(),
    );
    actions::ActionRegistry::global_mut(cx).handle_in_view("FileFindBar", ["Find", "Replace"]);
    cx.set_global(lang_lsp::bridge::WorkspaceEditHost(std::rc::Rc::new(
        apply_workspace_edit,
    )));
}
