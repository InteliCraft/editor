//! [`FileEditor`]: one file open in the IntelliJ-look code editor.

use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use actions::RunAction;
use anyhow::{Context as _, Result, anyhow};
use gpui_kit::base::input::{
    Diagnostic, DiagnosticSeverity, Editor, EditorState, Enter, Escape, FoldPlaceholderRenderer,
    GutterColumn, GutterDecoration, GutterDecorationCollection, IndentInline, InputEditsEvent,
    InputEvent, InputHitArea, LineDecorationCollection, MoveHome, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Rope, RopeExt as _, TabSize, TextDecoration,
    TextDecorationCollection, ToggleCodeActions, Undo,
};
use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Edges, Entity, EventEmitter, FocusHandle, Focusable,
    FontFeatures, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Task, Window,
    canvas, div, fill, point, size,
};
use ij_assets::{IconKey, IjIcon};
use ij_theme::{ActiveIjTheme as _, ij_px};
use lang_api::{DocumentId, LanguageConfig, SharedLanguageService};
use lang_lsp::EditorLspAttachment;

use crate::caret::{CaretBlink, CaretLook, caret_overlay};
use crate::changes::ChangeMarker;
use crate::debug::{
    BreakpointState, DebugMarks, ExecutionPoint, InlineValue, inline_values_overlay,
};
use crate::document::{LineSeparator, TextDocument};
use crate::gutter::{
    BreakpointRows, Breakpoints, GutterBackground, LineMarkerArea, gutter_marks, gutter_overlay,
};
use crate::indent_guides::{IndentGuideLook, indent_guides_overlay};
use crate::inspection::{InspectionWidget, ProblemCounts};
use crate::languages;
use crate::popup::{
    DocumentationView, EditorPopups, IntentionsView, LookupView, Placement, anchored_popup,
    bulb_icon, install_action_handler, new_popups,
};
use crate::style::{EditorLook, EditorMetrics, LineNumberLane, center_scroll_top};
use crate::syntax::{Breadcrumb, SyntaxTree};

mod edit_actions;
mod find_bar;
mod format;
mod history;
mod insight;
mod parameter_info;
mod quick_definition;
mod refactor_this;
mod rename;
mod split;
mod templates;
pub use history::{recently_changed, set_history_directory};
pub use templates::init_templates;

pub use edit_actions::{
    TextEdit, duplicate, join_lines, toggle_block_comment, toggle_line_comment,
};
pub use format::{SaveActions, set_save_actions};

/// The key context of a [`FileEditor`]'s element.
pub const FILE_EDITOR_CONTEXT: &str = "FileEditor";

/// The action ids a [`FileEditor`] runs from its own `RunAction` listener:
/// enabled in menus while focus is in an editor.
pub fn file_editor_actions() -> impl Iterator<Item = &'static str> {
    [
        "LocalHistory.ShowHistory",
        "InsertLiveTemplate",
        "SaveFileAsTemplate",
        "CodeCompletion",
        "ShowIntentionActions",
        "GotoLine",
        "QuickJavaDoc",
        "GotoDeclaration",
        "GotoImplementation",
        "GotoTypeDeclaration",
        "GotoSuperMethod",
        "FindUsages",
        "ShowUsages",
        "HighlightUsagesInFile",
        "FindUsagesInFile",
        "ShowSettingsAndFindUsages",
        "GotoNextElementUnderCaretUsage",
        "GotoPrevElementUnderCaretUsage",
    ]
    .into_iter()
    .chain(insight::ACTIONS.iter().copied())
    .chain(edit_actions::ACTIONS.iter().copied())
}
use insight::CodeInsight;
pub use insight::RefactoringPreviewHost;

/// What a [`FileEditor`] reports to the views around it: the tab (dirty
/// marker), the status bar (caret position, problems), the breadcrumbs.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum FileEditorEvent {
    /// The file finished loading.
    Loaded,
    /// The file could not be read or decoded.
    LoadFailed { message: SharedString },
    /// The text started or stopped differing from the file on disk.
    DirtyChanged { dirty: bool },
    /// The text changed, by an edit or a reload. Sent for every change;
    /// listeners debounce.
    Edited,
    /// The text was written to disk.
    Saved,
    /// Writing the file failed.
    SaveFailed { message: SharedString },
    /// The caret moved, as the status bar shows it: one-based line and
    /// column.
    CaretMoved { line: usize, column: usize },
    /// The problem counts changed.
    ProblemsChanged { counts: ProblemCounts },
    /// A breakpoint was added or removed.
    BreakpointsChanged,
    /// A line marker (see [`FileEditor::set_line_markers`]) was clicked:
    /// its zero-based row and icon, and the click's window position, where
    /// IntelliJ opens the marker's popup.
    LineMarkerClicked {
        row: usize,
        icon: IconKey,
        position: gpui_kit::Point<Pixels>,
    },
    /// A VCS change marker (see [`FileEditor::set_change_markers`]) was
    /// clicked: the marker as set, its byte range now (it follows edits),
    /// and the click's window position, where IntelliJ opens the change
    /// popup.
    ChangeMarkerClicked {
        marker: ChangeMarker,
        range: Range<usize>,
        position: gpui_kit::Point<Pixels>,
    },
    /// The annotation of a zero-based row (see
    /// [`FileEditor::set_annotations`]) was clicked.
    AnnotationClicked { row: usize },
}

/// Whether the file's contents are available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// Reading the file in the background.
    Loading,
    /// The text is in the editor.
    Loaded,
    /// The file could not be opened.
    Failed(SharedString),
}

/// How [`FileEditor::navigate_with`] scrolls to the caret line
/// (`ScrollType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollType {
    /// A third of the way down the editor (`ScrollType.CENTER`).
    Center,
    /// Only when the line is out of view, then as [`Self::Center`]
    /// (`ScrollType.MAKE_VISIBLE`).
    MakeVisible,
}

/// One file in the code editor.
///
/// The view owns the gpui-base [`EditorState`] and everything IntelliJ adds
/// around it: scheme-driven highlighting, the gutter with line numbers, fold
/// markers and breakpoints, diagnostics with the error stripe and the
/// inspection widget, matched braces, and the right margin.
pub struct FileEditor {
    pub(crate) state: Entity<EditorState>,
    syntax: SyntaxTree,
    pub(crate) path: Option<PathBuf>,
    language: Option<LanguageConfig>,
    document: TextDocument,
    saved_text: Rope,
    views: Rc<split::DocumentViews>,
    dirty: bool,
    load_state: LoadState,
    caret: (usize, usize),
    pub(crate) look: EditorLook,
    breakpoints: Breakpoints,
    breakpoint_rows: BreakpointRows,
    /// What a debugger shows here: the execution point, inline values and
    /// breakpoint states.
    debug: DebugMarks,
    /// The execution line's text color, when the scheme gives one.
    execution_text: TextDecorationCollection,
    problems: ProblemCounts,
    diagnostics_signature: u64,
    brace_decorations: TextDecorationCollection,
    selection_mirror: RangeDecorationCollection,
    selection: Vec<Range<usize>>,
    diagnostic_decorations: TextDecorationCollection,
    error_stripe: OverviewRulerDecorationCollection,
    _line_marker_area: LineDecorationCollection,
    line_number_lane: LineNumberLane,
    line_markers: Vec<(usize, IconKey)>,
    change_markers: Vec<ChangeMarker>,
    change_gutter: GutterDecorationCollection,
    change_ruler: OverviewRulerDecorationCollection,
    caret_blink: Entity<CaretBlink>,
    /// Whether the text is soft-wrapped (Settings › Editor › General).
    soft_wrap: bool,
    popups: Entity<EditorPopups>,
    /// The intention light bulb: its row and icon.
    bulb: Option<(usize, IconKey)>,
    /// The caret the light bulb was last looked for at.
    probed_caret: Option<(usize, usize)>,
    /// A navigation whose `ScrollType.CENTER` scroll waits for a layout.
    /// A scroll to the caret line waiting for the layout.
    pending_scroll: Option<ScrollType>,
    /// The zero-based row the pending scroll shows, when it is not the
    /// caret's.
    pending_scroll_row: Option<usize>,
    /// The find bar's query the editor last saw, to notice typing in it.
    search_query: String,
    find_bar: Option<find_bar::FindBar>,
    /// What the gutter's margin gains so that the text starts on a whole
    /// pixel: IntelliJ's gutter areas are whole pixels wide, while the
    /// engine's icon column is a fraction of the line height.
    gutter_snap: Pixels,
    _intentions_probe: Task<()>,
    pub(crate) lsp: Option<EditorLspAttachment>,
    _load: Option<Task<()>>,
    /// Text columns before the line numbers, such as VCS annotations.
    annotations: Option<crate::GutterAnnotations>,
    /// Whether there are annotations, for the gutter menu's check mark.
    annotated: Rc<std::cell::Cell<bool>>,
    /// Undo actions this editor dispatched itself to replay journal steps;
    /// they go straight to the engine.
    replaying_undos: usize,
    /// A navigation waiting for the file to load.
    pending_position: Option<lsp_types::Position>,
    /// The window the editor is in, for work that finishes later (actions
    /// on save).
    window: gpui_kit::AnyWindowHandle,
    /// Rename, Parameter Info, Quick Definition, Refactor This and the
    /// error hint.
    insight: CodeInsight,
    /// Usage highlights under the caret and of Highlight Usages in File.
    pub(crate) usages: crate::usages::UsageHighlights,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FileEditorEvent> for FileEditor {}

impl FileEditor {
    /// An editor for the file at `path`. The file loads in the background;
    /// [`FileEditorEvent::Loaded`] or [`FileEditorEvent::LoadFailed`] follows.
    pub fn open(path: impl Into<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open_path(path.into(), false, window, cx)
    }

    /// Opens a tab in the current window, sharing edits with any other
    /// registered tab for this path. Standalone previews use [`Self::open`].
    pub fn open_tab(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open_path(path, true, window, cx)
    }

    fn open_path(path: PathBuf, tab: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = languages::language_for_path(&path, cx);
        let mut this = Self::build(Some(path.clone()), language, window, cx);
        if !tab || !this.join_views(window, cx) {
            this.load(path, window, cx);
        }
        this
    }

    fn load(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.load_state = LoadState::Loading;
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { TextDocument::read(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.finish_load(result, window, cx));
        }));
    }

    /// Retarget this view without reloading edits or resetting its undo history.
    pub fn follow_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self._load = None;
        self.detach_language_service(cx);
        self.path = Some(path.clone());
        self.refresh_language(cx);
        self.sync_options(window, cx);
        if self.load_state == LoadState::Loaded {
            // FileTab also reattaches language services on a reload.
            cx.emit(FileEditorEvent::Loaded);
        } else {
            self.load(path, window, cx);
        }
    }

    /// Reloads the file after it changed on disk, as IntelliJ's
    /// `FileDocumentManagerImpl.reloadFromDisk` does for a document without
    /// unsaved changes: the caret stays at its offset (or the end), and an
    /// editor with unsaved changes is left alone.
    pub fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dirty() || self.load_state != LoadState::Loaded {
            return;
        }
        let Some(path) = self.path().map(Path::to_owned) else {
            return;
        };
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { TextDocument::read(&path) })
                .await;
            let Ok(document) = result else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // Typed into meanwhile, or already the same text.
                let text = document.text();
                if this.is_dirty() || this.saved_text == text {
                    return;
                }
                let mut caret = this.state.read(cx).cursor().min(text.len());
                while !text.is_char_boundary(caret) {
                    caret -= 1;
                }
                this.finish_load(Ok(document), window, cx);
                this.select(caret..caret, cx);
            });
        }));
    }

    /// An editor for text that is already in memory. `path` names the file
    /// it would be saved to and picks the language; `None` makes it an
    /// unsaved buffer in plain text.
    pub fn from_text(
        path: Option<PathBuf>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language = path
            .as_deref()
            .and_then(|path| languages::language_for_path(path, cx));
        let mut this = Self::build(path, language, window, cx);
        this.finish_load(Ok(TextDocument::new(text)), window, cx);
        this
    }

    fn build(
        path: Option<PathBuf>,
        language: Option<LanguageConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let syntax = SyntaxTree::default();
        let annotated = Rc::new(std::cell::Cell::new(false));
        let grammar = languages::grammar_for(language.as_ref()).to_owned();
        let tab_size = language_tab_size(language.as_ref(), cx);
        let options = crate::EditorOptions::get(cx);
        let soft_wrap = options.soft_wraps(path.as_deref());
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .searchable(true)
                .language(grammar)
                .line_number(true)
                .folding(true)
                // The editor paints IntelliJ's indent guides itself
                // (`indent_guides_overlay`).
                .indent_guides(false)
                .soft_wrap(soft_wrap)
                .show_whitespaces(false)
                .active_line_only_when_focused(false)
                .tab_size(tab_size)
                // From the text outward, as the New UI lays the gutter out
                // (`EditorGutterLayout.createNewUILayout`): the VCS change
                // markers in the last area before the text
                // (`LineStatusMarkerDrawUtil.getGutterArea`), the folding
                // area, the line marker icons, then the line numbers.
                .gutter_order([
                    GutterColumn::Decorations,
                    GutterColumn::FoldIcons,
                    GutterColumn::Icons,
                    GutterColumn::LineNumbers,
                ]);
            state.set_highlighter_factory(syntax.factory(), cx);
            let input = cx.weak_entity();
            let gutter_annotated = annotated.clone();
            state.on_context_menu(Rc::new(move |_, capabilities, position, window, cx| {
                // The gutter has its own menu (`EditorGutterPopupMenu`).
                let on_gutter = input
                    .upgrade()
                    .and_then(|input| input.read(cx).hit_test(position))
                    .is_some_and(|hit| matches!(hit.area, InputHitArea::Gutter { .. }));
                if on_gutter {
                    if let Some(menu) = crate::annotations::gutter_menu(gutter_annotated.get(), cx)
                    {
                        menu.show(position, window, cx);
                    }
                    return;
                }
                // Plugin actions added to `EditorPopupMenu`: "first" ones
                // above the built-in items, the rest below them.
                let (first, rest) = plugin_menu_items(actions::EDITOR_POPUP_MENU, cx);
                ij_ui::open_context_menu(position, window, cx, move |mut menu, _, cx| {
                    for (text, action) in first {
                        menu = menu.item(ij_ui::MenuItem::new(text).action(action));
                    }
                    menu = editor_popup_menu(menu.separator(), capabilities, cx);
                    menu = menu.separator();
                    for (text, action) in rest {
                        menu = menu.item(ij_ui::MenuItem::new(text).action(action));
                    }
                    menu
                });
            }));
            state
        });

        let look = EditorLook::resolve(cx);
        install_fold_placeholder(&state, &look, &syntax, cx);
        let breakpoint_rows = BreakpointRows::default();
        let debug = DebugMarks::default();
        let editor_tokens = *cx.ij_tokens().code_editor();
        let caret_blink = cx.new(|_| CaretBlink::new(options.blink_period()));
        let popups = new_popups(
            Duration::from_millis(editor_tokens.tooltip_delay_ms().max(0) as u64),
            cx.weak_entity(),
            cx,
        );
        install_action_handler(&state, &popups, cx);
        // Go to Declaration in another file: open it through the host and
        // remember the caret for Back.
        let this = cx.weak_entity();
        state.update(cx, |state, _| {
            state.lsp_mut().show_document = Some(Rc::new(move |params, window, cx| {
                let Some(path) = lang_api::uri_to_path(&params.uri) else {
                    return false;
                };
                let from = this.upgrade().and_then(|this| this.read(cx).place(cx));
                let position = params
                    .selection
                    .map(|range| range.start)
                    .unwrap_or_default();
                crate::navigate(from, &crate::Place { path, position }, window, cx).is_some()
            }));
        });
        let focus = state.focus_handle(cx);
        let execution_text = state.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        let (
            line_marker_area,
            brace_decorations,
            diagnostic_decorations,
            selection_mirror,
            error_stripe,
            change_gutter,
            change_ruler,
        ) = state.update(cx, |state, cx| {
            (
                state
                    .create_line_decorations_collection(Rc::new(LineMarkerArea(debug.clone())), cx),
                state.create_decorations_collection(Vec::new(), cx),
                state.create_decorations_collection(Vec::new(), cx),
                state.create_range_decorations_collection(Vec::new(), cx),
                state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                {
                    state.set_gutter_decorations_width(
                        EditorMetrics::resolve(cx).change_marker_width(),
                        cx,
                    );
                    state.create_gutter_decorations_collection(Vec::new(), cx)
                },
                state.create_overview_ruler_decorations_collection(Vec::new(), cx),
            )
        });

        let subscriptions = vec![
            cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_dirty(cx);
                    cx.emit(FileEditorEvent::Edited);
                }
            }),
            cx.subscribe_in(
                &state,
                window,
                |this, _, event: &InputEditsEvent, window, cx| {
                    this.on_edits(event, cx);
                    this.mirror_edits(event, window, cx);
                },
            ),
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.on_state_changed(cx);
                this.sync_find_bar(window, cx);
                if this.probed_caret != Some(this.caret) {
                    this.probed_caret = Some(this.caret);
                    this.probe_intentions(window, cx);
                    this.schedule_caret_highlights(window, cx);
                }
            }),
            cx.observe_global::<Theme>(|this, cx| this.sync_look(cx)),
            cx.observe_global_in::<crate::EditorOptions>(window, |this, window, cx| {
                this.sync_options(window, cx)
            }),
            cx.observe(&caret_blink, |_, _, cx| cx.notify()),
            cx.observe(&popups, |_, _, cx| cx.notify()),
            cx.on_focus(&focus, window, |this, _, cx| {
                this.caret_blink.update(cx, |blink, cx| blink.start(cx));
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.caret_blink.update(cx, |blink, cx| blink.stop(cx));
            }),
        ];

        let usages = crate::usages::UsageHighlights::new(&state, cx);
        Self {
            state,
            syntax,
            path,
            language,
            document: TextDocument::new(""),
            saved_text: Rope::new(),
            views: Rc::default(),
            dirty: false,
            load_state: LoadState::Loaded,
            caret: (1, 1),
            look,
            breakpoints: Breakpoints::default(),
            breakpoint_rows,
            debug,
            execution_text,
            problems: ProblemCounts::default(),
            diagnostics_signature: 0,
            brace_decorations,
            selection_mirror,
            selection: Vec::new(),
            diagnostic_decorations,
            error_stripe,
            _line_marker_area: line_marker_area,
            line_number_lane: LineNumberLane::default(),
            line_markers: Vec::new(),
            change_markers: Vec::new(),
            change_gutter,
            change_ruler,
            caret_blink,
            soft_wrap,
            popups,
            bulb: None,
            probed_caret: None,
            pending_scroll: None,
            pending_scroll_row: None,
            search_query: String::new(),
            find_bar: None,
            gutter_snap: Pixels::ZERO,
            _intentions_probe: Task::ready(()),
            lsp: None,
            _load: None,
            annotations: None,
            annotated,
            replaying_undos: 0,
            pending_position: None,
            window: window.window_handle(),
            insight: CodeInsight::default(),
            usages,
            _subscriptions: subscriptions,
        }
    }

    fn finish_load(
        &mut self,
        result: Result<TextDocument>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(document) => {
                let text = document.text().to_owned();
                self.state
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                self.saved_text = self.state.read(cx).text().clone();
                self.document = document;
                self.load_state = LoadState::Loaded;
                if self.language.is_none() && self.path.is_some() {
                    // The first line may name the language.
                    self.refresh_language(cx);
                }
                self.update_dirty(cx);
                if let Some(position) = self.pending_position.take() {
                    self.navigate_to_position(position, cx);
                }
                cx.emit(FileEditorEvent::Loaded);
            }
            Err(error) => {
                let message: SharedString = format!("{error:#}").into();
                self.load_state = LoadState::Failed(message.clone());
                cx.emit(FileEditorEvent::LoadFailed { message });
            }
        }
        cx.notify();
    }

    /// Whether the text is soft-wrapped: Settings › Editor › General ›
    /// Soft Wraps, by file name.
    pub fn is_soft_wrapped(&self) -> bool {
        self.soft_wrap
    }

    /// How often the caret blinks; zero when it does not.
    pub fn caret_blink_period(&self, cx: &App) -> Duration {
        self.caret_blink.read(cx).period()
    }

    /// The engine state: text, selections, folding, LSP providers.
    pub fn editor_state(&self) -> &Entity<EditorState> {
        &self.state
    }

    /// The file path, `None` for an unsaved buffer.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file name, as the editor tab shows it.
    pub fn title(&self) -> SharedString {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned().into())
            .unwrap_or_else(|| "untitled".into())
    }

    /// The file's language, if a registered language claims it.
    pub fn language(&self) -> Option<&LanguageConfig> {
        self.language.as_ref()
    }

    /// Picks the file's language again from the registered languages, as
    /// after a plugin adds or removes a grammar: the text is highlighted
    /// with the grammar the file's language has now, or as plain text when
    /// it has none any more.
    ///
    /// A file no path pattern claims is matched by its first line too (a
    /// language's first-line pattern, such as a shebang).
    pub fn refresh_language(&mut self, cx: &mut Context<Self>) {
        let language = self.path.as_deref().and_then(|path| {
            let state = self.state.read(cx);
            let text = state.text();
            let first_line = text.slice_line(0).to_string();
            languages::language_for_file(path, &first_line, cx)
        });
        let grammar = languages::grammar_for(language.as_ref()).to_owned();
        let tab_size = language_tab_size(language.as_ref(), cx);
        self.language = language;
        // A plugin grammar registered again under the same name is a new
        // parser, so its files parse again too.
        let reparse = crate::is_wasm_grammar(&grammar);
        self.state.update(cx, |state, cx| {
            if reparse || state.language_name() != grammar.as_str() {
                state.set_highlighter(grammar, cx);
            }
            let current = state.indent_tab_size();
            if (current.tab_size, current.hard_tabs) != (tab_size.tab_size, tab_size.hard_tabs) {
                state.set_tab_size(tab_size, cx);
            }
        });
        cx.notify();
    }

    /// The symbols of the file by its grammar's `outline.scm`, nested, as a
    /// language server's document symbols: what Structure shows when no
    /// language server gives symbols. `None` when the grammar has no
    /// outline query.
    pub fn outline_symbols(&self, cx: &App) -> Option<Vec<lsp_types::DocumentSymbol>> {
        let items = self.syntax.outline()?;
        let text = self.state.read(cx).text().clone();
        Some(nest_outline(&items, &text))
    }

    /// Whether the file has finished loading.
    pub fn load_state(&self) -> &LoadState {
        &self.load_state
    }

    /// Whether the text differs from the file on disk.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The line separator the file is saved with.
    pub fn line_separator(&self) -> LineSeparator {
        self.document.separator()
    }

    /// Changes the separator used on the next save, and marks the file
    /// modified, as IntelliJ's status bar separator switch does.
    pub fn set_line_separator(&mut self, separator: LineSeparator, cx: &mut Context<Self>) {
        if self.document.separator() != separator {
            for view in self.other_views(cx) {
                view.update(cx, |view, cx| {
                    view.document.set_separator(separator);
                    view.saved_text = Rope::new();
                    view.update_dirty(cx);
                });
            }
            self.document.set_separator(separator);
            // The bytes on disk no longer match.
            self.saved_text = Rope::new();
            self.update_dirty(cx);
        }
    }

    /// The caret, as the status bar shows it: one-based line and column.
    pub fn caret(&self) -> (usize, usize) {
        self.caret
    }

    /// The problem counts shown by the inspection widget.
    pub fn problems(&self) -> ProblemCounts {
        self.problems
    }

    /// The scopes around the caret, outermost first, for the breadcrumbs bar.
    pub fn breadcrumbs(&self, cx: &App) -> Vec<Breadcrumb> {
        self.syntax.breadcrumbs(self.state.read(cx).cursor())
    }

    /// The bracket at the caret and its partner, as the matched brace
    /// highlight shows them: from the grammar's `brackets.scm`, else the
    /// `()`, `[]` and `{}` of the tree.
    pub fn matching_brackets(&self, cx: &App) -> Option<(Range<usize>, Range<usize>)> {
        self.syntax.matching_brackets(self.state.read(cx).cursor())
    }

    /// The highlight capture names the file's grammar gives its text, by
    /// byte range (`tag`, `property`, `string`…): the runs the scheme
    /// colors. Empty when no grammar highlights the file.
    pub fn highlight_captures(&self) -> Vec<(std::ops::Range<usize>, SharedString)> {
        self.syntax.highlight_captures()
    }

    /// The zero-based rows with a breakpoint.
    pub fn breakpoint_rows(&self, cx: &App) -> Vec<usize> {
        self.breakpoints.rows(self.state.read(cx).text())
    }

    /// Adds or removes the breakpoint on a zero-based row.
    pub fn toggle_breakpoint(&mut self, row: usize, cx: &mut Context<Self>) {
        let text = self.state.read(cx).text().clone();
        self.breakpoints.toggle(row, &text);
        self.sync_breakpoints(&text, cx);
        cx.emit(FileEditorEvent::BreakpointsChanged);
    }

    fn sync_breakpoints(&mut self, text: &Rope, cx: &mut Context<Self>) {
        let rows = self.breakpoints.rows(text);
        self.debug.set_breakpoint_rows(rows.clone());
        self.breakpoint_rows.set(rows);
        self.state.update(cx, |_, cx| cx.notify());
    }

    // What a debugger shows in the editor (see `debug.rs`).

    /// Shows where a debugger is stopped in this file, or clears it: the
    /// line highlight and the gutter arrow. It does not move the caret;
    /// follow it with [`Self::navigate_to`] to scroll there.
    pub fn set_execution_point(&mut self, point: Option<ExecutionPoint>, cx: &mut Context<Self>) {
        if self.debug.set_execution(point) {
            self.sync_execution_text(cx);
            self.state.update(cx, |_, cx| cx.notify());
            cx.notify();
        }
    }

    /// Colors the execution line's text when the scheme's attributes have
    /// a foreground (the light schemes draw it white on dark blue).
    fn sync_execution_text(&mut self, cx: &mut Context<Self>) {
        let decorations = self
            .debug
            .execution()
            .and_then(|point| {
                let key = if point.is_top_frame() {
                    "EXECUTIONPOINT_ATTRIBUTES"
                } else {
                    "NOT_TOP_FRAME_ATTRIBUTES"
                };
                let color = cx.ij_theme().scheme().attributes(key)?.foreground()?;
                let text = self.state.read(cx).text();
                if point.row() >= text.lines_len() {
                    return None;
                }
                let range = text.line_start_offset(point.row())..text.line_end_offset(point.row());
                let style = gpui_kit::HighlightStyle {
                    color: Some(color.into()),
                    ..gpui_kit::HighlightStyle::default()
                };
                Some(vec![TextDecoration::new(range, style)])
            })
            .unwrap_or_default();
        self.execution_text.set(decorations, cx);
    }

    /// The execution point, as [`Self::set_execution_point`] set it.
    pub fn execution_point(&self) -> Option<ExecutionPoint> {
        self.debug.execution()
    }

    /// Sets the values drawn after line ends (`name: value`), in order
    /// within a line.
    pub fn set_inline_values(
        &mut self,
        values: impl IntoIterator<Item = InlineValue>,
        cx: &mut Context<Self>,
    ) {
        if self.debug.set_inline(values.into_iter().collect()) {
            cx.notify();
        }
    }

    /// The inline values, as [`Self::set_inline_values`] set them.
    pub fn inline_values(&self) -> Vec<InlineValue> {
        self.debug.inline()
    }

    /// Sets how the breakpoints on the given zero-based rows are drawn;
    /// the others are drawn as [`BreakpointState::Set`]. The caller sets
    /// them again when the breakpoints move
    /// ([`FileEditorEvent::BreakpointsChanged`]).
    pub fn set_breakpoint_states(
        &mut self,
        states: impl IntoIterator<Item = (usize, BreakpointState)>,
        cx: &mut Context<Self>,
    ) {
        if self.debug.set_states(states.into_iter().collect()) {
            self.state.update(cx, |_, cx| cx.notify());
            cx.notify();
        }
    }

    /// How the breakpoint on `row` is drawn.
    pub fn breakpoint_state(&self, row: usize) -> BreakpointState {
        self.debug.state(row)
    }

    /// The byte offset where a zero-based row starts, for
    /// [`Self::navigate_to`].
    pub fn row_start_offset(&self, row: usize, cx: &App) -> usize {
        let text = self.state.read(cx).text();
        text.line_start_offset(row.min(text.lines_len().saturating_sub(1)))
    }

    /// The byte offset of a zero-based row and column, the column clamped
    /// to the row's length.
    pub fn row_column_offset(&self, row: usize, column: usize, cx: &App) -> usize {
        let text = self.state.read(cx).text();
        let row = row.min(text.lines_len().saturating_sub(1));
        let start = text.line_start_offset(row);
        let end = text.line_end_offset(row);
        let line = text.slice(start..end).to_string();
        // Columns count characters, as IntelliJ's do.
        start
            + line
                .char_indices()
                .nth(column)
                .map_or(line.len(), |(ix, _)| ix)
    }

    /// Replaces the selection (byte offsets; the caret goes to its end).
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.set_selected_range(range, cx));
        // Also reached through the state observer; doing it now covers a
        // caller still constructing this view, whose observers are not live.
        self.on_state_changed(cx);
    }

    /// Navigates to a byte offset: moves the caret there and scrolls the
    /// caret line to IntelliJ's center (`OpenFileDescriptor.navigateInEditor`
    /// ends in `scrollToCaret(ScrollType.CENTER)`), a third of the way down
    /// the editor.
    pub fn navigate_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.navigate_with(offset, ScrollType::Center, cx);
    }

    /// Navigates to an LSP position (UTF-16 column), now or once the file
    /// has loaded.
    pub fn navigate_to_position(&mut self, position: lsp_types::Position, cx: &mut Context<Self>) {
        if self.load_state != LoadState::Loaded {
            self.pending_position = Some(position);
            return;
        }
        let offset = lang_lsp::bridge::lsp_position_to_offset(self.state.read(cx).text(), position);
        self.navigate_to(offset, cx);
    }

    /// The caret as a navigation place, for Back and Forward.
    pub fn place(&self, cx: &App) -> Option<crate::Place> {
        let path = self.path.clone()?;
        let state = self.state.read(cx);
        let position = lang_lsp::bridge::offset_to_lsp_position(state.text(), state.cursor());
        Some(crate::Place { path, position })
    }

    /// Moves the caret to a byte offset and scrolls as `scroll` says: the
    /// debugger shows the top frame's line with [`ScrollType::MakeVisible`]
    /// (`ExecutionPointHighlighter`), other frames centered.
    pub fn navigate_with(&mut self, offset: usize, scroll: ScrollType, cx: &mut Context<Self>) {
        self.select(offset..offset, cx);
        self.pending_scroll = Some(scroll);
        cx.notify();
    }

    /// Applies a pending [`Self::navigate_with`] scroll once the engine has
    /// laid the text out; before that it asks for another frame.
    fn center_caret_line(
        &mut self,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.read(cx);
        let viewport = state.input_bounds().size.height;
        if state.line_height().is_none() || viewport <= Pixels::ZERO {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
            return;
        }
        let row = self
            .pending_scroll_row
            .take()
            .unwrap_or(self.caret.0.saturating_sub(1)) as f32;
        let scroll = self.pending_scroll.take().unwrap_or(ScrollType::Center);
        if scroll == ScrollType::MakeVisible {
            // Measured runtime geometry: the scroll offset is negative.
            let visible_top = -state.scroll_offset().y.as_f32();
            let line_top = row * line_height.as_f32();
            if line_top >= visible_top
                && line_top + line_height.as_f32() <= visible_top + viewport.as_f32()
            {
                return;
            }
        }
        let top = center_scroll_top(
            row * line_height.as_f32(),
            line_height.as_f32(),
            viewport.as_f32(),
        );
        let x = state.scroll_offset().x;
        self.state.update(cx, |state, cx| {
            // Measured runtime geometry: a scroll offset in pixels.
            state.set_scroll_offset(gpui_kit::point(x, gpui_kit::px(-top)), cx);
        });
    }

    /// Folds the fold region starting on a zero-based row once the file is
    /// parsed.
    pub fn fold_rows(&mut self, rows: impl IntoIterator<Item = usize>, cx: &mut Context<Self>) {
        let rows: Vec<usize> = rows.into_iter().collect();
        self.state
            .update(cx, |state, cx| state.set_initial_folded_lines(rows, cx));
    }

    /// Replaces the diagnostics, as a language service would publish them.
    pub fn set_diagnostics(
        &mut self,
        diagnostics: impl IntoIterator<Item = Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            let text = state.text().clone();
            if let Some(set) = state.diagnostics_mut() {
                set.reset(&text);
                set.extend(diagnostics);
            }
            cx.notify();
        });
        // The state observer would catch this on the next effect cycle;
        // syncing now keeps the counts current for the caller.
        self.diagnostics_signature = diagnostics_signature(self.state.read(cx));
        self.sync_diagnostics(cx);
    }

    /// Writes the text to the file. Resolves once the write finished.
    ///
    /// The Actions on Save ([`SaveActions`]) run first: Reformat Code and
    /// Optimize Imports, when the file's language service offers them.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<()>> {
        // Save All, focus loss and tab close can overlap. Queue writes per
        // document, including the save actions, so each uses current text.
        let views = self.views.clone();
        cx.spawn(async move |this, cx| {
            let _guard = views.saving.lock().await;
            this.update(cx, |this, cx| {
                this.save_with_actions(cx)
                    .unwrap_or_else(|| this.write_to_disk(cx))
            })?
            .await
        })
    }

    /// Writes the text to the file without the Actions on Save, after the
    /// On Save clean-up of Settings › Editor › General (trailing spaces,
    /// trailing blank lines, the final line break), applied in the editor
    /// as an undoable edit.
    fn write_to_disk(&mut self, cx: &mut Context<Self>) -> Task<Result<()>> {
        if self.path.is_none() {
            return Task::ready(Err(anyhow!("the buffer has no file")));
        }
        let Some(cleaned) = self.cleaned_text(cx) else {
            return self.write_now(cx);
        };
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let applied = cx.update_window(window, |_, window, cx| {
                this.update(cx, |this, cx| this.replace_all(cleaned, window, cx))
            });
            if !matches!(applied, Ok(Ok(()))) {
                log::debug!("cannot apply the save clean-up: the window is gone");
            }
            this.update(cx, |this, cx| this.write_now(cx))?.await
        })
    }

    /// The text the On Save options make of the current one, if it differs.
    pub(crate) fn cleaned_text(&self, cx: &App) -> Option<String> {
        let options = crate::EditorOptions::get(cx);
        let state = self.state.read(cx);
        let text = state.text().to_string();
        let modified = if options.strip_trailing_spaces == crate::StripTrailingSpaces::Modified {
            modified_ranges(&self.saved_text.to_string(), &text)
        } else {
            Vec::new()
        };
        crate::clean_up_on_save(&text, &options, &modified, Some(state.cursor()))
    }

    /// Replaces the whole text as one undo step, keeping the caret's line
    /// and column where they still exist.
    fn replace_all(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (old, cursor) = {
            let state = self.state.read(cx);
            (state.text().to_string(), state.cursor())
        };
        let caret = cursor.min(old.len());
        let line = old[..caret].matches('\n').count();
        let column = caret - old[..caret].rfind('\n').map_or(0, |ix| ix + 1);
        let start = text
            .split_inclusive('\n')
            .take(line)
            .map(str::len)
            .sum::<usize>()
            .min(text.len());
        let end = text[start..].find('\n').map_or(text.len(), |ix| start + ix);
        let mut target = (start + column).min(end);
        while !text.is_char_boundary(target) {
            target -= 1;
        }
        self.state.update(cx, |state, cx| {
            state.set_selected_range(0..old.len(), cx);
            state.replace(text, window, cx);
            state.set_selected_range(target..target, cx);
        });
    }

    fn write_now(&mut self, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(path) = self.path.clone() else {
            return Task::ready(Err(anyhow!("the buffer has no file")));
        };
        let text = self.state.read(cx).text().clone();
        let previous = (text != self.saved_text
            && self.saved_text.len() <= history::MAX_SIZE
            && crate::EditorOptions::get(cx).local_history)
            .then(|| self.saved_text.clone());
        let directory = history::directory(cx);
        let document = self.document.with_text(text.to_string());
        cx.spawn(async move |this, cx| {
            let to_write = document.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    to_write.write(&path)?;
                    if let Some((old, dir)) = previous.zip(directory)
                        && let Err(error) = history::record(&dir, &path, &old.to_string())
                    {
                        log::warn!(
                            "Could not save local history for {}: {error}",
                            path.display()
                        );
                    }
                    Ok(())
                })
                .await;
            this.update(cx, |this, cx| this.finish_save(text, document, result, cx))
                .context("the editor closed during the save")?
        })
    }

    fn finish_save(
        &mut self,
        text: Rope,
        document: TextDocument,
        result: Result<()>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        match result {
            Ok(()) => {
                for view in self.other_views(cx) {
                    view.update(cx, |view, cx| {
                        view.saved_text = text.clone();
                        view.document = document.clone();
                        view.update_dirty(cx);
                    });
                }
                if text != self.saved_text
                    && let Some(path) = &self.path
                {
                    history::changed(path, cx);
                }
                self.saved_text = text;
                if let Some(lsp) = &self.lsp
                    && let Err(error) = lsp.did_save(Some(document.text()))
                {
                    log_debug(&error);
                }
                self.document = document;
                self.update_dirty(cx);
                cx.emit(FileEditorEvent::Saved);
                Ok(())
            }
            Err(error) => {
                cx.emit(FileEditorEvent::SaveFailed {
                    message: format!("{error:#}").into(),
                });
                Err(error)
            }
        }
    }

    /// Disconnect a retired service without changing the document, grammar,
    /// or the host's document navigation callback.
    pub fn detach_language_service(&mut self, cx: &mut Context<Self>) {
        let Some(attachment) = self.lsp.take() else {
            return;
        };
        let id = attachment.service().id();
        drop(attachment);
        self._intentions_probe = Task::ready(());
        self.probed_caret = None;
        self.bulb = None;
        if let Some(rename) = &self.insight.rename {
            rename.clear_decorations(cx);
        }
        self.insight = Default::default();
        self.clear_usage_highlights_on_edit(cx);
        self.state.update(cx, |state, cx| {
            state.dismiss_lsp_overlays(cx);
            state.clear_diagnostic_popover(cx);
            if let Some(set) = state.diagnostics_mut() {
                set.clear();
            }
            // Replacing the engine's LSP state also drops its asynchronous
            // requests and cached semantic tokens and inlay hints.
            let lsp = state.lsp_mut();
            let previous = std::mem::take(lsp);
            lsp.set_completion_highlighter(previous.completion_highlighter().clone());
            lsp.show_document = previous.show_document;
            lsp.document_color_provider = previous.document_color_provider;
            lsp.completion_menu = previous.completion_menu;
            lsp.code_action_providers = previous.code_action_providers;
            lsp.code_action_providers
                .retain(|provider| provider.id() != id);
            cx.notify();
        });
        cx.notify();
    }

    /// Connects a language service (an LSP server, a plugin): completion,
    /// hover, definitions, code actions, semantic tokens, inlay hints and
    /// diagnostics, through `lang_lsp`'s editor bridge. Replaces an earlier
    /// attachment.
    pub fn attach_language_service(
        &mut self,
        service: SharedLanguageService,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let path = self
            .path
            .as_deref()
            .context("a language service needs a file path")?;
        let language = self
            .language
            .as_ref()
            .context("the file has no language")?
            .id()
            .clone();
        let document = DocumentId::from_path(path)?;
        self.detach_language_service(cx);
        for view in self.other_views(cx) {
            let shared = view.update(cx, |peer, cx| {
                let attachment = peer.lsp.as_ref()?;
                if !std::sync::Arc::ptr_eq(&attachment.service(), &service)
                    || attachment.document() != document
                {
                    return None;
                }
                attachment.sync_text(self.state.read(cx).text());
                Some(attachment.attach_view(&self.state, cx))
            });
            if shared.is_some() {
                self.lsp = shared;
                return Ok(());
            }
        }
        self.lsp = Some(lang_lsp::attach_to_editor(
            &self.state,
            service,
            document,
            language,
            cx,
        )?);
        Ok(())
    }

    fn update_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = *self.state.read(cx).text() != self.saved_text;
        if dirty != self.dirty {
            self.dirty = dirty;
            cx.emit(FileEditorEvent::DirtyChanged { dirty });
            cx.notify();
        }
    }

    fn on_edits(&mut self, event: &InputEditsEvent, cx: &mut Context<Self>) {
        self.caret_blink.update(cx, |blink, cx| blink.restart(cx));
        self.insight_on_edits(event, cx);
        self.clear_usage_highlights_on_edit(cx);
        if let Some((edit, text)) = event.edits().last()
            && let Some(path) = self.path.clone()
        {
            let position = lang_lsp::bridge::offset_to_lsp_position(text, edit.new_end_byte);
            cx.default_global::<crate::NavigationHistory>()
                .set_last_edit(crate::Place { path, position });
        }
        if self.breakpoints.is_empty() {
            return;
        }
        let before = self.breakpoints.clone();
        for (edit, text) in event.edits() {
            self.breakpoints.apply_edit(edit, text);
        }
        if let Some((_, text)) = event.edits().last() {
            let text = text.clone();
            self.sync_breakpoints(&text, cx);
            if self.breakpoints != before {
                cx.emit(FileEditorEvent::BreakpointsChanged);
            }
        }
    }

    /// Shows `annotations` in the gutter before the line numbers, or closes
    /// them (`EditorGutter.registerTextAnnotation`,
    /// `closeAllAnnotations`).
    pub fn set_annotations(
        &mut self,
        annotations: Option<crate::GutterAnnotations>,
        cx: &mut Context<Self>,
    ) {
        self.annotated.set(annotations.is_some());
        self.annotations = annotations;
        cx.notify();
    }

    /// The annotations shown, if any.
    pub fn annotations(&self) -> Option<&crate::GutterAnnotations> {
        self.annotations.as_ref()
    }

    /// Sets the line markers: full-color icons in the gutter's line marker
    /// area after the line numbers, such as run markers
    /// (`icons::gutter::RUN`). Rows are zero-based; the caller refreshes the
    /// markers after edits, as a language service would.
    pub fn set_line_markers(
        &mut self,
        markers: impl IntoIterator<Item = (usize, IconKey)>,
        cx: &mut Context<Self>,
    ) {
        self.line_markers = markers.into_iter().collect();
        cx.notify();
    }

    /// What the editor paints with, for the current theme.
    pub fn look(&self) -> &EditorLook {
        &self.look
    }

    /// The line markers, as [`Self::set_line_markers`] set them.
    pub fn line_markers(&self) -> &[(usize, IconKey)] {
        &self.line_markers
    }

    /// Sets the VCS change markers: the gutter bars and overview-ruler marks
    /// of IntelliJ's line status tracker (`LineStatusMarkerRenderer`).
    /// Ranges are byte ranges of the current text, as of the change set the
    /// caller computed; an empty range marks a deletion between two lines.
    /// They follow later edits until the caller sets them again.
    pub fn set_change_markers(
        &mut self,
        markers: impl IntoIterator<Item = ChangeMarker>,
        cx: &mut Context<Self>,
    ) {
        let markers: Vec<ChangeMarker> = markers.into_iter().collect();
        let colors = self.look.change_colors();
        let gutter: Vec<GutterDecoration> = markers
            .iter()
            .map(|marker| {
                GutterDecoration::new(marker.range.clone()).with_color(colors.of(marker.kind))
            })
            .collect();
        let ruler: Vec<OverviewRulerDecoration> = markers
            .iter()
            .map(|marker| {
                OverviewRulerDecoration::new(marker.range.clone())
                    .with_lane(OverviewRulerLane::Left)
                    .with_color(colors.of(marker.kind))
            })
            .collect();
        self.change_gutter.set(gutter, cx);
        self.change_ruler.set(ruler, cx);
        self.change_markers = markers;
        cx.notify();
    }

    /// The change markers, as [`Self::set_change_markers`] set them.
    pub fn change_markers(&self) -> &[ChangeMarker] {
        &self.change_markers
    }

    /// Shows documentation for the symbol at `symbol` (byte offsets) at once,
    /// as Quick Documentation does for the symbol at the caret. The popup
    /// closes on the next edit, caret move or Escape.
    pub fn show_documentation(
        &mut self,
        symbol: Range<usize>,
        documentation: lsp_types::Hover,
        cx: &mut Context<Self>,
    ) {
        let cursor = self.state.read(cx).cursor();
        self.popups
            .update(cx, |popups, _| popups.request_quick_doc(cursor));
        self.state.update(cx, |state, cx| {
            state.present_hover(symbol, documentation, cx)
        });
    }

    /// The labels the completion list shows, in order; empty while it is
    /// closed.
    pub fn completion_labels(&self, cx: &App) -> Vec<SharedString> {
        self.popups
            .read(cx)
            .lookup()
            .map(|lookup| lookup.labels())
            .unwrap_or_default()
    }

    /// The titles the intentions list shows; empty while it is closed.
    pub fn intention_titles(&self, cx: &App) -> Vec<SharedString> {
        self.popups
            .read(cx)
            .intentions()
            .map(|intentions| intentions.titles())
            .unwrap_or_default()
    }

    /// Whether the documentation popup shows.
    pub fn is_documentation_shown(&self, cx: &App) -> bool {
        self.popups.read(cx).documentation().is_some()
    }

    /// The intention light bulb on the caret line, if code actions are
    /// available there: its zero-based row and icon.
    pub fn intention_bulb(&self) -> Option<(usize, IconKey)> {
        self.bulb
    }

    /// Mirrors the engine's state.
    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        self.popups.update(cx, |popups, cx| popups.sync(&state, cx));
        let (caret, offset, signature, selection) = {
            let state = self.state.read(cx);
            let position = state.cursor_position();
            let caret = (position.line as usize + 1, position.character as usize + 1);
            let selection: Vec<Range<usize>> = state
                .selections()
                .into_iter()
                .map(|(range, _)| range)
                .filter(|range| !range.is_empty())
                .collect();
            (
                caret,
                state.cursor(),
                diagnostics_signature(state),
                selection,
            )
        };
        if selection != self.selection {
            self.selection = selection;
            self.sync_selection_mirror(cx);
        }
        if caret != self.caret {
            self.caret = caret;
            self.update_matched_braces(offset, cx);
            self.caret_blink.update(cx, |blink, cx| blink.restart(cx));
            cx.emit(FileEditorEvent::CaretMoved {
                line: caret.0,
                column: caret.1,
            });
        }
        if signature != self.diagnostics_signature {
            self.diagnostics_signature = signature;
            self.sync_diagnostics(cx);
        }
        self.scroll_to_search_result(cx);
        self.insight_on_state_changed(cx);
    }

    /// Typing in the find bar shows the occurrence the search selects when
    /// Edit | Find | Scroll to Results During Typing is on
    /// (`EditorSearchSession.updateResults`).
    fn scroll_to_search_result(&mut self, cx: &mut Context<Self>) {
        let (query, current) = {
            let session = self.state.read(cx).search_session();
            if !session.is_active() {
                self.search_query.clear();
                return;
            }
            let current = session
                .matcher
                .current()
                .and_then(|index| session.matcher.matched_ranges().get(index).cloned());
            (session.query.clone(), current)
        };
        if query == self.search_query {
            return;
        }
        self.search_query = query;
        if !crate::FindSettings::get(cx).scroll_to_results_during_typing {
            return;
        }
        if let Some(range) = current {
            let row = self.state.read(cx).text().offset_to_point(range.start).row;
            self.pending_scroll_row = Some(row);
            self.pending_scroll = Some(ScrollType::MakeVisible);
            cx.notify();
        }
    }

    /// Looks for code actions at the caret once it rests, as IntelliJ's
    /// daemon does, to show the light bulb.
    fn probe_intentions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bulb.take().is_some() {
            cx.notify();
        }
        let providers = self.state.read(cx).lsp().code_action_providers.clone();
        if providers.is_empty() {
            self._intentions_probe = Task::ready(());
            return;
        }
        let delay =
            Duration::from_millis(cx.ij_tokens().code_editor().daemon_delay_ms().max(0) as u64);
        let state = self.state.clone();
        self._intentions_probe = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok((row, requests)) = this.update_in(cx, |this, window, cx| {
                let editor = this.state.read(cx);
                let range = editor.selected_range();
                let row = editor.cursor_position().line as usize;
                let requests: Vec<_> = providers
                    .iter()
                    .map(|provider| provider.code_actions(state.clone(), range.clone(), window, cx))
                    .collect();
                (row, requests)
            }) else {
                return;
            };
            let mut actions = Vec::new();
            for request in requests {
                if let Ok(found) = request.await {
                    actions.extend(found);
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.bulb = bulb_icon(&actions).map(|icon| (row, icon));
                cx.notify();
            });
        });
    }

    /// IntelliJ's editor actions that open the language popups.
    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "CodeCompletion" => self
                .state
                .update(cx, |state, cx| state.show_completions(window, cx)),
            "ShowIntentionActions" => {
                let focus = self.state.focus_handle(cx);
                window.focus(&focus, cx);
                window.dispatch_action(Box::new(ToggleCodeActions), cx);
            }
            "GotoLine" => {
                let editor = cx.entity();
                window.defer(cx, move |window, cx| {
                    crate::goto_line::open_goto_line(editor, window, cx)
                });
            }
            "QuickJavaDoc" => {
                let cursor = self.state.read(cx).cursor();
                self.popups
                    .update(cx, |popups, _| popups.request_quick_doc(cursor));
                self.state
                    .update(cx, |state, cx| state.show_hover(window, cx));
            }
            // Navigate | Go to and Find Usages (`goto.rs`, `usages.rs`).
            "GotoDeclaration"
            | "GotoImplementation"
            | "GotoTypeDeclaration"
            | "GotoSuperMethod" => self.run_goto_action(action.id().as_str(), window, cx),
            "FindUsages" => self.run_usages_action(crate::UsagesMode::FindWindow, window, cx),
            "ShowUsages" => self.run_usages_action(crate::UsagesMode::Popup, window, cx),
            "HighlightUsagesInFile" => self.toggle_usages_in_file(window, cx),
            "FindUsagesInFile" => {
                self.run_usages_action(crate::UsagesMode::CurrentFile, window, cx)
            }
            "ShowSettingsAndFindUsages" => {
                self.run_usages_action(crate::UsagesMode::ChooseScope, window, cx)
            }
            "GotoNextElementUnderCaretUsage" => self.jump_to_usage(true, cx),
            "GotoPrevElementUnderCaretUsage" => self.jump_to_usage(false, cx),
            id if insight::handles(id) => self.run_insight_action(id, window, cx),
            "LocalHistory.ShowHistory" => self.show_history(window, cx),
            "InsertLiveTemplate" => self.choose_template(window, cx),
            "SaveFileAsTemplate" => self.save_template(window, cx),
            id if edit_actions::handles(id) => self.run_edit_action(id, window, cx),
            _ => cx.propagate(),
        }
    }

    /// Settings › Editor › General changed: soft wraps, the caret blink and
    /// the font follow.
    fn sync_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = crate::EditorOptions::get(cx);
        let wrap = options.soft_wraps(self.path.as_deref());
        self.soft_wrap = wrap;
        self.state
            .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        self.caret_blink
            .update(cx, |blink, cx| blink.set_period(options.blink_period(), cx));
        cx.notify();
    }

    /// Home with "Home moves caret to first non-whitespace character"
    /// (`EditorActionUtil.moveCaretToLineStartIgnoringSoftWraps`): to the
    /// indent, or from there to the line start. One caret only; several
    /// carets keep the engine's Home.
    fn on_home(&mut self, _: &MoveHome, _: &mut Window, cx: &mut Context<Self>) {
        let options = crate::EditorOptions::get(cx);
        let state = self.state.read(cx);
        if !options.smart_home || state.selections().len() > 1 {
            cx.propagate();
            return;
        }
        let text = state.text().to_string();
        let target = crate::smart_home_target(&text, state.cursor());
        self.select(target..target, cx);
        cx.stop_propagation();
    }

    /// Enter in a language whose grammar has an `indents.scm`: the new line
    /// gets the indent the query gives, and Enter right before the closing
    /// token of a block opened on the line puts that token on its own line.
    /// Otherwise, and with a popup, a selection or several carets, the
    /// engine handles Enter.
    fn on_enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        // Enter in another input inside the editor (the find bar) is not
        // the text's.
        let busy = !state.focus_handle(cx).is_focused(window)
            || state.completion_menu_state().open
            || state.code_action_menu_state().open
            || state.selections().len() > 1
            || !state.selected_range().is_empty();
        if busy {
            cx.propagate();
            return;
        }
        let offset = state.cursor();
        let tab = state.indent_tab_size();
        let unit = if tab.hard_tabs {
            "\t".to_owned()
        } else {
            languages::indent_unit(self.language.as_ref(), tab.tab_size)
        };
        let Some((inserted, caret)) = self.syntax.newline_with_indent(offset, &unit) else {
            cx.propagate();
            return;
        };
        cx.stop_propagation();
        let caret = offset + caret;
        self.apply_text_edit(
            TextEdit {
                range: offset..offset,
                text: inserted,
                selection: caret..caret,
            },
            window,
            cx,
        );
    }

    /// Escape also removes the highlights of Highlight Usages in File; it
    /// still reaches the engine.
    fn on_escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        self.clear_usages_in_file(cx);
        cx.propagate();
    }

    /// Tab in the completion list inserts the item over the rest of the
    /// identifier (`EditorChooseLookupItemReplace`). The engine binds Tab to
    /// indenting, so the editor takes it first while the list shows.
    /// Global undo: when this file's text is the result of a multi-file edit,
    /// Undo reverts the edit in every file it touched.
    fn on_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.replaying_undos > 0 {
            self.replaying_undos -= 1;
            return;
        }
        // Renaming in place: Undo steps back through the names typed.
        if self.rename_undo(false, window, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let text = self.state.read(cx).text().to_string();
        let plan = cx
            .default_global::<crate::UndoJournal>()
            .plan_undo(&path, &text);
        match plan {
            None => {}
            Some(crate::workspace_edit::UndoPlan::Revert { group, own }) => {
                if own == 0 {
                    // The file was not open when the edit ran: revert it here.
                    cx.stop_propagation();
                    let inverse = crate::workspace_edit::inverse_for(group, &path, cx);
                    let this = cx.entity();
                    window.defer(cx, move |window, cx| {
                        crate::workspace_edit::apply_journaled(
                            group, &path, &this, &inverse, window, cx,
                        );
                        crate::workspace_edit::revert_others(group, &path, window, cx);
                    });
                    return;
                }
                self.replay_undos(own, window, cx);
                window.defer(cx, move |window, cx| {
                    crate::workspace_edit::revert_others(group, &path, window, cx);
                });
            }
            // The journal's steps undo to the same text; replay them and
            // then the user's previous edit.
            Some(crate::workspace_edit::UndoPlan::Skip { steps }) => {
                self.replay_undos(steps + 1, window, cx);
            }
        }
    }

    /// Let this Undo reach the engine, and dispatch `total - 1` more.
    fn replay_undos(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 1..total {
            self.replaying_undos += 1;
            window.dispatch_action(Box::new(Undo), cx);
        }
    }

    fn on_indent_inline(&mut self, _: &IndentInline, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.read(cx).lookup().is_none() && self.expand_template(window, cx) {
            cx.stop_propagation();
            return;
        }
        let state = self.state.clone();
        let confirmed = self.popups.update(cx, |popups, cx| {
            popups.lookup().is_some() && popups.confirm_lookup(None, true, state, window, cx)
        });
        if confirmed {
            cx.stop_propagation();
        }
    }

    /// IntelliJ keeps the selection visible in an editor without focus; the
    /// engine paints it only while focused, so the editor mirrors it as a
    /// fill below the engine's own selection, in the same scheme color.
    fn sync_selection_mirror(&mut self, cx: &mut Context<Self>) {
        let color = self.look.editor_style().selection;
        let fills = self
            .selection
            .iter()
            .map(|range| {
                RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color)
            })
            .collect();
        self.selection_mirror.set(fills, cx);
    }

    fn update_matched_braces(&mut self, offset: usize, cx: &mut Context<Self>) {
        let style = self.look.matched_brace();
        let decorations = self
            .syntax
            .matching_brackets(offset)
            .map(|(first, second)| {
                vec![
                    TextDecoration::new(first, style),
                    TextDecoration::new(second, style),
                ]
            })
            .unwrap_or_default();
        self.brace_decorations.set(decorations, cx);
    }

    /// Derives the problem counts, the scheme's extra diagnostic styles and
    /// the error stripe from the engine's diagnostics.
    fn sync_diagnostics(&mut self, cx: &mut Context<Self>) {
        let entries: Vec<(Range<usize>, DiagnosticSeverity)> = self
            .state
            .read(cx)
            .diagnostics()
            .map(|set| {
                set.iter()
                    .map(|entry| (entry.range.clone(), entry.severity))
                    .collect()
            })
            .unwrap_or_default();
        let count = |severity| entries.iter().filter(|(_, s)| *s == severity).count();
        let counts = ProblemCounts::new(
            count(DiagnosticSeverity::Error),
            count(DiagnosticSeverity::Warning),
            count(DiagnosticSeverity::Info),
        );
        let extras = entries
            .iter()
            .filter_map(|(range, severity)| {
                let look = self.look.severity(*severity);
                look.has_extra()
                    .then(|| TextDecoration::new(range.clone(), look.extra()))
            })
            .collect();
        let stripe = entries
            .iter()
            .filter_map(|(range, severity)| {
                self.look.severity(*severity).stripe().map(|color| {
                    OverviewRulerDecoration::new(range.clone())
                        .with_lane(OverviewRulerLane::Full)
                        .with_color(color)
                })
            })
            .collect();
        self.diagnostic_decorations.set(extras, cx);
        self.error_stripe.set(stripe, cx);
        if counts != self.problems {
            self.problems = counts;
            cx.emit(FileEditorEvent::ProblemsChanged { counts });
            cx.notify();
        }
    }

    fn sync_look(&mut self, cx: &mut Context<Self>) {
        if self.look.is_current(cx) {
            return;
        }
        self.look = EditorLook::resolve(cx);
        install_fold_placeholder(&self.state, &self.look, &self.syntax, cx);
        let offset = self.state.read(cx).cursor();
        self.update_matched_braces(offset, cx);
        self.sync_selection_mirror(cx);
        self.sync_diagnostics(cx);
        self.sync_execution_text(cx);
        self.sync_usage_look(cx);
        cx.notify();
    }

    fn on_gutter_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || event.click_count != 1 {
            return;
        }
        let Some(hit) = self.state.read(cx).hit_test(event.position) else {
            return;
        };
        let Some(row) = hit.row.filter(|_| !hit.spacer) else {
            return;
        };
        if let InputHitArea::Gutter {
            column: Some(GutterColumn::Decorations),
            ..
        } = hit.area
        {
            if let Some((marker, range)) = self.change_marker_at_row(row, cx) {
                cx.stop_propagation();
                cx.emit(FileEditorEvent::ChangeMarkerClicked {
                    marker,
                    range,
                    position: event.position,
                });
            }
            return;
        }
        let InputHitArea::Gutter {
            column: Some(GutterColumn::LineNumbers | GutterColumn::Icons),
            ..
        } = hit.area
        else {
            return;
        };
        // A line marker (a run marker, say) takes clicks on its own icon.
        if matches!(
            hit.area,
            InputHitArea::Gutter {
                column: Some(GutterColumn::Icons),
                ..
            }
        ) && let Some(&(_, icon)) = self.line_markers.iter().find(|(r, _)| *r == row)
        {
            cx.stop_propagation();
            cx.emit(FileEditorEvent::LineMarkerClicked {
                row,
                icon,
                position: event.position,
            });
            return;
        }
        // New UI: a click on the line numbers or the icon column toggles a
        // breakpoint and leaves the caret where it is.
        cx.stop_propagation();
        self.toggle_breakpoint(row, cx);
    }

    /// The change marker drawn on `row`, and its current byte range. The
    /// engine keeps the ranges in the order they were set.
    fn change_marker_at_row(&self, row: usize, cx: &App) -> Option<(ChangeMarker, Range<usize>)> {
        let ranges = self.change_gutter.get_ranges(cx);
        if ranges.len() != self.change_markers.len() {
            return None;
        }
        let text = self.state.read(cx).text().clone();
        self.change_markers
            .iter()
            .zip(ranges)
            .find(|(_, range)| {
                let first = text.offset_to_point(range.start.min(text.len())).row;
                if range.is_empty() {
                    return first == row;
                }
                // The last row a non-empty range touches; a range ending at
                // a line start does not mark that line.
                let end = range.end.min(text.len());
                let last_point = text.offset_to_point(end);
                let last = if last_point.column == 0 && last_point.row > first {
                    last_point.row - 1
                } else {
                    last_point.row
                };
                (first..=last).contains(&row)
            })
            .map(|(marker, range)| (marker.clone(), range))
    }

    fn render_indent_guides(&self, metrics: EditorMetrics, cx: &App) -> Option<impl IntoElement> {
        let (color, selected_color) = self.look.indent_guides()?;
        let tokens = cx.ij_tokens().code_editor();
        let look = IndentGuideLook {
            color,
            selected_color,
            tab_size: tokens.tab_size().max(1) as usize,
            shift: ij_px(tokens.indent_guide_shift(), cx),
            width: ij_px(1, cx),
        };
        Some(indent_guides_overlay(self.state.downgrade(), look, metrics))
    }

    /// The New UI's line between the gutter and the text, over the whole
    /// height of the editor (`paintWhitespaceSeparator`).
    fn render_gutter_separator(&self, cx: &App) -> Option<impl IntoElement> {
        let color = self.look.whitespace_separator()?;
        let state = self.state.downgrade();
        let width = ij_px(1, cx);
        let inset = ij_px(cx.ij_tokens().code_editor().gutter_separator_inset(), cx);
        Some(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, _, window, cx| {
                    let Some(state) = state.upgrade() else {
                        return;
                    };
                    let state = state.read(cx);
                    let gutter = state.line_number_width();
                    if gutter <= inset {
                        return;
                    }
                    let x = state.input_bounds().origin.x + gutter - inset;
                    window.paint_quad(fill(
                        Bounds::new(point(x, bounds.top()), size(width, bounds.size.height)),
                        color,
                    ));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    fn render_right_margin(&self, metrics: EditorMetrics, cx: &App) -> Option<impl IntoElement> {
        let color = self.look.right_margin()?;
        let columns = cx.ij_tokens().code_editor().right_margin_columns().max(0) as usize;
        let state = self.state.downgrade();
        let width = ij_px(1, cx);
        Some(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, _, window, cx| {
                    let Some(state) = state.upgrade() else {
                        return;
                    };
                    let state = state.read(cx);
                    let Some(text_bounds) = state.text_bounds() else {
                        return;
                    };
                    let gutter = state.line_number_width();
                    let text_system = window.text_system();
                    let font_id = text_system.resolve_font(&metrics.font());
                    let advance = text_system.layout_width(font_id, metrics.font_size(), 'm');
                    // Column 0 is the text origin; the gutter covers anything
                    // scrolled under it.
                    let x = text_bounds.origin.x + gutter + advance * columns;
                    if x <= state.input_bounds().origin.x + gutter || x >= bounds.right() {
                        return;
                    }
                    window.paint_quad(fill(
                        Bounds::new(point(x, bounds.top()), size(width, bounds.size.height)),
                        color,
                    ));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    /// The light bulb in the text area at the caret line's start, on the
    /// line when its indent leaves room, else on the line above
    /// (`IntentionHintComponent.LightBulbPanel.getPositionMultiLine`).
    fn render_bulb(&self, cx: &App) -> Option<impl IntoElement> {
        let (row, icon) = self.bulb?;
        let state = self.state.downgrade();
        let border = ij_px(cx.ij_tokens().code_editor().intention_bulb_border(), cx);
        Some(
            canvas(
                move |_, window, cx| {
                    let state = state.upgrade()?;
                    let editor = state.read(cx);
                    let text = editor.text();
                    if row >= text.lines_len() {
                        return None;
                    }
                    let line_start = text.line_start_offset(row);
                    let indent = text
                        .slice_line(row)
                        .chars()
                        .take_while(|ch| ch.is_whitespace())
                        .map(char::len_utf8)
                        .sum::<usize>();
                    let line = editor.range_to_bounds(&(line_start..line_start + indent))?;
                    let input = editor.input_bounds();
                    let text_left = input.origin.x + editor.line_number_width();
                    let mut bulb = div()
                        .id("intention-bulb")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            cx.stop_propagation();
                            window.dispatch_action(Box::new(ToggleCodeActions), cx);
                        })
                        .child(IjIcon::new(icon))
                        .into_any_element();
                    let size =
                        bulb.layout_as_root(gpui_kit::AvailableSpace::min_size(), window, cx);
                    let panel = size.height + border * 2.;
                    let fits = line.size.width >= size.width + border * 2.;
                    let top = if fits {
                        line.top() + (line.size.height - size.height) / 2.
                    } else {
                        line.top() - panel + border
                    };
                    bulb.prepaint_at(point(text_left + border, top), window, cx);
                    Some((input, bulb))
                },
                |_, bulb: Option<(Bounds<Pixels>, gpui_kit::AnyElement)>, window, cx| {
                    if let Some((input, mut bulb)) = bulb {
                        window.with_content_mask(
                            Some(gpui_kit::ContentMask { bounds: input }),
                            |window| bulb.paint(window, cx),
                        );
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    /// The completion, intentions and documentation popups.
    fn render_popups(
        &self,
        metrics: EditorMetrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let popups = self.popups.read(cx);
        let weak_popups = self.popups.downgrade();
        let weak_state = self.state.downgrade();
        let mut elements = Vec::new();
        if let Some(lookup) = popups.lookup() {
            let start = lookup.start();
            let view = LookupView::new(lookup, weak_popups.clone(), weak_state.clone(), metrics);
            elements.push(
                anchored_popup(
                    &self.state,
                    start..start,
                    LookupView::text_indent(window, cx),
                    Placement::BelowLine,
                    view.into_any_element(),
                )
                .into_any_element(),
            );
        }
        if let Some(intentions) = popups.intentions() {
            let editor = self.state.read(cx);
            let row = editor.cursor_position().line as usize;
            let line_start = editor.text().line_start_offset(row);
            let view = IntentionsView::new(intentions, weak_popups, weak_state);
            elements.push(
                anchored_popup(
                    &self.state,
                    line_start..line_start,
                    Pixels::ZERO,
                    Placement::BelowLine,
                    view.into_any_element(),
                )
                .into_any_element(),
            );
        }
        if let Some(documentation) = popups.documentation()
            && let Some(view) =
                DocumentationView::new(documentation.hover(), self.look.clone(), metrics)
        {
            elements.push(
                anchored_popup(
                    &self.state,
                    documentation.symbol().clone(),
                    Pixels::ZERO,
                    Placement::BelowLine,
                    view.into_any_element(),
                )
                .into_any_element(),
            );
        }
        elements
    }

    fn render_inspection_widget(&self, cx: &App) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let inset = ij_px(tokens.code_editor().inspection_widget_inset(), cx);
        let scrollbar = ij_px(tokens.scrollbar().hovered_thickness(), cx);
        div()
            .absolute()
            .top(inset)
            .right(inset + scrollbar)
            .child(InspectionWidget::new(self.problems))
    }
}

/// IntelliJ's folded text: `{...}` in `FOLDED_TEXT_ATTRIBUTES` after the
/// fold's first line. The opening bracket stays on the line; the placeholder
/// draws the dots and the hidden closing text.
fn install_fold_placeholder(
    state: &Entity<EditorState>,
    look: &EditorLook,
    syntax: &SyntaxTree,
    cx: &mut App,
) {
    let style = look.folded_text();
    let foreground = style.color.unwrap_or(look.foreground());
    let background = style.background_color;
    let closers = syntax.fold_closers();
    let renderer: FoldPlaceholderRenderer = Rc::new(move |row| {
        let closer = closers.borrow().get(&row).cloned();
        div()
            .flex()
            .child(
                div()
                    .when_some(background, |this, background| this.bg(background))
                    .text_color(foreground)
                    .rounded_sm()
                    .child("..."),
            )
            .children(closer)
            .into_any_element()
    });
    state.update(cx, |state, cx| {
        state.set_fold_placeholder_renderer(Some(renderer), cx);
    });
}

fn log_debug(error: &anyhow::Error) {
    // The editor has no log dependency; a failed didSave only delays the
    // server's view of the file until the next change.
    let _ = error;
}

fn diagnostics_signature(state: &EditorState) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(set) = state.diagnostics() {
        for entry in set.iter() {
            entry.range.hash(&mut hasher);
            (entry.severity as u8).hash(&mut hasher);
        }
    }
    hasher.finish()
}

impl Focusable for FileEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl Render for FileEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let metrics = EditorMetrics::resolve(cx);
        let line_height = metrics.line_height(window);
        let mut style = self.look.editor_style();
        // The engine paints the caret row over line backgrounds; the
        // debugger's lines win, as in IntelliJ.
        if self.debug.highlights_row(self.caret.0.saturating_sub(1)) {
            style.editor_active_line = None;
        }
        let annotation_look = crate::annotations::AnnotationLook {
            font_size: ij_px(ij_theme::tokens::UI_FONT_SIZE, cx),
            gap: ij_px(cx.ij_tokens().vcs().annotation_column_gap(), cx),
        };
        let annotation_width = self.annotations.as_ref().map(|annotations| {
            annotations
                .column_widths(annotation_look.font_size, annotation_look.gap, window)
                .into_iter()
                .fold(Pixels::ZERO, |sum, width| sum + width)
        });
        // The annotations take the empty annotation area's place, with the
        // gap between areas after them (`EditorGutterLayout`).
        let outer_margin = match annotation_width {
            Some(width) => {
                metrics.gutter_outer_margin() + width
                    - ij_px(
                        cx.ij_tokens()
                            .code_editor()
                            .gutter_empty_annotation_area_width(),
                        cx,
                    )
                    + ij_px(cx.ij_tokens().vcs().annotation_area_gap(), cx)
            }
            None => metrics.gutter_outer_margin(),
        };
        self.state.update(cx, |state, _| {
            state.set_editor_style(style);
            state.set_editor_paddings(Edges {
                left: outer_margin,
                ..Edges::default()
            });
        });
        if self.pending_scroll.is_some() {
            self.center_caret_line(line_height, window, cx);
        }
        let caret = CaretLook::resolve(&self.look, &metrics, window, cx);
        let breakpoints = self.breakpoint_rows.clone();
        let execution_arrow = self.debug.execution_arrow_row();
        let covered: Rc<dyn Fn(usize) -> bool> =
            Rc::new(move |row| breakpoints.contains(row) || execution_arrow == Some(row));
        let line_count = self.state.read(cx).text().lines_len();
        // Measured runtime geometry: the laid-out gutter, snapped.
        let gutter = self.state.read(cx).line_number_width();
        if gutter > Pixels::ZERO {
            self.gutter_snap += gutter.round() - gutter;
        }
        let line_numbers = self.look.line_numbers(
            &metrics,
            line_count,
            self.gutter_snap,
            covered,
            self.line_number_lane.clone(),
        );
        let marks = gutter_marks(&self.breakpoint_rows, &self.line_markers, &self.debug);
        let caret_shown = self.caret_blink.read(cx).visible();
        let popups = self.render_popups(metrics, window, cx);
        let editor =
            div()
                .id("file-editor")
                .key_context(FILE_EDITOR_CONTEXT)
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(self.look.background())
                .text_color(self.look.foreground())
                .font_family(metrics.family())
                // IntelliJ draws JetBrains Mono without ligatures by default
                // (`FontPreferences.useLigatures`, false).
                .font_features(FontFeatures::disable_ligatures())
                .text_size(metrics.font_size())
                .line_height(line_height)
                .capture_any_mouse_down(cx.listener(Self::on_gutter_mouse_down))
                .capture_action(cx.listener(Self::on_indent_inline))
                .capture_action(cx.listener(Self::on_undo))
                .map(|this| self.insight_key_handlers(this, cx))
                .capture_action(cx.listener(Self::on_escape))
                .capture_action(cx.listener(Self::on_home))
                .capture_action(cx.listener(Self::on_enter))
                .on_action(cx.listener(Self::on_run_action))
                .child(Editor::new(&self.state).with_line_number_renderer(line_numbers))
                .children(self.render_indent_guides(metrics, cx))
                .children(self.render_gutter_separator(cx))
                .children(self.render_right_margin(metrics, cx))
                .child(gutter_overlay(
                    self.state.downgrade(),
                    marks,
                    self.line_number_lane.clone(),
                    GutterBackground {
                        debug: self.debug.clone(),
                        background: self.look.gutter_background(),
                        caret_row: self.look.caret_row(),
                        icon_gap: ij_px(
                            cx.ij_tokens().code_editor().gutter_gap_after_line_numbers(),
                            cx,
                        ),
                        end_inset: ij_px(cx.ij_tokens().code_editor().gutter_separator_inset(), cx),
                    },
                ))
                .children(self.annotations.clone().zip(annotation_width).map(
                    |(annotations, width)| {
                        let editor = cx.entity().downgrade();
                        crate::annotations::annotation_area(
                            annotations,
                            self.state.downgrade(),
                            Rc::new(move |row, cx| {
                                let _ = editor.update(cx, |_, cx| {
                                    cx.emit(FileEditorEvent::AnnotationClicked { row })
                                });
                            }),
                            width,
                            annotation_look,
                        )
                    },
                ))
                .child(inline_values_overlay(
                    self.state.downgrade(),
                    self.debug.clone(),
                    metrics,
                    self.look.foreground(),
                ))
                .when(caret_shown, |this| {
                    this.child(caret_overlay(self.state.downgrade(), caret))
                })
                .children(self.render_bulb(cx))
                .children(popups)
                .children(self.render_insight(metrics, window, cx))
                .when(self.load_state == LoadState::Loaded, |this| {
                    this.child(self.render_inspection_widget(cx))
                });
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(self.render_find_bar(cx))
            .child(div().flex_1().min_h_0().child(editor))
    }
}

/// The editor's own context menu items (`EditorPopupMenu` with the
/// groups the platform adds to it): Show Context Actions, the clipboard
/// (Cut and Copy only over a selection, as IntelliJ hides them without
/// one), navigation, refactoring.
fn editor_popup_menu(
    menu: ij_ui::IjMenu,
    capabilities: gpui_kit::base::input::InputContextMenuCapabilities,
    cx: &App,
) -> ij_ui::IjMenu {
    use ij_ui::MenuItem as Item;
    let editable = capabilities.is_editable();
    let copyable = capabilities.is_copyable() && capabilities.has_selection();
    let icon = |name: &str| IconKey::from_name(name);
    let mut menu = menu
        .item(
            Item::run_action("ShowIntentionActions", "Show Context Actions", cx)
                .icon(icon("codeInsight/intentionBulbGrey"))
                .disabled(!editable),
        )
        .separator();
    if copyable {
        menu = menu
            .item(
                Item::run_action("$Cut", "Cut", cx)
                    .icon(icon("general/cut"))
                    .disabled(!editable),
            )
            .item(Item::run_action("$Copy", "Copy", cx).icon(icon("general/copy")));
    }
    let menu = menu
        .item(
            Item::run_action("$Paste", "Paste", cx)
                .icon(icon("general/paste"))
                .disabled(!editable),
        )
        .separator();
    let navigation = capabilities.has_definition();
    menu.submenu("Go To", None, false, move |menu, _, cx| {
        menu.item(
            Item::run_action("GotoDeclaration", "Declaration or Usages", cx).disabled(!navigation),
        )
        .item(Item::run_action(
            "GotoImplementation",
            "Implementation(s)",
            cx,
        ))
        .item(Item::run_action(
            "GotoTypeDeclaration",
            "Type Declaration",
            cx,
        ))
        .item(Item::run_action("GotoSuperMethod", "Super Method", cx))
    })
    .item(Item::run_action("FindUsages", "Find Usages", cx))
    .separator()
    .item(Item::run_action("RenameElement", "Rename…", cx).disabled(!editable))
    .submenu("Refactor", None, !editable, |menu, _, cx| {
        menu.item(Item::run_action(
            "Refactorings.QuickListPopupAction",
            "Refactor This…",
            cx,
        ))
        .separator()
        .item(Item::run_action("RenameElement", "Rename…", cx))
    })
    .item(Item::run_action("ReformatCode", "Reformat Code", cx).disabled(!editable))
}

/// A menu item: its text and the action it dispatches.
type MenuItem = (SharedString, Box<dyn gpui_kit::Action>);

/// The actions plugins added to `group`, as menu items: those anchored
/// first, then the rest. The editor's own items have no action ids to
/// anchor to, so "before" and "after" anchors land in the rest.
fn plugin_menu_items(group: &str, cx: &App) -> (Vec<MenuItem>, Vec<MenuItem>) {
    let Some(registry) = cx.try_global::<actions::ActionRegistry>() else {
        return (Vec::new(), Vec::new());
    };
    let item = |id: &actions::ActionId| {
        let text = registry
            .spec(id.as_str())
            .map(|spec| spec.text().clone())
            .unwrap_or_else(|| id.as_shared().clone());
        (
            text,
            Box::new(RunAction::new(id.clone())) as Box<dyn gpui_kit::Action>,
        )
    };
    let (first, rest): (Vec<_>, Vec<_>) = registry
        .group_additions(group)
        .iter()
        .partition(|(_, anchor)| *anchor == actions::GroupAnchor::First);
    (
        first.into_iter().map(|(id, _)| item(id)).collect(),
        rest.into_iter().map(|(id, _)| item(id)).collect(),
    )
}

/// The byte ranges of `current` that differ from `saved`, line by line: the
/// "modified lines" of Remove trailing spaces on save.
fn modified_ranges(saved: &str, current: &str) -> Vec<Range<usize>> {
    let diff = similar::TextDiff::from_lines(saved, current);
    let mut offsets = Vec::with_capacity(current.len() / 32 + 1);
    let mut at = 0;
    for line in current.split_inclusive('\n') {
        offsets.push(at);
        at += line.len();
    }
    offsets.push(at);
    diff.ops()
        .iter()
        .filter(|op| !matches!(op.tag(), similar::DiffTag::Equal))
        .map(|op| {
            let lines = op.new_range();
            offsets[lines.start.min(offsets.len() - 1)]..offsets[lines.end.min(offsets.len() - 1)]
        })
        .collect()
}

/// The engine's indent for `language`: its declared indent unit (a tab, or
/// so many spaces), else the editor's tab size in spaces.
fn language_tab_size(language: Option<&LanguageConfig>, cx: &App) -> TabSize {
    let default = cx.ij_tokens().code_editor().tab_size().max(1) as usize;
    match language.and_then(|language| language.indent_unit_text()) {
        Some(unit) if unit.contains('\t') => TabSize {
            tab_size: default,
            hard_tabs: true,
        },
        Some(unit) if !unit.is_empty() => TabSize {
            tab_size: unit.chars().count(),
            hard_tabs: false,
        },
        _ => TabSize {
            tab_size: default,
            hard_tabs: false,
        },
    }
}

/// Nests outline items by their depth into document symbols.
fn nest_outline(
    items: &[crate::queries::OutlineItem],
    text: &Rope,
) -> Vec<lsp_types::DocumentSymbol> {
    fn take(
        items: &[crate::queries::OutlineItem],
        index: &mut usize,
        depth: usize,
        text: &Rope,
    ) -> Vec<lsp_types::DocumentSymbol> {
        let mut out = Vec::new();
        while let Some(item) = items.get(*index) {
            if item.depth < depth {
                break;
            }
            *index += 1;
            let children = take(items, index, item.depth + 1, text);
            let range = |range: &Range<usize>| {
                lsp_types::Range::new(
                    lang_lsp::bridge::offset_to_lsp_position(text, range.start),
                    lang_lsp::bridge::offset_to_lsp_position(text, range.end),
                )
            };
            #[allow(
                deprecated,
                reason = "`deprecated` is a required field of the LSP type"
            )]
            out.push(lsp_types::DocumentSymbol {
                name: item.label.clone(),
                detail: None,
                kind: lsp_types::SymbolKind::OBJECT,
                tags: None,
                deprecated: None,
                range: range(&item.range),
                selection_range: range(&item.name_range),
                children: (!children.is_empty()).then_some(children),
            });
        }
        out
    }
    let mut index = 0;
    take(items, &mut index, 0, text)
}
