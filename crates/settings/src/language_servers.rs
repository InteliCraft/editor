//! Languages & Frameworks › Language Servers lists registered servers.
//! Users can enable each server and override its executable. The application
//! updates the list with [`set_language_server_catalog`] as plugins change.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, Global, SharedString, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::widgets::{CheckBox, comment};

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
                    "A disabled server is not started; files of its languages get no code insight.",
                    "An empty executable runs the configured command, found on PATH.",
                ],
                cx,
            ))
            .into_any_element()
    }
}
