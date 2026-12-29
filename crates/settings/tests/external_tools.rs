mod common;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use settings::SettingsPage;

#[gpui_kit::test]
async fn paths_and_tools_are_pending_until_apply(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::PathVariables).await;
    click(cx, window, "tools-add");
    win(cx, window, |window, cx| {
        window.input("BIN", cx);
        window.click("tool-input-1", cx);
        window.input("/opt/tools", cx);
        window.click("tool-save", cx);
    });
    cx.run_until_parked();
    assert!(saved(cx).path_variables.is_empty());
    dialog.update(cx, |dialog, cx| {
        assert_eq!(dialog.pending().path_variables["BIN"], "/opt/tools");
        dialog.select_page(SettingsPage::ExternalTools, cx);
    });
    click(cx, window, "tools-add");
    win(cx, window, |window, cx| {
        window.input("Check", cx);
        window.click("tool-input-1", cx);
        window.input("$BIN$/check", cx);
        window.click("tool-input-2", cx);
        window.input("$FilePath$", cx);
        window.click("tool-save", cx);
    });
    cx.run_until_parked();
    apply(cx, window);
    let settings = saved(cx);
    assert_eq!(settings.path_variables["BIN"], "/opt/tools");
    assert_eq!(settings.external_tools["Check"].program, "$BIN$/check");
    assert_eq!(settings.external_tools["Check"].arguments, "$FilePath$");
    click(cx, window, "tool-remove-Check");
    apply(cx, window);
    assert!(saved(cx).external_tools.is_empty());
}
