//! Usages of the symbol at the caret: what Find Usages (Alt+F7) and Show
//! Usages (Ctrl+Alt+F7) search for, and the usage highlights in the editor.
//!
//! The editor cannot show the Find tool window or the usages popup, so the
//! `find` crate installs a [`UsagesHost`] that receives a [`UsageQuery`].
//!
//! Highlights, as IntelliJ draws them:
//! - the identifier under the caret and its other occurrences in the file,
//!   once the caret rests (`IdentifierHighlighterPass`), in
//!   `IDENTIFIER_UNDER_CARET_ATTRIBUTES` and
//!   `WRITE_IDENTIFIER_UNDER_CARET_ATTRIBUTES`;
//! - Highlight Usages in File (Ctrl+Shift+F7, `HighlightUsagesHandler`):
//!   persistent highlights in `SEARCH_RESULT_ATTRIBUTES` and
//!   `WRITE_SEARCH_RESULT_ATTRIBUTES` until Escape, toggled by the action.
//!
//! Both put marks on the error stripe in the attributes' stripe color.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::base::input::{
    EditorState, OverviewRulerDecoration, OverviewRulerDecorationCollection, Rope, RopeExt as _,
    TextDecoration, TextDecorationCollection,
};
use gpui_kit::{
    App, Context, Entity, Global, Pixels, Point, SharedString, Task, WeakEntity, Window,
};
use lang_api::{Capability, DocumentId, SharedLanguageService};
use lang_lsp::bridge::{lsp_position_to_offset, offset_to_lsp_position};
use lsp_types::{DocumentHighlight, DocumentHighlightKind, Position};

use ij_theme::ActiveIjTheme as _;

use crate::FileEditor;
use crate::style::EditorLook;

/// Where the usages of a symbol are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UsagesMode {
    /// Find Usages: a new tab in the Find tool window.
    FindWindow,
    /// Show Usages: the usages popup at the caret.
    Popup,
    /// Restrict results to references in the active file.
    CurrentFile,
    /// Ask for scope and whether to include declarations.
    ChooseScope,
}

/// The symbol whose usages to find: the service and document to ask, the
/// caret position, and what the results are titled with.
#[derive(Clone)]
pub struct UsageQuery {
    service: SharedLanguageService,
    document: DocumentId,
    path: PathBuf,
    position: Position,
    symbol: SharedString,
    editor: WeakEntity<FileEditor>,
    anchor: Option<Point<Pixels>>,
    file_only: bool,
    include_declaration: bool,
}

impl UsageQuery {
    /// A query for the symbol at `position` of `document`.
    pub fn new(
        service: SharedLanguageService,
        document: DocumentId,
        path: PathBuf,
        position: Position,
        symbol: impl Into<SharedString>,
    ) -> Self {
        Self {
            service,
            document,
            path,
            position,
            symbol: symbol.into(),
            editor: WeakEntity::new_invalid(),
            anchor: None,
            file_only: false,
            include_declaration: false,
        }
    }

    /// Choose the search scope for this query and subsequent reruns.
    pub fn with_scope(mut self, file_only: bool, include_declaration: bool) -> Self {
        self.file_only = file_only;
        self.include_declaration = include_declaration;
        self
    }

    /// Whether to restrict results to this document.
    pub fn file_only(&self) -> bool {
        self.file_only
    }

    /// Whether to request declaration locations as well as references.
    pub fn include_declaration(&self) -> bool {
        self.include_declaration
    }

    /// The service that answers `references`.
    pub fn service(&self) -> &SharedLanguageService {
        &self.service
    }

    /// The document the symbol is in.
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// The file the symbol is in.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The caret position the search starts from.
    pub fn position(&self) -> Position {
        self.position
    }

    /// The symbol's name, as the results are titled.
    pub fn symbol(&self) -> &SharedString {
        &self.symbol
    }

    /// The editor the search started in, if it is still open.
    pub fn editor(&self) -> Option<Entity<FileEditor>> {
        self.editor.upgrade()
    }

    /// Where the usages popup opens (window coordinates): under the caret.
    pub fn anchor(&self) -> Option<Point<Pixels>> {
        self.anchor
    }
}

type ShowUsages = Rc<dyn Fn(UsageQuery, UsagesMode, &mut Window, &mut App)>;

/// Shows usages: the Find tool window and the usages popup. Installed by
/// the `find` crate.
#[derive(Clone)]
pub struct UsagesHost(ShowUsages);

impl Global for UsagesHost {}

/// Install the host that shows usages.
pub fn set_usages_host(
    cx: &mut App,
    show: impl Fn(UsageQuery, UsagesMode, &mut Window, &mut App) + 'static,
) {
    cx.set_global(UsagesHost(Rc::new(show)));
}

/// Show the usages `query` asks for, if a host is installed. Returns
/// whether one was.
pub fn show_usages(query: UsageQuery, mode: UsagesMode, window: &mut Window, cx: &mut App) -> bool {
    let Some(host) = cx.try_global::<UsagesHost>().cloned() else {
        return false;
    };
    (host.0)(query, mode, window, cx);
    true
}

/// The identifier around `offset`: letters, digits and `_`, as the word
/// IntelliJ's LSP support names a symbol by.
pub(crate) fn identifier_at(text: &Rope, offset: usize) -> Option<Range<usize>> {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let offset = offset.min(text.len());
    let row = text.offset_to_point(offset).row;
    let line_start = text.line_start_offset(row);
    let line = text.slice_line(row).to_string();
    let column = offset - line_start;
    let end = column
        + line[column..]
            .chars()
            .take_while(|ch| is_ident(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
    let start = column
        - line[..column]
            .chars()
            .rev()
            .take_while(|ch| is_ident(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
    (start < end).then(|| line_start + start..line_start + end)
}

impl FileEditor {
    /// The language service the editor is attached to, and its document.
    pub fn language_service_and_document(&self) -> Option<(SharedLanguageService, DocumentId)> {
        let lsp = self.lsp.as_ref()?;
        Some((lsp.service(), lsp.document()))
    }

    /// The query for the usages of the symbol at the caret, when a service
    /// that finds references is attached.
    pub fn usage_query(&self, cx: &App) -> Option<UsageQuery> {
        let (service, document) = self.language_service_and_document()?;
        if !service.supports(Capability::References) {
            return None;
        }
        let path = self.path.clone()?;
        let state = self.state.read(cx);
        let cursor = state.cursor();
        let text = state.text();
        let symbol = identifier_at(text, cursor)
            .map(|range| text.slice(range).to_string())
            .unwrap_or_default();
        let mut query = UsageQuery::new(
            service,
            document,
            path,
            offset_to_lsp_position(text, cursor),
            symbol,
        );
        query.anchor = state
            .range_to_bounds(&(cursor..cursor))
            .map(|bounds| bounds.bottom_left());
        Some(query)
    }

    pub(crate) fn run_usages_action(
        &mut self,
        mode: UsagesMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut query) = self.usage_query(cx) else {
            self.show_error_hint("No language service can find references in this file", cx);
            return;
        };
        query.editor = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            show_usages(query, mode, window, cx);
        });
    }

    pub(crate) fn jump_to_usage(&mut self, forward: bool, cx: &mut Context<Self>) {
        let ranges = if self.usages.persistent.is_empty() {
            &self.usages.caret
        } else {
            &self.usages.persistent
        };
        let offset = self.state.read(cx).cursor();
        if let Some(target) = adjacent_usage(ranges, offset, forward) {
            self.navigate_to(target, cx);
        } else {
            self.show_error_hint("No highlighted usages in this file", cx);
        }
    }

    /// The ranges the usage highlights cover now: under the caret, and the
    /// persistent ones of Highlight Usages in File.
    pub fn usage_highlights(&self) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
        (
            self.usages.caret.iter().map(|(r, _)| r.clone()).collect(),
            self.usages
                .persistent
                .iter()
                .map(|(r, _)| r.clone())
                .collect(),
        )
    }
}

fn adjacent_usage(ranges: &[(Range<usize>, bool)], offset: usize, forward: bool) -> Option<usize> {
    let next = if forward {
        ranges
            .iter()
            .find(|(range, _)| range.start > offset)
            .or_else(|| ranges.first())
    } else {
        ranges
            .iter()
            .rev()
            .find(|(range, _)| range.end <= offset)
            .or_else(|| ranges.last())
    };
    next.map(|(range, _)| range.start)
}

/// The usage highlights of one editor.
pub(crate) struct UsageHighlights {
    /// Under the caret: byte range and whether it is a write.
    caret: Vec<(Range<usize>, bool)>,
    /// Highlight Usages in File.
    persistent: Vec<(Range<usize>, bool)>,
    text: TextDecorationCollection,
    stripe: OverviewRulerDecorationCollection,
    request: Task<()>,
}

impl UsageHighlights {
    pub(crate) fn new(state: &Entity<EditorState>, cx: &mut App) -> Self {
        let (text, stripe) = state.update(cx, |state, cx| {
            (
                state.create_decorations_collection(Vec::new(), cx),
                state.create_overview_ruler_decorations_collection(Vec::new(), cx),
            )
        });
        Self {
            caret: Vec::new(),
            persistent: Vec::new(),
            text,
            stripe,
            request: Task::ready(()),
        }
    }

    fn sync(&self, look: &EditorLook, cx: &mut App) {
        let mut text = Vec::new();
        let mut stripe = Vec::new();
        // The persistent highlights win where both cover a range.
        let persistent = self.persistent.iter().map(|entry| (entry, true));
        let caret = self
            .caret
            .iter()
            .filter(|(range, _)| !self.persistent.iter().any(|(other, _)| other == range))
            .map(|entry| (entry, false));
        for ((range, write), persistent) in caret.chain(persistent) {
            let attributes = look.usage(persistent, *write);
            text.push(TextDecoration::new(range.clone(), attributes.extra()));
            if let Some(color) = attributes.stripe() {
                stripe.push(OverviewRulerDecoration::new(range.clone()).with_color(color));
            }
        }
        text.sort_by_key(|decoration| decoration.range.start);
        self.text.set(text, cx);
        self.stripe.set(stripe, cx);
    }
}

fn to_ranges(text: &Rope, highlights: Vec<DocumentHighlight>) -> Vec<(Range<usize>, bool)> {
    let mut ranges: Vec<_> = highlights
        .into_iter()
        .map(|highlight| {
            let start = lsp_position_to_offset(text, highlight.range.start);
            let end = lsp_position_to_offset(text, highlight.range.end);
            (
                start..end.max(start),
                highlight.kind == Some(DocumentHighlightKind::WRITE),
            )
        })
        .filter(|(range, _)| !range.is_empty())
        .collect();
    ranges.sort_by_key(|(range, _)| range.start);
    ranges.dedup_by(|a, b| a.0 == b.0);
    ranges
}

impl FileEditor {
    /// The caret moved: the highlights under the caret go, and new ones
    /// are asked for once it rests for the daemon's delay.
    pub(crate) fn schedule_caret_highlights(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.state.read(cx).cursor();
        if self
            .usages
            .caret
            .iter()
            .any(|(range, _)| range.start <= offset && offset <= range.end)
        {
            // Still on one of the highlighted occurrences.
            return;
        }
        if !self.usages.caret.is_empty() {
            self.usages.caret.clear();
            self.usages.sync(&self.look, cx);
        }
        let Some((service, document)) = self.language_service_and_document() else {
            self.usages.request = Task::ready(());
            return;
        };
        if !service.supports(Capability::DocumentHighlight) {
            return;
        }
        let delay = std::time::Duration::from_millis(
            cx.ij_tokens().code_editor().daemon_delay_ms().max(0) as u64,
        );
        self.usages.request = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok(Some((request, text))) = this.update(cx, |this, cx| {
                let state = this.state.read(cx);
                let text = state.text().clone();
                identifier_at(&text, state.cursor())?;
                let position = offset_to_lsp_position(&text, state.cursor());
                Some((service.document_highlight(&document, position), text))
            }) else {
                return;
            };
            let Ok(highlights) = request.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if *this.state.read(cx).text() != text {
                    return;
                }
                this.usages.caret = to_ranges(&text, highlights);
                this.usages.sync(&this.look, cx);
                cx.notify();
            });
        });
    }

    /// Highlight Usages in File (Ctrl+Shift+F7): highlights the usages of
    /// the symbol at the caret until Escape; on a highlighted usage it
    /// removes them.
    pub(crate) fn toggle_usages_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.state.read(cx).cursor();
        if self
            .usages
            .persistent
            .iter()
            .any(|(range, _)| range.start <= offset && offset <= range.end)
        {
            self.clear_usages_in_file(cx);
            return;
        }
        let Some((service, document)) = self.language_service_and_document() else {
            return;
        };
        let text = self.state.read(cx).text().clone();
        let request = service.document_highlight(&document, offset_to_lsp_position(&text, offset));
        self.usages.request = cx.spawn_in(window, async move |this, cx| {
            let Ok(highlights) = request.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if *this.state.read(cx).text() != text {
                    return;
                }
                this.usages.persistent = to_ranges(&text, highlights);
                this.usages.sync(&this.look, cx);
                cx.notify();
            });
        });
    }

    /// Escape removes the persistent highlights.
    pub(crate) fn clear_usages_in_file(&mut self, cx: &mut Context<Self>) -> bool {
        if self.usages.persistent.is_empty() {
            return false;
        }
        self.usages.persistent.clear();
        self.usages.sync(&self.look, cx);
        cx.notify();
        true
    }

    /// Edits move the text under the highlights: drop them, as IntelliJ's
    /// highlighters do once the identifier changes.
    pub(crate) fn clear_usage_highlights_on_edit(&mut self, cx: &mut Context<Self>) {
        self.usages.request = Task::ready(());
        if self.usages.caret.is_empty() && self.usages.persistent.is_empty() {
            return;
        }
        self.usages.caret.clear();
        self.usages.persistent.clear();
        self.usages.sync(&self.look, cx);
    }

    pub(crate) fn sync_usage_look(&mut self, cx: &mut Context<Self>) {
        self.usages.sync(&self.look, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_navigation_skips_the_current_range_and_wraps() {
        let ranges = [(1..4, false), (8..11, true), (15..18, false)];
        assert_eq!(adjacent_usage(&ranges, 9, true), Some(15));
        assert_eq!(adjacent_usage(&ranges, 9, false), Some(1));
        assert_eq!(adjacent_usage(&ranges, 1, false), Some(15));
        assert_eq!(adjacent_usage(&ranges, 15, true), Some(1));
        assert_eq!(adjacent_usage(&[], 3, true), None);
    }

    #[test]
    fn identifier_at_finds_the_word_around_the_offset() {
        let text = Rope::from("let answer = 42;");
        assert_eq!(identifier_at(&text, 6), Some(4..10));
        assert_eq!(identifier_at(&text, 4), Some(4..10));
        assert_eq!(identifier_at(&text, 10), Some(4..10));
        assert_eq!(identifier_at(&text, 11), None);
    }
}
