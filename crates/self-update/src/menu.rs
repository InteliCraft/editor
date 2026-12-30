//! The AppImage's entry in the desktop's menu of applications.
//!
//! An AppImage is one file nobody installed, so nothing lists it. It
//! writes its own desktop entry and icon under the user's data directory,
//! pointing at the file, and takes them away again when the user turns
//! "Show in the app menu" off or AppImageLauncher has listed the file
//! itself. The entry carries [`MARKER`]; an entry without it is somebody
//! else's and is never changed or removed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::files::write_if_changed;

/// The packaged desktop entry, whose fields ours repeats.
const PACKAGED: &str = include_str!("../../../packaging/linux/dev.intelicraft.Intelicraft.desktop");
const ICON: &[u8] =
    include_bytes!("../../../packaging/linux/icons/dev.intelicraft.Intelicraft.svg");

/// The line that tells our entry from one somebody else made.
const MARKER: &str = "X-Intelicraft-AppImage=true";

/// The entry's path under the data directory.
pub const DESKTOP_FILE: &str = "applications/dev.intelicraft.Intelicraft.desktop";
/// The icon's path under the data directory.
pub const ICON_FILE: &str = "icons/hicolor/scalable/apps/dev.intelicraft.Intelicraft.svg";

/// Makes the menu of applications under `data` (`~/.local/share`) list the
/// AppImage `file`, or not: with `wanted` off, or when AppImageLauncher
/// lists the file already, our entry and icon are removed. Files are only
/// written when their content changes.
pub fn sync_menu_entry(data: &Path, file: &Path, wanted: bool) -> io::Result<()> {
    let (entry, icon) = (data.join(DESKTOP_FILE), data.join(ICON_FILE));
    let current = fs::read_to_string(&entry).ok();
    let ours = current.as_deref().is_some_and(is_ours);
    if entry.exists() && !ours {
        return Ok(());
    }
    let text = match entry_text(file) {
        Some(text) if wanted && !launcher_lists(data, file) => text,
        _ => {
            if ours {
                fs::remove_file(&entry)?;
                remove_if_there(&icon)?;
            }
            return Ok(());
        }
    };
    write_if_changed(&icon, ICON)?;
    write_if_changed(&entry, text.as_bytes())?;
    Ok(())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn is_ours(entry: &str) -> bool {
    entry.lines().any(|line| line.trim_end() == MARKER)
}

/// Whether one of AppImageLauncher's entries
/// (`applications/appimagekit_*.desktop`) starts `file`.
fn launcher_lists(data: &Path, file: &Path) -> bool {
    let Some(file) = file.to_str() else {
        return false;
    };
    let Ok(entries) = fs::read_dir(data.join("applications")) else {
        return false;
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path: &PathBuf| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("appimagekit_") && name.ends_with(".desktop"))
        })
        .any(|path| {
            fs::read_to_string(path).is_ok_and(|text| {
                text.lines().any(|line| {
                    (line.starts_with("Exec=") || line.starts_with("TryExec="))
                        && line.contains(file)
                })
            })
        })
}

/// The desktop entry that starts `file`: the packaged entry with its
/// `Exec` pointing at the file, a `TryExec` so the entry hides when the
/// file is gone, and the marker. `None` for a path a desktop entry cannot
/// hold.
fn entry_text(file: &Path) -> Option<String> {
    let path = file.to_str()?;
    // The format has no escape for control characters in a command line.
    if path.is_empty() || path.contains(char::is_control) {
        return None;
    }
    let mut text = String::new();
    for line in PACKAGED.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') || line.starts_with("X-AppImage-") {
            continue;
        }
        match line.strip_prefix("Exec=") {
            Some(command) => {
                let arguments = command
                    .split_once(' ')
                    .map_or("", |(_, arguments)| arguments);
                text.push_str(&format!("Exec={} {arguments}", exec_argument(path)));
                text.truncate(text.trim_end().len());
                text.push_str(&format!("\nTryExec={}\n", string_value(path)));
            }
            None => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    text.push_str(MARKER);
    text.push('\n');
    Some(text)
}

/// `value` as a desktop entry value of type string: a backslash is
/// written twice.
fn string_value(value: &str) -> String {
    value.replace('\\', "\\\\")
}

/// `path` as one argument of an `Exec` line. The Desktop Entry
/// Specification asks for two layers: the argument is quoted, with `"`,
/// `` ` ``, `$` and `\` escaped by a backslash and `%` doubled against
/// field codes; then the string escape doubles every backslash.
fn exec_argument(path: &str) -> String {
    let mut quoted = String::from('"');
    for letter in path.chars() {
        match letter {
            '"' | '`' | '$' | '\\' => quoted.push('\\'),
            '%' => quoted.push('%'),
            _ => {}
        }
        quoted.push(letter);
    }
    quoted.push('"');
    string_value(&quoted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::APP_ID;

    const FILE: &str = "/home/me/Applications/Intelicraft.AppImage";

    fn entry(data: &Path) -> PathBuf {
        data.join(DESKTOP_FILE)
    }

    #[test]
    fn the_entry_repeats_the_packaged_one_and_starts_the_file() {
        assert_eq!(
            entry_text(Path::new(FILE)).unwrap(),
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Intelicraft\n\
             GenericName=Integrated Development Environment\n\
             Comment=An IDE in the style of IntelliJ IDEA's New UI, built in Rust\n\
             Exec=\"/home/me/Applications/Intelicraft.AppImage\" %F\n\
             TryExec=/home/me/Applications/Intelicraft.AppImage\n\
             Icon=dev.intelicraft.Intelicraft\n\
             Terminal=false\n\
             Categories=Development;IDE;TextEditor;\n\
             Keywords=IDE;editor;code;programming;rust;\n\
             MimeType=text/plain;\n\
             StartupNotify=true\n\
             StartupWMClass=dev.intelicraft.Intelicraft\n\
             X-Intelicraft-AppImage=true\n"
        );
    }

    #[test]
    fn paths_are_quoted_for_the_command_line_and_for_the_file() {
        let exec = |path: &str| {
            let text = entry_text(Path::new(path)).unwrap();
            let line = |key: &str| {
                text.lines()
                    .find_map(|line| line.strip_prefix(key))
                    .unwrap()
                    .to_owned()
            };
            (line("Exec="), line("TryExec="))
        };
        assert_eq!(
            exec("/a b/100% $x.AppImage"),
            (
                r#""/a b/100%% \\$x.AppImage" %F"#.to_owned(),
                "/a b/100% $x.AppImage".to_owned()
            )
        );
        assert_eq!(
            exec(r#"/q"uo`te/back\slash"#),
            (
                r#""/q\\"uo\\`te/back\\\\slash" %F"#.to_owned(),
                r#"/q"uo`te/back\\slash"#.to_owned()
            )
        );
        assert_eq!(exec("/ünï/côdé").0, "\"/ünï/côdé\" %F");
        // No escape exists for these in a command line.
        assert_eq!(entry_text(Path::new("/new\nline")), None);
        assert_eq!(entry_text(Path::new("/tab\there")), None);
        assert_eq!(entry_text(Path::new("")), None);
    }

    #[test]
    fn the_entry_and_icon_come_and_go_with_the_setting() {
        let data = tempfile::tempdir().unwrap();
        let (entry, icon) = (entry(data.path()), data.path().join(ICON_FILE));
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert!(fs::read_to_string(&entry).unwrap().contains(FILE));
        assert_eq!(fs::read(&icon).unwrap(), ICON);

        // Unchanged content is not written again.
        let written = fs::metadata(&entry).unwrap().modified().unwrap();
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert_eq!(fs::metadata(&entry).unwrap().modified().unwrap(), written);

        // The file moved: the entry follows.
        sync_menu_entry(data.path(), Path::new("/opt/Intelicraft.AppImage"), true).unwrap();
        let text = fs::read_to_string(&entry).unwrap();
        assert!(
            text.contains("Exec=\"/opt/Intelicraft.AppImage\" %F\n"),
            "{text}"
        );

        sync_menu_entry(data.path(), Path::new(FILE), false).unwrap();
        assert!(!entry.exists() && !icon.exists());
        // Off stays off, and a path that cannot be written removes it too.
        sync_menu_entry(data.path(), Path::new(FILE), false).unwrap();
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        sync_menu_entry(data.path(), Path::new("/new\nline"), true).unwrap();
        assert!(!entry.exists() && !icon.exists());
    }

    #[test]
    fn an_entry_without_the_marker_is_never_touched() {
        let data = tempfile::tempdir().unwrap();
        let (entry, icon) = (entry(data.path()), data.path().join(ICON_FILE));
        // A distribution package's or the user's own entry and icon.
        let theirs = "[Desktop Entry]\nName=Intelicraft\nExec=intelicraft %F\n";
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::create_dir_all(icon.parent().unwrap()).unwrap();
        fs::write(&entry, theirs).unwrap();
        fs::write(&icon, "<svg/>").unwrap();
        for wanted in [true, false] {
            sync_menu_entry(data.path(), Path::new(FILE), wanted).unwrap();
            assert_eq!(fs::read_to_string(&entry).unwrap(), theirs);
            assert_eq!(fs::read_to_string(&icon).unwrap(), "<svg/>");
        }
        // The marker inside another value is not the marker.
        let lookalike = format!("[Desktop Entry]\nComment={MARKER}\n");
        fs::write(&entry, &lookalike).unwrap();
        sync_menu_entry(data.path(), Path::new(FILE), false).unwrap();
        assert_eq!(fs::read_to_string(&entry).unwrap(), lookalike);
    }

    #[test]
    fn appimagelauncher_listing_the_file_is_enough() {
        let data = tempfile::tempdir().unwrap();
        let entry = entry(data.path());
        let applications = data.path().join("applications");
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert!(entry.exists());

        // Its entries for other files, and other tools' entries, do not count.
        let launcher = applications.join("appimagekit_0123abcd-Intelicraft.desktop");
        fs::write(
            applications.join("appimagekit_ffff-Other.desktop"),
            "[Desktop Entry]\nExec=/home/me/Applications/Other.AppImage %U\n",
        )
        .unwrap();
        fs::write(
            applications.join("other.desktop"),
            format!("[Desktop Entry]\nExec={FILE} %U\n"),
        )
        .unwrap();
        fs::write(&launcher, format!("[Desktop Entry]\nComment={FILE}\n")).unwrap();
        assert!(!launcher_lists(data.path(), Path::new(FILE)));
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert!(entry.exists());

        fs::write(
            &launcher,
            format!("[Desktop Entry]\nName=Intelicraft\nExec={FILE} %F\nTryExec={FILE}\n"),
        )
        .unwrap();
        assert!(launcher_lists(data.path(), Path::new(FILE)));
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert!(!entry.exists() && !data.path().join(ICON_FILE).exists());

        // It forgot the file again: ours comes back.
        fs::remove_file(&launcher).unwrap();
        sync_menu_entry(data.path(), Path::new(FILE), true).unwrap();
        assert!(entry.exists());
    }

    #[test]
    fn the_app_id_names_the_files() {
        assert!(DESKTOP_FILE.ends_with(&format!("{APP_ID}.desktop")));
        assert!(ICON_FILE.ends_with(&format!("{APP_ID}.svg")));
    }
}
