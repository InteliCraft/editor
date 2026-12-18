//! The [`LanguageService`] trait: document-oriented language intelligence.
//!
//! The trait mirrors IntelliJ's concepts (completion contributors, quick
//! documentation, navigation, Structure view, Search Everywhere symbols,
//! inspections, intentions, reformat, rename, inlay hints, semantic
//! highlighting) but speaks `lsp-types` so an LSP client, a WASM plugin and a
//! future native PSI engine can all implement it.
//!
//! Requests return `'static`, `Send` futures. They own everything they need,
//! so callers can run them on GPUI's background executor and drop them to
//! cancel. Document sync calls are synchronous: they only enqueue work, which
//! keeps them ordered before any request issued afterwards.

use std::sync::Arc;

use anyhow::Result;
use futures::{future::BoxFuture, stream::BoxStream};
use gpui_kit::SharedString;
use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, CodeAction,
    CodeActionContext, CodeActionOrCommand, CompletionContext, CompletionItem, CompletionResponse,
    Diagnostic, DocumentHighlight, DocumentSymbolResponse, ExecuteCommandParams, FileRename,
    FormattingOptions, GotoDefinitionResponse, Hover, InlayHint, Location, Position,
    PrepareRenameResponse, Range, SemanticTokens, SemanticTokensLegend, SignatureHelp,
    SignatureHelpContext, TextEdit, TypeHierarchyItem, WorkspaceEdit, WorkspaceSymbolResponse,
};

use crate::{DocumentChange, DocumentId, DocumentSnapshot, DocumentVersion};

/// A boxed, `Send`, owned language request.
pub type LangFuture<T> = BoxFuture<'static, Result<T>>;

/// A stream of diagnostics batches.
pub type DiagnosticsStream = BoxStream<'static, DocumentDiagnostics>;

/// An optional capability of a [`LanguageService`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Capability {
    Completion,
    CompletionResolve,
    Hover,
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
    References,
    DocumentSymbols,
    WorkspaceSymbols,
    Diagnostics,
    CodeActions,
    CodeActionResolve,
    ExecuteCommand,
    Formatting,
    RangeFormatting,
    Rename,
    PrepareRename,
    InlayHints,
    SemanticTokens,
    SemanticTokensRange,
    DocumentHighlight,
    SignatureHelp,
    CallHierarchy,
    TypeHierarchy,
    WillRenameFiles,
}

/// The diagnostics a service currently reports for one document. Each batch
/// replaces the previous one for that document and service.
#[derive(Debug, Clone)]
pub struct DocumentDiagnostics {
    document: DocumentId,
    version: Option<DocumentVersion>,
    diagnostics: Vec<Diagnostic>,
}

impl DocumentDiagnostics {
    pub fn new(
        document: DocumentId,
        version: Option<DocumentVersion>,
        diagnostics: Vec<Diagnostic>,
    ) -> Self {
        Self {
            document,
            version,
            diagnostics,
        }
    }

    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// The document version the diagnostics were computed for, if known.
    pub fn version(&self) -> Option<DocumentVersion> {
        self.version
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
}

/// Document-oriented language intelligence for one language (or a family of
/// languages) in one project root.
///
/// Every request is optional: [`supports`](Self::supports) reports what an
/// implementation answers, and the default methods answer "nothing".
pub trait LanguageService: Send + Sync + 'static {
    /// A stable id for this service instance, such as `"lsp:rust-analyzer"`.
    fn id(&self) -> SharedString;

    /// Whether the service answers `capability`. May change at runtime, for
    /// example after a language server registers a capability dynamically.
    fn supports(&self, capability: Capability) -> bool;

    // Document sync ------------------------------------------------------

    /// Start tracking `document`. Requests for a document require it open.
    fn open_document(&self, document: &DocumentSnapshot) -> Result<()>;

    /// Apply a change to an open document.
    fn change_document(&self, document: &DocumentId, change: &DocumentChange) -> Result<()>;

    /// The document was saved to disk with `text`.
    fn save_document(&self, _document: &DocumentId, _text: Option<&str>) -> Result<()> {
        Ok(())
    }

    /// Stop tracking `document`.
    fn close_document(&self, document: &DocumentId) -> Result<()>;

    // Requests -----------------------------------------------------------

    fn completion(
        &self,
        _document: &DocumentId,
        _position: Position,
        _context: Option<CompletionContext>,
    ) -> LangFuture<Option<CompletionResponse>> {
        ready(None)
    }

    /// Characters that open completion besides identifier characters
    /// (`"."`, `"::"`).
    fn completion_trigger_characters(&self) -> Vec<String> {
        Vec::new()
    }

    fn resolve_completion(&self, item: CompletionItem) -> LangFuture<CompletionItem> {
        ready(item)
    }

    /// Quick documentation.
    fn hover(&self, _document: &DocumentId, _position: Position) -> LangFuture<Option<Hover>> {
        ready(None)
    }

    fn definition(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(None)
    }

    fn declaration(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(None)
    }

    fn type_definition(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(None)
    }

    fn implementation(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(None)
    }

    /// Find Usages.
    fn references(
        &self,
        _document: &DocumentId,
        _position: Position,
        _include_declaration: bool,
    ) -> LangFuture<Vec<Location>> {
        ready(Vec::new())
    }

    /// The Structure view.
    fn document_symbols(
        &self,
        _document: &DocumentId,
    ) -> LangFuture<Option<DocumentSymbolResponse>> {
        ready(None)
    }

    /// Search Everywhere › Symbols.
    fn workspace_symbols(&self, _query: &str) -> LangFuture<Option<WorkspaceSymbolResponse>> {
        ready(None)
    }

    /// Pushed diagnostics (inspections). Each call returns a new subscriber
    /// stream; `None` when the service never reports diagnostics.
    fn subscribe_diagnostics(&self) -> Option<DiagnosticsStream> {
        None
    }

    /// Intentions and quick fixes for `range`.
    fn code_actions(
        &self,
        _document: &DocumentId,
        _range: Range,
        _context: CodeActionContext,
    ) -> LangFuture<Vec<CodeActionOrCommand>> {
        ready(Vec::new())
    }

    /// Fill in the `edit` of a lazily computed code action.
    fn resolve_code_action(&self, action: CodeAction) -> LangFuture<CodeAction> {
        ready(action)
    }

    fn execute_command(
        &self,
        _params: ExecuteCommandParams,
    ) -> LangFuture<Option<serde_json::Value>> {
        ready(None)
    }

    /// Reformat Code.
    fn formatting(
        &self,
        _document: &DocumentId,
        _options: FormattingOptions,
    ) -> LangFuture<Vec<TextEdit>> {
        ready(Vec::new())
    }

    fn range_formatting(
        &self,
        _document: &DocumentId,
        _range: Range,
        _options: FormattingOptions,
    ) -> LangFuture<Vec<TextEdit>> {
        ready(Vec::new())
    }

    fn prepare_rename(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Option<PrepareRenameResponse>> {
        ready(None)
    }

    fn rename(
        &self,
        _document: &DocumentId,
        _position: Position,
        _new_name: String,
    ) -> LangFuture<Option<WorkspaceEdit>> {
        ready(None)
    }

    fn inlay_hints(&self, _document: &DocumentId, _range: Range) -> LangFuture<Vec<InlayHint>> {
        ready(Vec::new())
    }

    /// The legend naming the token types of [`semantic_tokens`](Self::semantic_tokens).
    fn semantic_tokens_legend(&self) -> Option<SemanticTokensLegend> {
        None
    }

    /// Semantic tokens for `range`, or the whole document when `range` is
    /// `None` or range requests are unsupported. Tokens are delta-encoded from
    /// the start of the document either way.
    fn semantic_tokens(
        &self,
        _document: &DocumentId,
        _range: Option<Range>,
    ) -> LangFuture<Option<SemanticTokens>> {
        ready(None)
    }

    /// Highlight Usages in File: the read and write occurrences of the symbol
    /// at `position` in the same document.
    fn document_highlight(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Vec<DocumentHighlight>> {
        ready(Vec::new())
    }

    /// Parameter Info.
    fn signature_help(
        &self,
        _document: &DocumentId,
        _position: Position,
        _context: Option<SignatureHelpContext>,
    ) -> LangFuture<Option<SignatureHelp>> {
        ready(None)
    }

    /// Characters that open Parameter Info automatically (`"("`, `","`).
    fn signature_help_trigger_characters(&self) -> Vec<String> {
        Vec::new()
    }

    /// The call hierarchy roots at `position`.
    fn prepare_call_hierarchy(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Vec<CallHierarchyItem>> {
        ready(Vec::new())
    }

    /// Callers of `item`.
    fn incoming_calls(
        &self,
        _item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyIncomingCall>> {
        ready(Vec::new())
    }

    /// Callees of `item`.
    fn outgoing_calls(
        &self,
        _item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyOutgoingCall>> {
        ready(Vec::new())
    }

    /// The type hierarchy roots at `position`.
    fn prepare_type_hierarchy(
        &self,
        _document: &DocumentId,
        _position: Position,
    ) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(Vec::new())
    }

    fn supertypes(&self, _item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(Vec::new())
    }

    fn subtypes(&self, _item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        ready(Vec::new())
    }

    /// Edits that update references before files are renamed, such as
    /// `use` paths and imports.
    fn will_rename_files(&self, _files: Vec<FileRename>) -> LangFuture<Option<WorkspaceEdit>> {
        ready(None)
    }
}

/// A shared language service.
pub type SharedLanguageService = Arc<dyn LanguageService>;
