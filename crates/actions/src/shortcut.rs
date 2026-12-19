//! IntelliJ shortcuts: parsing Swing keystroke strings, converting them to
//! GPUI keystroke syntax, and formatting them the way IntelliJ does on Linux.

use std::fmt;

use gpui_kit::SharedString;

/// A modifier key.
///
/// `Meta` is the key IntelliJ calls "meta"; on Linux it is the Super/Windows
/// key, which GPUI calls `super` (its `platform` modifier).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModifierKey {
    /// The Control key.
    Control,
    /// The Alt key.
    Alt,
    /// The Shift key.
    Shift,
    /// The Meta (Super/Windows) key.
    Meta,
    /// The AltGr key. GPUI has no such modifier, so shortcuts using it are skipped.
    AltGraph,
}

impl ModifierKey {
    /// The modifiers in IntelliJ's display order (`KeyEvent.getKeyModifiersText`).
    const DISPLAY_ORDER: [ModifierKey; 5] = [
        ModifierKey::Meta,
        ModifierKey::Control,
        ModifierKey::Alt,
        ModifierKey::Shift,
        ModifierKey::AltGraph,
    ];

    fn bit(self) -> u8 {
        match self {
            ModifierKey::Control => 1,
            ModifierKey::Alt => 2,
            ModifierKey::Shift => 4,
            ModifierKey::Meta => 8,
            ModifierKey::AltGraph => 16,
        }
    }

    /// The label IntelliJ shows on Linux, for example `"Ctrl"`.
    pub fn label(self) -> &'static str {
        match self {
            ModifierKey::Control => "Ctrl",
            ModifierKey::Alt => "Alt",
            ModifierKey::Shift => "Shift",
            ModifierKey::Meta => "Meta",
            ModifierKey::AltGraph => "Alt Graph",
        }
    }

    /// Parses a Swing modifier token (`ctrl`, `control`, `shift`, `alt`,
    /// `meta`, `altGraph`), case-insensitively.
    fn from_swing_token(token: &str) -> Option<Self> {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(ModifierKey::Control),
            "alt" => Some(ModifierKey::Alt),
            "shift" => Some(ModifierKey::Shift),
            "meta" => Some(ModifierKey::Meta),
            "altgr" | "altgraph" => Some(ModifierKey::AltGraph),
            _ => None,
        }
    }

    /// The modifier a key code stands for when the key itself is a modifier
    /// (`SHIFT`, `CONTROL`, `ALT`, `META`), as used by double-press gestures.
    fn from_key_code(key: &str) -> Option<Self> {
        match key {
            "shift" => Some(ModifierKey::Shift),
            "control" => Some(ModifierKey::Control),
            "alt" => Some(ModifierKey::Alt),
            "meta" => Some(ModifierKey::Meta),
            "alt_graph" => Some(ModifierKey::AltGraph),
            _ => None,
        }
    }
}

/// A set of modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModifierSet(u8);

impl ModifierSet {
    /// The empty set.
    pub fn none() -> Self {
        Self(0)
    }

    /// Returns the set with `modifier` added.
    pub fn with(self, modifier: ModifierKey) -> Self {
        Self(self.0 | modifier.bit())
    }

    /// Whether `modifier` is in the set.
    pub fn has(self, modifier: ModifierKey) -> bool {
        self.0 & modifier.bit() != 0
    }

    /// Whether the set is empty.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The modifiers in IntelliJ's display order.
    pub fn iter(self) -> impl Iterator<Item = ModifierKey> {
        ModifierKey::DISPLAY_ORDER
            .into_iter()
            .filter(move |m| self.has(*m))
    }

    fn without(self, modifier: ModifierKey) -> Self {
        Self(self.0 & !modifier.bit())
    }
}

/// Why a keystroke string could not be parsed or converted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutError(String);

impl ShortcutError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShortcutError {}

/// One key press with modifiers, in IntelliJ terms.
///
/// The key is the Java virtual-key name without `VK_`, lowercased: `"a"`,
/// `"back_space"`, `"f10"`, `"open_bracket"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyStroke {
    modifiers: ModifierSet,
    key: SharedString,
}

impl KeyStroke {
    /// Creates a keystroke from modifiers and a Java virtual-key name.
    pub fn new(modifiers: ModifierSet, key: impl Into<SharedString>) -> Self {
        let key: SharedString = key.into();
        Self {
            modifiers,
            key: key.to_ascii_lowercase().into(),
        }
    }

    /// Parses Swing's `KeyStroke.getKeyStroke(String)` syntax as used by
    /// IntelliJ keymaps: `"control shift A"`, `"alt INSERT"`, `"shift BACK_SPACE"`.
    ///
    /// Tokens are space separated and case-insensitive, like IntelliJ's
    /// `KeyStrokeAdapter`. The `pressed` and `released` markers are accepted;
    /// `released` and `typed` keystrokes are rejected because GPUI bindings
    /// fire on key down only.
    pub fn parse(source: &str) -> Result<Self, ShortcutError> {
        let tokens: Vec<&str> = source.split_whitespace().collect();
        let Some((key, prefix)) = tokens.split_last() else {
            return Err(ShortcutError::new(format!("empty keystroke {source:?}")));
        };
        let mut modifiers = ModifierSet::none();
        for token in prefix {
            match token.to_ascii_lowercase().as_str() {
                "pressed" => {}
                "released" | "typed" => {
                    return Err(ShortcutError::new(format!(
                        "{token:?} keystrokes are not supported: {source:?}"
                    )));
                }
                _ => {
                    let modifier = ModifierKey::from_swing_token(token).ok_or_else(|| {
                        ShortcutError::new(format!("unknown modifier {token:?} in {source:?}"))
                    })?;
                    modifiers = modifiers.with(modifier);
                }
            }
        }
        if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ShortcutError::new(format!(
                "unknown key {key:?} in {source:?}"
            )));
        }
        Ok(Self::new(modifiers, key.to_string()))
    }

    /// The modifiers held with the key.
    pub fn modifiers(&self) -> ModifierSet {
        self.modifiers
    }

    /// The Java virtual-key name, lowercased.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Converts to GPUI keystroke syntax, for example `"ctrl-shift-a"`.
    ///
    /// GPUI's Linux backend reports Shift with a punctuation or digit key as
    /// the shifted character without the Shift modifier (Shift+7 arrives as
    /// `&`), so such keystrokes are converted with the US layout: IntelliJ's
    /// `"control shift 7"` becomes `"ctrl-&"`.
    pub fn to_gpui(&self) -> Result<String, ShortcutError> {
        if self.modifiers.has(ModifierKey::AltGraph) {
            return Err(ShortcutError::new("GPUI has no AltGr modifier"));
        }
        let mut key = gpui_key(&self.key)
            .ok_or_else(|| ShortcutError::new(format!("no GPUI key for {:?}", self.key)))?;
        let mut modifiers = self.modifiers;
        if modifiers.has(ModifierKey::Shift)
            && let Some(shifted) = us_shifted(&key)
        {
            key = shifted.to_string();
            modifiers = modifiers.without(ModifierKey::Shift);
        }
        let mut out = String::new();
        for (modifier, name) in [
            (ModifierKey::Control, "ctrl-"),
            (ModifierKey::Alt, "alt-"),
            (ModifierKey::Shift, "shift-"),
            (ModifierKey::Meta, "super-"),
        ] {
            if modifiers.has(modifier) {
                out.push_str(name);
            }
        }
        out.push_str(&key);
        Ok(out)
    }

    /// Formats the keystroke the way IntelliJ does on Linux: `"Ctrl+Shift+A"`.
    pub fn display(&self) -> String {
        let mut out = String::new();
        for modifier in self.modifiers.iter() {
            out.push_str(modifier.label());
            out.push('+');
        }
        out.push_str(&key_text(&self.key));
        out
    }
}

/// Maps a Java virtual-key name to the key name GPUI's Linux backend reports.
fn gpui_key(key: &str) -> Option<String> {
    let named = match key {
        "enter" => "enter",
        "back_space" => "backspace",
        "tab" => "tab",
        "escape" => "escape",
        "space" => "space",
        "delete" => "delete",
        "insert" => "insert",
        "home" => "home",
        "end" => "end",
        "page_up" => "pageup",
        "page_down" => "pagedown",
        "left" => "left",
        "up" => "up",
        "right" => "right",
        "down" => "down",
        "minus" => "-",
        "equals" => "=",
        "open_bracket" => "[",
        "close_bracket" => "]",
        "back_slash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "back_quote" => "`",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        // Keypad keys: GPUI strips xkb's `kp_` prefix (KP_Add -> "add").
        "multiply" => "multiply",
        "add" => "add",
        "subtract" => "subtract",
        "divide" => "divide",
        "decimal" => "decimal",
        "separator" => "separator",
        "context_menu" => "menu",
        _ => {
            if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
                return Some(key.to_string());
            }
            if let Some(n) = key.strip_prefix("numpad")
                && n.len() == 1
                && n.as_bytes()[0].is_ascii_digit()
            {
                return Some(n.to_string());
            }
            if let Some(n) = key.strip_prefix('f')
                && n.parse::<u8>().is_ok_and(|n| (1..=35).contains(&n))
            {
                return Some(key.to_string());
            }
            return None;
        }
    };
    Some(named.to_string())
}

/// The character Shift produces on a US layout for a digit or punctuation key.
fn us_shifted(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    Some(match c {
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        '`' => '~',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        _ => return None,
    })
}

/// IntelliJ's key label (`KeymapTextContext.getKeyText`, non-Mac).
fn key_text(key: &str) -> String {
    let text = match key {
        "back_quote" => "`",
        "separator" => "NumPad ,",
        "decimal" | "period" => ".",
        "slash" => "/",
        "back_slash" => "\\",
        "semicolon" => ";",
        "close_bracket" => "]",
        "open_bracket" => "[",
        "equals" => "=",
        "enter" => "Enter",
        "back_space" => "Backspace",
        "page_up" => "Page Up",
        "page_down" => "Page Down",
        "multiply" => "NumPad *",
        "add" => "NumPad +",
        "subtract" => "NumPad -",
        "divide" => "NumPad /",
        "context_menu" => "Context Menu",
        _ => {
            if let Some(n) = key.strip_prefix("numpad") {
                return format!("NumPad-{n}");
            }
            let is_function_key = key
                .strip_prefix('f')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if key.len() == 1 || is_function_key {
                // Letters, digits and F-keys: "A", "7", "F10".
                return key.to_ascii_uppercase();
            }
            // Title-case the remaining names: "caps_lock" -> "Caps Lock".
            return key
                .split('_')
                .map(|word| {
                    let mut chars = word.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_ascii_uppercase().to_string() + chars.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
    };
    text.to_string()
}

/// A keyboard shortcut: one keystroke, or two pressed in sequence.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyboardShortcut {
    first: KeyStroke,
    second: Option<KeyStroke>,
}

impl KeyboardShortcut {
    /// Creates a shortcut from its first and optional second keystroke.
    pub fn new(first: KeyStroke, second: Option<KeyStroke>) -> Self {
        Self { first, second }
    }

    /// The first keystroke.
    pub fn first(&self) -> &KeyStroke {
        &self.first
    }

    /// The second keystroke of a two-stroke shortcut.
    pub fn second(&self) -> Option<&KeyStroke> {
        self.second.as_ref()
    }

    /// Converts to GPUI keystroke syntax; two strokes are space separated
    /// (`"ctrl-multiply 1"`).
    pub fn to_gpui(&self) -> Result<String, ShortcutError> {
        let mut out = self.first.to_gpui()?;
        if let Some(second) = &self.second {
            out.push(' ');
            out.push_str(&second.to_gpui()?);
        }
        Ok(out)
    }
}

/// A mouse shortcut such as Alt+Button1 Click.
///
/// Parsed so that keymaps round-trip and menus can show it; nothing binds it
/// to GPUI yet.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MouseShortcut {
    modifiers: ModifierSet,
    button: u8,
    click_count: u8,
}

impl MouseShortcut {
    /// Parses IntelliJ's mouse shortcut syntax: `"alt shift button1 doubleClick"`.
    pub fn parse(source: &str) -> Result<Self, ShortcutError> {
        let mut modifiers = ModifierSet::none();
        let mut button = None;
        let mut click_count = 1;
        for token in source.split_whitespace() {
            let lower = token.to_ascii_lowercase();
            if lower == "doubleclick" {
                click_count = 2;
            } else if let Some(n) = lower.strip_prefix("button")
                && let Ok(n) = n.parse::<u8>()
            {
                button = Some(n);
            } else if let Some(modifier) = ModifierKey::from_swing_token(token) {
                modifiers = modifiers.with(modifier);
            } else {
                return Err(ShortcutError::new(format!(
                    "unknown mouse shortcut token {token:?} in {source:?}"
                )));
            }
        }
        let button =
            button.ok_or_else(|| ShortcutError::new(format!("no button in {source:?}")))?;
        Ok(Self {
            modifiers,
            button,
            click_count,
        })
    }

    /// The modifiers held with the click.
    pub fn modifiers(&self) -> ModifierSet {
        self.modifiers
    }

    /// The one-based mouse button number.
    pub fn button(&self) -> u8 {
        self.button
    }

    /// 1 for a click, 2 for a double click.
    pub fn click_count(&self) -> u8 {
        self.click_count
    }
}

/// A shortcut bound to an action in a keymap.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Shortcut {
    /// One or two keystrokes, bound through GPUI's keymap.
    Keyboard(KeyboardShortcut),
    /// Pressing and releasing a modifier twice, alone, in quick succession:
    /// Double Shift for Search Everywhere. IntelliJ writes this as
    /// `<keyboard-gesture-shortcut keystroke="shift SHIFT" modifier="dblClick"/>`.
    /// GPUI bindings cannot express it; see
    /// [`DoubleModifierDetector`](crate::DoubleModifierDetector).
    DoubleModifier(ModifierKey),
    /// A mouse click with modifiers.
    Mouse(MouseShortcut),
}

impl Shortcut {
    /// Parses a `<keyboard-shortcut>`'s first and optional second keystroke.
    pub fn keyboard(first: &str, second: Option<&str>) -> Result<Self, ShortcutError> {
        let first = KeyStroke::parse(first)?;
        let second = second.map(KeyStroke::parse).transpose()?;
        Ok(Shortcut::Keyboard(KeyboardShortcut::new(first, second)))
    }

    /// Parses a `<keyboard-gesture-shortcut>`. Only the `dblClick` gesture on
    /// a bare modifier (`"shift SHIFT"`, `"ctrl control"`) is supported.
    pub fn gesture(keystroke: &str, modifier: &str) -> Result<Self, ShortcutError> {
        if !modifier.eq_ignore_ascii_case("dblClick") {
            return Err(ShortcutError::new(format!(
                "unsupported keyboard gesture {modifier:?} on {keystroke:?}"
            )));
        }
        let stroke = KeyStroke::parse(keystroke)?;
        let key = ModifierKey::from_key_code(stroke.key()).ok_or_else(|| {
            ShortcutError::new(format!(
                "double-press gesture on non-modifier {keystroke:?}"
            ))
        })?;
        // Swing reports the key's own modifier as held; anything more is a
        // "required modifier" gesture (Ctrl + double Shift), which is unused.
        if !stroke.modifiers().without(key).is_empty() {
            return Err(ShortcutError::new(format!(
                "double-press gestures with extra modifiers are unsupported: {keystroke:?}"
            )));
        }
        Ok(Shortcut::DoubleModifier(key))
    }

    /// Parses a `<mouse-shortcut>`.
    pub fn mouse(keystroke: &str) -> Result<Self, ShortcutError> {
        MouseShortcut::parse(keystroke).map(Shortcut::Mouse)
    }
}

/// Formats a shortcut the way IntelliJ shows it in Linux menus and tooltips:
/// `"Ctrl+Shift+A"`, `"Ctrl+NumPad *, 1"`, `"Shift Shift"`,
/// `"Alt+Button1 Click"`.
pub fn display_shortcut(shortcut: &Shortcut) -> String {
    match shortcut {
        Shortcut::Keyboard(keyboard) => {
            let mut out = keyboard.first().display();
            if let Some(second) = keyboard.second() {
                out.push_str(", ");
                out.push_str(&second.display());
            }
            out
        }
        // `KeymapTextContext.getModifierDoubleClickText`: the key text
        // twice, "Shift Shift".
        Shortcut::DoubleModifier(key) => format!("{0} {0}", key.label()),
        Shortcut::Mouse(mouse) => {
            let mut out = String::new();
            for modifier in mouse.modifiers().iter() {
                out.push_str(modifier.label());
                out.push('+');
            }
            let click = if mouse.click_count() > 1 {
                "Double Click"
            } else {
                "Click"
            };
            out.push_str(&format!("Button{} {click}", mouse.button()));
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpui(first: &str, second: Option<&str>) -> String {
        match Shortcut::keyboard(first, second).unwrap() {
            Shortcut::Keyboard(k) => k.to_gpui().unwrap(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn converts_intellij_keystrokes_to_gpui() {
        let cases = [
            ("ctrl shift A", "ctrl-shift-a"),
            ("control shift A", "ctrl-shift-a"),
            ("alt INSERT", "alt-insert"),
            ("shift F10", "shift-f10"),
            ("ctrl BACK_SPACE", "ctrl-backspace"),
            ("ctrl OPEN_BRACKET", "ctrl-["),
            ("control CLOSE_BRACKET", "ctrl-]"),
            ("control alt L", "ctrl-alt-l"),
            ("alt ENTER", "alt-enter"),
            ("Alt Shift O", "alt-shift-o"),
            ("alt down", "alt-down"),
            ("shift PAGE_UP", "shift-pageup"),
            ("control BACK_SLASH", "ctrl-\\"),
            ("control BACK_QUOTE", "ctrl-`"),
            ("control QUOTE", "ctrl-'"),
            ("control SLASH", "ctrl-/"),
            ("control PERIOD", "ctrl-."),
            ("control COMMA", "ctrl-,"),
            ("control MINUS", "ctrl--"),
            ("control EQUALS", "ctrl-="),
            ("control ADD", "ctrl-add"),
            ("control shift SUBTRACT", "ctrl-shift-subtract"),
            ("control NUMPAD5", "ctrl-5"),
            ("ESCAPE", "escape"),
            ("meta SPACE", "super-space"),
            ("pressed control F", "ctrl-f"),
            ("CONTEXT_MENU", "menu"),
            // Shift + punctuation or digit arrives as the shifted character.
            ("shift control alt EQUALS", "ctrl-alt-+"),
            ("shift control alt MINUS", "ctrl-alt-_"),
            ("control shift 7", "ctrl-&"),
            ("ctrl shift OPEN_BRACKET", "ctrl-{"),
        ];
        for (intellij, expected) in cases {
            assert_eq!(gpui(intellij, None), expected, "converting {intellij:?}");
        }
        assert_eq!(gpui("control MULTIPLY", Some("1")), "ctrl-multiply 1");
        assert_eq!(gpui("ctrl K", Some("ctrl C")), "ctrl-k ctrl-c");
    }

    #[test]
    fn rejects_unsupported_keystrokes() {
        assert!(KeyStroke::parse("").is_err());
        assert!(KeyStroke::parse("hyper A").is_err());
        assert!(KeyStroke::parse("released A").is_err());
        assert!(KeyStroke::parse("typed a").is_err());
        let altgr = KeyStroke::parse("altGraph A").unwrap();
        assert!(altgr.to_gpui().is_err());
        let unknown = KeyStroke::parse("control KANA").unwrap();
        assert!(unknown.to_gpui().is_err());
    }

    #[test]
    fn parses_gestures() {
        assert_eq!(
            Shortcut::gesture("shift SHIFT", "dblClick"),
            Ok(Shortcut::DoubleModifier(ModifierKey::Shift))
        );
        assert_eq!(
            Shortcut::gesture("ctrl control", "dblClick"),
            Ok(Shortcut::DoubleModifier(ModifierKey::Control))
        );
        assert!(Shortcut::gesture("shift SHIFT", "hold").is_err());
        assert!(Shortcut::gesture("shift A", "dblClick").is_err());
        assert!(Shortcut::gesture("ctrl shift SHIFT", "dblClick").is_err());
    }

    #[test]
    fn displays_like_intellij_on_linux() {
        let cases = [
            (Shortcut::keyboard("control shift A", None), "Ctrl+Shift+A"),
            (
                Shortcut::keyboard("shift control alt L", None),
                "Ctrl+Alt+Shift+L",
            ),
            (Shortcut::keyboard("alt ENTER", None), "Alt+Enter"),
            (
                Shortcut::keyboard("shift BACK_SPACE", None),
                "Shift+Backspace",
            ),
            (Shortcut::keyboard("control OPEN_BRACKET", None), "Ctrl+["),
            (Shortcut::keyboard("shift F10", None), "Shift+F10"),
            (Shortcut::keyboard("alt PAGE_DOWN", None), "Alt+Page Down"),
            (
                Shortcut::keyboard("control MULTIPLY", Some("NUMPAD1")),
                "Ctrl+NumPad *, NumPad-1",
            ),
            (
                Shortcut::keyboard("control alt INSERT", None),
                "Ctrl+Alt+Insert",
            ),
            (Shortcut::gesture("shift SHIFT", "dblClick"), "Shift Shift"),
            (Shortcut::gesture("ctrl control", "dblClick"), "Ctrl Ctrl"),
            (Shortcut::mouse("alt button1"), "Alt+Button1 Click"),
            (
                Shortcut::mouse("alt button1 doubleClick"),
                "Alt+Button1 Double Click",
            ),
        ];
        for (shortcut, expected) in cases {
            assert_eq!(display_shortcut(&shortcut.unwrap()), expected);
        }
    }
}
