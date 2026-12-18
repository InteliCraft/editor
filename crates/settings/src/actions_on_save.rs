//! Tools > Actions on Save (`ActionsOnSaveConfigurable`): the actions a
//! save runs on the file first. Only the two a language server can do are
//! offered: "Reformat code" (`FormatOnSaveAction`) and "Optimize imports"
//! (`OptimizeImportsOnSaveAction`).

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::dialog::SettingsDialog;
use crate::widgets::CheckBox;

impl SettingsDialog {
    pub(crate) fn render_actions_on_save(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let actions = self.pending.actions_on_save;
        // `ActionsOnSaveConfigurable`'s comment above the table.
        let comment = div()
            .text_color(text.info_foreground())
            .child("Actions to run when the file is saved:");
        let row = |check: CheckBox, detail: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(tokens.label_gap(), cx))
                .child(check)
                .child(div().text_color(text.info_foreground()).child(detail))
        };
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(comment)
            .child(row(
                CheckBox::new("settings-reformat-on-save")
                    .label("Reformat code")
                    .checked(actions.reformat_code)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.actions_on_save.reformat_code = *checked;
                        cx.notify();
                    })),
                "All file types, whole file",
            ))
            .child(row(
                CheckBox::new("settings-optimize-imports-on-save")
                    .label("Optimize imports")
                    .checked(actions.optimize_imports)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.actions_on_save.optimize_imports = *checked;
                        cx.notify();
                    })),
                "All file types",
            ))
            .into_any_element()
    }
}
