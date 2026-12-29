//! Find in Files (Ctrl+Shift+F) and Replace in Files (Ctrl+Shift+R):
//! IntelliJ's `FindPopupPanel`.
//!
//! From the top: the title with the match count, the file mask and the
//! filter; the search field with its history and the Match Case, Words and
//! Regex toggles; in replace mode the replacement field; the scope tabs
//! (In Project, Module, Directory, Scope); the results; a preview of the
//! selected result; and the bottom bar with "Open in Find Window" and, in
//! replace mode, Replace and Replace All.
//!
//! The search runs as the pattern changes, on the background executor, and
//! results stream in. Up and Down move through them, Enter opens one,
//! Ctrl+Enter opens all of them in the Find tool window.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use editor::FileEditor;
use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Global, HighlightStyle,
    KeyBinding, Render, ScrollHandle, SharedString, StyledText, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, div, relative,
};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, CheckBox, PushButton};
use lsp_types::{TextEdit, WorkspaceEdit};

use crate::search::{FindModel, FindScope, search_text};
use crate::usage::Usage;
use crate::view::{UsageSource, open_buffers, open_usage};

/// The key context of the popup.
const KEY_CONTEXT: &str = "FindPopup";

/// How many results the popup lists (`FindPopupPanel`: `ShowUsagesAction`'s
/// page size, 100); the rest are in the Find window.
const MAX_RESULTS: usize = 100;

/// The pause after the last keystroke before searching again
/// (`FindPopupPanel.scheduleResultsUpdate`, 100 ms).
const SEARCH_DELAY: Duration = Duration::from_millis(100);

gpui_kit::actions!(
    find_popup,
    [
        /// Selects the next result.
        SelectNext,
        /// Selects the previous result.
        SelectPrevious,
        /// Opens the selected result.
        Confirm,
        /// Opens every result in the Find tool window (Ctrl+Enter).
        OpenInFindWindow,
    ]
);

pub(crate) fn init(cx: &mut App) {
    for context in [KEY_CONTEXT, crate::show_usages::KEY_CONTEXT] {
        let context = Some(context);
        cx.bind_keys([
            KeyBinding::new("down", SelectNext, context),
            KeyBinding::new("up", SelectPrevious, context),
            KeyBinding::new("enter", Confirm, context),
        ]);
    }
    cx.bind_keys([KeyBinding::new(
        "ctrl-enter",
        OpenInFindWindow,
        Some(KEY_CONTEXT),
    )]);
}

/// The searches typed before, newest last (`FindSettings.getRecentFindStrings`).
#[derive(Default)]
struct FindHistory {
    queries: Vec<String>,
    replacements: Vec<String>,
}

impl Global for FindHistory {}

fn remember(list: &mut Vec<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    list.retain(|old| old != text);
    list.push(text.to_owned());
}

/// The popup open now, if any.
struct OpenFindPopup(WeakEntity<FindPopup>);

impl Global for OpenFindPopup {}

/// The Find in Files popup.
pub struct FindPopup {
    root: PathBuf,
    replace: bool,
    model: FindModel,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    mask: Entity<InputState>,
    mask_enabled: bool,
    /// "Open results in new tab": Open in Find Window adds a tab instead of
    /// reusing the last one.
    open_in_new_tab: bool,
    directory: Entity<InputState>,
    results: Vec<Usage>,
    files: usize,
    more: bool,
    selected: usize,
    searching: bool,
    search_error: Option<SharedString>,
    preview: Option<(PathBuf, Entity<FileEditor>)>,
    scroll: ScrollHandle,
    cancel: Arc<AtomicBool>,
    focus: FocusHandle,
    _search: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// Find in Files, or Replace in Files with `replace`, in the project of
/// `window`, with the selected text or the last search in the field.
pub fn open_find_popup(replace: bool, window: &mut Window, cx: &mut App) {
    let Some(workspace) = workspace::Workspace::for_window(window, cx) else {
        return;
    };
    let root = workspace.read(cx).project().root().to_path_buf();
    open_find_popup_in(root, replace, window, cx);
}

/// [`open_find_popup`] over the project at `root`.
pub fn open_find_popup_in(
    root: PathBuf,
    replace: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FindPopup> {
    if window.has_active_dialog(cx)
        && let Some(open) = FindPopup::open_popup(cx)
    {
        open.update(cx, |popup, cx| popup.set_replace(replace, cx));
        return open;
    }
    let initial = selected_text(window, cx).or_else(|| {
        cx.try_global::<FindHistory>()
            .and_then(|history| history.queries.last().cloned())
    });
    let view = cx.new(|cx| FindPopup::new(root, replace, initial, window, cx));
    cx.set_global(OpenFindPopup(view.downgrade()));
    let tokens = *cx.ij_tokens().find();
    let popup = *cx.ij_tokens().popup();
    let width = ij_px(tokens.find_popup_size().width, cx);
    let content = view.clone();
    let focus_query = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus_query.replace(false) {
            let query = content.read(cx).query.clone();
            query.update(cx, |query, cx| query.focus(window, cx));
        }
        // No backdrop: IntelliJ's popup leaves the frame undimmed.
        dialog
            .w(width)
            .centered()
            .overlay(false)
            .close_button(false)
            .entrance(DialogEntrance::None)
            .p_0()
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
    view
}

/// The focused editor's selection, when it is on one line.
fn selected_text(window: &Window, cx: &App) -> Option<String> {
    editor::open_editors(cx).into_iter().find_map(|editor| {
        let editor = editor.read(cx);
        if !editor.focus_handle(cx).contains_focused(window, cx) {
            return None;
        }
        let state = editor.editor_state().read(cx);
        let range = state.selected_range();
        let text = state.text().slice(range).to_string();
        (!text.is_empty() && !text.contains('\n')).then_some(text)
    })
}

impl FindPopup {
    fn new(
        root: PathBuf,
        replace: bool,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            if let Some(initial) = &initial {
                state.set_value(initial.clone(), window, cx);
                state.set_selections(vec![(0..initial.len(), false)], cx);
            }
            state
        });
        let replacement = cx.new(|cx| InputState::new(window, cx));
        let mask = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value("*.rs", window, cx);
            state
        });
        let directory = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(root.display().to_string(), window, cx);
            state
        });
        let on_change = |this: &mut Self,
                         _: &Entity<InputState>,
                         event: &InputEvent,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            if let InputEvent::Change = event {
                this.schedule_search(window, cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&query, window, on_change),
            cx.subscribe_in(&mask, window, on_change),
            cx.subscribe_in(&directory, window, on_change),
        ];
        let mut this = Self {
            model: FindModel::new(initial.unwrap_or_default()),
            root,
            replace,
            query,
            replacement,
            mask,
            mask_enabled: false,
            open_in_new_tab: false,
            directory,
            results: Vec::new(),
            files: 0,
            more: false,
            selected: 0,
            searching: false,
            search_error: None,
            preview: None,
            scroll: ScrollHandle::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            focus: cx.focus_handle(),
            _search: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.search(window, cx);
        this
    }

    /// The popup open now, if any.
    pub fn open_popup(cx: &App) -> Option<Entity<FindPopup>> {
        cx.try_global::<OpenFindPopup>()?.0.upgrade()
    }

    /// Types `text` into the search field and searches.
    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query
            .update(cx, |query, cx| query.set_value(text.to_owned(), window, cx));
        self.search(window, cx);
    }

    /// The search field.
    pub fn query_input(&self) -> &Entity<InputState> {
        &self.query
    }

    /// The replacement field.
    pub fn replacement_input(&self) -> &Entity<InputState> {
        &self.replacement
    }

    /// The results listed, at most 100.
    pub fn results(&self) -> &[Usage] {
        &self.results
    }

    /// Whether a search runs.
    pub fn is_searching(&self) -> bool {
        self.searching
    }

    /// The model the results are for.
    pub fn model(&self) -> &FindModel {
        &self.model
    }

    /// Whether this is Replace in Files.
    pub fn is_replace(&self) -> bool {
        self.replace
    }

    fn set_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        self.replace = replace;
        cx.notify();
    }

    /// Match Case, Words and Regex.
    pub fn set_options(
        &mut self,
        case_sensitive: bool,
        whole_words: bool,
        regex: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model.set_case_sensitive(case_sensitive);
        self.model.set_whole_words(whole_words);
        self.model.set_regex(regex);
        self.search(window, cx);
    }

    /// Selects a scope tab.
    pub fn set_scope(&mut self, scope: FindScope, window: &mut Window, cx: &mut Context<Self>) {
        self.model.set_scope(scope);
        self.search(window, cx);
    }

    fn schedule_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Never allow Replace to use the previous query's matches while typing.
        self.cancel.store(true, Ordering::Relaxed);
        self.clear_results();
        self.searching = true;
        cx.notify();
        self._search = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| this.search(window, cx));
        });
    }

    /// Reads the fields into the model and searches again.
    fn sync_model(&mut self, cx: &App) {
        self.model
            .set_query(self.query.read(cx).value().to_string());
        let mask = self
            .mask_enabled
            .then(|| self.mask.read(cx).value().to_string());
        self.model.set_file_mask(mask);
        if let FindScope::Directory(_) = self.model.scope() {
            let dir = PathBuf::from(self.directory.read(cx).value().to_string());
            self.model.set_scope(FindScope::Directory(dir));
        }
    }

    fn clear_results(&mut self) {
        self.results.clear();
        self.search_error = None;
        self.files = 0;
        self.more = false;
        self.selected = 0;
        self.preview = None;
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_model(cx);
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.clear_results();
        if self.model.query().is_empty() {
            self.searching = false;
            self._search = Task::ready(());
            cx.notify();
            return;
        }
        let root = self.root.clone();
        let model = self.model.clone();
        let buffers = open_buffers(cx);
        let cancel = self.cancel.clone();
        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<Vec<Usage>>();
        let search = cx.background_executor().spawn(async move {
            let mut count = 0;
            search_text(&root, &model, &buffers, &cancel, |batch| {
                count += batch.len();
                // One file past the limit tells "more".
                sender.unbounded_send(batch).is_ok() && count <= MAX_RESULTS
            })
        });
        self.searching = true;
        self._search = cx.spawn_in(window, async move |this, cx| {
            while let Some(batch) = receiver.next().await {
                let updated = this.update_in(cx, |this, window, cx| {
                    this.files += 1;
                    for usage in batch {
                        if this.results.len() >= MAX_RESULTS {
                            this.more = true;
                            break;
                        }
                        this.results.push(usage);
                    }
                    if this.preview.is_none() {
                        this.update_preview(window, cx);
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
            let error = search.await.err().map(|error| {
                let reason = error.root_cause().to_string();
                let reason = reason
                    .lines()
                    .last()
                    .unwrap_or_default()
                    .trim_start_matches("error: ");
                SharedString::from(format!("Search failed: {reason}"))
            });
            let _ = this.update(cx, |this, cx| {
                this.search_error = error;
                this.searching = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The listed rows: one per line, with every match on it
    /// (`FindPopupPanel`'s table merges a line's usages).
    fn line_rows(&self) -> Vec<Vec<Usage>> {
        let mut rows: Vec<Vec<Usage>> = Vec::new();
        for usage in &self.results {
            match rows.last_mut() {
                Some(row) if row[0].path() == usage.path() && row[0].line() == usage.line() => {
                    row.push(usage.clone())
                }
                _ => rows.push(vec![usage.clone()]),
            }
        }
        rows
    }

    /// The matches of the selected line.
    fn selected_row(&self) -> Vec<Usage> {
        self.line_rows()
            .into_iter()
            .nth(self.selected)
            .unwrap_or_default()
    }

    fn update_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(usage) = self.selected_row().first().cloned() else {
            self.preview = None;
            return;
        };
        let path = usage.path().to_path_buf();
        let editor = match &self.preview {
            Some((shown, editor)) if *shown == path => editor.clone(),
            _ => {
                let editor = cx.new(|cx| FileEditor::open(path.clone(), window, cx));
                self.preview = Some((path, editor.clone()));
                editor
            }
        };
        let position = usage.start();
        editor.update(cx, |editor, cx| editor.navigate_to_position(position, cx));
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.line_rows().len();
        if count == 0 {
            return;
        }
        self.selected = index.min(count - 1);
        self.scroll.scroll_to_item(self.selected);
        self.update_preview(window, cx);
        cx.notify();
    }

    fn remember(&self, cx: &mut App) {
        let query = self.model.query().to_owned();
        let replacement = self.replacement.read(cx).value().to_string();
        let history = cx.default_global::<FindHistory>();
        remember(&mut history.queries, &query);
        remember(&mut history.replacements, &replacement);
    }

    fn on_select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.selected + 1;
        self.select(next, window, cx);
    }

    fn on_select_previous(
        &mut self,
        _: &SelectPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.selected.saturating_sub(1);
        self.select(previous, window, cx);
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let Some(usage) = self.selected_row().first().cloned() else {
            return;
        };
        self.remember(cx);
        window.close_dialog(cx);
        open_usage(&usage, window, cx);
    }

    fn can_submit(&mut self, cx: &App) -> bool {
        self.sync_model(cx);
        // Ctrl+Enter can arrive before the debounced search has validated the pattern.
        !self.model.query().is_empty()
            && self.search_error.is_none()
            && (!self.searching || self.model.matcher().is_ok())
    }

    /// Open in Find Window (Ctrl+Enter): the search in a Find tool window
    /// tab, a new one with "Open results in new tab".
    pub fn open_in_find_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit(cx) {
            return;
        }
        self.remember(cx);
        let model = self.model.clone();
        let new_tab = self.open_in_new_tab;
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            crate::windows::open_search(UsageSource::Text(model), new_tab, window, cx);
        });
    }

    fn on_open_in_find_window(
        &mut self,
        _: &OpenInFindWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_in_find_window(window, cx);
    }

    /// The edit replacing `usages` with the replacement.
    // `WorkspaceEdit.changes` is keyed by `Uri`, whose cached parts are
    // never mutated through the key.
    #[allow(clippy::mutable_key_type)]
    fn replace_edit(&self, usages: &[Usage], cx: &App) -> WorkspaceEdit {
        let replacement = self.replacement.read(cx).value().to_string();
        let mut changes: HashMap<lsp_types::Uri, Vec<TextEdit>> = HashMap::new();
        for usage in usages {
            let Ok(uri) = lang_api::path_to_uri(usage.path()) else {
                continue;
            };
            let matched = &usage.code()[usage.highlight()];
            changes.entry(uri).or_default().push(TextEdit::new(
                lsp_types::Range::new(usage.start(), usage.end()),
                self.model.replacement_for(matched, &replacement),
            ));
        }
        WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        }
    }

    /// Replace All: every match in the scope, as one undoable command.
    pub fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit(cx) {
            return;
        }
        self.remember(cx);
        let root = self.root.clone();
        let model = self.model.clone();
        let buffers = open_buffers(cx);
        let cancel = Arc::new(AtomicBool::new(false));
        let all = cx.background_executor().spawn(async move {
            let mut all = Vec::new();
            let _ = search_text(&root, &model, &buffers, &cancel, |batch| {
                all.extend(batch);
                true
            });
            all
        });
        window.close_dialog(cx);
        cx.spawn_in(window, async move |this, cx| {
            let usages = all.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let edit = this.replace_edit(&usages, cx);
                editor::apply_workspace_edit(edit, "Replace in Files", window, cx)
                    .detach_and_log_err(cx);
            });
        })
        .detach();
    }

    /// Replace: the matches of the selected line, then the search runs
    /// again.
    pub fn replace_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let usages = self.selected_row();
        if usages.is_empty() {
            return;
        }
        self.remember(cx);
        let edit = self.replace_edit(&usages, cx);
        let task = editor::apply_workspace_edit(edit, "Replace in Files", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if task.await.is_ok() {
                let _ = this.update_in(cx, |this, window, cx| this.search(window, cx));
            }
        })
        .detach();
    }
}

impl Focusable for FindPopup {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.read(cx).focus_handle(cx)
    }
}

impl FindPopup {
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let se = *cx.ij_tokens().search_everywhere();
        let insets = se.header_insets();
        let gray = cx.ij_tokens().find().count_foreground();
        let count = if self.model.query().is_empty() || self.search_error.is_some() {
            String::new()
        } else if self.searching && self.results.is_empty() {
            "Searching…".to_owned()
        } else {
            let plus = if self.more { "+" } else { "" };
            let matches = self.results.len();
            let noun = if matches == 1 { "match" } else { "matches" };
            let files = if self.files == 1 { "file" } else { "files" };
            format!("{matches}{plus} {noun} in {}{plus} {files}", self.files)
        };
        let entity = cx.weak_entity();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .bg(se.header_background())
            .child(div().font_weight(FontWeight::BOLD).child(if self.replace {
                "Replace in Files"
            } else {
                "Find in Files"
            }))
            .child(div().text_color(gray).child(count))
            .child(div().flex_1())
            .child(
                CheckBox::new("find-file-mask-enabled")
                    .label("File mask:")
                    .checked(self.mask_enabled)
                    .on_click(move |checked: &bool, window, cx| {
                        let checked = *checked;
                        let _ = entity.update(cx, |this, cx| {
                            this.mask_enabled = checked;
                            this.search(window, cx);
                        });
                    }),
            )
            .child(self.mask_combo(cx))
            .child(
                ActionButton::new("find-filter", icons::general::FILTER)
                    .tooltip("Filter Search Results"),
            )
            .child(ActionButton::new("find-pin", icons::general::PIN).tooltip("Pin Window"))
    }

    /// The File mask: an editable combo box (`ComboBox` with the masks
    /// used before), grayed out until its check box is on.
    fn mask_combo(&self, cx: &App) -> impl IntoElement + use<> {
        let component = *cx.ij_tokens().component();
        let settings = *cx.ij_tokens().settings();
        let find = *cx.ij_tokens().find();
        let enabled = self.mask_enabled;
        let margin = component.text_field_margin();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w(ij_px(find.find_popup_mask_width(), cx))
            .h(ij_px(settings.combo_height(), cx))
            .rounded(ij_radius(component.arc() * 2, cx))
            .border(ij_px_f(1., cx))
            .map(|this| {
                if enabled {
                    this.border_color(component.border_color())
                        .bg(component.text_field_background())
                } else {
                    this.border_color(component.disabled_border_color())
                        .text_color(cx.ij_tokens().text().disabled_foreground())
                }
            })
            .child(
                Input::new(&self.mask)
                    .appearance(false)
                    .disabled(!enabled)
                    .flex_1()
                    .min_w_0()
                    .pl(ij_px(margin.left - component.focus_width(), cx))
                    .pr_0()
                    .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .px(ij_px(margin.right, cx))
                    .border_l(ij_px_f(1., cx))
                    .border_color(component.disabled_border_color())
                    .child(IjIcon::new(icons::general::CHEVRON_DOWN)),
            )
    }

    fn option_button(
        &self,
        id: &'static str,
        icon: ij_assets::IconKey,
        tooltip: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> ActionButton {
        let entity = cx.weak_entity();
        ActionButton::new(id, icon)
            .tooltip(tooltip)
            .selected(on)
            .on_click(move |_, window, cx| {
                let _ = entity.update(cx, |this, cx| {
                    let (case, words, regex) = (
                        this.model.is_case_sensitive(),
                        this.model.is_whole_words(),
                        this.model.is_regex(),
                    );
                    match id {
                        "find-match-case" => this.set_options(!case, words, regex, window, cx),
                        "find-words" => this.set_options(case, !words, regex, window, cx),
                        _ => this.set_options(case, words, !regex, window, cx),
                    }
                });
            })
    }

    fn field(
        &self,
        input: &Entity<InputState>,
        id: &'static str,
        toggles: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let se = *cx.ij_tokens().search_everywhere();
        let find = *cx.ij_tokens().find();
        let insets = se.field_insets();
        let width = se.field_focus_width();
        div()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(find.find_popup_field_height(), cx))
                    .pl(ij_px(se.field_padding() - width, cx))
                    .pr(ij_px(se.field_padding() - width, cx))
                    .gap(ij_px(se.text_field_icon_gap(), cx))
                    .rounded(ij_radius(se.field_arc(), cx))
                    .border(ij_px(width, cx))
                    .border_color(se.field_focus_color())
                    .bg(se.field_background())
                    .child(IjIcon::new(icons::inline::SEARCH_HISTORY))
                    .child(
                        Input::new(input)
                            .id(id)
                            .appearance(false)
                            .flex_1()
                            .px_0()
                            .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ij_px(find.find_popup_toggle_gap(), cx))
                            .children(toggles),
                    ),
            )
    }

    fn scopes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let se = *cx.ij_tokens().search_everywhere();
        let find = *cx.ij_tokens().find();
        let buttons = *cx.ij_tokens().action_button();
        let insets = find.find_popup_scopes_insets();
        let scopes = [
            FindScope::Project,
            FindScope::Module,
            FindScope::Directory(self.root.clone()),
            FindScope::Scope,
        ];
        let current = self.model.scope().clone();
        let tabs: Vec<AnyElement> = scopes
            .into_iter()
            .map(|scope| {
                let selected = std::mem::discriminant(&scope) == std::mem::discriminant(&current);
                let title = scope.title();
                div()
                    .id(SharedString::from(format!("find-scope-{title}")))
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(ij_px(find.find_popup_scope_height(), cx))
                    .px(ij_px(find.find_popup_scope_padding(), cx))
                    .rounded(ij_radius(se.tab_pill_arc(), cx))
                    .text_size(ij_px(
                        ij_theme::tokens::UI_FONT_SIZE + find.find_popup_scope_font_delta(),
                        cx,
                    ))
                    .border(ij_px_f(1., cx))
                    .whitespace_nowrap()
                    .text_color(se.tab_foreground())
                    // Toggle actions of an `ActionToolbar`: a selected one
                    // keeps the pressed fill (`ActionButtonLook`).
                    .border_color(gpui_kit::transparent_black())
                    .map(|this| {
                        if selected {
                            this.bg(buttons.pressed_background())
                        } else {
                            this.hover(|style| style.bg(buttons.hover_background()))
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_scope(scope.clone(), window, cx)
                    }))
                    .child(title)
                    .into_any_element()
            })
            .collect();
        let directory = matches!(current, FindScope::Directory(_))
            .then(|| div().flex_1().min_w_0().child(Input::new(&self.directory)));
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(find.find_popup_scope_gap(), cx))
            .pt(ij_px(insets.top.max(se.field_insets().top), cx))
            .pb(ij_px(insets.bottom.max(se.field_insets().top), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .children(tabs)
            .children(directory)
    }

    fn result_row(&self, index: usize, row: &[Usage], cx: &mut Context<Self>) -> AnyElement {
        let usage = &row[0];
        let list = *cx.ij_tokens().list();
        let popup = *cx.ij_tokens().popup();
        let find = *cx.ij_tokens().find();
        let text = cx.ij_tokens().text();
        let selected = index == self.selected;
        let gray = if selected {
            list.selection_foreground()
        } else {
            find.count_foreground()
        };
        let found = HighlightStyle {
            background_color: Some(text.search_match_background().into()),
            color: Some(text.search_match_foreground().into()),
            ..HighlightStyle::default()
        };
        let code = StyledText::new(usage.code().clone())
            .with_highlights(row.iter().map(|usage| (usage.highlight(), found)));
        div()
            .id(SharedString::from(format!("find-result-{}", usage.key())))
            .px(ij_px(popup.selection_inset(), cx))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.select(index, window, cx);
                    if event.click_count() == 2 {
                        this.on_confirm(&Confirm, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(list.row_height(), cx))
                    .px(ij_px(popup.selection_inner_insets().left, cx))
                    .gap(ij_px(find.show_usages_column_gap(), cx))
                    .rounded(ij_radius(popup.selection_arc(), cx))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(if selected {
                        list.selection_foreground()
                    } else {
                        list.foreground()
                    })
                    .when(selected, |this| this.bg(list.selection_background()))
                    .when(!selected, |this| {
                        this.hover(|style| style.bg(list.hover_background()))
                    })
                    .child(div().flex_1().min_w_0().overflow_hidden().child(code))
                    .child(div().flex_none().text_color(gray).child(format!(
                        "{} {}",
                        usage.file_name(),
                        usage.line() + 1
                    ))),
            )
            .into_any_element()
    }

    fn bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let insets = cx.ij_tokens().find().find_popup_bottom_insets();
        let gray = cx.ij_tokens().find().count_foreground();
        let open = cx.listener(|this, _, window, cx| this.open_in_find_window(window, cx));
        let replace_mode = self.replace;
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .border_t(ij_px_f(1., cx))
            .border_color(cx.ij_tokens().search_everywhere().separator_color())
            .child(
                CheckBox::new("find-open-in-new-tab")
                    .label("Open results in new tab")
                    .checked(self.open_in_new_tab)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.open_in_new_tab = *checked;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .when(replace_mode, |this| {
                this.child(
                    PushButton::new("find-replace", "Replace")
                        .disabled(self.results.is_empty())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.replace_selected(window, cx)),
                        ),
                )
                .child(
                    PushButton::new("find-replace-all", "Replace All")
                        .disabled(self.search_error.is_some())
                        .default_button(true)
                        .on_click(cx.listener(|this, _, window, cx| this.replace_all(window, cx))),
                )
            })
            .child(div().text_color(gray).child(OPEN_IN_FIND_WINDOW_HINT))
            .child(
                PushButton::new("find-open-in-find-window", "Open in Find Window")
                    .disabled(self.search_error.is_some())
                    .on_click(open),
            )
    }
}

impl FindPopup {
    /// The preview's header (`FindPopupPanel`'s `myUsagePreviewTitle`): the
    /// file's name, then its folder relative to the project, dimmed.
    fn preview_header(&self, cx: &App) -> Option<AnyElement> {
        let (path, _) = self.preview.as_ref()?;
        let find = *cx.ij_tokens().find();
        let name = path.file_name()?.to_string_lossy().to_string();
        let folder = path
            .parent()
            .map(|parent| parent.strip_prefix(&self.root).unwrap_or(parent))
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        Some(
            div()
                .id("find-preview-header")
                .flex()
                .flex_row()
                .items_center()
                .flex_none()
                .h(ij_px(find.find_popup_preview_header_height(), cx))
                .px(ij_px(find.find_popup_preview_header_inset(), cx))
                .gap(ij_px(cx.ij_tokens().popup().icon_gap(), cx))
                .whitespace_nowrap()
                .child(SharedString::from(name))
                .child(
                    div()
                        .text_color(find.count_foreground())
                        .child(SharedString::from(folder)),
                )
                .into_any_element(),
        )
    }
}

/// The hint after "Open in Find Window": its shortcut as IntelliJ prints
/// it (`FindPopupPanel`'s `OK_FIND_WINDOW` keystroke, Ctrl+Enter).
const OPEN_IN_FIND_WINDOW_HINT: &str = "Ctrl+Enter";

impl Render for FindPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let find = *cx.ij_tokens().find();
        let size = find.find_popup_size();
        let toggles = vec![
            self.option_button(
                "find-match-case",
                icons::inline::MATCH_CASE,
                "Match Case",
                self.model.is_case_sensitive(),
                cx,
            )
            .into_any_element(),
            self.option_button(
                "find-words",
                icons::inline::EXACT_WORDS,
                "Words",
                self.model.is_whole_words(),
                cx,
            )
            .into_any_element(),
            self.option_button(
                "find-regex",
                icons::inline::REGEX,
                "Regex",
                self.model.is_regex(),
                cx,
            )
            .into_any_element(),
        ];
        let mut toggles = toggles;
        if !self.query.read(cx).value().is_empty() {
            let entity = cx.weak_entity();
            toggles.insert(
                0,
                ActionButton::new("find-clear", icons::general::CLOSE_SMALL)
                    .tooltip("Clear")
                    .on_click(move |_, window, cx| {
                        let _ = entity.update(cx, |this, cx| this.set_query("", window, cx));
                    })
                    .into_any_element(),
            );
        }
        let query_field = self.field(&self.query.clone(), "find-query", toggles, cx);
        let replace_field = self.replace.then(|| {
            self.field(
                &self.replacement.clone(),
                "find-replacement",
                Vec::new(),
                cx,
            )
        });
        let rows: Vec<AnyElement> = self
            .line_rows()
            .iter()
            .enumerate()
            .map(|(index, row)| self.result_row(index, row, cx))
            .collect();
        let separator = cx.ij_tokens().search_everywhere().separator_color();
        div()
            .id("find-popup")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_previous))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_open_in_find_window))
            .flex()
            .flex_col()
            .h(ij_px(size.height, cx))
            .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx))
            .text_color(cx.ij_tokens().list().foreground())
            .child(self.header(cx))
            .child(query_field)
            .children(replace_field)
            .child(self.scopes(cx))
            .child(
                div()
                    .id("find-results")
                    .h(relative(find.find_popup_results_proportion()))
                    .flex_none()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .border_t(ij_px_f(1., cx))
                    .border_color(separator)
                    .when_some(self.search_error.clone(), |list, error| {
                        list.child(
                            div()
                                .id("find-search-error")
                                .test_support()
                                .p(ij_px(find.find_popup_preview_header_inset(), cx))
                                .text_color(cx.ij_tokens().text().error_foreground())
                                .child(error),
                        )
                    })
                    .children(rows),
            )
            .child(
                div()
                    .id("find-preview")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .border_t(ij_px_f(1., cx))
                    .border_color(separator)
                    .children(self.preview_header(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .children(self.preview.as_ref().map(|(_, editor)| editor.clone())),
                    ),
            )
            .child(self.bottom_bar(cx))
    }
}
