//! An unresolved file is identified by its index stages, not by whether
//! Git wrote conflict markers into the working copy.

use std::io::Write as _;
use std::ops::Range;
use std::path::{Component, Path};

use anyhow::{Context as _, Result, ensure};
use gix::bstr::ByteSlice as _;
use gix::index::entry::{Mode, Stage};

use super::cli::{Git, GitOutput};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Conflict {
    path: String,
    // Preserve the absence of a stage (e.g. add/add has no base).
    stages: [Option<(Mode, String)>; 3],
    working: String,
}

fn text(bytes: &[u8]) -> Result<String> {
    ensure!(
        !bytes.contains(&0),
        "Binary conflicts must be resolved outside the text editor."
    );
    Ok(std::str::from_utf8(bytes)
        .context("The merge editor requires UTF-8 text.")?
        .to_owned())
}

impl Conflict {
    pub(crate) fn load(root: &Path, path: &str) -> Result<Self> {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "Invalid repository path."
        );
        let repo = gix::open(root)?;
        let index = repo.open_index()?;
        let read_stage = |stage| -> Result<_> {
            let Some(entry) = index.entry_by_path_and_stage(path.as_bytes().as_bstr(), stage)
            else {
                return Ok(None);
            };
            ensure!(
                matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE),
                "Only regular files can be merged here."
            );
            ensure!(
                repo.find_header(entry.id)?.size() <= MAX_BYTES,
                "The merge editor supports files up to 2 MiB."
            );
            Ok(Some((entry.mode, text(&repo.find_blob(entry.id)?.data)?)))
        };
        let stages = [
            read_stage(Stage::Base)?,
            read_stage(Stage::Ours)?,
            read_stage(Stage::Theirs)?,
        ];
        ensure!(
            stages.iter().any(Option::is_some),
            "This conflict is no longer in the index."
        );
        let file = root.canonicalize()?.join(path);
        ensure!(
            file.canonicalize()? == file,
            "Cannot merge through a symbolic link."
        );
        let metadata = file.symlink_metadata()?;
        ensure!(metadata.is_file(), "Only regular files can be merged here.");
        ensure!(
            metadata.len() <= MAX_BYTES,
            "The merge editor supports files up to 2 MiB."
        );
        Ok(Self {
            path: path.to_owned(),
            stages,
            working: text(&std::fs::read(file)?)?,
        })
    }

    pub(crate) fn sources(&self) -> [Option<&str>; 3] {
        self.stages
            .each_ref()
            .map(|stage| stage.as_ref().map(|(_, text)| text.as_str()))
    }

    pub(crate) fn working(&self) -> &str {
        &self.working
    }

    /// Keep a failed save recoverable. A failed Git command leaves the result
    /// on disk and unmerged in the index. Retrying the same result is safe.
    pub(crate) async fn resolve(&self, git: &Git, mut result: String) -> Result<GitOutput> {
        ensure!(
            !has_markers(&result),
            "Remove the remaining conflict markers before staging."
        );
        ensure!(!result.contains('\0'), "The result contains binary data.");
        if self.working.contains("\r\n") && !self.working.replace("\r\n", "").contains('\n') {
            result = result.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        let current = Self::load(git.root(), &self.path)?;
        ensure!(
            current.stages == self.stages,
            "The Git index changed. Reopen the conflict."
        );
        if result != current.working {
            ensure!(
                current.working == self.working,
                "The file changed on disk. Reopen the conflict."
            );
            let file = git.root().join(&self.path);
            let mut temp = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
            temp.write_all(result.as_bytes())?;
            temp.as_file()
                .set_permissions(file.metadata()?.permissions())?;
            temp.as_file().sync_all()?;
            ensure!(
                Self::load(git.root(), &self.path)? == current,
                "The conflict changed. Reopen it before staging."
            );
            temp.persist(file)?;
        }
        git.stage_resolution(&self.path)
            .await
            .context("The result is on disk but Git could not stage it")
    }
}

fn marker(line: &str) -> Option<(u8, usize)> {
    let line = line.trim_end();
    let first = *line.as_bytes().first()?;
    if !matches!(first, b'<' | b'>' | b'|' | b'=') {
        return None;
    }
    let width = line.bytes().take_while(|c| *c == first).count();
    (width >= 7 && (line.len() == width || (first != b'=' && line[width..].starts_with(' '))))
        .then_some((first, width))
}

pub(crate) fn has_markers(text: &str) -> bool {
    // A row of '=' alone is also a common Markdown heading underline.
    text.lines()
        .any(|line| matches!(marker(line), Some((b'<' | b'>' | b'|', _))))
}

#[derive(Clone, Copy)]
pub(crate) enum Choice {
    Ours,
    Theirs,
    Both,
}

pub(crate) struct Hunk {
    pub(crate) range: Range<usize>,
    ours: Range<usize>,
    theirs: Range<usize>,
}

impl Hunk {
    /// Parse ordinary, diff3 and zdiff3 markers. Refuse ambiguous/nested
    /// hunks rather than dropping part of the user's hand-edited result.
    pub(crate) fn first(text: &str) -> Option<Self> {
        let mut offset = 0;
        let mut markers = text.split_inclusive('\n').filter_map(|line| {
            let start = offset;
            offset += line.len();
            marker(line).map(|key| (key, start..offset))
        });
        let ((_, width), start) = markers.find(|((kind, _), _)| *kind == b'<')?;
        let (key, first) = markers.next()?;
        let ours = start.end..first.start;
        let (key, separator) = if key == (b'|', width) {
            markers.next()?
        } else {
            (key, first)
        };
        let (end_key, end) = markers.next()?;
        if key != (b'=', width) || end_key != (b'>', width) {
            return None;
        }
        Some(Self {
            range: start.start..end.end,
            ours,
            theirs: separator.end..end.start,
        })
    }

    pub(crate) fn accept(self, mut text: String, choice: Choice) -> String {
        let replacement = match choice {
            Choice::Ours => text[self.ours].to_owned(),
            Choice::Theirs => text[self.theirs].to_owned(),
            Choice::Both => format!("{}{}", &text[self.ours], &text[self.theirs]),
        };
        text.replace_range(self.range, &replacement);
        text
    }
}

/// Snapshot shown for a merge commit. The tree identifies the complete
/// staged content, even when an edit leaves the same file names and status.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StagedMerge {
    head: super::model::CommitId,
    parents: String,
    tree: String,
    summary: String,
    message: String,
}

impl StagedMerge {
    pub(crate) async fn review(git: &Git) -> Result<Self> {
        let dir = super::read::git_dir(git.root())?;
        let parents = std::fs::read_to_string(dir.join("MERGE_HEAD"))
            .context("No merge is in progress. Refresh the Commit window.")?;
        ensure!(!parents.trim().is_empty(), "Missing merge parents.");
        let message = std::fs::read_to_string(dir.join("MERGE_MSG"))?;
        let head = super::read::head(git.root())?
            .commit()
            .cloned()
            .context("Missing HEAD.")?;
        // write-tree rejects unresolved paths, including those outside the
        // project folder. Compare this exact tree with the first parent.
        let tree = git
            .ok(["write-tree"])
            .await
            .context("Resolve and stage all conflicts before committing.")?
            .stdout()
            .trim()
            .to_owned();
        let summary = git
            .ok([
                "diff",
                "--no-ext-diff",
                "--no-color",
                "--no-renames",
                "--name-status",
                head.as_str(),
                &tree,
                "--",
            ])
            .await?
            .stdout()
            .to_owned();
        Ok(Self {
            head,
            parents,
            tree,
            summary,
            message,
        })
    }

    pub(crate) fn summary(&self) -> &str {
        if self.summary.is_empty() {
            "The staged tree is identical to HEAD. The commit will record the merge parents."
        } else {
            &self.summary
        }
    }

    pub(crate) fn message(&self) -> String {
        self.message
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_owned()
    }

    pub(crate) async fn commit(&self, git: &Git, message: &str) -> Result<GitOutput> {
        ensure!(
            !message.trim().is_empty(),
            "Specify a merge commit message."
        );
        ensure!(
            &Self::review(git).await? == self,
            "The merge or staged contents changed. Review them again before committing."
        );
        // No pathspec, -a or --only: commit exactly the reviewed index.
        git.commit(message, &[], &[], false).await
    }
}
