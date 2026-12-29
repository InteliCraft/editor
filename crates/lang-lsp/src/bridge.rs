//! Editor bridge: gpui-base provider traits on top of any
//! [`LanguageService`].
//!
//! gpui-base's `EditorState` consumes LSP through the providers stored in
//! [`Lsp`](gpui_kit::base::input::Lsp): `CompletionProvider`,
//! `HoverProvider`, `DefinitionProvider`, `CodeActionProvider`,
//! `DocumentRangeSemanticTokensProvider`, `InlayHintProvider` (and
//! `DocumentColorProvider`, which `LanguageService` does not model). The
//! adapters here translate between editor byte offsets and LSP positions and
//! keep the service's copy of the document in sync. [`attach_to_editor`]
//! installs them and forwards diagnostics into the editor's `DiagnosticSet`.
//!
//! # Positions
//!
//! [`LanguageService`] positions are LSP positions in UTF-16 code units.
//! gpui-base's `RopeExt::offset_to_position` counts characters instead, so
//! the bridge converts explicitly in both directions with
//! [`offset_to_lsp_position`] and [`lsp_position_to_offset`].
//!
//! # Sync
//!
//! The editor calls providers during the same update that changed the text,
//! before subscribers see `InputEditsEvent`. Each provider therefore first
//! makes sure the service has the rope it was given (sending the full text
//! if it differs); the edits subscriber then skips batches the service
//! already has. Normal typing is sent as incremental edits.

use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use anyhow::Result;
use futures::StreamExt as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, SharedString, Subscription, Task, Window,
    base::input::{
        CodeActionProvider, CompletionProvider, DefinitionProvider, Diagnostic, DiagnosticSeverity,
        DocumentRangeSemanticTokensProvider, EditorState, HoverProvider, InlayHintProvider,
        InputEditsEvent, Rope, RopeExt as _,
    },
};
use lang_api::{
    Capability, DocumentChange, DocumentDiagnostics, DocumentId, DocumentSnapshot, DocumentVersion,
    LanguageId, LanguageService,
};
use lsp_types::{
    CodeAction, CodeActionContext, CodeActionOrCommand, CodeActionTriggerKind, CompletionContext,
    CompletionResponse, CompletionTriggerKind, DocumentChangeOperation, DocumentChanges,
    ExecuteCommandParams, GotoDefinitionResponse, InlayHint, LocationLink, NumberOrString, OneOf,
    Position, SemanticTokens, SemanticTokensLegend, TextDocumentContentChangeEvent, TextEdit, Uri,
    WorkspaceEdit,
};

/// The LSP (UTF-16) position of a byte offset.
pub fn offset_to_lsp_position(text: &Rope, offset: usize) -> Position {
    let offset = offset.min(text.len());
    let point = text.offset_to_point(offset);
    let line = text.slice_line(point.row);
    let column = point.column.min(line.len());
    Position::new(point.row as u32, line.byte_to_utf16_idx(column) as u32)
}

/// The byte offset of an LSP (UTF-16) position, clamped to the text.
pub fn lsp_position_to_offset(text: &Rope, position: Position) -> usize {
    let row = position.line as usize;
    if row >= text.lines_len() {
        return text.len();
    }
    let line = text.slice_line(row);
    let units = (position.character as usize).min(line.len_utf16());
    text.line_start_offset(row) + line.utf16_to_byte_idx(units)
}

/// An LSP range converted to gpui-base's character-column positions.
fn to_editor_range(text: &Rope, range: lsp_types::Range) -> lsp_types::Range {
    lsp_types::Range::new(
        text.offset_to_position(lsp_position_to_offset(text, range.start)),
        text.offset_to_position(lsp_position_to_offset(text, range.end)),
    )
}

/// A gpui-base character-column range converted to an LSP range.
fn to_lsp_range(text: &Rope, range: &Range<Position>) -> lsp_types::Range {
    lsp_types::Range::new(
        offset_to_lsp_position(text, text.position_to_offset(&range.start)),
        offset_to_lsp_position(text, text.position_to_offset(&range.end)),
    )
}

/// The service's view of one editor document.
struct DocumentSync {
    service: Arc<dyn LanguageService>,
    document: DocumentId,
    synced: Rope,
    version: DocumentVersion,
}

impl DocumentSync {
    /// Make sure the service has `text`, sending it whole if it differs.
    fn ensure_synced(&mut self, text: &Rope) {
        if self.synced != *text {
            self.send(Vec::new(), text);
        }
    }

    fn send(&mut self, edits: Vec<TextDocumentContentChangeEvent>, text: &Rope) {
        self.version = self.version.next();
        let full = text.to_string();
        let change = if edits.is_empty() {
            DocumentChange::full(self.version, full)
        } else {
            DocumentChange::new(self.version, edits, full)
        };
        if let Err(error) = self.service.change_document(&self.document, &change) {
            log::warn!(
                "didChange for {} failed: {error:#}",
                self.document.uri().as_str()
            );
        }
        self.synced = text.clone();
    }

    /// Sends the edits of `event`, given the editor's text now, `current`.
    ///
    /// Events arrive after the update that made them, so the editor may
    /// have moved on, and a request may already have synced its newer text
    /// ([`ensure_synced`](Self::ensure_synced)). Sending such a stale event
    /// would take the server back to an older version and make it cancel
    /// the requests sent since (rust-analyzer answers ContentModified), so
    /// only the current text goes out.
    fn on_edits(&mut self, event: &InputEditsEvent, current: &Rope) {
        let Some((_, last)) = event.edits().last() else {
            return;
        };
        if *current == self.synced {
            return;
        }
        if last != current {
            self.send(Vec::new(), current);
            return;
        }
        let mut before = self.synced.clone();
        let mut changes = Vec::with_capacity(event.edits().len());
        for (edit, after) in event.edits() {
            let consistent = edit.old_end_byte <= before.len()
                && before.len() - (edit.old_end_byte - edit.start_byte)
                    + (edit.new_end_byte - edit.start_byte)
                    == after.len();
            if !consistent {
                // An edit we never saw: fall back to the full text.
                self.send(Vec::new(), last);
                return;
            }
            changes.push(TextDocumentContentChangeEvent {
                range: Some(lsp_types::Range::new(
                    offset_to_lsp_position(&before, edit.start_byte),
                    offset_to_lsp_position(&before, edit.old_end_byte),
                )),
                range_length: None,
                text: after.slice(edit.start_byte..edit.new_end_byte).to_string(),
            });
            before = after.clone();
        }
        self.send(changes, last);
    }
}

type SharedSync = Rc<RefCell<DocumentSync>>;

/// Keeps an editor connected to a language service. The last view to
/// disconnect closes the document. Providers stay until replaced.
pub struct EditorLspAttachment {
    sync: SharedSync,
    // Unlike the sync itself, only live attachments hold this token.
    views: Rc<()>,
    _edits: Subscription,
    _diagnostics: Option<Task<()>>,
}

impl EditorLspAttachment {
    /// Connects another view of the same text without opening a second
    /// document or starting a separate version counter.
    pub fn attach_view(&self, state: &Entity<EditorState>, cx: &mut App) -> Self {
        connect_view(state, self.sync.clone(), self.views.clone(), cx)
    }

    pub fn document(&self) -> DocumentId {
        self.sync.borrow().document.clone()
    }

    /// The version last sent to the service.
    pub fn version(&self) -> DocumentVersion {
        self.sync.borrow().version
    }

    /// The service the document is attached to.
    pub fn service(&self) -> Arc<dyn LanguageService> {
        self.sync.borrow().service.clone()
    }

    /// Tell the service the document was saved.
    pub fn did_save(&self, text: Option<&str>) -> Result<()> {
        let sync = self.sync.borrow();
        sync.service.save_document(&sync.document, text)
    }

    /// Makes sure the service has `text`, for a request issued next: the
    /// editor may have changed in the same update.
    pub fn sync_text(&self, text: &Rope) {
        self.sync.borrow_mut().ensure_synced(text);
    }
}

impl Drop for EditorLspAttachment {
    fn drop(&mut self) {
        if Rc::strong_count(&self.views) > 1 {
            return;
        }
        let sync = self.sync.borrow();
        if let Err(error) = sync.service.close_document(&sync.document) {
            log::debug!("didClose failed: {error:#}");
        }
    }
}

impl std::fmt::Debug for EditorLspAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorLspAttachment")
            .field("document", &self.document())
            .finish_non_exhaustive()
    }
}

/// Open the editor's text as `document` in `service`, install the providers
/// the service supports, keep the service in sync with edits, and forward
/// its diagnostics into the editor. Keep the returned attachment alive for as
/// long as the editor shows the document.
pub fn attach_to_editor(
    state: &Entity<EditorState>,
    service: Arc<dyn LanguageService>,
    document: DocumentId,
    language: LanguageId,
    cx: &mut App,
) -> Result<EditorLspAttachment> {
    let text = state.read(cx).text().clone();
    service.open_document(&DocumentSnapshot::new(
        document.clone(),
        language,
        DocumentVersion::INITIAL,
        text.to_string(),
    ))?;
    let sync: SharedSync = Rc::new(RefCell::new(DocumentSync {
        service,
        document,
        synced: text,
        version: DocumentVersion::INITIAL,
    }));

    Ok(connect_view(state, sync, Rc::new(()), cx))
}

fn connect_view(
    state: &Entity<EditorState>,
    sync: SharedSync,
    views: Rc<()>,
    cx: &mut App,
) -> EditorLspAttachment {
    let service = sync.borrow().service.clone();
    let document = sync.borrow().document.clone();
    let adapter = Adapter {
        service: service.clone(),
        document: document.clone(),
        sync: sync.clone(),
    };
    state.update(cx, |editor, cx| {
        install_providers(editor, &adapter);
        // The text may have rendered before the server finished starting.
        // Schedule the initial inlays and semantic tokens even without an edit.
        editor.refresh(cx);
    });

    let edits_sync = sync.clone();
    let edits = cx.subscribe(state, move |state, event: &InputEditsEvent, cx| {
        let current = state.read(cx).text().clone();
        edits_sync.borrow_mut().on_edits(event, &current);
    });

    let diagnostics = service.subscribe_diagnostics().map(|mut stream| {
        let editor = state.downgrade();
        let sync = sync.clone();
        cx.spawn(async move |cx| {
            while let Some(batch) = stream.next().await {
                if batch.document() != &document {
                    continue;
                }
                let current = sync.borrow().version;
                if batch.version().is_some_and(|version| version < current) {
                    continue; // computed for text the editor no longer has
                }
                let applied = editor.update(cx, |editor, cx| {
                    set_editor_diagnostics(editor, &batch);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        })
    });

    EditorLspAttachment {
        sync,
        views,
        _edits: edits,
        _diagnostics: diagnostics,
    }
}

fn install_providers(editor: &mut EditorState, adapter: &Adapter) {
    let service = &adapter.service;
    let lsp = editor.lsp_mut();
    if service.supports(Capability::Completion) {
        lsp.completion_provider = Some(Rc::new(LspCompletionProvider {
            adapter: adapter.clone(),
            trigger_characters: service.completion_trigger_characters(),
        }));
    }
    if service.supports(Capability::Hover) {
        lsp.hover_provider = Some(Rc::new(adapter.clone()));
    }
    if service.supports(Capability::Definition) {
        lsp.definition_provider = Some(Rc::new(adapter.clone()));
    }
    if service.supports(Capability::CodeActions) {
        let id = service.id();
        lsp.code_action_providers
            .retain(|provider| provider.id() != id);
        lsp.code_action_providers.push(Rc::new(adapter.clone()));
    }
    if service.supports(Capability::InlayHints) {
        lsp.inlay_hint_provider = Some(Rc::new(adapter.clone()));
    }
    if service.supports(Capability::SemanticTokens)
        && let Some(legend) = service.semantic_tokens_legend()
    {
        lsp.semantic_tokens_provider = Some(Rc::new(LspSemanticTokensProvider {
            adapter: adapter.clone(),
            encoding: ModifierEncoding::new(&legend),
        }));
    }
}

/// Replace the editor's diagnostics with `batch`.
fn set_editor_diagnostics(editor: &mut EditorState, batch: &DocumentDiagnostics) {
    let text = editor.text().clone();
    let Some(set) = editor.diagnostics_mut() else {
        return;
    };
    set.reset(&text);
    set.extend(batch.diagnostics().iter().map(|diagnostic| {
        let mut diagnostic = diagnostic.clone();
        diagnostic.range = to_editor_range(&text, diagnostic.range);
        Diagnostic::from(diagnostic)
    }));
}

/// gpui-base's diagnostic back to LSP, for the code action context.
fn to_lsp_diagnostic(text: &Rope, diagnostic: &Diagnostic) -> lsp_types::Diagnostic {
    lsp_types::Diagnostic {
        range: to_lsp_range(text, &diagnostic.range),
        severity: Some(match diagnostic.severity {
            DiagnosticSeverity::Error => lsp_types::DiagnosticSeverity::ERROR,
            DiagnosticSeverity::Warning => lsp_types::DiagnosticSeverity::WARNING,
            DiagnosticSeverity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
            DiagnosticSeverity::Hint => lsp_types::DiagnosticSeverity::HINT,
        }),
        code: diagnostic
            .code
            .as_ref()
            .map(|code| NumberOrString::String(code.to_string())),
        code_description: diagnostic.code_description.clone(),
        source: diagnostic.source.as_ref().map(|source| source.to_string()),
        message: diagnostic.message.to_string(),
        related_information: diagnostic.related_information.clone(),
        tags: diagnostic.tags.clone(),
        data: diagnostic.data.clone(),
    }
}

/// Applies a workspace edit across files as one undoable command, named by
/// its label. The editor installs it; without one, code actions apply the
/// edits of their own document only.
#[derive(Clone)]
pub struct WorkspaceEditHost(pub ApplyWorkspaceEdit);

/// Applies a workspace edit under an undo label.
pub type ApplyWorkspaceEdit =
    Rc<dyn Fn(WorkspaceEdit, SharedString, &mut Window, &mut App) -> Task<Result<()>>>;

impl gpui_kit::Global for WorkspaceEditHost {}

/// Whether `edit` changes anything besides the text of `uri`.
pub fn touches_other_documents(edit: &WorkspaceEdit, uri: &Uri) -> bool {
    if edit
        .changes
        .as_ref()
        .is_some_and(|changes| changes.keys().any(|key| key != uri))
    {
        return true;
    }
    match &edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => {
            edits.iter().any(|edit| &edit.text_document.uri != uri)
        }
        Some(DocumentChanges::Operations(operations)) => {
            operations.iter().any(|operation| match operation {
                DocumentChangeOperation::Edit(edit) => &edit.text_document.uri != uri,
                DocumentChangeOperation::Op(_) => true,
            })
        }
        None => false,
    }
}

/// The text edits of `edit` that target `uri`, in LSP order.
pub fn text_edits_for_document(edit: &WorkspaceEdit, uri: &Uri) -> Vec<TextEdit> {
    let mut edits = Vec::new();
    if let Some(changes) = edit.changes.as_ref().and_then(|changes| changes.get(uri)) {
        edits.extend(changes.iter().cloned());
    }
    let document_edits = match &edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => edits.iter().collect::<Vec<_>>(),
        Some(DocumentChanges::Operations(operations)) => operations
            .iter()
            .filter_map(|operation| match operation {
                DocumentChangeOperation::Edit(edit) => Some(edit),
                DocumentChangeOperation::Op(_) => None,
            })
            .collect(),
        None => Vec::new(),
    };
    for document_edit in document_edits {
        if &document_edit.text_document.uri == uri {
            edits.extend(document_edit.edits.iter().map(|edit| match edit {
                OneOf::Left(edit) => edit.clone(),
                OneOf::Right(annotated) => annotated.text_edit.clone(),
            }));
        }
    }
    edits
}

/// Apply LSP text edits (ranges relative to the current text, UTF-16
/// columns) to the editor as one change set.
pub fn apply_text_edits(
    editor: &mut EditorState,
    edits: Vec<TextEdit>,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let text = editor.text().clone();
    let mut edits: Vec<TextEdit> = edits
        .into_iter()
        .map(|edit| TextEdit::new(to_editor_range(&text, edit.range), edit.new_text))
        .collect();
    // `apply_lsp_edits` applies in order against the live text, so go from
    // the end; equal starts keep their LSP order by reversing a stable sort.
    edits.sort_by_key(|edit| (edit.range.start.line, edit.range.start.character));
    edits.reverse();
    editor.apply_lsp_edits(&edits, window, cx);
}

#[derive(Clone)]
struct Adapter {
    service: Arc<dyn LanguageService>,
    document: DocumentId,
    sync: SharedSync,
}

impl Adapter {
    fn position(&self, text: &Rope, offset: usize) -> Position {
        self.sync.borrow_mut().ensure_synced(text);
        offset_to_lsp_position(text, offset)
    }

    fn range(&self, text: &Rope, range: &Range<usize>) -> lsp_types::Range {
        self.sync.borrow_mut().ensure_synced(text);
        lsp_types::Range::new(
            offset_to_lsp_position(text, range.start),
            offset_to_lsp_position(text, range.end),
        )
    }
}

struct LspCompletionProvider {
    adapter: Adapter,
    trigger_characters: Vec<String>,
}

impl CompletionProvider for LspCompletionProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        mut trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let position = self.adapter.position(text, offset);
        // GPUI passes the entire accumulated query (e.g. "profile." or
        // "profile.na"). LSP only allows an advertised trigger character.
        if trigger.trigger_kind == CompletionTriggerKind::TRIGGER_CHARACTER {
            trigger.trigger_character = trigger.trigger_character.as_deref().and_then(|query| {
                self.trigger_characters
                    .iter()
                    .find(|character| !character.is_empty() && query.ends_with(character.as_str()))
                    .cloned()
            });
            if trigger.trigger_character.is_none() {
                trigger.trigger_kind = CompletionTriggerKind::INVOKED;
            }
        }
        let request =
            self.adapter
                .service
                .completion(&self.adapter.document, position, Some(trigger));
        cx.background_spawn(async move {
            Ok(request
                .await?
                .unwrap_or(CompletionResponse::Array(Vec::new())))
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
            || self
                .trigger_characters
                .iter()
                .any(|trigger| !trigger.is_empty() && new_text.ends_with(trigger.as_str()))
    }
}

impl HoverProvider for Adapter {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<lsp_types::Hover>>> {
        let position = self.position(text, offset);
        let request = self.service.hover(&self.document, position);
        let text = text.clone();
        cx.background_spawn(async move {
            Ok(request.await?.map(|mut hover| {
                hover.range = hover.range.map(|range| to_editor_range(&text, range));
                hover
            }))
        })
    }
}

impl DefinitionProvider for Adapter {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        let position = self.position(text, offset);
        let request = self.service.definition(&self.document, position);
        let text = text.clone();
        let uri = self.document.uri().clone();
        cx.background_spawn(async move {
            let links = definition_links(request.await?);
            // Ranges in this document are jumped to by the editor itself.
            Ok(links
                .into_iter()
                .map(|mut link| {
                    if link.target_uri == uri {
                        link.target_range = to_editor_range(&text, link.target_range);
                        link.target_selection_range =
                            to_editor_range(&text, link.target_selection_range);
                    }
                    link.origin_selection_range = link
                        .origin_selection_range
                        .map(|range| to_editor_range(&text, range));
                    link
                })
                .collect())
        })
    }
}

/// Normalise a definition response to links.
pub fn definition_links(response: Option<GotoDefinitionResponse>) -> Vec<LocationLink> {
    let location_link = |location: lsp_types::Location| LocationLink {
        origin_selection_range: None,
        target_uri: location.uri,
        target_range: location.range,
        target_selection_range: location.range,
    };
    match response {
        None => Vec::new(),
        Some(GotoDefinitionResponse::Scalar(location)) => vec![location_link(location)],
        Some(GotoDefinitionResponse::Array(locations)) => {
            locations.into_iter().map(location_link).collect()
        }
        Some(GotoDefinitionResponse::Link(links)) => links,
    }
}

impl CodeActionProvider for Adapter {
    fn id(&self) -> SharedString {
        self.service.id()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let editor = state.read(cx);
        let text = editor.text().clone();
        let diagnostics = editor
            .diagnostics()
            .map(|set| {
                set.range(range.clone())
                    .map(|entry| to_lsp_diagnostic(&text, &entry.diagnostic))
                    .collect()
            })
            .unwrap_or_default();
        let lsp_range = self.range(&text, &range);
        let request = self.service.code_actions(
            &self.document,
            lsp_range,
            CodeActionContext {
                diagnostics,
                only: None,
                trigger_kind: Some(CodeActionTriggerKind::INVOKED),
            },
        );
        cx.background_spawn(async move {
            Ok(request
                .await?
                .into_iter()
                .filter_map(|item| match item {
                    CodeActionOrCommand::CodeAction(action) => {
                        action.disabled.is_none().then_some(action)
                    }
                    CodeActionOrCommand::Command(command) => Some(CodeAction {
                        title: command.title.clone(),
                        command: Some(command),
                        ..Default::default()
                    }),
                })
                .collect())
        })
    }

    fn perform_code_action(
        &self,
        state: Entity<EditorState>,
        action: CodeAction,
        _push_to_history: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let service = self.service.clone();
        let uri = self.document.uri().clone();
        let editor = state.downgrade();
        let resolve = action.edit.is_none() && service.supports(Capability::CodeActionResolve);
        window.spawn(cx, async move |cx| {
            let action = if resolve {
                cx.background_spawn(service.resolve_code_action(action))
                    .await?
            } else {
                action
            };
            if let Some(edit) = action.edit.clone() {
                let host = cx.update(|_, cx| cx.try_global::<WorkspaceEditHost>().cloned())?;
                // An edit of this document alone stays on its own editor.
                let host = host.filter(|_| touches_other_documents(&edit, &uri));
                match host {
                    // The host edits every file and keeps one undo group.
                    Some(host) => {
                        let title: SharedString = action.title.clone().into();
                        cx.update(|window, cx| (host.0)(edit, title, window, cx))?
                            .await?;
                    }
                    None => {
                        let edits = text_edits_for_document(&edit, &uri);
                        if !edits.is_empty() {
                            cx.update(|window, cx| {
                                editor.update(cx, |editor, cx| {
                                    apply_text_edits(editor, edits, window, cx)
                                })
                            })??;
                        }
                    }
                }
            }
            if let Some(command) = action.command {
                cx.background_spawn(service.execute_command(ExecuteCommandParams {
                    command: command.command,
                    arguments: command.arguments.unwrap_or_default(),
                    work_done_progress_params: Default::default(),
                }))
                .await?;
            }
            Ok(())
        })
    }
}

impl InlayHintProvider for Adapter {
    fn inlay_hints(
        &self,
        text: &Rope,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<InlayHint>>> {
        let lsp_range = self.range(text, &range);
        let request = self.service.inlay_hints(&self.document, lsp_range);
        let text = text.clone();
        cx.background_spawn(async move {
            Ok(request
                .await?
                .into_iter()
                .map(|mut hint| {
                    hint.position =
                        text.offset_to_position(lsp_position_to_offset(&text, hint.position));
                    hint
                })
                .collect())
        })
    }
}

/// Prefix of the token names the semantic tokens provider hands the editor.
///
/// The engine resolves a token by its legend name alone and drops the
/// modifiers, so the provider folds the modifiers into the name:
/// `lsp:function+declaration`. See [`semantic_token_name`].
pub const SEMANTIC_TOKEN_PREFIX: &str = "lsp:";

/// The token modifiers the provider keeps in token names: those that change
/// how IntelliJ colors a token (a declaration, a static member, a constant,
/// a reassigned variable, a doc comment, a library symbol). Other modifiers
/// are dropped, so the expanded legend stays small.
pub const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "definition",
    "static",
    "readonly",
    "global",
    "mutable",
    "documentation",
    "defaultLibrary",
];

/// The name the editor sees for a semantic token: `lsp:` followed by the
/// type and each modifier after a `+`, as in `lsp:method+static`.
pub fn semantic_token_name(token_type: &str, modifiers: &[&str]) -> String {
    let mut name = format!("{SEMANTIC_TOKEN_PREFIX}{token_type}");
    for modifier in modifiers {
        name.push('+');
        name.push_str(modifier);
    }
    name
}

/// Splits a name made by [`semantic_token_name`] into the token type and its
/// modifiers. `None` for any other highlight name.
pub fn parse_semantic_token_name(name: &str) -> Option<(&str, Vec<&str>)> {
    let mut parts = name.strip_prefix(SEMANTIC_TOKEN_PREFIX)?.split('+');
    let token_type = parts.next().filter(|token_type| !token_type.is_empty())?;
    Some((token_type, parts.collect()))
}

/// The server's legend expanded so that each legend entry names a token type
/// together with a set of [`SEMANTIC_TOKEN_MODIFIERS`]: entry
/// `type * combinations + mask` is the type with the modifiers in `mask`.
#[derive(Clone, Debug)]
struct ModifierEncoding {
    legend: SemanticTokensLegend,
    /// For each kept modifier, its bit in the server's modifier bitset.
    server_bits: Vec<u32>,
}

impl ModifierEncoding {
    fn new(server: &SemanticTokensLegend) -> Self {
        let kept: Vec<(u32, &str)> = SEMANTIC_TOKEN_MODIFIERS
            .iter()
            .filter_map(|&modifier| {
                let bit = server
                    .token_modifiers
                    .iter()
                    .position(|candidate| candidate.as_str() == modifier)?;
                Some((bit as u32, modifier))
            })
            .collect();
        let combinations = 1usize << kept.len();
        let mut token_types = Vec::with_capacity(server.token_types.len() * combinations);
        for token_type in &server.token_types {
            for mask in 0..combinations {
                let modifiers: Vec<&str> = kept
                    .iter()
                    .enumerate()
                    .filter(|(ix, _)| mask & (1 << ix) != 0)
                    .map(|(_, (_, modifier))| *modifier)
                    .collect();
                token_types.push(semantic_token_name(token_type.as_str(), &modifiers).into());
            }
        }
        Self {
            legend: SemanticTokensLegend {
                token_types,
                token_modifiers: server.token_modifiers.clone(),
            },
            server_bits: kept.into_iter().map(|(bit, _)| bit).collect(),
        }
    }

    /// Rewrites each token's type to its entry in the expanded legend.
    fn encode(&self, mut tokens: SemanticTokens) -> SemanticTokens {
        let combinations = 1u32 << self.server_bits.len();
        for token in &mut tokens.data {
            let mask = self
                .server_bits
                .iter()
                .enumerate()
                .filter(|(_, bit)| {
                    **bit < u32::BITS && token.token_modifiers_bitset & (1 << **bit) != 0
                })
                .fold(0, |mask, (ix, _)| mask | (1 << ix));
            token.token_type = token.token_type.saturating_mul(combinations) + mask;
        }
        tokens
    }
}

struct LspSemanticTokensProvider {
    adapter: Adapter,
    encoding: ModifierEncoding,
}

impl DocumentRangeSemanticTokensProvider for LspSemanticTokensProvider {
    fn legend(&self) -> SemanticTokensLegend {
        self.encoding.legend.clone()
    }

    fn semantic_tokens(
        &self,
        text: &Rope,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<SemanticTokens>> {
        let lsp_range = self.adapter.range(text, &range);
        let request = self
            .adapter
            .service
            .semantic_tokens(&self.adapter.document, Some(lsp_range));
        let encoding = self.encoding.clone();
        cx.background_spawn(async move { Ok(encoding.encode(request.await?.unwrap_or_default())) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions() {
        let text = Rope::from("a🦀b\nünï\n");
        // 'b' is after a 4-byte crab, which is two UTF-16 units.
        assert_eq!(offset_to_lsp_position(&text, 5), Position::new(0, 3));
        assert_eq!(lsp_position_to_offset(&text, Position::new(0, 3)), 5);
        assert_eq!(offset_to_lsp_position(&text, 9), Position::new(1, 1));
        assert_eq!(lsp_position_to_offset(&text, Position::new(1, 99)), 12);
        assert_eq!(
            lsp_position_to_offset(&text, Position::new(9, 0)),
            text.len()
        );
        // The editor's own positions count characters.
        assert_eq!(
            to_editor_range(
                &text,
                lsp_types::Range::new(Position::new(0, 3), Position::new(0, 4))
            ),
            lsp_types::Range::new(Position::new(0, 2), Position::new(0, 3))
        );
    }

    #[test]
    fn semantic_token_names_carry_the_modifiers() {
        use lsp_types::{SemanticToken, SemanticTokenModifier, SemanticTokenType};
        let server = SemanticTokensLegend {
            token_types: vec![SemanticTokenType::VARIABLE, SemanticTokenType::FUNCTION],
            token_modifiers: vec![
                SemanticTokenModifier::new("async"),
                SemanticTokenModifier::STATIC,
                SemanticTokenModifier::DECLARATION,
            ],
        };
        let encoding = ModifierEncoding::new(&server);
        // `static` and `declaration` are kept: four combinations per type.
        assert_eq!(encoding.legend.token_types.len(), 8);
        let token = |token_type, token_modifiers_bitset| SemanticToken {
            delta_line: 0,
            delta_start: 0,
            length: 1,
            token_type,
            token_modifiers_bitset,
        };
        let encoded = encoding.encode(SemanticTokens {
            result_id: None,
            // A function declaration that is also `async`, then a plain variable.
            data: vec![token(1, 0b101), token(0, 0)],
        });
        let names: Vec<&str> = encoded
            .data
            .iter()
            .map(|token| encoding.legend.token_types[token.token_type as usize].as_str())
            .collect();
        assert_eq!(names, ["lsp:function+declaration", "lsp:variable"]);
        assert_eq!(
            parse_semantic_token_name("lsp:method+static+declaration"),
            Some(("method", vec!["static", "declaration"]))
        );
        assert_eq!(parse_semantic_token_name("function"), None);
    }

    #[test]
    fn collects_edits_for_one_document() {
        use std::{collections::HashMap, str::FromStr};
        let a = Uri::from_str("file:///a.rs").unwrap();
        let b = Uri::from_str("file:///b.rs").unwrap();
        let edit = |text: &str| TextEdit::new(lsp_types::Range::default(), text.into());
        let workspace = WorkspaceEdit {
            changes: Some(HashMap::from([
                (a.clone(), vec![edit("1")]),
                (b, vec![edit("x")]),
            ])),
            document_changes: Some(DocumentChanges::Edits(vec![lsp_types::TextDocumentEdit {
                text_document: lsp_types::OptionalVersionedTextDocumentIdentifier {
                    uri: a.clone(),
                    version: None,
                },
                edits: vec![OneOf::Left(edit("2"))],
            }])),
            change_annotations: None,
        };
        let texts: Vec<_> = text_edits_for_document(&workspace, &a)
            .into_iter()
            .map(|edit| edit.new_text)
            .collect();
        assert_eq!(texts, ["1", "2"]);
    }
}
