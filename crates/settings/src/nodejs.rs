//! Languages & Frameworks > Node.js: the JavaScript interpreters found on
//! the machine (Node.js, Deno, Bun) and the TypeScript compiler,
//! with Install when it is missing.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Global, SharedString, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use toolchain::ToolDirs;
use toolchain::js::{Interpreter, TYPESCRIPT, interpreters};

use crate::dialog::SettingsDialog;
use crate::widgets::{PushButton, group_title};

/// The action that installs the pinned TypeScript compiler (the app's
/// `Intelicraft.InstallTool.<name>`).
const INSTALL_TYPESCRIPT: &str = "Intelicraft.InstallTool.typescript";

/// What the page shows, detected off the UI thread.
#[derive(Clone, Debug)]
struct NodeJsInfo {
    interpreters: Vec<Interpreter>,
    /// The pinned TypeScript compiler's install directory, if installed.
    typescript: Option<PathBuf>,
}

/// The detection, once per dialog opening.
#[derive(Default)]
struct Detection {
    info: Option<NodeJsInfo>,
    started: bool,
}

impl Global for Detection {}

fn detect() -> NodeJsInfo {
    let dirs = ToolDirs::detect();
    NodeJsInfo {
        interpreters: interpreters(&dirs),
        typescript: toolchain::tool(TYPESCRIPT).and_then(|tool| dirs.installed(tool)),
    }
}

/// Forgets what was detected, so the page looks again (after an install,
/// or when the dialog opens).
pub(crate) fn reset(cx: &mut App) {
    cx.set_global(Detection::default());
}

impl SettingsDialog {
    pub(crate) fn render_nodejs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let detection = cx.default_global::<Detection>();
        let info = detection.info.clone();
        if !detection.started {
            detection.started = true;
            cx.spawn(async move |this, cx| {
                let info = cx.background_spawn(async { detect() }).await;
                cx.update(|cx| {
                    cx.default_global::<Detection>().info = Some(info);
                });
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let Some(info) = info else {
            return div()
                .text_color(text.info_foreground())
                .child("Looking for interpreters…")
                .into_any_element();
        };
        let row = |id: &'static str, name: SharedString, detail: SharedString| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .gap(ij_px(tokens.label_gap(), cx))
                .pl(ij_px(tokens.check_box_indent(), cx))
                .child(div().flex_none().child(name))
                .child(
                    div()
                        .min_w_0()
                        .text_color(text.info_foreground())
                        .child(detail),
                )
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(group_title("Interpreters", cx));
        if info.interpreters.is_empty() {
            page = page.child(
                div()
                    .pl(ij_px(tokens.check_box_indent(), cx))
                    .text_color(text.info_foreground())
                    .child("No Node.js, Deno or Bun found on PATH"),
            );
        }
        for interpreter in &info.interpreters {
            let runtime = interpreter.runtime();
            let name = match interpreter.version() {
                Some(version) => format!("{} {version}", runtime.display_name()),
                None => runtime.display_name().to_owned(),
            };
            page = page.child(row(
                runtime.executable(),
                name.into(),
                interpreter.path().display().to_string().into(),
            ));
        }
        if !crate::language_servers::registered(TYPESCRIPT, cx) {
            return page.into_any_element();
        }
        page = page.child(group_title("TypeScript", cx));
        let tool = toolchain::tool(TYPESCRIPT);
        let version = tool.map(|tool| tool.version).unwrap_or_default();
        page = match &info.typescript {
            Some(dir) => page.child(row(
                "typescript-server",
                format!("TypeScript {version} compiler").into(),
                dir.display().to_string().into(),
            )),
            None => page.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .pl(ij_px(tokens.check_box_indent(), cx))
                    .child(format!("TypeScript {version} compiler is not installed"))
                    .child(
                        PushButton::new("settings-install-typescript", "Install").on_click(
                            |_, window, cx| {
                                // The app installs it in the background and
                                // reports with a balloon.
                                actions::run_action(INSTALL_TYPESCRIPT, window, cx);
                            },
                        ),
                    ),
            ),
        };
        page.child(
            div()
                .pl(ij_px(tokens.check_box_indent(), cx))
                .text_color(text.info_foreground())
                .child(
                    "A project's own node_modules/typescript (version 7 or later) takes \
                     precedence. Enable the Deno plugin for Deno projects.",
                ),
        )
        .into_any_element()
    }
}
