//! UI integration tests of the Services tool window: the window's runs,
//! grouped by configuration type, and the service toolbar.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use intelicraft::{AppOptions, Intelicraft, Storage};
use run::{RunConfiguration, RunController, RunStatus, SERVICES_TOOL_WINDOW, ShellSettings};
use workspace::Workspace;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("tiny");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("README.md"), "# tiny\n").unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

async fn open(cx: &mut TestAppContext, fixture: &Fixture) -> (AnyWindowHandle, Entity<Workspace>) {
    cx.executor().allow_parking();
    let options = AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone()));
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
    });
    let opened = cx.update(|cx| intelicraft::open_project(&fixture.root, cx));
    let opened = opened.await.expect("open the project window");
    cx.run_until_parked();
    opened
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

/// Runs the app until `done`, failing after fifteen seconds.
async fn eventually(
    cx: &mut TestAppContext,
    what: &str,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !done(cx) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        cx.background_executor
            .timer(Duration::from_millis(20))
            .await;
        cx.run_until_parked();
    }
}

fn controller(cx: &mut TestAppContext, window: AnyWindowHandle) -> Entity<RunController> {
    cx.read(|cx| {
        Intelicraft::session(window, cx)
            .expect("a project session")
            .read(cx)
            .run_controller()
            .clone()
    })
}

fn open_services(cx: &mut TestAppContext, window: AnyWindowHandle, workspace: &Entity<Workspace>) {
    let visible = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            workspace
                .read(cx)
                .tool_windows()
                .read(cx)
                .is_visible(SERVICES_TOOL_WINDOW)
        })
    };
    let tool_windows = cx.read(|cx| workspace.read(cx).tool_windows().clone());
    win(cx, window, |window, cx| {
        tool_windows.update(cx, |manager, cx| {
            manager.activate(SERVICES_TOOL_WINDOW, window, cx)
        });
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| window.render_frame(cx));
    cx.run_until_parked();
    assert!(visible(cx), "the Services window shows");
}

#[gpui_kit::test]
async fn services_lists_a_running_configuration_and_stops_it(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;

    // Nothing has run: the empty text.
    open_services(cx, window, &workspace);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find_by_label("No services configured.")
                .is_some()
        );
    });

    let runs = controller(cx, window);
    let config = RunConfiguration::shell("Sleeper", ShellSettings::new("echo wo''ke; sleep 30"));
    let id = win(cx, window, |window, cx| {
        runs.update(cx, |runs, cx| runs.run(config, window, cx))
    });
    cx.run_until_parked();
    let console_text = |cx: &mut TestAppContext| {
        runs.read_with(cx, |runs, cx| runs.console_text(id, cx).unwrap_or_default())
    };
    eventually(cx, "the run's output", |cx| {
        console_text(cx).contains("woke")
    })
    .await;
    // Running opened the Run window, on the same side: back to Services.
    open_services(cx, window, &workspace);

    // The run sits under its configuration type.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find_by_label("Shell Script").is_some());
        assert!(window.try_find_by_label("Sleeper").is_some());
        window.click(format!("services-run-{id:?}"), cx);
        window.render_frame(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        runs.read_with(cx, |runs, _| runs.status(id).cloned()),
        Some(RunStatus::Running)
    );

    // Stop on the service toolbar ends it.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("services-stop", cx);
    });
    eventually(cx, "the run to stop", |cx| {
        matches!(
            runs.read_with(cx, |runs, _| runs.status(id).cloned()),
            Some(RunStatus::Finished(_))
        )
    })
    .await;
}
