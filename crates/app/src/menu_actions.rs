//! The File and Help menu commands the application owns: Exit, Close
//! Project, New Project, Reload All from Disk, About and Keyboard Shortcuts
//! PDF.

use std::path::Path;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Entity, Task, TaskExt as _, Window};
use ij_theme::{ActiveIjTheme as _, IjThemeKind};
use workspace::Workspace;

use crate::file_tab::FileTab;
use crate::session::save_all_task;
use crate::{Intelicraft, search_files, windows};

/// The application's name in the About dialog.
pub const PRODUCT_NAME: &str = "Intelicraft";

/// IntelliJ's keymap reference card, which IntelliJ IDEA Community opens
/// for Help › Keyboard Shortcuts PDF (`IntelliJIdeaExternalResourceUrls`).
/// Intelicraft uses IntelliJ's keymaps, so the card applies.
pub const KEYBOARD_SHORTCUTS_PDF: &str = if cfg!(target_os = "macos") {
    "https://www.jetbrains.com/idea/docs/IntelliJIDEA_ReferenceCardForMac.pdf"
} else {
    "https://www.jetbrains.com/idea/docs/IntelliJIDEA_ReferenceCard.pdf"
};

pub(crate) fn register(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    if registry.spec("Help.KeymapReference").is_none() {
        registry.register(ActionSpec::new(
            "Help.KeymapReference",
            "Keyboard Shortcuts PDF",
        ));
    }
    registry.on_run("Exit", exit);
    registry.on_run("CloseProject", close_project);
    registry.on_run("NewProject", |window, cx| {
        windows::prompt_for_project(window, "Create", cx)
    });
    registry.on_run("Synchronize", reload_all_from_disk);
    registry.on_run("About", show_about);
    registry.register(ActionSpec::new("ViewAsTable", "View as Table…"));
    registry.on_run("ViewAsTable", crate::data_preview::show);
    registry.on_run("QuickChangeLookAndFeel", |_, cx| {
        let next = if cx.ij_theme().is_dark() {
            IjThemeKind::IslandsLight
        } else {
            IjThemeKind::IslandsDark
        };
        crate::choose_theme(next.id(), cx);
    });
    registry.on_toggle_state("ShowNavBar", |cx| {
        ij_ui::AppearanceOptions::get(cx).enabled(ij_ui::AppearanceOption::NavigationBar)
    });
    registry.on_run("ShowNavBar", |_, cx| {
        let mut user = settings::SettingsStore::global(cx).settings().clone();
        let option = ij_ui::AppearanceOption::NavigationBar;
        let enabled = user.appearance.options.enabled(option);
        user.appearance.options.set(option, !enabled);
        if let Err(error) = settings::apply_settings(user, cx) {
            eprintln!("intelicraft: cannot save navigation bar setting: {error:#}");
        }
    });
    registry.on_run("HelpTopics", show_help);
    registry.on_run("ShowTips", show_tip);
    registry.on_run("ShowProjectStructureSettings", project_structure);
    registry.on_run("InvalidateCaches", invalidate_caches);
    registry.on_run("GotoTest", goto_test);
    registry.on_run("FileStructurePopup", |window, cx| {
        activate_tool(code_views::STRUCTURE_TOOL_WINDOW, window, cx);
    });
    registry.on_run("InspectCode", |window, cx| {
        activate_tool(code_views::PROBLEMS_TOOL_WINDOW, window, cx);
    });
    registry.on_run("Help.KeymapReference", |_, cx| {
        cx.open_url(KEYBOARD_SHORTCUTS_PDF)
    });
}

/// File › Exit: saves every project window's files, then quits.
fn exit(window: &mut Window, cx: &mut App) {
    let current = window.window_handle();
    let mut workspaces: Vec<Entity<Workspace>> =
        Workspace::for_window(window, cx).into_iter().collect();
    for handle in cx.windows() {
        if handle == current {
            continue;
        }
        if let Ok(Some(workspace)) =
            handle.update(cx, |_, window, cx| Workspace::for_window(window, cx))
        {
            workspaces.push(workspace);
        }
    }
    let saves: Vec<Task<()>> = workspaces
        .iter()
        .map(|workspace| save_all_task(workspace, cx))
        .collect();
    cx.spawn(async move |cx| {
        for save in saves {
            save.await;
        }
        cx.update(|cx| {
            if workspaces
                .iter()
                .all(|workspace| !workspace.read(cx).has_unsaved_changes(cx))
            {
                cx.quit();
            }
        });
    })
    .detach();
}

/// File › Close Project: saves the window's files, closes it, and shows
/// the Home window, as IntelliJ does.
fn close_project(window: &mut Window, cx: &mut App) {
    let Some(workspace) = Workspace::for_window(window, cx) else {
        return;
    };
    let handle = window.window_handle();
    let saved = save_all_task(&workspace, cx);
    cx.spawn(async move |cx| {
        saved.await;
        cx.update(|cx| {
            if workspace.read(cx).has_unsaved_changes(cx) {
                return;
            }
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            windows::open_welcome(cx).detach_and_log_err(cx);
        });
    })
    .detach();
}

/// File › Reload All from Disk (`Synchronize`): every editor without
/// unsaved changes takes its file's text from disk.
fn reload_all_from_disk(window: &mut Window, cx: &mut App) {
    let Some(workspace) = Workspace::for_window(window, cx) else {
        return;
    };
    let editors: Vec<_> = workspace
        .read(cx)
        .items(cx)
        .into_iter()
        .filter_map(|(_, item)| FileTab::of(item.as_ref()))
        .map(|tab| tab.read(cx).editor().clone())
        .collect();
    for editor in editors {
        editor.update(cx, |editor, cx| editor.reload_from_disk(window, cx));
    }
}

/// The About dialog's text: the product, its version and licence.
pub fn about_text() -> String {
    format!(
        "{PRODUCT_NAME} {}\n\nA Rust re-implementation of IntelliJ IDEA Community's New UI, built \
         on GPUI Kit.\n\nLicensed under the MIT or Apache-2.0 licence.",
        env!("CARGO_PKG_VERSION")
    )
}

/// Help › About.
fn show_about(window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, |alert, _, _| {
        alert
            .title(format!("About {PRODUCT_NAME}"))
            .description(about_text())
            .ok_text("Close")
            .on_ok(|_, _, _| true)
    });
}

fn activate_tool(id: &str, window: &mut Window, cx: &mut App) {
    if let Some(workspace) = Workspace::for_window(window, cx) {
        let manager = workspace.read(cx).tool_windows().clone();
        manager.update(cx, |manager, cx| manager.activate(id, window, cx));
    }
}

fn message(title: &'static str, text: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(title)
            .description(text.clone())
            .ok_text("Close")
            .on_ok(|_, _, _| true)
    });
}

fn show_help(window: &mut Window, cx: &mut App) {
    let topics = [
        ("GotoFile", "Open a project file"),
        ("GotoAction", "Search commands by name"),
        ("FindInPath", "Search across files"),
        ("RecentFiles", "Return to a recent file"),
        (
            "ShowSettings",
            "Configure the editor and keyboard shortcuts",
        ),
    ];
    let text = topics
        .iter()
        .map(|(id, topic)| {
            let keys = ij_ui::shortcut_text(id, cx)
                .or_else(|| actions::action_text(id, cx).map(|name| name.to_string()))
                .unwrap_or_else(|| (*id).into());
            format!("{topic}    {keys}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    message(
        "Intelicraft Help",
        format!(
            "Press Shift twice to search everywhere.\n\n{text}\n\nChoose Settings → Keymap to change a shortcut."
        ),
        window,
        cx,
    );
}

fn show_tip(window: &mut Window, cx: &mut App) {
    let tips = [
        "Press Shift twice to search files, symbols and actions together.",
        "Use Window → Split Right to keep two parts of a file in view.",
        "In Settings → Appearance, enable Sync with OS to switch themes automatically.",
        "Use Tools → Actions on Save in Settings to reformat code when you save.",
        "Use Navigate → Back to return to the position you left before a jump.",
        "Open View → Recent Files to return to an editor you closed.",
        "Use Edit → Macros to record a sequence of actions and play it back.",
    ];
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86400;
    message(
        "Tip of the Day",
        tips[days as usize % tips.len()].to_owned(),
        window,
        cx,
    );
}

fn project_structure(window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    let session = session.read(cx);
    let project = session.project().read(cx);
    let mut details = format!("{}\n{}", project.name(), project.root().display());
    if let Some(workspace) = session.run_controller().read(cx).cargo_workspace() {
        let packages = workspace
            .packages()
            .iter()
            .map(|package| package.name())
            .collect::<Vec<_>>();
        details.push_str(&format!(
            "\n\nCargo packages ({})\n{}",
            packages.len(),
            packages.join(", ")
        ));
    }
    details.push_str(&format!(
        "\n\n{} indexed files",
        search_files::project_files(project.root(), cx).len()
    ));
    if !project.excluded_roots().is_empty() {
        details.push_str("\n\nExcluded folders");
        for excluded in project.excluded_roots() {
            details.push_str(&format!("\n{}", excluded.display()));
        }
    }
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title("Project Structure")
            .description(details.clone())
            .show_cancel(true)
            .cancel_text("Close")
            .ok_text("Show Project")
            .on_ok(|_, window, cx| {
                window.defer(cx, |window, cx| {
                    activate_tool(crate::PROJECT_TOOL_WINDOW, window, cx)
                });
                true
            })
    });
}

fn invalidate_caches(window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        let session = session.clone();
        alert.title("Invalidate Caches?")
            .description("Refresh the project tree and rebuild the file search index from disk. Unsaved editor changes will be preserved.")
            .show_cancel(true).ok_text("Invalidate and Reindex")
            .on_ok(move |_, _, cx| {
                let project = session.read(cx).project().read(cx);
                let root = project.root().to_path_buf();
                let excluded = project.excluded_roots().to_vec();
                let vfs = project.vfs().clone();
                vfs.update(cx, |vfs, cx| vfs.set_excluded(excluded, cx));
                search_files::reindex(root, cx);
                true
            })
    });
}

/// Match common JS, Python, JVM, Go and Rust test naming conventions.
/// A test folder is also meaningful for mirrored trees, e.g. tests/parse.rs.
fn test_identity(path: &Path) -> Option<(&str, bool)> {
    let stem = path.file_stem()?.to_str()?;
    for suffix in [".test", ".spec", "_test", "_tests", "Tests", "Test", "Spec"] {
        if let Some(base) = stem.strip_suffix(suffix) {
            return Some((base, true));
        }
    }
    if let Some(base) = stem.strip_prefix("test_") {
        return Some((base, true));
    }
    let test = path
        .parent()?
        .iter()
        .any(|part| matches!(part.to_str(), Some("test" | "tests" | "__tests__")));
    Some((stem, test))
}

fn goto_test(window: &mut Window, cx: &mut App) {
    let Some(session) = Intelicraft::session(window.window_handle(), cx) else {
        return;
    };
    let Some(current) = crate::active_place(window, cx) else {
        message(
            "Go to Test",
            "Open a source file or test first.".into(),
            window,
            cx,
        );
        return;
    };
    let root = session.read(cx).root();
    let relative = current.path.strip_prefix(root).unwrap_or(&current.path);
    let Some((name, is_test)) = test_identity(relative) else {
        return;
    };
    let files = search_files::project_files(root, cx);
    let mut paths: Vec<_> = files
        .iter()
        .map(search::FileEntry::path)
        .filter(|path| {
            path.extension() == current.path.extension()
                && test_identity(path.strip_prefix(root).unwrap_or(path)) == Some((name, !is_test))
        })
        .collect();
    paths.sort_by_key(|path| {
        std::cmp::Reverse(
            path.components()
                .zip(current.path.components())
                .take_while(|(a, b)| a == b)
                .count(),
        )
    });
    let Some(path) = paths.first() else {
        message(
            "Go to Test",
            format!(
                "No matching {} for {} was found in the project index.",
                if is_test { "source file" } else { "test" },
                relative.display()
            ),
            window,
            cx,
        );
        return;
    };
    if paths.len() == 1 {
        editor::navigate(
            Some(current),
            &editor::Place {
                path: path.to_path_buf(),
                position: Default::default(),
            },
            window,
            cx,
        );
    } else {
        let size = window.viewport_size();
        let position = gpui_kit::point(size.width / 3., size.height / 5.);
        let root = root.to_path_buf();
        ij_ui::open_context_menu(position, window, cx, |mut menu, _, _| {
            for path in paths {
                let title = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .display()
                    .to_string();
                let place = editor::Place {
                    path: path.to_path_buf(),
                    position: Default::default(),
                };
                menu = menu.item(ij_ui::MenuItem::new(title).on_click(move |window, cx| {
                    editor::navigate(None, &place, window, cx);
                }));
            }
            menu
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_source_and_test_paths() {
        for (source, test) in [
            ("src/parse.rs", "tests/parse.rs"),
            ("lib/a.py", "test_a.py"),
            ("ui.ts", "ui.test.ts"),
            ("ui.js", "__tests__/ui.js"),
            ("A.java", "ATest.java"),
            ("a.go", "a_test.go"),
        ] {
            let (base, test_flag) = test_identity(Path::new(source)).unwrap();
            assert!(!test_flag);
            assert_eq!(test_identity(Path::new(test)), Some((base, true)));
        }
    }
}
