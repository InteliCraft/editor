//! [`LspLanguageService`]: a [`LanguageService`] backed by one language
//! server.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
};

use anyhow::{Result, anyhow, bail};
use futures::{StreamExt as _, channel::mpsc};
use gpui_kit::SharedString;
use lang_api::{
    Capability, DiagnosticsStream, DocumentChange, DocumentDiagnostics, DocumentId,
    DocumentSnapshot, DocumentVersion, LangFuture, LanguageId, LanguageService,
};
use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyIncomingCallsParams, CallHierarchyItem,
    CallHierarchyOutgoingCall, CallHierarchyOutgoingCallsParams, CallHierarchyPrepareParams,
    CallHierarchyServerCapability, CodeAction, CodeActionContext, CodeActionOrCommand,
    CodeActionParams, CodeActionProviderCapability, CompletionContext, CompletionItem,
    CompletionParams, CompletionResponse, DeclarationCapability, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentHighlight, DocumentHighlightParams,
    DocumentRangeFormattingParams, DocumentSymbolParams, DocumentSymbolResponse,
    ExecuteCommandParams, FileRename, FormattingOptions, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverParams, HoverProviderCapability,
    ImplementationProviderCapability, InlayHint, InlayHintParams, Location, OneOf, Position,
    PrepareRenameResponse, PublishDiagnosticsParams, Range, ReferenceContext, ReferenceParams,
    RenameFilesParams, RenameOptions, RenameParams, SemanticTokens, SemanticTokensFullOptions,
    SemanticTokensLegend, SemanticTokensParams, SemanticTokensRangeParams,
    SemanticTokensRangeResult, SemanticTokensResult, SemanticTokensServerCapabilities,
    ServerCapabilities, SignatureHelp, SignatureHelpContext, SignatureHelpParams,
    TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncSaveOptions, TextEdit,
    TypeDefinitionProviderCapability, TypeHierarchyItem, TypeHierarchyPrepareParams,
    TypeHierarchySubtypesParams, TypeHierarchySupertypesParams, VersionedTextDocumentIdentifier,
    WorkspaceEdit, WorkspaceSymbolParams, WorkspaceSymbolResponse,
    notification::{
        DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument,
    },
    request::{self, Request},
};

use crate::rpc::{RpcError, error_codes};
use crate::server::{LanguageServer, ServerEvent, one_of_enabled};

struct OpenDocument {
    language: LanguageId,
    version: DocumentVersion,
    text: Arc<str>,
}

/// A [`LanguageService`] that forwards to a [`LanguageServer`].
///
/// Open documents (with their latest text) are tracked so that a restarted
/// server can be handed the same state with [`replace_server`]. Diagnostics
/// arrive through [`handle_event`]; the latest batch per document is kept and
/// replayed to new subscribers.
///
/// [`replace_server`]: Self::replace_server
/// [`handle_event`]: Self::handle_event
pub struct LspLanguageService {
    id: SharedString,
    server: RwLock<LanguageServer>,
    documents: Arc<Mutex<HashMap<DocumentId, OpenDocument>>>,
    diagnostics: Arc<DiagnosticsHub>,
}

/// The latest diagnostics per document and their subscribers, shared with
/// the pull-diagnostics requests in flight.
#[derive(Default)]
struct DiagnosticsHub {
    latest: Mutex<HashMap<DocumentId, DocumentDiagnostics>>,
    subscribers: Mutex<Vec<mpsc::UnboundedSender<DocumentDiagnostics>>>,
}

impl DiagnosticsHub {
    fn publish(&self, batch: DocumentDiagnostics) {
        lock(&self.latest).insert(batch.document().clone(), batch.clone());
        self.broadcast(batch);
    }

    fn broadcast(&self, batch: DocumentDiagnostics) {
        lock(&self.subscribers)
            .retain(|subscriber| subscriber.unbounded_send(batch.clone()).is_ok());
    }
}

impl std::fmt::Debug for LspLanguageService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspLanguageService")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl LspLanguageService {
    /// Wrap an initialised server.
    pub fn new(server: LanguageServer) -> Self {
        Self {
            id: format!("lsp:{}", server.id()).into(),
            server: RwLock::new(server),
            documents: Arc::default(),
            diagnostics: Arc::default(),
        }
    }

    /// The current server.
    pub fn server(&self) -> LanguageServer {
        self.server
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Swap in a restarted, initialised server and re-open every tracked
    /// document on it. Diagnostics from the old server are cleared.
    pub fn replace_server(&self, server: LanguageServer) -> Result<()> {
        *self.server.write().unwrap_or_else(|e| e.into_inner()) = server.clone();
        let cleared: Vec<DocumentId> = lock(&self.diagnostics.latest)
            .drain()
            .map(|(id, _)| id)
            .collect();
        for document in cleared {
            self.broadcast(DocumentDiagnostics::new(document, None, Vec::new()));
        }
        let documents = lock(&self.documents);
        for (id, document) in documents.iter() {
            server
                .connection()
                .notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                    text_document: TextDocumentItem::new(
                        id.uri().clone(),
                        lsp_language_id(document.language.as_str()).to_owned(),
                        document.version.get(),
                        document.text.to_string(),
                    ),
                })?;
        }
        Ok(())
    }

    /// Route a server event that concerns this service (diagnostics).
    pub fn handle_event(&self, event: &ServerEvent) {
        if let ServerEvent::Diagnostics(params) = event {
            self.publish_diagnostics(params.clone());
        }
    }

    /// Record and broadcast a `textDocument/publishDiagnostics` batch.
    pub fn publish_diagnostics(&self, params: PublishDiagnosticsParams) {
        let batch = DocumentDiagnostics::new(
            DocumentId::from_uri(params.uri),
            params.version.map(DocumentVersion::new),
            params.diagnostics,
        );
        self.diagnostics.publish(batch);
    }

    /// The latest diagnostics for `document`.
    pub fn diagnostics_for(&self, document: &DocumentId) -> Option<DocumentDiagnostics> {
        lock(&self.diagnostics.latest).get(document).cloned()
    }

    /// The version last sent for an open document.
    pub fn document_version(&self, document: &DocumentId) -> Option<DocumentVersion> {
        lock(&self.documents).get(document).map(|doc| doc.version)
    }

    fn broadcast(&self, batch: DocumentDiagnostics) {
        self.diagnostics.broadcast(batch);
    }

    /// Whether the server wants its diagnostics pulled
    /// (`textDocument/diagnostic`) rather than pushing them.
    pub fn pulls_diagnostics(&self) -> bool {
        let server = self.server();
        server.with_capabilities(|caps| caps.diagnostic_provider.is_some())
            || server.has_registration(request::DocumentDiagnosticRequest::METHOD)
    }

    /// Asks a pull-model server for `document`'s diagnostics and publishes
    /// them, unless the document changed meanwhile (a newer pull follows).
    fn pull_diagnostics(&self, document: &DocumentId) {
        if !self.pulls_diagnostics() {
            return;
        }
        let Some(version) = self.document_version(document) else {
            return;
        };
        // Raw params: lsp-types writes absent optional fields as `null`,
        // which strict servers (TypeScript 7) reject.
        let server = self.server();
        let response = server.connection().request_raw(
            request::DocumentDiagnosticRequest::METHOD,
            serde_json::json!({ "textDocument": { "uri": document.uri() } }),
            server.config().timeout(),
        );
        let hub = Arc::downgrade(&self.diagnostics);
        let document = document.clone();
        let current = Arc::downgrade(&self.documents);
        smol::spawn(async move {
            let report = match response
                .await
                .map_err(anyhow::Error::from)
                .and_then(|value| {
                    serde_json::from_value::<lsp_types::DocumentDiagnosticReportResult>(value)
                        .map_err(anyhow::Error::from)
                }) {
                Ok(report) => report,
                Err(error) => {
                    log::debug!(target: "lsp", "pull diagnostics: {error:#}");
                    return;
                }
            };
            let (Some(hub), Some(current)) = (hub.upgrade(), current.upgrade()) else {
                return;
            };
            if lock(&current).get(&document).map(|open| open.version) != Some(version) {
                return;
            }
            let items = match report {
                lsp_types::DocumentDiagnosticReportResult::Report(
                    lsp_types::DocumentDiagnosticReport::Full(full),
                ) => full.full_document_diagnostic_report.items,
                // `unchanged` keeps what was published; partial results
                // are not requested.
                _ => return,
            };
            hub.publish(DocumentDiagnostics::new(document, Some(version), items));
        })
        .detach();
    }

    /// Pulls every open document's diagnostics again, after the server's
    /// `workspace/diagnostic/refresh`.
    pub fn refresh_pulled_diagnostics(&self) {
        let documents: Vec<DocumentId> = lock(&self.documents).keys().cloned().collect();
        for document in documents {
            self.pull_diagnostics(&document);
        }
    }

    /// Sends `R`, retrying when the server answers ContentModified or
    /// ServerCancelled because the document changed while it worked, as
    /// VS Code's client does: rust-analyzer cancels requests that a
    /// `didChange` overtakes. The server only answers so once that
    /// `didChange` reached it, and notifications go out in order as they
    /// are sent, so the retry follows every change sent before it.
    fn request<R>(&self, params: R::Params) -> LangFuture<R::Result>
    where
        R: Request,
        R::Params: Clone + Send + 'static,
        R::Result: Send + 'static,
    {
        let server = self.server();
        let connection = server.connection().clone();
        let timeout = server.config().timeout();
        let first = connection.request::<R>(params.clone(), timeout);
        Box::pin(async move {
            let mut result = first.await;
            for _ in 0..STALE_RETRIES {
                if !result.as_ref().err().is_some_and(is_stale) {
                    break;
                }
                // Give way to other work before resending.
                smol::future::yield_now().await;
                result = connection.request::<R>(params.clone(), timeout).await;
            }
            result.map_err(|e| anyhow!("{}: {e}", R::METHOD))
        })
    }

    /// Sends `R` once: for requests whose answer is useless once the text
    /// changed (completion), or that must not run twice (commands).
    fn request_once<R>(&self, params: R::Params) -> LangFuture<R::Result>
    where
        R: Request,
        R::Result: Send + 'static,
    {
        let server = self.server();
        let response = server
            .connection()
            .request::<R>(params, server.config().timeout());
        Box::pin(async move { response.await.map_err(|e| anyhow!("{}: {e}", R::METHOD)) })
    }

    fn sync_kind(&self) -> TextDocumentSyncKind {
        self.server()
            .with_capabilities(|caps| match &caps.text_document_sync {
                Some(TextDocumentSyncCapability::Kind(kind)) => *kind,
                Some(TextDocumentSyncCapability::Options(options)) => {
                    options.change.unwrap_or(TextDocumentSyncKind::NONE)
                }
                None => TextDocumentSyncKind::NONE,
            })
    }

    /// Whether `didSave` should carry the text.
    fn save_includes_text(&self) -> Option<bool> {
        self.server()
            .with_capabilities(|caps| match &caps.text_document_sync {
                Some(TextDocumentSyncCapability::Options(options)) => match &options.save {
                    Some(TextDocumentSyncSaveOptions::Supported(true)) => Some(false),
                    Some(TextDocumentSyncSaveOptions::SaveOptions(save)) => {
                        Some(save.include_text.unwrap_or(false))
                    }
                    _ => None,
                },
                Some(TextDocumentSyncCapability::Kind(_)) => Some(false),
                None => None,
            })
    }
}

/// How often [`LspLanguageService::request`] retries a stale request.
const STALE_RETRIES: u32 = 3;

/// Whether the server gave up on a request because the document changed
/// under it: ContentModified, or ServerCancelled (LSP 3.17).
fn is_stale(error: &RpcError) -> bool {
    matches!(
        error,
        RpcError::Response(response)
            if response.code == error_codes::CONTENT_MODIFIED
                || response.code == error_codes::SERVER_CANCELLED
    )
}

/// The LSP `languageId` of an Intelicraft language id, where they differ.
fn lsp_language_id(language: &str) -> &str {
    match language {
        "tsx" => "typescriptreact",
        "jsx" => "javascriptreact",
        other => other,
    }
}

fn position_params(document: &DocumentId, position: Position) -> TextDocumentPositionParams {
    TextDocumentPositionParams::new(
        TextDocumentIdentifier::new(document.uri().clone()),
        position,
    )
}

fn text_document(document: &DocumentId) -> TextDocumentIdentifier {
    TextDocumentIdentifier::new(document.uri().clone())
}

fn static_support(caps: &ServerCapabilities, capability: Capability) -> bool {
    match capability {
        Capability::Completion => caps.completion_provider.is_some(),
        Capability::CompletionResolve => caps
            .completion_provider
            .as_ref()
            .and_then(|options| options.resolve_provider)
            .unwrap_or(false),
        Capability::Hover => matches!(
            caps.hover_provider,
            Some(HoverProviderCapability::Simple(true) | HoverProviderCapability::Options(_))
        ),
        Capability::Definition => one_of_enabled(&caps.definition_provider),
        Capability::Declaration => matches!(
            caps.declaration_provider,
            Some(DeclarationCapability::Simple(true))
                | Some(DeclarationCapability::RegistrationOptions(_))
                | Some(DeclarationCapability::Options(_))
        ),
        Capability::TypeDefinition => matches!(
            caps.type_definition_provider,
            Some(TypeDefinitionProviderCapability::Simple(true))
                | Some(TypeDefinitionProviderCapability::Options(_))
        ),
        Capability::Implementation => matches!(
            caps.implementation_provider,
            Some(ImplementationProviderCapability::Simple(true))
                | Some(ImplementationProviderCapability::Options(_))
        ),
        Capability::References => one_of_enabled(&caps.references_provider),
        Capability::DocumentSymbols => one_of_enabled(&caps.document_symbol_provider),
        Capability::WorkspaceSymbols => one_of_enabled(&caps.workspace_symbol_provider),
        // Every server may push diagnostics.
        Capability::Diagnostics => true,
        Capability::CodeActions => matches!(
            caps.code_action_provider,
            Some(
                CodeActionProviderCapability::Simple(true)
                    | CodeActionProviderCapability::Options(_)
            )
        ),
        Capability::CodeActionResolve => matches!(
            &caps.code_action_provider,
            Some(CodeActionProviderCapability::Options(options))
                if options.resolve_provider == Some(true)
        ),
        Capability::ExecuteCommand => caps.execute_command_provider.is_some(),
        Capability::Formatting => one_of_enabled(&caps.document_formatting_provider),
        Capability::RangeFormatting => one_of_enabled(&caps.document_range_formatting_provider),
        Capability::Rename => one_of_enabled(&caps.rename_provider),
        Capability::PrepareRename => matches!(
            &caps.rename_provider,
            Some(OneOf::Right(RenameOptions {
                prepare_provider: Some(true),
                ..
            }))
        ),
        Capability::InlayHints => one_of_enabled(&caps.inlay_hint_provider),
        Capability::SemanticTokens => semantic_tokens_options(caps).is_some_and(|options| {
            matches!(
                options.full,
                Some(
                    SemanticTokensFullOptions::Bool(true) | SemanticTokensFullOptions::Delta { .. }
                )
            ) || options.range == Some(true)
        }),
        Capability::SemanticTokensRange => {
            semantic_tokens_options(caps).is_some_and(|options| options.range == Some(true))
        }
        Capability::DocumentHighlight => one_of_enabled(&caps.document_highlight_provider),
        Capability::SignatureHelp => caps.signature_help_provider.is_some(),
        Capability::CallHierarchy => matches!(
            caps.call_hierarchy_provider,
            Some(
                CallHierarchyServerCapability::Simple(true)
                    | CallHierarchyServerCapability::Options(_)
            )
        ),
        Capability::WillRenameFiles => caps
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.file_operations.as_ref())
            .is_some_and(|operations| operations.will_rename.is_some()),
        _ => false,
    }
}

fn semantic_tokens_options(caps: &ServerCapabilities) -> Option<&lsp_types::SemanticTokensOptions> {
    match caps.semantic_tokens_provider.as_ref()? {
        SemanticTokensServerCapabilities::SemanticTokensOptions(options) => Some(options),
        SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(options) => {
            Some(&options.semantic_tokens_options)
        }
    }
}

/// The method a server registers dynamically for a capability.
fn registration_method(capability: Capability) -> Option<&'static str> {
    Some(match capability {
        Capability::Completion => request::Completion::METHOD,
        Capability::Hover => request::HoverRequest::METHOD,
        Capability::Definition => request::GotoDefinition::METHOD,
        Capability::Declaration => request::GotoDeclaration::METHOD,
        Capability::TypeDefinition => request::GotoTypeDefinition::METHOD,
        Capability::Implementation => request::GotoImplementation::METHOD,
        Capability::References => request::References::METHOD,
        Capability::DocumentSymbols => request::DocumentSymbolRequest::METHOD,
        Capability::WorkspaceSymbols => request::WorkspaceSymbolRequest::METHOD,
        Capability::CodeActions => request::CodeActionRequest::METHOD,
        Capability::ExecuteCommand => request::ExecuteCommand::METHOD,
        Capability::Formatting => request::Formatting::METHOD,
        Capability::RangeFormatting => request::RangeFormatting::METHOD,
        Capability::Rename => request::Rename::METHOD,
        Capability::InlayHints => request::InlayHintRequest::METHOD,
        Capability::SemanticTokens => "textDocument/semanticTokens",
        Capability::DocumentHighlight => request::DocumentHighlightRequest::METHOD,
        Capability::SignatureHelp => request::SignatureHelpRequest::METHOD,
        Capability::CallHierarchy => request::CallHierarchyPrepare::METHOD,
        Capability::TypeHierarchy => request::TypeHierarchyPrepare::METHOD,
        Capability::WillRenameFiles => request::WillRenameFiles::METHOD,
        _ => return None,
    })
}

impl LanguageService for LspLanguageService {
    fn id(&self) -> SharedString {
        self.id.clone()
    }

    fn supports(&self, capability: Capability) -> bool {
        let server = self.server();
        server.with_capabilities(|caps| static_support(caps, capability))
            || (capability == Capability::TypeHierarchy && server.supports_type_hierarchy())
            || registration_method(capability).is_some_and(|method| server.has_registration(method))
    }

    fn open_document(&self, document: &DocumentSnapshot) -> Result<()> {
        lock(&self.documents).insert(
            document.id().clone(),
            OpenDocument {
                language: document.language().clone(),
                version: document.version(),
                text: document.text().clone(),
            },
        );
        self.server()
            .connection()
            .notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem::new(
                    document.id().uri().clone(),
                    lsp_language_id(document.language().as_str()).to_owned(),
                    document.version().get(),
                    document.text().to_string(),
                ),
            })?;
        self.pull_diagnostics(document.id());
        Ok(())
    }

    fn change_document(&self, document: &DocumentId, change: &DocumentChange) -> Result<()> {
        {
            let mut documents = lock(&self.documents);
            let Some(open) = documents.get_mut(document) else {
                bail!("{} is not open", document.uri().as_str());
            };
            if change.version() <= open.version {
                bail!(
                    "stale change: version {} is not after {}",
                    change.version().get(),
                    open.version.get()
                );
            }
            open.version = change.version();
            open.text = change.text().clone();
        }
        let content_changes = match self.sync_kind() {
            TextDocumentSyncKind::INCREMENTAL => change.edits().to_vec(),
            TextDocumentSyncKind::FULL => vec![lsp_types::TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: change.text().to_string(),
            }],
            _ => return Ok(()),
        };
        self.server().connection().notify::<DidChangeTextDocument>(
            DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier::new(
                    document.uri().clone(),
                    change.version().get(),
                ),
                content_changes,
            },
        )?;
        self.pull_diagnostics(document);
        Ok(())
    }

    fn save_document(&self, document: &DocumentId, text: Option<&str>) -> Result<()> {
        let Some(include_text) = self.save_includes_text() else {
            return Ok(());
        };
        self.server()
            .connection()
            .notify::<DidSaveTextDocument>(DidSaveTextDocumentParams {
                text_document: text_document(document),
                text: text.filter(|_| include_text).map(str::to_owned),
            })?;
        Ok(())
    }

    fn close_document(&self, document: &DocumentId) -> Result<()> {
        if lock(&self.documents).remove(document).is_none() {
            return Ok(());
        }
        if lock(&self.diagnostics.latest).remove(document).is_some() {
            self.broadcast(DocumentDiagnostics::new(document.clone(), None, Vec::new()));
        }
        self.server()
            .connection()
            .notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                text_document: text_document(document),
            })?;
        Ok(())
    }

    fn completion(
        &self,
        document: &DocumentId,
        position: Position,
        context: Option<CompletionContext>,
    ) -> LangFuture<Option<CompletionResponse>> {
        self.request_once::<request::Completion>(CompletionParams {
            text_document_position: position_params(document, position),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context,
        })
    }

    fn completion_trigger_characters(&self) -> Vec<String> {
        self.server().with_capabilities(|caps| {
            caps.completion_provider
                .as_ref()
                .and_then(|options| options.trigger_characters.clone())
                .unwrap_or_default()
        })
    }

    fn resolve_completion(&self, item: CompletionItem) -> LangFuture<CompletionItem> {
        self.request_once::<request::ResolveCompletionItem>(item)
    }

    fn hover(&self, document: &DocumentId, position: Position) -> LangFuture<Option<Hover>> {
        self.request::<request::HoverRequest>(HoverParams {
            text_document_position_params: position_params(document, position),
            work_done_progress_params: Default::default(),
        })
    }

    fn definition(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        self.request::<request::GotoDefinition>(goto_params(document, position))
    }

    fn declaration(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        self.request::<request::GotoDeclaration>(goto_params(document, position))
    }

    fn type_definition(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        self.request::<request::GotoTypeDefinition>(goto_params(document, position))
    }

    fn implementation(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        self.request::<request::GotoImplementation>(goto_params(document, position))
    }

    fn references(
        &self,
        document: &DocumentId,
        position: Position,
        include_declaration: bool,
    ) -> LangFuture<Vec<Location>> {
        let response = self.request::<request::References>(ReferenceParams {
            text_document_position: position_params(document, position),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: ReferenceContext {
                include_declaration,
            },
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn document_symbols(
        &self,
        document: &DocumentId,
    ) -> LangFuture<Option<DocumentSymbolResponse>> {
        self.request::<request::DocumentSymbolRequest>(DocumentSymbolParams {
            text_document: text_document(document),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
    }

    fn workspace_symbols(&self, query: &str) -> LangFuture<Option<WorkspaceSymbolResponse>> {
        self.request::<request::WorkspaceSymbolRequest>(WorkspaceSymbolParams {
            partial_result_params: Default::default(),
            work_done_progress_params: Default::default(),
            query: query.to_owned(),
        })
    }

    fn subscribe_diagnostics(&self) -> Option<DiagnosticsStream> {
        let (tx, rx) = mpsc::unbounded();
        for batch in lock(&self.diagnostics.latest).values() {
            let _ = tx.unbounded_send(batch.clone());
        }
        lock(&self.diagnostics.subscribers).push(tx);
        Some(rx.boxed())
    }

    fn code_actions(
        &self,
        document: &DocumentId,
        range: Range,
        context: CodeActionContext,
    ) -> LangFuture<Vec<CodeActionOrCommand>> {
        let response = self.request::<request::CodeActionRequest>(CodeActionParams {
            text_document: text_document(document),
            range,
            context,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn resolve_code_action(&self, action: CodeAction) -> LangFuture<CodeAction> {
        self.request::<request::CodeActionResolveRequest>(action)
    }

    fn execute_command(
        &self,
        params: ExecuteCommandParams,
    ) -> LangFuture<Option<serde_json::Value>> {
        self.request_once::<request::ExecuteCommand>(params)
    }

    fn formatting(
        &self,
        document: &DocumentId,
        options: FormattingOptions,
    ) -> LangFuture<Vec<TextEdit>> {
        let response = self.request::<request::Formatting>(DocumentFormattingParams {
            text_document: text_document(document),
            options,
            work_done_progress_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn range_formatting(
        &self,
        document: &DocumentId,
        range: Range,
        options: FormattingOptions,
    ) -> LangFuture<Vec<TextEdit>> {
        let response = self.request::<request::RangeFormatting>(DocumentRangeFormattingParams {
            text_document: text_document(document),
            range,
            options,
            work_done_progress_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn prepare_rename(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<PrepareRenameResponse>> {
        self.request::<request::PrepareRenameRequest>(position_params(document, position))
    }

    fn rename(
        &self,
        document: &DocumentId,
        position: Position,
        new_name: String,
    ) -> LangFuture<Option<WorkspaceEdit>> {
        self.request::<request::Rename>(RenameParams {
            text_document_position: position_params(document, position),
            new_name,
            work_done_progress_params: Default::default(),
        })
    }

    fn inlay_hints(&self, document: &DocumentId, range: Range) -> LangFuture<Vec<InlayHint>> {
        let response = self.request::<request::InlayHintRequest>(InlayHintParams {
            work_done_progress_params: Default::default(),
            text_document: text_document(document),
            range,
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn semantic_tokens_legend(&self) -> Option<SemanticTokensLegend> {
        self.server()
            .with_capabilities(|caps| semantic_tokens_options(caps).map(|o| o.legend.clone()))
    }

    fn semantic_tokens(
        &self,
        document: &DocumentId,
        range: Option<Range>,
    ) -> LangFuture<Option<SemanticTokens>> {
        match range.filter(|_| self.supports(Capability::SemanticTokensRange)) {
            Some(range) => {
                let response = self.request::<request::SemanticTokensRangeRequest>(
                    SemanticTokensRangeParams {
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                        text_document: text_document(document),
                        range,
                    },
                );
                Box::pin(async move {
                    Ok(response.await?.map(|result| match result {
                        SemanticTokensRangeResult::Tokens(tokens) => tokens,
                        SemanticTokensRangeResult::Partial(partial) => SemanticTokens {
                            result_id: None,
                            data: partial.data,
                        },
                    }))
                })
            }
            None => {
                let response =
                    self.request::<request::SemanticTokensFullRequest>(SemanticTokensParams {
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                        text_document: text_document(document),
                    });
                Box::pin(async move {
                    Ok(response.await?.map(|result| match result {
                        SemanticTokensResult::Tokens(tokens) => tokens,
                        SemanticTokensResult::Partial(partial) => SemanticTokens {
                            result_id: None,
                            data: partial.data,
                        },
                    }))
                })
            }
        }
    }
    fn document_highlight(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Vec<DocumentHighlight>> {
        let response = self.request::<request::DocumentHighlightRequest>(DocumentHighlightParams {
            text_document_position_params: position_params(document, position),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn signature_help(
        &self,
        document: &DocumentId,
        position: Position,
        context: Option<SignatureHelpContext>,
    ) -> LangFuture<Option<SignatureHelp>> {
        self.request::<request::SignatureHelpRequest>(SignatureHelpParams {
            context,
            text_document_position_params: position_params(document, position),
            work_done_progress_params: Default::default(),
        })
    }

    fn signature_help_trigger_characters(&self) -> Vec<String> {
        self.server().with_capabilities(|caps| {
            caps.signature_help_provider
                .as_ref()
                .map(|options| {
                    let mut characters = options.trigger_characters.clone().unwrap_or_default();
                    characters.extend(options.retrigger_characters.clone().unwrap_or_default());
                    characters
                })
                .unwrap_or_default()
        })
    }

    fn prepare_call_hierarchy(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Vec<CallHierarchyItem>> {
        let response = self.request::<request::CallHierarchyPrepare>(CallHierarchyPrepareParams {
            text_document_position_params: position_params(document, position),
            work_done_progress_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn incoming_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyIncomingCall>> {
        let response =
            self.request::<request::CallHierarchyIncomingCalls>(CallHierarchyIncomingCallsParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn outgoing_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyOutgoingCall>> {
        let response =
            self.request::<request::CallHierarchyOutgoingCalls>(CallHierarchyOutgoingCallsParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn prepare_type_hierarchy(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Vec<TypeHierarchyItem>> {
        let response = self.request::<request::TypeHierarchyPrepare>(TypeHierarchyPrepareParams {
            text_document_position_params: position_params(document, position),
            work_done_progress_params: Default::default(),
        });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn supertypes(&self, item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        let response =
            self.request::<request::TypeHierarchySupertypes>(TypeHierarchySupertypesParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn subtypes(&self, item: TypeHierarchyItem) -> LangFuture<Vec<TypeHierarchyItem>> {
        let response =
            self.request::<request::TypeHierarchySubtypes>(TypeHierarchySubtypesParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Box::pin(async move { Ok(response.await?.unwrap_or_default()) })
    }

    fn will_rename_files(&self, files: Vec<FileRename>) -> LangFuture<Option<WorkspaceEdit>> {
        self.request::<request::WillRenameFiles>(RenameFilesParams { files })
    }
}

fn goto_params(document: &DocumentId, position: Position) -> GotoDefinitionParams {
    GotoDefinitionParams {
        text_document_position_params: position_params(document, position),
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    }
}
