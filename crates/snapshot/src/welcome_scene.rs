//! The `welcome` scene: the Welcome screen with four recent projects.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{AnyView, App, AppContext as _, Window};
use project::{RecentProject, RecentProjects};
use welcome::WelcomeView;

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let home = dirs_home();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    const HOUR: u64 = 60 * 60;
    const DAY: u64 = 24 * HOUR;
    let projects = vec![
        RecentProject::new(
            home.join("projects/intelicraft"),
            "intelicraft",
            now - 2 * HOUR,
        ),
        RecentProject::new(
            home.join("projects/rust-analyzer"),
            "rust-analyzer",
            now - DAY - HOUR,
        ),
        RecentProject::new(
            home.join("work/PaymentService"),
            "PaymentService",
            now - 4 * DAY,
        ),
        RecentProject::new(
            home.join("scratch/advent_of_code"),
            "advent_of_code",
            now - 40 * DAY,
        ),
    ];
    cx.set_global(RecentProjects::in_memory(projects));
    cx.new(|cx| WelcomeView::new(window, cx)).into()
}

/// The home folder, so paths show as `~/…` like IntelliJ's.
fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/user"))
}
