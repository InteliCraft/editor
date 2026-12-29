//! The completion list, IntelliJ's lookup: items in the editor font with
//! their type icons, the typed characters in `CompletionPopup.matchForeground`,
//! the tail text after the name and the type text on the right, both grayed
//! (`LookupCellRenderer`).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::input::{EditorState, Rope};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, RenderOnce, ScrollStrategy, SharedString, Styled as _,
    StyledText, UniformListScrollHandle, WeakEntity, Window, div, uniform_list,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::JbPopup;
use lsp_types::{CompletionItem, CompletionItemKind};

use super::EditorPopups;
use crate::style::EditorMetrics;

/// The completion list's state: the engine's items, filtered by what was
/// typed since the list opened, and the selection.
pub(crate) struct Lookup {
    /// The engine menu's `(open, revision)` last mirrored.
    engine: (bool, u64),
    open: bool,
    /// Where the completed word starts.
    start: usize,
    query: String,
    items: Rc<[CompletionItem]>,
    rows: Rc<[LookupRow]>,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Default for Lookup {
    fn default() -> Self {
        Self {
            engine: (false, 0),
            open: false,
            start: 0,
            query: String::new(),
            items: Rc::new([]),
            rows: Rc::new([]),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// One shown item.
#[derive(Clone, Debug)]
pub(crate) struct LookupRow {
    /// The item's index in the provider's answer.
    item: usize,
    label: SharedString,
    matches: Vec<Range<usize>>,
    tail: Option<SharedString>,
    type_text: Option<SharedString>,
    icon: Option<IconKey>,
}

impl LookupRow {
    fn new(item: usize, completion: &CompletionItem, matches: Vec<Range<usize>>) -> Self {
        let details = completion.label_details.as_ref();
        // IntelliJ's LSP support: the tail text is `labelDetails.detail`, the
        // type text `labelDetails.description`, else `detail`.
        let tail = details
            .and_then(|details| details.detail.clone())
            .filter(|tail| !tail.is_empty());
        let type_text = details
            .and_then(|details| details.description.clone())
            .or_else(|| completion.detail.clone())
            .map(|text| text.lines().next().unwrap_or_default().trim().to_owned())
            .filter(|text| !text.is_empty());
        Self {
            item,
            label: completion.label.clone().into(),
            matches,
            tail: tail.map(Into::into),
            type_text: type_text.map(Into::into),
            icon: completion.kind.and_then(kind_icon),
        }
    }

    /// Characters of the name and tail.
    fn name_width(&self) -> usize {
        self.label.chars().count() + self.tail.as_ref().map_or(0, |tail| tail.chars().count())
    }
}

/// The node icon of a completion item kind, as IntelliJ's LSP support maps
/// them. Keywords and plain text have none.
pub(crate) fn kind_icon(kind: CompletionItemKind) -> Option<IconKey> {
    use icons::nodes;
    let icon = match kind {
        CompletionItemKind::METHOD => nodes::METHOD,
        CompletionItemKind::FUNCTION => nodes::FUNCTION,
        CompletionItemKind::CONSTRUCTOR => nodes::CONSTRUCTOR,
        CompletionItemKind::FIELD | CompletionItemKind::ENUM_MEMBER => nodes::FIELD,
        CompletionItemKind::VARIABLE | CompletionItemKind::VALUE => nodes::VARIABLE,
        CompletionItemKind::CLASS | CompletionItemKind::STRUCT => nodes::CLASS,
        CompletionItemKind::INTERFACE => nodes::INTERFACE,
        CompletionItemKind::MODULE => nodes::PACKAGE,
        CompletionItemKind::PROPERTY => nodes::PROPERTY,
        CompletionItemKind::ENUM => nodes::ENUM,
        CompletionItemKind::SNIPPET => nodes::TEMPLATE,
        CompletionItemKind::FOLDER => nodes::FOLDER,
        CompletionItemKind::CONSTANT => nodes::CONSTANT,
        CompletionItemKind::TYPE_PARAMETER => nodes::TYPE,
        CompletionItemKind::REFERENCE => nodes::RELATED,
        _ => return None,
    };
    Some(icon)
}

/// Where the identifier at `offset` ends.
pub(crate) fn identifier_end(text: &Rope, offset: usize) -> usize {
    offset
        + text
            .chars_at(offset)
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .map(char::len_utf8)
            .sum::<usize>()
}

impl Lookup {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the list is open and has items to show.
    pub(crate) fn is_shown(&self) -> bool {
        self.open && !self.rows.is_empty()
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    /// The labels of the shown rows.
    pub(crate) fn labels(&self) -> Vec<SharedString> {
        self.rows.iter().map(|row| row.label.clone()).collect()
    }

    /// The shown rows.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[LookupRow] {
        &self.rows
    }

    /// The selected row.
    #[cfg(test)]
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    /// Where the completed word starts.
    pub(crate) fn start(&self) -> usize {
        self.start
    }

    /// Mirrors the engine's completion menu. Returns whether anything shown
    /// changed.
    pub(crate) fn sync(&mut self, state: &Entity<EditorState>, cx: &App) -> bool {
        let state = state.read(cx);
        let menu = state.completion_menu_state();
        let engine = (menu.open, menu.revision());
        let mut changed = false;
        let mut refilter = false;
        if engine != self.engine {
            self.engine = engine;
            self.open = menu.open;
            if menu.open {
                self.items = menu.items.clone().into();
            }
            changed = true;
            refilter = true;
        }
        if !self.open {
            return changed;
        }
        let cursor = state.cursor();
        let query = typed_query(state.text(), cursor);
        let start = cursor - query.len();
        if refilter || start != self.start || query != self.query {
            self.start = start;
            self.query = query;
            self.refilter();
            changed = true;
        }
        changed
    }

    /// Keeps the items that match the query, prefix matches first, then in
    /// the provider's sort order; selects the first.
    fn refilter(&mut self) {
        let mut rows: Vec<(bool, &str, LookupRow)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| {
                let matches = word_start_matches(&self.query, &item.label).unwrap_or_default();
                if !self.query.is_empty() && matches.is_empty() {
                    return None;
                }
                let prefix = self.query.is_empty() || matches.first().is_some_and(|m| m.start == 0);
                let sort = item.sort_text.as_deref().unwrap_or(&item.label);
                Some((!prefix, sort, LookupRow::new(ix, item, matches)))
            })
            .collect();
        rows.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        self.rows = rows.into_iter().map(|(_, _, row)| row).collect();
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Moves the selection, wrapping around at the ends as IntelliJ's
    /// cyclic scrolling does.
    pub(crate) fn move_selection(&mut self, step: isize) {
        let count = self.rows.len() as isize;
        if count == 0 {
            return;
        }
        self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }

    pub(crate) fn select(&mut self, row: usize) -> bool {
        if row < self.rows.len() && row != self.selected {
            self.selected = row;
            return true;
        }
        false
    }

    /// The item of the selected row, or of `row`, and where its word starts;
    /// closes the list.
    pub(crate) fn take_item(&mut self, row: Option<usize>) -> Option<(CompletionItem, usize)> {
        if !self.is_shown() {
            return None;
        }
        let row = self.rows.get(row.unwrap_or(self.selected))?;
        let item = self.items.get(row.item)?.clone();
        self.open = false;
        Some((item, self.start))
    }
}

/// Matches `query` against `label` as IntelliJ's completion matcher
/// (`CamelHumpMatcher`) does: case-insensitively, each typed character
/// either continues the current match or starts at the start of a later word
/// (after `_`, or a capital after a small letter). Returns the matched byte
/// ranges, adjacent ones merged; `None` when the label does not match.
pub(crate) fn word_start_matches(query: &str, label: &str) -> Option<Vec<Range<usize>>> {
    let chars: Vec<(usize, char)> = label.char_indices().collect();
    let word_start = |ix: usize| {
        ix == 0 || {
            let previous = chars[ix - 1].1;
            let current = chars[ix].1;
            !previous.is_alphanumeric()
                || (previous.is_lowercase() && current.is_uppercase())
                || (!previous.is_ascii_digit() && current.is_ascii_digit())
        }
    };
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut next = 0;
    let mut contiguous = false;
    for typed in query.chars() {
        let at = if contiguous && next < chars.len() && same(chars[next].1, typed) {
            next
        } else {
            (next..chars.len()).find(|&ix| word_start(ix) && same(chars[ix].1, typed))?
        };
        let (start, ch) = chars[at];
        let end = start + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
        next = at + 1;
        contiguous = true;
    }
    Some(ranges)
}

fn typed_query(text: &Rope, cursor: usize) -> String {
    // A provider can trigger on punctuation in the middle of a latched
    // query. Only the identifier after it filters and replaces list items.
    let len = text
        .chars_at(cursor)
        .reversed()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .map(char::len_utf8)
        .sum::<usize>();
    text.slice(cursor - len..cursor).to_string()
}

/// The lookup's geometry and colors for one render.
#[derive(Clone, Copy)]
struct LookupStyle {
    row_height: Pixels,
    /// The selection shape's inset from the popup edges.
    selection_left: Pixels,
    selection_right: Pixels,
    /// The content's padding inside the selection shape.
    content_left: Pixels,
    content_right: Pixels,
    icon_inset: Pixels,
    icon_size: Pixels,
    icon_text_gap: Pixels,
    text_right_padding: Pixels,
    selection_arc: Pixels,
    selection: Hsla,
    matched: Hsla,
    grayed: Hsla,
}

/// The completion list popup.
#[derive(IntoElement)]
pub(crate) struct LookupView {
    rows: Rc<[LookupRow]>,
    selected: usize,
    scroll: UniformListScrollHandle,
    popups: WeakEntity<EditorPopups>,
    state: WeakEntity<EditorState>,
    metrics: EditorMetrics,
}

impl LookupView {
    pub(crate) fn new(
        lookup: &Lookup,
        popups: WeakEntity<EditorPopups>,
        state: WeakEntity<EditorState>,
        metrics: EditorMetrics,
    ) -> Self {
        Self {
            rows: lookup.rows.clone(),
            selected: lookup.selected,
            scroll: lookup.scroll.clone(),
            popups,
            state,
            metrics,
        }
    }

    /// How far left of the completed word the popup starts, so that the item
    /// names line up with the word (`LookupCellRenderer.textIndent`).
    pub(crate) fn text_indent(window: &Window, cx: &App) -> Pixels {
        let tokens = *cx.ij_tokens().completion_popup();
        let border = gpui_kit::px(cx.ij_tokens().popup().border_width());
        ij_px(
            tokens.body_insets().left
                + tokens.selection_inner_insets().left
                + tokens.icon_inset()
                + tokens.icon_text_gap(),
            cx,
        ) + IconSize::Small.pixels(window.rem_size())
            + border * ij_theme::scale(cx)
    }
}

impl RenderOnce for LookupView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().completion_popup();
        let list = *cx.ij_tokens().list();
        let font_size = self.metrics.font_size();
        let icon_size = IconSize::Small.pixels(window.rem_size());
        let inner = tokens.selection_inner_insets();
        let body = tokens.body_insets();
        let style = LookupStyle {
            row_height: ij_px(list.row_height(), cx).max(
                ij_px(inner.top + inner.bottom, cx)
                    + self.metrics.font_height(window).max(icon_size),
            ),
            selection_left: ij_px(body.left, cx),
            selection_right: ij_px(body.right, cx),
            content_left: ij_px(inner.left + tokens.icon_inset(), cx),
            content_right: ij_px(inner.right, cx),
            icon_inset: ij_px(tokens.icon_inset(), cx),
            icon_size,
            icon_text_gap: ij_px(tokens.icon_text_gap(), cx),
            text_right_padding: ij_px(tokens.text_right_padding(), cx),
            selection_arc: ij_radius(cx.ij_tokens().popup().selection_arc(), cx),
            selection: tokens.selection_background().into(),
            matched: tokens.match_foreground().into(),
            grayed: tokens.grayed_foreground().into(),
        };

        // The editor font is monospaced: the widest row is the one with the
        // most characters (`LookupCellRenderer.calculateWidth`, with a "W"
        // between the name and the type text).
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&self.metrics.font());
        let advance = text_system.layout_width(font_id, font_size, 'W');
        let name = self
            .rows
            .iter()
            .map(LookupRow::name_width)
            .max()
            .unwrap_or(0);
        let type_text = self
            .rows
            .iter()
            .filter_map(|row| row.type_text.as_ref().map(|text| text.chars().count()))
            .max();
        let border = gpui_kit::px(cx.ij_tokens().popup().border_width()) * ij_theme::scale(cx);
        let width = ij_px(body.left + inner.left + body.right + inner.right, cx)
            + style.icon_inset
            + icon_size
            + style.icon_text_gap
            + advance * name
            + style.text_right_padding
            + type_text.map_or(Pixels::ZERO, |chars| {
                advance * (chars + 1) + style.text_right_padding
            })
            + border * 2.;
        let width = width.min(window.viewport_size().width);
        let visible = self
            .rows
            .len()
            .min(tokens.max_visible_rows().max(1) as usize);

        let rows = self.rows.clone();
        let selected = self.selected;
        let popups = self.popups.clone();
        let state = self.state.clone();
        let items = uniform_list("lookup-items", rows.len(), move |range, _, _| {
            range
                .map(|ix| render_row(&rows[ix], ix, ix == selected, style, &popups, &state))
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .w_full()
        .h(style.row_height * visible);

        div().occlude().child(
            JbPopup::new()
                .w(width)
                .bg(tokens.background())
                .text_color(tokens.foreground())
                .font_family(self.metrics.family())
                .text_size(font_size)
                .child(
                    div()
                        .pt(ij_px(body.top, cx))
                        .pb(ij_px(body.bottom, cx))
                        .child(items),
                ),
        )
    }
}

fn render_row(
    row: &LookupRow,
    ix: usize,
    selected: bool,
    style: LookupStyle,
    popups: &WeakEntity<EditorPopups>,
    state: &WeakEntity<EditorState>,
) -> AnyElement {
    let highlight = HighlightStyle {
        color: Some(style.matched),
        ..HighlightStyle::default()
    };
    let label = StyledText::new(row.label.clone()).with_highlights(
        row.matches
            .iter()
            .filter(|range| range.end <= row.label.len())
            .map(|range| (range.clone(), highlight)),
    );
    let popups = popups.clone();
    let state = state.clone();
    div()
        .id(ElementId::NamedInteger(row.label.clone(), row.item as u64))
        .h(style.row_height)
        .w_full()
        .flex()
        .pl(style.selection_left)
        .pr(style.selection_right)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            let (Some(popups), Some(state)) = (popups.upgrade(), state.upgrade()) else {
                return;
            };
            popups.update(cx, |popups, cx| {
                popups.select_lookup_item(ix, cx);
                popups.confirm_lookup(Some(ix), false, state, window, cx);
            });
        })
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .whitespace_nowrap()
                .overflow_hidden()
                .pl(style.content_left)
                .pr(style.content_right)
                .rounded(style.selection_arc)
                .when(selected, |this| this.bg(style.selection))
                .child(
                    div()
                        .flex_none()
                        .size(style.icon_size)
                        .when_some(row.icon, |this, icon| this.child(IjIcon::new(icon))),
                )
                .child(div().flex_none().w(style.icon_text_gap))
                .child(div().flex_none().child(label))
                .when_some(row.tail.clone(), |this, tail| {
                    this.child(div().flex_none().text_color(style.grayed).child(tail))
                })
                .child(div().flex_1().min_w(style.text_right_padding))
                .when_some(row.type_text.clone(), |this, type_text| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(style.grayed)
                            .pr(style.text_right_padding)
                            .child(type_text),
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::CompletionItemLabelDetails;

    fn item(label: &str, kind: CompletionItemKind, detail: Option<&str>) -> CompletionItem {
        CompletionItem {
            label: label.to_owned(),
            kind: Some(kind),
            detail: detail.map(str::to_owned),
            ..CompletionItem::default()
        }
    }

    #[test]
    fn rows_filter_by_word_starts_prefix_matches_first() {
        let mut lookup = Lookup {
            open: true,
            query: "le".to_owned(),
            items: vec![
                item(
                    "values",
                    CompletionItemKind::FIELD,
                    Some("HashMap<String, Vec<u8>>"),
                ),
                item(
                    "len",
                    CompletionItemKind::METHOD,
                    Some("fn(&self) -> usize"),
                ),
                item("log_entry", CompletionItemKind::FIELD, None),
                item("delete", CompletionItemKind::METHOD, None),
            ]
            .into(),
            ..Lookup::default()
        };
        lookup.refilter();
        let labels: Vec<&str> = lookup.rows().iter().map(|row| row.label.as_ref()).collect();
        assert_eq!(labels, ["len", "log_entry"]);
        let len = &lookup.rows()[0];
        assert_eq!(len.matches, vec![0..2]);
        assert_eq!(len.icon, Some(icons::nodes::METHOD));
        assert_eq!(len.type_text.as_deref(), Some("fn(&self) -> usize"));
        assert_eq!(lookup.rows()[1].matches, vec![0..1, 4..5]);

        lookup.move_selection(-1);
        assert_eq!(lookup.selected(), 1, "the selection wraps around");
        let (item, _) = lookup.take_item(None).unwrap();
        assert_eq!(item.label, "log_entry");
        assert!(!lookup.is_open());
    }

    #[test]
    fn label_details_give_the_tail_and_the_type() {
        let completion = CompletionItem {
            label: "insert".to_owned(),
            label_details: Some(CompletionItemLabelDetails {
                detail: Some("(k, v)".to_owned()),
                description: Some("Option<V>".to_owned()),
            }),
            detail: Some("fn insert(&mut self, k: K, v: V) -> Option<V>".to_owned()),
            ..CompletionItem::default()
        };
        let row = LookupRow::new(0, &completion, Vec::new());
        assert_eq!(row.tail.as_deref(), Some("(k, v)"));
        assert_eq!(row.type_text.as_deref(), Some("Option<V>"));
        assert_eq!(row.name_width(), "insert(k, v)".len());
    }

    #[test]
    fn typed_characters_match_word_starts() {
        assert_eq!(
            word_start_matches("va", "value_len"),
            Some(vec![Range { start: 0, end: 2 }])
        );
        assert_eq!(
            word_start_matches("vl", "value_len"),
            Some(vec![0..1, 6..7])
        );
        assert_eq!(
            word_start_matches("map", "HashMap"),
            Some(vec![Range { start: 4, end: 7 }])
        );
        assert_eq!(word_start_matches("a", "beta"), None);
        assert_eq!(word_start_matches("", "beta"), Some(Vec::new()));
    }

    #[test]
    fn identifiers_end_at_the_first_non_word_character() {
        let text = Rope::from("self.va_lue2.len()");
        assert_eq!(identifier_end(&text, 7), 12);
        assert_eq!(identifier_end(&text, 12), 12);
    }
}
