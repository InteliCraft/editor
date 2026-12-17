//! Intelicraft application shell: bootstraps GPUI Kit and composes feature crates.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui_kit::*;
use ij_assets::icons;
use workspace::{
    LayoutStore, PlaceholderToolWindow, ProjectInfo, ToolWindowAnchor, ToolWindowDescriptor,
    Workspace,
};

/// Initialize the foundation layers in dependency order: GPUI Kit first, then
/// assets (fonts, icon remap), the IntelliJ theme, and actions with the
/// platform keymap, then the features.
fn init(cx: &mut App) -> Result<()> {
    gpui_kit::init(cx);
    ij_assets::init(cx)?;
    ij_theme::init(cx);
    actions::init(cx);
    ij_ui::init(cx);
    let keymap = actions::KeymapLibrary::bundled()?.resolve(actions::LINUX_DEFAULT_KEYMAP)?;
    actions::install_keymap(&keymap, cx);
    workspace::init(cx);
    Ok(())
}

/// The tool windows until their features exist: the real Project tool
/// window comes from the `project` crate.
fn placeholder_tool_windows() -> Vec<ToolWindowDescriptor> {
    let placeholder = |id: &'static str, title: &'static str, icon, anchor, text: &'static str| {
        ToolWindowDescriptor::new(
            id,
            title,
            icon,
            anchor,
            PlaceholderToolWindow::factory(text),
        )
    };
    vec![
        placeholder(
            "Project",
            "Project",
            icons::toolwindows::PROJECT,
            ToolWindowAnchor::Left,
            "The project view is coming",
        )
        .default_visible(true),
        placeholder(
            "Structure",
            "Structure",
            icons::toolwindows::STRUCTURE,
            ToolWindowAnchor::Left,
            "Nothing to show",
        ),
        placeholder(
            "Run",
            "Run",
            icons::toolwindows::RUN,
            ToolWindowAnchor::Bottom,
            "Nothing is running",
        ),
        placeholder(
            "Problems View",
            "Problems",
            icons::toolwindows::PROBLEMS,
            ToolWindowAnchor::Bottom,
            "No problems found",
        ),
        placeholder(
            "Terminal",
            "Terminal",
            icons::debugger::PROMPT_INPUT,
            ToolWindowAnchor::Bottom,
            "The terminal is coming",
        ),
        placeholder(
            "Version Control",
            "Git",
            icons::toolwindows::VCS,
            ToolWindowAnchor::Bottom,
            "No changes",
        ),
        placeholder(
            "Notifications",
            "Notifications",
            icons::toolwindows::NOTIFICATIONS,
            ToolWindowAnchor::Right,
            "No notifications",
        ),
    ]
}

/// The branch checked out at `root`, read from `.git/HEAD`.
fn git_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git").join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

/// The project to open: the first argument, else the working directory.
fn project() -> ProjectInfo {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let root = root.canonicalize().unwrap_or(root);
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled".to_owned());
    let mut project = ProjectInfo::new(name.clone(), root.clone()).run_configuration(name);
    if let Some(branch) = git_branch(&root) {
        project = project.branch(branch);
    }
    project
}

fn main() {
    gpui_kit::application()
        .with_assets(ij_assets::IjAssets)
        .run(|cx| {
            if let Err(error) = init(cx) {
                eprintln!("intelicraft: failed to initialize: {error:#}");
                cx.quit();
                return;
            }
            let project = project();
            let store = LayoutStore::for_project(project.root());
            gpui_kit::open_window(workspace::window_options(cx), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut workspace = Workspace::new(project, store, window, cx);
                    for descriptor in placeholder_tool_windows() {
                        workspace.register_tool_window(descriptor, window, cx);
                    }
                    workspace
                })
            })
            .detach_and_log_err(cx);
        });
}
