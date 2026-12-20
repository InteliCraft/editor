//! The status bar's progress slot: what the first background operation is
//! doing and, when that operation can be cancelled, IntelliJ's cancel
//! button after it (`InlineProgressIndicator`: the text, then an
//! `InplaceButton` with `AllIcons.Process.Stop` and its hovered twin).

use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, SharedString, TestSupportExt as _, Window, div};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{IjTooltip, StatusBarWidget};

use crate::Intelicraft;

/// The element id of the cancel button.
pub const PROGRESS_CANCEL: &str = "status-progress-cancel";

/// A plugin download the slot can cancel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CancellableDownload {
    pub(crate) plugin_id: SharedString,
    pub(crate) id: u64,
}

/// The progress slot's widget.
pub(crate) struct ProgressWidget {
    id: SharedString,
    text: Option<SharedString>,
    download: Option<CancellableDownload>,
}

impl ProgressWidget {
    pub(crate) fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: None,
            download: None,
        }
    }

    /// Shows `text`, with the cancel button when it is about `download`.
    pub(crate) fn set(
        &mut self,
        text: Option<SharedString>,
        download: Option<CancellableDownload>,
        cx: &mut Context<Self>,
    ) {
        if self.text != text || self.download != download {
            self.text = text;
            self.download = download;
            cx.notify();
        }
    }

    pub(crate) fn current_text(&self) -> Option<&SharedString> {
        self.text.as_ref()
    }

    pub(crate) fn is_cancellable(&self) -> bool {
        self.download.is_some()
    }
}

impl Render for ProgressWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(text) = self.text.clone() else {
            return div().into_any_element();
        };
        let insets = cx.ij_tokens().status_bar().widget_insets();
        let cancel = self.download.clone().map(|download| {
            div()
                .id(PROGRESS_CANCEL)
                .test_support()
                .group("status-progress-cancel")
                .relative()
                .flex_none()
                .pr(ij_px(insets.right, cx))
                .cursor_pointer()
                // `InlineProgressIndicator.createCancelButton`: "Cancel".
                .tooltip(|window, cx| IjTooltip::new("Cancel").build(window, cx))
                .on_click(move |_, _, cx| {
                    if let Some(plugins) = Intelicraft::plugins(cx) {
                        plugins
                            .manager()
                            .read(cx)
                            .cancel_download(&download.plugin_id, download.id);
                    }
                })
                .child(IjIcon::new(icons::progress::STOP))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .invisible()
                        .group_hover("status-progress-cancel", |style| style.visible())
                        .child(IjIcon::new(icons::progress::STOP_HOVERED)),
                )
        });
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .child(
                StatusBarWidget::new(SharedString::from(format!("status-{}", self.id))).text(text),
            )
            .children(cancel)
            .into_any_element()
    }
}
