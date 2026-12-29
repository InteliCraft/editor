//! Previous versions of saved files. History is kept outside the project,
//! independent of Git. Restoring is an editor edit, never a direct disk write.
use super::FileEditor;
use gpui_kit::base::Disableable as _;
use gpui_kit::component::{WindowExt as _, button::Button};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Global, Render, SharedString, WeakEntity, Window, div};
use std::{
    collections::HashSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_REVISIONS: usize = 20;
pub(super) const MAX_SIZE: usize = 2 * 1024 * 1024;
#[derive(Default)]
struct History {
    directory: Option<PathBuf>,
    edited: HashSet<PathBuf>,
}
impl Global for History {}

/// Sets the private history directory. No files are written in memory-only sessions.
pub fn set_history_directory(directory: Option<PathBuf>, cx: &mut App) {
    cx.set_global(History {
        directory,
        ..Default::default()
    });
}

/// Whether the user saved an edit to this file during this session.
pub fn recently_changed(path: &Path, cx: &App) -> bool {
    cx.try_global::<History>()
        .is_some_and(|history| history.edited.contains(path))
}

fn folder(directory: &Path, path: &Path) -> PathBuf {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    directory.join(format!("{:016x}", hash.finish()))
}

fn revisions(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = vec![];
    if !directory.try_exists()? {
        return Ok(files);
    }
    for entry in fs::read_dir(directory)? {
        let file = entry?;
        if file.file_type()?.is_file()
            && file
                .file_name()
                .to_str()
                .is_some_and(|s| s.parse::<u128>().is_ok())
        {
            files.push(file.path());
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files)
}

pub(super) fn record(directory: &Path, path: &Path, old: &str) -> io::Result<()> {
    if old.len() > MAX_SIZE {
        return Ok(());
    }
    let directory = folder(directory, path);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&directory)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = directory.join(format!("{timestamp:032}"));
    let mut out = options.open(&file)?;
    // Verify the exact file identity on read, even in case of a hash collision.
    let key = path.as_os_str().as_encoded_bytes();
    if let Err(e) = out
        .write_all(key)
        .and_then(|_| out.write_all(&[0]))
        .and_then(|_| out.write_all(old.as_bytes()))
    {
        drop(out);
        let _ = fs::remove_file(file);
        return Err(e);
    }
    for expired in revisions(&directory)?.into_iter().skip(MAX_REVISIONS) {
        fs::remove_file(expired)?;
    }
    Ok(())
}

struct Revision {
    timestamp: u128,
    text: String,
}

fn load(directory: &Path, path: &Path) -> io::Result<Vec<Revision>> {
    let mut versions = vec![];
    for file in revisions(&folder(directory, path))?
        .into_iter()
        .take(MAX_REVISIONS)
    {
        let Ok(bytes) = fs::read(&file) else { continue };
        let Some(text) = bytes
            .strip_prefix(path.as_os_str().as_encoded_bytes())
            .and_then(|b| b.strip_prefix(&[0]))
        else {
            continue;
        };
        if let Ok(text) = std::str::from_utf8(text)
            && let Some(timestamp) = file.file_name().and_then(|s| s.to_str()?.parse().ok())
        {
            versions.push(Revision {
                timestamp,
                text: text.to_owned(),
            });
        }
    }
    Ok(versions)
}

pub(super) fn directory(cx: &App) -> Option<PathBuf> {
    cx.try_global::<History>()?.directory.clone()
}

pub(super) fn changed(path: &Path, cx: &mut App) {
    cx.default_global::<History>()
        .edited
        .insert(path.to_path_buf());
}

impl FileEditor {
    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((directory, path)) = directory(cx).zip(self.path.clone()) else {
            self.show_error_hint("No local history for this file", cx);
            return;
        };
        let current = self.state.read(cx).text().clone();
        cx.spawn_in(window, async move |editor, cx| {
            let source = path.clone();
            let versions = cx
                .background_spawn(async move { load(&directory, &source) })
                .await;
            let _ = editor.update_in(cx, |file, window, cx| {
                if file.path() != Some(path.as_path()) {
                    return;
                }
                let versions = match versions {
                    Ok(versions) if !versions.is_empty() => versions,
                    Ok(_) => {
                        file.show_error_hint("Save a change to start local history", cx);
                        return;
                    }
                    Err(e) => {
                        file.show_error_hint(format!("Cannot read local history. {e}"), cx);
                        return;
                    }
                };
                let title = format!("Local History — {}", file.title());
                let view = cx.new(|_| HistoryView {
                    editor: editor.clone(),
                    path,
                    versions,
                    selected: 0,
                    current,
                });
                window.open_dialog(cx, move |dialog, _, _| {
                    dialog.title(title.clone()).centered().child(view.clone())
                });
            });
        })
        .detach();
    }
}

struct HistoryView {
    editor: WeakEntity<FileEditor>,
    path: PathBuf,
    versions: Vec<Revision>,
    selected: usize,
    current: super::Rope,
}

impl Render for HistoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = &self.versions[self.selected];
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let age = now.saturating_sub(selected.timestamp) / 1_000_000_000;
        let time = if age < 60 {
            format!("{age}s")
        } else if age < 3600 {
            format!("{}m", age / 60)
        } else {
            format!("{}h {}m", age / 3600, age / 60 % 60)
        };
        let title = format!(
            "Revision {} of {} · {time} ago · {} lines",
            self.selected + 1,
            self.versions.len(),
            selected.text.lines().count()
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().child(title))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "revision-{}",
                        selected.timestamp
                    )))
                    .overflow_y_scroll()
                    .h_64()
                    .child(div().text_sm().child(selected.text.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("newer")
                            .label("Newer")
                            .disabled(self.selected == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected = this.selected.saturating_sub(1);
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("older")
                            .label("Older")
                            .disabled(self.selected + 1 == self.versions.len())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected = (this.selected + 1).min(this.versions.len() - 1);
                                cx.notify()
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("restore-version")
                            .label("Restore in Editor")
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.close_dialog(cx);
                                let _ = this.editor.update(cx, |file, cx| {
                                    if file.path() != Some(this.path.as_path())
                                        || file.state.read(cx).text() != &this.current
                                    {
                                        file.show_error_hint(
                                            "File changed. Reopen Local History to restore.",
                                            cx,
                                        );
                                        return;
                                    }
                                    file.replace_all(
                                        this.versions[this.selected].text.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_is_bounded_and_file_specific() {
        let dir = tempfile::tempdir().unwrap();
        let a = Path::new("/a/foo.rs");
        for i in 0..22 {
            record(dir.path(), a, &format!("{i} π")).unwrap();
        }
        let versions = load(dir.path(), a).unwrap();
        assert_eq!(versions.len(), 20);
        assert_eq!(versions[0].text, "21 π");
        assert_eq!(versions[19].text, "2 π");
        assert!(load(dir.path(), Path::new("/b/foo.rs")).unwrap().is_empty());
    }
}
