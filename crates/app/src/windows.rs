//! The application's windows: project windows and the Welcome window.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, PathPromptOptions, SharedString, Task,
    TaskExt as _,
};
use plugin_host::{Notification, NotificationKind};
use project::RecentProjects;
use welcome::{WelcomeEvent, WelcomeView};
use workspace::{ProjectInfo, Workspace};

use crate::file_tab::TabProject;
use crate::session::ProjectSession;
use crate::window_placement::WindowPlacement;
use crate::{Intelicraft, Window};

/// The branch checked out at `root`, read from `.git/HEAD`.
fn git_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git").join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

fn project_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled".to_owned())
}

/// Builds the root view of a project window for the folder `root`: the
/// [`Workspace`] with its saved layout and tabs, the [`ProjectSession`]
/// (Project tool window, status bar, language servers), and the plugins'
/// contributions. Call it from a window's build closure.
pub fn project_workspace(root: &Path, window: &mut Window, cx: &mut App) -> Entity<Workspace> {
    settings::observe_appearance(window);
    let handle = window.window_handle();
    let name = project_name(root);
    // Restored tabs are built while the workspace is; they ask for this.
    Intelicraft::set_window_project(handle, TabProject::new(name.clone(), root), cx);

    // No run configuration: the Run widget offers the current file, as in a
    // project IntelliJ has no run configurations for.
    let mut info = ProjectInfo::new(name.clone(), root);
    if let Some(branch) = git_branch(root) {
        info = info.branch(branch);
    }
    let store = Intelicraft::storage(cx).layout_store(root);
    let workspace = cx.new(|cx| Workspace::new(info, store, window, cx));
    let session = cx.new(|cx| ProjectSession::new(&workspace, root.to_path_buf(), window, cx));
    Intelicraft::set_session(handle, session, cx);
    cx.observe_release(&workspace, move |_, cx| {
        Intelicraft::forget_window(handle, cx);
    })
    .detach();

    if let Some(plugins) = Intelicraft::plugins(cx) {
        plugins.bridge().update(cx, |bridge, cx| {
            bridge.attach_workspace(&workspace, window, cx);
        });
        let project_root = root.to_path_buf();
        plugins.manager().update(cx, |manager, _| {
            manager.set_project_root(Some(project_root));
        });
    }
    window.set_window_title(&format!("{name} \u{2013} Intelicraft"));
    workspace
}

/// Opens the folder `root` as a project in a new window, at the bounds the
/// project's window last had, and records it in the recent projects. A
/// project that is already open gets its window activated instead.
pub fn open_project(
    root: impl Into<PathBuf>,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<Workspace>)>> {
    let root: PathBuf = root.into();
    let root = root.canonicalize().unwrap_or(root);
    if let Some(window) = Intelicraft::window_of(&root, cx)
        && let Ok(Some(workspace)) = window.update(cx, |_, window, cx| {
            window.activate_window();
            Workspace::for_window(window, cx)
        })
    {
        return Task::ready(Ok((window, workspace)));
    }
    RecentProjects::opened(&root, project_name(&root), cx);

    let mut options = workspace::window_options(cx);
    let placement = Intelicraft::storage(cx)
        .window_placement_file(&root)
        .and_then(|file| WindowPlacement::load(&file))
        .and_then(|placement| placement.window_bounds());
    if let Some(bounds) = placement {
        options.window_bounds = Some(bounds);
    }
    gpui_kit::open_window(options, cx, move |window, cx| {
        project_workspace(&root, window, cx)
    })
}

/// Both Open and New Project use the folder picker until a project wizard is available.
pub(crate) fn prompt_for_project(window: &mut Window, prompt: &'static str, cx: &mut App) {
    pick_project_folder(window.window_handle(), prompt, cx, |path, cx| {
        open_project(path, cx).detach_and_log_err(cx);
    });
}

fn pick_project_folder(
    source: AnyWindowHandle,
    prompt: &'static str,
    cx: &mut App,
    then: impl FnOnce(PathBuf, &mut App) + 'static,
) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(prompt.into()),
    });
    cx.spawn(async move |cx| match chosen.await {
        Ok(Ok(Some(paths))) => {
            if let Some(path) = paths.into_iter().next() {
                cx.update(|cx| then(path, cx));
            }
        }
        Ok(Err(error)) => {
            let _ = source.update(cx, |_, window, cx| {
                notify(
                    window,
                    NotificationKind::Error,
                    "Cannot open the folder picker",
                    format!("{error:#}"),
                    cx,
                );
            });
        }
        Ok(Ok(None)) | Err(_) => {}
    })
    .detach();
}

/// Opens the Home window (Intelicraft Home), a normal frame of the project
/// window's size, as IntelliJ opens its Home. Choosing a project there opens
/// its window and closes the Home window, as IntelliJ does.
pub fn open_welcome(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<WelcomeView>)>> {
    let options = workspace::window_options(cx);
    gpui_kit::open_window(options, cx, |window, cx| {
        settings::observe_appearance(window);
        window.set_window_title(welcome::HOME_NAME);
        let handle = window.window_handle();
        let view = cx.new(|cx| WelcomeView::new(window, cx));
        cx.subscribe(&view, move |_, event: &WelcomeEvent, cx| {
            on_welcome_event(handle, event, cx);
        })
        .detach();
        let focus = gpui_kit::Focusable::focus_handle(view.read(cx), cx);
        window.focus(&focus, cx);
        view
    })
}

fn on_welcome_event(welcome: AnyWindowHandle, event: &WelcomeEvent, cx: &mut App) {
    match event {
        WelcomeEvent::OpenProject(path) => {
            let opened = open_project(path.clone(), cx);
            // The Welcome window closes once the project window exists, so
            // the application is never without a window.
            cx.spawn(async move |cx| match opened.await {
                Ok(_) => {
                    let _ = welcome.update(cx, |_, window, _| window.remove_window());
                }
                Err(error) => {
                    let _ = welcome.update(cx, |_, window, cx| {
                        notify(
                            window,
                            NotificationKind::Error,
                            "Cannot open the project",
                            format!("{error:#}"),
                            cx,
                        );
                    });
                }
            })
            .detach();
        }
        // There is no project wizard yet: a new project is a folder the
        // user picks or creates in the prompt.
        WelcomeEvent::NewProject => pick_project_folder(welcome, "Create", cx, move |path, cx| {
            on_welcome_event(welcome, &WelcomeEvent::OpenProject(path), cx);
        }),
        // A file opens in a window for its folder.
        WelcomeEvent::OpenFile(path) => {
            let Some(folder) = path.parent().map(Path::to_path_buf) else {
                return;
            };
            let file = path.clone();
            let opened = open_project(folder, cx);
            cx.spawn(async move |cx| {
                if let Ok((window, workspace)) = opened.await {
                    let _ = window.update(cx, |_, window, cx| {
                        crate::open_file(&workspace, &file, window, cx);
                    });
                    let _ = welcome.update(cx, |_, window, _| window.remove_window());
                }
            })
            .detach();
        }
        WelcomeEvent::Error { title, message } => {
            let (title, message) = (*title, message.clone());
            cx.defer(move |cx| {
                let _ = welcome.update(cx, |_, window, cx| {
                    notify(window, NotificationKind::Error, title, message, cx);
                });
            });
        }
        WelcomeEvent::GetFromVcs => {
            // Deferred: the event arrives while the Welcome window updates.
            cx.defer(move |cx| {
                let _ = welcome.update(cx, |_, window, cx| {
                    notify(
                        window,
                        NotificationKind::Information,
                        "Get from VCS is not available yet",
                        "Clone the repository in a terminal, then open its folder.",
                        cx,
                    );
                });
            });
        }
        _ => {}
    }
}

fn notify(
    window: &mut Window,
    kind: NotificationKind,
    title: &'static str,
    body: impl Into<SharedString>,
    cx: &mut App,
) {
    let notification = Notification::new(kind, title, body);
    let balloon = plugin_ui::plugin_balloon(title.into(), &notification, cx);
    let record = plugin_ui::plugin_notification_record(&notification);
    workspace::notify_with_balloon(window, record, balloon, cx);
}
