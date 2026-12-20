//! The scene registry.
//!
//! A scene is a named root view with a default window size. To add one,
//! write a module whose `build` function returns the view, and add an entry
//! to [`SCENES`]; `tests/visual/scenes.toml` lists the scenes the visual
//! diff compares.

use gpui_kit::{AnyView, App, Window};

/// A renderable scene.
pub struct Scene {
    name: &'static str,
    about: &'static str,
    size: (u32, u32),
    build: fn(&mut Window, &mut App) -> AnyView,
    /// Runs once the built scene has been drawn and settled: clicks and
    /// actions that need the laid-out frame, such as opening a menu.
    after_draw: Option<fn(&mut Window, &mut App)>,
}

impl Scene {
    /// The name given on the command line.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// A one-line description for `--list`.
    pub fn about(&self) -> &'static str {
        self.about
    }

    /// The default window size in logical pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// What to do once the scene has been drawn, before the capture.
    pub fn after_draw(&self) -> Option<fn(&mut Window, &mut App)> {
        self.after_draw
    }

    /// Builds the scene's root view.
    pub fn build(&self, window: &mut Window, cx: &mut App) -> AnyView {
        (self.build)(window, cx)
    }
}

/// Every scene, in `--list` order.
pub const SCENES: &[Scene] = &[
    Scene {
        name: "showcase",
        about: "every ij-ui component in its states",
        size: (1200, 900),
        build: crate::showcase::build,
        after_draw: None,
    },
    Scene {
        name: "workspace-empty",
        about: "the main frame with no editor tabs and the Project tool window open",
        size: (1280, 800),
        build: crate::workspace_scene::build_empty,
        after_draw: None,
    },
    Scene {
        name: "workspace",
        about: "the main frame with editor tabs, Project on the left and Run at the bottom",
        size: (1280, 800),
        build: crate::workspace_scene::build,
        after_draw: None,
    },
    Scene {
        name: "editor",
        about: "a Rust file in the code editor: selection, diagnostics, breakpoint, fold",
        size: (1000, 700),
        build: crate::editor_scene::build,
        after_draw: None,
    },
    Scene {
        name: "editor-popups",
        about: "the editor while typing: the completion list and a documentation popup",
        size: (1000, 700),
        build: crate::editor_scene::build_popups,
        after_draw: None,
    },
    Scene {
        name: "project-view",
        about: "the Project tool window over a fixture Rust workspace",
        size: (1280, 800),
        build: crate::project_scene::build,
        after_draw: None,
    },
    Scene {
        name: "welcome",
        about: "Intelicraft Home, the frame without a project, with three recent projects",
        size: (1280, 800),
        build: crate::welcome_scene::build,
        after_draw: None,
    },
    Scene {
        name: "search-everywhere",
        about: "Search Everywhere on the All tab over the IDE frame, searching for \"store\"",
        size: (1280, 800),
        build: crate::search_scene::build,
        after_draw: None,
    },
    Scene {
        name: "settings",
        about: "the Settings dialog's content on Appearance & Behavior > Appearance",
        size: (900, 700),
        build: crate::settings_scene::build,
        after_draw: None,
    },
    Scene {
        name: "settings-editor-general",
        about: "the Settings dialog's content on Editor > General",
        size: (900, 700),
        build: crate::settings_scene::build_editor_general,
        after_draw: None,
    },
    Scene {
        name: "settings-http-proxy",
        about: "the Settings dialog's content on System Settings > HTTP Proxy",
        size: (900, 700),
        build: crate::settings_scene::build_http_proxy,
        after_draw: None,
    },
    Scene {
        name: "settings-commit",
        about: "the Settings dialog's content on Version Control > Commit",
        size: (900, 700),
        build: crate::settings_scene::build_commit,
        after_draw: None,
    },
    Scene {
        name: "settings-keymap",
        about: "the Settings dialog's content on Keymap, Main Menu > Navigate open",
        size: (900, 700),
        build: crate::settings_scene::build_keymap,
        after_draw: None,
    },
    Scene {
        name: "keyboard-shortcut-dialog",
        about: "the Keyboard Shortcut dialog over Settings > Keymap, with a conflict",
        size: (900, 700),
        build: crate::settings_scene::build_keymap,
        after_draw: Some(crate::settings_scene::after_keyboard_shortcut),
    },
    Scene {
        name: "app",
        about: "the composed IDE over a fixture Rust project: Project view, two file tabs, status bar",
        size: (1280, 800),
        build: crate::app_scene::build,
        after_draw: None,
    },
    Scene {
        name: "code-views",
        about: "the IDE frame with Structure on the left and Problems at the bottom over a Rust file",
        size: (1280, 800),
        build: crate::code_views_scene::build,
        after_draw: None,
    },
    Scene {
        name: "run-console",
        about: "the IDE frame with README.md and the Run tool window after a Shell Script run exited with 3",
        size: (1280, 800),
        build: crate::run_console_scene::build,
        after_draw: None,
    },
    Scene {
        name: "run-tests",
        about: "the IDE frame with the Run tool window on a finished cargo test run: test tree and console",
        size: (1280, 800),
        build: crate::run_console_scene::build_tests,
        after_draw: None,
    },
    Scene {
        name: "terminal",
        about: "the IDE frame with README.md and the Terminal tool window after ls --color",
        size: (1280, 800),
        build: crate::terminal_scene::build,
        after_draw: None,
    },
    Scene {
        name: "commit",
        about: "the IDE frame with the Commit tool window open on two changes and an unversioned file",
        size: (1280, 800),
        build: crate::vcs_scene::build_commit,
        after_draw: None,
    },
    Scene {
        name: "git-log",
        about: "the IDE frame with the Git tool window's log: twelve commits, a merge, branches and a tag",
        size: (1280, 800),
        build: crate::vcs_scene::build_log,
        after_draw: None,
    },
    Scene {
        name: "services",
        about: "the IDE frame with the Services tool window: runs grouped by type, a console",
        size: (1280, 800),
        build: crate::services_scene::build,
        after_draw: None,
    },
    Scene {
        name: "debug",
        about: "the IDE frame stopped in a debug session: execution point, inline values, frames and variables",
        size: (1280, 800),
        build: crate::debug_scene::build,
        after_draw: None,
    },
    Scene {
        name: "evaluate-dialog",
        about: "the debug scene with Evaluate Expression open on `items`, evaluated",
        size: (1280, 800),
        build: crate::debug_scene::build,
        after_draw: Some(crate::debug_scene::after_evaluate),
    },
    Scene {
        name: "debug-empty",
        about: "the IDE frame with the Debug tool window before anything was debugged: its empty text",
        size: (1280, 800),
        build: crate::debug_scene::build_empty,
        after_draw: None,
    },
    Scene {
        name: "notifications",
        about: "the IDE frame with the Notifications tool window: the balloon history, two unread",
        size: (1280, 800),
        build: crate::git_extras_scene::build_notifications,
        after_draw: None,
    },
    Scene {
        name: "blame",
        about: "the IDE frame with src/store.rs annotated with Git Blame",
        size: (1280, 800),
        build: crate::git_extras_scene::build_blame,
        after_draw: None,
    },
    Scene {
        name: "rename-inplace",
        about: "Shift+F6 on `entry`: the in-place rename with its two occurrences",
        size: (1000, 700),
        build: crate::refactoring_scene::build_rename_inplace,
        after_draw: None,
    },
    Scene {
        name: "parameter-info",
        about: "Ctrl+P on the second argument of `store.put(...)`: the Parameter Info hint",
        size: (1000, 700),
        build: crate::refactoring_scene::build_parameter_info,
        after_draw: None,
    },
    Scene {
        name: "intentions",
        about: "Alt+Enter on `entry`: the intentions popup with five assists",
        size: (1000, 700),
        build: crate::refactoring_scene::build_intentions,
        after_draw: None,
    },
    Scene {
        name: "call-hierarchy",
        about: "the IDE frame with the Hierarchy tool window on the callers of `Store::put`",
        size: (1280, 800),
        build: crate::refactoring_scene::build_call_hierarchy,
        after_draw: None,
    },
    Scene {
        name: "find-usages",
        about: "the IDE frame with the Find tool window on the usages of Store: tree and preview",
        size: (1280, 800),
        build: crate::find_scene::build_find_usages,
        after_draw: None,
    },
    Scene {
        name: "show-usages",
        about: "the IDE frame with the Show Usages popup on Store at the caret",
        size: (1280, 800),
        build: crate::find_scene::build_show_usages,
        after_draw: None,
    },
    Scene {
        name: "find-in-files",
        about: "the IDE frame with the Find in Files popup searching for \"store\"",
        size: (1280, 800),
        build: crate::find_scene::build_find_in_files,
        after_draw: None,
    },
    Scene {
        name: "plugins-marketplace",
        about: "Settings › Plugins on the Marketplace tab over a fixed index, sorted by stars",
        size: (900, 700),
        build: crate::plugins_scene::build_marketplace,
        after_draw: None,
    },
    Scene {
        name: "plugins-installed",
        about: "Settings › Plugins on the Installed tab: an update available and a disabled plugin",
        size: (900, 700),
        build: crate::plugins_scene::build_installed,
        after_draw: None,
    },
    Scene {
        name: "plugins-detail",
        about: "Settings › Plugins with a marketplace plugin's details: README and capabilities",
        size: (900, 700),
        build: crate::plugins_scene::build_detail,
        after_draw: None,
    },
    Scene {
        name: "plugin-permissions",
        about: "Settings › Plugins with an installed plugin's Permissions tab: its process and download rules",
        size: (900, 700),
        build: crate::plugins_scene::build_permissions,
        after_draw: None,
    },
    Scene {
        name: "recent-files",
        about: "Recent Files (Ctrl+E) over the app scene: both open files",
        size: (1280, 800),
        build: crate::popups_scene::build_recent_files,
        after_draw: Some(crate::popups_scene::after_recent_files),
    },
    Scene {
        name: "editor-context-menu",
        about: "the editor's context menu, right-clicked in store.rs",
        size: (1280, 800),
        build: crate::app_scene::build,
        after_draw: Some(crate::popups_scene::after_editor_context_menu),
    },
    Scene {
        name: "project-context-menu",
        about: "the Project view's context menu on the src folder",
        size: (1280, 800),
        build: crate::app_scene::build,
        after_draw: Some(crate::popups_scene::after_project_context_menu),
    },
    Scene {
        name: "main-menu",
        about: "the main menu under the hamburger button, File open",
        size: (1280, 800),
        build: crate::app_scene::build,
        after_draw: Some(crate::popups_scene::after_main_menu),
    },
    Scene {
        name: "run-configurations",
        about: "the Run widget's configuration chooser, \"Run inventory\"'s submenu open",
        size: (1280, 800),
        build: crate::popups_scene::build_run_configurations,
        after_draw: Some(crate::popups_scene::after_run_configurations),
    },
    Scene {
        name: "edit-configurations",
        about: "the Run/Debug Configurations dialog on \"Run inventory\"",
        size: (1280, 800),
        build: crate::popups_scene::build_run_configurations,
        after_draw: Some(crate::popups_scene::after_edit_configurations),
    },
    Scene {
        name: "breakpoints-dialog",
        about: "the Breakpoints dialog: three breakpoints, one conditional, one disabled",
        size: (1280, 800),
        build: crate::popups_scene::build_breakpoints_dialog,
        after_draw: Some(crate::popups_scene::after_breakpoints_dialog),
    },
    Scene {
        name: "branch-popup",
        about: "the Git branches popup over the commit fixture",
        size: (1280, 800),
        build: crate::popups_scene::build_branch_popup,
        after_draw: Some(crate::popups_scene::after_branch_popup),
    },
];

/// The scene called `name`.
pub fn find(name: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|scene| scene.name == name)
}
