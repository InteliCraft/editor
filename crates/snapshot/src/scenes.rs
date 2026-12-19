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
    },
    Scene {
        name: "workspace-empty",
        about: "the main frame with no editor tabs and the Project tool window open",
        size: (1280, 800),
        build: crate::workspace_scene::build_empty,
    },
    Scene {
        name: "workspace",
        about: "the main frame with editor tabs, Project on the left and Run at the bottom",
        size: (1280, 800),
        build: crate::workspace_scene::build,
    },
    Scene {
        name: "editor",
        about: "a Rust file in the code editor: selection, diagnostics, breakpoint, fold",
        size: (1000, 700),
        build: crate::editor_scene::build,
    },
    Scene {
        name: "editor-popups",
        about: "the editor while typing: the completion list and a documentation popup",
        size: (1000, 700),
        build: crate::editor_scene::build_popups,
    },
    Scene {
        name: "project-view",
        about: "the Project tool window over a fixture Rust workspace",
        size: (1280, 800),
        build: crate::project_scene::build,
    },
    Scene {
        name: "welcome",
        about: "Intelicraft Home, the frame without a project, with three recent projects",
        size: (1280, 800),
        build: crate::welcome_scene::build,
    },
    Scene {
        name: "search-everywhere",
        about: "Search Everywhere on the All tab over the IDE frame, searching for \"store\"",
        size: (1280, 800),
        build: crate::search_scene::build,
    },
    Scene {
        name: "settings",
        about: "the Settings dialog's content on Appearance & Behavior > Appearance",
        size: (900, 700),
        build: crate::settings_scene::build,
    },
    Scene {
        name: "settings-editor-general",
        about: "the Settings dialog's content on Editor > General",
        size: (900, 700),
        build: crate::settings_scene::build_editor_general,
    },
    Scene {
        name: "settings-http-proxy",
        about: "the Settings dialog's content on System Settings > HTTP Proxy",
        size: (900, 700),
        build: crate::settings_scene::build_http_proxy,
    },
    Scene {
        name: "settings-commit",
        about: "the Settings dialog's content on Version Control > Commit",
        size: (900, 700),
        build: crate::settings_scene::build_commit,
    },
    Scene {
        name: "app",
        about: "the composed IDE over a fixture Rust project: Project view, two file tabs, status bar",
        size: (1280, 800),
        build: crate::app_scene::build,
    },
    Scene {
        name: "code-views",
        about: "the IDE frame with Structure on the left and Problems at the bottom over a Rust file",
        size: (1280, 800),
        build: crate::code_views_scene::build,
    },
    Scene {
        name: "run-console",
        about: "the IDE frame with README.md and the Run tool window after a Shell Script run exited with 3",
        size: (1280, 800),
        build: crate::run_console_scene::build,
    },
    Scene {
        name: "run-tests",
        about: "the IDE frame with the Run tool window on a finished cargo test run: test tree and console",
        size: (1280, 800),
        build: crate::run_console_scene::build_tests,
    },
    Scene {
        name: "terminal",
        about: "the IDE frame with README.md and the Terminal tool window after ls --color",
        size: (1280, 800),
        build: crate::terminal_scene::build,
    },
    Scene {
        name: "commit",
        about: "the IDE frame with the Commit tool window open on two changes and an unversioned file",
        size: (1280, 800),
        build: crate::vcs_scene::build_commit,
    },
    Scene {
        name: "git-log",
        about: "the IDE frame with the Git tool window's log: twelve commits, a merge, branches and a tag",
        size: (1280, 800),
        build: crate::vcs_scene::build_log,
    },
    Scene {
        name: "services",
        about: "the IDE frame with the Services tool window: runs grouped by type, a console",
        size: (1280, 800),
        build: crate::services_scene::build,
    },
    Scene {
        name: "debug",
        about: "the IDE frame stopped in a debug session: execution point, inline values, frames and variables",
        size: (1280, 800),
        build: crate::debug_scene::build,
    },
    Scene {
        name: "debug-empty",
        about: "the IDE frame with the Debug tool window before anything was debugged: its empty text",
        size: (1280, 800),
        build: crate::debug_scene::build_empty,
    },
    Scene {
        name: "notifications",
        about: "the IDE frame with the Notifications tool window: the balloon history, two unread",
        size: (1280, 800),
        build: crate::git_extras_scene::build_notifications,
    },
    Scene {
        name: "blame",
        about: "the IDE frame with src/store.rs annotated with Git Blame",
        size: (1280, 800),
        build: crate::git_extras_scene::build_blame,
    },
    Scene {
        name: "rename-inplace",
        about: "Shift+F6 on `entry`: the in-place rename with its two occurrences",
        size: (1000, 700),
        build: crate::refactoring_scene::build_rename_inplace,
    },
    Scene {
        name: "parameter-info",
        about: "Ctrl+P on the second argument of `store.put(...)`: the Parameter Info hint",
        size: (1000, 700),
        build: crate::refactoring_scene::build_parameter_info,
    },
    Scene {
        name: "call-hierarchy",
        about: "the IDE frame with the Hierarchy tool window on the callers of `Store::put`",
        size: (1280, 800),
        build: crate::refactoring_scene::build_call_hierarchy,
    },
    Scene {
        name: "find-usages",
        about: "the IDE frame with the Find tool window on the usages of Store: tree and preview",
        size: (1280, 800),
        build: crate::find_scene::build_find_usages,
    },
    Scene {
        name: "show-usages",
        about: "the IDE frame with the Show Usages popup on Store at the caret",
        size: (1280, 800),
        build: crate::find_scene::build_show_usages,
    },
    Scene {
        name: "find-in-files",
        about: "the IDE frame with the Find in Files popup searching for \"store\"",
        size: (1280, 800),
        build: crate::find_scene::build_find_in_files,
    },
    Scene {
        name: "plugins-marketplace",
        about: "Settings › Plugins on the Marketplace tab over a fixed index, sorted by stars",
        size: (900, 700),
        build: crate::plugins_scene::build_marketplace,
    },
    Scene {
        name: "plugins-installed",
        about: "Settings › Plugins on the Installed tab: an update available and a disabled plugin",
        size: (900, 700),
        build: crate::plugins_scene::build_installed,
    },
    Scene {
        name: "plugins-detail",
        about: "Settings › Plugins with a marketplace plugin's details: README and capabilities",
        size: (900, 700),
        build: crate::plugins_scene::build_detail,
    },
];

/// The scene called `name`.
pub fn find(name: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|scene| scene.name == name)
}
