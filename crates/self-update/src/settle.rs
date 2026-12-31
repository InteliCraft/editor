//! A downloaded AppImage moves itself to where applications belong.
//!
//! Started from `~/Downloads`, the AppImage copies itself to
//! `~/Applications/Intelicraft.AppImage` and continues as that copy, so the
//! menu entry and the updater have one stable file to point at and to
//! replace. An AppImage anywhere under `~/Applications` (AppImageLauncher
//! puts them there under a name of its own) stays where it is.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, Result};

use crate::files::{copy_executable, same_content, version_of};
use crate::release::is_newer;
use crate::{NO_LAUNCHER, appimage};

/// Set to keep the AppImage running from wherever it was started.
pub const NO_SETTLE: &str = "INTELICRAFT_NO_SETTLE";

/// The settled copy's file name.
const SETTLED_NAME: &str = "Intelicraft.AppImage";

/// How long the copy in `~/Applications` gets to say its version.
const VERSION_LIMIT: Duration = Duration::from_secs(10);

/// Moves a freshly downloaded AppImage of `version` into `~/Applications`
/// and replaces this process with the copy, given `args`. Returns when
/// there is nothing to do, or with why it could not be done; the caller
/// then keeps running from where it is.
pub fn settle(version: &str, args: impl IntoIterator<Item = OsString>) -> Result<()> {
    if std::env::var_os(NO_SETTLE).is_some() {
        return Ok(());
    }
    let Some(file) = appimage() else {
        return Ok(());
    };
    let home = dirs::home_dir().context("there is no home directory")?;
    let Some(place) = place(&file, &home.join("Applications"), version)
        .with_context(|| format!("moving {} into ~/Applications", file.display()))?
    else {
        return Ok(());
    };
    crate::files::close_inherited_on_exec();
    // Only returns when it fails.
    let error = Command::new(&place)
        .args(args)
        .env(NO_LAUNCHER.0, NO_LAUNCHER.1)
        .exec();
    Err(error).with_context(|| format!("starting {}", place.display()))
}

/// Where to go on from: `apps/Intelicraft.AppImage`, holding a copy of
/// `file` (which is `version`) or something newer. `None` when `file` is
/// under `apps` already, under any name.
fn place(file: &Path, apps: &Path, version: &str) -> io::Result<Option<PathBuf>> {
    fs::create_dir_all(apps)?;
    if fs::canonicalize(file)?.starts_with(fs::canonicalize(apps)?) {
        return Ok(None);
    }
    let place = apps.join(SETTLED_NAME);
    // An old download must not undo the updates the copy has had since. A
    // copy that is older, another build, or does not start is replaced.
    let keep = place.exists()
        && (same_content(file, &place)?
            || version_of(&place, VERSION_LIMIT).is_ok_and(|there| is_newer(&there, version)));
    if !keep {
        copy_executable(file, &place)?;
    }
    Ok(Some(place))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::files::testing::{says, script};

    #[test]
    fn a_download_moves_in_but_replaces_nothing_newer() {
        let home = tempfile::tempdir().unwrap();
        let (file, apps) = (
            home.path()
                .join("Downloads/Intelicraft-1.0.0-x86_64.AppImage"),
            home.path().join("Applications"),
        );
        let there = apps.join("Intelicraft.AppImage");
        let content = || fs::read_to_string(&there).unwrap();

        // New: the folder is made and the copy is executable.
        script(&file, &says("1.0.0"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(place(&file, &apps, "1.0.0").unwrap(), Some(there.clone()));
        assert_eq!(content(), says("1.0.0"));
        assert_eq!(
            fs::metadata(&there).unwrap().permissions().mode() & 0o777,
            0o755
        );

        // Identical: not written again.
        let before = fs::metadata(&there).unwrap().modified().unwrap();
        assert_eq!(place(&file, &apps, "1.0.0").unwrap(), Some(there.clone()));
        assert_eq!(fs::metadata(&there).unwrap().modified().unwrap(), before);

        // The copy has been updated since: it stays, and is what runs.
        script(&there, &says("1.1.0"));
        assert_eq!(place(&file, &apps, "1.0.0").unwrap(), Some(there.clone()));
        assert_eq!(content(), says("1.1.0"));

        // A newer download replaces an older copy.
        script(&file, &says("1.2.0"));
        assert_eq!(place(&file, &apps, "1.2.0").unwrap(), Some(there.clone()));
        assert_eq!(content(), says("1.2.0"));

        // Another build of the same version, or a copy that does not start.
        for other in [
            "#!/bin/sh\n# rebuilt\necho intelicraft 1.2.0\n",
            "#!/bin/sh\nexit 1\n",
            "not a program",
        ] {
            script(&there, other);
            place(&file, &apps, "1.2.0").unwrap();
            assert_eq!(content(), says("1.2.0"), "{other:?}");
        }
        assert_eq!(fs::read_dir(&apps).unwrap().count(), 1, "no leftovers");
    }

    #[test]
    fn an_appimage_under_applications_stays_under_any_name() {
        let home = tempfile::tempdir().unwrap();
        let apps = home.path().join("Applications");
        let launcher = apps.join("Intelicraft-1.0.0-x86_64_0123abcd.AppImage");
        script(&launcher, &says("1.0.0"));
        assert_eq!(place(&launcher, &apps, "1.0.0").unwrap(), None);
        let nested = apps.join("ide/Intelicraft.AppImage");
        script(&nested, &says("1.0.0"));
        assert_eq!(place(&nested, &apps, "1.0.0").unwrap(), None);
        // Reached through a link from elsewhere, it is still there.
        let link = home.path().join("link.AppImage");
        std::os::unix::fs::symlink(&launcher, &link).unwrap();
        assert_eq!(place(&link, &apps, "1.0.0").unwrap(), None);
        assert!(!apps.join("Intelicraft.AppImage").exists());

        assert!(place(&home.path().join("gone"), &apps, "1.0.0").is_err());
    }
}
