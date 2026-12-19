//! The `debug` scene: the composed IDE stopped in a debug session. The
//! editor shows the execution point and the locals' inline values, the
//! Debug tool window the frames and the variables. The scripted fake
//! adapter stands in for a debugger, so the scene needs no installed tool
//! and is the same on every run. No IntelliJ capture yet.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use dap::testing::FakeDebuggee;
use debugger::DebuggerEvent;
use gpui_kit::{AnyView, App, SharedString, Task, Window, WindowButton};
use ij_assets::icons;
use intelicraft::{AppOptions, Intelicraft};
use run::{CargoCommand, CargoSettings, RunConfiguration};
use workspace::FrameButtons;

const MAIN_RS: &str = "\
fn main() {
    let items = vec![1, 2, 3];
    let name = \"intelicraft\";
    let mut count = 0;
    count += 1;
    println!(\"{name}: {count} of {}\", items.len());
}
";

/// The one-based line of the breakpoint: `count += 1`.
const BREAKPOINT_LINE: u32 = 5;

fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-debug")
        .join("inventory");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("src/main.rs", MAIN_RS),
    ] {
        let file = root.join(path);
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, text)?;
    }
    root.canonicalize()
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.set_project_color_index(6, cx);
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
    });
    let main = root.join("src/main.rs");
    intelicraft::open_file(&workspace, &main, window, cx);
    let session = Intelicraft::session(window.window_handle(), cx).expect("a project session");
    let debugger = session.read(cx).debugger().clone();

    // The header's Run widget shows the debugged configuration, as
    // IntelliJ's does.
    let runs = session.read(cx).run_controller().clone();
    runs.update(cx, |runs, cx| {
        runs.add_configuration(
            RunConfiguration::cargo(
                "Run inventory",
                CargoSettings::new(CargoCommand::Run).package("inventory"),
            ),
            cx,
        );
    });

    // A breakpoint, then a session of the fake adapter that stops on it.
    let breakpoint = main.clone();
    debugger.update(cx, |debugger, cx| {
        debugger.update_breakpoints(cx, |store| store.set_lines(&breakpoint, [BREAKPOINT_LINE]));
    });
    let target = debugger::testing::fake_target(FakeDebuggee::new(&main, 7), cx);
    debugger.update(cx, |debugger, cx| {
        debugger.start_session(
            "Run inventory".into(),
            icons::run_configurations::APPLICATION,
            None,
            Task::ready(Ok(target)),
            window,
            cx,
        );
    });

    // At the breakpoint: show the elements of `items` and step once, so the
    // scene has a changed value (`count`) on a line after the breakpoint.
    let stepped = Rc::new(Cell::new(false));
    cx.subscribe(&debugger, move |debugger, _: &DebuggerEvent, cx| {
        let Some(session) = debugger.read(cx).selected_session(cx).cloned() else {
            return;
        };
        let at_breakpoint = {
            let session = session.read(cx);
            session.variables_loaded()
                && session
                    .execution_point()
                    .is_some_and(|(_, line, _)| line == BREAKPOINT_LINE)
        };
        if at_breakpoint && !stepped.replace(true) {
            session.update(cx, |session, cx| {
                session.expand(vec![SharedString::from("items")], cx);
                session.step_over(cx);
            });
        }
    })
    .detach();
    workspace.into()
}

/// The `debug-empty` scene: the Debug tool window before anything was
/// debugged, with "Debug 'Run inventory'" for the selected configuration.
pub fn build_empty(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.set_project_color_index(6, cx);
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
    });
    intelicraft::open_file(&workspace, &root.join("src/main.rs"), window, cx);
    let session = Intelicraft::session(window.window_handle(), cx).expect("a project session");
    let runs = session.read(cx).run_controller().clone();
    runs.update(cx, |runs, cx| {
        runs.add_configuration(
            RunConfiguration::cargo(
                "Run inventory",
                CargoSettings::new(CargoCommand::Run).package("inventory"),
            ),
            cx,
        );
    });
    let manager = workspace.read(cx).tool_windows().clone();
    manager.update(cx, |manager, cx| {
        manager.show(debugger::DEBUG_TOOL_WINDOW, window, cx)
    });
    workspace.into()
}

/// The `evaluate-dialog` scene: the `debug` scene with Evaluate Expression
/// (Alt+F8) open on `items`, evaluated in the stopped frame.
pub fn after_evaluate(window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    let debugger = session.read(cx).debugger().clone();
    let dialog = debugger::open_evaluate(debugger, Some("items".to_owned()), window, cx);
    dialog.update(cx, |dialog, cx| dialog.evaluate(cx));
}
