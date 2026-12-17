//! The saved bounds of a project window.

use std::path::Path;

use anyhow::{Context as _, Result};
use gpui_kit::{Bounds, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

/// How a window was shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

/// Where a project window was and how big, in logical pixels. For a
/// maximized or fullscreen window these are the bounds it restores to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacement {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    mode: Mode,
}

/// A window smaller than this was not saved by a usable session.
const MIN_EXTENT: f32 = 200.;

impl WindowPlacement {
    /// The placement of a window with `bounds`.
    pub fn of(bounds: WindowBounds) -> Self {
        let (mode, bounds) = match bounds {
            WindowBounds::Windowed(bounds) => (Mode::Windowed, bounds),
            WindowBounds::Maximized(bounds) => (Mode::Maximized, bounds),
            WindowBounds::Fullscreen(bounds) => (Mode::Fullscreen, bounds),
        };
        Self {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            mode,
        }
    }

    /// The bounds to open the window with; `None` when the saved size is
    /// not usable.
    pub fn window_bounds(&self) -> Option<WindowBounds> {
        let usable = [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
            && self.width >= MIN_EXTENT
            && self.height >= MIN_EXTENT;
        if !usable {
            return None;
        }
        // Saved window geometry, not IntelliJ metrics: the values are the
        // logical pixels the platform reported.
        let bounds = Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        );
        Some(match self.mode {
            Mode::Windowed => WindowBounds::Windowed(bounds),
            Mode::Maximized => WindowBounds::Maximized(bounds),
            Mode::Fullscreen => WindowBounds::Fullscreen(bounds),
        })
    }

    /// Reads a placement; `None` when there is no usable file.
    pub fn load(file: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(file).ok()?;
        toml::from_str(&text).ok()
    }

    /// Writes the placement, creating the directory. Blocking.
    pub fn save(&self, file: &Path) -> Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string(self).context("serializing the window placement")?;
        std::fs::write(file, text).with_context(|| format!("writing {}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_round_trips() {
        let bounds = WindowBounds::Maximized(Bounds::new(
            point(px(40.), px(60.)),
            size(px(1400.), px(900.)),
        ));
        let placement = WindowPlacement::of(bounds);
        let text = toml::to_string(&placement).unwrap();
        let back: WindowPlacement = toml::from_str(&text).unwrap();
        assert_eq!(back, placement);
        assert_eq!(back.window_bounds(), Some(bounds));
    }

    #[test]
    fn a_collapsed_window_is_not_restored() {
        let placement = WindowPlacement::of(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(10.), px(10.)),
        )));
        assert_eq!(placement.window_bounds(), None);
    }
}
