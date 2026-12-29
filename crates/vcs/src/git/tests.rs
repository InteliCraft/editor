//! The git layer on temporary repositories made with the git CLI.

use std::collections::HashMap;
use std::path::Path;

use super::cli::Git;
use super::graph::{self, RowPoint};
use super::line_status::{LineChange, line_ranges};
use super::model::{BranchKind, ChangeKind, HeadState};
use super::read;
use crate::testing::TestRepo;

fn block<T>(future: impl std::future::Future<Output = T>) -> T {
    futures::executor::block_on(future)
}

fn git(root: &Path) -> Git {
    crate::testing::test_git(root)
}

#[test]
fn status_merges_staged_unstaged_and_untracked() {
    let repo = TestRepo::new();
    repo.write("kept.txt", "a\n");
    repo.write("changed.txt", "a\n");
    repo.write("gone.txt", "a\n");
    repo.write(".gitignore", "*.log\n");
    repo.commit_all("initial");
    repo.write("changed.txt", "b\n");
    std::fs::remove_file(repo.path("gone.txt")).unwrap();
    repo.write("staged.txt", "new\n");
    repo.git(&["add", "staged.txt"]);
    repo.write("loose.txt", "x\n");
    repo.write("debug.log", "ignored\n");

    let status = read::status(repo.root()).unwrap();
    let kinds: Vec<(&str, ChangeKind)> = status.iter().map(|c| (c.path(), c.kind())).collect();
    assert_eq!(
        kinds,
        vec![
            ("changed.txt", ChangeKind::Modified),
            ("gone.txt", ChangeKind::Deleted),
            ("loose.txt", ChangeKind::Unversioned),
            ("staged.txt", ChangeKind::Added),
        ]
    );
}

#[test]
fn status_of_a_fresh_repository() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    let status = read::status(repo.root()).unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].kind(), ChangeKind::Unversioned);
    assert!(matches!(
        read::head(repo.root()).unwrap(),
        HeadState::Unborn { .. }
    ));
}

#[test]
fn branches_are_listed_local_first() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    repo.git(&["branch", "feature"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let branches = read::branches(repo.root()).unwrap();
    let names: Vec<(&str, BranchKind)> = branches.iter().map(|b| (b.name(), b.kind())).collect();
    assert_eq!(
        names,
        vec![
            ("feature", BranchKind::Local),
            ("main", BranchKind::Local),
            ("origin/main", BranchKind::Remote),
        ]
    );
    assert_eq!(branches[2].remote(), Some("origin"));
}

#[test]
fn head_follows_checkouts_on_disk() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    assert_eq!(read::head(repo.root()).unwrap().branch(), Some("main"));
    repo.git(&["checkout", "-q", "-b", "topic"]);
    assert_eq!(read::head(repo.root()).unwrap().branch(), Some("topic"));
    repo.git(&["checkout", "-q", "--detach"]);
    let head = read::head(repo.root()).unwrap();
    assert!(matches!(head, HeadState::Detached { .. }));
    assert_eq!(head.display_text().len(), 8);
}

#[test]
fn log_order_parents_and_merge_lanes() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n");
    repo.commit_all("one");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("b.txt", "side\n");
    repo.commit_all("side work");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "2\n");
    repo.commit_all("two");
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);

    let log = read::log(repo.root(), 0, 100).unwrap();
    let subjects: Vec<&str> = log.iter().map(|c| c.subject()).collect();
    assert_eq!(subjects[0], "merge side");
    assert_eq!(subjects[3], "one");
    assert_eq!(log[0].parents().len(), 2);
    assert!(log[0].is_merge());
    // Every commit comes before its parents.
    for (ix, commit) in log.iter().enumerate() {
        for parent in commit.parents() {
            let at = log.iter().position(|c| c.id() == parent).unwrap();
            assert!(at > ix);
        }
    }
    // Paging continues where the first page stopped.
    let page = read::log(repo.root(), 2, 10).unwrap();
    assert_eq!(page[0].id(), log[2].id());

    let labels = read::ref_labels(repo.root()).unwrap();
    let rows = graph::layout(&log, &labels);
    assert_eq!(rows.len(), 4);
    // The merge opens a second lane that the side commit sits on.
    assert_eq!(rows[0].node_lane(), 0);
    let to_lanes: Vec<usize> = rows[0]
        .segments()
        .iter()
        .filter(|s| s.from() == RowPoint::Center)
        .map(|s| s.to_lane())
        .collect();
    assert_eq!(to_lanes, vec![0, 1]);
    let side = log.iter().position(|c| c.subject() == "side work").unwrap();
    assert_eq!(rows[side].node_lane(), 1);
    // The side line bends back into lane 0 below the side commit, and the
    // root sits on lane 0.
    assert!(
        rows[side]
            .segments()
            .iter()
            .any(|s| s.from_lane() == 1 && s.from() == RowPoint::Center && s.to_lane() == 0)
    );
    assert_eq!(rows[3].node_lane(), 0);
    assert!(rows.iter().all(|row| row.width() <= 2));
}

#[test]
fn branch_colors_follow_the_ref_name() {
    assert_eq!(graph::java_hash("main"), 3_343_801);
    assert_eq!(graph::java_hash(""), 0);
    let empty = HashMap::new();
    assert!(graph::layout(&[], &empty).is_empty());
}

#[test]
fn line_ranges_for_add_modify_delete() {
    let base = "a\nb\nc\nd\ne\n";
    let current = "a\nB\nc\nnew\nd\n";
    let ranges = line_ranges(base, current);
    let summary: Vec<_> = ranges
        .iter()
        .map(|r| (r.kind(), r.current(), r.base()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (LineChange::Modified, 1..2, 1..2),
            (LineChange::Added, 3..4, 3..3),
            (LineChange::Deleted, 5..5, 4..5),
        ]
    );
    assert!(line_ranges(base, base).is_empty());
}

#[test]
fn line_status_helpers_convert_and_roll_back() {
    use super::line_status::{byte_range, line_starts, lines_text, replace_lines};
    let text = "a\nb\nc";
    assert_eq!(line_starts(text), vec![0, 2, 4, 5]);
    assert_eq!(byte_range(&line_starts(text), 1..2), 2..4);
    assert_eq!(byte_range(&line_starts(text), 3..3), 5..5);
    assert_eq!(lines_text(text, 1..2), "b\n");
    assert_eq!(replace_lines(text, 1..2, "B\n"), "a\nB\nc");
    assert_eq!(replace_lines("a\nb\n", 1..1, "x\n"), "a\nx\nb\n");
}

#[test]
fn commit_through_the_cli_clears_the_change() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    repo.write("a.txt", "changed\n");
    repo.write("b.txt", "not committed\n");
    repo.write("new.txt", "fresh\n");
    let git = git(repo.root());
    block(git.commit(
        "Change a\n\nWith a body",
        &["a.txt".into(), "new.txt".into()],
        &["new.txt".into()],
        false,
    ))
    .unwrap();
    let status = read::status(repo.root()).unwrap();
    let paths: Vec<&str> = status.iter().map(|c| c.path()).collect();
    assert_eq!(paths, vec!["b.txt"]);
    let log = read::log(repo.root(), 0, 10).unwrap();
    assert_eq!(log[0].subject(), "Change a");
    assert_eq!(log[0].author().name(), "Test User");
    let changes = read::commit_changes(repo.root(), log[0].id()).unwrap();
    let changes: Vec<_> = changes.iter().map(|c| (c.path(), c.kind())).collect();
    assert_eq!(
        changes,
        vec![
            ("a.txt", ChangeKind::Modified),
            ("new.txt", ChangeKind::Added)
        ]
    );

    block(git.commit("Reworded", &[], &[], true)).unwrap();
    let log = read::log(repo.root(), 0, 10).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].subject(), "Reworded");
}

#[test]
fn a_failing_commit_reports_git_output() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    let error = block(git(repo.root()).commit("nothing", &[], &[], false)).unwrap_err();
    assert!(error.to_string().contains("nothing"), "{error}");
}

#[test]
fn checkout_new_branch_rename_and_delete() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    let git = git(repo.root());
    block(git.new_branch("feature", None, true)).unwrap();
    assert_eq!(read::head(repo.root()).unwrap().branch(), Some("feature"));
    block(git.new_branch("parked", Some("main"), false)).unwrap();
    assert_eq!(read::head(repo.root()).unwrap().branch(), Some("feature"));
    block(git.checkout("main")).unwrap();
    assert_eq!(read::head(repo.root()).unwrap().branch(), Some("main"));
    block(git.rename_branch("parked", "renamed")).unwrap();
    block(git.delete_branch("renamed")).unwrap();
    let names: Vec<String> = read::branches(repo.root())
        .unwrap()
        .iter()
        .map(|b| b.name().to_owned())
        .collect();
    assert_eq!(names, vec!["feature", "main"]);
}

#[test]
fn rollback_restores_head_and_unstages_added_files() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    repo.write("a.txt", "edited\n");
    repo.write("new.txt", "n\n");
    repo.git(&["add", "new.txt"]);
    block(git(repo.root()).rollback(&["a.txt".into()], &["new.txt".into()])).unwrap();
    assert_eq!(std::fs::read_to_string(repo.path("a.txt")).unwrap(), "a\n");
    let status = read::status(repo.root()).unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].kind(), ChangeKind::Unversioned);
    assert_eq!(
        read::head_blob(repo.root(), "a.txt").unwrap().as_deref(),
        Some(&b"a\n"[..])
    );
    assert_eq!(read::head_blob(repo.root(), "new.txt").unwrap(), None);
}

#[test]
fn whole_file_patch_and_ignored_whitespace() {
    use super::line_status::{line_ranges_with, whole_file_patch};
    let (patch, ranges) = whole_file_patch("src/a.rs", "a\nb\nc\n", "a\nB\nc\nd\n", false);
    assert_eq!(ranges.len(), 2);
    assert_eq!(
        patch,
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
         @@ -1,3 +1,4 @@\n a\n-b\n+B\n c\n+d\n"
    );
    let files = gpui_kit::component::diff::DiffFile::parse(&patch).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].additions(), files[0].deletions()), (2, 1));
    assert!(line_ranges_with("fn a() {}\n", "fn  a()  {}\n", true).is_empty());
    assert_eq!(
        line_ranges_with("fn a() {}\n", "fn  a()  {}\n", false).len(),
        1
    );
}

#[test]
fn the_console_echoes_commands_and_their_output() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    let git = git(repo.root());
    let copy = git.clone();
    let error = block(git.commit("nothing", &[], &[], false)).unwrap_err();
    let lines = copy.console_lines();
    let name = repo.root().file_name().unwrap().to_string_lossy();
    assert!(
        lines[0].starts_with(&format!("[{name}] git ")) && lines[0].contains("commit"),
        "{lines:?}"
    );
    assert!(lines.len() > 1, "{error}: {lines:?}");
}

#[test]
fn the_user_name_comes_from_the_config() {
    let repo = TestRepo::new();
    assert_eq!(read::user_name(repo.root()).as_deref(), Some("Test User"));
}

#[test]
fn branch_lines_take_the_best_branch_reaching_them() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n");
    repo.commit_all("one");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.write("a.txt", "2\n");
    repo.commit_all("two");
    let log = read::log(repo.root(), 0, 10).unwrap();
    let labels = read::ref_labels(repo.root()).unwrap();
    let rows = graph::layout(&log, &labels);
    // "two" is only on main; "one" is on origin/main too, which comes
    // first in the layout order (`GitBranchLayoutComparator`).
    assert_eq!(rows[0].node_color(), graph::java_hash("main"));
    assert_eq!(rows[1].node_color(), graph::java_hash("origin/main"));
    // The edge between them keeps the color of the commit above.
    assert!(
        rows[1]
            .segments()
            .iter()
            .filter(|s| s.to() == RowPoint::Center)
            .all(|s| s.color() == graph::java_hash("main"))
    );
}

#[test]
fn blame_parses_porcelain_with_uncommitted_lines() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\ntwo\n");
    repo.commit_all("first");
    repo.write("a.txt", "one\ntwo\nthree\n");
    repo.commit_all_as("second", ("Ada Lovelace", "ada@example.com"));
    // A local edit, and text the editor has not saved yet.
    repo.write("a.txt", "one\nTWO\nthree\n");
    let blame =
        block(git(repo.root()).blame("a.txt", Some("one\nTWO\nthree\nfour\n".into()))).unwrap();
    assert_eq!(blame.line_count(), 4);
    let first = blame.commit_of(0).unwrap();
    assert_eq!(first.author(), "Test User");
    assert_eq!(first.author_email(), "test@example.com");
    assert_eq!(first.summary(), "first");
    assert!(!first.is_uncommitted());
    assert!(blame.commit_of(1).unwrap().is_uncommitted());
    let third = blame.commit_of(2).unwrap();
    assert_eq!(third.author(), "Ada Lovelace");
    assert_eq!(third.summary(), "second");
    assert!(third.time() > first.time());
    assert!(blame.commit_of(3).unwrap().is_uncommitted());
    // Newest first, local changes before every commit.
    let order: Vec<&str> = blame
        .ordered_commits()
        .iter()
        .map(|commit| commit.summary())
        .collect();
    assert_eq!(order[1..], ["second", "first"]);
    assert!(blame.ordered_commits()[0].is_uncommitted());
    assert_eq!(super::blame::short_author("Ada Lovelace"), "Lovelace");
}

#[test]
fn shelve_then_unshelve_restores_the_changes() {
    use super::shelf;
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.write("b.txt", "b\n");
    repo.commit_all("initial");
    repo.write("a.txt", "a changed\n");
    repo.write("new.txt", "brand new\n");
    repo.write("b.txt", "b kept\n");
    let git = git(repo.root());

    let list = block(shelf::shelve(
        &git,
        "Work in progress",
        &["a.txt".to_owned()],
        &[],
        &["new.txt".to_owned()],
    ))
    .unwrap();
    assert_eq!(list.files(), ["a.txt", "new.txt"]);
    assert!(
        repo.path(".idea/shelf/Work in progress/shelved.patch")
            .is_file()
    );
    assert!(repo.path(".idea/shelf/Work in progress.xml").is_file());
    // Rolled back; the change that was not shelved stays.
    assert_eq!(std::fs::read_to_string(repo.path("a.txt")).unwrap(), "a\n");
    assert!(!repo.path("new.txt").exists());
    assert_eq!(
        std::fs::read_to_string(repo.path("b.txt")).unwrap(),
        "b kept\n"
    );

    let listed = shelf::list(repo.root());
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].description(), "Work in progress");
    assert_eq!(listed[0].files(), list.files());
    // Show Diff reads the shelved text without touching the files.
    let shelved = block(git.patched_text(&listed[0].patch().unwrap(), "a.txt")).unwrap();
    assert_eq!(shelved.as_deref(), Some("a changed\n"));
    assert_eq!(std::fs::read_to_string(repo.path("a.txt")).unwrap(), "a\n");

    block(shelf::unshelve(&git, &listed[0])).unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.path("a.txt")).unwrap(),
        "a changed\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path("new.txt")).unwrap(),
        "brand new\n"
    );
    assert!(shelf::list(repo.root()).is_empty());
}

#[test]
fn cherry_pick_applies_a_commit_from_another_branch() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("feature.txt", "feature\n");
    repo.commit_all("add the feature");
    let picked = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["checkout", "-q", "main"]);
    assert!(!repo.path("feature.txt").exists());

    block(git(repo.root()).cherry_pick(&picked)).unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.path("feature.txt")).unwrap(),
        "feature\n"
    );
    let subject = repo.git(&["log", "-1", "--format=%s"]);
    assert_eq!(subject.trim(), "add the feature");

    // A conflicting pick fails with git's message.
    repo.git(&["checkout", "-q", "feature"]);
    repo.write("a.txt", "feature side\n");
    repo.commit_all("feature edit");
    let conflicting = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "main side\n");
    repo.commit_all("main edit");
    let error = block(git(repo.root()).cherry_pick(&conflicting)).unwrap_err();
    assert!(format!("{error:#}").contains("conflict"), "{error:#}");
}

#[test]
fn delete_remote_branch_pushes_the_deletion() {
    let remote = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-q", "--bare", "-b", "main"])
        .arg(remote.path())
        .envs(crate::testing::TEST_ENV.iter().copied())
        .status()
        .unwrap();
    assert!(status.success());
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("initial");
    repo.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    repo.git(&["push", "-q", "origin", "main", "main:feature"]);
    repo.git(&["fetch", "-q", "origin"]);
    let names = |repo: &TestRepo| -> Vec<String> {
        read::branches(repo.root())
            .unwrap()
            .iter()
            .map(|b| b.name().to_owned())
            .collect()
    };
    assert!(names(&repo).contains(&"origin/feature".to_owned()));

    block(git(repo.root()).delete_remote_branch("origin", "feature")).unwrap();
    assert!(!names(&repo).contains(&"origin/feature".to_owned()));
    let remote_heads = std::process::Command::new("git")
        .arg("-C")
        .arg(remote.path())
        .args(["branch", "--list"])
        .output()
        .unwrap();
    let remote_heads = String::from_utf8_lossy(&remote_heads.stdout);
    assert!(!remote_heads.contains("feature"), "{remote_heads}");
}

fn conflicting_repo(path: &str, base: Option<&str>) -> TestRepo {
    let repo = TestRepo::new();
    repo.write("other.txt", "untouched\n");
    if let Some(base) = base {
        repo.write(path, base);
    }
    repo.commit_all("initial");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write(path, "theirs\n");
    repo.commit_all("feature side");
    repo.git(&["checkout", "-q", "main"]);
    repo.write(path, "ours\n");
    repo.commit_all("main side");
    let outcome = block(git(repo.root()).run(["merge", "feature"], None)).unwrap();
    assert!(!outcome.is_success());
    repo
}

#[test]
fn merge_reads_all_three_stages_and_stages_only_the_literal_path() {
    use super::conflict::Conflict;

    let path = "o*.txt";
    let repo = conflicting_repo(path, Some("base\n"));
    let changes = read::status(repo.root()).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind(), ChangeKind::Conflict);
    let conflict = Conflict::load(repo.root(), path).unwrap();
    assert_eq!(
        conflict.sources(),
        [Some("base\n"), Some("ours\n"), Some("theirs\n")]
    );
    let git = git(repo.root());
    let original = conflict.working().to_owned();
    assert!(block(conflict.resolve(&git, original.clone())).is_err());
    assert_eq!(std::fs::read_to_string(repo.path(path)).unwrap(), original);
    repo.write("other.txt", "local edit\n");
    block(conflict.resolve(&git, "both sides\n".into())).unwrap();
    assert_eq!(repo.git(&["ls-files", "-u"]), "");
    assert_eq!(repo.git(&["show", ":o*.txt"]), "both sides\n");
    assert_eq!(repo.git(&["show", ":other.txt"]), "untouched\n");
    assert_eq!(
        std::fs::read_to_string(repo.path(path)).unwrap(),
        "both sides\n"
    );
    assert!(Conflict::load(repo.root(), path).is_err());
}

#[test]
fn merge_rejects_stale_worktree_stale_index_and_non_text() {
    use super::conflict::Conflict;

    let repo = conflicting_repo("new.txt", None);
    let git = git(repo.root());
    let conflict = Conflict::load(repo.root(), "new.txt").unwrap();
    assert_eq!(conflict.sources()[0], None);
    repo.write("new.txt", "external edit\n");
    assert!(block(conflict.resolve(&git, "stale\n".into())).is_err());
    assert_eq!(
        std::fs::read_to_string(repo.path("new.txt")).unwrap(),
        "external edit\n"
    );
    assert!(!repo.git(&["ls-files", "-u"]).is_empty());
    repo.write("new.txt", "binary\0");
    assert!(Conflict::load(repo.root(), "new.txt").is_err());
    repo.write("new.txt", conflict.working());
    repo.git(&["add", "new.txt"]);
    assert!(block(conflict.resolve(&git, "stale\n".into())).is_err());
    assert_eq!(repo.git(&["show", ":new.txt"]), conflict.working());
    assert!(Conflict::load(repo.root(), "../outside").is_err());
}

#[test]
fn merge_hunks_keep_context_diff3_and_other_conflicts_intact() {
    use super::conflict::{Choice, Hunk, has_markers};
    let second = "<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> topic\n";
    let input = format!(
        "context\n<<<<<<< HEAD\nα\n||||||| common\nbase\n=======\nβ\n>>>>>>> other\n{second}end"
    );
    let both = Hunk::first(&input).unwrap().accept(input, Choice::Both);
    assert_eq!(both, format!("context\nα\nβ\n{second}end"));
    assert!(has_markers(&both));
    let ours = Hunk::first(&both)
        .unwrap()
        .accept(both.clone(), Choice::Ours);
    assert_eq!(ours, "context\nα\nβ\nx\nend");
    assert!(!has_markers(&ours));
    let theirs = Hunk::first(&both).unwrap().accept(both, Choice::Theirs);
    assert_eq!(theirs, "context\nα\nβ\ny\nend");
    assert!(Hunk::first("<<<<<<< HEAD\nmissing end").is_none());
    assert!(has_markers(">>>>>>> theirs"));
    assert!(!has_markers("Title here\n==========\n"));
}

#[test]
fn file_history_follows_renames_and_omits_unrelated_changes() {
    let repo = TestRepo::new();
    repo.write("one.txt", "content\n");
    repo.commit_all("created");
    repo.git(&["mv", "one.txt", "new name.txt"]);
    repo.commit_all("renamed");
    repo.write("other.txt", "unrelated\n");
    repo.commit_all("other");
    let history = block(read::file_history(&git(repo.root()), "new name.txt", 0, 10)).unwrap();
    assert_eq!(
        history
            .iter()
            .map(|commit| commit.subject())
            .collect::<Vec<_>>(),
        ["renamed", "created"]
    );
}

#[test]
fn merge_commit_requires_review_of_the_current_index_and_preserves_unstaged_edits() {
    use super::conflict::{Conflict, StagedMerge};

    let repo = conflicting_repo("a.txt", Some("base\n"));
    let git = git(repo.root());
    assert!(block(StagedMerge::review(&git)).is_err());
    let conflict = Conflict::load(repo.root(), "a.txt").unwrap();
    block(conflict.resolve(&git, "merged\n".into())).unwrap();
    let review = block(StagedMerge::review(&git)).unwrap();
    assert!(review.summary().contains("a.txt"));
    assert!(!review.summary().contains("other.txt"));
    assert!(!review.message().is_empty());
    assert!(block(review.commit(&git, " ")).is_err());
    repo.write("a.txt", "modified after review\n");
    repo.git(&["add", "a.txt"]);
    assert!(block(review.commit(&git, "stale")).is_err());
    let review = block(StagedMerge::review(&git)).unwrap();
    repo.write("a.txt", "unstaged\n");
    repo.write("other.txt", "also unstaged\n");
    block(review.commit(&git, "complete the merge")).unwrap();
    assert_eq!(repo.git(&["show", "HEAD:a.txt"]), "modified after review\n");
    assert_eq!(repo.git(&["show", "HEAD:other.txt"]), "untouched\n");
    assert_eq!(
        std::fs::read_to_string(repo.path("a.txt")).unwrap(),
        "unstaged\n"
    );
    assert_eq!(
        repo.git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
    assert!(block(review.commit(&git, "again")).is_err());
}
