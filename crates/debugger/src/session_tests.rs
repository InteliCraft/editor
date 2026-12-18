//! [`DebugSession`] against the scripted fake adapter: the state machine,
//! the lazy caches, the breakpoint sync and child sessions.

use std::path::{Path, PathBuf};

use dap::testing::FakeDebuggee;
use dap::{AdapterRegistry, ToolLocator};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, Render, SharedString,
    Task, TestAppContext, Window, WindowOptions, div,
};
use ij_assets::icons;

use crate::breakpoints::BreakpointStore;
use crate::session::{DebugSession, NodeKind, SessionId, SessionState};
use crate::{DebugTarget, testing::fake_target};

struct Host;

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn source() -> PathBuf {
    PathBuf::from("/demo/src/main.rs")
}

async fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
    // The console's engine thread wakes the executor.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
    });
    let (handle, _) = cx
        .update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Host)))
        .await
        .expect("open the test window");
    handle
}

fn start(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    target: impl FnOnce(&mut App) -> (DebugTarget, AdapterRegistry, ToolLocator) + 'static,
    lines: &[u32],
) -> (Entity<DebugSession>, Entity<BreakpointStore>) {
    let lines = lines.to_vec();
    cx.update_window(window, |_, window, cx| {
        let store = cx.new(|_| {
            let mut store = BreakpointStore::new();
            store.set_lines(&source(), lines);
            store
        });
        let (target, adapters, locator) = target(cx);
        let session_store = store.clone();
        let session = cx.new(|cx| {
            DebugSession::start(
                SessionId(1),
                "demo".into(),
                icons::run_configurations::APPLICATION,
                None,
                Task::ready(Ok(target)),
                adapters,
                locator,
                session_store,
                window,
                cx,
            )
        });
        (session, store)
    })
    .unwrap()
}

fn fake(
    debuggee: FakeDebuggee,
) -> impl FnOnce(&mut App) -> (DebugTarget, AdapterRegistry, ToolLocator) {
    move |cx| {
        let target = fake_target(debuggee, cx);
        let (adapters, locator) = crate::registry_snapshot(cx);
        (target, adapters, locator)
    }
}

fn top_line(session: &Entity<DebugSession>, cx: &mut TestAppContext) -> Option<u32> {
    cx.read(|cx| session.read(cx).frames().first().map(|frame| frame.line))
}

/// Runs the app until `done` holds. A child session talks to the fake
/// adapter over a real socket, so parking alone does not wait for it.
fn settle(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..500 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the session did not settle within five seconds");
}

fn path(names: &[&str]) -> Vec<SharedString> {
    names
        .iter()
        .map(|name| SharedString::from(name.to_string()))
        .collect()
}

#[gpui_kit::test]
async fn a_session_stops_steps_resumes_and_ends(cx: &mut TestAppContext) {
    let window = window(cx).await;
    let debuggee = FakeDebuggee::new(source(), 8).output(4, "hello\n");
    let (session, store) = start(cx, window, fake(debuggee), &[4, 6]);
    cx.read(|cx| {
        assert!(matches!(
            session.read(cx).state(),
            SessionState::Starting(_)
        ))
    });
    cx.run_until_parked();

    // Stopped at the first breakpoint, with threads, frames and locals.
    cx.read(|cx| {
        let session = session.read(cx);
        assert_eq!(session.state(), &SessionState::Stopped);
        assert_eq!(
            session.stop_reason().map(|r| r.as_ref()),
            Some("breakpoint")
        );
        assert_eq!(
            session.selected_thread().map(|t| t.name.as_str()),
            Some("main")
        );
        assert_eq!(session.frames().len(), 3);
        assert_eq!(session.execution_point(), Some((source(), 4, true)));
        let names: Vec<_> = session
            .variables()
            .iter()
            .map(|n| n.name().to_string())
            .collect();
        assert_eq!(
            names,
            ["items", "count", "name", "Static"].map(String::from)[..3]
        );
        assert!(session.variables_loaded());
        assert_eq!(session.breakpoint_verified(&source(), 4), Some(true));
        assert_eq!(session.breakpoint_verified(&source(), 6), Some(true));
        assert_eq!(session.breakpoint_verified(&source(), 5), None);
    });

    // Children load on expansion only.
    cx.read(|cx| assert!(session.read(cx).variables()[0].children().is_empty()));
    session.update(cx, |session, cx| session.expand(path(&["items"]), cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let session = session.read(cx);
        let items = session.variable(&path(&["items"])).unwrap();
        assert!(items.has_children() && session.is_expanded(&path(&["items"])));
        let children: Vec<_> = items
            .children()
            .iter()
            .map(|n| n.value().to_string())
            .collect();
        assert_eq!(children, ["1", "2", "3"]);
        assert_eq!(session.variable_rows().len(), 6);
    });

    // A watch, an evaluation and Set Value.
    session.update(cx, |session, cx| session.add_watch("items.len()", cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let watch = &session.read(cx).variables()[0];
        assert_eq!(
            (watch.kind(), watch.value().as_ref()),
            (NodeKind::Watch, "3")
        );
    });
    let sum = session.update(cx, |session, cx| session.evaluate("1 + 2", cx));
    assert_eq!(sum.await.unwrap().result, "3");
    let error = session.update(cx, |session, cx| session.evaluate("nope", cx));
    assert!(error.await.unwrap_err().contains("nope"));
    let set = session.update(cx, |session, cx| {
        session.set_value(&path(&["name"]), "\"gpui\"", cx)
    });
    set.await.unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let name = session.read(cx).variable(&path(&["name"])).unwrap().clone();
        assert_eq!(name.value().as_ref(), "\"gpui\"");
        assert!(name.is_changed());
    });

    // Step Over: the next line; `count` changed; the expansion is kept.
    session.update(cx, |session, cx| session.step_over(cx));
    cx.read(|cx| assert_eq!(session.read(cx).state(), &SessionState::Running));
    cx.run_until_parked();
    assert_eq!(top_line(&session, cx), Some(5));
    cx.read(|cx| {
        let session = session.read(cx);
        assert_eq!(session.stop_reason().map(|r| r.as_ref()), Some("step"));
        let count = session.variable(&path(&["count"])).unwrap();
        assert_eq!(count.value().as_ref(), "1");
        assert!(count.is_changed());
        assert!(!session.variable(&path(&["items"])).unwrap().is_changed());
        assert_eq!(
            session
                .variable(&path(&["items"]))
                .unwrap()
                .children()
                .len(),
            3
        );
        assert!(session.console_text(cx).contains("hello"));
    });

    // A breakpoint removed while stopped is not hit; one added is.
    store.update(cx, |store, cx| {
        store.set_lines(&source(), [7]);
        cx.notify();
    });
    cx.run_until_parked();
    session.update(cx, |session, cx| session.resume(cx));
    cx.run_until_parked();
    assert_eq!(top_line(&session, cx), Some(7));

    // Resume runs to the end.
    session.update(cx, |session, cx| session.resume(cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let session = session.read(cx);
        assert_eq!(session.state(), &SessionState::Terminated(Some(0)));
        assert!(!session.is_live());
        assert!(session.frames().is_empty() && session.variables().is_empty());
        assert!(
            session
                .console_text(cx)
                .contains("Process finished with exit code 0")
        );
        assert_eq!(session.breakpoint_verified(&source(), 7), None);
    });
}

#[gpui_kit::test]
async fn run_to_cursor_pause_and_stop(cx: &mut TestAppContext) {
    let window = window(cx).await;
    let (session, _store) = start(cx, window, fake(FakeDebuggee::new(source(), 9)), &[3]);
    cx.run_until_parked();
    assert_eq!(top_line(&session, cx), Some(3));

    // Run to Cursor stops on a line without a breakpoint, once.
    session.update(cx, |session, cx| session.run_to(source(), 6, cx));
    cx.run_until_parked();
    assert_eq!(top_line(&session, cx), Some(6));

    // Frames below the top one have their own (empty) variables.
    session.update(cx, |session, cx| session.select_frame(1, cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let session = session.read(cx);
        assert_eq!(session.selected_frame_index(), 1);
        assert!(session.variables().is_empty() && session.variables_loaded());
        assert!(session.locals().is_empty());
        assert!(session.execution_point().is_some_and(|(_, _, top)| !top));
    });

    // Stop ends the session.
    session.update(cx, |session, cx| session.stop(cx));
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(matches!(
            session.read(cx).state(),
            SessionState::Terminated(_)
        ));
        assert_eq!(session.read(cx).connection_count(), 0);
    });
}

#[gpui_kit::test]
async fn a_child_session_is_the_debuggee(cx: &mut TestAppContext) {
    let window = window(cx).await;
    let debuggee = FakeDebuggee::new(source(), 6).child_sessions(true);
    let (session, _store) = start(cx, window, fake(debuggee), &[4]);
    settle(cx, |cx| {
        cx.read(|cx| session.read(cx).state() == &SessionState::Stopped)
    });
    cx.read(|cx| {
        let session = session.read(cx);
        // The adapter's first session and the child it asked for.
        assert_eq!(session.connection_count(), 2);
        assert_eq!(session.state(), &SessionState::Stopped);
        assert_eq!(session.execution_point(), Some((source(), 4, true)));
        assert_eq!(session.breakpoint_verified(&source(), 4), Some(true));
    });
    session.update(cx, |session, cx| session.resume(cx));
    settle(cx, |cx| {
        cx.read(|cx| matches!(session.read(cx).state(), SessionState::Terminated(_)))
    });
    cx.read(|cx| assert_eq!(session.read(cx).state(), &SessionState::Terminated(Some(0))));
}

#[gpui_kit::test]
async fn a_missing_adapter_is_not_configured(cx: &mut TestAppContext) {
    let window = window(cx).await;
    let target = |_: &mut App| {
        (
            DebugTarget::new(dap::CODELLDB, dap::LaunchSpec::new(Path::new("/demo/demo"))),
            AdapterRegistry::builtin(),
            ToolLocator::empty(),
        )
    };
    let (session, _store) = start(cx, window, target, &[]);
    cx.run_until_parked();
    cx.read(|cx| {
        let session = session.read(cx);
        assert!(matches!(session.state(), SessionState::Failed(_)));
        let (adapter, tool) = session.not_installed().expect("the tool to install");
        assert_eq!((adapter.as_ref(), tool.as_ref()), ("CodeLLDB", "codelldb"));
        assert!(
            session
                .console_text(cx)
                .contains("cargo xtask setup-tools codelldb")
        );
    });
}
