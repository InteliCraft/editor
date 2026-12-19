//! Which bundled keymap is the default, as IntelliJ decides it
//! (`DefaultKeymap.defaultKeymapName` in
//! `platform/platform-impl/src/com/intellij/openapi/keymap/impl/DefaultKeymap.kt`),
//! and the application's [`KeymapManager`]: the user's keymaps from the
//! configuration directory and the keymaps and default shortcuts of the
//! enabled plugins.

use std::path::Path;

use actions::{DefaultShortcuts, DesktopShortcuts, Keymap, KeymapManager, install_active_keymap};
use gpui_kit::{App, AppContext as _, Entity};
use plugin_host::{PluginEvent, PluginInfo, PluginManager};

use crate::storage::Storage;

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

/// Installs the [`KeymapManager`]: the bundled keymaps, the user's own from
/// `<storage>/keymaps/*.xml` and their choice from `<storage>/keymap.xml`,
/// and binds the keymap in effect in place of the foundation's.
///
/// With the user's storage it also reads which keystrokes the desktop
/// grabs, for the Keyboard Shortcut dialog's warning.
pub(crate) fn install_manager(storage: &Storage, cx: &mut App) {
    let mut manager = match KeymapManager::new(default_keymap_name()) {
        Ok(manager) => manager,
        Err(error) => {
            log::warn!("no keymap manager: {error:#}");
            return;
        }
    };
    if let Some(dir) = storage.dir() {
        for problem in manager.load_config(dir) {
            log::warn!("keymaps: {problem}");
        }
    }
    cx.set_global(manager);
    install_active_keymap(cx);

    if matches!(storage, Storage::User)
        && let Some(desktop) = DesktopEnvironment::current().desktop()
    {
        // GNOME's bindings come from `gsettings`, a process: off the main
        // thread.
        let detect = cx.background_spawn(async move { DesktopShortcuts::detect(desktop) });
        cx.spawn(async move |cx| {
            if let Some(shortcuts) = detect.await {
                cx.update(|cx| cx.set_global(shortcuts));
            }
        })
        .detach();
    }
}

/// Keeps the [`KeymapManager`] in step with the plugins: an enabled
/// plugin's `[[keymaps]]` are selectable and its `[[actions]]` shortcuts
/// bind once the action is registered; both go away with the plugin.
pub(crate) fn watch_plugins(manager: &Entity<PluginManager>, cx: &mut App) {
    cx.subscribe(manager, |manager, event: &PluginEvent, cx| match event {
        PluginEvent::PluginsChanged | PluginEvent::StatusChanged { .. } => {
            sync_plugins(&manager, cx)
        }
        PluginEvent::ActionRegistered { action_id, .. }
        | PluginEvent::ActionUnregistered { action_id, .. }
            if KeymapManager::try_global(cx)
                .is_some_and(|keymaps| keymaps.has_plugin_defaults(action_id)) =>
        {
            install_active_keymap(cx);
        }
        _ => {}
    })
    .detach();
}

/// Adds the keymap contributions of the plugins enabled since the last
/// call and removes those of the plugins no longer enabled.
fn sync_plugins(manager: &Entity<PluginManager>, cx: &mut App) {
    if !cx.has_global::<KeymapManager>() {
        return;
    }
    let mut added = Vec::new();
    let mut removed = Vec::new();
    {
        let keymaps = cx.global::<KeymapManager>();
        for plugin in manager.read(cx).plugins() {
            let known = keymaps.has_plugin(plugin.id());
            if plugin.is_enabled() && !known {
                let (plugin_keymaps, defaults) = read_contributions(plugin);
                if !plugin_keymaps.is_empty() || !defaults.is_empty() {
                    added.push((plugin.id().to_owned(), plugin_keymaps, defaults));
                }
            } else if !plugin.is_enabled() && known {
                removed.push(plugin.id().to_owned());
            }
        }
    }
    if added.is_empty() && removed.is_empty() {
        return;
    }
    let keymaps = cx.global_mut::<KeymapManager>();
    for plugin_id in removed {
        keymaps.remove_plugin(&plugin_id);
    }
    for (plugin_id, plugin_keymaps, defaults) in added {
        for problem in keymaps.add_plugin(plugin_id, plugin_keymaps, defaults) {
            log::warn!("keymaps: {problem}");
        }
    }
    // A removed keymap that was in effect falls back to the default one.
    install_active_keymap(cx);
}

/// Reads a plugin's `[[keymaps]]` files and `[[actions]]` shortcuts; what
/// cannot be read is logged and skipped.
fn read_contributions(plugin: &PluginInfo) -> (Vec<Keymap>, Vec<DefaultShortcuts>) {
    let contributions = plugin.manifest().contributions();
    let keymaps = contributions
        .keymaps()
        .iter()
        .filter_map(|path| match read_keymap(&plugin.dir().join(path)) {
            Ok(keymap) => Some(keymap),
            Err(error) => {
                log::warn!("plugin {}: {}: {error:#}", plugin.id(), path.display());
                None
            }
        })
        .collect();
    let defaults = contributions
        .actions()
        .iter()
        .filter_map(|action| {
            let per_keymap = action
                .keymaps()
                .iter()
                .map(|(keymap, shortcut)| (keymap.as_str(), shortcut.as_str()));
            match DefaultShortcuts::parse(action.id(), action.shortcut(), per_keymap) {
                Ok(defaults) => Some(defaults),
                Err(error) => {
                    log::warn!(
                        "plugin {}: shortcut of {}: {error}",
                        plugin.id(),
                        action.id()
                    );
                    None
                }
            }
        })
        .collect();
    (keymaps, defaults)
}

fn read_keymap(path: &Path) -> anyhow::Result<Keymap> {
    Keymap::parse(&std::fs::read_to_string(path)?)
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
