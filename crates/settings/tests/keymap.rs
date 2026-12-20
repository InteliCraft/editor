//! UI integration tests of Settings › Keymap: duplicating a keymap, adding a
//! shortcut through the Keyboard Shortcut dialog, conflicts, the copy made
//! when a bundled keymap is edited, a restart, and Find Actions by Shortcut.

use std::{cell::RefCell, rc::Rc};

use actions::{
    ActionRegistry, ActionSpec, ActiveKeymap, KeymapKind, KeymapManager, Shortcut,
    display_shortcut, handle_run_action, install_active_keymap, install_keymap,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement,
    Render, TestAppContext, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use settings::{KeymapPanel, SettingsDialog, SettingsPage, keyboard_shortcut};

/// Starts the layers the dialog needs, with a keymap manager saving to
/// `dir` and actions that record when they run.
fn setup(cx: &mut TestAppContext, dir: &std::path::Path) -> Rc<RefCell<Vec<String>>> {
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        let library = actions::KeymapLibrary::bundled().unwrap();
        install_keymap(&library.resolve("Default for KDE").unwrap(), cx);
        settings::init_with_path(None, cx);
        let mut manager = KeymapManager::new("Default for KDE").unwrap();
        assert!(manager.load_config(dir).is_empty());
        cx.set_global(manager);
        install_active_keymap(cx).unwrap();
        let registry = ActionRegistry::global_mut(cx);
        for (id, text, menu) in [
            ("GotoAction", "Find Action…", ["Help", ""]),
            ("GotoFile", "File…", ["Navigate", ""]),
            ("Sample.Greet", "Greet", ["Tools", ""]),
        ] {
            registry.register(ActionSpec::new(id, text));
            registry.set_group_path(id, menu.into_iter().filter(|part| !part.is_empty()));
            let ran = ran.clone();
            registry.on_run(id, move |_, _| ran.borrow_mut().push(id.to_string()));
        }
    });
    ran
}

/// A stand-in for the workspace root: it routes `RunAction`.
struct Root {
    focus: FocusHandle,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .size_full()
            .track_focus(&self.focus)
            .on_action(handle_run_action)
    }
}

fn bounds() -> Option<WindowBounds> {
    Some(WindowBounds::Windowed(Bounds::new(
        Default::default(),
        size(px(1100.), px(800.)),
    )))
}

async fn open_settings(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<KeymapPanel>) {
    let (handle, dialog) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: bounds(),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| SettingsDialog::new(SettingsPage::Keymap, window, cx)),
            )
        })
        .await
        .unwrap();
    let panel = cx.read(|cx| dialog.read(cx).keymap_panel().clone());
    win(cx, handle, |window, cx| window.render_frame(cx));
    (handle, panel)
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

fn shortcut(text: &str) -> Shortcut {
    keyboard_shortcut(text).unwrap()
}

fn shown(panel: &Entity<KeymapPanel>, id: &str, cx: &mut TestAppContext) -> Vec<String> {
    cx.read(|cx| {
        panel
            .read(cx)
            .shortcuts(id)
            .iter()
            .map(display_shortcut)
            .collect()
    })
}

#[gpui_kit::test]
async fn duplicate_add_shortcut_and_the_shortcut_runs_the_action(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let ran = setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;

    // Duplicate… edits the copy's name in place; Enter saves it.
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| panel.start_duplicate(window, cx));
        window.render_frame(cx);
    });
    let name = cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(
            panel.info().as_deref(),
            Some("Enter to save, Esc to cancel")
        );
        panel.name_input().unwrap().read(cx).value().to_string()
    });
    assert_eq!(name, "KDE copy");
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| panel.stop_name_edit(window, cx));
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(panel.selected_keymap(), "KDE copy");
        assert!(panel.is_custom("KDE copy"));
        assert_eq!(panel.info().as_deref(), Some("Based on KDE keymap"));
    });

    // Add Keyboard Shortcut on the action: record Ctrl+Alt+Shift+G, OK.
    let dialog = win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.select_action("Sample.Greet", cx);
            panel.add_keyboard_shortcut(window, cx).unwrap()
        })
    });
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("keyboard-shortcut-dialog").is_some());
        window.press("ctrl-alt-shift-g", cx);
    });
    cx.read(|cx| {
        assert_eq!(
            dialog.read(cx).shortcut(),
            Some(shortcut("shift ctrl alt G"))
        );
        assert!(dialog.read(cx).conflicts().is_empty());
    });
    win(cx, handle, |window, cx| {
        window.click("keyboard-shortcut-ok", cx)
    });
    cx.run_until_parked();
    assert_eq!(shown(&panel, "Sample.Greet", cx), ["Ctrl+Alt+Shift+G"]);

    // Nothing is bound until Apply.
    assert!(cx.read(|cx| panel.read(cx).is_modified(cx)));
    win(cx, handle, |_, cx| {
        panel.update(cx, |panel, cx| panel.apply(cx))
    });
    cx.read(|cx| {
        assert!(!panel.read(cx).is_modified(cx));
        assert_eq!(ActiveKeymap::get(cx).unwrap().name(), "KDE copy");
    });

    // The shortcut runs the action.
    let (root_window, root) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: bounds(),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Root {
                        focus: cx.focus_handle(),
                    })
                },
            )
        })
        .await
        .unwrap();
    win(cx, root_window, |window, cx| {
        let focus = root.read(cx).focus.clone();
        window.focus(&focus, cx);
        window.press("ctrl-alt-shift-g", cx);
    });
    cx.run_until_parked();
    assert_eq!(*ran.borrow(), ["Sample.Greet"]);

    // The keymap file is IntelliJ's format, with its parent.
    let xml = std::fs::read_to_string(dir.path().join("keymaps/KDE copy.xml")).unwrap();
    assert!(xml.contains("parent=\"Default for KDE\""), "{xml}");
    assert!(
        xml.contains("first-keystroke=\"shift ctrl alt G\""),
        "{xml}"
    );
}

#[gpui_kit::test]
async fn conflicts_are_listed_and_removed_on_request(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;

    let dialog = win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.select_action("GotoAction", cx);
            panel.add_keyboard_shortcut(window, cx).unwrap()
        })
    });
    // The action's own shortcut is shown first, and is no conflict.
    cx.read(|cx| {
        assert_eq!(dialog.read(cx).shortcut(), Some(shortcut("ctrl shift A")));
        assert!(dialog.read(cx).conflicts().is_empty());
    });
    // Ctrl+Shift+N belongs to Go to File….
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.press("ctrl-shift-n", cx);
        window.render_frame(cx);
        assert!(window.try_find("keyboard-shortcut-conflicts").is_some());
    });
    cx.read(|cx| {
        let conflicts = dialog.read(cx).conflicts();
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        // The keymap tree shows the action's own text, not the menu's
        // "File…", under IntelliJ's group of the Navigate menu.
        assert_eq!(conflicts[0].text(), "Go to File…");
        assert_eq!(
            conflicts[0].group().map(|group| group.as_ref()),
            Some("Main Menu | Navigate | Goto by Name Actions")
        );
    });

    // OK asks; Remove takes the shortcut from Go to File….
    win(cx, handle, |window, cx| {
        window.click("keyboard-shortcut-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("keymap-conflict-warning").is_some());
        window.click("keymap-conflict-remove", cx);
    });
    cx.run_until_parked();
    assert_eq!(
        shown(&panel, "GotoAction", cx),
        ["Ctrl+Shift+A", "Ctrl+Shift+N"]
    );
    assert!(shown(&panel, "GotoFile", cx).is_empty());
    // The bundled keymap was copied first.
    cx.read(|cx| assert_eq!(panel.read(cx).selected_keymap(), "KDE copy"));

    // Keep leaves the other assignment.
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.select_action("Sample.Greet", cx);
            panel.add_keyboard_shortcut(window, cx).unwrap();
        });
        window.render_frame(cx);
        window.press("ctrl-shift-a", cx);
        window.click("keyboard-shortcut-ok", cx);
        window.render_frame(cx);
        window.click("keymap-conflict-keep", cx);
    });
    cx.run_until_parked();
    assert_eq!(shown(&panel, "Sample.Greet", cx), ["Ctrl+Shift+A"]);
    assert_eq!(
        shown(&panel, "GotoAction", cx),
        ["Ctrl+Shift+A", "Ctrl+Shift+N"]
    );
}

#[gpui_kit::test]
async fn editing_a_bundled_keymap_makes_a_copy_and_a_restart_keeps_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(panel.selected_keymap(), "Default for KDE");
        assert!(!panel.is_custom("Default for KDE"));
        // The default keymap's group first, the user's under their parent.
        assert_eq!(panel.keymap_names()[0], "Default for KDE");
    });

    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.remove_shortcut(&"GotoAction".into(), &shortcut("ctrl shift A"), window, cx);
        });
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(panel.selected_keymap(), "KDE copy");
        assert!(panel.shortcuts("GotoAction").is_empty());
        let names = panel.keymap_names();
        let kde = names.iter().position(|n| n == "Default for KDE").unwrap();
        assert_eq!(names[kde + 1], "KDE copy");
    });
    // A second edit stays in the copy.
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.add_shortcut(&"GotoFile".into(), shortcut("ctrl P"), false, window, cx);
        });
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(panel.custom_keymaps().len(), 1);
        assert_eq!(panel.selected_keymap(), "KDE copy");
    });

    // Cancel drops the copy: a new panel shows the saved state.
    let (_, fresh) = open_settings(cx).await;
    cx.read(|cx| {
        assert_eq!(fresh.read(cx).selected_keymap(), "Default for KDE");
        assert!(fresh.read(cx).custom_keymaps().is_empty());
    });

    win(cx, handle, |_, cx| {
        panel.update(cx, |panel, cx| panel.apply(cx))
    });

    // A restart reads the keymap and the choice back.
    cx.update(|cx| {
        let mut manager = KeymapManager::new("Default for KDE").unwrap();
        assert!(manager.load_config(dir.path()).is_empty());
        assert_eq!(manager.kind("KDE copy"), Some(&KeymapKind::Custom));
        cx.set_global(manager);
        install_active_keymap(cx).unwrap();
        assert_eq!(ActiveKeymap::get(cx).unwrap().name(), "KDE copy");
    });
    let (_, restarted) = open_settings(cx).await;
    assert_eq!(
        shown(&restarted, "GotoFile", cx),
        ["Ctrl+Shift+N", "Ctrl+P"]
    );
    cx.read(|cx| {
        let panel = restarted.read(cx);
        assert_eq!(panel.selected_keymap(), "KDE copy");
        assert!(panel.shortcuts("GotoAction").is_empty());
    });

    // Restore Defaults, then Delete, from the copy.
    win(cx, handle, |window, cx| {
        restarted.update(cx, |panel, cx| {
            panel.restore_defaults(cx);
            assert_eq!(panel.shortcuts("GotoAction"), [shortcut("ctrl shift A")]);
            panel.delete_selected(window, cx);
            assert_eq!(panel.selected_keymap(), "Default for KDE");
            assert!(panel.custom_keymaps().is_empty());
        });
    });
}

#[gpui_kit::test]
async fn find_actions_by_shortcut_and_by_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;

    let popup = win(cx, handle, |window, cx| {
        let popup = panel.update(cx, |panel, cx| {
            panel.find_by_shortcut(gpui_kit::point(px(600.), px(100.)), window, cx)
        });
        window.render_frame(cx);
        assert!(window.try_find("keymap-find-shortcut").is_some());
        window.press("ctrl-shift-n", cx);
        popup
    });
    cx.read(|cx| {
        assert_eq!(popup.read(cx).shortcut(), Some(shortcut("ctrl shift N")));
        let panel = panel.read(cx);
        assert_eq!(panel.shortcut_filter(), Some(&shortcut("ctrl shift N")));
        let rows = panel.matching_actions(cx);
        assert!(
            rows.iter().any(|(text, _)| text == "Go to File…"),
            "{rows:?}"
        );
        assert!(!rows.iter().any(|(text, _)| text == "Find Action…"));
        // The tree opens the groups with matches.
        let visible = panel.visible_rows();
        assert!(visible.iter().any(|(text, _)| text == "Main Menu"));
        assert!(visible.iter().any(|(text, _)| text == "Go to File…"));
    });
    // Escape twice closes the popup; the filter stays.
    win(cx, handle, |window, cx| {
        window.press("escape", cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("keymap-find-shortcut").is_none());
    });
    cx.read(|cx| assert!(panel.read(cx).shortcut_filter().is_some()));

    // Typing in the search clears the shortcut filter.
    let search = cx.read(|cx| panel.read(cx).search_input().clone());
    win(cx, handle, |window, cx| {
        search.update(cx, |input, cx| {
            let len = input.value().len();
            input.set_selected_range(0..len, cx);
            input.replace("find act".to_owned(), window, cx);
        });
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert!(panel.shortcut_filter().is_none());
        let rows = panel.matching_actions(cx);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "Find Action…");
        assert_eq!(rows[0].1, "Ctrl+Shift+A");
    });
}

#[gpui_kit::test]
async fn a_shortcut_the_desktop_grabs_is_warned_about(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    cx.update(|cx| {
        let grabbed = actions::KeyStroke::parse("control alt shift G").unwrap();
        let mut shortcuts = actions::kde_defaults();
        shortcuts.push((grabbed, "Test Grab".into()));
        cx.set_global(actions::DesktopShortcuts::new("KDE", shortcuts));
    });
    let (handle, panel) = open_settings(cx).await;

    let dialog = win(cx, handle, |window, cx| {
        let dialog = panel.update(cx, |panel, cx| {
            panel.select_action("Sample.Greet", cx);
            panel.add_keyboard_shortcut(window, cx).unwrap()
        });
        window.render_frame(cx);
        // KDE locks the session on Ctrl+Alt+L.
        window.press("ctrl-alt-l", cx);
        dialog
    });
    cx.read(|cx| {
        let line = dialog.read(cx).desktop_conflict().unwrap();
        assert_eq!(line.text(), "Lock Session");
        assert_eq!(
            line.group().map(|group| group.as_ref()),
            Some("KDE shortcuts")
        );
    });

    // A keystroke only the desktop has: listed, but OK does not ask about
    // removing other assignments, as there are none.
    win(cx, handle, |window, cx| {
        window.press("ctrl-alt-shift-g", cx);
        window.render_frame(cx);
        assert!(window.try_find("keyboard-shortcut-conflicts").is_some());
    });
    cx.read(|cx| {
        let conflicts = dialog.read(cx).conflicts();
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(conflicts[0].text(), "Test Grab");
    });
    win(cx, handle, |window, cx| {
        window.click("keyboard-shortcut-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("keymap-conflict-warning").is_none());
    });
    cx.run_until_parked();
    assert_eq!(shown(&panel, "Sample.Greet", cx), ["Ctrl+Alt+Shift+G"]);
}

/// The actions the tree tests register on top of [`setup`]'s, to fill
/// Main Menu › Navigate as IntelliJ groups it.
fn register_navigate(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        for (id, text) in [
            ("Back", "Back"),
            ("Forward", "Forward"),
            ("SearchEverywhere", "Search Everywhere"),
            ("GotoClass", "Class…"),
            ("GotoLine", "Line:Column…"),
            ("GotoDeclaration", "Declaration or Usages"),
        ] {
            registry.register(ActionSpec::new(id, text));
            registry.set_group_path(id, ["Navigate"]);
        }
    });
}

#[gpui_kit::test]
async fn navigate_is_grouped_as_intellij_groups_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    register_navigate(cx);
    let (handle, panel) = open_settings(cx).await;
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.set_group_expanded("Main Menu", true, cx);
            panel.set_group_expanded("Main Menu | Navigate", true, cx);
            panel.set_group_expanded("Main Menu | Navigate | Goto by Name Actions", true, cx);
        });
        window.render_frame(cx);
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        let outline = panel.visible_outline();
        let start = outline
            .iter()
            .position(|(_, text)| text == "Navigate")
            .unwrap();
        let navigate: Vec<(usize, &str)> = outline[start..]
            .iter()
            .take_while(|(depth, text)| *depth > 1 || text == "Navigate")
            .map(|(depth, text)| (*depth, text.as_ref()))
            .collect();
        assert_eq!(
            navigate,
            [
                (1, "Navigate"),
                (2, "Back"),
                (2, "Forward"),
                (2, "-"),
                (2, "Search Everywhere"),
                (2, "-"),
                (2, "Goto by Name Actions"),
                (3, "Go to Class…"),
                (3, "Go to File…"),
                (2, "Go to Line:Column…"),
                (2, "-"),
                // A group with one of its actions registered shows; the
                // groups with none (Goto Error/Bookmark Actions) do not.
                (2, "Goto by Reference Actions"),
            ]
        );
        assert_eq!(
            panel.group_path("GotoFile").as_deref(),
            Some("Main Menu | Navigate | Goto by Name Actions")
        );
        // An action IntelliJ's groups do not list stays under its menu.
        assert_eq!(
            panel.group_path("Sample.Greet").as_deref(),
            Some("Main Menu | Tools")
        );
        // Separators are rows of the whole tree only.
        assert!(
            panel
                .visible_rows()
                .iter()
                .all(|(text, _)| !text.is_empty())
        );
    });
    // A search lists matches without separators.
    win(cx, handle, |window, cx| {
        let search = panel.read(cx).search_input().clone();
        search.update(cx, |search, cx| search.replace("o".to_owned(), window, cx));
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let outline = panel.read(cx).visible_outline();
        assert!(outline.iter().all(|(_, text)| text != "-"), "{outline:?}");
        assert!(outline.iter().any(|(_, text)| text == "Go to File…"));
    });
}

#[gpui_kit::test]
async fn mouse_shortcuts_read_as_intellij_writes_them(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    register_navigate(cx);
    let (_, panel) = open_settings(cx).await;
    // XWin and KDE bind Back to the fourth mouse button.
    let back = shown(&panel, "Back", cx);
    assert!(back.iter().any(|text| text == "Button 4 Click"), "{back:?}");
    let declaration = shown(&panel, "GotoDeclaration", cx);
    assert!(
        declaration.iter().any(|text| text == "Ctrl+Click"),
        "{declaration:?}"
    );
}

#[gpui_kit::test]
async fn the_plus_button_sets_keys_the_field_cannot_record(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;
    let dialog = win(cx, handle, |window, cx| {
        let dialog = panel.update(cx, |panel, cx| {
            panel.select_action("Sample.Greet", cx);
            panel.add_keyboard_shortcut(window, cx).unwrap()
        });
        window.render_frame(cx);
        // Both stroke fields have the button; the second one opens nothing
        // until "Second stroke:" is ticked.
        assert!(window.try_find("keyboard-shortcut-first-special").is_some());
        window.click("keyboard-shortcut-first-special", cx);
        window.render_frame(cx);
        dialog
    });
    let items = win(cx, handle, |window, cx| {
        let menu = ij_ui::open_context_menu_entity(window, cx).expect("the special keys menu");
        menu.read(cx).item_texts()
    });
    assert_eq!(
        items,
        [
            "Set Enter",
            "Set Escape",
            "Set Tab",
            "Set Ctrl+Tab",
            "Set Shift+Tab",
            "Set Ctrl+Shift+Tab"
        ]
    );
    win(cx, handle, |window, cx| {
        let stroke = match shortcut("TAB") {
            Shortcut::Keyboard(keyboard) => keyboard.first().clone(),
            _ => unreachable!(),
        };
        dialog.update(cx, |dialog, cx| {
            dialog.set_stroke(false, stroke, window, cx)
        });
    });
    cx.read(|cx| assert_eq!(dialog.read(cx).shortcut(), Some(shortcut("TAB"))));
}

#[gpui_kit::test]
async fn the_edit_menu_lists_what_intellij_lists(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;
    let items = win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| panel.select_action("GotoFile", cx));
        window.render_frame(cx);
        panel.update(cx, |panel, cx| panel.focus_tree(window, cx));
        window.press("enter", cx);
        window.render_frame(cx);
        let menu = ij_ui::open_context_menu_entity(window, cx).expect("the edit menu");
        menu.read(cx).item_texts()
    });
    assert_eq!(
        items,
        [
            "Add Keyboard Shortcut",
            "Add Mouse Shortcut",
            "Add Abbreviation",
            "Remove Ctrl+Shift+N"
        ]
    );
}

#[gpui_kit::test]
async fn revert_changes_drops_what_is_not_applied(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;
    cx.read(|cx| assert!(!panel.read(cx).is_modified(cx)));
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.select_action("Sample.Greet", cx);
            panel.add_shortcut(
                &"Sample.Greet".into(),
                shortcut("ctrl alt shift G"),
                false,
                window,
                cx,
            );
        });
        window.render_frame(cx);
        // The link shows beside the page's title once there are changes.
        assert!(window.try_find("settings-revert-changes").is_some());
        window.click("settings-revert-changes", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-revert-changes").is_none());
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert!(!panel.is_modified(cx));
        assert_eq!(panel.selected_keymap(), "Default for KDE");
        assert!(panel.shortcuts("Sample.Greet").is_empty());
    });
}

#[gpui_kit::test]
async fn a_reload_shows_new_actions_and_keeps_the_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    setup(cx, dir.path());
    let (handle, panel) = open_settings(cx).await;
    // An edit not applied yet, in the copy the edit made.
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.add_shortcut(
                &"Sample.Greet".into(),
                shortcut("ctrl alt shift G"),
                false,
                window,
                cx,
            );
        });
    });
    let copy = cx.read(|cx| panel.read(cx).selected_keymap().clone());
    assert_eq!(copy, "KDE copy");
    // What enabling a plugin while Settings is open does: an action more.
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        registry.register(ActionSpec::new("Sample.Later", "Arrived Later"));
        registry.set_group_path("Sample.Later", ["Tools"]);
    });
    win(cx, handle, |window, cx| {
        panel.update(cx, |panel, cx| panel.reload(window, cx));
    });
    cx.read(|cx| {
        let panel = panel.read(cx);
        assert_eq!(
            panel.group_path("Sample.Later").as_deref(),
            Some("Main Menu | Tools")
        );
        assert_eq!(panel.selected_keymap(), &copy);
        assert!(panel.is_custom(&copy));
        assert_eq!(
            panel.shortcuts("Sample.Greet"),
            [shortcut("ctrl alt shift G")]
        );
        assert!(panel.is_modified(cx));
    });
}
