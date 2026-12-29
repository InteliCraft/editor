//! Runtime controls on the language servers page use the dialog's project.
mod common;

use common::{click, open, setup, win};
use gpui_kit::{AppContext as _, Global, TestAppContext, test::TestWindowExt as _};
use lang_lsp::{LspServerConfig, LspServerManager, ServerKey};
use settings::SettingsPage;

struct Restarted(ServerKey);
impl Global for Restarted {}

#[gpui_kit::test]
async fn project_server_controls_show_logs_and_restart_only_this_root(cx: &mut TestAppContext) {
    setup(cx, None);
    let manager = cx.new(|_| LspServerManager::new());
    manager.update(cx, |manager, cx| {
        for (root, id) in [("/one", "fake"), ("/two", "another")] {
            manager.register_config(LspServerConfig::new(id, "missing"));
            manager.unavailable(
                ServerKey::new(id, root),
                "Executable unavailable".into(),
                cx,
            );
        }
    });
    cx.update(|cx| {
        settings::set_language_server_monitor(
            manager,
            |_, _| Some("/one".into()),
            |key, cx| cx.set_global(Restarted(key.clone())),
            cx,
        );
    });
    let (window, _) = open(cx, SettingsPage::LanguageServers).await;
    click(cx, window, "settings-lsp-log-fake");
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-lsp-log-lines-fake").is_some());
        assert!(window.try_find("settings-lsp-log-another").is_none());
    });
    click(cx, window, "settings-lsp-refresh-fake");
    click(cx, window, "settings-lsp-restart-fake");
    cx.read(|cx| assert_eq!(cx.global::<Restarted>().0, ServerKey::new("fake", "/one")));
}
