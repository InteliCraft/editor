//! [`EmptyState`]: the text a view shows when it has nothing to show
//! (`StatusText`).

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, SharedString, TestSupportExt as _, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::LinkLabel;

/// One line of an [`EmptyState`]: gray text, links and shortcut hints in a
/// row (`StatusText.appendLine` then `appendText`).
#[derive(Default)]
pub struct EmptyStateLine {
    fragments: Vec<AnyElement>,
}

impl EmptyStateLine {
    /// An empty line; add fragments with [`Self::text`] and [`Self::link`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Gray text (`StatusText.DEFAULT_ATTRIBUTES`).
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        // Labelled like the links, so tests and screen readers find it.
        self.fragments.push(
            div()
                .id(SharedString::from(format!("empty-state-text-{text}")))
                .test_support()
                .aria_label(text.clone())
                .child(text)
                .into_any_element(),
        );
        self
    }

    /// A link (`SimpleTextAttributes.LINK_PLAIN_ATTRIBUTES`).
    pub fn link(mut self, link: LinkLabel) -> Self {
        self.fragments.push(link.into_any_element());
        self
    }

    /// The keystroke of `action` in the active keymap, as
    /// `" (Shift+F9)"`; nothing when the keymap does not bind it.
    pub fn shortcut(self, action: &str, cx: &App) -> Self {
        match shortcut_text(action, cx) {
            Some(text) => self.text(format!(" ({text})")),
            None => self,
        }
    }
}

/// The first keyboard shortcut of `action` in the active keymap, as menus
/// show it (`KeymapUtil.getShortcutText`).
pub fn shortcut_text(action: &str, cx: &App) -> Option<String> {
    actions::ActiveKeymap::get(cx)?
        .shortcuts(action)
        .iter()
        .find(|shortcut| matches!(shortcut, actions::Shortcut::Keyboard(_)))
        .map(actions::display_shortcut)
}

/// The text over an empty tool window, list or tree (`StatusText`): lines
/// of gray text with links, centered in the space it is given.
///
/// An optional title leads, in the label color and set off by the empty
/// state's title gap (`EmptyStateProjectsPanel`). Lines are centered under
/// each other unless [`Self::left_aligned`] (`isCenterAlignText = false`),
/// as the Run and Debug tool windows have them.
///
/// ```no_run
/// use ij_ui::{EmptyState, EmptyStateLine, LinkLabel};
///
/// let empty = EmptyState::new("structure-empty").line("Nothing to show");
/// let run = EmptyState::new("run-empty")
///     .left_aligned()
///     .line("To run your code, do one of the following:")
///     .line_with(
///         EmptyStateLine::new()
///             .text("\u{2014} Launch a ")
///             .link(LinkLabel::new("run-empty-configurations", "run configuration")),
///     );
/// ```
#[derive(IntoElement)]
pub struct EmptyState {
    id: ElementId,
    title: Option<SharedString>,
    lines: Vec<EmptyStateLine>,
    left_aligned: bool,
}

impl EmptyState {
    /// An empty state without lines.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            title: None,
            lines: Vec::new(),
            left_aligned: false,
        }
    }

    /// A title over the lines.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// A line of gray text.
    pub fn line(self, text: impl Into<SharedString>) -> Self {
        self.line_with(EmptyStateLine::new().text(text))
    }

    /// A line of text, links and hints.
    pub fn line_with(mut self, line: EmptyStateLine) -> Self {
        self.lines.push(line);
        self
    }

    /// Aligns the lines on their left edge, the block still centered.
    pub fn left_aligned(mut self) -> Self {
        self.left_aligned = true;
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = *cx.ij_tokens().text();
        let title_gap = cx.ij_tokens().welcome().empty_title_insets().bottom;
        let line_gap = ij_px(text.status_text_line_gap(), cx);
        let count = self.lines.len();
        let left_aligned = self.left_aligned;
        div()
            .id(self.id)
            .test_support()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .map(|this| {
                        if left_aligned {
                            this.items_start()
                        } else {
                            this.items_center()
                        }
                    })
                    .whitespace_nowrap()
                    .text_color(text.info_foreground())
                    .when_some(self.title, |this, title| {
                        this.child(
                            div()
                                .pb(ij_px(title_gap, cx))
                                .text_color(text.foreground())
                                .child(title),
                        )
                    })
                    .children(self.lines.into_iter().enumerate().map(|(index, line)| {
                        div()
                            .flex()
                            .flex_row()
                            .when(index + 1 < count, |this| this.pb(line_gap))
                            .children(line.fragments)
                    })),
            )
    }
}
