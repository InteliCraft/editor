//! UI integration tests of the debugger in a composed project window:
//! Shift+F9 stops at a breakpoint, the Debug tool window shows frames and
//! variables, F8 moves the execution line, F9 runs to the end, and Stop
//! ends a session. Once against CodeLLDB when it is installed, once
//! against the scripted fake adapter.

use std::path::PathBuf;
use std::time::Duration;

use dap::testing::FakeDebuggee;
use debugger::{DEBUG_TOOL_WINDOW, DebugSession, DebuggerController, SessionState};
use editor::{BreakpointState, FileEditor, LoadState};
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, Focusable as _, SharedString, Task,
    TestAppContext, Window,
};
use ij_assets::icons;
use intelicraft::{AppOptions, Intelicraft, Storage};
use workspace::Workspace;

const MAIN_RS: &str = "fn main() {\n    let items = vec![1, 2, 3];\n    let total: i32 = items.iter().sum();\n    let doubled = total * 2;\n    println!(\"total {total} {doubled}\");\n}\n";

/// The zero-based row of `let total`: one breakpoint location, unlike the
/// `println!` line.
const BREAKPOINT_ROW: usize = 2;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("tiny");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(root.join("src/main.rs"), MAIN_RS).unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

struct Opened {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    debugger: Entity<DebuggerController>,
    editor: Entity<FileEditor>,
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

/// Waits, on `entity`'s events, until `done` holds; panics after `timeout`.
async fn wait_until<T: gpui_kit::EventEmitter<E> + 'static, E: Clone + 'static>(
    cx: &mut TestAppContext,
    entity: &Entity<T>,
    timeout: Duration,
    what: &str,
    done: impl Fn(&T, &App) -> bool,
) {
    let mut events = cx.events(entity);
    let (expired, mut timer) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(timeout);
        let _ = expired.send(());
    });
    loop {
        cx.run_until_parked();
        if cx.read(|cx| done(entity.read(cx), cx)) {
            return;
        }
        futures::select_biased! {
            _ = events.next().fuse() => {}
            _ = (&mut timer).fuse() => panic!("timed out waiting for {what}"),
        }
    }
}

/// Opens the fixture project with `src/main.rs` in the editor.
async fn open(cx: &mut TestAppContext, fixture: &Fixture) -> Opened {
    cx.executor().allow_parking();
    let options = AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone()));
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
    });
    let opened = cx.update(|cx| intelicraft::open_project(&fixture.root, cx));
    let (window, workspace) = opened.await.expect("open the project window");
    cx.run_until_parked();
    let session = cx.read(|cx| Intelicraft::session(window, cx).expect("a project session"));
    let debugger = cx.read(|cx| session.read(cx).debugger().clone());
    let path = fixture.root.join("src/main.rs");
    let editor = win(cx, window, |window, cx| {
        let tab = session
            .update(cx, |session, cx| session.open_file(&path, window, cx))
            .expect("the file tab");
        tab.read(cx).editor().clone()
    });
    wait_until(
        cx,
        &editor,
        Duration::from_secs(10),
        "the file to load",
        |editor, _| editor.load_state() == &LoadState::Loaded,
    )
    .await;
    cx.run_until_parked();
    Opened {
        window,
        workspace,
        debugger,
        editor,
    }
}

/// The keystroke the active keymap binds to `action` (the KDE keymap moves
/// some of the debugger's keys).
fn key_for(action: &str, cx: &App) -> String {
    let keymap = actions::ActiveKeymap::get(cx).expect("an installed keymap");
    keymap
        .shortcuts(action)
        .iter()
        .find_map(|shortcut| match shortcut {
            actions::Shortcut::Keyboard(keys) => keys.to_gpui().ok(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no keyboard shortcut for {action}"))
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, action: &'static str) {
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        let key = key_for(action, cx);
        window.press(&key, cx);
    });
}

fn selected(cx: &mut TestAppContext, opened: &Opened) -> Entity<DebugSession> {
    cx.read(|cx| {
        opened
            .debugger
            .read(cx)
            .selected_session(cx)
            .cloned()
            .expect("a debug session")
    })
}

async fn wait_for_stop(cx: &mut TestAppContext, opened: &Opened, line: u32, what: &str) {
    wait_until(
        cx,
        &opened.debugger,
        Duration::from_secs(180),
        what,
        move |debugger, cx| {
            debugger.selected_session(cx).is_some_and(|session| {
                let session = session.read(cx);
                if let SessionState::Failed(error) = session.state() {
                    panic!("the session failed: {error}");
                }
                session.is_stopped()
                    && session.variables_loaded()
                    && session
                        .execution_point()
                        .is_some_and(|(_, at, _)| at == line)
            })
        },
    )
    .await;
}

async fn wait_for_end(cx: &mut TestAppContext, opened: &Opened, what: &str) {
    wait_until(
        cx,
        &opened.debugger,
        Duration::from_secs(60),
        what,
        |debugger, cx| {
            debugger
                .selected_session(cx)
                .is_some_and(|session| !session.read(cx).is_live())
        },
    )
    .await;
}

/// Ctrl+F8 on the caret's line sets the breakpoint.
fn set_breakpoint(cx: &mut TestAppContext, opened: &Opened) {
    win(cx, opened.window, |window, cx| {
        opened.editor.update(cx, |editor, cx| {
            let offset = editor.row_start_offset(BREAKPOINT_ROW, cx);
            editor.navigate_to(offset, cx);
        });
        let focus = opened.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    press(cx, opened.window, "ToggleLineBreakpoint");
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            opened.editor.read(cx).breakpoint_rows(cx),
            [BREAKPOINT_ROW],
            "Ctrl+F8 toggles a breakpoint at the caret"
        );
        let store = opened.debugger.read(cx).breakpoints().read(cx);
        assert_eq!(store.len(), 1);
        assert_eq!(
            opened.editor.read(cx).breakpoint_state(BREAKPOINT_ROW),
            BreakpointState::Set
        );
    });
}

/// From the first stop to the end: frames and variables, F8, F9.
async fn step_and_resume(cx: &mut TestAppContext, opened: &Opened) {
    let line = BREAKPOINT_ROW as u32 + 1;
    wait_for_stop(cx, opened, line, "the breakpoint").await;
    let session = selected(cx, opened);

    cx.read(|cx| {
        let read = session.read(cx);
        assert!(
            read.frames()[0].name.contains("main"),
            "{:?}",
            read.frames()[0]
        );
        let items = read
            .variables()
            .iter()
            .find(|node| node.name().as_ref() == "items")
            .expect("the local `items`");
        assert!(items.has_children());
        // The editor shows where it stopped, on a verified breakpoint.
        let editor = opened.editor.read(cx);
        assert_eq!(
            editor.execution_point().map(|p| p.row()),
            Some(BREAKPOINT_ROW)
        );
        assert_eq!(
            editor.breakpoint_state(BREAKPOINT_ROW),
            BreakpointState::Verified
        );
        assert_eq!(
            editor.caret().0,
            BREAKPOINT_ROW + 1,
            "the editor went to the line"
        );
        // The Debug tool window opened, and the Run widget shows the
        // suspended session: Resume, Rerun Debug and Stop.
        let manager = opened.workspace.read(cx).tool_windows().read(cx);
        assert!(manager.is_visible(DEBUG_TOOL_WINDOW));
        let widget = opened.workspace.read(cx).run_widget();
        assert_eq!(
            (widget.running, widget.debugging, widget.paused),
            (0, 1, true)
        );
    });
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("debug-tool-window").is_some());
    });

    // `items` shows its elements once expanded.
    let items: Vec<SharedString> = vec!["items".into()];
    session.update(cx, |session, cx| session.expand(items.clone(), cx));
    let path = items.clone();
    wait_until(
        cx,
        &session,
        Duration::from_secs(30),
        "the children of `items`",
        move |session, _| {
            session
                .variable(&path)
                .is_some_and(|n| n.children().len() >= 3)
        },
    )
    .await;
    win(cx, opened.window, |window, cx| window.render_frame(cx));

    // F8 moves the execution line.
    press(cx, opened.window, "StepOver");
    wait_for_stop(cx, opened, line + 1, "the step").await;
    cx.read(|cx| {
        let editor = opened.editor.read(cx);
        assert_eq!(
            editor.execution_point().map(|p| p.row()),
            Some(BREAKPOINT_ROW + 1)
        );
        let inline: Vec<String> = editor.inline_values().iter().map(|v| v.text()).collect();
        assert!(
            inline.iter().any(|text| text.starts_with("items: ")),
            "{inline:?}"
        );
    });

    // F9 runs to the end.
    press(cx, opened.window, "Resume");
    wait_for_end(cx, opened, "the program to exit").await;
    cx.run_until_parked();
    cx.read(|cx| {
        let read = session.read(cx);
        assert_eq!(read.state(), &SessionState::Terminated(Some(0)));
        let console = read.console_text(cx);
        assert!(console.contains("total 6 12"), "{console}");
        assert!(
            console.contains("Process finished with exit code 0"),
            "{console}"
        );
        let editor = opened.editor.read(cx);
        assert_eq!(editor.execution_point(), None);
        assert!(editor.inline_values().is_empty());
        assert_eq!(
            editor.breakpoint_state(BREAKPOINT_ROW),
            BreakpointState::Set
        );
        assert_eq!(opened.workspace.read(cx).run_widget().debugging, 0);
    });
}

#[gpui_kit::test]
async fn shift_f9_debugs_a_cargo_binary_under_codelldb(cx: &mut TestAppContext) {
    if dap::ToolLocator::standard(None)
        .locate(dap::CODELLDB)
        .is_none()
    {
        eprintln!("skipped: CodeLLDB is not installed (cargo xtask setup-tools codelldb)");
        return;
    }
    let fixture = fixture();
    let opened = open(cx, &fixture).await;
    set_breakpoint(cx, &opened);

    // `cargo metadata` adds the binary's configuration, which is debuggable.
    let runs = cx.read(|cx| {
        Intelicraft::session(opened.window, cx)
            .expect("a project session")
            .read(cx)
            .run_controller()
            .clone()
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(60),
        "the Cargo configuration",
        |runs, _| {
            runs.configurations()
                .selected()
                .is_some_and(|config| runs.is_debuggable(config))
        },
    )
    .await;
    cx.read(|cx| assert!(opened.workspace.read(cx).run_widget().debuggable));

    press(cx, opened.window, "Debug");
    step_and_resume(cx, &opened).await;

    // Debug again, then Stop ends the session at the breakpoint.
    press(cx, opened.window, "Debug");
    wait_for_stop(cx, &opened, BREAKPOINT_ROW as u32 + 1, "the second session").await;
    assert_eq!(cx.read(|cx| opened.debugger.read(cx).sessions().count()), 1);
    press(cx, opened.window, "Stop");
    wait_for_end(cx, &opened, "Stop to end the session").await;
    cx.read(|cx| {
        assert_eq!(opened.editor.read(cx).execution_point(), None);
        assert_eq!(opened.workspace.read(cx).run_widget().debugging, 0);
    });
}

fn start_fake(cx: &mut TestAppContext, opened: &Opened, fixture: &Fixture) {
    let debuggee = FakeDebuggee::new(fixture.root.join("src/main.rs"), 5).output(5, "total 6 12\n");
    win(cx, opened.window, |window, cx| {
        let target = debugger::testing::fake_target(debuggee, cx);
        opened.debugger.update(cx, |debugger, cx| {
            debugger.start_session(
                "tiny".into(),
                icons::run_configurations::APPLICATION,
                None,
                Task::ready(Ok(target)),
                window,
                cx,
            )
        });
    });
}

#[gpui_kit::test]
async fn the_same_flow_runs_against_the_fake_adapter(cx: &mut TestAppContext) {
    let fixture = fixture();
    let opened = open(cx, &fixture).await;
    set_breakpoint(cx, &opened);

    start_fake(cx, &opened, &fixture);
    step_and_resume(cx, &opened).await;

    // A new session replaces the tab; Stop ends it at the breakpoint.
    start_fake(cx, &opened, &fixture);
    wait_for_stop(cx, &opened, BREAKPOINT_ROW as u32 + 1, "the second session").await;
    assert_eq!(cx.read(|cx| opened.debugger.read(cx).sessions().count()), 1);
    press(cx, opened.window, "Stop");
    wait_for_end(cx, &opened, "Stop to end the session").await;

    // Muting and removing breakpoints reaches the gutter.
    opened
        .debugger
        .update(cx, |debugger, cx| debugger.toggle_mute(cx));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            opened.editor.read(cx).breakpoint_state(BREAKPOINT_ROW),
            BreakpointState::Muted
        );
    });
    let path = fixture.root.join("src/main.rs");
    opened.debugger.update(cx, |debugger, cx| {
        debugger.remove_breakpoint(&path, BREAKPOINT_ROW as u32 + 1, cx)
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(opened.editor.read(cx).breakpoint_rows(cx).is_empty());
        assert!(opened.debugger.read(cx).breakpoints().read(cx).is_empty());
    });
}

#[gpui_kit::test]
async fn the_evaluate_shortcut_opens_the_dialog(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;

    let fixture = fixture();
    let opened = open(cx, &fixture).await;
    set_breakpoint(cx, &opened);
    start_fake(cx, &opened, &fixture);
    wait_for_stop(cx, &opened, BREAKPOINT_ROW as u32 + 1, "the breakpoint").await;

    // The keymap's Evaluate Expression keystroke (Alt+F8, Shift+Alt+8 in
    // the KDE keymap) opens the dialog from the editor.
    win(cx, opened.window, |window, cx| {
        let focus = opened.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    press(cx, opened.window, "EvaluateExpression");
    cx.run_until_parked();
    win(cx, opened.window, |window, cx| {
        assert!(window.has_active_dialog(cx), "the Evaluate dialog opened");
        window.render_frame(cx);
        window.input("total", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    // Enter evaluates and keeps the dialog open, as IntelliJ's does.
    win(cx, opened.window, |window, cx| {
        assert!(window.has_active_dialog(cx), "Enter kept the dialog open");
    });
}

#[gpui_kit::test]
async fn breakpoints_survive_reopening_the_project(cx: &mut TestAppContext) {
    let fixture = fixture();
    let opened = open(cx, &fixture).await;
    set_breakpoint(cx, &opened);
    let file = cx.read(|cx| {
        Intelicraft::storage(cx)
            .breakpoints_file(&fixture.root)
            .expect("a breakpoints file")
    });
    let saved = std::fs::read_to_string(&file).expect("the breakpoints were saved");
    assert!(saved.contains("src/main.rs"), "{saved}");
    assert!(
        !saved.contains(fixture.root.to_str().unwrap()),
        "paths are relative to the project: {saved}"
    );

    // Close the window, then open the project again.
    win(cx, opened.window, |window, _| window.remove_window());
    drop(opened);
    cx.run_until_parked();
    let reopened = open(cx, &fixture).await;
    cx.read(|cx| {
        let store = reopened.debugger.read(cx).breakpoints().read(cx);
        let path = fixture.root.join("src/main.rs");
        assert_eq!(store.len(), 1);
        assert!(store.get(&path, BREAKPOINT_ROW as u32 + 1).is_some());
        assert_eq!(
            reopened.editor.read(cx).breakpoint_rows(cx),
            [BREAKPOINT_ROW],
            "the editor shows the saved breakpoint"
        );
    });
}

/// Opens the Debug tool window, which IntelliJ keeps off the stripe until
/// something was debugged.
fn show_debug_window(cx: &mut TestAppContext, opened: &Opened) {
    win(cx, opened.window, |window, cx| {
        let manager = opened.workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| {
            manager.show(DEBUG_TOOL_WINDOW, window, cx)
        });
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn the_empty_debug_window_debugs_the_selected_configuration(cx: &mut TestAppContext) {
    let fixture = fixture();
    let opened = open(cx, &fixture).await;
    set_breakpoint(cx, &opened);

    // The fake adapter debugs the configuration called "Fake tiny".
    let source = fixture.root.join("src/main.rs");
    cx.update(|cx| {
        let debuggee = FakeDebuggee::new(source.clone(), 5);
        let target = debugger::testing::fake_target(debuggee, cx);
        debugger::register_debuggable(cx, |config| config.name == "Fake tiny");
        debugger::register_launcher(cx, move |config, _, _| {
            (config.name == "Fake tiny").then(|| Task::ready(Ok(target.clone())))
        });
    });
    let runs = cx.read(|cx| opened.debugger.read(cx).run_controller().clone());

    // Without sessions the window shows IntelliJ's empty text; the
    // "Debug 'X'" line waits for a debuggable selected configuration.
    show_debug_window(cx, &opened);
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("debug-empty-state").is_some());
        assert!(window.try_find("debug-empty-configurations").is_some());
    });
    runs.update(cx, |runs, cx| {
        runs.add_configuration(
            run::RunConfiguration::cargo(
                "Fake tiny",
                run::CargoSettings::new(run::CargoCommand::Run).package("tiny"),
            ),
            cx,
        )
    });
    cx.run_until_parked();

    // Its link debugs that configuration.
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("debug-empty-selected").label(),
            Some("Debug 'Fake tiny'")
        );
        window.click("debug-empty-selected", cx);
    });
    wait_for_stop(cx, &opened, BREAKPOINT_ROW as u32 + 1, "the linked session").await;
    cx.read(|cx| {
        let session = opened.debugger.read(cx).selected_session(cx).unwrap();
        assert_eq!(session.read(cx).name().as_ref(), "Fake tiny");
    });
    win(cx, opened.window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("debug-empty-state").is_none());
    });
}
