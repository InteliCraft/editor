//! [`FindSettings`]: the in-editor find options that outlive one search
//! (`FindSettings` in IntelliJ), and the toggle action Edit | Find | Scroll
//! to Results During Typing.

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::{App, Global};

/// The id of Edit | Find | Scroll to Results During Typing.
pub const TOGGLE_SCROLL_TO_RESULTS: &str = "ToggleScrollToResultsDuringTypingAction";

/// The find options. A GPUI global; without one the editor uses
/// IntelliJ's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindSettings {
    /// Whether typing in the find bar scrolls the editor to the occurrence
    /// it selects (`SCROLL_TO_RESULTS_DURING_TYPING`, on by default).
    pub scroll_to_results_during_typing: bool,
}

impl Default for FindSettings {
    fn default() -> Self {
        Self {
            scroll_to_results_during_typing: true,
        }
    }
}

impl Global for FindSettings {}

impl FindSettings {
    /// The settings in effect.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

/// Registers Scroll to Results During Typing: a toggle of
/// [`FindSettings::scroll_to_results_during_typing`].
pub(crate) fn register(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    if registry.spec(TOGGLE_SCROLL_TO_RESULTS).is_none() {
        registry.register(ActionSpec::new(
            TOGGLE_SCROLL_TO_RESULTS,
            "Scroll to Results During Typing",
        ));
    }
    registry.on_toggle_state(TOGGLE_SCROLL_TO_RESULTS, |cx| {
        FindSettings::get(cx).scroll_to_results_during_typing
    });
    registry.on_run(TOGGLE_SCROLL_TO_RESULTS, |_, cx| {
        let settings = cx.default_global::<FindSettings>();
        settings.scroll_to_results_during_typing = !settings.scroll_to_results_during_typing;
    });
}
