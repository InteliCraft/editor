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

impl SettingsDialog {
    pub(crate) fn render_trusted_locations(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::widgets::{CheckBox, comment, line};
        let tokens = *cx.ij_tokens().settings();
        let gap = ij_px(tokens.row_gap(), cx);
        let mut page = div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(group_title("TypeScript", cx))
            .child(line(
                CheckBox::new("settings-restrict-local-compilers")
                    .label("Only use project-local compilers in trusted locations")
                    .checked(self.pending.restrict_local_compilers)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.restrict_local_compilers = *checked;
                        cx.notify();
                    })),
            ))
            .child(comment(
                &[
                    "Applies to automatic TypeScript compiler discovery only.",
                    "Other projects use the pinned compiler. Explicit server paths,",
                    "plugins and run configurations are unaffected.",
                ],
                cx,
            ))
            .child(group_title("Trusted directories", cx));
        for directory in &self.pending.trusted_locations {
            let path = directory.clone();
            let id = SharedString::from(format!("settings-remove-trust:{}", directory.display()));
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap(gap)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(directory.display().to_string()),
                    )
                    .child(PushButton::new(id, "Remove").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.pending
                                .trusted_locations
                                .retain(|entry| entry != &path);
                            cx.notify();
                        },
                    ))),
            );
        }
        page.child(line(
            PushButton::new("settings-trust-directory", "Add Directory…").on_click(cx.listener(
                |_, _, _, cx| {
                    let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: true,
                        prompt: Some("Add Directory".into()),
                    });
                    cx.spawn(async move |this, cx| {
                        let Ok(Ok(Some(paths))) = paths.await else {
                            return;
                        };
                        let paths = cx
                            .background_spawn(async move {
                                paths
                                    .into_iter()
                                    .filter_map(|path| path.canonicalize().ok())
                                    .filter(|path| path.is_dir() && path.to_str().is_some())
                                    .collect::<Vec<_>>()
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.pending.trusted_locations.extend(paths);
                            this.pending.trusted_locations.sort();
                            this.pending.trusted_locations.dedup();
                            cx.notify();
                        });
                    })
                    .detach();
                },
            )),
        ))
        .into_any_element()
    }
}
