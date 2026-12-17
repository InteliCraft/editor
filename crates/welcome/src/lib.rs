//! The Intelicraft Welcome screen: IntelliJ's New UI welcome frame
//! (`TabbedWelcomeScreen`) with Projects, Customize, Plugins and Learn.
//!
//! The app shows a [`WelcomeView`] while no project is open and subscribes
//! to its [`WelcomeEvent`]s:
//!
//! ```no_run
//! # use gpui_kit::{AppContext as _, Window};
//! # fn host(window: &mut Window, cx: &mut gpui_kit::App) {
//! let welcome = cx.new(|cx| welcome::WelcomeView::new(window, cx));
//! // cx.subscribe(&welcome, |…, event: &WelcomeEvent, …| match event {
//! //     WelcomeEvent::OpenProject(path) => { /* open the workspace */ }
//! //     _ => {}
//! // })
//! # }
//! ```
//!
//! Call [`init`] once after `project::init`: it registers the welcome
//! actions. The recent projects come from the [`project::RecentProjects`]
//! global, which the view observes.

mod view;
mod widgets;

use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::{AnyElement, App, Global, Window};

pub use view::{WelcomeEvent, WelcomeTab, WelcomeView};

/// The GPUI key context of the Welcome screen.
pub const KEY_CONTEXT: &str = "WelcomeScreen";

type PluginsBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What the Plugins page shows: a hook the plugin host fills.
///
/// Without a slot the page shows an empty "Installed" list.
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
    /// Installs `build` as the Plugins page content.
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

    /// Builds the page content.
    pub fn build(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        (self.build)(window, cx)
    }
}

/// The actions of the Welcome screen, with IntelliJ's ids.
const ACTIONS: &[(&str, &str)] = &[
    ("NewProject", "New Project…"),
    ("OpenFile", "Open…"),
    ("Vcs.VcsClone", "Get from VCS…"),
    ("ManageRecentProjects", "Manage Recent Projects…"),
];

/// Registers the Welcome screen's action specs. The view handles them while
/// it has focus.
pub fn init(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    for (id, text) in ACTIONS {
        registry.register(ActionSpec::new(*id, *text));
    }
}
