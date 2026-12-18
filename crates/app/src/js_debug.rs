//! Debugging the JavaScript run configurations: Node.js and Deno through
//! js-debug, Bun through its own adapter (`toolchain::debug`).

use std::path::{Path, PathBuf};

use gpui_kit::{App, Task};
use run::{ConfigurationKind, JsSettings, RunConfiguration};
use toolchain::debug::{JsLaunch, bun_adapter, js_debug_adapter, launch_target};
use toolchain::js::Runtime;

/// Registers the JavaScript adapters and the launcher that maps Node.js,
/// Deno and Bun configurations onto them.
pub fn register(cx: &mut App) {
    let adapters = debugger::adapters(cx);
    adapters.register(js_debug_adapter());
    adapters.register(bun_adapter());
    debugger::register_launcher(cx, |config, root, _| {
        let (runtime, launch) = js_launch(config, root)?;
        let (adapter, spec) = launch_target(runtime, &launch);
        Some(Task::ready(Ok(debugger::DebugTarget::new(adapter, spec))))
    });
    debugger::register_debuggable(cx, |config| js_launch(config, Path::new("")).is_some());
}

/// The runtime and launch of a debuggable JavaScript configuration: a
/// Node.js script, `deno run`/`deno test` of a file, or `bun run`/`bun
/// test` of a file. Package scripts, tasks and npm are not debugged.
pub fn js_launch(config: &RunConfiguration, root: &Path) -> Option<(Runtime, JsLaunch)> {
    let (runtime, settings) = match &config.kind {
        ConfigurationKind::NodeJs(settings) => (Runtime::Node, settings),
        ConfigurationKind::Deno(settings) => (Runtime::Deno, settings),
        ConfigurationKind::Bun(settings) => (Runtime::Bun, settings),
        _ => return None,
    };
    let command = settings.command.as_deref();
    let runs_file = match runtime {
        Runtime::Node => command.is_none(),
        Runtime::Deno | Runtime::Bun => matches!(command, Some("run" | "test")),
    };
    if !runs_file || !run::is_js_file(Path::new(&settings.script)) {
        return None;
    }
    let cwd = match &config.working_dir {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => root.join(dir),
        None => root.to_path_buf(),
    };
    Some((runtime, launch_of(settings, runtime, cwd, config)))
}

fn launch_of(
    settings: &JsSettings,
    runtime: Runtime,
    cwd: PathBuf,
    config: &RunConfiguration,
) -> JsLaunch {
    let script = Path::new(&settings.script.trim_start_matches("./")).to_path_buf();
    let mut runtime_args = settings.runtime_args.clone();
    // `bun test` is a subcommand to Bun's adapter.
    if runtime == Runtime::Bun && settings.command.as_deref() == Some("test") {
        runtime_args.insert(0, "test".into());
    }
    JsLaunch {
        program: cwd.join(script),
        args: settings.args.clone(),
        runtime_args,
        cwd: Some(cwd),
        env: config
            .env
            .iter()
            .map(|var| (var.name.clone(), var.value.clone()))
            .collect(),
        interpreter: settings.interpreter.clone(),
        command: (runtime == Runtime::Deno)
            .then(|| settings.command.clone())
            .flatten(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_configurations_are_debuggable() {
        let root = Path::new("/p");
        let node =
            run::file_configuration(&root.join("src/main.ts"), run::JsRuntime::Node, None, false);
        let (runtime, launch) = js_launch(&node, root).unwrap();
        assert_eq!(runtime, Runtime::Node);
        assert_eq!(launch.program, root.join("src/main.ts"));

        let deno_test = run::file_configuration(
            &root.join("a_test.ts"),
            run::JsRuntime::Deno,
            Some("adds"),
            true,
        );
        let (_, launch) = js_launch(&deno_test, root).unwrap();
        assert_eq!(launch.command.as_deref(), Some("test"));

        let bun_test =
            run::file_configuration(&root.join("a.test.ts"), run::JsRuntime::Bun, None, true);
        let (_, launch) = js_launch(&bun_test, root).unwrap();
        assert_eq!(launch.program, root.join("a.test.ts"));
        assert_eq!(launch.runtime_args, ["test"]);

        // Package scripts and tasks are not.
        let task = RunConfiguration::new(
            "dev",
            ConfigurationKind::Deno(JsSettings::command("task", "dev")),
        );
        assert!(js_launch(&task, root).is_none());
        let npm = RunConfiguration::new(
            "build",
            ConfigurationKind::Npm(run::NpmSettings::new("build")),
        );
        assert!(js_launch(&npm, root).is_none());
    }
}
