//! Writes and network operations through the git CLI, so the user's hooks,
//! credential helpers and commit signing apply exactly as on the command
//! line. Nothing here passes `--no-verify` or `--no-gpg-sign`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use futures::{AsyncReadExt as _, AsyncWriteExt as _};
use process::Spec;

/// What a finished git command printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

impl GitOutput {
    pub fn is_success(&self) -> bool {
        self.success
    }

    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    /// The message to show for a failure: stderr, else stdout.
    pub fn error_text(&self) -> String {
        let text = if self.stderr.trim().is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        text.trim().to_owned()
    }

    fn into_result(self) -> Result<Self> {
        if self.success {
            Ok(self)
        } else {
            Err(anyhow::anyhow!(self.error_text()))
        }
    }
}

/// The git CLI in one working tree.
#[derive(Clone, Debug)]
pub struct Git {
    root: PathBuf,
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
    /// What the Git tool window's Console shows: each command run, then
    /// what it printed. Shared by the clones of one `Git`.
    console: Arc<Mutex<Vec<String>>>,
}

impl Git {
    /// Runs `git` from `PATH` in `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            program: process::which("git").unwrap_or_else(|| PathBuf::from("git")),
            env: Vec::new(),
            console: Arc::default(),
        }
    }

    /// The Console's lines so far: `[root] git <args>` for each command,
    /// followed by its output (`GitHandler`'s console echo).
    pub fn console_lines(&self) -> Vec<String> {
        self.console
            .lock()
            .map(|lines| lines.clone())
            .unwrap_or_default()
    }

    fn echo(&self, lines: impl IntoIterator<Item = String>) {
        if let Ok(mut console) = self.console.lock() {
            console.extend(lines);
        }
    }

    /// Sets an environment variable for every command, as tests do to keep
    /// the user's configuration out.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn spec<I, S>(&self, args: I) -> Spec
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let mut spec = Spec::new(&self.program)
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .cwd(&self.root)
            // There is no terminal to answer a prompt on: a credential
            // helper or SSH agent answers, or the command fails.
            .env("GIT_TERMINAL_PROMPT", "0");
        for (key, value) in &self.env {
            spec = spec.env(key, value);
        }
        spec
    }

    /// Runs git with `args`, feeding `stdin`, and collects its output.
    pub async fn run<I, S>(&self, args: I, stdin: Option<String>) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let args: Vec<OsString> = args
            .into_iter()
            .map(|arg| arg.as_ref().to_owned())
            .collect();
        let root_name = self
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let command = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        self.echo([format!("[{root_name}] git {command}")]);
        let spec = self.spec(&args);
        let display = spec.display();
        let mut child = process::spawn_piped(&spec)?;
        let mut input = child.stdin;
        let write = async move {
            if let Some(text) = stdin {
                input.write_all(text.as_bytes()).await?;
            }
            input.close().await?;
            anyhow::Ok(())
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let (written, out, err) = futures::join!(
            write,
            child.stdout.read_to_end(&mut stdout),
            child.stderr.read_to_end(&mut stderr),
        );
        out?;
        err?;
        let status = child
            .child
            .status()
            .await
            .with_context(|| format!("{display} did not finish"))?;
        // A command that does not read stdin may close it early.
        if status.success() {
            written?;
        }
        let output = GitOutput {
            success: status.success(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        };
        self.echo(
            output
                .stdout
                .lines()
                .chain(output.stderr.lines())
                .filter(|line| !line.trim().is_empty())
                .map(str::to_owned),
        );
        Ok(output)
    }

    pub(super) async fn ok<I, S>(&self, args: I) -> Result<GitOutput>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.run(args, None).await?.into_result()
    }

    /// Commits `paths` (relative to the root) with `message`: `git commit
    /// --only`, so exactly the checked files are committed whatever else is
    /// staged. Unversioned files among them are added first. With `amend`
    /// the last commit is replaced; an amend without paths rewords it.
    pub async fn commit(
        &self,
        message: &str,
        paths: &[String],
        unversioned: &[String],
        amend: bool,
    ) -> Result<GitOutput> {
        if !unversioned.is_empty() {
            self.add(unversioned).await?;
        }
        let mut args: Vec<String> = vec!["commit".into(), "-F".into(), "-".into()];
        if amend {
            args.push("--amend".into());
        }
        if !paths.is_empty() {
            args.push("--only".into());
            args.push("--".into());
            args.extend(paths.iter().cloned());
        }
        self.run(args, Some(message.to_owned()))
            .await?
            .into_result()
    }

    /// Stage only this path, even if its name contains Git pathspec syntax.
    pub(super) async fn stage_resolution(&self, path: &str) -> Result<GitOutput> {
        self.ok(["--literal-pathspecs", "add", "--", path]).await
    }

    /// `git add -- paths`.
    pub async fn add(&self, paths: &[String]) -> Result<GitOutput> {
        let mut args = vec!["add".to_owned(), "--".to_owned()];
        args.extend(paths.iter().cloned());
        self.ok(args).await
    }

    /// Reverts tracked files to `HEAD` (index and working tree) and
    /// unstages added files, keeping them on disk, as IntelliJ's Rollback
    /// does by default.
    pub async fn rollback(&self, tracked: &[String], added: &[String]) -> Result<()> {
        if !added.is_empty() {
            let mut args = vec![
                "--literal-pathspecs".to_owned(),
                "rm".to_owned(),
                "--cached".to_owned(),
                "--quiet".to_owned(),
                "-r".to_owned(),
                "--".to_owned(),
            ];
            args.extend(added.iter().cloned());
            self.ok(args).await?;
        }
        if !tracked.is_empty() {
            let mut args = vec![
                "--literal-pathspecs".to_owned(),
                "restore".to_owned(),
                "--source=HEAD".to_owned(),
                "--staged".to_owned(),
                "--worktree".to_owned(),
                "--".to_owned(),
            ];
            args.extend(tracked.iter().cloned());
            self.ok(args).await?;
        }
        Ok(())
    }

    /// `git checkout <reference>`: a branch, tag or revision.
    pub async fn checkout(&self, reference: &str) -> Result<GitOutput> {
        self.ok(["checkout", reference]).await
    }

    /// Checks out a remote branch as a new local tracking branch:
    /// `git checkout -b main --track origin/main`.
    pub async fn checkout_remote(&self, remote_branch: &str, local: &str) -> Result<GitOutput> {
        self.ok(["checkout", "-b", local, "--track", remote_branch])
            .await
    }

    /// Creates `name` at `start` (or `HEAD`), and checks it out when
    /// `checkout` is set.
    pub async fn new_branch(
        &self,
        name: &str,
        start: Option<&str>,
        checkout: bool,
    ) -> Result<GitOutput> {
        let mut args = if checkout {
            vec!["checkout", "-b", name]
        } else {
            vec!["branch", name]
        };
        args.extend(start);
        self.ok(args).await
    }

    /// `git branch -m old new`.
    pub async fn rename_branch(&self, old: &str, new: &str) -> Result<GitOutput> {
        self.ok(["branch", "-m", old, new]).await
    }

    /// `git branch -d name`; it refuses an unmerged branch.
    pub async fn delete_branch(&self, name: &str) -> Result<GitOutput> {
        self.ok(["branch", "-d", name]).await
    }

    /// `git fetch --all --prune`.
    pub async fn fetch(&self) -> Result<GitOutput> {
        self.ok(["fetch", "--all", "--prune"]).await
    }

    /// `git pull`: Update Project with the user's merge or rebase setting.
    pub async fn pull(&self) -> Result<GitOutput> {
        self.ok(["pull"]).await
    }

    /// Pushes the current branch: to its upstream, or to the only (or
    /// `origin`) remote under the same name, setting the upstream.
    pub async fn push(&self) -> Result<GitOutput> {
        let upstream = self
            .run(
                ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
                None,
            )
            .await?;
        if upstream.is_success() {
            return self.ok(["push"]).await;
        }
        let remotes = self.ok(["remote"]).await?;
        let remotes: Vec<&str> = remotes.stdout().lines().map(str::trim).collect();
        let remote = if remotes.contains(&"origin") {
            "origin"
        } else {
            remotes
                .first()
                .copied()
                .context("the repository has no remote to push to")?
        };
        self.ok(["push", "--set-upstream", remote, "HEAD"]).await
    }

    /// `git blame --porcelain` of `path` (relative to the root) with
    /// `contents` as the file's text, so lines changed in the editor or on
    /// disk come back as not committed yet (`GitFileAnnotation` of the
    /// current revision plus the local changes).
    pub async fn blame(&self, path: &str, contents: Option<String>) -> Result<super::blame::Blame> {
        let mut args = vec!["blame".to_owned(), "--porcelain".to_owned()];
        if contents.is_some() {
            args.push("--contents".to_owned());
            args.push("-".to_owned());
        }
        args.push("--".to_owned());
        args.push(path.to_owned());
        let output = self.run(args, contents).await?.into_result()?;
        Ok(super::blame::Blame::parse(output.stdout()))
    }

    /// `git cherry-pick <commit>`. A conflict fails with git's message
    /// and leaves the cherry-pick in progress, as on the command line.
    pub async fn cherry_pick(&self, commit: &str) -> Result<GitOutput> {
        self.ok(["cherry-pick", commit]).await
    }

    /// Deletes `branch` on `remote`: `git push <remote> --delete <branch>`
    /// (`GitBrancher.deleteRemoteBranch`).
    pub async fn delete_remote_branch(&self, remote: &str, branch: &str) -> Result<GitOutput> {
        self.ok(["push", remote, "--delete", branch]).await
    }

    /// The patch of `paths` against `HEAD`, binary-safe; unversioned files
    /// come as additions.
    pub async fn diff_patch(&self, paths: &[String], unversioned: &[String]) -> Result<String> {
        let mut patch = String::new();
        if !paths.is_empty() {
            let mut args = vec![
                "diff".to_owned(),
                "--binary".to_owned(),
                "--no-color".to_owned(),
                "--no-ext-diff".to_owned(),
                "HEAD".to_owned(),
                "--".to_owned(),
            ];
            args.extend(paths.iter().cloned());
            patch.push_str(self.ok(args).await?.stdout());
        }
        for path in unversioned {
            // `--no-index` exits with 1 when the files differ.
            let output = self
                .run(
                    [
                        "diff",
                        "--binary",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-index",
                        "--",
                        "/dev/null",
                        path.as_str(),
                    ],
                    None,
                )
                .await?;
            if output.stdout().is_empty() && !output.is_success() {
                anyhow::bail!(output.error_text());
            }
            patch.push_str(output.stdout());
        }
        Ok(patch)
    }

    /// Applies `patch` to the working tree (`git apply`), with the index
    /// left alone; with `check` it only tests whether it applies.
    pub async fn apply_patch(&self, patch: &str, check: bool) -> Result<GitOutput> {
        let mut args = vec!["apply", "--whitespace=nowarn"];
        if check {
            args.push("--check");
        }
        args.push("-");
        self.run(args, Some(patch.to_owned())).await?.into_result()
    }

    /// The paths a patch touches (`git apply --numstat`).
    pub async fn patch_paths(&self, patch: &str) -> Result<Vec<String>> {
        let output = self
            .run(["apply", "--numstat", "-"], Some(patch.to_owned()))
            .await?
            .into_result()?;
        Ok(output
            .stdout()
            .lines()
            .filter_map(|line| line.splitn(3, '\t').nth(2))
            .map(str::to_owned)
            .collect())
    }

    /// The text of `path` after `patch` is applied to `HEAD`, read through
    /// a scratch index so the working tree is not touched (the Shelf's
    /// Show Diff). `None` when the patch deletes the file.
    pub async fn patched_text(&self, patch: &str, path: &str) -> Result<Option<String>> {
        let dir = tempfile::tempdir()?;
        let index = dir.path().join("index");
        let scratch = self.clone().with_env("GIT_INDEX_FILE", index.as_os_str());
        // An unborn branch has no tree; the index starts empty then.
        let _ = scratch.run(["read-tree", "HEAD"], None).await?;
        scratch
            .run(
                ["apply", "--cached", "--whitespace=nowarn", "-"],
                Some(patch.to_owned()),
            )
            .await?
            .into_result()?;
        let shown = scratch.run(["show", &format!(":{path}")], None).await?;
        Ok(shown.is_success().then(|| shown.stdout().to_owned()))
    }
}
