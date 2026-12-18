//! Settings › HTTP Proxy reaches the marketplace's HTTP agent and the tool
//! downloads. Alone in its binary: the proxy is process-wide.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use settings::{ProxyMode, SettingsPage};

#[gpui_kit::test]
async fn the_http_proxy_reaches_the_marketplace_and_downloads(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    setup(cx, Some(path.clone()));
    let (window, dialog) = open(cx, SettingsPage::HttpProxy).await;
    click(cx, window, "settings-proxy-manual");
    type_into(cx, window, &dialog, "settings-proxy-host", "proxy.local");
    type_into(cx, window, &dialog, "settings-proxy-port", "3128");
    type_into(
        cx,
        window,
        &dialog,
        "settings-proxy-no-proxy",
        "*.corp.example",
    );
    click(cx, window, "settings-proxy-auth");
    type_into(cx, window, &dialog, "settings-proxy-login", "me");
    type_into(cx, window, &dialog, "settings-proxy-password", "secret");
    apply(cx, window);
    assert_eq!(saved(cx).proxy.mode, ProxyMode::Manual);
    // What the marketplace's HTTP agent is given.
    assert_eq!(
        plugin_host::marketplace::proxy_url_for("https://github.com/x/releases"),
        Some("http://me:secret@proxy.local:3128".to_owned())
    );
    assert_eq!(
        plugin_host::marketplace::proxy_url_for("https://plugins.corp.example/index.json"),
        None
    );
    assert_eq!(
        toolchain::curl_proxy_args(),
        [
            "--proxy",
            "http://me:secret@proxy.local:3128",
            "--noproxy",
            "*.corp.example"
        ]
    );
    // The password stays out of the file without "Remember".
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("secret"), "{text}");

    click(cx, window, "settings-proxy-none");
    apply(cx, window);
    assert_eq!(
        plugin_host::marketplace::proxy_url_for("https://github.com/x"),
        None
    );
    assert_eq!(toolchain::curl_proxy_args(), ["--proxy", ""]);
}
