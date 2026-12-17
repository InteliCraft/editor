//! The `terminal` scene: the IDE frame with the Terminal tool window open
//! on a deterministic screen. No shell runs: the tab is fed a fixture, a
//! prompt, `ls --color` and a build, ending at a prompt with the cursor.

use std::fs;
use std::path::PathBuf;

use gpui_kit::{AnyView, App, Focusable as _, Window, WindowButton};
use intelicraft::{AppOptions, Intelicraft};
use workspace::FrameButtons;

const FILES: &[(&str, &str)] = &[
    (".gitignore", "/target\n"),
    (
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("Cargo.lock", "version = 4\n"),
    ("README.md", "# inventory\n"),
    (
        "src/main.rs",
        "fn main() {\n    println!(\"inventory\");\n}\n",
    ),
];

/// What the terminal shows, as a shell would have printed it.
const SCREEN: &str = concat!(
    "\x1b[1;32minventory\x1b[0m \x1b[1;34m~/inventory\x1b[0m $ ls --color\r\n",
    "Cargo.lock  Cargo.toml  README.md  \x1b[1;34msrc\x1b[0m  \x1b[1;34mtarget\x1b[0m  ",
    "\x1b[1;32mrun.sh\x1b[0m  \x1b[1;36mlatest\x1b[0m -> \x1b[1;34mtarget\x1b[0m\r\n",
    "\x1b[1;32minventory\x1b[0m \x1b[1;34m~/inventory\x1b[0m $ cargo build\r\n",
    "\x1b[1;32m   Compiling\x1b[0m inventory v0.1.0 (~/inventory)\r\n",
    "\x1b[1;33mwarning\x1b[0m\x1b[1m: unused variable: `count`\x1b[0m\r\n",
    " \x1b[1;34m-->\x1b[0m src/main.rs:2:9\r\n",
    "\x1b[1;32m    Finished\x1b[0m `dev` profile [unoptimized + debuginfo] target(s) in 0.42s\r\n",
    "\x1b[31mred\x1b[0m \x1b[32mgreen\x1b[0m \x1b[33myellow\x1b[0m \x1b[34mblue\x1b[0m ",
    "\x1b[35mmagenta\x1b[0m \x1b[36mcyan\x1b[0m \x1b[37mgray\x1b[0m \x1b[90mdark gray\x1b[0m ",
    "\x1b[91mred\x1b[0m \x1b[92mgreen\x1b[0m \x1b[93myellow\x1b[0m \x1b[94mblue\x1b[0m ",
    "\x1b[95mmagenta\x1b[0m \x1b[96mcyan\x1b[0m \x1b[97mwhite\x1b[0m ",
    "\x1b[4munderline\x1b[0m \x1b[3mitalic\x1b[0m \x1b[7minverse\x1b[0m \x1b[9mstrike\x1b[0m\r\n",
    "\x1b[1;32minventory\x1b[0m \x1b[1;34m~/inventory\x1b[0m $ ",
);

fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-terminal")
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
    intelicraft::open_file(&workspace, &root.join("src/main.rs"), window, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
    });

    let session = Intelicraft::session(window.window_handle(), cx).expect("a project session");
    let terminal = session.read(cx).terminal().clone();
    // Two tabs, the second selected: a fixture instead of a shell.
    let tab = terminal.update(cx, |terminal, cx| {
        terminal.new_detached_tab(window, cx);
        terminal.new_detached_tab(window, cx)
    });
    tab.read(cx).feed(SCREEN.as_bytes());

    let tool_windows = workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.show(intelicraft::TERMINAL_TOOL_WINDOW, window, cx);
    });
    let focus = tab.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
