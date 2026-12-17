//! The `run-console` scene: the IDE frame as the reference shows it, on
//! the commit scene's repository with README.md open, the Project view on
//! the left and the Run tool window below, after the "hello" Shell Script
//! configuration ran `/bin/sh -c "echo hello; echo oops >&2; exit 3"`.
//!
//! The run's output is played through the controller, so the scene does
//! not start a process: a Shell Script runs on a pty, which merges stderr
//! into the terminal's output, so it all arrives as one stream with the
//! pty's line ends.
//!
//! The `run-tests` scene, without a reference, shows the Run tool window on
//! a finished `cargo test` run instead: the test tree with passed, failed
//! and ignored tests, the status line and progress bar, and the console.

use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::{AnyView, App, Entity, Focusable as _, Window, WindowButton};
use ij_theme::ActiveIjTheme as _;
use intelicraft::{AppOptions, Intelicraft, ProjectSession};
use run::{CargoCommand, CargoSettings, Output, RunConfiguration, ShellSettings};
use workspace::{FrameButtons, ToolWindowAnchor, Workspace};

/// The Project view's share of the width in the references (its island
/// spans x 42 to 498 of 1280).
const LEFT_WEIGHT: f32 = 0.384;
/// The bottom tool window's share of the height in the references (its
/// island spans y 508 to 766 of 800).
const BOTTOM_WEIGHT: f32 = 0.363;

/// The frame both the terminal and the run-console references show.
pub(crate) struct ReferenceFrame {
    pub(crate) workspace: Entity<Workspace>,
    pub(crate) session: Entity<ProjectSession>,
    pub(crate) readme: Entity<editor::FileEditor>,
}

/// The references' frame: the commit fixture (and the `.idea` folder
/// IntelliJ kept in it) with README.md open and selected in the Project
/// view, the references' tool window sizes, and the "hello" Shell Script
/// configuration selected in the Run widget.
///
/// Both scenes write the fixture to the terminal scene's folder. The
/// header's project color follows the project's path, and IntelliJ kept
/// the color it had given the project before (teal, palette entry 3); of
/// the scene folders, `intelicraft-snapshot-terminal` hashes to that entry.
pub(crate) fn reference_frame(window: &mut Window, cx: &mut App) -> ReferenceFrame {
    let root = crate::vcs_scene::commit_fixture("terminal");
    add_idea_folder(&root);
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    let readme = root.join("README.md");
    let tab = intelicraft::open_file(&workspace, &readme, window, cx);
    let readme_editor = tab.read(cx).editor().clone();
    workspace.update(cx, |workspace, cx| {
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
    });
    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.set_weight(ToolWindowAnchor::Left, LEFT_WEIGHT, cx);
        manager.set_weight(ToolWindowAnchor::Bottom, BOTTOM_WEIGHT, cx);
    });
    let session = Intelicraft::session(window.window_handle(), cx).expect("a project session");
    let project_view = session.read(cx).project_view().clone();
    project_view.update(cx, |view, cx| view.select_in_project_view(readme, cx));
    let runs = session.read(cx).run_controller().clone();
    runs.update(cx, |runs, cx| {
        runs.add_configuration(hello_configuration(), cx)
    });
    ReferenceFrame {
        workspace,
        session,
        readme: readme_editor,
    }
}

/// The references' run configuration.
fn hello_configuration() -> RunConfiguration {
    RunConfiguration::shell(
        "hello",
        ShellSettings::new("echo hello; echo oops >&2; exit 3"),
    )
}

/// The `.idea` folder IntelliJ kept in the project when the references
/// were captured; the Project view lists it.
fn add_idea_folder(root: &Path) -> PathBuf {
    let idea = root.join(".idea");
    fs::create_dir_all(&idea).expect("create .idea");
    fs::write(idea.join(".gitignore"), "/workspace.xml\n").expect("write .idea/.gitignore");
    idea
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let frame = reference_frame(window, cx);
    let runs = frame.session.read(cx).run_controller().clone();
    runs.update(cx, |runs, cx| {
        runs.play(
            hello_configuration(),
            vec![
                Output::Stdout(b"hello\r\noops\r\n".to_vec()),
                Output::Exited(Some(3)),
            ],
            window,
            cx,
        );
    });
    // The Run tool window is inactive in both references. The light one
    // has the editor focused; the dark one was captured with the Project
    // view focused (its selection and stripe button are active).
    let focus = if cx.ij_tokens().is_dark() {
        frame
            .session
            .read(cx)
            .project_view()
            .read(cx)
            .focus_handle(cx)
    } else {
        frame.readme.read(cx).focus_handle(cx)
    };
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    frame.workspace.into()
}

/// The `run-tests` project's `src/main.rs`.
const TESTS_MAIN_RS: &str = "\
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

const TESTS_FILES: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("src/main.rs", TESTS_MAIN_RS),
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

pub fn build_tests(window: &mut Window, cx: &mut App) -> AnyView {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-run-tests")
        .join("inventory");
    if root.exists() {
        fs::remove_dir_all(&root).expect("clear the fixture");
    }
    for (path, text) in TESTS_FILES {
        let file = root.join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("create a folder");
        fs::write(file, text).expect("write a fixture file");
    }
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
