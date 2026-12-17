use std::time::{Duration, Instant};

use gpui_kit::Modifiers;

use crate::ModifierKey;

/// Detects a modifier pressed and released twice on its own, such as Double
/// Shift for Search Everywhere.
///
/// GPUI key bindings cannot express this gesture, so the workspace feeds the
/// detector from its root element:
///
/// - `.on_modifiers_changed(...)` (GPUI's `ModifiersChangedEvent`, delivered
///   along the focus path, which always includes the root) calls
///   [`modifiers_changed`](Self::modifiers_changed) with `event.modifiers`;
/// - `.on_key_down(...)` calls [`key_pressed`](Self::key_pressed) unless
///   `event.keystroke.is_modifier_key()`.
///
/// When `modifiers_changed` returns a key, the workspace dispatches
/// [`RunAction`](crate::RunAction) for each id from
/// [`ResolvedKeymap::double_modifier_actions`](crate::ResolvedKeymap::double_modifier_actions),
/// via `window.dispatch_action(RunAction::new(id).boxed_clone(), cx)`.
///
/// The timing follows IntelliJ's `ModifierKeyDoubleClickHandler`: press,
/// release, press, release, each within [`DEFAULT_INTERVAL`](Self::DEFAULT_INTERVAL)
/// of the previous step, firing on the second release. Another key, another
/// modifier, or a modifier press within 100 ms after another key resets it.
#[derive(Clone, Debug)]
pub struct DoubleModifierDetector {
    interval: Duration,
    phase: Phase,
    held: Modifiers,
    last_step: Option<Instant>,
    last_other_key: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    FirstPressed(ModifierKey),
    FirstReleased(ModifierKey),
    SecondPressed(ModifierKey),
}

enum Transition {
    Pressed(ModifierKey),
    Released(ModifierKey),
    Other,
}

impl Default for DoubleModifierDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl DoubleModifierDetector {
    /// The longest gap between two steps of the gesture, as in IntelliJ.
    pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(300);

    /// A modifier pressed this soon after another key does not start a
    /// gesture, so fast typing with Shift does not trigger it.
    const OTHER_KEY_GUARD: Duration = Duration::from_millis(100);

    /// A detector with the default interval.
    pub fn new() -> Self {
        Self {
            interval: Self::DEFAULT_INTERVAL,
            phase: Phase::Idle,
            held: Modifiers::none(),
            last_step: None,
            last_other_key: None,
        }
    }

    /// Sets the longest gap between steps.
    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// The longest gap between steps.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Feeds the modifier state after a change. Returns the modifier whose
    /// double press just completed.
    pub fn modifiers_changed(&mut self, modifiers: &Modifiers, at: Instant) -> Option<ModifierKey> {
        let transition = match (sole_modifier(&self.held), sole_modifier(modifiers)) {
            (Ok(None), Ok(Some(key))) => Transition::Pressed(key),
            (Ok(Some(key)), Ok(None)) => Transition::Released(key),
            _ => Transition::Other,
        };
        self.held = *modifiers;

        if self.phase != Phase::Idle
            && self
                .last_step
                .is_none_or(|last| at.saturating_duration_since(last) > self.interval)
        {
            self.phase = Phase::Idle;
        }

        let (phase, fired) = match (self.phase, transition) {
            (Phase::FirstReleased(first), Transition::Pressed(key)) if first == key => {
                (Phase::SecondPressed(key), None)
            }
            (_, Transition::Pressed(key)) => {
                let after_other_key = self.last_other_key.is_some_and(|other| {
                    at.saturating_duration_since(other) < Self::OTHER_KEY_GUARD
                });
                if after_other_key {
                    (Phase::Idle, None)
                } else {
                    (Phase::FirstPressed(key), None)
                }
            }
            (Phase::FirstPressed(first), Transition::Released(key)) if first == key => {
                (Phase::FirstReleased(key), None)
            }
            (Phase::SecondPressed(first), Transition::Released(key)) if first == key => {
                (Phase::Idle, Some(key))
            }
            _ => (Phase::Idle, None),
        };
        self.phase = phase;
        self.last_step = Some(at);
        fired
    }

    /// Feeds a non-modifier key press, which cancels a gesture in progress.
    pub fn key_pressed(&mut self, at: Instant) {
        self.phase = Phase::Idle;
        self.last_other_key = Some(at);
    }

    /// Cancels a gesture in progress, for example when the window loses focus.
    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.held = Modifiers::none();
    }
}

/// `Ok(None)` for no modifiers, `Ok(Some(key))` for exactly one, `Err` for more.
fn sole_modifier(modifiers: &Modifiers) -> Result<Option<ModifierKey>, ()> {
    let held = [
        (modifiers.control, ModifierKey::Control),
        (modifiers.alt, ModifierKey::Alt),
        (modifiers.shift, ModifierKey::Shift),
        (modifiers.platform, ModifierKey::Meta),
    ];
    if modifiers.function {
        return Err(());
    }
    let mut found = None;
    for (is_held, key) in held {
        if is_held {
            if found.is_some() {
                return Err(());
            }
            found = Some(key);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Feeds `(modifiers, time offset)` steps; returns what each step fired.
    fn run(
        detector: &mut DoubleModifierDetector,
        start: Instant,
        steps: &[(Modifiers, u64)],
    ) -> Vec<Option<ModifierKey>> {
        steps
            .iter()
            .map(|(modifiers, offset)| detector.modifiers_changed(modifiers, start + ms(*offset)))
            .collect()
    }

    #[test]
    fn double_shift_fires_on_second_release() {
        let mut detector = DoubleModifierDetector::new();
        let start = Instant::now();
        let shift = Modifiers::shift();
        let none = Modifiers::none();
        let fired = run(
            &mut detector,
            start,
            &[(shift, 0), (none, 80), (shift, 160), (none, 240)],
        );
        assert_eq!(fired, [None, None, None, Some(ModifierKey::Shift)]);
        // The gesture resets after firing: one more press-release does nothing.
        let fired = run(&mut detector, start, &[(shift, 300), (none, 350)]);
        assert_eq!(fired, [None, None]);
    }

    #[test]
    fn double_ctrl_fires() {
        let mut detector = DoubleModifierDetector::new();
        let ctrl = Modifiers::control();
        let none = Modifiers::none();
        let fired = run(
            &mut detector,
            Instant::now(),
            &[(ctrl, 0), (none, 50), (ctrl, 100), (none, 150)],
        );
        assert_eq!(fired[3], Some(ModifierKey::Control));
    }

    #[test]
    fn slow_presses_do_not_fire() {
        let mut detector = DoubleModifierDetector::new();
        let shift = Modifiers::shift();
        let none = Modifiers::none();
        let fired = run(
            &mut detector,
            Instant::now(),
            &[(shift, 0), (none, 80), (shift, 500), (none, 580)],
        );
        assert_eq!(fired, [None; 4]);
        // But the late press starts a new gesture.
        let mut detector = DoubleModifierDetector::new();
        let fired = run(
            &mut detector,
            Instant::now(),
            &[
                (shift, 0),
                (none, 80),
                (shift, 500),
                (none, 580),
                (shift, 650),
                (none, 700),
            ],
        );
        assert_eq!(fired[5], Some(ModifierKey::Shift));
    }

    #[test]
    fn different_modifiers_do_not_fire() {
        let mut detector = DoubleModifierDetector::new();
        let fired = run(
            &mut detector,
            Instant::now(),
            &[
                (Modifiers::shift(), 0),
                (Modifiers::none(), 50),
                (Modifiers::control(), 100),
                (Modifiers::none(), 150),
            ],
        );
        assert_eq!(fired, [None; 4]);
    }

    #[test]
    fn chord_with_another_modifier_does_not_fire() {
        let mut detector = DoubleModifierDetector::new();
        let fired = run(
            &mut detector,
            Instant::now(),
            &[
                (Modifiers::shift(), 0),
                (Modifiers::none(), 50),
                (Modifiers::shift(), 100),
                (Modifiers::control_shift(), 120),
                (Modifiers::shift(), 140),
                (Modifiers::none(), 160),
            ],
        );
        assert_eq!(fired, [None; 6]);
    }

    #[test]
    fn another_key_cancels_the_gesture() {
        let mut detector = DoubleModifierDetector::new();
        let start = Instant::now();
        let shift = Modifiers::shift();
        let none = Modifiers::none();
        // Shift+A, then Shift+B, typed quickly: never a double Shift.
        assert_eq!(detector.modifiers_changed(&shift, start), None);
        detector.key_pressed(start + ms(30));
        assert_eq!(detector.modifiers_changed(&none, start + ms(60)), None);
        assert_eq!(detector.modifiers_changed(&shift, start + ms(120)), None);
        assert_eq!(detector.modifiers_changed(&none, start + ms(180)), None);
        // A Shift press right after typing a letter does not start a gesture.
        detector.key_pressed(start + ms(200));
        let fired = run(
            &mut detector,
            start,
            &[(shift, 250), (none, 300), (shift, 350), (none, 400)],
        );
        assert_eq!(fired, [None; 4]);
    }
}
