//! The File and Help menu commands the application owns: Exit, Close
//! Project, New Project, Reload All from Disk, About and Keyboard Shortcuts
//! PDF.

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Entity, Task, TaskExt as _, Window};
use workspace::Workspace;

use crate::file_tab::FileTab;
use crate::session::save_all_task;
use crate::windows;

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
