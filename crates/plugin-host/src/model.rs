//! Host-side records of what plugins contribute. They mirror the WIT records
//! in `/wit/types.wit` and are what [`PluginEvent`](crate::PluginEvent)s
//! carry to the workspace.

use std::{fmt, path::Path, path::PathBuf, sync::Arc};

use gpui_kit::SharedString;

use crate::ui::UiNode;

/// Why a host call failed. Mirrors the WIT `host-error` variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The plugin was not granted the capability the call needs.
    CapabilityDenied(String),
    /// The document, file, action or widget does not exist.
    NotFound(String),
    /// An argument was malformed.
    InvalidArgument(String),
    /// The host tried and failed.
    Failed(String),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CapabilityDenied(message) => write!(f, "capability denied: {message}"),
            Self::NotFound(message) => write!(f, "not found: {message}"),
            Self::InvalidArgument(message) => write!(f, "invalid argument: {message}"),
            Self::Failed(message) => write!(f, "failed: {message}"),
        }
    }
}

impl std::error::Error for HostError {}

/// Severity of a plugin log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    /// Finest detail.
    Trace,
    /// Debugging detail.
    Debug,
    /// Normal operation. Captured standard output is logged at this level.
    Info,
    /// Something unexpected. Captured standard error is logged at this level.
    Warn,
    /// A failure.
    Error,
}

/// A zero-based position; `column` counts UTF-16 code units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPosition {
    line: u32,
    column: u32,
}

impl TextPosition {
    /// A position from a zero-based line and UTF-16 column.
    pub fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }

    /// Zero-based line.
    pub fn line(&self) -> u32 {
        self.line
    }

    /// Zero-based UTF-16 column.
    pub fn column(&self) -> u32 {
        self.column
    }
}

/// A half-open range of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRange {
    start: TextPosition,
    end: TextPosition,
}

impl TextRange {
    /// The range from `start` (included) to `end` (excluded).
    pub fn new(start: TextPosition, end: TextPosition) -> Self {
        Self { start, end }
    }

    /// First position in the range.
    pub fn start(&self) -> TextPosition {
        self.start
    }

    /// First position after the range.
    pub fn end(&self) -> TextPosition {
        self.end
    }
}

/// Replaces a range with new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    range: TextRange,
    new_text: String,
}

impl TextEdit {
    /// Replaces `range` with `new_text`.
    pub fn new(range: TextRange, new_text: impl Into<String>) -> Self {
        Self {
            range,
            new_text: new_text.into(),
        }
    }

    /// The replaced range, in pre-edit coordinates.
    pub fn range(&self) -> TextRange {
        self.range
    }

    /// The replacement.
    pub fn new_text(&self) -> &str {
        &self.new_text
    }
}

/// Severity of a balloon notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    /// Neutral information.
    Information,
    /// A warning.
    Warning,
    /// An error.
    Error,
}

/// A link in a notification; activating it runs an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationAction {
    label: SharedString,
    action_id: SharedString,
}

impl NotificationAction {
    /// A link labelled `label` that runs `action_id`.
    pub fn new(label: impl Into<SharedString>, action_id: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            action_id: action_id.into(),
        }
    }

    /// The link text.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The action to run with [`actions::run_action`].
    pub fn action_id(&self) -> &SharedString {
        &self.action_id
    }
}

/// A balloon notification requested by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    kind: NotificationKind,
    title: SharedString,
    body: SharedString,
    actions: Vec<NotificationAction>,
}

impl Notification {
    /// A notification without actions.
    pub fn new(
        kind: NotificationKind,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
    ) -> Self {
        Self {
            kind,
            title: title.into(),
            body: body.into(),
            actions: Vec::new(),
        }
    }

    /// Adds a link.
    pub fn with_action(mut self, action: NotificationAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Severity.
    pub fn kind(&self) -> NotificationKind {
        self.kind
    }

    /// Title line.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Plain text body.
    pub fn body(&self) -> &SharedString {
        &self.body
    }

    /// Links, in display order.
    pub fn actions(&self) -> &[NotificationAction] {
        &self.actions
    }
}

/// The stripe a tool window button sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolWindowAnchor {
    /// Left stripe.
    Left,
    /// Right stripe.
    Right,
    /// Bottom stripe.
    Bottom,
}

/// A tool window contributed by a plugin, with its latest content.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolWindow {
    plugin_id: SharedString,
    id: SharedString,
    title: SharedString,
    icon: SharedString,
    anchor: ToolWindowAnchor,
    content: Option<Arc<UiNode>>,
}

impl ToolWindow {
    /// A tool window without content yet.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: impl Into<SharedString>,
        anchor: ToolWindowAnchor,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            id: id.into(),
            title: title.into(),
            icon: icon.into(),
            anchor,
            content: None,
        }
    }

    /// Sets the content tree.
    pub fn with_content(mut self, content: Arc<UiNode>) -> Self {
        self.content = Some(content);
        self
    }

    pub(crate) fn set_content(&mut self, content: Arc<UiNode>) {
        self.content = Some(content);
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Id, unique within the plugin. Pair it with [`plugin_id`](Self::plugin_id)
    /// (or use [`key`](Self::key)) for a globally unique identity.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// `"<plugin id>/<tool window id>"`: globally unique and stable, suitable
    /// for an `ElementId` or a layout key.
    pub fn key(&self) -> SharedString {
        format!("{}/{}", self.plugin_id, self.id).into()
    }

    /// Header title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Stripe icon key, an IntelliJ expui icon path.
    pub fn icon(&self) -> &SharedString {
        &self.icon
    }

    /// The stripe it sits on.
    pub fn anchor(&self) -> ToolWindowAnchor {
        self.anchor
    }

    /// The latest content tree, if the plugin has set one.
    pub fn content(&self) -> Option<&Arc<UiNode>> {
        self.content.as_ref()
    }
}

/// A status bar widget contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusWidget {
    plugin_id: SharedString,
    id: SharedString,
    text: SharedString,
    icon: Option<SharedString>,
    tooltip: Option<SharedString>,
    action_id: Option<SharedString>,
}

impl StatusWidget {
    /// A text-only widget.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            id: id.into(),
            text: text.into(),
            icon: None,
            tooltip: None,
            action_id: None,
        }
    }

    /// Sets the icon key.
    pub fn with_icon(mut self, icon: Option<SharedString>) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the tooltip.
    pub fn with_tooltip(mut self, tooltip: Option<SharedString>) -> Self {
        self.tooltip = tooltip;
        self
    }

    /// Sets the action run on click.
    pub fn with_action_id(mut self, action_id: Option<SharedString>) -> Self {
        self.action_id = action_id;
        self
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Id, unique within the plugin.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// `"<plugin id>/<widget id>"`: globally unique and stable.
    pub fn key(&self) -> SharedString {
        format!("{}/{}", self.plugin_id, self.id).into()
    }

    /// Widget text.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// Icon key, if any.
    pub fn icon(&self) -> Option<&SharedString> {
        self.icon.as_ref()
    }

    /// Tooltip, if any.
    pub fn tooltip(&self) -> Option<&SharedString> {
        self.tooltip.as_ref()
    }

    /// Action to run with [`actions::run_action`] when clicked, if any.
    pub fn action_id(&self) -> Option<&SharedString> {
        self.action_id.as_ref()
    }
}

/// How to start a language server, contributed by a plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct LspServerConfig {
    plugin_id: SharedString,
    id: SharedString,
    language_id: SharedString,
    file_globs: Vec<SharedString>,
    command: SharedString,
    args: Vec<SharedString>,
    initialization_options: Option<serde_json::Value>,
    pub(crate) options: Arc<crate::LanguageServerOptions>,
}

impl LspServerConfig {
    /// A server without globs, arguments or options.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        id: impl Into<SharedString>,
        language_id: impl Into<SharedString>,
        command: impl Into<SharedString>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            id: id.into(),
            language_id: language_id.into(),
            file_globs: Vec::new(),
            command: command.into(),
            args: Vec::new(),
            initialization_options: None,
            options: Default::default(),
        }
    }

    /// Optional project rules from the contributing plugin's manifest.
    pub fn options(&self) -> &crate::LanguageServerOptions {
        &self.options
    }

    /// Sets the file globs the server handles.
    pub fn with_file_globs(mut self, globs: Vec<SharedString>) -> Self {
        self.file_globs = globs;
        self
    }

    /// Sets the command-line arguments.
    pub fn with_args(mut self, args: Vec<SharedString>) -> Self {
        self.args = args;
        self
    }

    /// Sets the LSP `initializationOptions`.
    pub fn with_initialization_options(mut self, options: Option<serde_json::Value>) -> Self {
        self.initialization_options = options;
        self
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Server id, unique within the plugin, for example `rust-analyzer`.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Language id, for example `rust`.
    pub fn language_id(&self) -> &SharedString {
        &self.language_id
    }

    /// Globs of the files the server handles, for example `*.rs`.
    pub fn file_globs(&self) -> &[SharedString] {
        &self.file_globs
    }

    /// Executable, to be looked up on `PATH`.
    pub fn command(&self) -> &SharedString {
        &self.command
    }

    /// Command-line arguments.
    pub fn args(&self) -> &[SharedString] {
        &self.args
    }

    /// LSP `initializationOptions`, if any.
    pub fn initialization_options(&self) -> Option<&serde_json::Value> {
        self.initialization_options.as_ref()
    }
}

/// A tree-sitter grammar shipped in a plugin package. Paths are absolute and
/// were checked to lie inside the package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grammar {
    plugin_id: SharedString,
    language_id: SharedString,
    file_globs: Vec<SharedString>,
    grammar_path: PathBuf,
    highlights_path: Option<PathBuf>,
}

impl Grammar {
    /// A grammar for `language_id` at `grammar_path`.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        language_id: impl Into<SharedString>,
        file_globs: Vec<SharedString>,
        grammar_path: PathBuf,
        highlights_path: Option<PathBuf>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            language_id: language_id.into(),
            file_globs,
            grammar_path,
            highlights_path,
        }
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Language id.
    pub fn language_id(&self) -> &SharedString {
        &self.language_id
    }

    /// Globs of the files the grammar parses.
    pub fn file_globs(&self) -> &[SharedString] {
        &self.file_globs
    }

    /// Absolute path of the grammar `.wasm`.
    pub fn grammar_path(&self) -> &Path {
        &self.grammar_path
    }

    /// Absolute path of the highlights query, if any.
    pub fn highlights_path(&self) -> Option<&Path> {
        self.highlights_path.as_deref()
    }
}

/// Maps one highlight capture to an IntelliJ `TextAttributesKey` name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeMapping {
    capture: SharedString,
    attributes_key: SharedString,
}

impl SchemeMapping {
    /// Maps `capture` (without `@`) to `attributes_key`.
    pub fn new(capture: impl Into<SharedString>, attributes_key: impl Into<SharedString>) -> Self {
        Self {
            capture: capture.into(),
            attributes_key: attributes_key.into(),
        }
    }

    /// Tree-sitter capture name without `@`.
    pub fn capture(&self) -> &SharedString {
        &self.capture
    }

    /// `TextAttributesKey` name, for example `DEFAULT_KEYWORD`.
    pub fn attributes_key(&self) -> &SharedString {
        &self.attributes_key
    }
}

/// Color scheme contribution for one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorSchemeFragment {
    plugin_id: SharedString,
    language_id: SharedString,
    mappings: Vec<SchemeMapping>,
}

impl ColorSchemeFragment {
    /// A fragment for `language_id`.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        language_id: impl Into<SharedString>,
        mappings: Vec<SchemeMapping>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            language_id: language_id.into(),
            mappings,
        }
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Language id.
    pub fn language_id(&self) -> &SharedString {
        &self.language_id
    }

    /// Capture mappings, in declaration order.
    pub fn mappings(&self) -> &[SchemeMapping] {
        &self.mappings
    }
}

/// The editor events plugins can subscribe to (API 0.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EditorEventKind {
    /// A document finished loading in an editor tab.
    DocumentOpened,
    /// The text of an open document changed; delivered debounced.
    DocumentChanged,
    /// An open document was written to disk.
    DocumentSaved,
    /// Another editor tab became the active one.
    ActiveEditorChanged,
}

impl EditorEventKind {
    /// Whether the event carries the document's text, so only plugins with
    /// editor read access may receive it.
    pub fn carries_text(self) -> bool {
        !matches!(self, Self::ActiveEditorChanged)
    }
}

/// What happened in the editor, as the application reports it to
/// [`PluginManager::editor_event`](crate::PluginManager::editor_event).
/// Documents are `file://` URIs, as the [`EditorHost`](crate::EditorHost)
/// names them; the host reads the text when it delivers the event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// A document finished loading in an editor tab.
    DocumentOpened(String),
    /// The text of an open document changed.
    DocumentChanged(String),
    /// An open document was written to disk.
    DocumentSaved(String),
    /// Another editor tab became the active one; `None` when none is.
    ActiveEditorChanged(Option<String>),
}

impl EditorEvent {
    /// The event's kind.
    pub fn kind(&self) -> EditorEventKind {
        match self {
            Self::DocumentOpened(_) => EditorEventKind::DocumentOpened,
            Self::DocumentChanged(_) => EditorEventKind::DocumentChanged,
            Self::DocumentSaved(_) => EditorEventKind::DocumentSaved,
            Self::ActiveEditorChanged(_) => EditorEventKind::ActiveEditorChanged,
        }
    }

    /// The document the event is about.
    pub fn document(&self) -> Option<&str> {
        match self {
            Self::DocumentOpened(document)
            | Self::DocumentChanged(document)
            | Self::DocumentSaved(document) => Some(document),
            Self::ActiveEditorChanged(document) => document.as_deref(),
        }
    }
}

/// A menu plugins can add actions to (API 0.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginMenu {
    /// The main menu's Tools menu.
    Tools,
    /// The editor's context menu.
    EditorPopup,
    /// The Project view's context menu.
    ProjectViewPopup,
}

impl PluginMenu {
    /// The action group id, as the [`actions`] registry knows it.
    pub fn group_id(self) -> &'static str {
        match self {
            Self::Tools => actions::TOOLS_MENU,
            Self::EditorPopup => actions::EDITOR_POPUP_MENU,
            Self::ProjectViewPopup => actions::PROJECT_VIEW_POPUP_MENU,
        }
    }
}

/// The tree-sitter query files of a language, absolute and checked to lie
/// inside the plugin package. Each is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryFiles {
    highlights: Option<PathBuf>,
    brackets: Option<PathBuf>,
    indents: Option<PathBuf>,
    outline: Option<PathBuf>,
    injections: Option<PathBuf>,
    folds: Option<PathBuf>,
}

impl QueryFiles {
    /// The file names a `[[languages]]` `queries` directory may hold, in the
    /// order [`QueryFiles::set`] takes them.
    pub const FILE_NAMES: [&'static str; 6] = [
        "highlights.scm",
        "brackets.scm",
        "indents.scm",
        "outline.scm",
        "injections.scm",
        "folds.scm",
    ];

    /// Sets the file of one of [`FILE_NAMES`](Self::FILE_NAMES); other names
    /// are ignored.
    pub(crate) fn set(&mut self, file_name: &str, path: PathBuf) {
        let slot = match file_name {
            "highlights.scm" => &mut self.highlights,
            "brackets.scm" => &mut self.brackets,
            "indents.scm" => &mut self.indents,
            "outline.scm" => &mut self.outline,
            "injections.scm" => &mut self.injections,
            "folds.scm" => &mut self.folds,
            _ => return,
        };
        *slot = Some(path);
    }

    /// `highlights.scm`: capture names the color scheme maps.
    pub fn highlights(&self) -> Option<&Path> {
        self.highlights.as_deref()
    }

    /// `brackets.scm`: `@open` / `@close` pairs for brace matching.
    pub fn brackets(&self) -> Option<&Path> {
        self.brackets.as_deref()
    }

    /// `indents.scm`: `@indent` / `@end` for the indent after Enter.
    pub fn indents(&self) -> Option<&Path> {
        self.indents.as_deref()
    }

    /// `outline.scm`: `@item` / `@name` symbols for Structure and the
    /// breadcrumbs.
    pub fn outline(&self) -> Option<&Path> {
        self.outline.as_deref()
    }

    /// `injections.scm`: embedded languages.
    pub fn injections(&self) -> Option<&Path> {
        self.injections.as_deref()
    }

    /// `folds.scm`: `@fold` regions.
    pub fn folds(&self) -> Option<&Path> {
        self.folds.as_deref()
    }

    /// Whether no file is set.
    pub fn is_empty(&self) -> bool {
        self.highlights.is_none()
            && self.brackets.is_none()
            && self.indents.is_none()
            && self.outline.is_none()
            && self.injections.is_none()
            && self.folds.is_none()
    }
}

/// The grammar a declared language parses with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageGrammar {
    /// A grammar the plugin ships: `grammars/<name>.wasm` in its package
    /// (absolute path).
    Wasm(PathBuf),
    /// A grammar the IDE bundles, by name (for example `json`).
    Bundled(SharedString),
}

/// A `[[languages]]` declaration of a plugin, with its files resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredLanguage {
    plugin_id: SharedString,
    id: SharedString,
    name: SharedString,
    grammar: Option<LanguageGrammar>,
    files: Vec<SharedString>,
    first_line: Option<SharedString>,
    line_comment: Option<SharedString>,
    block_comment: Option<(SharedString, SharedString)>,
    brackets: Vec<(SharedString, SharedString)>,
    indent: Option<SharedString>,
    queries: QueryFiles,
}

impl DeclaredLanguage {
    pub(crate) fn new(
        plugin_id: SharedString,
        decl: &crate::manifest::LanguageDecl,
        grammar: Option<LanguageGrammar>,
        queries: QueryFiles,
    ) -> Self {
        let shared = |text: &str| SharedString::from(text.to_owned());
        Self {
            plugin_id,
            id: shared(decl.id()),
            name: shared(decl.name()),
            grammar,
            files: decl.files().iter().map(|glob| shared(glob)).collect(),
            first_line: decl.first_line().map(shared),
            line_comment: decl.line_comment().map(shared),
            block_comment: decl
                .block_comment()
                .map(|(open, close)| (shared(open), shared(close))),
            brackets: decl
                .brackets()
                .iter()
                .map(|(open, close)| (shared(open), shared(close)))
                .collect(),
            indent: decl.indent().map(shared),
            queries,
        }
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Language id, for example `xml`.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Display name, for example `XML`.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The grammar, if the language has one.
    pub fn grammar(&self) -> Option<&LanguageGrammar> {
        self.grammar.as_ref()
    }

    /// File globs, for example `*.xml`.
    pub fn files(&self) -> &[SharedString] {
        &self.files
    }

    /// A regular expression matched against the first line of files the
    /// globs miss.
    pub fn first_line(&self) -> Option<&SharedString> {
        self.first_line.as_ref()
    }

    /// The line comment prefix.
    pub fn line_comment(&self) -> Option<&SharedString> {
        self.line_comment.as_ref()
    }

    /// The block comment delimiters.
    pub fn block_comment(&self) -> Option<(&SharedString, &SharedString)> {
        self.block_comment
            .as_ref()
            .map(|(open, close)| (open, close))
    }

    /// Bracket pairs.
    pub fn brackets(&self) -> &[(SharedString, SharedString)] {
        &self.brackets
    }

    /// One indent level.
    pub fn indent(&self) -> Option<&SharedString> {
        self.indent.as_ref()
    }

    /// The query files found in the `queries` directory.
    pub fn queries(&self) -> &QueryFiles {
        &self.queries
    }
}

/// Extra tree-sitter queries a plugin registered for a language
/// (`language.register-queries`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageQueries {
    plugin_id: SharedString,
    language_id: SharedString,
    files: QueryFiles,
}

impl LanguageQueries {
    /// Queries of `plugin_id` for `language_id`.
    pub fn new(
        plugin_id: impl Into<SharedString>,
        language_id: impl Into<SharedString>,
        files: QueryFiles,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            language_id: language_id.into(),
            files,
        }
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// Language id.
    pub fn language_id(&self) -> &SharedString {
        &self.language_id
    }

    /// The query files; never highlights.
    pub fn files(&self) -> &QueryFiles {
        &self.files
    }
}

/// An appearance file a plugin declares: a `[[themes]]` `.theme.json` or a
/// `[[color-schemes]]` `.icls`. The path is absolute and inside the package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceFile {
    plugin_id: SharedString,
    package_dir: PathBuf,
    path: PathBuf,
}

impl AppearanceFile {
    pub(crate) fn new(plugin_id: SharedString, package_dir: PathBuf, path: PathBuf) -> Self {
        Self {
            plugin_id,
            package_dir,
            path,
        }
    }

    /// The plugin's package directory, which paths inside the file (a
    /// theme's `editorScheme` file) are relative to.
    pub fn package_dir(&self) -> &Path {
        &self.package_dir
    }

    /// The contributing plugin.
    pub fn plugin_id(&self) -> &SharedString {
        &self.plugin_id
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}
