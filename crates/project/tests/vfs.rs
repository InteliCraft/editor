//! The file system layer: listing order, exclusion and ignore rules, file
//! watching, and the recent projects file.

use std::fs;
use std::path::Path;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use project::{ExcludeRules, FolderRole, RecentProject, RecentProjects, Vfs, VfsEvent};

fn write(root: &Path, files: &[&str]) {
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
}

fn names(rules: &ExcludeRules, dir: &Path) -> Vec<String> {
    rules
        .list(dir)
        .unwrap()
        .iter()
        .map(|entry| entry.name().to_string())
        .collect()
}

#[test]
fn listing_puts_folders_first_in_natural_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            "b.rs",
            "A.rs",
            "file10.rs",
            "file2.rs",
            "zeta/x",
            "Alpha/x",
            ".DS_Store",
            ".git/HEAD",
        ],
    );
    let rules = ExcludeRules::new(vec![root.to_path_buf()], Vec::new());
    assert_eq!(
        names(&rules, root),
        ["Alpha", "zeta", "A.rs", "b.rs", "file2.rs", "file10.rs"]
    );
}

#[test]
fn excluded_and_ignored_entries_are_classified() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            "Cargo.toml",
            ".gitignore",
            "target/debug/app",
            "node_modules/pkg/index.js",
            "src/main.rs",
            "tests/it.rs",
            "build.log",
            "crates/core/Cargo.toml",
            "crates/core/target/x",
            "docs/target/page.md",
            "manual/notes.md",
        ],
    );
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    let rules = ExcludeRules::new(vec![root.to_path_buf()], vec![root.join("manual")]);
    let entries = rules.list(root).unwrap();
    let role = |name: &str| {
        entries
            .iter()
            .find(|entry| entry.name() == name)
            .and_then(|entry| entry.folder_role())
    };
    assert_eq!(role("target"), Some(FolderRole::Excluded));
    assert_eq!(role("node_modules"), Some(FolderRole::Excluded));
    assert_eq!(role("manual"), Some(FolderRole::Excluded));
    // No source roots are marked, as in IntelliJ IDEA Community without a
    // Rust plugin: a package's `src` and `tests` are plain folders.
    assert_eq!(role("src"), Some(FolderRole::Plain));
    assert_eq!(role("tests"), Some(FolderRole::Plain));
    assert_eq!(role("docs"), Some(FolderRole::Plain));
    let log = entries
        .iter()
        .find(|entry| entry.name() == "build.log")
        .unwrap();
    assert!(log.is_ignored());
    assert!(!entries.iter().any(|entry| entry.name() == ".git"));

    // A nested Cargo package is a module whose target is excluded; a
    // `target` without a manifest beside it is an ordinary folder.
    let crates = rules.list(&root.join("crates")).unwrap();
    assert_eq!(crates[0].folder_role(), Some(FolderRole::Module));
    assert!(rules.is_excluded(&root.join("crates/core/target/x")));
    assert!(!rules.is_excluded(&root.join("docs/target")));
    let inside = rules.list(&root.join("target")).unwrap();
    assert!(inside.iter().all(|entry| entry.is_in_excluded()));
}

#[test]
fn recent_projects_round_trip_through_toml() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("nested/recent-projects.toml");
    let mut list = RecentProjects::load(&file).unwrap();
    assert!(list.projects().is_empty());
    list.record_opened(Path::new("/work/alpha"), "alpha", 100);
    list.record_opened(Path::new("/work/beta"), "beta", 200);
    list.record_opened(Path::new("/work/alpha"), "alpha", 300);
    list.save().unwrap();

    let loaded = RecentProjects::load(&file).unwrap();
    assert_eq!(loaded, list);
    let names: Vec<&str> = loaded.projects().iter().map(RecentProject::name).collect();
    assert_eq!(names, ["alpha", "beta"]);
    assert_eq!(loaded.projects()[0].last_opened(), 300);
    assert_eq!(loaded.projects()[0].initials(), "A");

    let mut pinned = loaded.clone();
    pinned.remove(Path::new("/work/beta"));
    assert_eq!(pinned.projects().len(), 1);
}

/// Forwards a VFS's events into a channel the test can await.
fn events(vfs: &Entity<Vfs>, cx: &mut TestAppContext) -> mpsc::UnboundedReceiver<VfsEvent> {
    let (sender, receiver) = mpsc::unbounded();
    cx.update(|cx| {
        cx.subscribe(vfs, move |_, event: &VfsEvent, _| {
            sender.unbounded_send(event.clone()).ok();
        })
        .detach();
    });
    receiver
}

/// Awaits events until one satisfies `wanted`. Events are driven by the
/// real watcher thread; the executor parks until they arrive.
async fn until(
    receiver: &mut mpsc::UnboundedReceiver<VfsEvent>,
    wanted: impl Fn(&VfsEvent) -> bool,
) -> Vec<VfsEvent> {
    let mut seen = Vec::new();
    while let Some(event) = receiver.next().await {
        let done = wanted(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
    panic!("the event stream ended; saw {seen:?}");
}

#[gpui_kit::test]
async fn watcher_reports_coalesced_changes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, &["a.rs"]);
    let vfs = cx.new(|cx| Vfs::new(vec![root.clone()], Vec::new(), cx));
    let mut receiver = events(&vfs, cx);
    vfs.update(cx, |vfs, cx| vfs.load(&root, cx));
    until(&mut receiver, |event| {
        *event == VfsEvent::Listed(root.clone())
    })
    .await;

    // A file created, written and written again within the debounce window
    // is reported once, as a creation, after the listing is refreshed.
    let new = root.join("new.rs");
    fs::write(&new, "one").unwrap();
    fs::write(&new, "two").unwrap();
    let seen = until(&mut receiver, |event| {
        *event == VfsEvent::Created(new.clone())
    })
    .await;
    assert!(
        !seen.contains(&VfsEvent::Changed(new.clone())),
        "changes were not coalesced: {seen:?}"
    );
    vfs.read_with(cx, |vfs, _| {
        assert!(vfs.entry(&new).is_some(), "the listing was not refreshed");
    });

    fs::remove_file(root.join("a.rs")).unwrap();
    until(&mut receiver, |event| {
        *event == VfsEvent::Removed(root.join("a.rs"))
    })
    .await;
    vfs.read_with(cx, |vfs, _| {
        assert!(vfs.entry(&root.join("a.rs")).is_none())
    });
}

#[gpui_kit::test]
async fn file_operations_update_listings(cx: &mut TestAppContext) {
    // The watcher thread wakes the executor too.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let vfs = cx.new(|cx| Vfs::new(vec![root.clone()], Vec::new(), cx));
    vfs.update(cx, |vfs, cx| vfs.load(&root, cx));
    cx.run_until_parked();

    let file = root.join("notes.txt");
    let created = vfs.update(cx, |vfs, cx| vfs.create_file(&file, cx));
    cx.run_until_parked();
    created.await.unwrap();
    let write = vfs.update(cx, |vfs, cx| vfs.write_text(&file, "hello", cx));
    cx.run_until_parked();
    write.await.unwrap();
    let read = vfs.update(cx, |vfs, cx| vfs.read_text(&file, cx));
    cx.run_until_parked();
    assert_eq!(read.await.unwrap(), "hello");

    let renamed = root.join("renamed.txt");
    let rename = vfs.update(cx, |vfs, cx| vfs.rename(&file, &renamed, cx));
    cx.run_until_parked();
    rename.await.unwrap();
    vfs.read_with(cx, |vfs, _| {
        assert!(vfs.entry(&renamed).is_some());
        assert!(vfs.entry(&file).is_none());
    });

    let duplicate = vfs.update(cx, |vfs, cx| vfs.create_file(&renamed, cx));
    cx.run_until_parked();
    assert!(duplicate.await.is_err(), "creating over a file must fail");
}
