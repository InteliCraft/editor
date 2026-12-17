use gpui_kit::{App, Global, KeyBinding};

use crate::{ResolvedKeymap, RunAction, Shortcut, ShortcutWarning};

/// The keymap most recently installed, for menus and tooltips to look up an
/// action's shortcuts.
pub struct ActiveKeymap(ResolvedKeymap);

impl Global for ActiveKeymap {}

impl ActiveKeymap {
    /// The installed keymap, if any.
    pub fn get(cx: &App) -> Option<&ResolvedKeymap> {
        cx.try_global::<Self>().map(|active| &active.0)
    }
}

/// What [`install_keymap`] bound and what it skipped.
#[derive(Clone, Debug, Default)]
pub struct InstallReport {
    binding_count: usize,
    double_modifier_count: usize,
    skipped: Vec<ShortcutWarning>,
}

impl InstallReport {
    /// The number of GPUI key bindings added.
    pub fn binding_count(&self) -> usize {
        self.binding_count
    }

    /// The number of double-modifier gestures, which are left to
    /// [`DoubleModifierDetector`](crate::DoubleModifierDetector).
    pub fn double_modifier_count(&self) -> usize {
        self.double_modifier_count
    }

    /// Shortcuts GPUI cannot express: mouse shortcuts, keys without a GPUI
    /// name, AltGr.
    pub fn skipped(&self) -> &[ShortcutWarning] {
        &self.skipped
    }
}

/// Binds every keyboard shortcut in `keymap` to [`RunAction`] and makes the
/// keymap the [`ActiveKeymap`].
///
/// Bindings have no key context, so they apply wherever focus is; the
/// [`RunAction`] listener decides whether the action runs. When several
/// actions share a keystroke, the one earlier in the keymap takes precedence
/// and later ones are tried if it has no handler (see
/// [`handle_run_action`](crate::handle_run_action)).
///
/// Bindings are added, never replaced. To switch keymaps, call
/// `cx.clear_key_bindings()`, re-add the application's other bindings, then
/// install the new keymap. Call this before `cx.set_menus`, which copies
/// shortcuts from the bindings present at that moment.
pub fn install_keymap(keymap: &ResolvedKeymap, cx: &mut App) -> InstallReport {
    let mut report = InstallReport::default();
    let mut bindings = Vec::new();
    for (id, shortcuts) in keymap.entries() {
        for shortcut in shortcuts {
            let skip =
                |message: String| ShortcutWarning::new(keymap.name().clone(), id.clone(), message);
            match shortcut {
                Shortcut::Keyboard(keyboard) => {
                    let keystrokes = match keyboard.to_gpui() {
                        Ok(keystrokes) => keystrokes,
                        Err(error) => {
                            report.skipped.push(skip(error.to_string()));
                            continue;
                        }
                    };
                    match KeyBinding::load(
                        &keystrokes,
                        Box::new(RunAction::new(id.clone())),
                        None,
                        false,
                        None,
                        cx,
                    ) {
                        Ok(binding) => bindings.push(binding),
                        Err(error) => report.skipped.push(skip(error.to_string())),
                    }
                }
                Shortcut::DoubleModifier(_) => report.double_modifier_count += 1,
                Shortcut::Mouse(_) => report
                    .skipped
                    .push(skip("mouse shortcuts are not bound yet".to_string())),
            }
        }
    }
    report.binding_count = bindings.len();
    // GPUI gives later bindings precedence; reverse so keymap order wins.
    bindings.reverse();
    cx.bind_keys(bindings);
    cx.set_global(ActiveKeymap(keymap.clone()));
    report
}
