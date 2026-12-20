//! The Intelicraft Home frame: what IntelliJ 2026.3 opens without a
//! project ("IntelliJ IDEA Home", which replaced the Welcome dialog), named
//! "Intelicraft Home".
//!
//! [`WelcomeView`] is a `workspace::Workspace` frame with the home widget in
//! the header, the "Projects and Files" tool window (Open, New, Clone
//! Repository, the project search and the recent projects), the quick
//! actions in the editor island with Plugins, the theme and the keymap
//! under them, and the product name in the status bar.
//!
//! The app shows it while no project is open and subscribes to its
//! [`WelcomeEvent`]s:
//!
//! ```no_run
//! # use gpui_kit::{AppContext as _, Window};
//! # fn host(window: &mut Window, cx: &mut gpui_kit::App) {
//! let home = cx.new(|cx| welcome::WelcomeView::new(window, cx));
//! // cx.subscribe(&home, |…, event: &WelcomeEvent, …| match event {
//! //     WelcomeEvent::OpenProject(path) => { /* open the workspace */ }
//! //     _ => {}
//! // })
//! # }
//! ```
//!
//! Call [`init`] once after `project::init`: it registers the Home actions.
//! The recent projects come from the [`project::RecentProjects`] global,
//! which the view observes. "Plugins" runs [`PLUGINS_ACTION`] (the settings
//! feature opens its Plugins page), and falls back to the
//! [`WelcomePluginsSlot`].

mod home;
mod projects;
mod view;
mod widgets;

use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Global, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

pub use projects::{PROJECTS_TOOL_WINDOW, ProjectsPanel};
pub use view::{WelcomeEvent, WelcomeView};

/// The GPUI key context of the Home frame.
pub const KEY_CONTEXT: &str = "WelcomeScreen";

/// The frame's name, in the header's home widget and the status bar.
pub const HOME_NAME: &str = "Intelicraft Home";

/// The action "Plugins" runs: IntelliJ's welcome screen Plugins id.
pub const PLUGINS_ACTION: &str = "WelcomeScreen.Plugins";

/// The action the keymap entry runs: IntelliJ's "Switch Keymap" id.
pub const KEYMAP_ACTION: &str = "ChangeKeymap";

type PluginsBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What "Plugins" shows when no feature handles [`PLUGINS_ACTION`]: a hook
/// the plugin host fills, shown in a dialog.
///
/// Without a slot the dialog says no plugins are installed.
///
/// ```no_run
/// # use gpui_kit::{IntoElement, div};
/// # fn setup(cx: &mut gpui_kit::App) {
/// welcome::WelcomePluginsSlot::set(cx, |_window, _cx| div().into_any_element());
/// # }
/// ```
#[derive(Clone)]
pub struct WelcomePluginsSlot {
    build: PluginsBuilder,
}

impl Global for WelcomePluginsSlot {}

impl WelcomePluginsSlot {
    /// Installs `build` as the Plugins dialog's content.
    pub fn set(cx: &mut App, build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) {
        cx.set_global(Self {
            build: Rc::new(build),
        });
        cx.refresh_windows();
    }

    /// The installed slot, if any.
    pub fn get(cx: &App) -> Option<Self> {
        cx.try_global::<Self>().cloned()
    }

    /// Builds the content.
    pub fn build(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        (self.build)(window, cx)
    }
}

type ThemeChosen = Rc<dyn Fn(&str, &mut App)>;

/// What picking a theme in the Home frame's "Theme:" menu does: a hook the
/// application fills to make the theme the user's setting, as Settings ›
/// Appearance does. Without it the theme changes for the session only.
///
/// ```no_run
/// # fn setup(cx: &mut gpui_kit::App) {
/// welcome::WelcomeThemeChooser::set(cx, |id, cx| {
///     ij_theme::set_active_theme(id, cx);
/// });
/// # }
/// ```
#[derive(Clone)]
pub struct WelcomeThemeChooser {
    choose: ThemeChosen,
}

impl Global for WelcomeThemeChooser {}

impl WelcomeThemeChooser {
    /// Installs `choose` as what picking a theme does.
    pub fn set(cx: &mut App, choose: impl Fn(&str, &mut App) + 'static) {
        cx.set_global(Self {
            choose: Rc::new(choose),
        });
    }

    /// Makes the theme `id` the active one: through the installed hook, or
    /// for the session when there is none.
    pub fn choose(id: &str, cx: &mut App) {
        match cx.try_global::<Self>().cloned() {
            Some(chooser) => (chooser.choose)(id, cx),
            None => {
                ij_theme::set_active_theme(id, cx);
            }
        }
    }
}

/// The actions of the Home frame, with IntelliJ's ids.
const ACTIONS: &[(&str, &str)] = &[
    ("NewProject", "New Project…"),
    ("OpenFile", "Open…"),
    ("Vcs.VcsClone", "Clone Repository…"),
    ("ManageRecentProjects", "Manage Recent Projects…"),
    (PLUGINS_ACTION, "Plugins"),
    (KEYMAP_ACTION, "Switch Keymap…"),
];

/// Registers the Home frame's action specs. The view handles the first
/// four while it has focus; other features handle [`PLUGINS_ACTION`] and
/// [`KEYMAP_ACTION`].
pub fn init(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    for (id, text) in ACTIONS {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(*id, *text));
        }
    }
}

/// Shows the [`WelcomePluginsSlot`] in a dialog.
pub(crate) fn open_plugins_dialog(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, window, cx| {
        let text = *cx.ij_tokens().text();
        let welcome = *cx.ij_tokens().welcome();
        let content = match WelcomePluginsSlot::get(cx) {
            Some(slot) => slot.build(window, cx),
            None => div()
                .text_color(text.info_foreground())
                .child("No plugins installed")
                .into_any_element(),
        };
        dialog
            .title("Plugins")
            .w(ij_px(welcome.side_panel_width() * 2, cx))
            .entrance(DialogEntrance::None)
            .child(div().p(ij_px(welcome.dsl_group_gap(), cx)).child(content))
    });
}
