//! Shared rendering options applied by Settings at startup and on Apply.

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

/// Appearance preferences used by the workspace and its reusable components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceOption {
    FullPath,
    ProjectColors,
    KeepPopups,
    MainMenuBar,
    NavigationBar,
    MenuIcons,
    ToolWindowBackground,
    IndentGuides,
    SmallerIndents,
}

/// Values shared across all windows, including windows opened after Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceOptions {
    full_path: bool,
    project_colors: bool,
    keep_popups: bool,
    main_menu_bar: bool,
    navigation_bar: bool,
    menu_icons: bool,
    tool_window_background: bool,
    indent_guides: bool,
    smaller_indents: bool,
}

impl Default for AppearanceOptions {
    fn default() -> Self {
        Self {
            full_path: false,
            project_colors: true,
            keep_popups: false,
            main_menu_bar: false,
            navigation_bar: true,
            menu_icons: true,
            tool_window_background: false,
            indent_guides: false,
            smaller_indents: false,
        }
    }
}

impl Global for AppearanceOptions {}

impl AppearanceOptions {
    /// The options in effect, including during early application startup.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// Show the full path in the window header.
    pub fn full_path(self) -> bool {
        self.full_path
    }

    /// Paint the toolbar with the project's color.
    pub fn project_colors(self) -> bool {
        self.project_colors
    }

    fn value(&mut self, option: AppearanceOption) -> &mut bool {
        match option {
            AppearanceOption::FullPath => &mut self.full_path,
            AppearanceOption::ProjectColors => &mut self.project_colors,
            AppearanceOption::KeepPopups => &mut self.keep_popups,
            AppearanceOption::MainMenuBar => &mut self.main_menu_bar,
            AppearanceOption::NavigationBar => &mut self.navigation_bar,
            AppearanceOption::MenuIcons => &mut self.menu_icons,
            AppearanceOption::ToolWindowBackground => &mut self.tool_window_background,
            AppearanceOption::IndentGuides => &mut self.indent_guides,
            AppearanceOption::SmallerIndents => &mut self.smaller_indents,
        }
    }

    /// Whether a given option is on.
    pub fn enabled(mut self, option: AppearanceOption) -> bool {
        *self.value(option)
    }

    /// Changes a single preference in a pending settings snapshot.
    pub fn set(&mut self, option: AppearanceOption, enabled: bool) {
        *self.value(option) = enabled;
    }
}
