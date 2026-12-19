//! The debugger: debug sessions on the Debug Adapter Protocol, the Debug
//! tool window, breakpoints, and what the editor shows while debugging.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`DebuggerController`] | One project window's debugger: its sessions, its breakpoints, the Debug tool window, the editor marks. |
//! | [`DebugSession`] | One debugged program: the state machine, the console, and per stop the threads, frames and variables, loaded lazily. |
//! | [`BreakpointStore`], [`BreakpointSync`] | The project's line breakpoints, and the `setBreakpoints` each adapter still needs. |
//! | [`DebugToolWindow`] | The Debug tool window: a tab per session, the debugger toolbar, Threads & Variables, Console. |
//! | [`DebugTarget`], [`register_launcher`] | How a run configuration becomes an adapter and a launch. |
//! | [`adapters`], [`tool_locator`] | The app's adapter registry and where adapters are installed. |
//!
//! Build a [`DebuggerController`] per project window, after its
//! [`run::RunController`]. Debugging starts from the run feature: the
//! `Debug` action and the gutter's "Debug 'X'" emit
//! [`run::RunEvent::DebugRequested`], which the controller answers.
//!
//! # Adding a language
//!
//! Register its adapter, say which configurations it debugs, and turn one
//! into a [`DebugTarget`]:
//!
//! ```no_run
//! # fn setup(cx: &mut gpui_kit::App) {
//! use gpui_kit::Task;
//! debugger::adapters(cx).register(dap::AdapterDescriptor::new("my-adapter", "Mine", "mine"));
//! debugger::register_debuggable(cx, |config| config.kind.type_name() == "Mine");
//! debugger::register_launcher(cx, |config, root, _cx| {
//!     (config.kind.type_name() == "Mine").then(|| {
//!         let spec = dap::LaunchSpec::new(root.join("main.mine")).cwd(root);
//!         Task::ready(Ok(debugger::DebugTarget::new("my-adapter", spec)))
//!     })
//! });
//! # }
//! ```
//!
//! # Actions
//!
//! The IntelliJ ids, as the bundled keymap binds them: `Resume` (F9),
//! `Pause`, `StepOver` (F8), `StepInto` (F7), `ForceStepInto`
//! (Alt+Shift+F7), `StepOut` (Shift+F8), `RunToCursor` (Alt+F9),
//! `EvaluateExpression` (Alt+F8), `ToggleLineBreakpoint` (Ctrl+F8),
//! `ViewBreakpoints` (Ctrl+Shift+F8), `XDebugger.MuteBreakpoints` and
//! `XDebugger.SetValue` (F2). `Stop` and `Rerun` act on a debug session
//! when the Debug tool window has focus or nothing else runs.

mod breakpoints;
mod cargo;
mod controller;
mod dialogs;
mod session;
#[cfg(test)]
mod session_tests;
#[cfg(feature = "test-support")]
pub mod testing;
mod view;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use dap::{AdapterRegistry, LaunchSpec, ToolLocator};
use gpui_kit::{App, AppContext as _, Context, Global, Task, Window};
use run::RunConfiguration;

pub use breakpoints::{BreakpointStore, BreakpointSync, LineBreakpoint};
pub use cargo::{Artifact, BuildOutput, build_spec, parse_build_output, pick_executable};
pub use controller::{DEBUG_TOOL_WINDOW, DebuggerController, DebuggerEvent, FileOpener};
pub use dialogs::{BreakpointsDialog, EvaluateDialog, open_breakpoints, open_evaluate};
pub use session::{
    DebugSession, DebugSessionEvent, NodeKind, NodePath, SessionId, SessionState, VariableNode,
    VariableRow,
};
pub use view::{DebugLayout, DebugToolWindow};

/// What to debug: an adapter from the registry and what to launch with it.
#[derive(Clone, Debug, PartialEq)]
pub struct DebugTarget {
    adapter: String,
    spec: LaunchSpec,
    log: Option<String>,
}

impl DebugTarget {
    /// Debugs `spec` with the adapter registered as `adapter`.
    pub fn new(adapter: impl Into<String>, spec: LaunchSpec) -> Self {
        Self {
            adapter: adapter.into(),
            spec,
            log: None,
        }
    }

    /// Text shown in the console before the program starts: what a build
    /// printed.
    pub fn log(mut self, log: impl Into<String>) -> Self {
        self.log = Some(log.into());
        self
    }

    /// The adapter's registry id.
    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    /// What to launch.
    pub fn spec(&self) -> &LaunchSpec {
        &self.spec
    }

    pub(crate) fn log_text(&self) -> Option<&str> {
        self.log.as_deref()
    }
}

/// Turns a run configuration into a [`DebugTarget`], or declines with
/// `None`. The task may do work first, such as a build.
pub type Launcher =
    Rc<dyn Fn(&RunConfiguration, &Path, &mut App) -> Option<Task<anyhow::Result<DebugTarget>>>>;

type Debuggable = Rc<dyn Fn(&RunConfiguration) -> bool>;

/// The debugger's app-wide state.
struct Debugger {
    adapters: AdapterRegistry,
    locator: ToolLocator,
    launchers: Vec<Launcher>,
    /// Shared with every window's Run controller, so a predicate
    /// registered later still counts.
    debuggable: Rc<RefCell<Vec<Debuggable>>>,
}

impl Global for Debugger {}

/// Installs the debugger's globals and action handlers. Idempotent; the
/// other functions of this crate call it themselves.
pub fn init(cx: &mut App) {
    if cx.has_global::<Debugger>() {
        return;
    }
    run::init(cx);
    let user_tools: Option<PathBuf> = dirs::data_dir().map(|dir| dir.join("intelicraft/tools"));
    let debuggable: Vec<Debuggable> = vec![Rc::new(cargo::is_debuggable)];
    let cargo_launcher: Launcher = Rc::new(|config, root, cx| {
        let build = cargo::debug_target(config, root)?;
        Some(cx.background_spawn(build))
    });
    cx.set_global(Debugger {
        adapters: AdapterRegistry::builtin(),
        locator: ToolLocator::standard(user_tools),
        launchers: vec![cargo_launcher],
        debuggable: Rc::new(RefCell::new(debuggable)),
    });
    register_actions(cx);
}

/// The app's adapter registry. It starts with CodeLLDB.
pub fn adapters(cx: &mut App) -> &mut AdapterRegistry {
    init(cx);
    &mut cx.global_mut::<Debugger>().adapters
}

/// Where adapters are looked for. Settings sets a path with
/// [`ToolLocator::set_override`].
pub fn tool_locator(cx: &mut App) -> &mut ToolLocator {
    init(cx);
    &mut cx.global_mut::<Debugger>().locator
}

/// Adds a launcher. Launchers are asked newest first; the built-in Cargo
/// launcher is asked last.
pub fn register_launcher(
    cx: &mut App,
    launcher: impl Fn(&RunConfiguration, &Path, &mut App) -> Option<Task<anyhow::Result<DebugTarget>>>
    + 'static,
) {
    init(cx);
    cx.global_mut::<Debugger>()
        .launchers
        .insert(0, Rc::new(launcher));
}

/// Says which run configurations a launcher debugs: they get the Debug
/// button and the gutter's "Debug 'X'".
pub fn register_debuggable(cx: &mut App, debuggable: impl Fn(&RunConfiguration) -> bool + 'static) {
    init(cx);
    cx.global::<Debugger>()
        .debuggable
        .borrow_mut()
        .push(Rc::new(debuggable));
}

/// Whether some launcher debugs `config`.
pub fn is_debuggable(config: &RunConfiguration, cx: &App) -> bool {
    cx.try_global::<Debugger>().is_some_and(|debugger| {
        debugger
            .debuggable
            .borrow()
            .iter()
            .any(|debuggable| debuggable(config))
    })
}

/// The predicate a Run controller gets: it follows later registrations.
pub(crate) fn debuggable_predicate(cx: &mut App) -> impl Fn(&RunConfiguration) -> bool + 'static {
    init(cx);
    let predicates = cx.global::<Debugger>().debuggable.clone();
    move |config| {
        predicates
            .borrow()
            .iter()
            .any(|debuggable| debuggable(config))
    }
}

/// The target of `config`, from the first launcher that takes it.
pub(crate) fn launch(
    config: &RunConfiguration,
    root: &Path,
    cx: &mut App,
) -> Option<Task<anyhow::Result<DebugTarget>>> {
    init(cx);
    let launchers = cx.global::<Debugger>().launchers.clone();
    launchers
        .iter()
        .find_map(|launcher| launcher(config, root, cx))
}

pub(crate) fn registry_snapshot(cx: &mut App) -> (AdapterRegistry, ToolLocator) {
    init(cx);
    let debugger = cx.global::<Debugger>();
    (debugger.adapters.clone(), debugger.locator.clone())
}

fn with_debugger(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut DebuggerController, &mut Window, &mut Context<DebuggerController>),
) {
    if let Some(controller) = DebuggerController::for_window(window, cx) {
        controller.update(cx, |controller, cx| f(controller, window, cx));
    }
}

fn register_actions(cx: &mut App) {
    actions::init(cx);
    let registry = ActionRegistry::global_mut(cx);
    for (id, text) in [
        ("Resume", "Resume Program"),
        ("Pause", "Pause Program"),
        ("StepOver", "Step Over"),
        ("StepInto", "Step Into"),
        ("ForceStepInto", "Force Step Into"),
        ("StepOut", "Step Out"),
        ("RunToCursor", "Run to Cursor"),
        ("EvaluateExpression", "Evaluate Expression…"),
        ("ToggleLineBreakpoint", "Toggle Line Breakpoint"),
        ("ViewBreakpoints", "View Breakpoints…"),
        ("XDebugger.MuteBreakpoints", "Mute Breakpoints"),
        ("XDebugger.SetValue", "Set Value…"),
    ] {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(id, text));
        }
    }
    registry.on_run("Resume", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.resume(cx))
    });
    registry.on_run("Pause", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.pause(cx))
    });
    registry.on_run("StepOver", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.step_over(cx))
    });
    registry.on_run("StepInto", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.step_into(cx))
    });
    registry.on_run("ForceStepInto", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.step_into(cx))
    });
    registry.on_run("StepOut", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.step_out(cx))
    });
    registry.on_run("RunToCursor", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.run_to_cursor(cx))
    });
    registry.on_run("EvaluateExpression", |window, cx| {
        if let Some(controller) = DebuggerController::for_window(window, cx) {
            dialogs::open_evaluate(controller, None, window, cx);
        }
    });
    registry.on_run("ToggleLineBreakpoint", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| {
            debugger.toggle_breakpoint_at_caret(cx)
        })
    });
    registry.on_run("ViewBreakpoints", |window, cx| {
        if let Some(controller) = DebuggerController::for_window(window, cx) {
            dialogs::open_breakpoints(controller, window, cx);
        }
    });
    registry.on_run("XDebugger.MuteBreakpoints", |window, cx| {
        with_debugger(window, cx, |debugger, _, cx| debugger.toggle_mute(cx))
    });
    registry.on_run("XDebugger.SetValue", |window, cx| {
        with_debugger(window, cx, |debugger, window, cx| {
            debugger.set_value_action(window, cx)
        })
    });
    // Stop and Rerun belong to the run feature; a debug session takes them
    // when the Debug tool window has focus, or when nothing else runs.
    for id in ["Stop", "Rerun"] {
        let fallback = ActionRegistry::global(cx).handler(id);
        ActionRegistry::global_mut(cx).on_run(id, move |window, cx| {
            let handled = DebuggerController::for_window(window, cx).is_some_and(|controller| {
                controller.update(cx, |debugger, cx| match id {
                    "Stop" => debugger.stop_action(window, cx),
                    _ => debugger.rerun_action(window, cx),
                })
            });
            if !handled && let Some(fallback) = &fallback {
                fallback(window, cx);
            }
        });
    }
}
