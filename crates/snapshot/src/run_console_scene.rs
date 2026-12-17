//! The `run-console` scene: the composed IDE frame with `main.rs` in the
//! editor (its gutter run markers showing) and the Run tool window open on
//! a finished `cargo test` run: the test tree with passed, failed and
//! ignored tests, the status line and progress bar, and the console. The
//! header's Run widget shows the configuration.
//!
//! The run's output is a fixed transcript played through the controller,
//! so the scene does not depend on a toolchain.

use std::fs;
use std::path::PathBuf;

use gpui_kit::{AnyView, App, Focusable as _, Window};
use intelicraft::{AppOptions, Intelicraft};
use run::{CargoCommand, CargoSettings, Output, RunConfiguration};

const MAIN_RS: &str = "\
mod store;

fn main() {
    let store = store::Store::new(\"inventory\");
    println!(\"{} entries\", store.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_entries() {
        assert_eq!(2 + 2, 4);
    }

    #[test]
    fn subtracts_entries() {
        assert_eq!(2 - 1, 2);
    }

    #[test]
    #[ignore]
    fn slow_sync() {}
}
";

const FILES: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("src/main.rs", MAIN_RS),
    ("src/store.rs", "pub struct Store;\n"),
];

/// What `cargo test` printed: cargo's progress on stderr, libtest on stdout.
const STDERR: &str = "\
\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m inventory v0.1.0 (/home/user/inventory)
\u{1b}[1m\u{1b}[32m    Finished\u{1b}[0m `test` profile [unoptimized + debuginfo] target(s) in 0.62s
\u{1b}[1m\u{1b}[32m     Running\u{1b}[0m unittests src/main.rs (target/debug/deps/inventory-5c1f9a0e7b3d2a41)
";

const STDOUT: &str = "
running 5 tests
test store::tests::opens_store ... ok
test tests::adds_entries ... ok
test tests::slow_sync ... ignored
test store::tests::rejects_long_values ... ok
test tests::subtracts_entries ... FAILED

failures:

---- tests::subtracts_entries stdout ----

thread 'tests::subtracts_entries' panicked at src/main.rs:19:9:
assertion `left == right` failed
  left: 1
 right: 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    tests::subtracts_entries

test result: FAILED. 3 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

";

const STDERR_TAIL: &str = "error: test failed, to rerun pass `--bin inventory`\n";

fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-run-console")
        .join("inventory");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    for (path, text) in FILES {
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
    let tab = intelicraft::open_file(&workspace, &root.join("src/main.rs"), window, cx);
    let editor = tab.read(cx).editor().clone();

    let config = RunConfiguration::cargo(
        "Test inventory",
        CargoSettings::new(CargoCommand::Test).package("inventory"),
    );
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let runs = session.read(cx).run_controller().clone();
        runs.update(cx, |runs, cx| {
            runs.add_configuration(config.clone(), cx);
            runs.play(
                config,
                vec![
                    Output::Stderr(STDERR.as_bytes().to_vec()),
                    Output::Stdout(STDOUT.as_bytes().to_vec()),
                    Output::Stderr(STDERR_TAIL.as_bytes().to_vec()),
                    Output::Exited(Some(101)),
                ],
                window,
                cx,
            );
        });
    }
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
