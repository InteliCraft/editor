//! UI integration tests of Git in a project window: a real [`Workspace`]
//! over a temporary repository, with git run in a clean environment.

use std::time::Duration;

use actions::{KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use editor::{ChangeKind as MarkerKind, FileEditor};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use vcs::git::model::ChangeKind;
use vcs::testing::{TestRepo, test_git};
use vcs::{ChangeGroup, ChangeNode, Repository, VcsSession};
use workspace::{ProjectInfo, Workspace};

fn setup(cx: &mut TestAppContext) {
    // The file watcher and git processes wake the executor from threads.
    cx.executor().allow_parking();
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
        editor::init(cx);
        vcs::init(cx);
    });
}

/// A repository with one commit of `src/main.rs` and `README.md`.
fn repo() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("src/main.rs", "fn main() {\n    println!(\"hi\");\n}\n");
    repo.write("README.md", "# sample\n");
    repo.commit_all("Initial commit");
    repo
}

struct Opened {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    session: Entity<VcsSession>,
}

async fn open(cx: &mut TestAppContext, repo: &TestRepo) -> Opened {
    let root = repo.root().to_path_buf();
    let git = test_git(&root);
    let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<VcsSession>>>> = Default::default();
    let kept = slot.clone();
    let (window, workspace) = cx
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
                    let workspace = cx.new(|cx| {
                        Workspace::new(ProjectInfo::new("sample", &root), None, window, cx)
                    });
                    let repository = cx.new(|cx| Repository::with_git(git, cx));
                    let session = VcsSession::with_repository(&workspace, repository, window, cx);
                    let descriptors = session.read(cx).tool_windows(cx);
                    // The window's owner keeps the session, as the app's
                    // project session does.
                    *kept.borrow_mut() = Some(session);
                    workspace.update(cx, |workspace, cx| {
                        for descriptor in descriptors {
                            workspace.register_tool_window(descriptor, window, cx);
                        }
                    });
                    workspace
                },
            )
        })
        .await
        .expect("open the window");
    let session = slot.borrow_mut().take().expect("the window's VCS session");
    assert!(win(cx, window, |window, cx| VcsSession::for_window(window, cx)).is_some());
    let opened = Opened {
        window,
        workspace,
        session,
    };
    settle(cx, |_| true).await;
    opened
}

/// Lets file events, debounces and git processes run until `done` holds,
/// for at most a few seconds.
async fn settle(cx: &mut TestAppContext, done: impl Fn(&App) -> bool) -> bool {
    for _ in 0..100 {
        cx.run_until_parked();
        if cx.read(|cx| done(cx)) {
            return true;
        }
        cx.background_executor.timer(Duration::from_millis(1)).await;
        std::thread::sleep(Duration::from_millis(30));
        cx.executor().advance_clock(vcs::REFRESH_DEBOUNCE);
    }
    cx.run_until_parked();
    cx.read(|cx| done(cx))
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

#[gpui_kit::test]
async fn the_branch_widget_follows_a_checkout_on_disk(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    let opened = open(cx, &repo).await;
    let branch = |cx: &App| {
        opened
            .workspace
            .read(cx)
            .project()
            .branch_name()
            .map(|name| name.to_string())
    };
    assert!(settle(cx, |cx| branch(cx).as_deref() == Some("main")).await);
    repo.git(&["checkout", "-q", "-b", "topic"]);
    assert!(
        settle(cx, |cx| branch(cx).as_deref() == Some("topic")).await,
        "the widget shows {:?}",
        cx.read(|cx| branch(cx))
    );
}

#[gpui_kit::test]
async fn editing_a_tracked_file_marks_the_line_modified(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    let opened = open(cx, &repo).await;
    let path = repo.path("src/main.rs");
    let editor = win(cx, opened.window, |window, cx| {
        cx.new(|cx| FileEditor::open(path.clone(), window, cx))
    });
    settle(cx, |cx| {
        matches!(editor.read(cx).load_state(), editor::LoadState::Loaded)
    })
    .await;
    opened.session.update(cx, |session, cx| {
        session.set_active_editor(Some(editor.clone()), cx)
    });
    settle(cx, |_| true).await;
    // Type `hello` over `hi` on the second line, as the user would.
    let original = "fn main() {\n    println!(\"hi\");\n}\n";
    let at = original.find("hi").unwrap();
    editor.update(cx, |editor, cx| editor.select(at..at + 2, cx));
    win(cx, opened.window, |window, cx| {
        let state = editor.read(cx).editor_state().clone();
        state.update(cx, |state, cx| state.replace("hello", window, cx));
    });
    let marked = settle(cx, |cx| {
        editor
            .read(cx)
            .change_markers()
            .iter()
            .any(|marker| marker.kind == MarkerKind::Modified)
    })
    .await;
    assert!(
        marked,
        "markers: {:?}",
        cx.read(|cx| editor.read(cx).change_markers().to_vec())
    );
    let markers = cx.read(|cx| editor.read(cx).change_markers().to_vec());
    assert_eq!(markers.len(), 1);
    let text = "fn main() {\n    println!(\"hello\");\n}\n";
    let line_start = text.find("    println").unwrap();
    assert_eq!(markers[0].range.start, line_start);
}

#[gpui_kit::test]
async fn the_commit_window_lists_changes_and_commits_the_checked_file(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.write("src/main.rs", "fn main() {}\n");
    repo.write("notes.txt", "todo\n");
    let opened = open(cx, &repo).await;
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(
        settle(cx, |cx| commit.read(cx).rows().len() == 3).await,
        "rows: {:?}",
        cx.read(|cx| commit
            .read(cx)
            .rows()
            .iter()
            .map(|row| row.label().to_string())
            .collect::<Vec<_>>())
    );
    let labels: Vec<String> = cx.read(|cx| {
        commit
            .read(cx)
            .rows()
            .iter()
            .map(|row| row.label().to_string())
            .collect()
    });
    // Files flat under their changelist; unversioned files collapsed.
    assert_eq!(labels, ["Changes", "main.rs", "Unversioned Files"]);
    // Nothing starts checked; the first row starts selected.
    assert!(cx.read(|cx| commit.read(cx).checked_paths()).is_empty());
    assert_eq!(
        cx.read(|cx| commit.read(cx).selected().cloned()),
        Some(ChangeNode::Group(ChangeGroup::Changes))
    );
    commit.update(cx, |commit, cx| {
        commit.set_checked(&ChangeNode::File("src/main.rs".into()), true, cx)
    });
    let checked = cx.read(|cx| commit.read(cx).checked_paths());
    assert_eq!(checked, vec!["src/main.rs".to_owned()]);
    let unversioned = cx.read(|cx| {
        opened
            .session
            .read(cx)
            .repository()
            .read(cx)
            .changes()
            .iter()
            .any(|change| change.kind() == ChangeKind::Unversioned && change.path() == "notes.txt")
    });
    assert!(unversioned);

    win(cx, opened.window, |window, cx| {
        let message = commit.read(cx).message_input().clone();
        message.update(cx, |message, cx| {
            message.set_value("Simplify main", window, cx)
        });
        commit.update(cx, |commit, cx| commit.commit(false, window, cx));
    });
    let committed = settle(cx, |cx| {
        let changes = opened
            .session
            .read(cx)
            .repository()
            .read(cx)
            .changes()
            .to_vec();
        changes.len() == 1 && changes[0].path() == "notes.txt"
    })
    .await;
    assert!(committed);
    let log = vcs::git::read::log(repo.root(), 0, 10).unwrap();
    assert_eq!(log[0].subject(), "Simplify main");
    assert!(
        settle(cx, |cx| commit
            .read(cx)
            .message_input()
            .read(cx)
            .value()
            .is_empty())
        .await
    );
    let groups: Vec<ChangeNode> = cx.read(|cx| {
        commit
            .read(cx)
            .rows()
            .iter()
            .map(|row| row.node().clone())
            .filter(|node| matches!(node, ChangeNode::Group(_)))
            .collect()
    });
    assert_eq!(groups, vec![ChangeNode::Group(ChangeGroup::Unversioned)]);
}

#[gpui_kit::test]
async fn the_log_shows_the_commits_with_a_merge(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("side.txt", "side\n");
    repo.commit_all("Side work");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", "# sample\n\nMore.\n");
    repo.commit_all("Main work");
    repo.git(&["merge", "-q", "--no-ff", "-m", "Merge side", "side"]);
    let opened = open(cx, &repo).await;
    let log = cx.read(|cx| opened.session.read(cx).log_view().clone());
    assert!(settle(cx, |cx| log.read(cx).commits().len() == 4).await);
    let subjects: Vec<String> = cx.read(|cx| {
        log.read(cx)
            .visible_commits()
            .map(|commit| commit.subject().to_owned())
            .collect()
    });
    assert_eq!(subjects[0], "Merge side");
    assert_eq!(subjects[3], "Initial commit");
    let widest = cx.read(|cx| {
        log.read(cx)
            .graph_rows()
            .iter()
            .map(|row| row.width())
            .max()
    });
    assert_eq!(widest, Some(2));
    // Nothing is selected until the user picks a commit.
    assert_eq!(cx.read(|cx| log.read(cx).selected().cloned()), None);
    let newest = cx.read(|cx| log.read(cx).commits()[0].id().clone());
    log.update(cx, |log, cx| log.select(newest.clone(), cx));
    assert_eq!(cx.read(|cx| log.read(cx).selected().cloned()), Some(newest));
    // The window draws with the Git tool window open.
    win(cx, opened.window, |window, cx| {
        let manager = opened.workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.show(vcs::VCS_TOOL_WINDOW, window, cx)
        });
        window.refresh();
    });
    cx.run_until_parked();
    log.update(cx, |log, cx| {
        let author = log.commits()[0].author().name().to_owned();
        log.set_user_filter(Some(author), cx);
        assert!(log.selected().is_some());
        log.set_user_filter(Some("No such author".into()), cx);
        assert_eq!(log.visible_commits().count(), 0);
        assert_eq!(log.selected(), None);
        log.set_user_filter(None, cx);
        assert_eq!(log.selected(), None);
    });
}

#[gpui_kit::test]
async fn the_branch_popup_lists_actions_and_branches(cx: &mut TestAppContext) {
    use vcs::{PopupAction, PopupRow};
    setup(cx);
    let repo = repo();
    repo.git(&["branch", "feature"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let opened = open(cx, &repo).await;
    settle(cx, |cx| {
        opened
            .session
            .read(cx)
            .repository()
            .read(cx)
            .branches()
            .len()
            == 3
    })
    .await;
    // The header's VCS widget dispatches `Vcs.Branches`.
    let ran = win(cx, opened.window, |window, cx| {
        actions::run_action("Vcs.Branches", window, cx)
    });
    assert!(ran);
    cx.run_until_parked();
    let popup = win(cx, opened.window, |window, cx| {
        opened
            .session
            .update(cx, |session, cx| session.open_branches(window, cx))
    });
    cx.run_until_parked();
    let rows = cx.read(|cx| popup.read(cx).rows().to_vec());
    assert_eq!(rows[0], PopupRow::Action(PopupAction::UpdateProject));
    assert!(rows.contains(&PopupRow::Header("Local")));
    assert!(rows.contains(&PopupRow::Header("Remote")));
    assert!(rows.iter().any(|row| matches!(
        row,
        PopupRow::Branch { name, current: true, .. } if name == "main"
    )));
}

#[gpui_kit::test]
async fn vcs_branches_in_the_main_menu_opens_the_branch_popup(cx: &mut TestAppContext) {
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
    setup(cx);
    let repo = repo();
    let opened = open(cx, &repo).await;
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        window.click("main-menu", cx);
        let group = window
            .within("main-menu-bar")
            .find_by_label("Git")
            .bounds()
            .center();
        window.pointer_move(group, None, cx);
    });
    cx.run_until_parked();
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        let item = window.find_by_label("Branches…");
        assert_ne!(item.disabled(), Some(true), "Branches… is enabled");
        let at = item.bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    cx.run_until_parked();
    win(cx, opened.window, |window, cx| {
        use gpui_kit::component::WindowExt as _;
        assert!(window.has_active_dialog(cx), "the branch popup is open");
    });
}

/// Opens `src/main.rs` in an editor the session tracks, types `hello` over
/// `hi`, waits for the Modified marker, and clicks it: the editor reports
/// the click as it does for the gutter's change-marker lane.
async fn click_modified_marker(
    cx: &mut TestAppContext,
    repo: &TestRepo,
    opened: &Opened,
) -> Entity<FileEditor> {
    let path = repo.path("src/main.rs");
    let editor = win(cx, opened.window, |window, cx| {
        cx.new(|cx| FileEditor::open(path.clone(), window, cx))
    });
    settle(cx, |cx| {
        matches!(editor.read(cx).load_state(), editor::LoadState::Loaded)
    })
    .await;
    opened.session.update(cx, |session, cx| {
        session.set_active_editor(Some(editor.clone()), cx)
    });
    settle(cx, |_| true).await;
    let original = "fn main() {\n    println!(\"hi\");\n}\n";
    let at = original.find("hi").unwrap();
    editor.update(cx, |editor, cx| editor.select(at..at + 2, cx));
    win(cx, opened.window, |window, cx| {
        let state = editor.read(cx).editor_state().clone();
        state.update(cx, |state, cx| state.replace("hello", window, cx));
    });
    assert!(
        settle(cx, |cx| editor.read(cx).change_markers().len() == 1).await,
        "no marker"
    );
    let marker = cx.read(|cx| editor.read(cx).change_markers()[0].clone());
    win(cx, opened.window, |_, cx| {
        editor.update(cx, |_, cx| {
            cx.emit(editor::FileEditorEvent::ChangeMarkerClicked {
                range: marker.range.clone(),
                marker: marker.clone(),
                position: gpui_kit::point(px(60.), px(120.)),
            })
        });
    });
    cx.run_until_parked();
    editor
}

#[gpui_kit::test]
async fn rollback_in_the_change_popup_restores_head_lines(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    setup(cx);
    let repo = repo();
    let opened = open(cx, &repo).await;
    let editor = click_modified_marker(cx, &repo, &opened).await;
    let popup = cx
        .read(|cx| opened.session.read(cx).change_popup())
        .expect("the change popup opened");
    assert!(win(cx, opened.window, |window, cx| window.has_active_dialog(cx)));
    assert_eq!(
        cx.read(|cx| popup.read(cx).base_text(cx)),
        "    println!(\"hi\");\n"
    );
    win(cx, opened.window, |window, cx| {
        popup.update(cx, |popup, cx| popup.rollback(window, cx))
    });
    let cleared = settle(cx, |cx| editor.read(cx).change_markers().is_empty()).await;
    assert!(cleared, "the marker stays after Rollback");
    let text = cx.read(|cx| editor.read(cx).editor_state().read(cx).text().to_string());
    assert_eq!(text, "fn main() {\n    println!(\"hi\");\n}\n");
    assert!(!win(cx, opened.window, |window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
async fn show_diff_in_the_change_popup_opens_the_diff_at_the_change(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    let opened = open(cx, &repo).await;
    // The editor's tab owns it in the app; here the test does.
    let _editor = click_modified_marker(cx, &repo, &opened).await;
    let popup = cx
        .read(|cx| opened.session.read(cx).change_popup())
        .expect("the change popup opened");
    win(cx, opened.window, |window, cx| {
        popup.update(cx, |popup, cx| popup.show_diff(window, cx))
    });
    let titles = |cx: &App| -> Vec<String> {
        opened
            .workspace
            .read(cx)
            .items(cx)
            .iter()
            .map(|(_, item)| item.tab_title(cx).to_string())
            .collect()
    };
    assert!(
        settle(cx, |cx| titles(cx)
            .contains(&"main.rs (HEAD vs local)".to_owned()))
        .await,
        "tabs: {:?}",
        cx.read(titles)
    );
    // The diff is scrolled to the clicked change.
    let diff = cx.read(|cx| {
        let item = opened
            .workspace
            .read(cx)
            .active_item(cx)
            .expect("the diff tab");
        item.view().downcast::<vcs::DiffView>().ok()
    });
    let diff = diff.expect("the active tab is the diff");
    assert!(settle(cx, |cx| diff.read(cx).current_change() == Some(0)).await);
}

#[gpui_kit::test]
async fn annotate_shows_authors_and_a_click_selects_the_commit(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.write(
        "src/main.rs",
        "fn main() {\n    println!(\"hi\");\n}\n// by Ada\n",
    );
    repo.commit_all_as("Add a note", ("Ada Lovelace", "ada@example.com"));
    let ada = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let opened = open(cx, &repo).await;
    let path = repo.path("src/main.rs");
    let editor = win(cx, opened.window, |window, cx| {
        cx.new(|cx| FileEditor::open(path.clone(), window, cx))
    });
    settle(cx, |cx| {
        matches!(editor.read(cx).load_state(), editor::LoadState::Loaded)
    })
    .await;
    opened.session.update(cx, |session, cx| {
        session.set_active_editor(Some(editor.clone()), cx)
    });
    settle(cx, |_| true).await;

    // The `Annotate` action toggles the active editor's annotations.
    win(cx, opened.window, |window, cx| {
        assert!(actions::run_action(editor::ANNOTATE_ACTION, window, cx));
    });
    assert!(settle(cx, |cx| editor.read(cx).annotations().is_some()).await);
    let authors: Vec<String> = cx.read(|cx| {
        let annotations = editor.read(cx).annotations().unwrap();
        (0..4)
            .map(|row| {
                annotations
                    .line(row)
                    .map(|line| line.cells()[1].to_string())
                    .unwrap_or_default()
            })
            .collect()
    });
    assert_eq!(authors, ["User", "User", "User", "Lovelace"]);
    let tooltip = cx.read(|cx| {
        editor
            .read(cx)
            .annotations()
            .unwrap()
            .line(3)
            .unwrap()
            .tooltip_text()
            .to_string()
    });
    assert!(tooltip.contains(&ada[..8]), "{tooltip}");
    assert!(tooltip.contains("Ada Lovelace"), "{tooltip}");
    assert!(tooltip.contains("Add a note"), "{tooltip}");

    // A click on Ada's line selects her commit in the Git log.
    win(cx, opened.window, |_, cx| {
        editor.update(cx, |_, cx| {
            cx.emit(editor::FileEditorEvent::AnnotationClicked { row: 3 })
        });
    });
    let log = cx.read(|cx| opened.session.read(cx).log_view().clone());
    assert!(
        settle(cx, |cx| log
            .read(cx)
            .selected()
            .is_some_and(|commit| commit.as_str() == ada))
        .await
    );
    let shown = cx.read(|cx| {
        opened
            .workspace
            .read(cx)
            .tool_windows()
            .read(cx)
            .is_visible(vcs::VCS_TOOL_WINDOW)
    });
    assert!(shown);

    // Annotate again closes them.
    win(cx, opened.window, |window, cx| {
        actions::run_action(editor::ANNOTATE_ACTION, window, cx);
    });
    assert!(cx.read(|cx| editor.read(cx).annotations().is_none()));
}

#[gpui_kit::test]
async fn shelve_and_unshelve_through_the_commit_window(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.write("src/main.rs", "fn main() {}\n");
    let opened = open(cx, &repo).await;
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(settle(cx, |cx| commit.read(cx).rows().len() == 2).await);
    commit.update(cx, |commit, cx| {
        commit.select(ChangeNode::File("src/main.rs".into()), cx)
    });
    let dialog = win(cx, opened.window, |window, cx| {
        commit.update(cx, |commit, cx| commit.shelve(window, cx))
    })
    .expect("the Shelve Changes dialog");
    win(cx, opened.window, |window, cx| {
        let name = dialog.read(cx).name_input().clone();
        name.update(cx, |name, cx| name.set_value("Smaller main", window, cx));
        dialog.update(cx, |dialog, cx| dialog.confirm(window, cx));
    });
    let shelf = cx.read(|cx| commit.read(cx).shelf_view().clone());
    assert!(settle(cx, |cx| shelf.read(cx).lists().len() == 1).await);
    // Rolled back; only IntelliJ's `.idea/.gitignore`, which keeps the
    // shelf out of Git, is new.
    assert!(
        settle(cx, |cx| opened
            .session
            .read(cx)
            .repository()
            .read(cx)
            .changes()
            .iter()
            .all(|change| change.path() == ".idea/.gitignore"))
        .await
    );
    assert_eq!(
        std::fs::read_to_string(repo.path("src/main.rs")).unwrap(),
        "fn main() {\n    println!(\"hi\");\n}\n"
    );
    let list = cx.read(|cx| shelf.read(cx).lists()[0].clone());
    assert_eq!(list.description(), "Smaller main");
    assert_eq!(list.files(), ["src/main.rs"]);
    assert!(
        repo.path(".idea/shelf/Smaller main/shelved.patch")
            .is_file()
    );

    // The Shelf tab, then Unshelve.
    commit.update(cx, |commit, cx| commit.set_tab(vcs::CommitTab::Shelf, cx));
    win(cx, opened.window, |window, _| window.refresh());
    shelf.update(cx, |shelf, cx| {
        shelf.select(vcs::ShelfNode::List(list.name().to_owned()), cx);
        shelf.unshelve(cx);
    });
    assert!(settle(cx, |cx| shelf.read(cx).lists().is_empty()).await);
    assert_eq!(
        std::fs::read_to_string(repo.path("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    // With the shelf empty the window is back to its Commit tab.
    assert_eq!(cx.read(|cx| commit.read(cx).tab()), vcs::CommitTab::Commit);
}

#[gpui_kit::test]
async fn the_toolbar_shelves_silently_and_enter_confirms_the_dialog(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;

    setup(cx);
    let repo = repo();
    repo.write("src/main.rs", "fn main() {}\n");
    let opened = open(cx, &repo).await;
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(settle(cx, |cx| commit.read(cx).rows().len() == 2).await);
    commit.update(cx, |commit, cx| {
        commit.select(ChangeNode::File("src/main.rs".into()), cx)
    });

    // Shelve Silently (the toolbar's button) asks for no name: the list is
    // the change list's, "Changes".
    win(cx, opened.window, |window, cx| {
        actions::run_action("ChangesView.ShelveSilently", window, cx);
        assert!(!window.has_active_dialog(cx));
    });
    let shelf = cx.read(|cx| commit.read(cx).shelf_view().clone());
    assert!(settle(cx, |cx| shelf.read(cx).lists().len() == 1).await);
    let list = cx.read(|cx| shelf.read(cx).lists()[0].clone());
    assert_eq!(list.description(), "Changes");

    // Shelve Changes… asks; Enter shelves.
    repo.write("src/main.rs", "fn main() { let _ = 1; }\n");
    commit.update(cx, |commit, cx| commit.refresh(cx));
    assert!(settle(cx, |cx| commit.read(cx).rows().len() >= 2).await);
    commit.update(cx, |commit, cx| {
        commit.select(ChangeNode::File("src/main.rs".into()), cx)
    });
    win(cx, opened.window, |window, cx| {
        commit.update(cx, |commit, cx| commit.shelve(window, cx));
    });
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    });
    assert!(settle(cx, |cx| shelf.read(cx).lists().len() == 2).await);
}

#[gpui_kit::test]
async fn a_commit_is_recorded_in_notifications_until_the_window_opens(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.write("src/main.rs", "fn main() {}\n");
    let opened = open(cx, &repo).await;
    let descriptor = cx.read(|cx| workspace::NotificationsView::tool_window(&opened.workspace, cx));
    win(cx, opened.window, |window, cx| {
        opened.workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(descriptor, window, cx)
        });
    });
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(settle(cx, |cx| commit.read(cx).rows().len() == 2).await);
    commit.update(cx, |commit, cx| {
        commit.set_checked(&ChangeNode::File("src/main.rs".into()), true, cx)
    });
    win(cx, opened.window, |window, cx| {
        let message = commit.read(cx).message_input().clone();
        message.update(cx, |message, cx| message.set_value("Simplify", window, cx));
        commit.update(cx, |commit, cx| commit.commit(false, window, cx));
    });
    let center = cx.read(|cx| opened.workspace.read(cx).notifications().clone());
    assert!(settle(cx, |cx| !center.read(cx).is_empty()).await);
    let (title, unread) = cx.read(|cx| {
        let center = center.read(cx);
        (
            center.entries()[0].notification().title().to_string(),
            center.unread_count(),
        )
    });
    assert_eq!(title, "1 file committed");
    assert_eq!(unread, 1);
    assert_eq!(
        cx.read(|cx| center.read(cx).unread_kind()),
        Some(workspace::NotificationKind::Information)
    );

    // Opening the Notifications window reads it: the badge goes away.
    win(cx, opened.window, |window, cx| {
        let manager = opened.workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.activate(workspace::NOTIFICATIONS_TOOL_WINDOW, window, cx)
        });
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| center.read(cx).unread_count()), 0);
    assert_eq!(cx.read(|cx| center.read(cx).unread_kind()), None);
}

#[gpui_kit::test]
async fn a_message_breaking_the_commit_rules_asks_before_committing(cx: &mut TestAppContext) {
    setup(cx);
    let repo = repo();
    repo.write("src/main.rs", "fn main() {}\n");
    let opened = open(cx, &repo).await;
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(settle(cx, |cx| commit.read(cx).rows().len() == 2).await);
    commit.update(cx, |commit, cx| {
        commit.set_checked(&ChangeNode::File("src/main.rs".into()), true, cx)
    });
    cx.update(|cx| {
        vcs::set_commit_message_rules(
            vcs::CommitMessageRules {
                blank_line_between_subject_and_body: true,
                subject_limit: Some(20),
                body_limit: Some(20),
                wrap_body: true,
            },
            cx,
        )
    });
    // Typing past the body's margin wraps at the last space.
    win(cx, opened.window, |window, cx| {
        let message = commit.read(cx).message_input().clone();
        message.update(cx, |message, cx| {
            message.set_value("Fix\n\n", window, cx);
            let end = message.value().len();
            message.set_selected_range(end..end, cx);
            message.insert("one two three four five", window, cx);
        });
    });
    cx.run_until_parked();
    let typed = cx.read(|cx| commit.read(cx).message_input().read(cx).value().to_string());
    assert_eq!(typed, "Fix\n\none two three four\nfive");

    // No blank line after the subject: the commit asks instead.
    win(cx, opened.window, |window, cx| {
        let message = commit.read(cx).message_input().clone();
        message.update(cx, |message, cx| {
            message.set_value("Simplify main\nno blank line", window, cx)
        });
        commit.update(cx, |commit, cx| commit.commit(false, window, cx));
    });
    settle(cx, |_| false).await;
    let log = vcs::git::read::log(repo.root(), 0, 10).unwrap();
    assert_eq!(log[0].subject(), "Initial commit", "nothing was committed");
    assert!(win(cx, opened.window, |window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.has_active_dialog(cx)
    }));

    // Commit Anyway.
    win(cx, opened.window, |window, cx| {
        commit.update(cx, |commit, cx| commit.commit_now(false, window, cx));
    });
    let committed = settle(cx, |_| {
        vcs::git::read::log(repo.root(), 0, 10).is_ok_and(|log| log[0].subject() == "Simplify main")
    })
    .await;
    assert!(committed);
}

#[gpui_kit::test]
async fn merge_editor_accepts_one_hunk_then_stages_the_edited_result(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;

    setup(cx);
    let repo = repo();
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("README.md", "theirs\n");
    repo.commit_all("on feature");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", "ours\n");
    repo.commit_all("on main");
    let merge = test_git(repo.root())
        .run(["merge", "feature"], None)
        .await
        .unwrap();
    assert!(!merge.is_success());
    let opened = open(cx, &repo).await;
    let commit = cx.read(|cx| opened.session.read(cx).commit_view().clone());
    assert!(
        settle(cx, |cx| commit.read(cx).rows().iter().any(
            |row| row.node() == &ChangeNode::Group(ChangeGroup::Conflicts)
        ))
        .await
    );
    commit.update(cx, |commit, cx| {
        commit.set_checked(&ChangeNode::File("README.md".into()), true, cx);
        assert!(commit.checked_paths().is_empty());
    });
    win(cx, opened.window, |window, cx| {
        actions::run_action("CheckinProject", window, cx);
        window.render_frame(cx);
        window.click("resolve-conflict-README.md", cx);
    });
    cx.run_until_parked();
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.click("Accept Both", cx);
        window.input("edited ", cx);
        window.click("merge-save", cx);
    });
    assert!(
        settle(cx, |cx| !commit.read(cx).rows().iter().any(|row| row
            .node()
            == &ChangeNode::Group(ChangeGroup::Conflicts)))
        .await
    );
    assert_eq!(repo.git(&["ls-files", "-u"]), "");
    assert_eq!(repo.git(&["show", ":README.md"]), "edited ours\ntheirs\n");
}

#[gpui_kit::test]
async fn git_menu_uses_the_active_file_for_history_and_rollback(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;

    setup(cx);
    let repo = repo();
    repo.write("other.txt", "different file\n");
    repo.commit_all("unrelated");
    repo.write("README.md", "local changes\n");
    let opened = open(cx, &repo).await;
    let path = repo.path("README.md");
    let editor = win(cx, opened.window, |window, cx| {
        cx.new(|cx| FileEditor::open(path.clone(), window, cx))
    });
    let log = cx.read(|cx| opened.session.read(cx).log_view().clone());
    assert!(
        settle(cx, |cx| {
            matches!(editor.read(cx).load_state(), editor::LoadState::Loaded)
                && opened
                    .session
                    .read(cx)
                    .repository()
                    .read(cx)
                    .change_of(&path)
                    .is_some()
                && log.read(cx).commits().len() == 2
        })
        .await
    );
    opened.session.update(cx, |session, cx| {
        session.set_active_editor(Some(editor.clone()), cx)
    });
    win(cx, opened.window, |window, cx| {
        actions::run_action("Vcs.ShowTabbedFileHistory", window, cx);
    });
    assert!(settle(cx, |cx| log.read(cx).commits().len() == 1).await);
    assert_eq!(
        cx.read(|cx| log.read(cx).commits()[0].subject().to_owned()),
        "Initial commit"
    );
    win(cx, opened.window, |window, cx| {
        actions::run_action("ChangesView.Rollback", window, cx);
        assert!(window.has_active_dialog(cx));
        window.close_dialog(cx);
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), "local changes\n");
}
