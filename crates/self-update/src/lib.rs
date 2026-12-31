//! What an Intelicraft AppImage does for itself. A native build or a
//! Flatpak leaves all of it to whoever installed it: everything here acts
//! only on the file [`appimage`] returns.
//!
//! - [`settle`]: a downloaded AppImage copies itself to
//!   `~/Applications/Intelicraft.AppImage` and goes on from there.
//! - [`sync_menu_entry`]: its entry in the desktop's menu of applications.
//! - [`Updater`]: looks for a newer release, downloads and tries it, and
//!   puts it in place when the application exits; [`Release`] is the signed
//!   `latest.json` it reads.
//!
//! Nothing here knows about the UI. The application runs the blocking
//! calls on a background thread and listens with [`Updater::on_change`].

mod files;
mod http;
mod menu;
mod release;
mod settle;
mod updater;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use menu::{DESKTOP_FILE, ICON_FILE, sync_menu_entry};
pub use release::{Asset, RELEASES, Release, ReleaseError, is_update};
pub use settle::{NO_SETTLE, settle};
pub use updater::{Config, MANIFEST_URL, NO_UPDATES, UPDATES, UpdateState, Updater};

/// The version Intelicraft says it is: the release's, such as `0.1.0-rc.1`,
/// when the release workflow sets `INTELICRAFT_VERSION`, else the crate's.
/// The updater compares releases with it, and a new AppImage's `--version`
/// must print it.
pub const VERSION: &str = match option_env!("INTELICRAFT_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The application id: the desktop file's and the icon's name.
pub const APP_ID: &str = "dev.intelicraft.Intelicraft";

/// Set for an AppImage we start ourselves, so AppImageLauncher does not ask
/// whether to integrate it.
pub(crate) const NO_LAUNCHER: (&str, &str) = ("APPIMAGELAUNCHER_DISABLE", "1");

/// The AppImage file this process runs from, if it does.
///
/// The AppImage runtime sets `APPIMAGE` to the file and `APPDIR` to where
/// it is mounted. Both are inherited by everything started from the IDE's
/// terminal, so a build that is not itself under `APPDIR` is not the
/// AppImage.
pub fn appimage() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    detect(
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
        &exe,
    )
}

fn detect(appimage: Option<&OsStr>, appdir: Option<&OsStr>, exe: &Path) -> Option<PathBuf> {
    let file = Path::new(appimage?);
    let mounted = Path::new(appdir?);
    let inside = mounted.is_absolute() && exe.starts_with(mounted);
    (inside && file.is_absolute() && file.is_file()).then(|| file.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_binary_inside_the_mounted_appimage_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Intelicraft.AppImage");
        std::fs::write(&file, "").unwrap();
        let mounted = OsStr::new("/tmp/.mount_IntelixyZ");
        let inside = Path::new("/tmp/.mount_IntelixyZ/usr/bin/intelicraft");
        assert_eq!(
            detect(Some(file.as_os_str()), Some(mounted), inside),
            Some(file.clone())
        );
        // A development build started from the AppImage's terminal.
        let other = Path::new("/work/target/debug/intelicraft");
        assert_eq!(detect(Some(file.as_os_str()), Some(mounted), other), None);
        assert_eq!(detect(None, Some(mounted), inside), None);
        assert_eq!(detect(Some(file.as_os_str()), None, inside), None);
        let gone = dir.path().join("gone.AppImage");
        assert_eq!(detect(Some(gone.as_os_str()), Some(mounted), inside), None);
    }
}
