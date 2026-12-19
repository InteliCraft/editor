//! [`ProjectsPanel`]: the "Projects and Files" tool window of the Home
//! frame (`WelcomeScreenLeftPanel`): Open, New and Clone Repository, the
//! project search, and the recent projects with their branches.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Role,
    SharedString, Subscription, TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, EmptyState, ToolWindowHeader};
use project::{RecentProject, RecentProjects, location_text};

use crate::WelcomeEvent;
use crate::widgets::{PanelButton, ProjectAvatar};

/// The tool window's id and title (`welcome.screen.project.view.title`).
pub const PROJECTS_TOOL_WINDOW: &str = "Projects and Files";

/// The left panel of the Home frame.
pub struct ProjectsPanel {
    focus: FocusHandle,
    search: Entity<InputState>,
    query: SharedString,
    /// The branch checked out in each recent project, read off the UI
    /// thread.
    branches: HashMap<PathBuf, SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WelcomeEvent> for ProjectsPanel {}

impl Focusable for ProjectsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The branch checked out at `root`, from `.git/HEAD`.
fn git_branch(root: &Path) -> Option<SharedString> {
    let head = std::fs::read_to_string(root.join(".git").join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(|branch| SharedString::from(branch.to_owned()))
}

impl ProjectsPanel {
    /// The panel over the [`RecentProjects`] global.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let subscriptions = vec![
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.query = search.read(cx).value();
                    cx.notify();
                }
            }),
            cx.observe_global::<RecentProjects>(|this, cx| this.read_branches(cx)),
        ];
        let mut this = Self {
            focus: cx.focus_handle(),
            search,
            query: SharedString::default(),
            branches: HashMap::new(),
            _subscriptions: subscriptions,
        };
        this.read_branches(cx);
        this
    }

    /// The search field.
    pub fn search(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The recent projects matching the search, most recent first.
    pub fn visible_projects(&self, cx: &App) -> Vec<RecentProject> {
        let query = self.query.to_lowercase();
        RecentProjects::global(cx)
            .projects()
            .iter()
            .filter(|project| {
                query.is_empty()
                    || project.name().to_lowercase().contains(&query)
                    || project
                        .path()
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect()
    }

    /// Reads every recent project's branch on the background executor.
    fn read_branches(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = RecentProjects::global(cx)
            .projects()
            .iter()
            .map(|project| project.path().to_path_buf())
            .collect();
        let task = cx.background_spawn(async move {
            roots
                .into_iter()
                .filter_map(|root| git_branch(&root).map(|branch| (root, branch)))
                .collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |this, cx| {
            let branches = task.await;
            this.update(cx, |this, cx| {
                this.branches = branches;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The header shows its actions while the tool window is active.
        let active = self.focus.contains_focused(window, cx);
        // The line is the header's last pixel row, as in IntelliJ.
        let line = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(ij_px_f(1., cx))
            .bg(cx.ij_tokens().tool_window().header_border_color());
        div()
            .relative()
            .flex_none()
            .child(
                ToolWindowHeader::new(
                    "tool-window-header-projects-and-files",
                    PROJECTS_TOOL_WINDOW,
                )
                .title_dropdown(true)
                .active(active)
                .action(
                    ActionButton::new("projects-and-files-options", icons::general::MORE_VERTICAL)
                        .tooltip("Options"),
                )
                .action(
                    ActionButton::new("projects-and-files-hide", icons::general::HIDE)
                        .tooltip("Hide")
                        .action("HideActiveWindow"),
                ),
            )
            .child(line)
    }

    fn render_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let insets = welcome.home_buttons_insets();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(welcome.home_button_gap(), cx))
            .child(
                PanelButton::new("welcome-open", icons::nodes::FOLDER, "Open")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::OpenDialog))),
            )
            .child(
                PanelButton::new("welcome-new-project", icons::general::ADD, "New")
                    .dropdown()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::NewProject))),
            )
            .child(
                PanelButton::new(
                    "welcome-get-from-vcs",
                    icons::toolwindows::VCS,
                    "Clone Repository",
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::GetFromVcs))),
            )
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(welcome.home_search_height(), cx))
            .pl(ij_px(welcome.home_search_inset(), cx))
            .pr(ij_px(welcome.home_buttons_insets().right, cx))
            .gap(ij_px(welcome.home_search_icon_gap(), cx))
            .border_t(ij_px_f(1., cx))
            .border_b(ij_px_f(1., cx))
            .border_color(welcome.home_separator_color())
            .child(IjIcon::new(icons::general::SEARCH))
            .child(
                Input::new(&self.search)
                    .id("welcome-search")
                    .appearance(false)
                    .flex_1()
                    .px_0()
                    .text_size(ij_px(UI_FONT_SIZE, cx)),
            )
    }

    fn project_row(&self, project: RecentProject, cx: &mut Context<Self>) -> AnyElement {
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let path = project.path().to_path_buf();
        let id = SharedString::from(format!("recent-project:{}", path.display()));
        let branch = self.branches.get(&path).cloned();
        let remove_path = path.clone();
        let line = ij_px(welcome.home_project_line_height(), cx);
        let avatar_offset = (welcome.home_project_line_height() - welcome.home_avatar_size()) / 2;
        div()
            .id(id)
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(project.name().to_owned()))
            .flex()
            .flex_row()
            .items_start()
            .flex_none()
            .pl(ij_px(welcome.home_project_inset(), cx))
            .pr(ij_px(welcome.home_buttons_insets().right / 3, cx))
            .gap(ij_px(welcome.home_avatar_gap(), cx))
            .hover(|style| style.bg(welcome.project_hover_background()))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(WelcomeEvent::OpenProject(path.clone()));
            }))
            .child(
                div()
                    .flex_none()
                    .pt(ij_px(avatar_offset.max(0), cx))
                    .child(ProjectAvatar::new(
                        project.initials(),
                        project.color_index(),
                        welcome.home_avatar_size(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .line_height(line)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(project.name().to_owned())),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(text.info_foreground())
                            .child(location_text(project.path())),
                    )
                    .when_some(branch, |this, branch| {
                        this.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ij_px(welcome.home_branch_gap(), cx))
                                .text_color(text.info_foreground())
                                .child(IjIcon::new(icons::toolwindows::VCS))
                                .child(branch),
                        )
                    }),
            )
            .context_menu(move |menu, _, _| {
                let path = remove_path.clone();
                menu.item(PopupMenuItem::new("Remove from Recent Projects…").on_click(
                    move |_, _, cx| {
                        let path = path.clone();
                        RecentProjects::update_global(cx, |list| list.remove(&path));
                    },
                ))
            })
            .into_any_element()
    }
}

impl Render for ProjectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let projects = self.visible_projects(cx);
        let nothing_recent = RecentProjects::global(cx).projects().is_empty();
        // No recent projects: IntelliJ's empty Projects tab
        // (`EmptyStateProjectsPanel`); a search without matches: "Nothing
        // to show".
        let empty_state = if nothing_recent {
            Some(
                EmptyState::new("welcome-empty-state")
                    .title("No recent projects")
                    .line("Create a new project to start from scratch.")
                    .line("Open existing project from disk or version control."),
            )
        } else if projects.is_empty() {
            Some(EmptyState::new("welcome-empty-state").line("Nothing to show"))
        } else {
            None
        };
        div()
            .id("projects-and-files")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .child(self.render_header(window, cx))
            .child(self.render_buttons(cx))
            .child(
                div()
                    .flex_none()
                    .h(ij_px(welcome.home_separator_top_gap(), cx)),
            )
            .child(self.render_search(cx))
            .child(
                div()
                    .id("welcome-recent-projects")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(ij_px(welcome.home_list_top_gap(), cx))
                    .gap(ij_px(welcome.home_project_gap(), cx))
                    .when_some(empty_state, |this, state| this.child(state))
                    .children(
                        projects
                            .into_iter()
                            .map(|project| self.project_row(project, cx)),
                    ),
            )
    }
}
