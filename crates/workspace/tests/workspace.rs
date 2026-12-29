//! UI integration tests of the main frame.

use std::cell::RefCell;
use std::rc::Rc;

use actions::{ActionRegistry, KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, Modifiers, TestAppContext, Window,
    WindowBounds, WindowOptions, px, size,
};
use ij_assets::icons;
use ij_theme::ActiveIjTheme as _;
use workspace::{
    EditorItem, LayoutStore, PlaceholderEditor, PlaceholderToolWindow, ProjectInfo,
    ToolWindowAnchor, ToolWindowDescriptor, Workspace,
};

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        let keymap = KeymapLibrary::bundled()
            .unwrap()
            .resolve(LINUX_DEFAULT_KEYMAP)
            .unwrap();
        install_keymap(&keymap, cx);
        workspace::init(cx);
    });
}

fn tool_windows() -> Vec<ToolWindowDescriptor> {
    vec![
        ToolWindowDescriptor::new(
            "Project",
            "Project",
            icons::toolwindows::PROJECT,
            ToolWindowAnchor::Left,
            PlaceholderToolWindow::factory("Project"),
        )
        .default_visible(true),
        ToolWindowDescriptor::new(
            "Run",
            "Run",
            icons::toolwindows::RUN,
            ToolWindowAnchor::Bottom,
            PlaceholderToolWindow::factory("Run"),
        ),
        ToolWindowDescriptor::new(
            "Terminal",
            "Terminal",
            icons::toolwindows::PROBLEMS,
            ToolWindowAnchor::Bottom,
            PlaceholderToolWindow::factory("Terminal"),
        ),
    ]
}

async fn open(
    cx: &mut TestAppContext,
    store: Option<LayoutStore>,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let (handle, workspace) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1280.), px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut workspace = Workspace::new(
                            ProjectInfo::new("intelicraft", "/tmp/intelicraft-test").branch("main"),
                            store.clone(),
                            window,
                            cx,
                        );
                        for descriptor in tool_windows() {
                            workspace.register_tool_window(descriptor, window, cx);
                        }
                        workspace
                    })
                },
            )
        })
        .await
        .expect("open test window");
    (handle, workspace)
}

fn placeholder(title: &str, cx: &mut gpui_kit::App) -> Rc<dyn EditorItem> {
    let title = title.to_owned();
    Rc::new(cx.new(|cx| {
        PlaceholderEditor::new(title.clone(), cx)
            .icon(icons::file_types::TEXT)
            .path(["intelicraft", "src", title.as_str()])
    }))
}

#[gpui_kit::test]
async fn stripe_click_toggles_the_tool_window(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    let visible = |cx: &mut TestAppContext, id: &str| {
        cx.read(|cx| workspace.read(cx).tool_windows().read(cx).is_visible(id))
    };
    assert!(visible(cx, "Project"));
    assert!(!visible(cx, "Run"));

    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stripe-Run", cx);
    });
    assert!(visible(cx, "Run"));

    // One tool window per side: Terminal replaces Run.
    win(cx, handle, |window, cx| window.click("stripe-Terminal", cx));
    assert!(visible(cx, "Terminal"));
    assert!(!visible(cx, "Run"));

    win(cx, handle, |window, cx| window.click("stripe-Project", cx));
    assert!(!visible(cx, "Project"));
}

#[gpui_kit::test]
async fn alt_1_activates_then_hides_project(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stripe-Project", cx);
    });
    let visible = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            workspace
                .read(cx)
                .tool_windows()
                .read(cx)
                .is_visible("Project")
        })
    };
    assert!(!visible(cx));

    win(cx, handle, |window, cx| window.press("alt-1", cx));
    assert!(visible(cx));
    ws(cx, handle, &workspace, |workspace, window, cx| {
        let manager = workspace.tool_windows().read(cx);
        assert!(manager.is_active("Project", window, cx));
    });

    win(cx, handle, |window, cx| window.press("alt-1", cx));
    assert!(!visible(cx));
}

#[gpui_kit::test]
async fn escape_in_a_tool_window_focuses_the_editor(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.press("alt-4", cx);
    });
    ws(cx, handle, &workspace, |workspace, window, cx| {
        assert!(
            workspace
                .tool_windows()
                .read(cx)
                .is_active("Run", window, cx)
        );
        assert!(!workspace.is_editor_area_focused(window, cx));
    });
    win(cx, handle, |window, cx| window.press("escape", cx));
    ws(cx, handle, &workspace, |workspace, window, cx| {
        assert!(workspace.is_editor_area_focused(window, cx));
        // Escape moves focus only; the tool window stays open.
        assert!(workspace.tool_windows().read(cx).is_visible("Run"));
    });
}

#[gpui_kit::test]
async fn editor_tabs_open_close_and_activate(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    let (first, second) = ws(cx, handle, &workspace, |workspace, window, cx| {
        let first = workspace.open_item(placeholder("lib.rs", cx), window, cx);
        let second = workspace.open_item(placeholder("main.rs", cx), window, cx);
        (first, second)
    });
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.items(cx).len(), 2);
        assert_eq!(workspace.active_tab(), Some(second));
        assert_eq!(workspace.editor_group_count(cx), 1);
    });

    // Clicking a tab activates it.
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click(("editor-tab", first.as_u64()), cx);
    });

    cx.read(|cx| assert_eq!(workspace.read(cx).active_tab(), Some(first)));
    let title = cx.read(|cx| workspace.read(cx).active_item(cx).unwrap().tab_title(cx));
    assert_eq!(title.as_ref(), "lib.rs");

    // Closing through the keymap closes the active tab.
    win(cx, handle, |window, cx| window.press("ctrl-f4", cx));
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let items = workspace.items(cx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].0, second);
        assert_eq!(workspace.active_tab(), Some(second));
    });

    ws(cx, handle, &workspace, |workspace, window, cx| {
        workspace.close_tab(second, window, cx);
        assert!(workspace.items(cx).is_empty());
        assert!(workspace.is_editor_area_focused(window, cx));
    });
}

#[gpui_kit::test]
async fn split_right_creates_a_second_group(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    ws(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_item(placeholder("lib.rs", cx), window, cx);
    });
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(actions::RunAction::new("SplitVertically")), cx);
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.editor_group_count(cx), 2);
        // The split duplicated the tab.
        assert_eq!(workspace.items(cx).len(), 2);
    });
}

fn run(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(actions::RunAction::new(id)), cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn next_and_previous_tab_cycle_through_the_group(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    let ids = ws(cx, handle, &workspace, |workspace, window, cx| {
        ["a.rs", "b.rs", "c.rs"]
            .map(|title| workspace.open_item(placeholder(title, cx), window, cx))
    });
    let active = |cx: &mut TestAppContext| cx.read(|cx| workspace.read(cx).active_tab());
    assert_eq!(active(cx), Some(ids[2]));
    run(cx, handle, "NextTab");
    assert_eq!(active(cx), Some(ids[0]), "wraps to the first tab");
    run(cx, handle, "PreviousTab");
    assert_eq!(active(cx), Some(ids[2]), "wraps back to the last tab");
    run(cx, handle, "PreviousTab");
    assert_eq!(active(cx), Some(ids[1]));
}

#[gpui_kit::test]
async fn unsplit_all_merges_the_groups(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    ws(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_item(placeholder("lib.rs", cx), window, cx);
        workspace.open_item(placeholder("main.rs", cx), window, cx);
    });
    run(cx, handle, "SplitVertically");
    // A tab only the second group has.
    ws(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_item(placeholder("other.rs", cx), window, cx);
    });
    cx.read(|cx| assert_eq!(workspace.read(cx).editor_group_count(cx), 2));

    run(cx, handle, "UnsplitAll");
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.editor_group_count(cx), 1);
        // The split's copy of main.rs closed; other.rs moved over.
        let titles: Vec<_> = workspace
            .items(cx)
            .into_iter()
            .map(|(_, item)| item.tab_title(cx).to_string())
            .collect();
        assert_eq!(titles, ["lib.rs", "main.rs", "other.rs"]);
        assert!(workspace.active_tab().is_some());
    });
}

#[gpui_kit::test]
async fn layout_round_trips_through_the_store(cx: &mut TestAppContext) {
    setup(cx);
    let path = std::env::temp_dir().join(format!(
        "intelicraft-workspace-test-{}.toml",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let store = LayoutStore::at(&path);

    let (handle, workspace) = open(cx, Some(store.clone())).await;
    ws(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_item(placeholder("lib.rs", cx), window, cx);
        workspace.open_item(placeholder("main.rs", cx), window, cx);
        let manager = workspace.tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.hide("Project", window, cx);
            manager.show("Run", window, cx);
            manager.set_weight(ToolWindowAnchor::Bottom, 0.4, cx);
        });
        workspace.save_layout(cx).unwrap();
    });

    let (handle, workspace) = open(cx, Some(store)).await;
    ws(cx, handle, &workspace, |workspace, _, cx| {
        let manager = workspace.tool_windows().read(cx);
        assert!(!manager.is_visible("Project"));
        assert!(manager.is_visible("Run"));
        assert!((manager.weight(ToolWindowAnchor::Bottom) - 0.4).abs() < 1e-4);
        let titles: Vec<_> = workspace
            .items(cx)
            .iter()
            .map(|(_, item)| item.tab_title(cx).to_string())
            .collect();
        assert_eq!(titles, ["lib.rs", "main.rs"]);
    });
    let _ = std::fs::remove_file(&path);
}

#[gpui_kit::test]
async fn double_shift_dispatches_search_everywhere(cx: &mut TestAppContext) {
    setup(cx);
    let ran = Rc::new(RefCell::new(0));
    cx.update(|cx| {
        let ran = ran.clone();
        ActionRegistry::global_mut(cx).on_run("SearchEverywhere", move |_, _| {
            *ran.borrow_mut() += 1;
        });
    });
    let (handle, _) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        for modifiers in [
            Modifiers::shift(),
            Modifiers::none(),
            Modifiers::shift(),
            Modifiers::none(),
        ] {
            window.change_modifiers(modifiers, cx);
        }
    });
    assert_eq!(*ran.borrow(), 1);

    // A single press does nothing.
    win(cx, handle, |window, cx| {
        window.press("a", cx);
        window.change_modifiers(Modifiers::shift(), cx);
        window.change_modifiers(Modifiers::none(), cx);
    });
    assert_eq!(*ran.borrow(), 1);
}

#[gpui_kit::test]
async fn search_everywhere_stub_opens_and_closes(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("search-everywhere", cx);
    });
    cx.read(|cx| assert!(workspace.read(cx).is_search_everywhere_open()));
    win(cx, handle, |window, cx| window.press("escape", cx));
    cx.read(|cx| assert!(!workspace.read(cx).is_search_everywhere_open()));
}

#[gpui_kit::test]
async fn theme_toggle_switches_islands_dark_and_light(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, _) = open(cx, None).await;
    assert!(cx.read(|cx| cx.ij_theme().is_dark()));
    win(cx, handle, |window, cx| {
        window.dispatch_action(
            Box::new(actions::RunAction::new("QuickChangeLookAndFeel")),
            cx,
        );
    });
    assert!(cx.read(|cx| !cx.ij_theme().is_dark()));
    win(cx, handle, |window, cx| {
        window.dispatch_action(
            Box::new(actions::RunAction::new("QuickChangeLookAndFeel")),
            cx,
        );
    });
    assert!(cx.read(|cx| cx.ij_theme().is_dark()));
}

#[gpui_kit::test]
async fn main_menu_opens_from_the_hamburger(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("main-menu", cx);
    });
    cx.read(|cx| assert!(workspace.read(cx).is_main_menu_open()));
    cx.read(|cx| {
        let registry = ActionRegistry::global(cx);
        for group in workspace::main_menu_groups() {
            for id in workspace::main_menu_actions(group) {
                assert!(registry.spec(id.as_str()).is_some(), "{id} has no spec");
            }
        }
    });
}

/// Opens the main menu's `group` submenu by hovering its row.
fn open_menu_group(cx: &mut TestAppContext, handle: AnyWindowHandle, group: &str) {
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("main-menu", cx);
        let row = window.find_by_label(group).bounds().center();
        window.pointer_move(row, None, cx);
    });
    cx.run_until_parked();
    win(cx, handle, |window, cx| window.render_frame(cx));
}

/// Clicks the menu item labelled `label`.
fn click_menu_item(cx: &mut TestAppContext, handle: AnyWindowHandle, label: &str) {
    win(cx, handle, |window, cx| {
        let item = window.find_by_label(label).bounds().center();
        window.pointer_move(item, None, cx);
        window.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(item, gpui_kit::MouseButton::Left, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn a_main_menu_item_without_a_handler_is_disabled_and_inert(cx: &mut TestAppContext) {
    setup(cx);
    let dispatched = Rc::new(RefCell::new(Vec::<String>::new()));
    cx.update(|cx| {
        let dispatched = dispatched.clone();
        // Reached when no handler takes the action.
        cx.on_action(move |action: &actions::RunAction, _| {
            dispatched.borrow_mut().push(action.id().to_string());
        });
    });
    let (handle, workspace) = open(cx, None).await;
    open_menu_group(cx, handle, "File");
    let item = win(cx, handle, |window, _| {
        window.find_by_label("Invalidate Caches…")
    });
    assert_eq!(item.disabled(), Some(true), "a dead id draws disabled");

    click_menu_item(cx, handle, "Invalidate Caches…");
    assert!(
        dispatched.borrow().is_empty(),
        "clicking it dispatches nothing"
    );
    cx.read(|cx| assert!(workspace.read(cx).is_main_menu_open()));
}

#[gpui_kit::test]
async fn a_main_menu_item_with_a_handler_is_enabled_and_runs(cx: &mut TestAppContext) {
    setup(cx);
    let ran = Rc::new(RefCell::new(0));
    cx.update(|cx| {
        let ran = ran.clone();
        ActionRegistry::global_mut(cx).on_run("SaveAll", move |_, _| *ran.borrow_mut() += 1);
    });
    let (handle, workspace) = open(cx, None).await;
    open_menu_group(cx, handle, "File");
    let item = win(cx, handle, |window, _| window.find_by_label("Save All"));
    assert_ne!(item.disabled(), Some(true));

    click_menu_item(cx, handle, "Save All");
    assert_eq!(*ran.borrow(), 1);
    cx.read(|cx| assert!(!workspace.read(cx).is_main_menu_open()));
}

#[gpui_kit::test]
async fn a_main_menu_item_a_focused_view_handles_is_enabled(cx: &mut TestAppContext) {
    setup(cx);
    cx.update(|cx| {
        // Only the workspace root is on the focus path here.
        ActionRegistry::global_mut(cx).handle_in_view("Workspace", ["InvalidateCaches"]);
    });
    let (handle, _workspace) = open(cx, None).await;
    open_menu_group(cx, handle, "File");
    let item = win(cx, handle, |window, _| {
        window.find_by_label("Invalidate Caches…")
    });
    assert_ne!(item.disabled(), Some(true));
}

/// Opens the submenu labelled `label` of an open menu by hovering its row.
fn open_submenu(cx: &mut TestAppContext, handle: AnyWindowHandle, label: &str) {
    win(cx, handle, |window, cx| {
        let row = window.find_by_label(label).bounds().center();
        window.pointer_move(row, None, cx);
    });
    cx.run_until_parked();
    win(cx, handle, |window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
async fn edit_menu_has_find_and_find_usages_submenus(cx: &mut TestAppContext) {
    setup(cx);
    let ran = Rc::new(RefCell::new(Vec::<String>::new()));
    cx.update(|cx| {
        // A focused editor handles the usages actions; the workspace root
        // stands in for it here.
        ActionRegistry::global_mut(cx).handle_in_view("Workspace", ["ShowUsages"]);
        let ran = ran.clone();
        cx.on_action(move |action: &actions::RunAction, _| {
            ran.borrow_mut().push(action.id().to_string());
        });
    });
    let (handle, _workspace) = open(cx, None).await;
    open_menu_group(cx, handle, "Edit");

    open_submenu(cx, handle, "Find");
    let next = win(cx, handle, |window, _| {
        window.find_by_label("Find Next / Move to Next Occurrence")
    });
    assert_eq!(next.disabled(), Some(true), "no handler: disabled");
    win(cx, handle, |window, _| {
        window.find_by_label("Replace in Files…")
    });

    open_submenu(cx, handle, "Find Usages");
    let show = win(cx, handle, |window, _| window.find_by_label("Show Usages"));
    assert_ne!(show.disabled(), Some(true));
    let highlight = win(cx, handle, |window, _| {
        window.find_by_label("Highlight Usages in File")
    });
    assert_eq!(highlight.disabled(), Some(true));
    win(cx, handle, |window, _| {
        window.find_by_label("Find Usages Settings…")
    });

    click_menu_item(cx, handle, "Show Usages");
    assert_eq!(*ran.borrow(), ["ShowUsages"]);
}

fn win<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap()
}

fn ws<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| f(workspace, window, cx))
    })
    .unwrap()
}

#[gpui_kit::test]
async fn header_widgets_follow_live_branch_and_run_state(cx: &mut TestAppContext) {
    setup(cx);
    let ran = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    cx.update(|cx| {
        for id in ["Vcs.Branches", "Stop", "Run"] {
            let ran = ran.clone();
            ActionRegistry::global_mut(cx).on_run(id, move |_, _| ran.borrow_mut().push(id));
        }
    });
    let (handle, workspace) = open(cx, None).await;

    // A branch appears and its widget opens the branches popup.
    cx.update(|cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.set_branch(Some("feature/x".into()), cx)
        })
    });
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("vcs-widget", cx);
    });
    assert_eq!(
        cx.read(|cx| workspace.read(cx).project().branch_name().cloned()),
        Some("feature/x".into())
    );

    // A running configuration shows Stop; Run becomes Rerun.
    cx.update(|cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.set_run_widget(
                workspace::RunWidgetState {
                    configuration: Some("Run app".into()),
                    icon: None,
                    runnable: true,
                    debuggable: false,
                    running: 1,
                    ..Default::default()
                },
                cx,
            )
        })
    });
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stop", cx);
        window.click("run", cx);
    });
    assert_eq!(*ran.borrow(), ["Vcs.Branches", "Stop", "Run"]);
    assert_eq!(
        cx.read(|cx| workspace
            .read(cx)
            .project()
            .run_configuration_name()
            .cloned()),
        Some("Run app".into())
    );
}

#[gpui_kit::test]
async fn layouts_save_and_restore_the_open_tool_windows(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    let visible = |cx: &mut TestAppContext| {
        cx.read(|cx| workspace.read(cx).tool_windows().read(cx).visible_ids())
    };
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stripe-Run", cx);
    });
    assert_eq!(visible(cx), ["Project", "Run"]);

    // Until a layout is saved, the current layout is the default one.
    run(cx, handle, "RestoreDefaultLayout");
    assert_eq!(visible(cx), ["Project"]);

    // Save Changes in Current Layout, then change the layout and restore.
    win(cx, handle, |window, cx| window.click("stripe-Terminal", cx));
    run(cx, handle, "StoreDefaultLayout");
    win(cx, handle, |window, cx| {
        window.click("stripe-Project", cx);
        window.click("stripe-Terminal", cx);
    });
    assert!(visible(cx).is_empty());
    run(cx, handle, "RestoreDefaultLayout");
    assert_eq!(visible(cx), ["Project", "Terminal"]);

    // Layouts › Default is always the default layout.
    run(cx, handle, "RestoreFactoryDefaultLayout");
    assert_eq!(visible(cx), ["Project"]);
}

#[gpui_kit::test]
async fn a_recorded_macro_plays_its_keystrokes_back(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, _) = open(cx, None).await;
    let text = |cx: &TestAppContext| {
        cx.read(|cx| actions::action_text(workspace::macros::START_STOP_MACRO_RECORDING, cx))
    };
    assert_eq!(text(cx).as_deref(), Some("Start Macro Recording"));
    run(cx, handle, workspace::macros::START_STOP_MACRO_RECORDING);
    assert!(cx.read(workspace::macros::is_recording));
    assert_eq!(text(cx).as_deref(), Some("Stop Macro Recording"));
    win(cx, handle, |window, cx| {
        window.press("a", cx);
        window.press("shift-b", cx);
    });
    run(cx, handle, workspace::macros::START_STOP_MACRO_RECORDING);
    assert!(!cx.read(workspace::macros::is_recording));
    let keys: Vec<String> = cx.read(|cx| {
        workspace::macros::last_macro(cx)
            .iter()
            .map(|keystroke| keystroke.key.clone())
            .collect()
    });
    assert_eq!(keys, ["a", "b"]);
}

#[gpui_kit::test]
async fn project_and_more_buttons_open_actionable_menus(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    let opened = Rc::new(std::cell::Cell::new(false));
    cx.update(|cx| {
        let called = opened.clone();
        ActionRegistry::global_mut(cx).on_run("OpenFile", move |_, _| called.set(true));
    });
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("project-widget", cx);
        window.render_frame(cx);
    });
    click_menu_item(cx, handle, "Open…");
    assert!(opened.get());
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stripe-more", cx);
        window.render_frame(cx);
    });
    win(cx, handle, |window, cx| {
        window.click("menu-item:Terminal", cx)
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(
            workspace
                .read(cx)
                .tool_windows()
                .read(cx)
                .is_visible("Terminal")
        )
    });
}

#[gpui_kit::test]
async fn long_menus_scroll_to_keyboard_selection(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, _workspace) = open(cx, None).await;
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        ij_ui::open_context_menu(Default::default(), window, cx, |mut menu, _, _| {
            for ix in 0..60 {
                menu = menu
                    .separator()
                    .item(ij_ui::MenuItem::new(format!("Configuration {ix}")));
            }
            menu
        });
        window.render_frame(cx);
        window.press("end", cx);
        window.render_frame(cx);
        let last = window.find_by_label("Configuration 59").bounds();
        assert!(
            last.top() > px(0.) && last.bottom() <= window.viewport_size().height,
            "{last:?}"
        );
        window.press("home", cx);
        window.render_frame(cx);
        let first = window.find_by_label("Configuration 0").bounds();
        assert!(
            first.top() >= px(0.) && first.bottom() <= window.viewport_size().height,
            "{first:?}"
        );
    });
}

#[gpui_kit::test]
async fn persistent_menu_opens_the_clicked_group_and_keeps_toggle_items_open(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let selected = Rc::new(std::cell::Cell::new(false));
    cx.update(|cx| {
        let mut options = ij_ui::AppearanceOptions::default();
        options.set(ij_ui::AppearanceOption::MainMenuBar, true);
        options.set(ij_ui::AppearanceOption::KeepPopups, true);
        cx.set_global(options);
        let registry = ActionRegistry::global_mut(cx);
        let read = selected.clone();
        let write = selected.clone();
        registry.on_toggle_state("ShowNavBar", move |_| read.get());
        registry.on_run("ShowNavBar", move |_, _| write.set(!write.get()));
    });
    let (window, workspace) = open(cx, None).await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("main-menu").is_none());
        window.click("main-menu-group:View", cx);
        window.render_frame(cx);
    });
    click_menu_item(cx, window, "Navigation Bar");
    assert!(selected.get());
    cx.read(|cx| assert!(workspace.read(cx).is_main_menu_open()));
    click_menu_item(cx, window, "Navigation Bar");
    assert!(!selected.get());
}

#[gpui_kit::test]
async fn zen_mode_restores_the_original_layout(cx: &mut TestAppContext) {
    setup(cx);
    let (window, workspace) = open(cx, None).await;
    let manager = cx.read(|cx| workspace.read(cx).tool_windows().clone());
    let visible = cx.read(|cx| manager.read(cx).visible_ids());
    assert!(!visible.is_empty());
    for entering in [true, false] {
        win(cx, window, |window, cx| {
            assert!(actions::run_action("ToggleZenMode", window, cx));
            window.render_frame(cx);
        });
        cx.read(|cx| {
            assert_eq!(
                workspace.read(cx).layout(cx).visible_tool_windows(),
                visible.as_slice()
            );
            assert_eq!(manager.read(cx).visible_ids().is_empty(), entering);
        });
    }
}

#[gpui_kit::test]
async fn presentation_assistant_shows_commands_without_consuming_their_shortcuts(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let (handle, workspace) = open(cx, None).await;
    cx.update(|cx| workspace::set_presentation_assistant(true, cx));
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.press("alt-4", cx);
        window.render_frame(cx);
        assert!(window.try_find("presentation-assistant").is_some());
        assert!(workspace.read(cx).tool_windows().read(cx).is_visible("Run"));
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("presentation-assistant").is_none());
    });
}
