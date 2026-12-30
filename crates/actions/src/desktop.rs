//! [`DesktopShortcuts`]: the keystrokes the Linux desktop grabs before the
//! application sees them, so a shortcut on one of them would never fire.
//!
//! IntelliJ reads the macOS system shortcuts (`SystemShortcuts`) and lists a
//! taken one among the conflicts of the Keyboard Shortcut dialog. Intelicraft
//! does the same with KDE's `kglobalshortcutsrc` and GNOME's `gsettings`
//! keybindings, and falls back to the defaults of those desktops when they
//! cannot be read.

use gpui_kit::{Global, SharedString};

use crate::{KeyStroke, ModifierKey, ModifierSet};

/// The global shortcuts of the desktop: keystroke and the desktop action
/// that owns it. A GPUI global, set by the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopShortcuts {
    desktop: SharedString,
    shortcuts: Vec<(KeyStroke, SharedString)>,
}

impl Global for DesktopShortcuts {}

impl DesktopShortcuts {
    /// The shortcuts of the desktop called `desktop` ("KDE", "GNOME").
    pub fn new(
        desktop: impl Into<SharedString>,
        shortcuts: impl IntoIterator<Item = (KeyStroke, SharedString)>,
    ) -> Self {
        Self {
            desktop: desktop.into(),
            shortcuts: shortcuts.into_iter().collect(),
        }
    }

    /// The desktop's name, for the "KDE shortcuts" group of the conflicts.
    pub fn desktop(&self) -> &SharedString {
        &self.desktop
    }

    /// Every grabbed keystroke and its desktop action.
    pub fn shortcuts(&self) -> &[(KeyStroke, SharedString)] {
        &self.shortcuts
    }

    /// The desktop action that grabs `stroke`.
    pub fn action_for(&self, stroke: &KeyStroke) -> Option<&SharedString> {
        self.shortcuts
            .iter()
            .find(|(own, _)| own == stroke)
            .map(|(_, action)| action)
    }

    /// Reads the shortcuts of `desktop` ("KDE" or "GNOME", as
    /// `XDG_CURRENT_DESKTOP` names them): `~/.config/kglobalshortcutsrc` on
    /// KDE, `gsettings list-recursively` on GNOME, else that desktop's
    /// defaults. `None` on other desktops.
    ///
    /// This reads a file or runs a process: call it off the UI thread.
    pub fn detect(desktop: &str) -> Option<Self> {
        let shortcuts = match desktop {
            "KDE" => {
                let read = dirs_config()
                    .map(|dir| dir.join("kglobalshortcutsrc"))
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|text| parse_kglobalshortcutsrc(&text))
                    .filter(|shortcuts| !shortcuts.is_empty());
                read.unwrap_or_else(kde_defaults)
            }
            "GNOME" => {
                let read = GNOME_SCHEMAS
                    .iter()
                    .filter_map(|schema| {
                        // The host's settings, also from inside a Flatpak.
                        process::Spec::new("gsettings")
                            .args(["list-recursively", schema])
                            .std_command()
                            .output()
                            .ok()
                            .filter(|output| output.status.success())
                            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                    })
                    .flat_map(|text| parse_gsettings(&text))
                    .collect::<Vec<_>>();
                if read.is_empty() {
                    gnome_defaults()
                } else {
                    read
                }
            }
            _ => return None,
        };
        Some(Self::new(desktop.to_owned(), shortcuts))
    }
}

/// The GNOME schemas whose keys are keybindings.
const GNOME_SCHEMAS: [&str; 4] = [
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.shell.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
];

fn dirs_config() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".config"))
        })
}

fn stroke(modifiers: &[ModifierKey], key: &str) -> KeyStroke {
    let set = modifiers
        .iter()
        .fold(ModifierSet::none(), |set, modifier| set.with(*modifier));
    KeyStroke::new(set, key.to_owned())
}

/// KDE Plasma's default global shortcuts that clash with IntelliJ's
/// keymaps, for when `kglobalshortcutsrc` cannot be read.
pub fn kde_defaults() -> Vec<(KeyStroke, SharedString)> {
    use ModifierKey::{Alt, Control};
    let mut out: Vec<(KeyStroke, SharedString)> = vec![
        (stroke(&[Control, Alt], "l"), "Lock Session".into()),
        (stroke(&[Control, Alt], "delete"), "Log Out".into()),
        (stroke(&[Alt], "f2"), "KRunner".into()),
        (stroke(&[Alt], "space"), "KRunner".into()),
        (stroke(&[Alt], "f3"), "Window Menu".into()),
        (stroke(&[Alt], "f4"), "Close Window".into()),
        (stroke(&[Alt], "f7"), "Move Window".into()),
        (stroke(&[Alt], "f8"), "Resize Window".into()),
        (stroke(&[Control], "f8"), "Show Desktop Grid".into()),
        (stroke(&[Control], "f9"), "Present Windows".into()),
        (
            stroke(&[Control], "f10"),
            "Present Windows (All Desktops)".into(),
        ),
        (stroke(&[Control], "f12"), "Peek at Desktop".into()),
        (stroke(&[Control], "escape"), "System Monitor".into()),
    ];
    for n in 1..=4 {
        out.push((
            stroke(&[Control], &format!("f{n}")),
            format!("Switch to Desktop {n}").into(),
        ));
    }
    out.extend(virtual_terminals());
    out
}

/// GNOME's default global shortcuts that clash with IntelliJ's keymaps, for
/// when `gsettings` cannot be run.
pub fn gnome_defaults() -> Vec<(KeyStroke, SharedString)> {
    use ModifierKey::{Alt, Control, Meta, Shift};
    let mut out: Vec<(KeyStroke, SharedString)> = vec![
        (stroke(&[Control, Alt], "delete"), "Log Out".into()),
        (stroke(&[Meta], "l"), "Lock Screen".into()),
        (stroke(&[Alt], "f1"), "Show the Activities Overview".into()),
        (stroke(&[Alt], "f2"), "Show the Run Command Prompt".into()),
        (stroke(&[Alt], "f4"), "Close Window".into()),
        (stroke(&[Alt], "f7"), "Move Window".into()),
        (stroke(&[Alt], "f8"), "Resize Window".into()),
        (stroke(&[Alt], "f10"), "Toggle Maximization State".into()),
        (stroke(&[Alt], "space"), "Activate the Window Menu".into()),
        (
            stroke(&[Control, Alt], "up"),
            "Switch to Workspace Above".into(),
        ),
        (
            stroke(&[Control, Alt], "down"),
            "Switch to Workspace Below".into(),
        ),
        (
            stroke(&[Control, Alt], "left"),
            "Switch to Workspace Left".into(),
        ),
        (
            stroke(&[Control, Alt], "right"),
            "Switch to Workspace Right".into(),
        ),
        (
            stroke(&[Shift, Control, Alt], "left"),
            "Move Window One Workspace Left".into(),
        ),
        (
            stroke(&[Shift, Control, Alt], "right"),
            "Move Window One Workspace Right".into(),
        ),
    ];
    out.extend(virtual_terminals());
    out
}

/// Ctrl+Alt+F1…F12: the kernel's virtual terminals, on every desktop.
fn virtual_terminals() -> Vec<(KeyStroke, SharedString)> {
    (1..=12)
        .map(|n| {
            (
                stroke(&[ModifierKey::Control, ModifierKey::Alt], &format!("f{n}")),
                SharedString::from(format!("Switch to Virtual Terminal {n}")),
            )
        })
        .collect()
}

/// Parses KDE's `kglobalshortcutsrc`: `action=active,default,friendly name`
/// lines under a `[component]` header, where `active` lists the keystrokes
/// separated by tabs in Qt's syntax (`Ctrl+Alt+L`), or `none`.
pub fn parse_kglobalshortcutsrc(text: &str) -> Vec<(KeyStroke, SharedString)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') || line.starts_with('#') {
            continue;
        }
        let Some((action, value)) = line.split_once('=') else {
            continue;
        };
        if action.starts_with('_') {
            continue;
        }
        let mut fields = value.splitn(3, ',');
        let active = fields.next().unwrap_or_default();
        let _default = fields.next();
        let friendly = fields
            .next()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(action);
        for keys in active.split('\t') {
            if let Some(stroke) = parse_qt_keystroke(keys.trim()) {
                out.push((stroke, SharedString::from(friendly.to_owned())));
            }
        }
    }
    out
}

/// A Qt key sequence (`Meta+Shift+Print`, `Ctrl+F8`), when its key has a
/// Java virtual-key name.
fn parse_qt_keystroke(text: &str) -> Option<KeyStroke> {
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return None;
    }
    // "Ctrl++" ends in the plus key.
    let (modifiers, key) = match text.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let mut set = ModifierSet::none();
    for modifier in modifiers.split('+').filter(|m| !m.is_empty()) {
        set = set.with(match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ModifierKey::Control,
            "alt" => ModifierKey::Alt,
            "shift" => ModifierKey::Shift,
            "meta" | "super" => ModifierKey::Meta,
            _ => return None,
        });
    }
    let key = match key.to_ascii_lowercase().as_str() {
        "del" | "delete" => "delete".to_owned(),
        "ins" | "insert" => "insert".to_owned(),
        "esc" | "escape" => "escape".to_owned(),
        "return" | "enter" => "enter".to_owned(),
        "backspace" => "back_space".to_owned(),
        "pgup" | "page up" => "page_up".to_owned(),
        "pgdown" | "page down" => "page_down".to_owned(),
        "print" => "printscreen".to_owned(),
        "tab" | "space" | "home" | "end" | "left" | "right" | "up" | "down" => {
            key.to_ascii_lowercase()
        }
        other => java_key_of_text(other)?,
    };
    Some(KeyStroke::new(set, key))
}

/// Parses `gsettings list-recursively` lines:
/// `org.gnome.desktop.wm.keybindings close ['<Alt>F4']`.
pub fn parse_gsettings(text: &str) -> Vec<(KeyStroke, SharedString)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(_schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let name = title_case(&key.replace(['-', '_'], " "));
        let values = value.trim().trim_start_matches("@as ");
        if !values.starts_with('[') && !values.starts_with('\'') {
            continue;
        }
        for accelerator in values
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|v| v.trim().trim_matches('\''))
        {
            if let Some(stroke) = parse_gtk_accelerator(accelerator) {
                out.push((stroke, SharedString::from(name.clone())));
            }
        }
    }
    out
}

/// A GTK accelerator (`<Primary><Alt>Delete`, `<Super>l`).
fn parse_gtk_accelerator(text: &str) -> Option<KeyStroke> {
    let mut rest = text;
    let mut set = ModifierSet::none();
    while let Some(stripped) = rest.strip_prefix('<') {
        let (modifier, after) = stripped.split_once('>')?;
        set = set.with(match modifier.to_ascii_lowercase().as_str() {
            "primary" | "control" | "ctrl" | "ctl" => ModifierKey::Control,
            "alt" | "mod1" => ModifierKey::Alt,
            "shift" => ModifierKey::Shift,
            "super" | "meta" | "mod4" => ModifierKey::Meta,
            _ => return None,
        });
        rest = after;
    }
    if rest.is_empty() {
        return None;
    }
    let key = match rest.to_ascii_lowercase().as_str() {
        "page_up" | "prior" => "page_up".to_owned(),
        "page_down" | "next" => "page_down".to_owned(),
        "backspace" => "back_space".to_owned(),
        "return" => "enter".to_owned(),
        "print" => "printscreen".to_owned(),
        "delete" | "insert" | "escape" | "tab" | "space" | "home" | "end" | "left" | "right"
        | "up" | "down" => rest.to_ascii_lowercase(),
        other => java_key_of_text(other)?,
    };
    Some(KeyStroke::new(set, key))
}

/// A letter, digit or function key as its Java virtual-key name.
fn java_key_of_text(text: &str) -> Option<String> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase().to_string()),
        _ => {
            let n = text.strip_prefix('f')?.parse::<u8>().ok()?;
            (1..=24).contains(&n).then(|| format!("f{n}"))
        }
    }
}

fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for c in text.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = c == ' ';
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kde_global_shortcuts() {
        let text = "[kwin]\n_k_friendly_name=KWin\nWindow Close=Alt+F4,Alt+F4,Close Window\n\
                    Overview=Meta+W\tCtrl+F8,Meta+W,Toggle Overview\nKill Window=none,Meta+Ctrl+Esc,Kill Window\n\
                    [ksmserver]\nLock Session=Meta+L\tScreensaver\tCtrl+Alt+L,Meta+L,Lock Session\n";
        let parsed = parse_kglobalshortcutsrc(text);
        let find = |s: &str| {
            let stroke = KeyStroke::parse(s).unwrap();
            parsed
                .iter()
                .find(|(own, _)| *own == stroke)
                .map(|(_, name)| name.to_string())
        };
        assert_eq!(find("alt F4").as_deref(), Some("Close Window"));
        assert_eq!(find("ctrl F8").as_deref(), Some("Toggle Overview"));
        assert_eq!(find("ctrl alt L").as_deref(), Some("Lock Session"));
        assert_eq!(find("meta L").as_deref(), Some("Lock Session"));
        assert_eq!(find("meta ctrl ESCAPE"), None);
    }

    #[test]
    fn reads_gnome_keybindings() {
        let text = "org.gnome.desktop.wm.keybindings close ['<Alt>F4']\n\
                    org.gnome.desktop.wm.keybindings begin-move ['<Alt>F7']\n\
                    org.gnome.desktop.wm.keybindings switch-to-workspace-left ['<Super>Page_Up', '<Primary><Alt>Left']\n\
                    org.gnome.desktop.wm.keybindings minimize @as []\n";
        let parsed = parse_gsettings(text);
        let names: Vec<_> = parsed
            .iter()
            .map(|(s, n)| (s.to_swing(), n.to_string()))
            .collect();
        assert!(
            names.contains(&("alt F7".into(), "Begin Move".into())),
            "{names:?}"
        );
        assert!(names.contains(&("ctrl alt LEFT".into(), "Switch To Workspace Left".into())));
        assert!(names.contains(&("meta PAGE_UP".into(), "Switch To Workspace Left".into())));
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn defaults_cover_the_known_clashes() {
        let kde = DesktopShortcuts::new("KDE", kde_defaults());
        for taken in [
            "ctrl alt L",
            "ctrl alt F1",
            "ctrl alt F12",
            "alt F7",
            "ctrl F8",
        ] {
            assert!(
                kde.action_for(&KeyStroke::parse(taken).unwrap()).is_some(),
                "{taken}"
            );
        }
        let gnome = DesktopShortcuts::new("GNOME", gnome_defaults());
        assert!(
            gnome
                .action_for(&KeyStroke::parse("alt F7").unwrap())
                .is_some()
        );
        assert!(
            gnome
                .action_for(&KeyStroke::parse("ctrl alt L").unwrap())
                .is_none()
        );
    }
}
