//! Appearance & Behavior › System Settings › HTTP Proxy (`ProxySettingsUi`):
//! No proxy, Auto-detect, or a manual HTTP proxy with its "No proxy for"
//! hosts and an optional login. The plugin marketplace's HTTP agent and the
//! tool downloads go through it.

use std::sync::{Arc, RwLock};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use plugin_host::marketplace::ProxySetting;
use toolchain::DownloadProxy;

use crate::dialog::SettingsDialog;
use crate::sections::{ProxyMode, ProxySettings};
use crate::widgets::{
    CheckBox, PushButton, RadioButton, check_row, comment, field_row, group_title, indented_rows,
    line, text_field,
};

/// The proxy settings the HTTP clients read before each request.
static CURRENT: RwLock<Option<Arc<ProxySettings>>> = RwLock::new(None);

/// Makes `settings` the proxy of the marketplace and of tool downloads.
pub(crate) fn install(settings: &ProxySettings) {
    {
        let mut current = CURRENT.write().unwrap_or_else(|error| error.into_inner());
        if current.as_deref() == Some(settings) {
            return;
        }
        *current = Some(Arc::new(settings.clone()));
    }
    plugin_host::marketplace::set_proxy_resolver(|| {
        CURRENT
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .as_deref()
            .map_or(ProxySetting::Environment, marketplace_proxy)
    });
    toolchain::set_download_proxy(download_proxy(settings));
}

/// The marketplace's view of `settings`.
pub fn marketplace_proxy(settings: &ProxySettings) -> ProxySetting {
    match settings.mode {
        ProxyMode::None => ProxySetting::Direct,
        ProxyMode::AutoDetect => ProxySetting::Environment,
        ProxyMode::Manual => match settings.manual_url() {
            Some(url) => ProxySetting::ManualExcept {
                url,
                no_proxy: settings.no_proxy_hosts(),
            },
            None => ProxySetting::Direct,
        },
    }
}

/// The tool downloads' view of `settings`.
pub fn download_proxy(settings: &ProxySettings) -> DownloadProxy {
    match settings.mode {
        ProxyMode::None => DownloadProxy::Direct,
        ProxyMode::AutoDetect => DownloadProxy::Environment,
        ProxyMode::Manual => match settings.manual_url() {
            Some(url) => DownloadProxy::Manual {
                url,
                no_proxy: settings.no_proxy_hosts(),
            },
            None => DownloadProxy::Direct,
        },
    }
}

/// The text fields of the page, by input id.
pub(crate) const HOST: &str = "settings-proxy-host";
pub(crate) const PORT: &str = "settings-proxy-port";
pub(crate) const NO_PROXY: &str = "settings-proxy-no-proxy";
pub(crate) const LOGIN: &str = "settings-proxy-login";
pub(crate) const PASSWORD: &str = "settings-proxy-password";

impl SettingsDialog {
    pub(crate) fn create_proxy_inputs(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        let proxy = self.pending.proxy.clone();
        self.text_input(HOST, &proxy.host, window, cx, |settings, text| {
            settings.proxy.host = text.trim().to_owned();
        });
        self.text_input(
            PORT,
            &proxy.port.to_string(),
            window,
            cx,
            |settings, text| {
                if let Ok(port) = text.trim().parse::<u16>() {
                    settings.proxy.port = port;
                }
            },
        );
        self.text_input(NO_PROXY, &proxy.no_proxy, window, cx, |settings, text| {
            settings.proxy.no_proxy = text.to_owned();
        });
        self.text_input(LOGIN, &proxy.login, window, cx, |settings, text| {
            settings.proxy.login = text.to_owned();
        });
        self.text_input(PASSWORD, &proxy.password, window, cx, |settings, text| {
            settings.proxy.password = text.to_owned();
        });
        if let Some(input) = self.input(PASSWORD) {
            input.update(cx, |input, cx| input.set_masked(true, window, cx));
        }
    }

    /// Only clear credentials here. Opting in and entering the masked
    /// password remain on the HTTP Proxy page.
    pub(crate) fn render_passwords(&self, cx: &mut Context<Self>) -> AnyElement {
        let proxy = &self.pending.proxy;
        let empty = proxy.password.is_empty();
        let status = if empty {
            "No HTTP proxy password is configured."
        } else if proxy.remember_password {
            "The HTTP proxy password is saved in plain text in settings.toml."
        } else {
            "The HTTP proxy password is kept in memory for this session."
        };
        let gap = ij_px(cx.ij_tokens().settings().row_gap(), cx);
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(group_title("HTTP Proxy", cx))
            .child(status)
            .child(line(
                PushButton::new("settings-forget-password", "Forget Password")
                    .disabled(empty && !proxy.remember_password)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pending.proxy.remember_password = false;
                        this.pending.proxy.password.clear();
                        if let Some(input) = this.input(PASSWORD) {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        cx.notify();
                    })),
            ))
            .child(comment(
                &["Apply or OK clears the password from the session and settings file."],
                cx,
            ))
            .child(line(
                PushButton::new("settings-open-proxy", "Configure HTTP Proxy…").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.select_page(crate::SettingsPage::HttpProxy, cx)
                    }),
                ),
            ))
            .into_any_element()
    }

    pub(crate) fn render_proxy(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let proxy = &self.pending.proxy;
        let manual = proxy.mode == ProxyMode::Manual;
        let auth = manual && proxy.authentication;
        let gap = ij_px(tokens.row_gap(), cx);
        let port_width = ij_px(tokens.combo_width(), cx) / 2.;
        let radio = |id: &'static str, label: &'static str, mode: ProxyMode| {
            check_row(cx).child(
                RadioButton::new(id, label)
                    .checked(proxy.mode == mode)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pending.proxy.mode = mode;
                        cx.notify();
                    })),
            )
        };
        let label = |text: &'static str, enabled: bool| {
            field_row(cx)
                .whitespace_nowrap()
                .when(!enabled, |this| {
                    this.text_color(cx.ij_tokens().text().disabled_foreground())
                })
                .child(text)
        };
        let field = |id: &'static str, width: Option<gpui_kit::Pixels>, enabled: bool| {
            field_row(cx).child(
                div()
                    .map(|this| match width {
                        Some(width) => this.flex_none().w(width),
                        None => this.flex_1().min_w_0(),
                    })
                    .children(
                        self.input(id)
                            .map(|input| text_field(input, id, enabled, cx)),
                    ),
            )
        };
        // Labels in one column, their fields filling the other (the DSL's
        // label cells share a width).
        let columns = |labels: Vec<gpui_kit::Div>, fields: Vec<gpui_kit::Div>| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(ij_px(tokens.label_gap(), cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(gap)
                        .children(labels),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(gap)
                        .children(fields),
                )
        };
        let manual_fields = columns(
            vec![
                label("Host name:", manual),
                label("Port number:", manual),
                label("No proxy for:", manual),
            ],
            vec![
                field(HOST, None, manual),
                field(PORT, Some(port_width), manual),
                div()
                    .flex()
                    .flex_col()
                    .child(field(NO_PROXY, None, manual))
                    .child(comment(&["Example: *.domain.com, 192.168.*"], cx)),
            ],
        );
        let login_fields = columns(
            vec![label("Login:", auth), label("Password:", auth)],
            vec![
                field(LOGIN, None, auth),
                field(PASSWORD, None, auth),
                check_row(cx).child(
                    CheckBox::new("settings-proxy-remember")
                        .label("Remember in settings.toml (plain text)")
                        .checked(proxy.remember_password)
                        .disabled(!auth)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.pending.proxy.remember_password = *checked;
                            cx.notify();
                        })),
                ),
            ],
        );
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(radio("settings-proxy-none", "No proxy", ProxyMode::None))
            .child(radio(
                "settings-proxy-auto",
                "Auto-detect proxy settings",
                ProxyMode::AutoDetect,
            ))
            .child(indented_rows(cx).child(comment(
                &["Uses HTTPS_PROXY, HTTP_PROXY, ALL_PROXY and NO_PROXY from the environment"],
                cx,
            )))
            .child(radio(
                "settings-proxy-manual",
                "Manual proxy configuration",
                ProxyMode::Manual,
            ))
            .child(
                indented_rows(cx)
                    .child(manual_fields)
                    .child(
                        check_row(cx).child(
                            CheckBox::new("settings-proxy-auth")
                                .label("Proxy authentication")
                                .checked(proxy.authentication)
                                .disabled(!manual)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.pending.proxy.authentication = *checked;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(indented_rows(cx).child(login_fields)),
            )
            .child(div().pt(ij_px(tokens.group_gap(), cx)).child(comment(
                &["Used by the plugin repository and by tool downloads."],
                cx,
            )))
            .into_any_element()
    }
}

/// The element id of a dynamic control, `prefix-key`.
pub(crate) fn element_id(prefix: &str, key: &str) -> SharedString {
    format!("{prefix}-{key}").into()
}
