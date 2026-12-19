//! Popups, menus and dialogs over the composed IDE frame of the `app`
//! scene:
//!
//! - `recent-files`: Recent Files (Ctrl+E) with both files of the fixture;
//! - `editor-context-menu`: the editor's context menu, right-clicked in
//!   `store.rs`;
//! - `project-context-menu`: the Project view's context menu on `store.rs`;
//! - `main-menu`: the main menu bar expanded from the hamburger, File ›
//!   New open;
//! - `run-configurations`: the Run widget's configuration chooser, the
//!   submenu of "Run inventory" open;
//! - `edit-configurations`: the Run/Debug Configurations dialog;
//! - `breakpoints-dialog`: the Breakpoints dialog over three breakpoints;
//! - `branch-popup`: the Git branches popup over the commit fixture.
//!
//! Each opens its popup in its scene's `after_draw`, once the frame has
//! been laid out.

use actions::RunAction;
use gpui_kit::{
    AnyView, App, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, Point, Window, point, px,
};
use intelicraft::Intelicraft;
use run::{CargoCommand, CargoSettings, RunConfiguration, ShellSettings};

/// Dispatches IntelliJ's action `id` from the focused view.
fn run_action(window: &mut Window, cx: &mut App, id: &'static str) {
    window.dispatch_action(Box::new(RunAction::new(id)), cx);
}

fn mouse_down(position: Point<gpui_kit::Pixels>, button: MouseButton) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    })
}

fn mouse_up(position: Point<gpui_kit::Pixels>, button: MouseButton) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
    })
}

/// A click at `position` with `button`.
fn click(
    window: &mut Window,
    cx: &mut App,
    position: Point<gpui_kit::Pixels>,
    button: MouseButton,
) {
    window.dispatch_event(mouse_down(position, button), cx);
    window.dispatch_event(mouse_up(position, button), cx);
}

/// The pointer resting at `position`.
fn hover(window: &mut Window, cx: &mut App, position: Point<gpui_kit::Pixels>) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }),
        cx,
    );
}

/// The `app` scene with three run configurations, "Run inventory"
/// selected.
fn app_with_configurations(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let runs = session.read(cx).run_controller().clone();
        runs.update(cx, |runs, cx| {
            runs.add_configuration(
                RunConfiguration::cargo(
                    "Test inventory",
                    CargoSettings::new(CargoCommand::Test).package("inventory"),
                ),
                cx,
            );
            runs.add_configuration(
                RunConfiguration::shell("hello", ShellSettings::new("echo hello")),
                cx,
            );
            runs.add_configuration(
                RunConfiguration::cargo(
                    "Run inventory",
                    CargoSettings::new(CargoCommand::Run).package("inventory"),
                ),
                cx,
            );
        });
    }
    view
}

/// The `app` scene with its two files in the project's recent files, as
/// opening them from the Project view records them.
pub fn build_recent_files(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let root = session.read(cx).root().to_path_buf();
        let project = session.read(cx).project().clone();
        project.update(cx, |project, cx| {
            for file in ["src/main.rs", "src/store.rs"] {
                project.file_opened(&root.join(file), cx);
            }
        });
    }
    view
}

pub fn after_recent_files(window: &mut Window, cx: &mut App) {
    // The popup lists the active window's project.
    window.activate_window();
    run_action(window, cx, "RecentFiles");
}

pub fn after_editor_context_menu(window: &mut Window, cx: &mut App) {
    click(window, cx, point(px(760.), px(323.)), MouseButton::Right);
}

pub fn after_project_context_menu(window: &mut Window, cx: &mut App) {
    click(window, cx, point(px(150.), px(197.)), MouseButton::Right);
}

/// Expands the main menu bar from the hamburger (File opens), then rests
/// the pointer on File › New so its submenu opens.
pub fn after_main_menu(window: &mut Window, cx: &mut App) {
    click(window, cx, point(px(60.), px(20.)), MouseButton::Left);
    window.draw(cx).clear(cx);
    hover(window, cx, point(px(80.), px(60.)));
}

pub fn build_run_configurations(window: &mut Window, cx: &mut App) -> AnyView {
    app_with_configurations(window, cx)
}

/// Clicks the header's Run widget, which opens the chooser under it, then
/// rests the pointer on "Run inventory" so its submenu opens.
pub fn after_run_configurations(window: &mut Window, cx: &mut App) {
    click(window, cx, point(px(930.), px(20.)), MouseButton::Left);
    // The widget dispatches its action once the click's effects flush;
    // the pointer must still be on the widget then, which places the menu.
    window.defer(cx, |window, cx| {
        window.draw(cx).clear(cx);
        hover(window, cx, point(px(930.), px(84.)));
    });
}

pub fn after_edit_configurations(window: &mut Window, cx: &mut App) {
    run_action(window, cx, "editRunConfigurations");
}

pub fn build_breakpoints_dialog(window: &mut Window, cx: &mut App) -> AnyView {
    let view = crate::app_scene::build(window, cx);
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let root = session.read(cx).root().to_path_buf();
        let debugger = session.read(cx).debugger().clone();
        let main = root.join("src/main.rs");
        let store = root.join("src/store.rs");
        debugger.update(cx, |debugger, cx| {
            debugger.update_breakpoints(cx, |breakpoints| {
                let mut changed = breakpoints.set_lines(&main, [6]);
                changed |= breakpoints.set_lines(&store, [30, 35]);
                changed |= breakpoints.set_condition(&store, 30, "value.len() > 1024");
                changed |= breakpoints.set_enabled(&store, 35, false);
                changed
            });
        });
    }
    view
}

pub fn after_breakpoints_dialog(window: &mut Window, cx: &mut App) {
    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let debugger = session.read(cx).debugger().clone();
        let store = session.read(cx).root().join("src/store.rs");
        // The conditional breakpoint, so its settings show the condition.
        let dialog = debugger::open_breakpoints(debugger, window, cx);
        dialog.update(cx, |dialog, cx| dialog.select(&store, 30, window, cx));
    }
}

pub fn build_branch_popup(window: &mut Window, cx: &mut App) -> AnyView {
    let root = crate::vcs_scene::commit_fixture("branch-popup");
    let workspace = crate::vcs_scene::frame(&root, window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("README.md"), window, cx);
    let focus = gpui_kit::Focusable::focus_handle(tab.read(cx).editor().read(cx), cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}

pub fn after_branch_popup(window: &mut Window, cx: &mut App) {
    run_action(window, cx, "Git.Branches");
}
