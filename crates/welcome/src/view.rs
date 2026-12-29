//! [`WelcomeView`]: the Home frame, a [`Workspace`] without a project.

use std::path::PathBuf;

use actions::RunAction;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, PathPromptOptions,
    Subscription, Window, div,
};
use ij_assets::icons;
use ij_theme::ActiveIjTheme as _;
use project::RecentProject;
use workspace::{
    PlaceholderToolWindow, ProjectInfo, ToolWindowAnchor, ToolWindowDescriptor, Workspace,
};

use crate::home::{HomeActions, HomeRequest};
use crate::projects::{PROJECTS_TOOL_WINDOW, ProjectsPanel};
use crate::{HOME_NAME, KEY_CONTEXT};

/// What the Home frame asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WelcomeEvent {
    /// Open the project at this folder: a recent project was clicked, or a
    /// folder was chosen after "Open".
    OpenProject(PathBuf),
    /// "New" was clicked.
    NewProject,
    /// "Open" was clicked. The view shows the folder prompt itself and
    /// emits [`Self::OpenProject`] with the choice; hosts may ignore this.
    OpenDialog,
    /// "Clone Repository" was clicked.
    GetFromVcs,
    /// Open this file: chosen after "Open File", or created by "New
    /// Markdown File".
    OpenFile(PathBuf),
    /// An action could not complete. Show the failure in the Home window.
    Error {
        title: &'static str,
        message: String,
    },
}

/// The Home frame (IntelliJ's "IntelliJ IDEA Home", which replaced the
/// Welcome dialog): the [`Workspace`] frame with the home widget in the
/// header, the "Projects and Files" tool window on the left, the quick
/// actions in the editor island, and the product name in the status bar.
pub struct WelcomeView {
    workspace: Entity<Workspace>,
    projects: Entity<ProjectsPanel>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WelcomeEvent> for WelcomeView {}

impl Focusable for WelcomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The folder the Home frame stands for: the user's home folder, as
/// IntelliJ names its frame after the home screen. It only picks the
/// header's color.
fn home_root() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

impl WelcomeView {
    /// The Home frame.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let projects = cx.new(|cx| ProjectsPanel::new(window, cx));
        let actions = cx.new(HomeActions::new);
        let workspace = cx
            .new(|cx| Workspace::new(ProjectInfo::home(HOME_NAME, home_root()), None, window, cx));
        let weight = cx.ij_tokens().welcome().home_projects_weight();
        workspace.update(cx, |workspace, cx| {
            let panel = projects.clone();
            let focus = projects.read(cx).focus_handle(cx);
            workspace.register_tool_window(
                ToolWindowDescriptor::new(
                    PROJECTS_TOOL_WINDOW,
                    PROJECTS_TOOL_WINDOW,
                    icons::toolwindows::PROJECT,
                    ToolWindowAnchor::Left,
                    move |_, _| panel.clone().into(),
                )
                .own_header(true)
                .focus_target(focus)
                .default_visible(true),
                window,
                cx,
            );
            for descriptor in placeholder_tool_windows() {
                workspace.register_tool_window(descriptor, window, cx);
            }
            workspace.tool_windows().update(cx, |manager, cx| {
                manager.set_weight(ToolWindowAnchor::Left, weight, cx);
                manager.activate(PROJECTS_TOOL_WINDOW, window, cx);
            });
            workspace.set_empty_editor(Some(actions.clone().into()), cx);
        });
        let subscriptions = vec![
            cx.subscribe(&projects, |this, _, event: &WelcomeEvent, cx| match event {
                WelcomeEvent::OpenDialog => this.open_prompt(cx),
                event => cx.emit(event.clone()),
            }),
            cx.subscribe(
                &actions,
                |this, _, request: &HomeRequest, cx| match request {
                    HomeRequest::OpenFile => this.prompt_for_open(false, cx),
                    HomeRequest::NewMarkdownFile => this.new_markdown_file(cx),
                },
            ),
        ];
        Self {
            workspace,
            projects,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The frame.
    pub fn workspace(&self) -> &Entity<Workspace> {
        &self.workspace
    }

    /// The recent projects matching the search, most recent first.
    pub fn visible_projects(&self, cx: &App) -> Vec<RecentProject> {
        self.projects.read(cx).visible_projects(cx)
    }

    /// Shows the folder prompt and emits [`WelcomeEvent::OpenProject`] with
    /// the chosen folder.
    pub fn open_prompt(&mut self, cx: &mut Context<Self>) {
        cx.emit(WelcomeEvent::OpenDialog);
        self.prompt_for_open(true, cx);
    }

    fn prompt_for_open(&mut self, folder: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let event = match chosen.await {
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    if folder {
                        WelcomeEvent::OpenProject(path)
                    } else {
                        WelcomeEvent::OpenFile(path)
                    }
                }
                Ok(Err(error)) => WelcomeEvent::Error {
                    title: "Cannot open the file picker",
                    message: format!("{error:#}"),
                },
                Ok(Ok(None)) | Err(_) => return,
            };
            let _ = this.update(cx, |_, cx| cx.emit(event));
        })
        .detach();
    }

    /// Asks where to save a new Markdown file, creates it empty, and emits
    /// [`WelcomeEvent::OpenFile`] for it.
    fn new_markdown_file(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_new_path(&home_root(), Some("untitled.md"));
        cx.spawn(async move |this, cx| {
            let event = match chosen.await {
                Ok(Ok(Some(path))) => {
                    let file = path.clone();
                    match cx
                        .background_spawn(async move { std::fs::write(file, "") })
                        .await
                    {
                        Ok(()) => WelcomeEvent::OpenFile(path),
                        Err(error) => WelcomeEvent::Error {
                            title: "Cannot create the Markdown file",
                            message: format!("{}: {error}", path.display()),
                        },
                    }
                }
                Ok(Err(error)) => WelcomeEvent::Error {
                    title: "Cannot open the file picker",
                    message: format!("{error:#}"),
                },
                Ok(Ok(None)) | Err(_) => return,
            };
            let _ = this.update(cx, |_, cx| cx.emit(event));
        })
        .detach();
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "NewProject" => cx.emit(WelcomeEvent::NewProject),
            "OpenFile" => self.open_prompt(cx),
            "Vcs.VcsClone" => cx.emit(WelcomeEvent::GetFromVcs),
            "ManageRecentProjects" => {
                let search = self.projects.read(cx).search().clone();
                search.update(cx, |search, cx| search.focus(window, cx));
            }
            _ => cx.propagate(),
        }
    }
}

/// The tool windows the Home frame's stripes show, as IntelliJ's do, with
/// placeholder content until their features exist.
fn placeholder_tool_windows() -> Vec<ToolWindowDescriptor> {
    let placeholder = |id: &'static str, icon, anchor, text: &'static str| {
        ToolWindowDescriptor::new(id, id, icon, anchor, PlaceholderToolWindow::factory(text))
    };
    vec![
        placeholder(
            "Structure",
            icons::toolwindows::STRUCTURE,
            ToolWindowAnchor::Left,
            "Nothing to show",
        ),
        placeholder(
            "Services",
            icons::toolwindows::SERVICES,
            ToolWindowAnchor::Bottom,
            "No services",
        ),
        placeholder(
            "Terminal",
            icons::file_types::SHELL,
            ToolWindowAnchor::Bottom,
            "The terminal is coming",
        ),
        placeholder(
            "Problems",
            icons::toolwindows::PROBLEMS,
            ToolWindowAnchor::Bottom,
            "No problems",
        ),
        placeholder(
            "Notifications",
            icons::toolwindows::NOTIFICATIONS,
            ToolWindowAnchor::Right,
            "No notifications",
        ),
    ]
}

impl Render for WelcomeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("welcome")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .child(self.workspace.clone())
    }
}
