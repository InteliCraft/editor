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
pub const SCENES: &[Scene] = &[Scene {
    name: "showcase",
    about: "every ij-ui component in its states",
    size: (1200, 900),
    build: crate::showcase::build,
}];

/// The scene called `name`.
pub fn find(name: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|scene| scene.name == name)
}
