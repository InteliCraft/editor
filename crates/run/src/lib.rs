//! Run configurations, the Run tool window, test results and gutter run
//! markers.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`RunConfiguration`], [`RunConfigurations`] | What to run (Cargo commands, shell scripts) and the project's saved list. |
//! | [`CargoWorkspace`] | `cargo metadata`: packages, targets, and the Rust plugin's default configurations. |
//! | [`RunController`] | One project window's runs: the executor, the Run widget, the actions, the gutter markers. |
//! | [`RunToolWindow`] | The Run tool window: a tab per run, the run toolbar, the console. |
//! | [`TestResultsView`] | The test tree and status line of a Cargo test run, from libtest's output. |
//! | [`Console`], [`ActiveConsole`] | The console seam; see [`console`](crate::Console). |
//! | [`runnables`], [`runnable_at`] | `fn main`, `#[test]` functions and test modules in Rust source. |
//!
//! Call [`init`] once at startup, before project windows open (it installs
//! the popup layer windows are created with), then build a
//! [`RunController`] per project window.
//!
//! # Actions
//!
//! The IntelliJ ids, as the bundled keymap binds them: `Run` (Shift+F10),
//! `RunClass` (Ctrl+Shift+F10), `Debug` (Shift+F9, which asks the
//! debugger crate through [`RunEvent::DebugRequested`]), `Stop` (Ctrl+F2), `Rerun` (Ctrl+F5),
//! `ChooseRunConfiguration` (Alt+Shift+F10) and `editRunConfigurations`.

mod config;
mod console;
mod context;
mod controller;
mod detect;
mod dialog;
mod js;
mod libtest;
mod popup;
mod services;
mod tests_view;
mod view;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Global, Window, point};
use ij_theme::{ActiveIjTheme as _, ij_px};

pub use config::{
    BUN_TYPE, CARGO_TYPE, CONFIGURATION_TYPES, CargoCommand, CargoSettings, CargoTarget,
    ConfigurationKind, DENO_TYPE, EnvVar, JsSettings, NODE_JS_TYPE, NPM_TYPE, NpmSettings,
    RunConfiguration, RunConfigurations, SHELL_SCRIPT_TYPE, ShellSettings, TEMPORARY_LIMIT,
    env_display, parse_env,
};
pub use console::{
    ActiveConsole, Console, ConsoleBuffer, ConsoleLine, ContentType, InputHandler, PlainConsole,
    strip_ansi,
};
pub use context::{Runnable, RunnableKind, runnable_at, runnable_at_in, runnables, runnables_in};
pub use controller::{BUILD_PROJECT, RUN_TOOL_WINDOW, RunController, RunEvent, RunId, RunStatus};
pub use detect::{CargoWorkspace, PackageInfo, TargetInfo, TargetKind, cargo_metadata};
pub use dialog::{EditConfigurationsDialog, open_edit_configurations};
pub use js::{
    JsRuntime, detect_configurations as detect_js_configurations, file_configuration, is_js_file,
    is_test_file, project_root as js_project_root, runtime_for,
};
pub use libtest::{
    LibtestParser, StatusTone, Suite, SuiteSummary, TestResult, TestRun, TestStatus,
    format_duration, status_line,
};
pub use popup::{is_popup_open, open_popup_menu};
pub use process::Output;
pub use services::{SERVICES_TOOL_WINDOW, ServiceGroup, ServiceRun, ServicesView, service_groups};
pub use tests_view::{TestNodeId, TestResultsEvent, TestResultsView, TestSelection, TestTree};
pub use view::RunToolWindow;

/// Build Tools settings, shared by Build and Rebuild. Only this fixed
/// vocabulary is used to assemble Cargo arguments.
#[derive(Default)]
struct BuildFlags(Vec<&'static str>);

impl Global for BuildFlags {}

/// Update Cargo build defaults for all current and future projects.
pub fn set_build_options(release: bool, workspace: bool, offline: bool, cx: &mut App) {
    let flags = [
        (release, "--release"),
        (workspace, "--workspace"),
        (offline, "--offline"),
    ]
    .into_iter()
    .filter_map(|(on, flag)| on.then_some(flag))
    .collect();
    cx.set_global(BuildFlags(flags));
}

fn build_flags(cx: &App) -> &[&'static str] {
    cx.try_global::<BuildFlags>()
        .map_or(&[], |flags| flags.0.as_slice())
}

/// Marks that [`init`] ran.
struct Initialized;

impl Global for Initialized {}

/// Installs the run popup layer and the run action handlers. Idempotent.
/// Windows opened before the first call have no popups.
pub fn init(cx: &mut App) {
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    actions::init(cx);
    popup::init(cx);
    let registry = ActionRegistry::global_mut(cx);
    for (id, text) in [
        ("Run", "Run"),
        ("RunClass", "Run Context Configuration"),
        ("Debug", "Debug"),
        ("Stop", "Stop"),
        ("Rerun", "Rerun"),
        ("ChooseRunConfiguration", "Run…"),
        ("ChooseDebugConfiguration", "Debug…"),
        ("CompileDirty", "Build Project"),
        ("CompileProject", "Rebuild Project"),
        ("editRunConfigurations", "Edit Configurations…"),
    ] {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(id, text));
        }
    }
    registry.on_run("Run", |window, cx| {
        with_controller(window, cx, |controller, window, cx| {
            controller.run_selected(window, cx);
        })
    });
    registry.on_run("RunClass", |window, cx| {
        with_controller(window, cx, |controller, window, cx| {
            controller.run_context(window, cx);
        })
    });
    // The debugger crate starts the session on `RunEvent::DebugRequested`.
    registry.on_run("Debug", |window, cx| {
        with_controller(window, cx, |controller, _, cx| {
            controller.debug_selected(cx);
        })
    });
    registry.on_run("Stop", |window, cx| {
        let position = header_position(window, cx);
        with_controller(window, cx, |controller, window, cx| {
            controller.stop_action(position, window, cx)
        })
    });
    registry.on_run("Rerun", |window, cx| {
        with_controller(window, cx, |controller, window, cx| {
            controller.rerun_action(window, cx)
        })
    });
    registry.on_run("ChooseRunConfiguration", |window, cx| {
        // From the Run widget, the popup opens under its selector
        // (`showUnderneathOf`); from the keyboard, near the window's top.
        let header = header_position(window, cx);
        with_controller(window, cx, |controller, window, cx| {
            let position = match header {
                Some(position) => controller
                    .run_selector_bounds(cx)
                    .map_or(position, |bounds| bounds.bottom_left()),
                None => popup::default_position(window),
            };
            controller.choose_configuration(position, window, cx)
        })
    });
    registry.on_run("ChooseDebugConfiguration", |window, cx| {
        with_controller(window, cx, |controller, window, cx| {
            controller.choose_debug_configuration(window, cx);
        });
    });
    registry.on_run("CompileProject", rebuild_project);
    // Build | Build Project: `cargo build` in a Run tab.
    registry.on_run("CompileDirty", |window, cx| {
        with_controller(window, cx, |controller, window, cx| {
            if controller.build_project(window, cx).is_none() {
                unavailable_build(window, cx);
            }
        })
    });
    registry.on_run("editRunConfigurations", |window, cx| {
        if let Some(controller) = RunController::for_window(window, cx) {
            open_edit_configurations(controller, None, window, cx);
        }
    });
}

fn unavailable_build(window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, |alert, _, _| {
        alert.title("Build Project")
            .description("No Cargo project or build configuration was found. Add a configuration named build in Run → Edit Configurations.")
            .ok_text("Close").on_ok(|_, _, _| true)
    });
}

/// Confirm removal of build outputs before scheduling the clean build.
/// The configuration is fixed and receives no project-controlled shell text.
fn rebuild_project(window: &mut Window, cx: &mut App) {
    let Some(controller) = RunController::for_window(window, cx) else {
        return;
    };
    let runs = controller.read(cx);
    let (config, description) = if runs.root().join("Cargo.toml").is_file() {
        let flags = build_flags(cx);
        let build = format!("cargo build {}", flags.join(" "));
        let clean = if flags.contains(&"--offline") {
            "cargo clean --offline"
        } else {
            "cargo clean"
        };
        let mut shell = ShellSettings::new(format!("{clean} && {build}"));
        if cfg!(windows) {
            shell.interpreter = "powershell.exe".into();
            shell.script =
                format!("{clean}; if ($LASTEXITCODE -eq 0) {{ {build} }}; exit $LASTEXITCODE");
        }
        (
            RunConfiguration::shell("Rebuild Project", shell),
            "Run cargo clean and cargo build? This removes the Cargo workspace’s build artifacts before rebuilding.",
        )
    } else if let Some(config) = runs.configurations().get("rebuild") {
        (config.clone(), "Run this project’s rebuild configuration?")
    } else {
        window.open_alert_dialog(cx, |alert, _, _| {
            alert.title("Rebuild Project")
                .description("No Cargo project or rebuild configuration was found. Add a configuration named rebuild in Run → Edit Configurations.")
                .ok_text("Close").on_ok(|_, _, _| true)
        });
        return;
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        let controller = controller.clone();
        let config = config.clone();
        alert
            .title("Rebuild Project?")
            .description(description)
            .show_cancel(true)
            .ok_text("Rebuild")
            .on_ok(move |_, window, cx| {
                controller.update(cx, |runs, cx| runs.run(config.clone(), window, cx));
                true
            })
    });
}

fn with_controller(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut RunController, &mut Window, &mut Context<RunController>),
) {
    if let Some(controller) = RunController::for_window(window, cx) {
        controller.update(cx, |controller, cx| f(controller, window, cx));
    }
}

/// Under the pointer, at the header's bottom edge, when the action came
/// from a click in the header (the Run widget); `None` otherwise.
fn header_position(window: &Window, cx: &App) -> Option<gpui_kit::Point<gpui_kit::Pixels>> {
    let height = ij_px(cx.ij_tokens().main_toolbar().height(), cx);
    let mouse = window.mouse_position();
    (mouse.y < height).then(|| point(mouse.x, height))
}
