//! The `welcome` scene: the Intelicraft Home frame, shown without a
//! project, with three recent projects.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{AnyView, App, AppContext as _, Window, WindowButton};
use project::{RecentProject, RecentProjects};
use welcome::WelcomeView;
use workspace::FrameButtons;

/// The recent projects: a folder name and the branch checked out, if any.
const PROJECTS: &[(&str, Option<&str>)] = &[
    ("inventory", Some("main")),
    ("weather-station", Some("feature/sensors")),
    ("notes", None),
];

/// Writes the projects' folders, with `.git/HEAD` for their branches, under
/// the system temp folder, and returns their roots.
fn write_fixture() -> std::io::Result<Vec<PathBuf>> {
    let base = std::env::temp_dir().join("intelicraft-snapshot-home");
    if base.exists() {
        fs::remove_dir_all(&base)?;
    }
    let mut roots = Vec::new();
    for (name, branch) in PROJECTS {
        let root = base.join(name);
        fs::create_dir_all(&root)?;
        if let Some(branch) = branch {
            fs::create_dir_all(root.join(".git"))?;
            fs::write(
                root.join(".git/HEAD"),
                format!("ref: refs/heads/{branch}\n"),
            )?;
        }
        roots.push(root.canonicalize()?);
    }
    Ok(roots)
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let roots = write_fixture().expect("write the recent projects");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    const HOUR: u64 = 60 * 60;
    let projects = roots
        .into_iter()
        .zip(PROJECTS)
        .enumerate()
        .map(|(ix, (root, (name, _)))| {
            RecentProject::new(root, *name, now - (ix as u64 + 1) * HOUR)
        })
        .collect();
    cx.set_global(RecentProjects::in_memory(projects));
    // In memory: the scene must not read or write the user's settings.
    settings::init_with_path(None, cx);
    welcome::init(cx);
    let view = cx.new(|cx| WelcomeView::new(window, cx));
    // The references show the close button only.
    view.read(cx)
        .workspace()
        .clone()
        .update(cx, |workspace, cx| {
            workspace.set_frame_buttons(FrameButtons::Fixed(vec![WindowButton::Close]), cx);
        });
    view.into()
}
