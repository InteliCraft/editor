//! Reads through gix: discovery, `HEAD`, branches, status, the log and blob
//! contents. Every function opens the repository afresh, so it sees what
//! the git CLI just wrote, and is meant for a background thread.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gix::bstr::ByteSlice as _;

use super::model::{
    Branch, BranchKind, ChangeKind, Commit, CommitId, FileChange, HeadState, RefLabel, Signature,
};

/// The working tree root of the repository that contains `path`, if any.
pub fn discover_root(path: &Path) -> Option<PathBuf> {
    let repo = gix::discover(path).ok()?;
    let workdir = repo.workdir()?;
    Some(
        workdir
            .canonicalize()
            .unwrap_or_else(|_| workdir.to_path_buf()),
    )
}

/// The `.git` folder of the repository at `root`.
pub fn git_dir(root: &Path) -> Result<PathBuf> {
    Ok(open(root)?.git_dir().to_path_buf())
}

fn open(root: &Path) -> Result<gix::Repository> {
    gix::open(root).with_context(|| format!("cannot open the repository at {}", root.display()))
}

fn id(oid: impl Into<gix::ObjectId>) -> CommitId {
    CommitId::new(oid.into().to_hex().to_string())
}

fn object_id(commit: &CommitId) -> Result<gix::ObjectId> {
    gix::ObjectId::from_hex(commit.as_str().as_bytes())
        .with_context(|| format!("not a commit id: {commit}"))
}

/// What `HEAD` points at.
pub fn head(root: &Path) -> Result<HeadState> {
    let repo = open(root)?;
    let head = repo.head()?;
    let name = head
        .referent_name()
        .map(|name| name.shorten().to_str_lossy().into_owned());
    Ok(match (name, head.id()) {
        (Some(name), Some(commit)) => HeadState::Branch {
            name,
            commit: id(commit),
        },
        (Some(name), None) => HeadState::Unborn { name },
        (None, Some(commit)) => HeadState::Detached { commit: id(commit) },
        (None, None) => anyhow::bail!("HEAD points nowhere"),
    })
}

/// The local branches, then the remote ones, each sorted by name. Remote
/// `HEAD` symbolic refs (`origin/HEAD`) are left out, as IntelliJ does.
pub fn branches(root: &Path) -> Result<Vec<Branch>> {
    let repo = open(root)?;
    let references = repo.references()?;
    let mut out = Vec::new();
    for (kind, iter) in [
        (BranchKind::Local, references.local_branches()?),
        (BranchKind::Remote, references.remote_branches()?),
    ] {
        let mut group = Vec::new();
        for reference in iter {
            let Ok(mut reference) = reference else {
                continue;
            };
            let name = reference.name().shorten().to_str_lossy().into_owned();
            if kind == BranchKind::Remote && name.ends_with("/HEAD") {
                continue;
            }
            let Ok(target) = reference.peel_to_id() else {
                continue;
            };
            group.push(Branch::new(name, kind, id(target)));
        }
        group.sort_by(|a, b| a.name().cmp(b.name()));
        out.extend(group);
    }
    Ok(out)
}

/// The tags and the commits they point at.
pub fn tags(root: &Path) -> Result<Vec<(String, CommitId)>> {
    let repo = open(root)?;
    let references = repo.references()?;
    let mut out = Vec::new();
    for reference in references.tags()?.flatten() {
        let mut reference = reference;
        let name = reference.name().shorten().to_str_lossy().into_owned();
        // An annotated tag peels through the tag object to its commit.
        if let Ok(commit) = reference.peel_to_commit() {
            out.push((name, id(commit.id)));
        }
    }
    out.sort();
    Ok(out)
}

/// The changed files of the working tree against `HEAD`: staged and
/// unstaged changes merged into one status per file, then the untracked
/// files that are not ignored. Sorted by path.
pub fn status(root: &Path) -> Result<Vec<FileChange>> {
    use gix::status::Item;
    use gix::status::index_worktree::Item as WorktreeItem;
    use gix::status::plumbing::index_as_worktree_with_renames::Summary;

    let repo = open(root)?;
    let iter = repo
        .status(gix::progress::Discard)?
        .untracked_files(gix::status::UntrackedFiles::Files)
        .index_worktree_rewrites(None)
        .into_iter(Vec::<gix::bstr::BString>::new())?;
    // Staged changes, keyed by path.
    let mut staged: BTreeMap<String, FileChange> = BTreeMap::new();
    let mut worktree: BTreeMap<String, ChangeKind> = BTreeMap::new();
    for item in iter {
        let item = item?;
        match item {
            Item::TreeIndex(change) => {
                use gix::diff::index::ChangeRef;
                let change = match &change {
                    ChangeRef::Addition { location, .. } => {
                        FileChange::new(location.to_str_lossy(), ChangeKind::Added)
                    }
                    ChangeRef::Deletion { location, .. } => {
                        FileChange::new(location.to_str_lossy(), ChangeKind::Deleted)
                    }
                    ChangeRef::Modification { location, .. } => {
                        FileChange::new(location.to_str_lossy(), ChangeKind::Modified)
                    }
                    ChangeRef::Rewrite {
                        source_location,
                        location,
                        ..
                    } => {
                        FileChange::renamed(location.to_str_lossy(), source_location.to_str_lossy())
                    }
                };
                staged.insert(change.path().to_owned(), change);
            }
            Item::IndexWorktree(item) => {
                let path = item.rela_path().to_str_lossy().into_owned();
                let kind = match (&item, item.summary()) {
                    (WorktreeItem::DirectoryContents { .. }, Some(Summary::Added)) => {
                        ChangeKind::Unversioned
                    }
                    (_, Some(Summary::Conflict)) => ChangeKind::Conflict,
                    (_, Some(Summary::Removed)) => ChangeKind::Deleted,
                    (_, Some(Summary::Added | Summary::IntentToAdd)) => ChangeKind::Added,
                    (_, Some(_)) => ChangeKind::Modified,
                    (_, None) => continue,
                };
                worktree.insert(path, kind);
            }
        }
    }
    let mut out: BTreeMap<String, FileChange> = staged;
    for (path, kind) in worktree {
        match out.get(&path).map(FileChange::kind) {
            // Staged as new or renamed, then edited: still new or renamed.
            Some(ChangeKind::Added | ChangeKind::Renamed) if kind == ChangeKind::Modified => {}
            // Staged as new, then deleted from disk: nothing to commit.
            Some(ChangeKind::Added) if kind == ChangeKind::Deleted => {
                out.remove(&path);
            }
            _ => {
                out.insert(path.clone(), FileChange::new(path, kind));
            }
        }
    }
    Ok(out.into_values().collect())
}

/// The file at `path` (relative to the root, `/`-separated) as `HEAD` has
/// it; `None` when `HEAD` has no such file or no commit yet.
pub fn head_blob(root: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    let repo = open(root)?;
    let Ok(commit) = repo.head_commit() else {
        return Ok(None);
    };
    blob_at(&repo, commit.tree()?, path)
}

/// The file at `path` in `commit`.
pub fn blob_at_commit(root: &Path, commit: &CommitId, path: &str) -> Result<Option<Vec<u8>>> {
    let repo = open(root)?;
    let commit = repo.find_commit(object_id(commit)?)?;
    blob_at(&repo, commit.tree()?, path)
}

fn blob_at(repo: &gix::Repository, tree: gix::Tree<'_>, path: &str) -> Result<Option<Vec<u8>>> {
    let Some(entry) = tree.lookup_entry_by_path(path)? else {
        return Ok(None);
    };
    if !entry.mode().is_blob() {
        return Ok(None);
    }
    let blob = repo.find_blob(entry.object_id())?;
    Ok(Some(blob.data.clone()))
}

/// The refs to start the log from: `HEAD`, every branch and every tag.
fn log_tips(repo: &gix::Repository) -> Result<Vec<gix::ObjectId>> {
    let mut tips = Vec::new();
    if let Ok(head) = repo.head_id() {
        tips.push(head.detach());
    }
    let references = repo.references()?;
    for iter in [
        references.local_branches()?,
        references.remote_branches()?,
        references.tags()?,
    ] {
        for reference in iter.flatten() {
            let mut reference = reference;
            if let Ok(commit) = reference.peel_to_commit() {
                tips.push(commit.id);
            }
        }
    }
    tips.sort();
    tips.dedup();
    Ok(tips)
}

/// Up to `limit` commits of the log after the first `skip`, reachable from
/// `HEAD`, the branches and the tags, newest first with every commit
/// before its parents (`git log --date-order --all`).
/// The configured `user.name`: the log shows this author's commits in bold.
pub fn user_name(root: &Path) -> Option<String> {
    let repo = open(root).ok()?;
    let name = repo.config_snapshot().string("user.name")?;
    Some(name.to_str_lossy().into_owned())
}

pub fn log(root: &Path, skip: usize, limit: usize) -> Result<Vec<Commit>> {
    let repo = open(root)?;
    let tips = log_tips(&repo)?;
    if tips.is_empty() {
        return Ok(Vec::new());
    }
    let walk = repo
        .rev_walk(tips)
        .sorting(gix::revision::walk::Sorting::DateOrder)
        .all()?;
    let mut out = Vec::new();
    for info in walk.skip(skip).take(limit) {
        let info = info?;
        let commit = info.object()?;
        out.push(decode_commit(commit)?);
    }
    Ok(out)
}

fn decode_commit(commit: gix::Commit<'_>) -> Result<Commit> {
    let decoded = commit.decode()?;
    let signature = |signature: gix::actor::SignatureRef<'_>| {
        let signature = signature.trim();
        let time = signature.time().unwrap_or_default();
        Signature::new(
            signature.name.to_str_lossy(),
            signature.email.to_str_lossy(),
            time.seconds,
            time.offset,
        )
    };
    Ok(Commit::new(
        id(commit.id),
        decoded.parents().map(id).collect(),
        signature(decoded.author()?),
        signature(decoded.committer()?),
        decoded.message.to_str_lossy().into_owned(),
    ))
}

/// Git follows renames while walking backwards from HEAD. Decode each
/// returned commit through the same gix path as the unfiltered log.
pub(crate) async fn file_history(
    git: &super::cli::Git,
    path: &str,
    skip: usize,
    limit: usize,
) -> Result<Vec<Commit>> {
    let output = git
        .run(
            [
                "--literal-pathspecs",
                "log",
                "--follow",
                "--format=%H",
                &format!("--skip={skip}"),
                &format!("--max-count={limit}"),
                "--",
                path,
            ],
            None,
        )
        .await?;
    anyhow::ensure!(output.is_success(), "{}", output.error_text());
    let repo = open(git.root())?;
    output
        .stdout()
        .lines()
        .map(|hash| {
            let oid = gix::ObjectId::from_hex(hash.as_bytes())?;
            decode_commit(repo.find_commit(oid)?)
        })
        .collect()
}

/// The labels of the commits that refs point at: branches, tags and
/// `HEAD`. Local branches come first, then remote ones, then tags.
pub fn ref_labels(root: &Path) -> Result<HashMap<CommitId, Vec<RefLabel>>> {
    let mut out: HashMap<CommitId, Vec<RefLabel>> = HashMap::new();
    let head = head(root)?;
    if let HeadState::Detached { commit } = &head {
        out.entry(commit.clone()).or_default().push(RefLabel::Head);
    }
    for branch in branches(root)? {
        let label = match branch.kind() {
            BranchKind::Local => RefLabel::LocalBranch(branch.name().to_owned()),
            BranchKind::Remote => RefLabel::RemoteBranch(branch.name().to_owned()),
        };
        out.entry(branch.commit().clone()).or_default().push(label);
    }
    for (name, commit) in tags(root)? {
        out.entry(commit).or_default().push(RefLabel::Tag(name));
    }
    Ok(out)
}

/// The files `commit` changed against its first parent (against nothing
/// for a root commit).
pub fn commit_changes(root: &Path, commit: &CommitId) -> Result<Vec<FileChange>> {
    use gix::object::tree::diff::ChangeDetached;

    let repo = open(root)?;
    let commit = repo.find_commit(object_id(commit)?)?;
    let tree = commit.tree()?;
    let parent = commit
        .parent_ids()
        .next()
        .map(|parent| -> Result<gix::Tree<'_>> { Ok(parent.object()?.into_commit().tree()?) })
        .transpose()?;
    let changes = repo.diff_tree_to_tree(parent.as_ref(), Some(&tree), None)?;
    let mut out: Vec<FileChange> = changes
        .into_iter()
        .filter_map(|change| {
            let (path, kind, old, mode) = match &change {
                ChangeDetached::Addition {
                    location,
                    entry_mode,
                    ..
                } => (location, ChangeKind::Added, None, entry_mode),
                ChangeDetached::Deletion {
                    location,
                    entry_mode,
                    ..
                } => (location, ChangeKind::Deleted, None, entry_mode),
                ChangeDetached::Modification {
                    location,
                    entry_mode,
                    ..
                } => (location, ChangeKind::Modified, None, entry_mode),
                ChangeDetached::Rewrite {
                    source_location,
                    location,
                    entry_mode,
                    ..
                } => (
                    location,
                    ChangeKind::Renamed,
                    Some(source_location),
                    entry_mode,
                ),
            };
            if mode.is_tree() {
                return None;
            }
            let path = path.to_str_lossy().into_owned();
            Some(match old {
                Some(old) => FileChange::renamed(path, old.to_str_lossy()),
                None => FileChange::new(path, kind),
            })
        })
        .collect();
    out.sort();
    Ok(out)
}

/// The first parent of `commit`; `None` for a root commit.
pub fn log_parent(root: &Path, commit: &CommitId) -> Result<Option<CommitId>> {
    let repo = open(root)?;
    let commit = repo.find_commit(object_id(commit)?)?;
    Ok(commit.parent_ids().next().map(|parent| id(parent.detach())))
}
