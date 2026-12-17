//! The `showcase` scene: every `ij-ui` component, in realistic states.
//!
//! The scene is laid out like the IDE: a main toolbar, the left stripe, a
//! Project tool window, the editor island with its tabs, a Run tool window,
//! and the status bar. The editor island holds a gallery of the remaining
//! components with their hover, pressed, selected, and disabled states
//! pinned through props.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, IntoElement, SharedString, Window, div};
use ij_assets::{IconSize, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{
    ActionButton, EditorTab, EditorTabStrip, HeaderTab, Highlight, IjTooltip, Island, IslandKind,
    IslandsFrame, JbPopup, LazyTree, ListRow, PopupList, PopupListRow, SearchField, Separator,
    StatusBarWidget, StripeButton, StripeSide, ToolWindowHeader, ToolbarButton, TreeDelegate,
    TreeNode, TreeRow, TreeState,
};

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| Showcase::new(window, cx)).into()
}

/// A small, fixed project tree.
struct DemoTree;

const TREE: &[(&str, &[&str])] = &[
    (
        "intelicraft",
        &["crates", "docs", "Cargo.toml", "README.md"],
    ),
    ("crates", &["app", "ij-ui", "snapshot"]),
    ("ij-ui", &["src", "Cargo.toml#ij-ui"]),
    ("src", &["lib.rs", "tree.rs", "row.rs", "popup.rs"]),
    ("app", &[]),
    ("snapshot", &[]),
    ("docs", &[]),
];

impl TreeDelegate for DemoTree {
    type NodeId = SharedString;

    fn roots(&self, _: &App) -> Vec<SharedString> {
        vec!["intelicraft".into(), "External Libraries".into()]
    }

    fn children(&self, node: &SharedString, _: &App) -> Vec<SharedString> {
        TREE.iter()
            .find(|(name, _)| *name == node.as_ref())
            .map(|(_, children)| children.iter().map(|child| (*child).into()).collect())
            .unwrap_or_default()
    }

    fn is_expandable(&self, node: &SharedString, _: &App) -> bool {
        node.as_ref() == "External Libraries" || TREE.iter().any(|(name, _)| *name == node.as_ref())
    }

    fn node(&self, node: &SharedString, cx: &App) -> TreeNode {
        let label = node.split('#').next().unwrap_or(node).to_owned();
        let icon = if label.ends_with(".rs") {
            icons::file_types::TEXT
        } else if label.ends_with(".toml") {
            icons::file_types::TOML
        } else if label.ends_with(".md") {
            icons::file_types::MARKDOWN
        } else if label == "External Libraries" {
            icons::nodes::LIBRARY
        } else if label == "intelicraft" {
            icons::nodes::MODULE
        } else {
            icons::nodes::FOLDER
        };
        let node_view = TreeNode::new(label.clone()).icon(icon);
        let _ = cx;
        if label == "intelicraft" {
            node_view.secondary("~/projects/intelicraft")
        } else {
            node_view
        }
    }
}

struct Showcase {
    tree: Entity<TreeState<DemoTree>>,
    search_empty: Entity<InputState>,
    search_filled: Entity<InputState>,
    tooltip: Entity<IjTooltip>,
}

impl Showcase {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| {
            let mut state = TreeState::new(DemoTree, cx);
            for node in ["intelicraft", "crates", "ij-ui", "src"] {
                state.expand(&node.into(), cx);
            }
            state.select(&"tree.rs".into(), cx);
            state
        });
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        let search_empty = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let search_filled = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Search");
            state.set_value("islands", window, cx);
            state
        });
        let tooltip = cx.new(|_| IjTooltip::new("Run 'intelicraft'").shortcut("Shift+F10"));
        Self {
            tree,
            search_empty,
            search_filled,
            tooltip,
        }
    }

    fn main_toolbar(&self, cx: &App) -> impl IntoElement {
        let tokens = cx.ij_tokens().main_toolbar();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.height(), cx))
            .bg(tokens.background())
            .px(ij_px(tokens.dropdown_insets().right, cx))
            .gap(ij_px(cx.ij_tokens().island().empty_gap(), cx))
            .child(ToolbarButton::icon("main-menu", icons::general::MENU).tooltip("Main Menu"))
            .child(
                ToolbarButton::widget("project-widget", "intelicraft")
                    .leading_icon(icons::nodes::IDEA_PROJECT, IconSize::Toolbar),
            )
            .child(
                ToolbarButton::widget("vcs-widget", "main")
                    .leading_icon(icons::toolwindows::VCS, IconSize::Small)
                    .highlight(Highlight::Hovered),
            )
            .child(div().flex_1())
            .child(
                ToolbarButton::widget("run-config", "intelicraft")
                    .leading_icon(icons::file_types::TEXT, IconSize::Small),
            )
            .child(ToolbarButton::icon("run", icons::run::RUN).tooltip("Run"))
            .child(ToolbarButton::icon("debug", icons::run::DEBUG).tooltip("Debug"))
            .child(
                ToolbarButton::icon("more-run", icons::general::MORE_VERTICAL)
                    .highlight(Highlight::Pressed),
            )
            .child(
                div()
                    .h_5()
                    .child(Separator::vertical().color(tokens.separator_color())),
            )
            .child(ToolbarButton::icon(
                "search-everywhere",
                icons::general::SEARCH,
            ))
            .child(ToolbarButton::icon("settings", icons::general::SETTINGS))
    }

    fn stripe(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                StripeButton::new("stripe-project", icons::toolwindows::PROJECT, "Project")
                    .focused(true),
            )
            .child(StripeButton::new(
                "stripe-commit",
                icons::toolwindows::COMMIT,
                "Commit",
            ))
            .child(
                StripeButton::new(
                    "stripe-structure",
                    icons::toolwindows::STRUCTURE,
                    "Structure",
                )
                .highlight(Highlight::Hovered),
            )
            .child(StripeButton::new(
                "stripe-more",
                icons::general::MORE_HORIZONTAL,
                "More",
            ))
            .child(div().flex_1())
            .child(StripeButton::new("stripe-run", icons::toolwindows::RUN, "Run").open(true))
            .child(StripeButton::new(
                "stripe-terminal",
                icons::toolwindows::PROBLEMS,
                "Problems",
            ))
            .child(StripeButton::new(
                "stripe-vcs",
                icons::toolwindows::VCS,
                "Git",
            ))
    }

    fn right_stripe(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                StripeButton::new(
                    "stripe-notifications",
                    icons::toolwindows::NOTIFICATIONS,
                    "Notifications",
                )
                .side(StripeSide::Right),
            )
            .child(
                StripeButton::new("stripe-learn", icons::toolwindows::LEARN, "Learn")
                    .side(StripeSide::Right),
            )
    }

    fn project_window(&self, cx: &App) -> impl IntoElement {
        let header_actions = [
            ActionButton::new("project-locate", icons::general::LOCATE)
                .tooltip("Select Opened File"),
            ActionButton::new("project-expand", icons::general::EXPAND_ALL).tooltip("Expand All"),
            ActionButton::new("project-options", icons::general::MORE_VERTICAL).tooltip("Options"),
            ActionButton::new("project-hide", icons::general::HIDE).tooltip("Hide"),
        ];
        let _ = cx;
        Island::new(IslandKind::ToolWindow)
            .w_80()
            .h_full()
            .child(
                header_actions.into_iter().fold(
                    ToolWindowHeader::new("project-header", "Project")
                        .title_dropdown(true)
                        .active(true),
                    ToolWindowHeader::action,
                ),
            )
            .child(div().flex_1().min_h_0().child(LazyTree::new(&self.tree)))
    }

    fn editor(&self, cx: &App) -> impl IntoElement {
        let tabs = EditorTabStrip::new("editor-tabs")
            .tab(EditorTab::new("tab-lib", "lib.rs").icon(icons::file_types::TEXT))
            .tab(
                EditorTab::new("tab-tree", "tree.rs")
                    .icon(icons::file_types::TEXT)
                    .selected(true),
            )
            .tab(
                EditorTab::new("tab-row", "row.rs")
                    .icon(icons::file_types::TEXT)
                    .hovered(true),
            )
            .tab(
                EditorTab::new("tab-cargo", "Cargo.toml")
                    .icon(icons::file_types::TOML)
                    .modified(true)
                    .name_color(cx.ij_tokens().text().link_foreground()),
            )
            .tab(
                EditorTab::new("tab-readme", "README.md")
                    .icon(icons::file_types::MARKDOWN)
                    .pinned(true),
            )
            .trailing(
                ActionButton::new("editor-tabs-more", icons::general::MORE_VERTICAL)
                    .tooltip("Show Hidden Tabs"),
            );
        Island::new(IslandKind::Editor)
            .flex_1()
            .min_w_0()
            .h_full()
            .child(tabs)
            .child(self.gallery(cx))
    }

    fn section(title: &'static str, cx: &App) -> impl IntoElement {
        div()
            .text_color(cx.ij_tokens().text().info_foreground())
            .child(title)
    }

    fn gallery(&self, cx: &App) -> impl IntoElement {
        let text = cx.ij_tokens().text();
        let tool_window_bg = cx.ij_tokens().tool_window().background();
        let list_bg = cx.ij_tokens().list().background();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .text_color(text.foreground())
            .child(Self::section(
                "Action buttons: rest, hover, pressed, selected, disabled, 20px",
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(ActionButton::new("ab-rest", icons::general::REFRESH).tooltip("Refresh"))
                    .child(
                        ActionButton::new("ab-hover", icons::general::COLLAPSE_ALL)
                            .highlight(Highlight::Hovered),
                    )
                    .child(
                        ActionButton::new("ab-pressed", icons::general::FILTER)
                            .highlight(Highlight::Pressed),
                    )
                    .child(
                        ActionButton::new("ab-selected", icons::general::SHOW_AS_TREE)
                            .selected(true),
                    )
                    .child(ActionButton::new("ab-disabled", icons::run::STOP).disabled(true))
                    .child(
                        ActionButton::new("ab-large", icons::general::SETTINGS)
                            .icon_size(IconSize::Toolbar)
                            .highlight(Highlight::Hovered),
                    )
                    .child(div().w_4())
                    .child(self.tooltip.clone()),
            )
            .child(Self::section("Search fields and separators", cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(div().w_64().child(SearchField::new(&self.search_empty)))
                    .child(div().h_6().child(Separator::vertical()))
                    .child(div().w_64().child(SearchField::new(&self.search_filled))),
            )
            .child(Separator::horizontal())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .w_80()
                            .child(Self::section("List and tree rows", cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .p_1()
                                    .rounded_md()
                                    .bg(list_bg)
                                    .child(
                                        ListRow::new("row-rest", "Rest").icon(icons::nodes::CLASS),
                                    )
                                    .child(
                                        ListRow::new("row-hover", "Hovered")
                                            .icon(icons::nodes::INTERFACE)
                                            .hovered(true),
                                    )
                                    .child(
                                        ListRow::new("row-selected", "Selected, focused")
                                            .icon(icons::nodes::METHOD)
                                            .secondary("ij_ui::row")
                                            .selected(true),
                                    )
                                    .child(
                                        ListRow::new("row-inactive", "Selected, unfocused")
                                            .icon(icons::nodes::FIELD)
                                            .selected(true)
                                            .focused(false),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .p_1()
                                    .rounded_md()
                                    .bg(tool_window_bg)
                                    .child(
                                        TreeRow::new("tr-root", "speed_search")
                                            .icon(icons::nodes::FOLDER)
                                            .expandable(true)
                                            .expanded(true)
                                            .matches(std::iter::once(6..12)),
                                    )
                                    .child(
                                        TreeRow::new("tr-child", "search_field.rs")
                                            .icon(icons::file_types::TEXT)
                                            .depth(1)
                                            .matches(std::iter::once(0..6))
                                            .selected(true),
                                    )
                                    .child(
                                        TreeRow::new("tr-closed", "tests")
                                            .icon(icons::nodes::TEST_ROOT)
                                            .depth(1)
                                            .expandable(true),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(Self::section("Popup", cx))
                            .child(
                                JbPopup::new().w_72().title("Recent Files").child(
                                    PopupList::new()
                                        .child(
                                            PopupListRow::new("popup-tree", "tree.rs")
                                                .icon(icons::file_types::TEXT),
                                        )
                                        .child(
                                            PopupListRow::new("popup-row", "row.rs")
                                                .icon(icons::file_types::TEXT)
                                                .selected(true),
                                        )
                                        .child(
                                            PopupListRow::new("popup-cargo", "Cargo.toml")
                                                .icon(icons::file_types::TOML),
                                        )
                                        .child(
                                            PopupListRow::new("popup-find", "Find in Files…")
                                                .icon(icons::toolwindows::FIND)
                                                .shortcut("Ctrl+Shift+F"),
                                        )
                                        .child(
                                            PopupListRow::new("popup-disabled", "Unavailable")
                                                .disabled(true),
                                        ),
                                ),
                            ),
                    ),
            )
    }

    fn run_window(&self, cx: &App) -> impl IntoElement {
        Island::new(IslandKind::ToolWindow)
            .w_full()
            .h_40()
            .flex_none()
            .child(
                ToolWindowHeader::new("run-header", "Run")
                    .tab(HeaderTab::new("run-app", "intelicraft").selected(true))
                    .tab(HeaderTab::new("run-tests", "ij-ui tests").hovered(true))
                    .action(ActionButton::new(
                        "run-options",
                        icons::general::MORE_VERTICAL,
                    ))
                    .action(ActionButton::new("run-hide", icons::general::HIDE)),
            )
            .child(
                div()
                    .px_3()
                    .font_family(ij_assets::EDITOR_FONT_FAMILY)
                    .text_color(cx.ij_tokens().text().foreground())
                    .child("Finished dev profile [optimized + debuginfo] target(s)"),
            )
    }

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let tokens = cx.ij_tokens().status_bar();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .bg(tokens.background())
            .px(ij_px(tokens.horizontal_padding(), cx))
            .child(StatusBarWidget::new("sb-path").text("intelicraft › crates › ij-ui › tree.rs"))
            .child(div().flex_1())
            .child(
                StatusBarWidget::new("sb-position")
                    .text("214:31")
                    .highlight(Highlight::Hovered),
            )
            .child(StatusBarWidget::new("sb-separator").text("LF"))
            .child(StatusBarWidget::new("sb-encoding").text("UTF-8"))
            .child(StatusBarWidget::new("sb-indent").text("4 spaces"))
            .child(StatusBarWidget::new("sb-lock").icon(icons::general::UNLOCKED))
    }
}

impl Render for Showcase {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.main_window().background())
            .font_family(ij_assets::UI_FONT_FAMILY)
            .child(self.main_toolbar(cx))
            .child(
                IslandsFrame::new()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.stripe())
                    .child(self.project_window(cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ij_px(tokens.island().border_width(), cx))
                            .child(self.editor(cx))
                            .child(self.run_window(cx)),
                    )
                    .child(self.right_stripe()),
            )
            .child(self.status_bar(cx))
    }
}
