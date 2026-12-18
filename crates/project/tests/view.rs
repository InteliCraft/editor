//! UI integration tests of the Project view: a real view over a temporary
//! project in a headless window, driven by keys and actions.

use std::fs;
use std::path::{Path, PathBuf};

use actions::RunAction;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
use gpui_kit::{
    Action as _, AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use gpui_kit::{MouseButton, Role};
use ij_ui::RowTextStyle;
use project::{Project, ProjectNode, ProjectView, ProjectViewEvent, VfsEvent};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    window: AnyWindowHandle,
    view: Entity<ProjectView>,
    opened: mpsc::UnboundedReceiver<PathBuf>,
}

async fn open(cx: &mut TestAppContext) -> Fixture {
    open_with(
        cx,
        &[
            "Cargo.toml",
            "crates/core/src/lib.rs",
            "crates/core/Cargo.toml",
            "main.rs",
        ],
    )
    .await
}

async fn open_with(cx: &mut TestAppContext, files: &[&str]) -> Fixture {
    // The file watcher's thread wakes the executor.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let project_root = root.clone();
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(400.), px(600.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let project = cx.new(|cx| Project::with_metadata_dir(project_root, None, cx));
                    cx.new(|cx| ProjectView::new(project, window, cx))
                },
            )
        })
        .await
        .expect("open test window");
    let (sender, opened) = mpsc::unbounded();
    cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &ProjectViewEvent, _| {
            if let ProjectViewEvent::OpenFile(path) = event {
                sender.unbounded_send(path.clone()).ok();
            }
        })
        .detach();
    });
    cx.run_until_parked();
    Fixture {
        _dir: dir,
        root,
        window,
        view,
        opened,
    }
}

fn visible(fixture: &Fixture, cx: &mut TestAppContext) -> Vec<PathBuf> {
    fixture.view.read_with(cx, |view, cx| {
        view.tree()
            .read(cx)
            .visible_nodes()
            .filter_map(|node| node.as_path().map(Path::to_path_buf))
            .collect()
    })
}

/// Selects `path`, focuses the tree, and draws a frame.
fn select(fixture: &Fixture, path: &Path, cx: &mut TestAppContext) {
    let node = ProjectNode::path(path);
    let tree = fixture.view.read_with(cx, |view, _| view.tree().clone());
    cx.update_window(fixture.window, |_, window, cx| {
        tree.update(cx, |tree, cx| tree.select(&node, cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn press(fixture: &Fixture, key: &str, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| window.press(key, cx))
        .unwrap();
    cx.run_until_parked();
}

fn run(fixture: &Fixture, id: &'static str, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| {
        window.dispatch_action(RunAction::new(id).boxed_clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn expanding_a_folder_lists_its_children(cx: &mut TestAppContext) {
    let fixture = open(cx).await;
    let root = fixture.root.clone();
    let shown = visible(&fixture, cx);
    assert_eq!(
        shown,
        [
            root.clone(),
            root.join("crates"),
            root.join("Cargo.toml"),
            root.join("main.rs")
        ],
        "the root starts expanded, folders first"
    );

    select(&fixture, &root.join("crates"), cx);
    press(&fixture, "right", cx);
    assert!(visible(&fixture, cx).contains(&root.join("crates/core")));
    press(&fixture, "down", cx);
    press(&fixture, "right", cx);
    let shown = visible(&fixture, cx);
    assert!(shown.contains(&root.join("crates/core/src")));
    assert!(shown.contains(&root.join("crates/core/Cargo.toml")));
}

#[gpui_kit::test]
async fn enter_on_a_file_asks_to_open_it(cx: &mut TestAppContext) {
    let mut fixture = open(cx).await;
    let file = fixture.root.join("main.rs");
    select(&fixture, &file, cx);
    press(&fixture, "enter", cx);
    assert_eq!(fixture.opened.next().await, Some(file));
}

#[gpui_kit::test]
async fn files_created_on_disk_appear(cx: &mut TestAppContext) {
    let fixture = open(cx).await;
    let (sender, mut created) = mpsc::unbounded();
    let vfs = fixture
        .view
        .read_with(cx, |view, cx| view.project().read(cx).vfs().clone());
    cx.update(|cx| {
        cx.subscribe(&vfs, move |_, event: &VfsEvent, _| {
            sender.unbounded_send(event.clone()).ok();
        })
        .detach();
    });
    let file = fixture.root.join("added.rs");
    fs::write(&file, "").unwrap();
    while let Some(event) = created.next().await {
        if event == VfsEvent::Created(file.clone()) {
            break;
        }
    }
    cx.run_until_parked();
    assert!(visible(&fixture, cx).contains(&file));
}

#[gpui_kit::test]
async fn rename_and_delete_through_their_dialogs(cx: &mut TestAppContext) {
    let fixture = open(cx).await;
    let file = fixture.root.join("main.rs");

    // Rename preselects the name without its extension; typing replaces it.
    select(&fixture, &file, cx);
    run(&fixture, "RenameElement", cx);
    cx.update_window(fixture.window, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
        window.input("app", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let renamed = fixture.root.join("app.rs");
    assert!(renamed.exists() && !file.exists());
    assert!(visible(&fixture, cx).contains(&renamed));
    let selection = fixture
        .view
        .read_with(cx, |view, cx| view.selected_paths(cx));
    assert_eq!(selection, std::slice::from_ref(&renamed));

    // Delete asks first; confirming deletes.
    select(&fixture, &renamed, cx);
    run(&fixture, "$Delete", cx);
    cx.update_window(fixture.window, |_, window, cx| {
        assert!(window.has_active_dialog(cx));
    })
    .unwrap();
    assert!(renamed.exists(), "nothing is deleted before confirming");
    press(&fixture, "enter", cx);
    assert!(!renamed.exists());
    assert!(!visible(&fixture, cx).contains(&renamed));
}

#[gpui_kit::test]
async fn new_file_creates_reveals_and_opens(cx: &mut TestAppContext) {
    let mut fixture = open(cx).await;
    select(&fixture, &fixture.root.join("Cargo.toml"), cx);
    run(&fixture, "NewFile", cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.input("notes.md", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let file = fixture.root.join("notes.md");
    assert!(file.is_file());
    assert_eq!(fixture.opened.next().await, Some(file.clone()));
    assert!(visible(&fixture, cx).contains(&file));
}

#[gpui_kit::test]
async fn the_root_is_bold_and_excluded_folders_are_dimmed(cx: &mut TestAppContext) {
    let fixture = open_with(cx, &["Cargo.toml", "src/main.rs", "target/debug/app"]).await;
    let root = fixture.root.clone();
    fixture.view.read_with(cx, |view, cx| {
        let tree = view.tree().read(cx);
        let node = |path: &Path| tree.node(&ProjectNode::path(path)).cloned().unwrap();
        assert!(
            node(&root).is_bold(),
            "IntelliJ shows the project root bold"
        );
        assert!(!node(&root.join("src")).is_bold());
        assert_eq!(node(&root.join("src")).style(), RowTextStyle::Normal);
        assert_eq!(node(&root.join("target")).style(), RowTextStyle::Excluded);
    });
}

#[gpui_kit::test]
async fn the_header_menus_open_and_toggle_excluded_files(cx: &mut TestAppContext) {
    let fixture = open_with(cx, &["Cargo.toml", "src/main.rs", "target/debug/app"]).await;
    let target = fixture.root.join("target");
    assert!(visible(&fixture, cx).contains(&target));

    cx.update_window(fixture.window, |_, window, cx| {
        // The header toolbar shows while the tool window is in use.
        let focus = gpui_kit::Focusable::focus_handle(fixture.view.read(cx), cx);
        window.focus(&focus, cx);
        window.render_frame(cx);
        window.click("tool-window-options", cx);
        window.render_frame(cx);
        assert_eq!(window.find_all_by_role(Role::Menu).len(), 1);
        let item = window.find_by_label("Show Excluded Files");
        assert_eq!(item.checked(), Some(true));
        let at = item.bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        !visible(&fixture, cx).contains(&target),
        "Show Excluded Files is a toggle"
    );
    assert!(
        !fixture
            .view
            .read_with(cx, |view, cx| view.shows_excluded(cx))
    );

    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("tool-window-title", cx);
        window.render_frame(cx);
        assert!(window.try_find_by_label("Project Files").is_some());
        assert!(window.try_find_by_label("Open Files").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn the_rename_dialog_runs_the_before_rename_hook_first(cx: &mut TestAppContext) {
    let fixture = open(cx).await;
    let file = fixture.root.join("main.rs");
    // The hook sees the file still under its old name, as a language
    // server's `workspace/willRenameFiles` must.
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = seen.clone();
    fixture.view.update(cx, |view, _| {
        view.set_before_rename(move |from, to, _, _| {
            record
                .borrow_mut()
                .push((from.clone(), to.clone(), from.exists(), to.exists()));
            gpui_kit::Task::ready(())
        });
    });
    select(&fixture, &file, cx);
    run(&fixture, "RenameElement", cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.input("app", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let renamed = fixture.root.join("app.rs");
    assert_eq!(
        seen.borrow().clone(),
        [(file.clone(), renamed.clone(), true, false)]
    );
    assert!(renamed.exists() && !file.exists());
}

#[gpui_kit::test]
async fn plugin_actions_join_the_context_menu_at_their_anchor(cx: &mut TestAppContext) {
    let fixture = open_with(cx, &["Cargo.toml"]).await;
    cx.update(|cx| {
        let registry = actions::ActionRegistry::global_mut(cx);
        registry.register(actions::ActionSpec::new("plugin.after-copy", "After Copy"));
        registry.register(actions::ActionSpec::new("plugin.first", "First of All"));
        registry.add_to_group(
            actions::PROJECT_VIEW_POPUP_MENU,
            "plugin.after-copy",
            actions::GroupAnchor::After("CopyPaths".into()),
        );
        registry.add_to_group(
            actions::PROJECT_VIEW_POPUP_MENU,
            "plugin.first",
            actions::GroupAnchor::First,
        );
    });
    let row = gpui_kit::SharedString::from(format!(
        "path:{}",
        fixture.root.join("Cargo.toml").display()
    ));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(row, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let y = |label: &str| window.find_by_label(label).bounds().origin.y;
        let (first, new, copy, after, rename) = (
            y("First of All"),
            y("New"),
            y("Copy Absolute Path"),
            y("After Copy"),
            y("Rename…"),
        );
        assert!(first < new, "`first` goes above the menu's own items");
        assert!(copy < after && after < rename, "`after` follows its target");
    })
    .unwrap();
}
