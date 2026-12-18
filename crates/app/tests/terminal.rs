//! UI integration tests of the Terminal tool window in the composed
//! application: a real `/bin/sh` on a pty, driven through the window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use intelicraft::{AppOptions, Intelicraft, Storage, TERMINAL_TOOL_WINDOW};
use terminal::{TerminalToolWindow, TerminalToolWindowEvent, TerminalView};
use workspace::Workspace;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("sample");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"sample\"\n").unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

async fn open(cx: &mut TestAppContext, fixture: &Fixture) -> (AnyWindowHandle, Entity<Workspace>) {
    // The pty and engine threads wake the executor.
    cx.executor().allow_parking();
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        let options = AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone()));
        intelicraft::init(options, cx);
        // A plain POSIX shell, whatever `$SHELL` is on this machine.
        terminal::set_default_shell("/bin/sh", cx);
    });
    let opened = cx.update(|cx| intelicraft::open_project(Path::new(&fixture.root), cx));
    let opened = opened.await.expect("open the project window");
    cx.run_until_parked();
    opened
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

/// Waits for `signal`, failing the test after fifteen seconds. The timer is
/// a thread, since the test executor's clock is simulated.
async fn within_timeout(signal: oneshot::Receiver<()>, what: &str) {
    let (expired, timeout) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(15));
        let _ = expired.send(());
    });
    match select(signal, timeout).await {
        Either::Left((result, _)) => result.unwrap_or_else(|_| panic!("{what}: dropped")),
        Either::Right(_) => panic!("timed out waiting for {what}"),
    }
}

async fn screen_contains(cx: &mut TestAppContext, view: &Entity<TerminalView>, needle: &str) {
    let found = view.update(cx, |view, _| view.when_screen_contains(needle));
    within_timeout(found, needle).await;
    cx.run_until_parked();
}

fn terminal(cx: &mut TestAppContext, window: AnyWindowHandle) -> Entity<TerminalToolWindow> {
    cx.read(|cx| {
        let session = Intelicraft::session(window, cx).expect("a project session");
        session.read(cx).terminal().clone()
    })
}

fn is_open(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> bool {
    cx.read(|cx| {
        workspace
            .read(cx)
            .tool_windows()
            .read(cx)
            .is_visible(TERMINAL_TOOL_WINDOW)
    })
}

/// Opens the tool window with Alt+F12 and returns its first tab's terminal.
fn open_terminal(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) -> Entity<TerminalView> {
    assert!(!is_open(cx, workspace));
    assert_eq!(terminal(cx, window).read_with(cx, |t, _| t.tab_count()), 0);
    win(cx, window, |window, cx| window.press("alt-f12", cx));
    cx.run_until_parked();
    win(cx, window, |window, cx| window.render_frame(cx));
    cx.run_until_parked();
    assert!(is_open(cx, workspace), "Alt+F12 opens the Terminal");
    terminal(cx, window).read_with(cx, |terminal, _| {
        terminal
            .active_terminal()
            .expect("opening the tool window creates a tab")
            .clone()
    })
}

fn titles(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    terminal(cx, window).read_with(cx, |terminal, cx| {
        terminal
            .tab_titles(cx)
            .iter()
            .map(ToString::to_string)
            .collect()
    })
}

#[gpui_kit::test]
async fn typing_a_command_shows_its_output(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let view = open_terminal(cx, window, &workspace);
    assert_eq!(titles(cx, window), ["Local"]);

    // The quotes keep the output apart from the echo of the typed command.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("echo h''i", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &view, "\nhi\n").await;
    let screen = view.read_with(cx, |view, _| view.screen_text());
    assert!(screen.contains("echo h''i"), "the shell echoes: {screen:?}");

    // The shell started in the project root, and the grid follows the
    // tool window's size.
    win(cx, window, |window, cx| {
        window.input("pwd; stty size", cx);
        window.press("enter", cx);
    });
    let root = fixture.root.to_string_lossy().to_string();
    let (cols, rows) = view.read_with(cx, |view, _| view.grid_size());
    assert!(cols > 80 && rows < 24, "laid out: {cols}x{rows}");
    screen_contains(cx, &view, &format!("\n{root}\n{rows} {cols}\n")).await;

    // Ctrl+C goes to the shell: it interrupts, it does not copy.
    win(cx, window, |window, cx| {
        window.input("sh -c 'echo rea\"\"dy; exec sleep 30'", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &view, "\nready\n").await;
    win(cx, window, |window, cx| {
        window.press("ctrl-c", cx);
        window.input("echo do''ne", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &view, "\ndone\n").await;
}

#[gpui_kit::test]
async fn tabs_open_and_close(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let first = open_terminal(cx, window, &workspace);
    let tool_window = terminal(cx, window);

    // Ctrl+Shift+T in the terminal opens a tab and selects it.
    win(cx, window, |window, cx| window.press("ctrl-shift-t", cx));
    cx.run_until_parked();
    assert_eq!(titles(cx, window), ["Local", "Local (2)"]);
    assert_eq!(tool_window.read_with(cx, |t, _| t.active_tab()), Some(1));
    let second = tool_window.read_with(cx, |t, _| t.active_terminal().unwrap().clone());
    assert_ne!(first.entity_id(), second.entity_id());
    // The new tab has the keyboard.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("echo sec''ond", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &second, "\nsecond\n").await;
    assert!(!first.read_with(cx, |view, _| view.screen_text().contains("second")));

    // The New Tab button adds a third; the close button of the first tab
    // closes it.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("terminal-new-tab", cx);
    });
    cx.run_until_parked();
    assert_eq!(titles(cx, window), ["Local", "Local (2)", "Local (3)"]);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.within("terminal-tab-0").click("close", cx);
    });
    cx.run_until_parked();
    assert_eq!(titles(cx, window), ["Local (2)", "Local (3)"]);
    assert!(is_open(cx, &workspace));
}

#[gpui_kit::test]
async fn an_exited_shell_closes_its_tab_and_the_last_hides_the_tool_window(
    cx: &mut TestAppContext,
) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let view = open_terminal(cx, window, &workspace);
    let tool_window = terminal(cx, window);
    let (hidden, was_hidden) = oneshot::channel();
    let mut hidden = Some(hidden);
    let _subscription = cx.update(|cx| {
        cx.subscribe(&tool_window, move |_, event, _| {
            if let TerminalToolWindowEvent::Hide = event
                && let Some(hidden) = hidden.take()
            {
                let _ = hidden.send(());
            }
        })
    });

    screen_contains(cx, &view, "$").await;
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("exit", cx);
        window.press("enter", cx);
    });
    within_timeout(was_hidden, "the tool window to hide").await;
    cx.run_until_parked();
    assert_eq!(tool_window.read_with(cx, |t, _| t.tab_count()), 0);
    assert!(!is_open(cx, &workspace), "the last tab hides the Terminal");

    // Opened again, it starts a new shell.
    win(cx, window, |window, cx| window.press("alt-f12", cx));
    cx.run_until_parked();
    win(cx, window, |window, cx| window.render_frame(cx));
    cx.run_until_parked();
    assert!(is_open(cx, &workspace));
    assert_eq!(titles(cx, window), ["Local"]);
}

#[gpui_kit::test]
async fn open_in_terminal_starts_in_the_selected_directory(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let src = fixture.root.join("src");
    let session = cx.read(|cx| Intelicraft::session(window, cx).unwrap());
    let project_view = cx.read(|cx| session.read(cx).project_view().clone());
    project_view.update(cx, |view, cx| view.select_in_project_view(&src, cx));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| project_view.read(cx).selected_paths(cx)),
        vec![src.clone()]
    );

    win(cx, window, |window, cx| {
        window.dispatch_action(
            Box::new(actions::RunAction::new("Terminal.OpenInTerminal")),
            cx,
        )
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| window.render_frame(cx));
    cx.run_until_parked();
    assert!(is_open(cx, &workspace));
    assert_eq!(
        titles(cx, window),
        ["Local"],
        "one tab, not a second root tab"
    );

    let view = terminal(cx, window).read_with(cx, |terminal, _| {
        terminal.active_terminal().unwrap().clone()
    });
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("pwd; echo d''one", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &view, "\ndone\n").await;
    let screen = view.read_with(cx, |view, _| view.screen_text());
    assert!(screen.contains(&format!("{}\n", src.display())), "{screen}");
}

/// Clicks the centre of the element labelled `label`, such as a menu item.
fn click_label(window: &mut Window, label: &str, cx: &mut App) {
    use gpui_kit::MouseButton;
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
    let at = window.find_by_label(label).bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

/// Opens the terminal's context menu and clicks `item`.
fn menu_click(cx: &mut TestAppContext, window: AnyWindowHandle, item: &str) {
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.right_click("terminal", cx);
        window.render_frame(cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        click_label(window, item, cx);
    });
    cx.run_until_parked();
}

/// Runs the app until `done`, failing after fifteen seconds: the engine
/// thread answers on its own time.
async fn eventually(
    cx: &mut TestAppContext,
    what: &str,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !done(cx) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        cx.background_executor
            .timer(Duration::from_millis(20))
            .await;
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
async fn the_context_menu_copies_and_pastes(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (window, workspace) = open(cx, &fixture).await;
    let view = open_terminal(cx, window, &workspace);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("echo co''py-me", cx);
        window.press("enter", cx);
    });
    screen_contains(cx, &view, "\ncopy-me\n").await;

    // The menu lists IntelliJ's entries.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.right_click("terminal", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        use gpui_kit::test::TestQueryExt as _;
        window.render_frame(cx);
        assert_eq!(window.find_all_by_role(gpui_kit::Role::Menu).len(), 1);
        for label in [
            "New Tab",
            "Close Tab",
            "Copy",
            "Paste",
            "Select All",
            "Clear Terminal",
            "Page Up",
            "Line Down",
        ] {
            // The tab's close button is also "Close Tab".
            assert!(
                !window.find_all_by_label(label).is_empty(),
                "menu item {label}"
            );
        }
        window.press("escape", cx);
    });
    cx.run_until_parked();

    // Select All, then Copy, puts the screen on the clipboard.
    menu_click(cx, window, "Select All");
    eventually(cx, "the selection", |cx| {
        view.read_with(cx, |view, _| view.has_selection())
    })
    .await;
    menu_click(cx, window, "Copy");
    eventually(cx, "the copied text", |cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|text| text.contains("copy-me"))
    })
    .await;

    // Paste types the clipboard into the shell.
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
        "echo pas''ted".to_string(),
    ));
    menu_click(cx, window, "Paste");
    win(cx, window, |window, cx| window.press("enter", cx));
    screen_contains(cx, &view, "\npasted\n").await;
}

#[gpui_kit::test]
async fn ctrl_click_on_a_file_path_opens_it_in_the_editor(cx: &mut TestAppContext) {
    let fixture = fixture();
    std::fs::write(fixture.root.join("NOTES.md"), "# Notes\n\nline three\n").unwrap();
    let (window, workspace) = open(cx, &fixture).await;
    let view = open_terminal(cx, window, &workspace);
    // Clear the screen, then print the path on its first row: the cell at
    // the grid's top-left corner is in the link.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("printf '\\033[H\\033[2JNOTES.md:3\\n'", cx);
        window.press("enter", cx);
    });
    eventually(cx, "the path on the first row", |cx| {
        view.read_with(cx, |view, _| view.screen_text().starts_with("NOTES.md:3\n"))
    })
    .await;

    let ctrl = gpui_kit::Modifiers {
        control: true,
        ..Default::default()
    };
    win(cx, window, |window, cx| {
        use gpui_kit::{point, px};
        window.render_frame(cx);
        window.click_with_options(
            "terminal",
            gpui_kit::test::ClickOptions::new()
                .with_offset(point(px(1.), px(1.)))
                .with_modifiers(ctrl),
            cx,
        );
    });
    cx.run_until_parked();
    let opened = cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx)?;
        intelicraft::FileTab::of(item.as_ref()).map(|tab| tab.read(cx).path().to_path_buf())
    });
    assert_eq!(opened, Some(fixture.root.join("NOTES.md")));
    // Not a selection: the click followed the link.
    assert!(!view.read_with(cx, |view, _| view.has_selection()));
}
