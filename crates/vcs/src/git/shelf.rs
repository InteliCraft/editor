//! The Shelf: changes put aside as patches in the project's
//! `.idea/shelf`, laid out as IntelliJ's `ShelveChangesManager` keeps them:
//!
//! - `.idea/shelf/<name>/shelved.patch`, the unified diff;
//! - `.idea/shelf/<name>.xml`, the list's description and date
//!   (`ShelvedChangeList.writeExternal`).

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::cli::Git;

/// `ShelveChangesManager.SHELVE_MANAGER_DIR_PATH` under `.idea`.
const SHELF_DIR: &str = ".idea/shelf";
/// `DEFAULT_PATCH_NAME` with the patch extension.
const PATCH_FILE: &str = "shelved.patch";
/// The `.idea/.gitignore` IntelliJ writes into a new project folder.
const IDEA_GITIGNORE: &str = "# Default ignored files\n/shelf/\n/workspace.xml\n";
/// `PatchNameChecker.MAX`.
const MAX_NAME: usize = 100;

/// One shelved change list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelvedChangeList {
    /// The folder name, unique in the shelf.
    name: String,
    /// What the user typed in the Shelve dialog.
    description: String,
    /// When it was shelved, in milliseconds since the epoch.
    date: i64,
    dir: PathBuf,
    files: Vec<String>,
}

impl ShelvedChangeList {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn date(&self) -> i64 {
        self.date
    }

    /// The files the patch changes, relative to the root.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn patch_path(&self) -> PathBuf {
        self.dir.join(PATCH_FILE)
    }

    /// The patch text.
    pub fn patch(&self) -> Result<String> {
        std::fs::read_to_string(self.patch_path())
            .with_context(|| format!("cannot read {}", self.patch_path().display()))
    }

    fn xml_path(&self) -> PathBuf {
        self.dir.with_extension("xml")
    }
}

/// The shelf folder of the project at `root`.
pub fn shelf_dir(root: &Path) -> PathBuf {
    root.join(SHELF_DIR)
}

/// The shelved lists of `root`, newest first.
pub fn list(root: &Path) -> Vec<ShelvedChangeList> {
    let dir = shelf_dir(root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut lists: Vec<ShelvedChangeList> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(PATCH_FILE).is_file())
        .map(|path| load(&path))
        .collect();
    lists.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.name.cmp(&b.name)));
    lists
}

fn load(dir: &Path) -> ShelvedChangeList {
    let name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let xml = std::fs::read_to_string(dir.with_extension("xml")).unwrap_or_default();
    let description = option_value(&xml, "DESCRIPTION").unwrap_or_else(|| name.clone());
    let date = attribute(&xml, "date")
        .and_then(|date| date.parse().ok())
        .or_else(|| {
            let modified = std::fs::metadata(dir.join(PATCH_FILE))
                .ok()?
                .modified()
                .ok()?;
            let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(since.as_millis() as i64)
        })
        .unwrap_or_default();
    let patch = std::fs::read_to_string(dir.join(PATCH_FILE)).unwrap_or_default();
    ShelvedChangeList {
        name,
        description,
        date,
        dir: dir.to_path_buf(),
        files: patch_files(&patch),
    }
}

/// The paths a git patch changes, from its `diff --git a/… b/…` headers.
pub fn patch_files(patch: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in patch.lines() {
        let Some(rest) = line.strip_prefix("diff --git ") else {
            continue;
        };
        // `a/<old> b/<new>`; the new path follows the last " b/".
        if let Some(at) = rest.rfind(" b/") {
            let path = unquote(&rest[at + 3..]);
            if !files.contains(&path) {
                files.push(path);
            }
        }
    }
    files
}

fn unquote(path: &str) -> String {
    path.trim().trim_matches('"').to_owned()
}

/// `<option name="KEY" value="…" />`.
fn option_value(xml: &str, key: &str) -> Option<String> {
    let marker = format!("name=\"{key}\" value=\"");
    let start = xml.find(&marker)? + marker.len();
    let end = xml[start..].find('"')? + start;
    Some(unescape(&xml[start..end]))
}

/// The `key="…"` attribute of the root element.
fn attribute(xml: &str, key: &str) -> Option<String> {
    let marker = format!(" {key}=\"");
    let start = xml.find(&marker)? + marker.len();
    let end = xml[start..].find('"')? + start;
    Some(unescape(&xml[start..end]))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "&#10;")
}

fn unescape(text: &str) -> String {
    text.replace("&#10;", "\n")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A folder name for `description` that is new in `shelf`
/// (`suggestPatchNamePath`: `PathUtil.suggestFileName`, cut to fit, then
/// `name1`, `name2`… while taken).
fn unique_name(shelf: &Path, description: &str) -> String {
    let mut base: String = description
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.,()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .trim_matches('.')
        .to_owned();
    if base.is_empty() {
        base = "unnamed".to_owned();
    }
    let mut base: String = base.chars().take(MAX_NAME - 10).collect();
    loop {
        let mut candidate = base.clone();
        let mut index = 1;
        while shelf.join(&candidate).exists() || shelf.join(format!("{candidate}.xml")).exists() {
            candidate = format!("{base}{index}");
            index += 1;
        }
        if candidate.len() < MAX_NAME || base.is_empty() {
            return candidate;
        }
        base.pop();
    }
}

/// Shelves `tracked` and `unversioned` files (relative to the root) as
/// `description`, then rolls them back: tracked files return to `HEAD`,
/// new files (`added` among the tracked, and the unversioned) are removed.
pub async fn shelve(
    git: &Git,
    description: &str,
    tracked: &[String],
    added: &[String],
    unversioned: &[String],
) -> Result<ShelvedChangeList> {
    let root = git.root().to_path_buf();
    let patch = git.diff_patch(tracked, unversioned).await?;
    anyhow::ensure!(!patch.trim().is_empty(), "There are no changes to shelve");
    let shelf = shelf_dir(&root);
    std::fs::create_dir_all(&shelf)
        .with_context(|| format!("cannot create {}", shelf.display()))?;
    // IntelliJ keeps the shelf out of version control with the project
    // folder's own ignore file (`VcsIgnoreManager`'s default content).
    let ignore = root.join(".idea/.gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, IDEA_GITIGNORE)?;
    }
    let name = unique_name(&shelf, description);
    let dir = shelf.join(&name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(PATCH_FILE), &patch)?;
    let date = jiff::Timestamp::now().as_millisecond();
    let list = ShelvedChangeList {
        name,
        description: description.to_owned(),
        date,
        files: patch_files(&patch),
        dir,
    };
    let xml = format!(
        "<changelist name=\"{name}\" date=\"{date}\" recycled=\"false\">\n  \
         <option name=\"PATH\" value=\"$PROJECT_DIR$/{SHELF_DIR}/{name}/{PATCH_FILE}\" />\n  \
         <option name=\"DESCRIPTION\" value=\"{description}\" />\n</changelist>\n",
        name = escape(&list.name),
        description = escape(description),
    );
    std::fs::write(list.xml_path(), xml)?;

    let kept: Vec<String> = tracked
        .iter()
        .filter(|path| !added.contains(path))
        .cloned()
        .collect();
    git.rollback(&kept, added).await?;
    for path in added.iter().chain(unversioned) {
        let file = root.join(path);
        if file.is_file() {
            std::fs::remove_file(&file)
                .with_context(|| format!("cannot remove {}", file.display()))?;
        }
    }
    Ok(list)
}

/// Unshelve: applies the list's patch to the working tree, then removes
/// it from the shelf (`isRemoveFilesFromShelf`, on by default).
pub async fn unshelve(git: &Git, list: &ShelvedChangeList) -> Result<()> {
    let patch = list.patch()?;
    git.apply_patch(&patch, false).await?;
    delete(list)
}

/// Removes a list from the shelf.
pub fn delete(list: &ShelvedChangeList) -> Result<()> {
    if list.dir.exists() {
        std::fs::remove_dir_all(&list.dir)
            .with_context(|| format!("cannot remove {}", list.dir.display()))?;
    }
    let xml = list.xml_path();
    if xml.exists() {
        std::fs::remove_file(&xml)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitized_and_unique() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(unique_name(dir.path(), "Fix: the/build"), "Fix_ the_build");
        std::fs::create_dir(dir.path().join("WIP")).unwrap();
        assert_eq!(unique_name(dir.path(), "WIP"), "WIP1");
        assert_eq!(unique_name(dir.path(), "  "), "unnamed");
    }

    #[test]
    fn patch_files_come_from_the_headers() {
        let patch = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
                     diff --git a/new.txt b/new.txt\nnew file mode 100644\n";
        assert_eq!(patch_files(patch), vec!["src/a.rs", "new.txt"]);
    }

    #[test]
    fn the_xml_round_trips() {
        let xml = format!(
            "<changelist name=\"x\" date=\"42\" recycled=\"false\">\n  <option name=\"DESCRIPTION\" value=\"{}\" />\n</changelist>",
            escape("a \"quoted\" <b> & c")
        );
        assert_eq!(attribute(&xml, "date").as_deref(), Some("42"));
        assert_eq!(
            option_value(&xml, "DESCRIPTION").as_deref(),
            Some("a \"quoted\" <b> & c")
        );
    }
}
