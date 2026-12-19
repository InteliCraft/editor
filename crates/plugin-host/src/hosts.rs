//! The seams the application implements to let plugins reach the editor and
//! the language subsystem, plus in-memory implementations for tests.
//!
//! Every method runs on the UI thread, **while the [`PluginManager`] entity
//! is being updated**: implementations may read and update other entities
//! but must not read or update the manager itself.
//!
//! [`PluginManager`]: crate::PluginManager

use std::{cell::RefCell, collections::BTreeMap};

use gpui_kit::App;

use crate::model::{
    AppearanceFile, ColorSchemeFragment, DeclaredLanguage, Grammar, HostError, LanguageQueries,
    LspServerConfig, TextEdit, TextPosition, TextRange,
};

/// Gives plugins access to open documents. Calls arrive only from plugins
/// that were granted the matching `editor` capability.
pub trait EditorHost {
    /// URI of the document in the focused editor tab.
    fn active_document(&self, cx: &App) -> Option<String>;

    /// The whole text of an open document.
    fn read_text(&self, document: &str, cx: &App) -> Result<String, HostError>;

    /// The text inside `range`. The default slices [`read_text`](Self::read_text).
    fn read_range(&self, document: &str, range: TextRange, cx: &App) -> Result<String, HostError> {
        let text = self.read_text(document, cx)?;
        let start = offset_of(&text, range.start())?;
        let end = offset_of(&text, range.end())?;
        if start > end {
            return Err(HostError::InvalidArgument(
                "the range ends before it starts".into(),
            ));
        }
        Ok(text[start..end].to_owned())
    }

    /// Selections of the editor showing `document`; a bare caret is an empty
    /// range.
    fn selections(&self, document: &str, cx: &App) -> Result<Vec<TextRange>, HostError>;

    /// Applies `edits` as one undoable change. Ranges are in pre-edit
    /// coordinates and do not overlap.
    fn apply_edits(
        &self,
        document: &str,
        edits: &[TextEdit],
        cx: &mut App,
    ) -> Result<(), HostError>;

    /// Opens `document` in an editor tab and moves the caret to `position`.
    fn open_file(
        &self,
        document: &str,
        position: Option<TextPosition>,
        cx: &mut App,
    ) -> Result<(), HostError>;
}

/// Receives the language and appearance contributions of plugins: what
/// their components register and what their manifests declare (API 0.3).
/// The same data is emitted as [`PluginEvent`](crate::PluginEvent)s;
/// implement whichever fits.
///
/// The `*_declared` methods and [`queries_registered`](Self::queries_registered)
/// may refuse a contribution: the error is shown as the plugin's failure
/// (declarations) or returned to the plugin (queries).
pub trait LanguageHost {
    /// A plugin registered a language server.
    fn lsp_server_registered(&self, config: &LspServerConfig, cx: &mut App) {
        let _ = (config, cx);
    }

    /// A plugin registered a tree-sitter grammar.
    fn grammar_registered(&self, grammar: &Grammar, cx: &mut App) {
        let _ = (grammar, cx);
    }

    /// A plugin registered a color scheme fragment.
    fn color_scheme_registered(&self, fragment: &ColorSchemeFragment, cx: &mut App) {
        let _ = (fragment, cx);
    }

    /// A plugin's manifest declares a language (`[[languages]]`).
    fn language_declared(
        &self,
        language: &DeclaredLanguage,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let _ = (language, cx);
        Ok(())
    }

    /// A plugin registered extra queries for a language. Refuse with
    /// [`HostError::NotFound`] when no grammar of that language is known.
    fn queries_registered(&self, queries: &LanguageQueries, cx: &mut App) -> Result<(), HostError> {
        let _ = (queries, cx);
        Ok(())
    }

    /// A plugin's manifest declares an IntelliJ `.theme.json` (`[[themes]]`).
    fn theme_declared(&self, theme: &AppearanceFile, cx: &mut App) -> Result<(), HostError> {
        let _ = (theme, cx);
        Ok(())
    }

    /// A plugin's manifest declares an IntelliJ editor color scheme
    /// (`[[color-schemes]]`).
    fn color_scheme_declared(
        &self,
        scheme: &AppearanceFile,
        cx: &mut App,
    ) -> Result<(), HostError> {
        let _ = (scheme, cx);
        Ok(())
    }

    /// A plugin stopped: drop every language and appearance contribution it
    /// made.
    fn contributions_removed(&self, plugin_id: &str, cx: &mut App) {
        let _ = (plugin_id, cx);
    }
}

/// Byte offset of `position` in `text`. The column is clamped to the end of
/// its line, as LSP clients do; a line past the end is an error.
pub fn offset_of(text: &str, position: TextPosition) -> Result<usize, HostError> {
    let mut line_start = 0;
    for _ in 0..position.line() {
        match text[line_start..].find('\n') {
            Some(newline) => line_start += newline + 1,
            None => {
                return Err(HostError::InvalidArgument(format!(
                    "line {} is past the end of the document",
                    position.line()
                )));
            }
        }
    }
    let line = text[line_start..].split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut units = 0;
    for (offset, c) in line.char_indices() {
        if units >= position.column() {
            return Ok(line_start + offset);
        }
        units += c.len_utf16() as u32;
    }
    Ok(line_start + line.len())
}

/// Applies non-overlapping edits given in pre-edit coordinates.
pub fn apply_text_edits(text: &str, edits: &[TextEdit]) -> Result<String, HostError> {
    let mut spans = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = offset_of(text, edit.range().start())?;
        let end = offset_of(text, edit.range().end())?;
        if start > end {
            return Err(HostError::InvalidArgument(
                "an edit ends before it starts".into(),
            ));
        }
        spans.push((start, end, edit.new_text()));
    }
    spans.sort_by_key(|(start, end, _)| (*start, *end));
    if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(HostError::InvalidArgument("edits overlap".into()));
    }
    let mut result = text.to_owned();
    for (start, end, new_text) in spans.into_iter().rev() {
        result.replace_range(start..end, new_text);
    }
    Ok(result)
}

/// An [`EditorHost`] with no documents: nothing is active and every document
/// is "not found". The default until the application installs its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEditorHost;

impl EditorHost for NoEditorHost {
    fn active_document(&self, _cx: &App) -> Option<String> {
        None
    }

    fn read_text(&self, document: &str, _cx: &App) -> Result<String, HostError> {
        Err(HostError::NotFound(document.to_owned()))
    }

    fn selections(&self, document: &str, _cx: &App) -> Result<Vec<TextRange>, HostError> {
        Err(HostError::NotFound(document.to_owned()))
    }

    fn apply_edits(&self, document: &str, _: &[TextEdit], _cx: &mut App) -> Result<(), HostError> {
        Err(HostError::NotFound(document.to_owned()))
    }

    fn open_file(
        &self,
        document: &str,
        _: Option<TextPosition>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        Err(HostError::NotFound(document.to_owned()))
    }
}

/// A [`LanguageHost`] that ignores everything.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLanguageHost;

impl LanguageHost for NoLanguageHost {}

/// An [`EditorHost`] over documents held in memory, for tests.
#[derive(Debug, Default)]
pub struct InMemoryEditorHost {
    state: RefCell<InMemoryEditor>,
}

#[derive(Debug, Default)]
struct InMemoryEditor {
    documents: BTreeMap<String, String>,
    selections: BTreeMap<String, Vec<TextRange>>,
    active: Option<String>,
    opened: Vec<(String, Option<TextPosition>)>,
}

impl InMemoryEditorHost {
    /// An editor with no documents.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces a document and makes it the active one.
    pub fn open_document(&self, uri: impl Into<String>, text: impl Into<String>) {
        let uri = uri.into();
        let mut state = self.state.borrow_mut();
        state.documents.insert(uri.clone(), text.into());
        state.active = Some(uri);
    }

    /// Sets the selections reported for a document.
    pub fn set_selections(&self, uri: impl Into<String>, selections: Vec<TextRange>) {
        self.state
            .borrow_mut()
            .selections
            .insert(uri.into(), selections);
    }

    /// Current text of a document.
    pub fn text(&self, uri: &str) -> Option<String> {
        self.state.borrow().documents.get(uri).cloned()
    }

    /// Every `open_file` call so far, oldest first.
    pub fn opened(&self) -> Vec<(String, Option<TextPosition>)> {
        self.state.borrow().opened.clone()
    }
}

impl EditorHost for InMemoryEditorHost {
    fn active_document(&self, _cx: &App) -> Option<String> {
        self.state.borrow().active.clone()
    }

    fn read_text(&self, document: &str, _cx: &App) -> Result<String, HostError> {
        self.text(document)
            .ok_or_else(|| HostError::NotFound(document.to_owned()))
    }

    fn selections(&self, document: &str, _cx: &App) -> Result<Vec<TextRange>, HostError> {
        let state = self.state.borrow();
        if !state.documents.contains_key(document) {
            return Err(HostError::NotFound(document.to_owned()));
        }
        Ok(state.selections.get(document).cloned().unwrap_or_default())
    }

    fn apply_edits(
        &self,
        document: &str,
        edits: &[TextEdit],
        _cx: &mut App,
    ) -> Result<(), HostError> {
        let mut state = self.state.borrow_mut();
        let text = state
            .documents
            .get_mut(document)
            .ok_or_else(|| HostError::NotFound(document.to_owned()))?;
        *text = apply_text_edits(text, edits)?;
        Ok(())
    }

    fn open_file(
        &self,
        document: &str,
        position: Option<TextPosition>,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        let mut state = self.state.borrow_mut();
        state.opened.push((document.to_owned(), position));
        state.active = Some(document.to_owned());
        Ok(())
    }
}

/// A [`LanguageHost`] that records what it receives, for tests.
#[derive(Debug, Default)]
pub struct RecordingLanguageHost {
    lsp_servers: RefCell<Vec<LspServerConfig>>,
    grammars: RefCell<Vec<Grammar>>,
    color_schemes: RefCell<Vec<ColorSchemeFragment>>,
    languages: RefCell<Vec<DeclaredLanguage>>,
    queries: RefCell<Vec<LanguageQueries>>,
    themes: RefCell<Vec<AppearanceFile>>,
    scheme_files: RefCell<Vec<AppearanceFile>>,
}

impl RecordingLanguageHost {
    /// A host with nothing recorded.
    pub fn new() -> Self {
        Self::default()
    }

    /// Language servers currently registered.
    pub fn lsp_servers(&self) -> Vec<LspServerConfig> {
        self.lsp_servers.borrow().clone()
    }

    /// Grammars currently registered.
    pub fn grammars(&self) -> Vec<Grammar> {
        self.grammars.borrow().clone()
    }

    /// Color scheme fragments currently registered.
    pub fn color_schemes(&self) -> Vec<ColorSchemeFragment> {
        self.color_schemes.borrow().clone()
    }

    /// Languages currently declared.
    pub fn languages(&self) -> Vec<DeclaredLanguage> {
        self.languages.borrow().clone()
    }

    /// Query sets currently registered.
    pub fn queries(&self) -> Vec<LanguageQueries> {
        self.queries.borrow().clone()
    }

    /// Theme files currently declared.
    pub fn themes(&self) -> Vec<AppearanceFile> {
        self.themes.borrow().clone()
    }

    /// Color scheme files currently declared.
    pub fn scheme_files(&self) -> Vec<AppearanceFile> {
        self.scheme_files.borrow().clone()
    }
}

impl LanguageHost for RecordingLanguageHost {
    fn lsp_server_registered(&self, config: &LspServerConfig, _cx: &mut App) {
        self.lsp_servers.borrow_mut().push(config.clone());
    }

    fn grammar_registered(&self, grammar: &Grammar, _cx: &mut App) {
        self.grammars.borrow_mut().push(grammar.clone());
    }

    fn color_scheme_registered(&self, fragment: &ColorSchemeFragment, _cx: &mut App) {
        self.color_schemes.borrow_mut().push(fragment.clone());
    }

    fn language_declared(
        &self,
        language: &DeclaredLanguage,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.languages.borrow_mut().push(language.clone());
        Ok(())
    }

    /// Accepts queries for a language some plugin registered a grammar for
    /// or declared.
    fn queries_registered(
        &self,
        queries: &LanguageQueries,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        let language = queries.language_id();
        let known = self
            .grammars
            .borrow()
            .iter()
            .any(|grammar| grammar.language_id() == language)
            || self
                .languages
                .borrow()
                .iter()
                .any(|declared| declared.id() == language);
        if !known {
            return Err(HostError::NotFound(format!(
                "no grammar of the language `{language}` is registered"
            )));
        }
        self.queries.borrow_mut().push(queries.clone());
        Ok(())
    }

    fn theme_declared(&self, theme: &AppearanceFile, _cx: &mut App) -> Result<(), HostError> {
        self.themes.borrow_mut().push(theme.clone());
        Ok(())
    }

    fn color_scheme_declared(
        &self,
        scheme: &AppearanceFile,
        _cx: &mut App,
    ) -> Result<(), HostError> {
        self.scheme_files.borrow_mut().push(scheme.clone());
        Ok(())
    }

    fn contributions_removed(&self, plugin_id: &str, _cx: &mut App) {
        self.languages
            .borrow_mut()
            .retain(|l| l.plugin_id().as_ref() != plugin_id);
        self.queries
            .borrow_mut()
            .retain(|q| q.plugin_id().as_ref() != plugin_id);
        self.themes
            .borrow_mut()
            .retain(|t| t.plugin_id().as_ref() != plugin_id);
        self.scheme_files
            .borrow_mut()
            .retain(|s| s.plugin_id().as_ref() != plugin_id);
        self.lsp_servers
            .borrow_mut()
            .retain(|c| c.plugin_id().as_ref() != plugin_id);
        self.grammars
            .borrow_mut()
            .retain(|g| g.plugin_id().as_ref() != plugin_id);
        self.color_schemes
            .borrow_mut()
            .retain(|f| f.plugin_id().as_ref() != plugin_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(line: u32, column: u32) -> TextPosition {
        TextPosition::new(line, column)
    }

    fn edit(start: (u32, u32), end: (u32, u32), text: &str) -> TextEdit {
        TextEdit::new(
            TextRange::new(pos(start.0, start.1), pos(end.0, end.1)),
            text,
        )
    }

    #[test]
    fn offsets_count_utf16_units_and_clamp_columns() {
        let text = "ab\r\n😀é!\nlast";
        assert_eq!(offset_of(text, pos(0, 0)), Ok(0));
        assert_eq!(offset_of(text, pos(0, 99)), Ok(2), "clamped before the CR");
        assert_eq!(offset_of(text, pos(1, 0)), Ok(4));
        // The emoji is two UTF-16 units and four bytes.
        assert_eq!(offset_of(text, pos(1, 2)), Ok(8));
        assert_eq!(offset_of(text, pos(1, 3)), Ok(10));
        assert_eq!(offset_of(text, pos(2, 4)), Ok(text.len()));
        assert!(matches!(
            offset_of(text, pos(3, 0)),
            Err(HostError::InvalidArgument(_))
        ));
    }

    #[test]
    fn applies_edits_in_pre_edit_coordinates() {
        let text = "let a = 1;\nlet b = 2;\n";
        let edited = apply_text_edits(
            text,
            &[
                edit((1, 4), (1, 5), "beta"),
                edit((0, 4), (0, 5), "alpha"),
                edit((0, 0), (0, 0), "// "),
            ],
        )
        .unwrap();
        assert_eq!(edited, "// let alpha = 1;\nlet beta = 2;\n");
        assert_eq!(
            apply_text_edits(
                text,
                &[edit((0, 0), (0, 5), "x"), edit((0, 4), (0, 6), "y")]
            ),
            Err(HostError::InvalidArgument("edits overlap".into()))
        );
        assert!(apply_text_edits(text, &[edit((0, 5), (0, 1), "x")]).is_err());
    }
}
