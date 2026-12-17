//! The `workspace` scenes: the real main frame with placeholder tool
//! windows and editor tabs.

use std::rc::Rc;

use gpui_kit::{AnyView, App, AppContext as _, Window};
use ij_assets::{IconKey, icons};
use workspace::{
    EditorItem, PlaceholderEditor, PlaceholderToolWindow, ProjectInfo, ToolWindowAnchor,
    ToolWindowDescriptor, Workspace,
};

/// The tool windows of the scenes, as the application registers them.
fn tool_windows() -> Vec<ToolWindowDescriptor> {
    let tool_window = |id: &'static str, title: &'static str, icon, anchor, text: &'static str| {
        ToolWindowDescriptor::new(
            id,
            title,
            icon,
            anchor,
            PlaceholderToolWindow::factory(text),
        )
    };
    vec![
        tool_window(
            "Project",
            "Project",
            icons::toolwindows::PROJECT,
            ToolWindowAnchor::Left,
            "The project view is coming",
        )
        .default_visible(true),
        tool_window(
            "Structure",
            "Structure",
            icons::toolwindows::STRUCTURE,
            ToolWindowAnchor::Left,
            "Nothing to show",
        ),
        tool_window(
            "Run",
            "Run",
            icons::toolwindows::RUN,
            ToolWindowAnchor::Bottom,
            "Nothing is running",
        ),
        tool_window(
            "Problems View",
            "Problems",
            icons::toolwindows::PROBLEMS,
            ToolWindowAnchor::Bottom,
            "No problems found",
        ),
        tool_window(
            "Terminal",
            "Terminal",
            icons::debugger::PROMPT_INPUT,
            ToolWindowAnchor::Bottom,
            "The terminal is coming",
        ),
        tool_window(
            "Version Control",
            "Git",
            icons::toolwindows::VCS,
            ToolWindowAnchor::Bottom,
            "No changes",
        ),
        tool_window(
            "Notifications",
            "Notifications",
            icons::toolwindows::NOTIFICATIONS,
            ToolWindowAnchor::Right,
            "No notifications",
        ),
    ]
}

fn project() -> ProjectInfo {
    ProjectInfo::new("intelicraft", "/home/user/projects/intelicraft")
        .branch("main")
        .run_configuration("intelicraft")
}

fn editor(
    title: &'static str,
    icon: IconKey,
    path: &[&'static str],
    cx: &mut App,
) -> Rc<dyn EditorItem> {
    let path = path.to_vec();
    Rc::new(cx.new(|cx| PlaceholderEditor::new(title, cx).icon(icon).path(path)))
}

/// `workspace-empty`: no editor tabs, the Project tool window open.
pub fn build_empty(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let mut workspace = Workspace::new(project(), None, window, cx);
        for descriptor in tool_windows() {
            workspace.register_tool_window(descriptor, window, cx);
        }
        workspace
    })
    .into()
}

/// `workspace`: three editor tabs, Project open on the left and Run at the
/// bottom.
pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let mut workspace = Workspace::new(project(), None, window, cx);
        for descriptor in tool_windows() {
            workspace.register_tool_window(descriptor, window, cx);
        }
        workspace
            .tool_windows()
            .clone()
            .update(cx, |manager, cx| manager.show("Run", window, cx));
        let tabs = [
            (
                "lib.rs",
                icons::file_types::TEXT,
                &["intelicraft", "crates", "workspace", "src", "lib.rs"][..],
            ),
            (
                "workspace.rs",
                icons::file_types::TEXT,
                &["intelicraft", "crates", "workspace", "src", "workspace.rs"][..],
            ),
            (
                "Cargo.toml",
                icons::file_types::TOML,
                &["intelicraft", "Cargo.toml"][..],
            ),
        ];
        for (title, icon, path) in tabs {
            let item = editor(title, icon, path, cx);
            workspace.open_item(item, window, cx);
        }
        if let Some((first, _)) = workspace.items(cx).into_iter().nth(1) {
            workspace.activate_tab(first, window, cx);
        }
        workspace
    })
    .into()
}
