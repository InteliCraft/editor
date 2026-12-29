//! Languages & Frameworks › Language Servers lists registered servers.
//! Users can enable each server and override its executable. The application
//! updates the list with [`set_language_server_catalog`] as plugins change.

use std::path::PathBuf;

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, Global, Render, SharedString, Subscription,
    TestSupportExt as _, Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px};
use lang_lsp::{LspManagerEvent, LspServerManager, ServerKey, ServerStatus};

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::widgets::{CheckBox, PushButton, comment, group_title, ui_font};

/// A language server the page lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServerInfo {
    /// The server id, such as `rust-analyzer`.
    pub id: String,
    /// The configured command, shown when no path is set.
    pub command: String,
    /// "Built-in", or the plugin that contributed it.
    pub origin: String,
}

#[derive(Default)]
pub(crate) struct Catalog(Vec<LanguageServerInfo>);

impl Global for Catalog {}

/// Lists the language servers on the page.
pub fn set_language_server_catalog(servers: Vec<LanguageServerInfo>, cx: &mut App) {
    cx.set_global(Catalog(servers));
}

pub(crate) fn registered(id: &str, cx: &App) -> bool {
    cx.try_global::<Catalog>()
        .is_some_and(|catalog| catalog.0.iter().any(|server| server.id == id))
}

fn catalog(cx: &App) -> Vec<LanguageServerInfo> {
    cx.try_global::<Catalog>()
        .map(|catalog| catalog.0.clone())
        .unwrap_or_default()
}

/// The path field of the server `id`.
pub fn server_path_input_id(id: &str) -> SharedString {
    element_id("settings-lsp-path", id)
}

/// The Enabled check box of the server `id`.
pub fn server_enabled_id(id: &str) -> SharedString {
    element_id("settings-lsp-enabled", id)
}

impl SettingsDialog {
    pub(crate) fn create_language_server_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for server in catalog(cx) {
            let input_id = server_path_input_id(&server.id);
            if self.input(&input_id).is_none() {
                let current = self.pending.language_servers.server(&server.id);
                let id = server.id.clone();
                self.text_input(
                    input_id.clone(),
                    &current.path,
                    window,
                    cx,
                    move |settings, text| {
                        let entry = settings
                            .language_servers
                            .servers
                            .entry(id.clone())
                            .or_default();
                        entry.path = text.trim().to_owned();
                        if *entry == Default::default() {
                            settings.language_servers.servers.remove(&id);
                        }
                    },
                );
            }
            if let Some(input) = self.input(&input_id) {
                input.update(cx, |input, cx| {
                    input.set_placeholder(server.command, window, cx)
                });
            }
        }
    }

    pub(crate) fn render_language_servers(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let servers = catalog(cx);
        let name_width = ij_px(tokens.combo_width(), cx) / 1.4;
        let origin_width = ij_px(tokens.combo_width(), cx) / 1.6;
        let cell = |cx: &Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                .py(ij_px(cx.ij_tokens().settings().small_gap(), cx))
                .px(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                .border_b_1()
                .border_color(cx.ij_tokens().settings().grid_color())
        };
        let mut table = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(cx.ij_tokens().separator().color())
            .child(
                cell(cx)
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().flex_none().w(name_width).child("Server"))
                    .child(div().flex_none().w(origin_width).child("Provided by"))
                    .child(div().flex_1().child("Executable")),
            );
        if servers.is_empty() {
            table = table.child(
                div()
                    .p(ij_px(tokens.label_gap(), cx))
                    .text_color(text.info_foreground())
                    .child("No language servers are configured"),
            );
        }
        for server in servers {
            let enabled = self.pending.language_servers.server(&server.id).enabled;
            let id = server.id.clone();
            let input_id = server_path_input_id(&server.id);
            table =
                table.child(
                    cell(cx)
                        .child(
                            div().flex_none().w(name_width).child(
                                CheckBox::new(server_enabled_id(&server.id))
                                    .label(server.id.clone())
                                    .checked(enabled)
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let servers = &mut this.pending.language_servers.servers;
                                        let entry = servers.entry(id.clone()).or_default();
                                        entry.enabled = *checked;
                                        if *entry == Default::default() {
                                            servers.remove(&id);
                                        }
                                        cx.notify();
                                    })),
                            ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(origin_width)
                                .text_color(text.info_foreground())
                                .child(server.origin.clone()),
                        )
                        .child(div().flex_1().min_w_0().children(self.input(&input_id).map(
                            |input| Input::new(input).id(input_id.clone()).disabled(!enabled),
                        ))),
                );
        }
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(table)
            .child(comment(
                &[
                    "Leave the executable empty to use automatic detection.",
                    "Apply configuration changes before restarting a server.",
                ],
                cx,
            ))
            .children(self.server_panel.clone())
            .into_any_element()
    }
}

#[derive(Clone)]
struct Monitor {
    manager: Entity<LspServerManager>,
    project: fn(&Window, &App) -> Option<PathBuf>,
    restart: fn(&ServerKey, &mut App),
}

impl Global for Monitor {}

/// Bind each new Settings dialog to the project of its own window.
pub fn set_language_server_monitor(
    manager: Entity<LspServerManager>,
    project: fn(&Window, &App) -> Option<PathBuf>,
    restart: fn(&ServerKey, &mut App),
    cx: &mut App,
) {
    cx.set_global(Monitor {
        manager,
        project,
        restart,
    });
}

pub(crate) struct ProjectServers {
    root: PathBuf,
    monitor: Monitor,
    log: Option<ServerKey>,
    _subscription: Subscription,
}

impl ProjectServers {
    pub(crate) fn for_window(window: &Window, cx: &mut App) -> Option<Entity<Self>> {
        let monitor = cx.try_global::<Monitor>()?.clone();
        let root = (monitor.project)(window, cx)?;
        Some(cx.new(|cx| {
            let subscription = cx.subscribe(&monitor.manager, |this: &mut Self, _, event, cx| {
                if let LspManagerEvent::StatusChanged { key, .. } = event
                    && key.root() == this.root
                {
                    cx.notify();
                }
            });
            Self {
                root,
                monitor,
                log: None,
                _subscription: subscription,
            }
        }))
    }

    fn row(&self, key: &ServerKey, status: &ServerStatus, cx: &Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let muted = cx.ij_tokens().text().info_foreground();
        let manager = self.monitor.manager.read(cx);
        let id = key.server_id();
        let version = manager
            .service(key)
            .and_then(|service| service.server().server_info())
            .and_then(|info| info.version)
            .map(|version| display_version(id, &version))
            .unwrap_or_default();
        let command = manager
            .project_config(key)
            .map(|config| config.command().display().to_string())
            .unwrap_or_default();
        let label = match status {
            ServerStatus::Starting => "Starting",
            ServerStatus::Restarting => "Restarting",
            ServerStatus::Running => "Running",
            ServerStatus::Stopped => "Stopped",
            ServerStatus::Failed(_) => "Failed",
        };
        let busy = matches!(status, ServerStatus::Starting | ServerStatus::Restarting);
        let expanded = self.log.as_ref() == Some(key);
        let log_key = key.clone();
        let restart_key = key.clone();
        let restart = self.monitor.restart;
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.small_gap(), cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .child(format!("{id}{version} · {label}")),
                    )
                    .child(
                        PushButton::new(
                            element_id("settings-lsp-log", id),
                            if expanded { "Hide Log" } else { "Show Log" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.log = (!expanded).then(|| log_key.clone());
                            cx.notify();
                        })),
                    )
                    .child(
                        PushButton::new(element_id("settings-lsp-restart", id), "Restart")
                            .disabled(busy)
                            .on_click(move |_, _, cx| restart(&restart_key, cx)),
                    ),
            )
            .child(div().text_color(muted).text_ellipsis().child(command))
            .when_some(
                match status {
                    ServerStatus::Failed(reason) => Some(reason.clone()),
                    _ => None,
                },
                |row, reason| row.child(div().child(reason)),
            )
            .when(expanded, |row| {
                let lines = manager.recent_log(key);
                let log = lines[lines.len().saturating_sub(100)..].join("\n");
                row.child(
                    div()
                        .id(element_id("settings-lsp-log-lines", id))
                        .test_support()
                        .overflow_scroll()
                        .max_h(ij_px(tokens.comment_line_height() * 8, cx))
                        .border_1()
                        .border_color(tokens.grid_color())
                        .p(ij_px(tokens.label_gap(), cx))
                        .text_size(ui_font(tokens.comment_font_size_offset(), cx))
                        .child(log),
                )
                .child(
                    div().flex().child(
                        PushButton::new(element_id("settings-lsp-refresh", id), "Refresh Log")
                            .on_click(cx.listener(|_, _, _, cx| cx.notify())),
                    ),
                )
            })
            .into_any_element()
    }
}

impl Render for ProjectServers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut servers: Vec<_> = self
            .monitor
            .manager
            .read(cx)
            .servers()
            .filter(|(key, _)| key.root() == self.root)
            .collect();
        servers.sort_by_key(|(key, _)| *key);
        div()
            .flex()
            .flex_col()
            .gap(ij_px(cx.ij_tokens().settings().row_gap(), cx))
            .child(group_title("Current Project", cx))
            .child(
                div()
                    .text_ellipsis()
                    .text_color(cx.ij_tokens().text().info_foreground())
                    .child(self.root.display().to_string()),
            )
            .when(servers.is_empty(), |panel| {
                panel.child("No language servers have started for this project.")
            })
            .children(
                servers
                    .into_iter()
                    .map(|(key, status)| self.row(key, status, cx)),
            )
    }
}

// Some servers return a serialized build report or repeat their own name
// in the version field. Keep the status visible even with a long report.
fn display_version(id: &str, raw: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Report {
        #[serde(rename = "Version", alias = "version")]
        version: String,
    }
    let raw = raw.trim();
    let report = raw
        .starts_with('{')
        .then(|| serde_json::from_str::<Report>(raw).ok());
    let version = match &report {
        Some(Some(report)) => report.version.trim(),
        Some(None) => return String::new(),
        None => raw,
    };
    let version = version
        .strip_prefix(id)
        .and_then(|s| s.strip_prefix(" version "))
        .unwrap_or(version)
        .split_whitespace()
        .next()
        .unwrap_or("");
    if version.is_empty() || version.len() > 40 {
        return String::new();
    }
    format!(" {version}")
}

#[cfg(test)]
mod tests {
    use super::display_version;
    #[test]
    fn server_version_labels_keep_the_status_visible() {
        assert_eq!(
            display_version("gopls", r#"{"GoVersion":"go1.25","Version":"v0.20.0"}"#),
            " v0.20.0"
        );
        assert_eq!(
            display_version("clangd", "clangd version 23.1.7 linux"),
            " 23.1.7"
        );
        assert_eq!(display_version("typescript", "7.1.2"), " 7.1.2");
        assert_eq!(display_version("unknown", "{}"), "");
    }
}
