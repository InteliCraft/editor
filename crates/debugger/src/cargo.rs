//! Debugging Cargo run configurations: build the target with
//! `cargo build --message-format=json` (or `cargo test --no-run`), find
//! the executable among the `compiler-artifact` messages, and launch it
//! under CodeLLDB.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use dap::LaunchSpec;
use futures::AsyncReadExt as _;
use process::Spec;
use run::{CargoCommand, CargoSettings, CargoTarget, ConfigurationKind, RunConfiguration};
use serde::Deserialize;

use crate::DebugTarget;

/// An executable Cargo built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    /// The file to run.
    pub executable: PathBuf,
    /// The target's name.
    pub name: String,
    /// The target's kinds: `bin`, `lib`, `test`, `example`, …
    pub kinds: Vec<String>,
    /// Whether it is a test harness.
    pub test: bool,
}

/// What a `--message-format=json` build printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildOutput {
    /// The executables, in build order.
    pub artifacts: Vec<Artifact>,
    /// `build-finished`'s verdict, when it arrived.
    pub success: Option<bool>,
    /// The rendered compiler errors.
    pub errors: String,
}

#[derive(Deserialize)]
struct Message {
    reason: String,
    #[serde(default)]
    executable: Option<PathBuf>,
    #[serde(default)]
    target: Option<Target>,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    message: Option<Diagnostic>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    #[serde(default)]
    kind: Vec<String>,
}

#[derive(Deserialize)]
struct Profile {
    #[serde(default)]
    test: bool,
}

#[derive(Deserialize)]
struct Diagnostic {
    #[serde(default)]
    level: String,
    #[serde(default)]
    rendered: Option<String>,
}

/// Reads Cargo's JSON messages, one per line. Lines that are not messages
/// (a build script's output) are skipped.
pub fn parse_build_output(stdout: &str) -> BuildOutput {
    let mut output = BuildOutput::default();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<Message>(line) else {
            continue;
        };
        match message.reason.as_str() {
            "compiler-artifact" => {
                if let (Some(executable), Some(target)) = (message.executable, message.target) {
                    output.artifacts.push(Artifact {
                        executable,
                        name: target.name,
                        kinds: target.kind,
                        test: message.profile.is_some_and(|profile| profile.test),
                    });
                }
            }
            "compiler-message" => {
                if let Some(diagnostic) = message.message
                    && diagnostic.level == "error"
                    && let Some(rendered) = diagnostic.rendered
                {
                    output.errors.push_str(&rendered);
                }
            }
            "build-finished" => output.success = message.success,
            _ => {}
        }
    }
    output
}

/// The executable `settings` debugs: the binary of a `cargo run`, the test
/// harness of a `cargo test`, of the configured target when there is one.
pub fn pick_executable<'a>(
    artifacts: &'a [Artifact],
    settings: &CargoSettings,
) -> Option<&'a Path> {
    let test = settings.command == CargoCommand::Test;
    let fits = |artifact: &&Artifact| {
        if artifact.test != test {
            return false;
        }
        let kind = |kind: &str| artifact.kinds.iter().any(|k| k == kind);
        match &settings.target {
            Some(CargoTarget::Bin(name)) => kind("bin") && &artifact.name == name,
            Some(CargoTarget::Example(name)) => kind("example") && &artifact.name == name,
            Some(CargoTarget::Test(name)) => kind("test") && &artifact.name == name,
            Some(CargoTarget::Bench(name)) => kind("bench") && &artifact.name == name,
            Some(CargoTarget::Lib) => artifact
                .kinds
                .iter()
                .any(|k| k.ends_with("lib") || k == "proc-macro"),
            Some(_) => true,
            // `cargo run` runs a binary; `cargo test` starts with the unit
            // tests of the library or binary.
            None if test => true,
            None => kind("bin") || kind("example"),
        }
    };
    let mut fitting = artifacts.iter().filter(fits);
    let picked = if test {
        fitting.next()
    } else {
        fitting.next_back()
    };
    picked.map(|artifact| artifact.executable.as_path())
}

/// Whether a Cargo configuration can be debugged: `run` and `test`.
pub fn is_debuggable(config: &RunConfiguration) -> bool {
    matches!(
        &config.kind,
        ConfigurationKind::Cargo(settings)
            if matches!(settings.command, CargoCommand::Run | CargoCommand::Test)
    )
}

/// Cargo's arguments (before `--`) and the program's (after it).
fn split_args(settings: &CargoSettings) -> (Vec<String>, Vec<String>) {
    match settings.args.iter().position(|arg| arg == "--") {
        Some(ix) => (
            settings.args[..ix].to_vec(),
            settings.args[ix + 1..].to_vec(),
        ),
        None => (settings.args.clone(), Vec::new()),
    }
}

/// The build that produces the executable of `settings`.
pub fn build_spec(settings: &CargoSettings, cwd: &Path) -> Spec {
    let (cargo_args, _) = split_args(settings);
    let mut spec = Spec::new("cargo");
    spec = match settings.command {
        CargoCommand::Test => spec.args(["test", "--no-run"]),
        _ => spec.arg("build"),
    };
    spec = spec.arg("--message-format=json");
    if let Some(package) = &settings.package {
        spec = spec.args(["--package", package.as_str()]);
    }
    if let Some(target) = &settings.target {
        spec = spec.args(target.flags());
    }
    spec.args(cargo_args).cwd(cwd)
}

/// The arguments of the built executable: what followed `--`, and for
/// tests the filter.
pub fn program_args(settings: &CargoSettings) -> Vec<String> {
    let (_, mut args) = split_args(settings);
    if settings.command == CargoCommand::Test
        && let Some(filter) = &settings.test_filter
    {
        args.push(filter.clone());
        if settings.exact {
            args.push("--exact".into());
        }
    }
    args
}

/// Builds `config` and describes how to debug what it built. `None` when
/// the configuration is not a debuggable Cargo configuration.
pub fn debug_target(
    config: &RunConfiguration,
    root: &Path,
) -> Option<impl Future<Output = Result<DebugTarget>> + Send + 'static> {
    if !is_debuggable(config) {
        return None;
    }
    let ConfigurationKind::Cargo(settings) = &config.kind else {
        return None;
    };
    let settings = settings.clone();
    let cwd = match &config.working_dir {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => root.join(dir),
        None => root.to_path_buf(),
    };
    let env: Vec<(String, String)> = config
        .env
        .iter()
        .map(|var| (var.name.clone(), var.value.clone()))
        .collect();
    Some(async move {
        let spec = build_spec(&settings, &cwd);
        let command = spec.display();
        let mut piped = process::spawn_piped(&spec).with_context(|| {
            format!(
                "Cannot run program \"cargo\" (in directory \"{}\")",
                cwd.display()
            )
        })?;
        drop(piped.stdin);
        let (mut stdout, mut stderr) = (String::new(), String::new());
        let (read_out, read_err) = futures::join!(
            piped.stdout.read_to_string(&mut stdout),
            piped.stderr.read_to_string(&mut stderr),
        );
        read_out.context("cannot read cargo's output")?;
        read_err.context("cannot read cargo's output")?;
        let status = piped.child.status().await.context("cargo did not finish")?;
        let output = parse_build_output(&stdout);
        let log = format!("{command}\n{stderr}");
        if !status.success() || output.success == Some(false) {
            bail!("{log}{}\nBuild failed", output.errors);
        }
        let Some(executable) = pick_executable(&output.artifacts, &settings) else {
            bail!("{log}\nThe build produced no executable to debug");
        };
        let mut launch = LaunchSpec::new(executable)
            .args(program_args(&settings))
            .cwd(cwd);
        launch.env = env;
        Ok(DebugTarget::new(dap::CODELLDB, launch).log(log))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = r#"{"reason":"compiler-artifact","package_id":"path+file:///p#tiny@0.1.0","manifest_path":"/p/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"tiny","src_path":"/p/src/lib.rs","edition":"2021","doc":true,"doctest":true,"test":true},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/p/target/debug/libtiny.rlib"],"executable":null,"fresh":false}
warning: a build script says hello
{"reason":"compiler-message","package_id":"p","manifest_path":"/p/Cargo.toml","target":{"kind":["bin"],"name":"tiny"},"message":{"rendered":"warning: unused variable\n","level":"warning","spans":[]}}
{"reason":"compiler-artifact","package_id":"p","manifest_path":"/p/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"tiny","src_path":"/p/src/main.rs","edition":"2021"},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/p/target/debug/tiny"],"executable":"/p/target/debug/tiny","fresh":false}
{"reason":"compiler-artifact","package_id":"p","manifest_path":"/p/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"other","src_path":"/p/src/bin/other.rs","edition":"2021"},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/p/target/debug/other"],"executable":"/p/target/debug/other","fresh":true}
{"reason":"build-finished","success":true}
"#;

    const TEST_BUILD: &str = r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"tiny"},"profile":{"test":true},"executable":"/p/target/debug/deps/tiny-0a1b"}
{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"tiny"},"profile":{"test":true},"executable":"/p/target/debug/deps/tiny-9f8e"}
{"reason":"compiler-artifact","target":{"kind":["test"],"name":"api"},"profile":{"test":true},"executable":"/p/target/debug/deps/api-77aa"}
{"reason":"build-finished","success":true}
"#;

    #[test]
    fn the_executable_comes_from_the_compiler_artifact_messages() {
        let output = parse_build_output(BUILD);
        assert_eq!(output.success, Some(true));
        assert!(output.errors.is_empty());
        let names: Vec<_> = output.artifacts.iter().map(|a| a.name.as_str()).collect();
        // The library has no executable.
        assert_eq!(names, ["tiny", "other"]);

        let run = CargoSettings::new(CargoCommand::Run).target(CargoTarget::Bin("tiny".into()));
        assert_eq!(
            pick_executable(&output.artifacts, &run),
            Some(Path::new("/p/target/debug/tiny"))
        );
        let other = CargoSettings::new(CargoCommand::Run).target(CargoTarget::Bin("other".into()));
        assert_eq!(
            pick_executable(&output.artifacts, &other),
            Some(Path::new("/p/target/debug/other"))
        );
        let missing = CargoSettings::new(CargoCommand::Run).target(CargoTarget::Bin("nope".into()));
        assert_eq!(pick_executable(&output.artifacts, &missing), None);
        // A test configuration does not debug a plain binary.
        assert_eq!(
            pick_executable(&output.artifacts, &CargoSettings::new(CargoCommand::Test)),
            None
        );
    }

    #[test]
    fn test_configurations_debug_the_test_harness_of_their_target() {
        let output = parse_build_output(TEST_BUILD);
        let all = CargoSettings::new(CargoCommand::Test);
        assert_eq!(
            pick_executable(&output.artifacts, &all),
            Some(Path::new("/p/target/debug/deps/tiny-0a1b"))
        );
        let bin = CargoSettings::new(CargoCommand::Test).target(CargoTarget::Bin("tiny".into()));
        assert_eq!(
            pick_executable(&output.artifacts, &bin),
            Some(Path::new("/p/target/debug/deps/tiny-9f8e"))
        );
        let integration =
            CargoSettings::new(CargoCommand::Test).target(CargoTarget::Test("api".into()));
        assert_eq!(
            pick_executable(&output.artifacts, &integration),
            Some(Path::new("/p/target/debug/deps/api-77aa"))
        );
        let lib = CargoSettings::new(CargoCommand::Test).target(CargoTarget::Lib);
        assert_eq!(
            pick_executable(&output.artifacts, &lib),
            Some(Path::new("/p/target/debug/deps/tiny-0a1b"))
        );
    }

    #[test]
    fn errors_are_kept_for_the_console() {
        let output = parse_build_output(
            r#"{"reason":"compiler-message","message":{"rendered":"error[E0425]: cannot find value `x`\n","level":"error"}}
{"reason":"build-finished","success":false}"#,
        );
        assert_eq!(output.success, Some(false));
        assert!(output.errors.contains("E0425"));
        assert!(output.artifacts.is_empty());
    }

    #[test]
    fn the_build_and_the_program_get_their_own_arguments() {
        let mut run = CargoSettings::new(CargoCommand::Run)
            .package("tiny")
            .target(CargoTarget::Bin("tiny".into()));
        run.args = vec![
            "--release".into(),
            "--".into(),
            "--port".into(),
            "80".into(),
        ];
        assert_eq!(
            build_spec(&run, Path::new("/p")).display(),
            "cargo build --message-format=json --package tiny --bin tiny --release"
        );
        assert_eq!(program_args(&run), ["--port", "80"]);

        let test = CargoSettings::new(CargoCommand::Test)
            .package("tiny")
            .test_filter("tests::works", true);
        assert_eq!(
            build_spec(&test, Path::new("/p")).display(),
            "cargo test --no-run --message-format=json --package tiny"
        );
        assert_eq!(program_args(&test), ["tests::works", "--exact"]);

        assert!(is_debuggable(&RunConfiguration::cargo("Run tiny", run)));
        assert!(is_debuggable(&RunConfiguration::cargo("Test", test)));
        assert!(!is_debuggable(&RunConfiguration::cargo(
            "Build",
            CargoSettings::new(CargoCommand::Build)
        )));
    }
}
