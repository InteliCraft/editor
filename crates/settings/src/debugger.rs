//! Build, Execution, Deployment › Debugger: where the debug adapters are
//! installed. A path set here is what the debugger starts; an empty one
//! leaves the adapter to the tool directories.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::dialog::SettingsDialog;
use crate::widgets::{comment, group_title};

pub(crate) const CODELLDB: &str = "settings-debugger-codelldb";
pub(crate) const JS_DEBUG: &str = "settings-debugger-js-debug";
pub(crate) const BUN: &str = "settings-debugger-bun";

impl SettingsDialog {
    pub(crate) fn create_debugger_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let debugger = self.pending.debugger.clone();
        self.text_input(
            CODELLDB,
            &debugger.codelldb_path,
            window,
            cx,
            |settings, text| {
                settings.debugger.codelldb_path = text.trim().to_owned();
            },
        );
        self.text_input(
            JS_DEBUG,
            &debugger.js_debug_path,
            window,
            cx,
            |settings, text| {
                settings.debugger.js_debug_path = text.trim().to_owned();
            },
        );
        self.text_input(
            BUN,
            &debugger.bun_debug_path,
            window,
            cx,
            |settings, text| {
                settings.debugger.bun_debug_path = text.trim().to_owned();
            },
        );
    }

    pub(crate) fn render_debugger(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let gap = ij_px(tokens.row_gap(), cx);
        let indent = ij_px(tokens.check_box_indent(), cx);
        let label_width = ij_px(tokens.combo_width(), cx) / 1.6;
        let field =
            |label: &'static str, id: &'static str, hint: &'static str, cx: &Context<Self>| {
                div()
                    .flex()
                    .flex_col()
                    .pl(indent)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                            .child(div().flex_none().w(label_width).child(label))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .children(self.input(id).map(|input| Input::new(input).id(id))),
                            ),
                    )
                    .child(div().pl(label_width).child(comment(&[hint], cx)))
            };
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(group_title("Debug Adapters", cx))
            .child(field(
                "CodeLLDB (Rust):",
                CODELLDB,
                "The CodeLLDB directory holding extension/adapter",
                cx,
            ))
            .child(field(
                "js-debug (Node.js, Deno):",
                JS_DEBUG,
                "The vscode-js-debug directory holding js-debug/src",
                cx,
            ))
            .child(field(
                "Bun debugger:",
                BUN,
                "The bun-vscode directory holding extension/dist",
                cx,
            ))
            .child(div().pl(indent).child(comment(
                &["Empty: the version installed with cargo xtask setup-tools"],
                cx,
            )))
            .into_any_element()
    }
}
