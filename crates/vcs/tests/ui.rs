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
        settle(cx, |cx| commit.read(cx).rows().len() == 5).await,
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
    assert_eq!(
        labels,
        [
            "Changes",
            "src",
            "main.rs",
            "Unversioned Files",
            "notes.txt"
        ]
    );
    // The tracked change starts checked, the unversioned file does not.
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
    // The newest commit is selected and its files are read.
    let selected = cx.read(|cx| log.read(cx).selected().cloned());
    assert_eq!(
        selected.as_ref(),
        cx.read(|cx| log.read(cx).commits().first().map(|c| c.id().clone()))
            .as_ref()
    );
    // The window draws with the Git tool window open.
    win(cx, opened.window, |window, cx| {
        let manager = opened.workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.show(vcs::VCS_TOOL_WINDOW, window, cx)
        });
        window.refresh();
    });
    cx.run_until_parked();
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
