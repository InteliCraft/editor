//! [`IjTooltip`]: IntelliJ's one-line help tooltip.

use actions::{ActionRegistry, ActiveKeymap, display_shortcut};
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::style::{padding, ui_font_size};

/// A help tooltip: a title and an optional shortcut in a dimmer color, as
/// `HelpTooltip` shows for toolbar buttons.
///
/// Attach it to a stateful element with
/// `.tooltip(move |window, cx| IjTooltip::new("Run").shortcut("Shift+F10").build(window, cx))`.
#[derive(Clone, Debug)]
pub struct IjTooltip {
    title: SharedString,
    shortcut: Option<SharedString>,
}

impl IjTooltip {
    /// A tooltip with a title only.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            shortcut: None,
        }
    }

    /// The tooltip of a registered action: `title`, or the action's text,
    /// and the first shortcut the active keymap binds to it.
    pub fn for_action(id: &str, title: Option<SharedString>, cx: &App) -> Self {
        let title = title
            .or_else(|| {
                cx.try_global::<ActionRegistry>()
                    .and_then(|registry| registry.spec(id))
                    .map(|spec| spec.text().clone())
            })
            .unwrap_or_else(|| SharedString::from(id.to_owned()));
        Self {
            title,
            shortcut: shortcut_text(id, cx),
        }
    }

    /// Shows `shortcut` after the title.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// The title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The shortcut text, if any.
    pub fn shortcut_text(&self) -> Option<&SharedString> {
        self.shortcut.as_ref()
    }

    /// Builds the tooltip view for `.tooltip(...)`.
    pub fn build(self, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

/// The display text of the first shortcut bound to `id` in the active keymap.
pub(crate) fn shortcut_text(id: &str, cx: &App) -> Option<SharedString> {
    ActiveKeymap::get(cx)
        .and_then(|keymap| keymap.shortcuts(id).first())
        .map(|shortcut| display_shortcut(shortcut).into())
}

impl Render for IjTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.ij_tokens().tooltip();
        // `HelpTooltip` appends the shortcut after two non-breaking spaces.
        let gap = "\u{a0}\u{a0}";
        padding(div(), tokens.insets(), cx)
            .flex()
            .flex_row()
            .items_center()
            .whitespace_nowrap()
            .bg(tokens.background())
            .border_1()
            .border_color(tokens.border_color())
            .rounded(ij_px(tokens.corner_radius(), cx))
            .text_size(ui_font_size(0, cx))
            .text_color(tokens.foreground())
            .child(self.title.clone())
            .when_some(self.shortcut.clone(), |this, shortcut| {
                this.child(
                    div()
                        .text_color(tokens.shortcut_foreground())
                        .child(SharedString::from(format!("{gap}{shortcut}"))),
                )
            })
    }
}
