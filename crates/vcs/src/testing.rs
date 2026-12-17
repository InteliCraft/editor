//! Temporary repositories for tests and snapshot scenes: made with the git
//! CLI, with the user's configuration shut out, a fixed identity and fixed
//! dates so commit ids are the same on every run.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::git::cli::Git;

/// The environment that keeps a test away from the user's git setup.
pub const TEST_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_AUTHOR_NAME", "Test User"),
    ("GIT_AUTHOR_EMAIL", "test@example.com"),
    ("GIT_COMMITTER_NAME", "Test User"),
    ("GIT_COMMITTER_EMAIL", "test@example.com"),
];

/// The first commit's date: 2026-03-02 10:00 UTC. Each later commit is an
/// hour after the previous one.
const FIRST_COMMIT_TIME: i64 = 1_772_445_600;

/// A [`Git`] for `root` with [`TEST_ENV`].
pub fn test_git(root: &Path) -> Git {
    TEST_ENV
        .iter()
        .fold(Git::new(root), |git, (key, value)| git.with_env(key, value))
}

/// A repository in a temporary folder, removed on drop unless it was
/// created with [`TestRepo::at`].
pub struct TestRepo {
    root: PathBuf,
    _dir: Option<tempfile::TempDir>,
    commits: Cell<i64>,
}

impl TestRepo {
    /// A fresh repository on `main`.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("create a temp folder");
        let root = dir.path().canonicalize().expect("resolve the temp folder");
        let repo = Self {
            root,
            _dir: Some(dir),
            commits: Cell::new(0),
        };
        repo.init();
        repo
    }

    /// A fresh repository at `root`, which is emptied first and kept.
    pub fn at(root: &Path) -> Self {
        if root.exists() {
            std::fs::remove_dir_all(root).expect("clear the fixture folder");
        }
        std::fs::create_dir_all(root).expect("create the fixture folder");
        let repo = Self {
            root: root.canonicalize().expect("resolve the fixture folder"),
            _dir: None,
            commits: Cell::new(0),
        };
        repo.init();
        repo
    }

    fn init(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["config", "commit.gpgsign", "false"]);
        self.git(&["config", "user.name", "Test User"]);
        self.git(&["config", "user.email", "test@example.com"]);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Writes `text` to `relative`, creating folders.
    pub fn write(&self, relative: &str, text: &str) {
        let path = self.path(relative);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).expect("create folders");
        }
        std::fs::write(path, text).expect("write a file");
    }

    /// Runs git with `args`; panics when it fails. Commits get the next
    /// fixed date.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_as(args, None)
    }

    /// [`Self::git`] with another author for the commits it makes.
    pub fn git_as(&self, args: &[&str], author: Option<(&str, &str)>) -> String {
        let n = self.commits.get();
        self.commits.set(n + 1);
        let date = format!("{} +0000", FIRST_COMMIT_TIME + n * 3600);
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root).args(args);
        for (key, value) in TEST_ENV {
            command.env(key, value);
        }
        command
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date);
        if let Some((name, email)) = author {
            command
                .env("GIT_AUTHOR_NAME", name)
                .env("GIT_AUTHOR_EMAIL", email);
        }
        let output = command.output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// Stages everything and commits it with `message`.
    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// [`Self::commit_all`] by another author.
    pub fn commit_all_as(&self, message: &str, author: (&str, &str)) {
        self.git(&["add", "-A"]);
        self.git_as(&["commit", "-q", "-m", message], Some(author));
    }
}
