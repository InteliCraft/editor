//! [`FileStatuses`]: the VCS status of files, as a version control
//! integration reports it, for the views that color file names (the
//! Project view, editor tabs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use ij_ui::RowTextStyle;

/// A file's VCS status, as IntelliJ's `FileStatus` colors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileStatus {
    /// `FILESTATUS_ADDED`.
    Added,
    /// `FILESTATUS_MODIFIED`, renames included.
    Modified,
    /// Deleted: the file is gone, so only lists of changes show it.
    Deleted,
    /// `FILESTATUS_UNKNOWN`.
    Unversioned,
}

impl FileStatus {
    /// The tree and list text style that paints this status.
    pub fn text_style(self) -> RowTextStyle {
        match self {
            Self::Added => RowTextStyle::Added,
            Self::Modified | Self::Deleted => RowTextStyle::Modified,
            Self::Unversioned => RowTextStyle::Unversioned,
        }
    }
}

/// The statuses of changed files under each repository root, keyed by
/// absolute path. A global: the VCS integration replaces a root's statuses
/// with [`FileStatuses::set_root`], and views observe the global.
#[derive(Default)]
pub struct FileStatuses {
    roots: HashMap<PathBuf, HashMap<PathBuf, FileStatus>>,
}

impl Global for FileStatuses {}

impl FileStatuses {
    /// Replaces the statuses under `root` with `statuses`; files not listed
    /// are unchanged. Observers of the global are notified.
    pub fn set_root(
        root: impl Into<PathBuf>,
        statuses: impl IntoIterator<Item = (PathBuf, FileStatus)>,
        cx: &mut App,
    ) {
        let statuses: HashMap<PathBuf, FileStatus> = statuses.into_iter().collect();
        let root = root.into();
        let unchanged = cx
            .try_global::<Self>()
            .is_some_and(|global| global.roots.get(&root) == Some(&statuses));
        if !unchanged {
            cx.default_global::<Self>().roots.insert(root, statuses);
        }
    }

    /// Forgets the statuses under `root`.
    pub fn clear_root(root: &Path, cx: &mut App) {
        if cx
            .try_global::<Self>()
            .is_some_and(|global| global.roots.contains_key(root))
        {
            cx.global_mut::<Self>().roots.remove(root);
        }
    }

    /// The status of the file at `path`, when it differs from the VCS.
    pub fn status(path: &Path, cx: &App) -> Option<FileStatus> {
        let global = cx.try_global::<Self>()?;
        global
            .roots
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .find_map(|(_, statuses)| statuses.get(path).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn statuses_are_kept_per_root(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let file = PathBuf::from("/repo/src/main.rs");
            assert_eq!(FileStatuses::status(&file, cx), None);
            FileStatuses::set_root("/repo", [(file.clone(), FileStatus::Modified)], cx);
            assert_eq!(FileStatuses::status(&file, cx), Some(FileStatus::Modified));
            assert_eq!(
                FileStatus::Unversioned.text_style(),
                RowTextStyle::Unversioned
            );
            FileStatuses::clear_root(Path::new("/repo"), cx);
            assert_eq!(FileStatuses::status(&file, cx), None);
        });
    }
}
