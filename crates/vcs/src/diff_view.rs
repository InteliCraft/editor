//! [`DiffView`]: a file's two versions side by side (or unified) in an
//! editor tab, as IntelliJ's diff viewer shows local changes.

use std::rc::Rc;

use actions::RunAction;
use anyhow::Result;
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffDecoration, DiffFile, DiffHunkSeparator, DiffLinePosition,
    DiffLineRange, DiffMode, DiffSide, DiffState,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Task, Window, div,
};
use ij_assets::{IconKey, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{ActionButton, Separator};
use workspace::EditorItemView;

use crate::git::line_status::{LineChange, LineRange, whole_file_patch};
use crate::widgets::CheckBox;

/// The key context of the diff viewer.
pub const DIFF_CONTEXT: &str = "DiffViewer";

/// Reads the two texts to compare; runs on a background thread.
pub type DiffLoader = Box<dyn FnOnce() -> Result<(String, String)> + Send>;

/// What a [`DiffView`] compares: a file in two versions.
pub struct DiffRequest {
    path: String,
    left_title: SharedString,
    right_title: SharedString,
    loader: DiffLoader,
    change: Option<usize>,
}

impl DiffRequest {
    /// Scrolls to change `ix` (in order) once the texts are compared.
    pub fn with_change(mut self, ix: usize) -> Self {
        self.change = Some(ix);
        self
    }

    /// `path` (relative, `/`-separated) between the texts `loader` reads,
    /// titled `left_title` and `right_title` (`HEAD`, `Your version`).
    pub fn new(
        path: impl Into<String>,
        left_title: impl Into<SharedString>,
        right_title: impl Into<SharedString>,
        loader: impl FnOnce() -> Result<(String, String)> + Send + 'static,
    ) -> Self {
        Self {
            path: path.into(),
            left_title: left_title.into(),
            right_title: right_title.into(),
            loader: Box::new(loader),
            change: None,
        }
    }
}

enum Content {
    Loading,
    Failed(SharedString),
    Loaded { base: Rc<str>, current: Rc<str> },
}

/// The diff viewer tab. Side-by-side by default, whitespace significant,
/// with the scheme's `DIFF_INSERTED`, `DIFF_MODIFIED` and `DIFF_DELETED`
/// backgrounds; previous and next difference move between changes.
pub struct DiffView {
    path: String,
    left_title: SharedString,
    right_title: SharedString,
    content: Content,
    state: Entity<DiffState>,
    ranges: Vec<LineRange>,
    current_change: Option<usize>,
    /// The change to show once loaded.
    pending_change: Option<usize>,
    mode: DiffMode,
    ignore_whitespace: bool,
    focus: FocusHandle,
    _load: Task<()>,
}

impl DiffView {
    pub fn new(request: DiffRequest, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Split));
        let loader = request.loader;
        let load = cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { loader() }).await;
            let _ = this.update(cx, |this, cx| {
                this.content = match loaded {
                    Ok((base, current)) => Content::Loaded {
                        base: base.into(),
                        current: current.into(),
                    },
                    Err(error) => Content::Failed(format!("{error:#}").into()),
                };
                this.rebuild(cx);
            });
        });
        Self {
            path: request.path,
            left_title: request.left_title,
            right_title: request.right_title,
            content: Content::Loading,
            state,
            ranges: Vec::new(),
            current_change: None,
            pending_change: request.change,
            mode: DiffMode::Split,
            ignore_whitespace: false,
            focus: cx.focus_handle(),
            _load: load,
        }
    }

    /// The file name.
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The changed ranges shown.
    pub fn ranges(&self) -> &[LineRange] {
        &self.ranges
    }

    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self.content, Content::Loaded { .. })
    }

    /// Switches between side-by-side and unified.
    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.state.update(cx, |state, cx| state.set_mode(mode, cx));
        cx.notify();
    }

    pub fn set_ignore_whitespace(&mut self, ignore: bool, cx: &mut Context<Self>) {
        self.ignore_whitespace = ignore;
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let Content::Loaded { base, current } = &self.content else {
            cx.notify();
            return;
        };
        let (patch, ranges) = whole_file_patch(&self.path, base, current, self.ignore_whitespace);
        let files = DiffFile::parse(&patch).unwrap_or_default();
        self.ranges = ranges;
        self.current_change = None;
        if let Some(ix) = self.pending_change.take() {
            self.show_change(ix, cx);
        }
        self.state.update(cx, |state, cx| {
            state.set_files(files, cx);
            state.set_context_lines(None, cx);
        });
        cx.notify();
    }

    /// The change scrolled to last, if any.
    pub fn current_change(&self) -> Option<usize> {
        self.current_change
    }

    /// Scrolls to change `ix`.
    pub fn show_change(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.ranges.is_empty() {
            return;
        }
        let ix = ix.min(self.ranges.len() - 1);
        self.current_change = Some(ix);
        let range = &self.ranges[ix];
        let position = if range.current().is_empty() {
            DiffLinePosition::new(
                self.path.clone(),
                DiffSide::Original,
                range.base().start + 1,
            )
        } else {
            DiffLinePosition::new(
                self.path.clone(),
                DiffSide::Modified,
                range.current().start + 1,
            )
        };
        self.state
            .update(cx, |state, cx| state.scroll_to_line(position, cx));
        cx.notify();
    }

    /// Scrolls to the next (or previous) change, as Next Difference (F7)
    /// does.
    pub fn go_to_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.ranges.is_empty() {
            return;
        }
        let last = self.ranges.len() - 1;
        let next = match (self.current_change, forward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(ix), true) => (ix + 1).min(last),
            (Some(ix), false) => ix.saturating_sub(1),
        };
        self.show_change(next, cx);
    }

    fn on_run_action(&mut self, action: &RunAction, _: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "NextDiff" | "Diff.NextChange" => self.go_to_change(true, cx),
            "PreviousDiff" | "Diff.PrevChange" => self.go_to_change(false, cx),
            _ => cx.propagate(),
        }
    }

    /// The scheme's diff backgrounds on the changed lines of both sides.
    fn decorations(&self, cx: &App) -> Vec<DiffDecoration> {
        let tokens = *cx.ij_tokens().vcs();
        let mut out = Vec::new();
        for range in &self.ranges {
            let (left, right) = match range.kind() {
                LineChange::Added => (None, Some(tokens.diff_inserted())),
                LineChange::Deleted => (Some(tokens.diff_deleted()), None),
                LineChange::Modified => {
                    (Some(tokens.diff_modified()), Some(tokens.diff_modified()))
                }
            };
            if let Some(color) = left
                && !range.base().is_empty()
            {
                out.push(
                    DiffDecoration::new(DiffLineRange::new(
                        self.path.clone(),
                        DiffSide::Original,
                        range.base().start + 1,
                        range.base().end,
                    ))
                    .with_background(color),
                );
            }
            if let Some(color) = right
                && !range.current().is_empty()
            {
                out.push(
                    DiffDecoration::new(DiffLineRange::new(
                        self.path.clone(),
                        DiffSide::Modified,
                        range.current().start + 1,
                        range.current().end,
                    ))
                    .with_background(color),
                );
            }
        }
        out
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tool_window = *cx.ij_tokens().tool_window();
        let insets = tool_window.header_toolbar_insets();
        let side_by_side = self.mode == DiffMode::Split;
        let has_changes = !self.ranges.is_empty();
        let count = self.ranges.len();
        let count_text: SharedString = match count {
            0 => "No differences".into(),
            1 => "1 difference".into(),
            n => format!("{n} differences").into(),
        };
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(ij_px(tool_window.header_height(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(cx.ij_tokens().vcs().toolbar_gap(), cx))
            .child(
                ActionButton::new("diff-previous", icons::general::UP)
                    .tooltip("Previous Difference")
                    .shortcut("Shift+F7")
                    .disabled(!has_changes)
                    .on_click(cx.listener(|this, _, _, cx| this.go_to_change(false, cx))),
            )
            .child(
                ActionButton::new("diff-next", icons::general::DOWN)
                    .tooltip("Next Difference")
                    .shortcut("F7")
                    .disabled(!has_changes)
                    .on_click(cx.listener(|this, _, _, cx| this.go_to_change(true, cx))),
            )
            .child(Separator::vertical())
            .child(
                ActionButton::new(
                    "diff-viewer-mode",
                    if side_by_side {
                        icons::diff::SIDE_BY_SIDE
                    } else {
                        icons::diff::UNIFIED
                    },
                )
                .tooltip(if side_by_side {
                    "Side-by-side viewer"
                } else {
                    "Unified viewer"
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mode = if side_by_side {
                        DiffMode::Unified
                    } else {
                        DiffMode::Split
                    };
                    this.set_mode(mode, cx);
                })),
            )
            .child(
                CheckBox::new("diff-ignore-whitespace")
                    .label("Ignore whitespace")
                    .checked(self.ignore_whitespace)
                    .on_click({
                        let this = cx.entity().downgrade();
                        move |checked, _, cx| {
                            let checked = *checked;
                            let _ =
                                this.update(cx, |this, cx| this.set_ignore_whitespace(checked, cx));
                        }
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_color(cx.ij_tokens().text().info_foreground())
                    .whitespace_nowrap()
                    .child(count_text),
            )
            .into_any_element()
    }

    fn render_titles(&self, cx: &mut Context<Self>) -> AnyElement {
        let insets = cx.ij_tokens().vcs().diff_title_insets();
        let title = |text: SharedString, cx: &App| {
            div()
                .flex_1()
                .min_w_0()
                .pl(ij_px(insets.left, cx))
                .pt(ij_px(insets.top, cx))
                .pb(ij_px(insets.bottom, cx))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(cx.ij_tokens().text().foreground())
                .child(text)
        };
        let row = div()
            .flex()
            .flex_row()
            .flex_none()
            .border_b_1()
            .border_color(cx.ij_tokens().separator().color());
        match self.mode {
            DiffMode::Split => row
                .child(title(self.left_title.clone(), cx))
                .child(title(self.right_title.clone(), cx)),
            _ => row.child(title(
                format!("{} vs {}", self.left_title, self.right_title).into(),
                cx,
            )),
        }
        .into_any_element()
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorItemView for DiffView {
    fn tab_title(&self, _: &App) -> SharedString {
        format!(
            "{} ({} vs {})",
            self.file_name(),
            self.left_title,
            if self.right_title.as_ref() == crate::YOUR_VERSION {
                "local"
            } else {
                self.right_title.as_ref()
            }
        )
        .into()
    }

    fn tab_icon(&self, _: &App) -> Option<IconKey> {
        Some(icons::vcs::DIFF)
    }

    fn breadcrumbs(&self, _: &App) -> Vec<SharedString> {
        self.path
            .split('/')
            .map(|part| part.to_owned().into())
            .collect()
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scheme = cx.ij_theme().scheme();
        let tokens = cx.ij_tokens();
        let background = scheme
            .default_background()
            .unwrap_or_else(|| tokens.editor().background());
        let body: AnyElement = match &self.content {
            Content::Loading => div().into_any_element(),
            Content::Failed(message) => div()
                .p(ij_px(cx.ij_tokens().vcs().empty_text_padding(), cx))
                .text_color(tokens.text().error_foreground())
                .child(message.clone())
                .into_any_element(),
            Content::Loaded { .. } => Diff::new(&self.state)
                .header_visible(false)
                .sticky_header(false)
                .change_background(false)
                .change_indicator(DiffChangeIndicator::None)
                .hunk_separator(DiffHunkSeparator::Simple)
                .decorations(self.decorations(cx))
                .size_full()
                .bg(background)
                .into_any_element(),
        };
        div()
            .id("diff-view")
            .key_context(DIFF_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(tokens.text().foreground())
            .child(self.render_toolbar(cx))
            .child(self.render_titles(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
