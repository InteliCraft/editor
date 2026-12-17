//! Which bundled keymap is the default, as IntelliJ decides it
//! (`DefaultKeymap.defaultKeymapName` in
//! `platform/platform-impl/src/com/intellij/openapi/keymap/impl/DefaultKeymap.kt`).

/// `KeymapManager.DEFAULT_IDEA_KEYMAP`: the Windows keymap, and the parent
/// of every other one.
const DEFAULT_KEYMAP: &str = "$default";
/// `KeymapManager.GNOME_KEYMAP`.
const GNOME_KEYMAP: &str = "Default for GNOME";
/// `KeymapManager.KDE_KEYMAP`.
const KDE_KEYMAP: &str = "Default for KDE";

/// The `XDG_CURRENT_DESKTOP` substrings `UnixDesktopEnv` knows
/// (`platform/util/ui/src/com/intellij/util/ui/UnixDesktopEnv.java`). The
/// longest match wins, so "Budgie:GNOME" is Budgie, not GNOME.
const KNOWN_DESKTOPS: [&str; 14] = [
    "Budgie:GNOME",
    "X-Cinnamon",
    "Deepin",
    "GNOME",
    "Hyprland",
    "KDE",
    "LXDE",
    "LXQt",
    "MATE",
    "Pantheon",
    "Unity",
    "XFCE",
    "i3",
    "sway",
];

/// The desktop variables `UnixDesktopEnv.getDesktop` reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DesktopEnvironment {
    /// `XDG_CURRENT_DESKTOP`.
    pub(crate) xdg_current_desktop: Option<String>,
    /// `GDMSESSION`.
    pub(crate) gdm_session: Option<String>,
    /// Whether `KDE_FULL_SESSION` is set.
    pub(crate) kde_full_session: bool,
}

impl DesktopEnvironment {
    /// The variables of this process.
    pub(crate) fn current() -> Self {
        Self {
            xdg_current_desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            gdm_session: std::env::var("GDMSESSION").ok(),
            kde_full_session: std::env::var_os("KDE_FULL_SESSION").is_some(),
        }
    }

    /// The known desktop this is, by its `XDG_CURRENT_DESKTOP` substring.
    fn desktop(&self) -> Option<&'static str> {
        let mut known = KNOWN_DESKTOPS;
        known.sort_by_key(|name| std::cmp::Reverse(name.len()));
        let by_xdg = self
            .xdg_current_desktop
            .as_deref()
            .and_then(|desktop| known.into_iter().find(|name| desktop.contains(name)));
        by_xdg.or_else(|| {
            if self
                .gdm_session
                .as_deref()
                .is_some_and(|session| session.contains("gnome"))
            {
                Some("GNOME")
            } else if self.kde_full_session {
                Some("KDE")
            } else {
                None
            }
        })
    }

    /// The default keymap on Linux and other Unix desktops: the GNOME or KDE
    /// keymap there, else `KeymapManager.X_WINDOW_KEYMAP`.
    pub(crate) fn unix_keymap(&self) -> &'static str {
        match self.desktop() {
            Some("GNOME") => GNOME_KEYMAP,
            Some("KDE") => KDE_KEYMAP,
            _ => actions::LINUX_DEFAULT_KEYMAP,
        }
    }
}

/// The name of the bundled keymap IntelliJ would select on this machine.
///
/// macOS has a keymap of its own upstream that is not bundled here; it and
/// Windows get `$default`.
pub fn default_keymap_name() -> &'static str {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        DEFAULT_KEYMAP
    } else {
        DesktopEnvironment::current().unix_keymap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xdg(desktop: &str) -> DesktopEnvironment {
        DesktopEnvironment {
            xdg_current_desktop: Some(desktop.to_owned()),
            ..DesktopEnvironment::default()
        }
    }

    #[test]
    fn desktop_picks_the_keymap() {
        assert_eq!(xdg("KDE").unix_keymap(), "Default for KDE");
        assert_eq!(xdg("GNOME").unix_keymap(), "Default for GNOME");
        assert_eq!(xdg("ubuntu:GNOME").unix_keymap(), "Default for GNOME");
        assert_eq!(xdg("XFCE").unix_keymap(), "Default for XWin");
        assert_eq!(xdg("sway").unix_keymap(), "Default for XWin");
        assert_eq!(
            DesktopEnvironment::default().unix_keymap(),
            "Default for XWin"
        );
    }

    #[test]
    fn budgie_is_not_gnome() {
        assert_eq!(xdg("Budgie:GNOME").unix_keymap(), "Default for XWin");
    }

    #[test]
    fn session_variables_stand_in_for_a_missing_desktop_name() {
        let gnome = DesktopEnvironment {
            gdm_session: Some("gnome-xorg".to_owned()),
            ..DesktopEnvironment::default()
        };
        assert_eq!(gnome.unix_keymap(), "Default for GNOME");
        let kde = DesktopEnvironment {
            kde_full_session: true,
            ..DesktopEnvironment::default()
        };
        assert_eq!(kde.unix_keymap(), "Default for KDE");
        // An unknown desktop name does not stop the session variables.
        let unknown = DesktopEnvironment {
            xdg_current_desktop: Some("niri".to_owned()),
            kde_full_session: true,
            ..DesktopEnvironment::default()
        };
        assert_eq!(unknown.unix_keymap(), "Default for KDE");
    }

    #[test]
    fn every_default_is_bundled() {
        let library = actions::KeymapLibrary::bundled().unwrap();
        for name in [
            DEFAULT_KEYMAP,
            GNOME_KEYMAP,
            KDE_KEYMAP,
            actions::LINUX_DEFAULT_KEYMAP,
        ] {
            assert!(library.resolve(name).is_ok(), "{name}");
        }
    }
}
