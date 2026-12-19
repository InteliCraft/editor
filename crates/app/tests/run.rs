//! UI integration tests of the run feature in a composed project window:
//! the Run widget, Shift+F10, the Run tool window's console, Stop, and the
//! gutter run markers.

use std::path::PathBuf;
use std::time::Duration;

use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use ij_assets::icons;
use intelicraft::{AppOptions, Intelicraft, Storage};
use run::{RUN_TOOL_WINDOW, RunConfiguration, RunController, RunId, RunStatus, ShellSettings};
use workspace::Workspace;

const MAIN_RS: &str = "fn main() {\n    println!(\"tiny says hi\");\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn works() {}\n}\n";

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

/// A tiny Cargo package that builds in a moment.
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

fn controller(cx: &mut TestAppContext, window: AnyWindowHandle) -> Entity<RunController> {
    cx.read(|cx| {
        Intelicraft::session(window, cx)
            .expect("a project session")
            .read(cx)
            .run_controller()
            .clone()
    })
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

/// Waits, on the controller's events, until `done` holds; panics after
/// `timeout`.
async fn wait_until(
    cx: &mut TestAppContext,
    controller: &Entity<RunController>,
    timeout: Duration,
    what: &str,
    done: impl Fn(&RunController, &App) -> bool,
) {
    let mut events = cx.events(controller);
    let (expired, mut timer) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(timeout);
        let _ = expired.send(());
    });
    loop {
        cx.run_until_parked();
        if cx.read(|cx| done(controller.read(cx), cx)) {
            return;
        }
        futures::select_biased! {
            _ = events.next().fuse() => {}
            _ = (&mut timer).fuse() => panic!("timed out waiting for {what}"),
        }
    }
}

/// The keystroke the active keymap binds to `action`: Shift+F10 for Run
/// and Ctrl+F2 for Stop in the default keymap (the KDE keymap moves Stop
/// to Ctrl+2).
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

fn finished(id: RunId) -> impl Fn(&RunController, &App) -> bool {
    move |controller, _| matches!(controller.status(id), Some(RunStatus::Finished(_)))
}

fn shell(name: &str, script: &str) -> RunConfiguration {
    RunConfiguration::shell(name, ShellSettings::new(script))
}

#[gpui_kit::test]
async fn shift_f10_runs_the_selected_configuration_into_the_console(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    runs.update(cx, |runs, cx| {
        runs.add_configuration(shell("Greet", "echo hello; echo oops >&2; exit 3"), cx)
    });
    cx.run_until_parked();

    // The widget shows the selected configuration, runnable, nothing running.
    cx.read(|cx| {
        let widget = workspace.read(cx).run_widget();
        assert_eq!(widget.configuration.as_deref(), Some("Greet"));
        assert_eq!(widget.icon, Some(icons::file_types::SHELL));
        assert!(widget.runnable);
        assert!(!widget.debuggable);
        assert_eq!(widget.running, 0);
    });

    win(cx, window, |window, cx| {
        window.render_frame(cx);
        let run = key_for("Run", cx);
        window.press(&run, cx);
    });
    let id = cx
        .read(|cx| runs.read(cx).selected_run())
        .expect("a run tab");
    wait_until(
        cx,
        &runs,
        Duration::from_secs(30),
        "the script to exit",
        finished(id),
    )
    .await;

    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "/bin/sh -c \"echo hello; echo oops >&2; exit 3\"");
    assert!(lines.contains(&"hello"), "{text}");
    assert!(lines.contains(&"oops"), "{text}");
    assert_eq!(lines.last(), Some(&"Process finished with exit code 3"));
    assert_eq!(lines[lines.len() - 2], "");
    cx.read(|cx| {
        assert_eq!(
            runs.read(cx).status(id),
            Some(&RunStatus::Finished(Some(3)))
        );
        let manager = workspace.read(cx).tool_windows().read(cx);
        assert!(manager.is_visible(RUN_TOOL_WINDOW), "Run opens on run");
        let stripe = manager.stripe(workspace::ToolWindowAnchor::Bottom);
        assert!(stripe.iter().any(|d| d.id() == RUN_TOOL_WINDOW));
    });
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("run-tool-window").is_some());
    });

    // Run again: the same tab is reused.
    win(cx, window, |window, cx| {
        let run = key_for("Run", cx);
        window.press(&run, cx);
    });
    let again = cx.read(|cx| runs.read(cx).selected_run()).unwrap();
    assert_eq!(again, id);
    wait_until(
        cx,
        &runs,
        Duration::from_secs(30),
        "the rerun",
        finished(id),
    )
    .await;
    assert_eq!(cx.read(|cx| runs.read(cx).runs().count()), 1);

    // The configurations were saved beside the layout.
    cx.run_until_parked();
    let saved = Storage::Dir(fixture.state.clone())
        .run_configurations_file(&fixture.root)
        .unwrap();
    let list = run::RunConfigurations::load(&saved).unwrap();
    assert_eq!(list.selected().map(|c| c.name.as_str()), Some("Greet"));
}

#[gpui_kit::test]
async fn a_shell_script_runs_on_a_pty(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, _) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    // As IntelliJ runs shell scripts: stdout and stderr are the terminal.
    let script = "test -t 1 && test -t 2 && echo on-a-pty";
    let id = win(cx, window, |window, cx| {
        runs.update(cx, |runs, cx| runs.run(shell("Tty", script), window, cx))
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(30),
        "the script to exit",
        finished(id),
    )
    .await;
    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    assert!(text.lines().any(|line| line == "on-a-pty"), "{text}");
    assert_eq!(
        cx.read(|cx| runs.read(cx).status(id).cloned()),
        Some(RunStatus::Finished(Some(0)))
    );
}

#[gpui_kit::test]
async fn stop_kills_a_run_and_the_widget_count_drops(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    let id = win(cx, window, |window, cx| {
        runs.update(cx, |runs, cx| {
            runs.run(shell("Sleep", "sleep 30"), window, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| workspace.read(cx).run_widget().running), 1);

    win(cx, window, |window, cx| {
        window.render_frame(cx);
        let stop = key_for("Stop", cx);
        window.press(&stop, cx);
    });
    wait_until(cx, &runs, Duration::from_secs(10), "the kill", finished(id)).await;
    cx.read(|cx| {
        assert_eq!(workspace.read(cx).run_widget().running, 0);
        assert_eq!(runs.read(cx).status(id), Some(&RunStatus::Finished(None)));
        let text = runs.read(cx).console_text(id, cx).unwrap();
        assert!(
            text.trim_end()
                .ends_with("Process finished with exit code 137 (interrupted by signal 9:SIGKILL)"),
            "{text}"
        );
    });
}

#[gpui_kit::test]
async fn fn_main_gets_a_gutter_run_marker(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    let main = fixture.root.join("src/main.rs");
    let tab = win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &main, window, cx)
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(10),
        "the run markers",
        |runs, _| runs.runnables().len() == 3,
    )
    .await;
    let markers = cx.read(|cx| tab.read(cx).editor().read(cx).line_markers().to_vec());
    assert_eq!(
        markers,
        [
            (0, icons::gutter::RUN),
            (5, icons::gutter::RERUN),
            (7, icons::gutter::RUN),
        ]
    );

    // Clicking the marker opens the Run/Debug popup.
    let editor = cx.read(|cx| tab.read(cx).editor().clone());
    editor.update(cx, |_, cx| {
        cx.emit(editor::FileEditorEvent::LineMarkerClicked {
            row: 0,
            icon: icons::gutter::RUN,
            position: gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(90.)),
        })
    });
    cx.run_until_parked();
    assert!(win(cx, window, |window, cx| run::is_popup_open(window, cx)));

    // So does the Run widget's configuration selector.
    win(cx, window, |window, cx| {
        window.dispatch_action(
            gpui_kit::Action::boxed_clone(&actions::RunAction::new("ChooseRunConfiguration")),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(win(cx, window, |window, cx| run::is_popup_open(window, cx)));
}

#[gpui_kit::test]
async fn a_cargo_run_of_a_tiny_crate(cx: &mut TestAppContext) {
    if std::process::Command::new("cargo")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("cargo is not installed; skipping");
        return;
    }
    let fixture = fixture();
    let (window, _) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    let config =
        RunConfiguration::cargo("Run tiny", run::CargoSettings::new(run::CargoCommand::Run));
    let id = win(cx, window, |window, cx| {
        runs.update(cx, |runs, cx| runs.run(config, window, cx))
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(300),
        "cargo run",
        finished(id),
    )
    .await;
    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    assert!(text.starts_with("cargo run\n"), "{text}");
    assert!(
        text.lines().any(|line| line.trim_end() == "tiny says hi"),
        "{text:?}"
    );
    assert!(
        text.trim_end()
            .ends_with("Process finished with exit code 0"),
        "{text}"
    );
}

#[gpui_kit::test]
async fn running_saves_modified_files_first(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    let main = fixture.root.join("src/main.rs");
    win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &main, window, cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("// unsaved\n", cx);
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&main).unwrap(), MAIN_RS);

    // As IntelliJ saves all documents before a launch, the script sees the
    // edit.
    let id = win(cx, window, |window, cx| {
        runs.update(cx, |runs, cx| {
            runs.run(shell("Cat", "head -1 src/main.rs"), window, cx)
        })
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(30),
        "the script to exit",
        finished(id),
    )
    .await;
    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    assert!(text.lines().any(|line| line == "// unsaved"), "{text}");
}

#[gpui_kit::test]
async fn build_project_runs_cargo_build(cx: &mut TestAppContext) {
    if std::process::Command::new("cargo")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("cargo is not installed; skipping");
        return;
    }
    let fixture = fixture();
    let (window, _) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    win(cx, window, |window, cx| {
        assert!(actions::is_action_enabled("CompileDirty", window, cx));
        assert!(actions::run_action("CompileDirty", window, cx));
    });
    cx.run_until_parked();
    let id = cx.read(|cx| {
        runs.read(cx)
            .runs()
            .find(|(_, config, _)| config.name == run::BUILD_PROJECT)
            .map(|(id, _, _)| id)
            .expect("a Build Project run")
    });
    wait_until(
        cx,
        &runs,
        Duration::from_secs(300),
        "cargo build",
        finished(id),
    )
    .await;
    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    assert!(text.starts_with("cargo build\n"), "{text}");
    assert!(
        text.trim_end()
            .ends_with("Process finished with exit code 0"),
        "{text}"
    );
}

#[gpui_kit::test]
async fn the_configuration_chooser_lists_configurations_with_run_submenus(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, _) = open(cx, &fixture).await;
    let runs = controller(cx, window);
    runs.update(cx, |runs, cx| {
        runs.add_configuration(shell("Greet", "echo hello"), cx);
        runs.add_configuration(shell("Wave", "echo wave"), cx);
    });
    cx.run_until_parked();
    let names: Vec<String> = cx.read(|cx| {
        runs.read(cx)
            .configurations()
            .all()
            .map(|config| config.name.clone())
            .collect()
    });
    assert!(names.iter().any(|name| name == "Greet"), "{names:?}");

    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.dispatch_action(
            gpui_kit::Action::boxed_clone(&actions::RunAction::new("ChooseRunConfiguration")),
            cx,
        );
    });
    cx.run_until_parked();
    let menu = win(cx, window, |window, cx| run::open_popup_menu(window, cx))
        .expect("the chooser is an IntelliJ popup menu");
    // Every configuration by its plain name (IntelliJ marks none as the
    // selected one), then Edit Configurations….
    let mut expected: Vec<String> = names.clone();
    expected.push("Edit Configurations…".into());
    let texts: Vec<String> = cx.read(|cx| {
        menu.read(cx)
            .item_texts()
            .iter()
            .map(ToString::to_string)
            .collect()
    });
    assert_eq!(texts, expected);

    // Down to "Greet", Right opens its submenu: Run, then Edit… (shell
    // scripts cannot be debugged, so no Debug).
    let greet = texts.iter().position(|text| text == "Greet").unwrap();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        for _ in 0..=greet {
            window.press("down", cx);
        }
        window.press("right", cx);
        window.render_frame(cx);
    });
    cx.run_until_parked();
    let submenu = cx
        .read(|cx| menu.read(cx).open_submenu().cloned())
        .expect("the configuration's submenu");
    let texts: Vec<String> = cx.read(|cx| {
        submenu
            .read(cx)
            .item_texts()
            .iter()
            .map(ToString::to_string)
            .collect()
    });
    assert_eq!(texts, ["Run", "Edit…"]);

    // Enter on Run runs that configuration and closes the chooser.
    win(cx, window, |window, cx| {
        window.press("enter", cx);
    });
    cx.run_until_parked();
    assert!(!win(cx, window, |window, cx| run::is_popup_open(
        window, cx
    )));
    let id = cx
        .read(|cx| runs.read(cx).selected_run())
        .expect("a run tab");
    wait_until(cx, &runs, Duration::from_secs(30), "the run", finished(id)).await;
    let text = cx.read(|cx| runs.read(cx).console_text(id, cx).unwrap());
    assert!(text.contains("hello"), "{text}");
}
