//! [`WelcomeView`]: the welcome frame's content.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use actions::RunAction;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Theme};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, PathPromptOptions, Role, SharedString, Subscription, TestSupportExt as _, Window,
    div, px,
};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, IjThemeKind, ij_px, ij_radius};
use ij_ui::SearchField;
use project::{RecentProject, RecentProjects, location_text};

use crate::widgets::{LargeAction, ProductMark, ProjectAvatar, PushButton, ui_font};
use crate::{KEY_CONTEXT, WelcomePluginsSlot};

/// The product name shown in the side panel and the empty state.
const PRODUCT_NAME: &str = "Intelicraft";

/// `UIUtil.getStandardFontSizes()`, the IDE font sizes offered.
const FONT_SIZES: &[&str] = &[
    "8", "9", "10", "11", "12", "13", "14", "15", "16", "18", "20", "24", "28", "36",
];

/// A page of the Welcome screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WelcomeTab {
    /// Recent projects and the New / Open / Get from VCS buttons.
    #[default]
    Projects,
    /// Theme and IDE font.
    Customize,
    /// Installed plugins, from [`WelcomePluginsSlot`].
    Plugins,
    /// Learning resources.
    Learn,
}

impl WelcomeTab {
    /// Every page, in navigation order.
    pub const ALL: [Self; 4] = [Self::Projects, Self::Customize, Self::Plugins, Self::Learn];

    /// The navigation label (`welcome.screen.*.title`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Customize => "Customize",
            Self::Plugins => "Plugins",
            Self::Learn => "Learn",
        }
    }
}

/// What the Welcome screen asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WelcomeEvent {
    /// Open the project at this folder: a recent project was clicked, or a
    /// folder was chosen after "Open".
    OpenProject(PathBuf),
    /// "New Project" was clicked.
    NewProject,
    /// "Open" was clicked. The view shows the folder prompt itself and
    /// emits [`Self::OpenProject`] with the choice; hosts may ignore this.
    OpenDialog,
    /// "Get from VCS" was clicked.
    GetFromVcs,
}

type ThemeSelect = SelectState<Vec<&'static str>>;
type FontSelect = SelectState<Vec<&'static str>>;

/// The Welcome screen: a side panel with the product name and the page
/// navigation, and the selected page.
pub struct WelcomeView {
    tab: WelcomeTab,
    search: Entity<InputState>,
    query: SharedString,
    theme_select: Entity<ThemeSelect>,
    font_select: Entity<FontSelect>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WelcomeEvent> for WelcomeView {}

impl Focusable for WelcomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WelcomeView {
    /// The Welcome screen on its Projects page.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let themes: Vec<&'static str> = IjThemeKind::ALL.iter().map(|kind| kind.id()).collect();
        let active = IjThemeKind::ALL
            .iter()
            .position(|kind| *kind == cx.ij_theme().kind())
            .unwrap_or(0);
        let theme_select =
            cx.new(|cx| SelectState::new(themes, Some(IndexPath::new(active)), window, cx));
        let current_size = f32::from(Theme::global(cx).font_size).round().to_string();
        let font_ix = FONT_SIZES.iter().position(|size| *size == current_size);
        let font_select = cx.new(|cx| {
            SelectState::new(FONT_SIZES.to_vec(), font_ix.map(IndexPath::new), window, cx)
        });
        let subscriptions = vec![
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.query = search.read(cx).value();
                    cx.notify();
                }
            }),
            cx.subscribe(
                &theme_select,
                |_, _, event: &SelectEvent<Vec<&'static str>>, cx| {
                    let SelectEvent::Confirm(Some(id)) = event else {
                        return;
                    };
                    if let Some(kind) = IjThemeKind::ALL.into_iter().find(|kind| kind.id() == *id) {
                        ij_theme::set_active(kind, cx);
                    }
                },
            ),
            cx.subscribe(
                &font_select,
                |_, _, event: &SelectEvent<Vec<&'static str>>, cx| {
                    if let SelectEvent::Confirm(Some(size)) = event
                        && let Ok(size) = size.parse::<f32>()
                    {
                        set_ide_font_size(size, cx);
                    }
                },
            ),
            cx.observe_global::<RecentProjects>(|_, cx| cx.notify()),
        ];
        Self {
            tab: WelcomeTab::Projects,
            search,
            query: SharedString::default(),
            theme_select,
            font_select,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The page shown.
    pub fn tab(&self) -> WelcomeTab {
        self.tab
    }

    /// Shows `tab`.
    pub fn set_tab(&mut self, tab: WelcomeTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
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

    /// Shows the folder prompt and emits [`WelcomeEvent::OpenProject`] with
    /// the chosen folder.
    pub fn open_prompt(&mut self, cx: &mut Context<Self>) {
        cx.emit(WelcomeEvent::OpenDialog);
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |_, cx| cx.emit(WelcomeEvent::OpenProject(path)))
                    .ok();
            }
        })
        .detach();
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "NewProject" => cx.emit(WelcomeEvent::NewProject),
            "OpenFile" => self.open_prompt(cx),
            "Vcs.VcsClone" => cx.emit(WelcomeEvent::GetFromVcs),
            "ManageRecentProjects" => {
                self.set_tab(WelcomeTab::Projects, cx);
                self.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }
            _ => cx.propagate(),
        }
    }

    fn side_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let tree = *cx.ij_tokens().tree();
        let text = *cx.ij_tokens().text();
        let logo = welcome.logo_insets();
        let title = welcome.title_insets();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .pt(ij_px(logo.top, cx))
                    .pb(ij_px(logo.bottom, cx))
                    .pl(ij_px(logo.left, cx))
                    .child(ProductMark::new(welcome.logo_size())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .pl(ij_px(title.left, cx))
                    .pr(ij_px(title.right, cx))
                    .child(PRODUCT_NAME)
                    .child(
                        div()
                            .text_size(ui_font(welcome.version_font_size_offset(), cx))
                            .text_color(text.info_foreground())
                            .child(env!("CARGO_PKG_VERSION")),
                    ),
            );
        let nav = WelcomeTab::ALL.into_iter().map(|tab| {
            let selected = tab == self.tab;
            div()
                .id(SharedString::from(format!("welcome-tab-{}", tab.label())))
                .test_support()
                .role(Role::Tab)
                .aria_label(tab.label())
                .aria_selected(selected)
                .flex()
                .items_center()
                .py(ij_px(welcome.nav_item_vertical_inset(), cx))
                .pl(ij_px(tree.renderer_padding(), cx))
                .rounded(ij_radius(tree.selection_arc(), cx))
                .when(selected, |this| {
                    this.bg(tree.selection_background())
                        .text_color(tree.selection_foreground())
                })
                .when(!selected, |this| {
                    this.hover(|style| style.bg(tree.hover_background()))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                .child(tab.label())
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(ij_px(welcome.side_panel_width(), cx))
            .bg(welcome.side_panel_background())
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pl(ij_px(welcome.nav_left_inset(), cx))
                    .pr(ij_px(tree.content_insets().right, cx))
                    .children(nav),
            )
    }

    fn projects_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let projects = self.visible_projects(cx);
        let nothing_recent = RecentProjects::global(cx).projects().is_empty();
        if nothing_recent {
            return self.empty_state(cx).into_any_element();
        }
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let insets = welcome.content_insets();
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(welcome.toolbar_button_gap(), cx))
            .pb(ij_px(welcome.search_bottom_gap(), cx))
            .border_b_1()
            .border_color(welcome.separator_color())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SearchField::new(&self.search)),
            )
            .child(
                PushButton::new("welcome-new-project", "New Project")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::NewProject))),
            )
            .child(
                PushButton::new("welcome-open", "Open")
                    .on_click(cx.listener(|this, _, _, cx| this.open_prompt(cx))),
            )
            .child(
                PushButton::new("welcome-get-from-vcs", "Get from VCS")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::GetFromVcs))),
            );
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        let list = div()
            .id("welcome-recent-projects")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt(ij_px(welcome.list_top_gap(), cx))
            .when(projects.is_empty(), |this| {
                this.items_center()
                    .justify_center()
                    .text_color(text.info_foreground())
                    .child("Nothing to show")
            })
            .children(
                projects
                    .into_iter()
                    .map(|project| self.project_row(project, now, cx)),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .child(toolbar)
            .child(list)
            .into_any_element()
    }

    fn project_row(&self, project: RecentProject, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let icon = welcome.project_icon_insets();
        let path = project.path().to_path_buf();
        let id = SharedString::from(format!("recent-project:{}", path.display()));
        let remove_path = path.clone();
        div()
            .id(id)
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(project.name().to_owned()))
            .flex()
            .flex_row()
            .items_start()
            .flex_none()
            .p(ij_px(welcome.project_row_inset(), cx))
            .rounded(ij_radius(welcome.project_row_arc(), cx))
            .hover(|style| style.bg(welcome.project_hover_background()))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(WelcomeEvent::OpenProject(path.clone()));
            }))
            .child(
                div()
                    .flex_none()
                    .pt(ij_px(icon.top, cx))
                    .pl(ij_px(icon.left, cx))
                    .pr(ij_px(icon.right, cx))
                    .pb(ij_px(icon.bottom, cx))
                    .child(ProjectAvatar::new(
                        project.initials(),
                        project.color_index(),
                        welcome.project_icon_size(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .p(ij_px(welcome.project_text_inset(), cx))
                    .gap(ij_px(welcome.project_text_gap(), cx))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(project.name().to_owned())),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(text.info_foreground())
                            .child(location_text(project.path())),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .p(ij_px(welcome.project_text_inset(), cx))
                    .text_color(text.info_foreground())
                    .whitespace_nowrap()
                    .child(last_opened_text(project.last_opened(), now)),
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

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let title = welcome.empty_title_insets();
        let comment = |line: &'static str| {
            div()
                .pb(ij_px(welcome.empty_comment_gap(), cx))
                .text_color(text.info_foreground())
                .child(line)
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .child(
                div()
                    .pt(ij_px(title.top, cx))
                    .pb(ij_px(title.bottom, cx))
                    .text_size(ui_font(welcome.empty_title_font_size_offset(), cx))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("Welcome to {PRODUCT_NAME}")),
            )
            .child(comment("Create a new project to start from scratch."))
            .child(comment(
                "Open existing project from disk or version control.",
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .p(ij_px(welcome.empty_actions_gap(), cx))
                    .child(
                        LargeAction::new(
                            "welcome-empty-new-project",
                            icons::welcome::CREATE_NEW_PROJECT_TAB,
                            "New Project",
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::NewProject))),
                    )
                    .child(
                        LargeAction::new("welcome-empty-open", icons::welcome::OPEN, "Open")
                            .on_click(cx.listener(|this, _, _, cx| this.open_prompt(cx))),
                    )
                    .child(
                        LargeAction::new(
                            "welcome-empty-get-from-vcs",
                            icons::welcome::FROM_VCS_TAB,
                            "Get from VCS",
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::GetFromVcs))),
                    ),
            )
    }

    fn page_header(title: &'static str, cx: &App) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        div()
            .text_size(ui_font(welcome.customize_header_font_size_offset(), cx))
            .font_weight(FontWeight::BOLD)
            .child(title)
    }

    fn page(&self, cx: &App) -> gpui_kit::Div {
        let welcome = *cx.ij_tokens().welcome();
        let insets = welcome.customize_insets();
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(ij_px(welcome.dsl_row_gap(), cx))
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
    }

    fn customize_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let welcome = *cx.ij_tokens().welcome();
        let row = |label: &'static str, control: AnyElement, cx: &App| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(welcome.dsl_label_gap(), cx))
                .child(label)
                .child(control)
        };
        let select_width = ij_px(welcome.side_panel_width(), cx);
        self.page(cx)
            .child(Self::page_header("Appearance", cx))
            .child(row(
                "Theme:",
                div()
                    .w(select_width)
                    .child(Select::new(&self.theme_select).id("welcome-theme"))
                    .into_any_element(),
                cx,
            ))
            .child(div().h(ij_px(welcome.dsl_group_gap(), cx)))
            .child(Self::page_header("Accessibility", cx))
            .child(row(
                "IDE font:",
                div()
                    .w(select_width / 2.)
                    .child(Select::new(&self.font_select).id("welcome-font-size"))
                    .into_any_element(),
                cx,
            ))
            .into_any_element()
    }

    fn plugins_page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let text = *cx.ij_tokens().text();
        let content = match WelcomePluginsSlot::get(cx) {
            Some(slot) => slot.build(window, cx),
            None => div()
                .text_color(text.info_foreground())
                .child("No plugins installed")
                .into_any_element(),
        };
        self.page(cx)
            .child(Self::page_header("Installed", cx))
            .child(content)
            .into_any_element()
    }

    fn learn_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = *cx.ij_tokens().text();
        self.page(cx)
            .child(Self::page_header("Learn Intelicraft", cx))
            .child(div().text_color(text.info_foreground()).child(
                "Shortcuts follow the IntelliJ IDEA keymap. Press Ctrl+Shift+A to find any action.",
            ))
            .into_any_element()
    }
}

/// Sets the UI font size, the application zoom (the component theme's base
/// font size, which `ij_theme::scale` reads), and redraws every window.
fn set_ide_font_size(size: f32, cx: &mut App) {
    // A user setting, not a design metric: the one place a size is not a
    // token.
    Theme::update(cx, |theme| theme.font_size = px(size));
    cx.refresh_windows();
}

/// When a project was last opened, relative to `now`, in IntelliJ's
/// `DateFormatUtil.formatPrettyDate` style.
fn last_opened_text(then: u64, now: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let elapsed = now.saturating_sub(then);
    match elapsed {
        0..MINUTE => "Moments ago".to_owned(),
        MINUTE..HOUR => plural(elapsed / MINUTE, "minute"),
        HOUR..DAY => plural(elapsed / HOUR, "hour"),
        _ if elapsed / DAY == 1 => "Yesterday".to_owned(),
        _ if elapsed < 30 * DAY => plural(elapsed / DAY, "day"),
        _ if elapsed < 365 * DAY => plural(elapsed / (30 * DAY), "month"),
        _ => plural(elapsed / (365 * DAY), "year"),
    }
}

fn plural(count: u64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let text = *cx.ij_tokens().text();
        let border = cx.ij_tokens().separator().border_color();
        let page = match self.tab {
            WelcomeTab::Projects => self.projects_page(cx),
            WelcomeTab::Customize => self.customize_page(cx),
            WelcomeTab::Plugins => self.plugins_page(window, cx),
            WelcomeTab::Learn => self.learn_page(cx),
        };
        div()
            .id("welcome")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_run_action))
            .flex()
            .flex_row()
            .size_full()
            .bg(welcome.details_background())
            .text_color(text.foreground())
            .text_size(ui_font(0, cx))
            .child(self.side_panel(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .border_l_1()
                    .border_color(border)
                    .child(page),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::last_opened_text;

    #[test]
    fn last_opened_reads_like_intellij() {
        let day = 24 * 60 * 60;
        assert_eq!(last_opened_text(100, 110), "Moments ago");
        assert_eq!(last_opened_text(0, 3 * 60), "3 minutes ago");
        assert_eq!(last_opened_text(0, day + 5), "Yesterday");
        assert_eq!(last_opened_text(0, 5 * day), "5 days ago");
        assert_eq!(last_opened_text(0, 70 * day), "2 months ago");
    }
}
