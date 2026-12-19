//! Edit | Macros: recording keystrokes and playing them back, as
//! IntelliJ's macros plugin does (`ActionMacroManager`) for its last,
//! unnamed macro.
//!
//! "Start Macro Recording" (`StartStopMacroRecording`) observes every
//! keystroke the application resolves until it runs again ("Stop Macro
//! Recording"); "Play Back Last Macro" (`PlaybackLastMacro`) types the
//! recorded keystrokes into the focused view of the window it runs in.

use actions::{ActionRegistry, RunAction};
use gpui_kit::{App, Global, Keystroke, SharedString, Subscription, Window};

/// The id of Start/Stop Macro Recording.
pub const START_STOP_MACRO_RECORDING: &str = "StartStopMacroRecording";
/// The id of Play Back Last Macro.
pub const PLAYBACK_LAST_MACRO: &str = "PlaybackLastMacro";

/// The macro being recorded and the last one recorded.
#[derive(Default)]
struct MacroRecorder {
    recording: Option<Recording>,
    last: Vec<Keystroke>,
}

struct Recording {
    keystrokes: Vec<Keystroke>,
    _observer: Subscription,
}

impl Global for MacroRecorder {}

/// Whether a macro is being recorded.
pub fn is_recording(cx: &App) -> bool {
    cx.try_global::<MacroRecorder>()
        .is_some_and(|recorder| recorder.recording.is_some())
}

/// The keystrokes of the last recorded macro.
pub fn last_macro(cx: &App) -> Vec<Keystroke> {
    cx.try_global::<MacroRecorder>()
        .map(|recorder| recorder.last.clone())
        .unwrap_or_default()
}

/// Starts recording, or stops and keeps what was recorded as the last macro.
pub fn start_stop_recording(cx: &mut App) {
    let recorder = cx.default_global::<MacroRecorder>();
    if let Some(recording) = recorder.recording.take() {
        recorder.last = recording.keystrokes;
        return;
    }
    let observer = cx.observe_keystrokes(|event, _, cx| {
        // The keystroke that stops the recording is not part of it.
        let stops = event
            .action
            .as_ref()
            .and_then(|action| action.as_any().downcast_ref::<RunAction>())
            .is_some_and(|action| action.id().as_str() == START_STOP_MACRO_RECORDING);
        if stops {
            return;
        }
        if let Some(recording) = cx.default_global::<MacroRecorder>().recording.as_mut() {
            recording.keystrokes.push(event.keystroke.clone());
        }
    });
    cx.global_mut::<MacroRecorder>().recording = Some(Recording {
        keystrokes: Vec::new(),
        _observer: observer,
    });
}

/// Types the last macro's keystrokes into `window`.
pub fn play_back_last_macro(window: &mut Window, cx: &mut App) {
    for keystroke in last_macro(cx) {
        window.dispatch_keystroke(keystroke, cx);
    }
}

/// Registers the macro actions' handlers and Start/Stop's changing text.
pub(crate) fn register(registry: &mut ActionRegistry) {
    registry.on_run(START_STOP_MACRO_RECORDING, |_, cx| start_stop_recording(cx));
    registry.on_update_text(START_STOP_MACRO_RECORDING, |cx| {
        SharedString::from(if is_recording(cx) {
            "Stop Macro Recording"
        } else {
            "Start Macro Recording"
        })
    });
    registry.on_run(PLAYBACK_LAST_MACRO, play_back_last_macro);
}
