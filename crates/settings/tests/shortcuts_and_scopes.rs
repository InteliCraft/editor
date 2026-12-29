//! Settings > Scopes, Quick Lists and Presentation Assistant.
mod common;

use actions::{ActionRegistry, ActionSpec};
use common::*;
use gpui_kit::TestAppContext;
use settings::SettingsPage;

#[gpui_kit::test]
async fn named_scope_can_be_used_directly_for_file_colors(cx: &mut TestAppContext) {
    setup(cx, None);
    let (window, dialog) = open(cx, SettingsPage::Scopes).await;
    type_into(cx, window, &dialog, "settings-scope-name", "Manual");
    type_into(cx, window, &dialog, "settings-scope-pattern", "docs/**");
    click(cx, window, "settings-scope-add");
    click(cx, window, "settings-scope-color-Manual");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.page()),
        SettingsPage::FileColors
    );
    apply(cx, window);
    let settings = saved(cx);
    assert_eq!(settings.scopes["Manual"], "docs/**");
    assert_eq!(settings.file_colors.rules.last().unwrap().scope, "Manual");
    assert_eq!(
        settings::UserSettings::parse(&settings.to_toml())
            .unwrap()
            .scopes,
        settings.scopes
    );
}

#[gpui_kit::test]
async fn adding_a_quick_list_registers_a_runnable_menu_and_removing_it_unregisters(
    cx: &mut TestAppContext,
) {
    setup(cx, None);
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        registry.register(ActionSpec::new("TestCommand", "Run Sample"));
        registry.on_run("TestCommand", |_, _| {});
    });
    let (window, dialog) = open(cx, SettingsPage::QuickLists).await;
    type_into(cx, window, &dialog, "settings-quick-list-name", "Demo");
    type_into(
        cx,
        window,
        &dialog,
        "settings-quick-list-search",
        "TestCommand",
    );
    click(cx, window, "settings-quick-add-TestCommand");
    assert!(!cx.read(|cx| actions::is_registered("QuickList.Demo", cx)));
    apply(cx, window);
    assert_eq!(saved(cx).quick_lists["Demo"], ["TestCommand"]);
    win(cx, window, |window, cx| {
        assert!(actions::run_action("QuickList.Demo", window, cx));
        let menu = ij_ui::open_context_menu_entity(window, cx).unwrap();
        assert_eq!(menu.read(cx).item_texts(), ["Run Sample"]);
    });
    win(cx, window, |window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        window.press("escape", cx);
    });
    click(cx, window, "settings-quick-remove-4-Demo-TestCommand");
    apply(cx, window);
    assert!(!cx.read(|cx| actions::is_registered("QuickList.Demo", cx)));
    assert!(saved(cx).quick_lists.is_empty());
}

#[gpui_kit::test]
async fn presentation_assistant_is_opt_in(cx: &mut TestAppContext) {
    setup(cx, None);
    assert!(!saved(cx).presentation_assistant);
    let (window, _) = open(cx, SettingsPage::PresentationAssistant).await;
    click(cx, window, "settings-presentation-assistant");
    apply(cx, window);
    assert!(saved(cx).presentation_assistant);
}
