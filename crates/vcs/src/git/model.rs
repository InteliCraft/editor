//! Plain data read from a repository: what the views and the
//! [`Repository`](crate::Repository) entity hold. Nothing here touches gix
//! or the git CLI.

use std::fmt;

/// A commit id, as forty hexadecimal digits.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommitId(String);

impl CommitId {
    /// The id from its hexadecimal form.
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }

    /// The full hexadecimal form.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The abbreviated form IntelliJ shows in the log: eight digits
    /// (`VcsLogUtil.SHORT_HASH_LENGTH`).
    pub fn short(&self) -> &str {
        &self.0[..self.0.len().min(8)]
    }
}

impl fmt::Debug for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CommitId({})", self.short())
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What `HEAD` points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadState {
    /// A local branch with at least one commit.
    Branch { name: String, commit: CommitId },
    /// A branch without commits yet (a fresh `git init`).
    Unborn { name: String },
    /// A commit, not a branch.
    Detached { commit: CommitId },
}

impl HeadState {
    /// The checked out branch, if any.
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Branch { name, .. } | Self::Unborn { name } => Some(name),
            Self::Detached { .. } => None,
        }
    }

    /// The commit `HEAD` resolves to.
    pub fn commit(&self) -> Option<&CommitId> {
        match self {
            Self::Branch { commit, .. } | Self::Detached { commit } => Some(commit),
            Self::Unborn { .. } => None,
        }
    }

    /// What the header's VCS widget shows: the branch name, or the short
    /// hash of a detached `HEAD` (`GitBranchUtil.getDisplayableBranchText`).
    pub fn display_text(&self) -> String {
        match self {
            Self::Branch { name, .. } | Self::Unborn { name } => name.clone(),
            Self::Detached { commit } => commit.short().to_owned(),
        }
    }
}

/// Local or remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BranchKind {
    Local,
    Remote,
}

/// A branch and the commit it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    name: String,
    kind: BranchKind,
    commit: CommitId,
}

impl Branch {
    pub fn new(name: impl Into<String>, kind: BranchKind, commit: CommitId) -> Self {
        Self {
            name: name.into(),
            kind,
            commit,
        }
    }

    /// The short name: `main`, or `origin/main` for a remote branch.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn kind(&self) -> BranchKind {
        self.kind
    }

    pub fn commit(&self) -> &CommitId {
        &self.commit
    }

    /// For a remote branch, the remote's name (`origin`).
    pub fn remote(&self) -> Option<&str> {
        match self.kind {
            BranchKind::Remote => self.name.split_once('/').map(|(remote, _)| remote),
            BranchKind::Local => None,
        }
    }
}

/// How a file differs from `HEAD`, as IntelliJ's `FileStatus` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeKind {
    /// Multiple stages in the index, awaiting resolution.
    Conflict,
    /// New in the index: `FileStatus.ADDED`.
    Added,
    /// Changed in the index or the working tree: `FileStatus.MODIFIED`.
    Modified,
    /// Removed: `FileStatus.DELETED`.
    Deleted,
    /// Moved; the change keeps the old path: `FileStatus.MODIFIED` with a
    /// rename.
    Renamed,
    /// Not tracked and not ignored: `FileStatus.UNKNOWN`.
    Unversioned,
}

impl ChangeKind {
    /// Whether the file is under version control (it belongs in the
    /// "Changes" node rather than "Unversioned Files").
    pub fn is_tracked(self) -> bool {
        !matches!(self, Self::Unversioned)
    }
}

/// One changed file of the working tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileChange {
    path: String,
    kind: ChangeKind,
    old_path: Option<String>,
}

impl FileChange {
    /// A change of `path`, relative to the repository root with `/`
    /// separators.
    pub fn new(path: impl Into<String>, kind: ChangeKind) -> Self {
        Self {
            path: path.into(),
            kind,
            old_path: None,
        }
    }

    /// A rename from `old_path`.
    pub fn renamed(path: impl Into<String>, old_path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            kind: ChangeKind::Renamed,
            old_path: Some(old_path.into()),
        }
    }

    /// The path relative to the repository root, `/`-separated.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn kind(&self) -> ChangeKind {
        self.kind
    }

    /// The path before a rename.
    pub fn old_path(&self) -> Option<&str> {
        self.old_path.as_deref()
    }

    /// The file name.
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The folder, relative to the root; empty at the root.
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// The ref labels a log row shows next to its subject.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RefLabel {
    /// `HEAD`, when detached or for the current branch's commit.
    Head,
    LocalBranch(String),
    RemoteBranch(String),
    Tag(String),
}

impl RefLabel {
    pub fn text(&self) -> &str {
        match self {
            Self::Head => "HEAD",
            Self::LocalBranch(name) | Self::RemoteBranch(name) | Self::Tag(name) => name,
        }
    }
}

/// A person and a moment: the author or committer of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    name: String,
    email: String,
    /// Seconds since the Unix epoch.
    time: i64,
    /// The time zone offset in seconds east of UTC.
    offset: i32,
}

impl Signature {
    pub fn new(name: impl Into<String>, email: impl Into<String>, time: i64, offset: i32) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
            time,
            offset,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    /// Seconds since the Unix epoch.
    pub fn time(&self) -> i64 {
        self.time
    }

    /// Seconds east of UTC.
    pub fn offset(&self) -> i32 {
        self.offset
    }
}

/// One commit of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    id: CommitId,
    parents: Vec<CommitId>,
    author: Signature,
    committer: Signature,
    message: String,
}

impl Commit {
    pub fn new(
        id: CommitId,
        parents: Vec<CommitId>,
        author: Signature,
        committer: Signature,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id,
            parents,
            author,
            committer,
            message: message.into(),
        }
    }

    pub fn id(&self) -> &CommitId {
        &self.id
    }

    /// The parents, first parent first.
    pub fn parents(&self) -> &[CommitId] {
        &self.parents
    }

    pub fn author(&self) -> &Signature {
        &self.author
    }

    pub fn committer(&self) -> &Signature {
        &self.committer
    }

    /// The whole message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The first line of the message.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("").trim_end()
    }

    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }
}
