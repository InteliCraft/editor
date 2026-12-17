//! UI integration tests: real components in headless windows driven through
//! native pointer and keyboard events.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _,
    IntoElement, Modifiers, ParentElement as _, Render, Role, SharedString, Styled as _,
    Subscription, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use ij_assets::icons;
use ij_ui::{
    ActionButton, EditorTab, EditorTabStrip, LazyTree, StatusBarWidget, ToolWindowHeader,
    ToolbarButton, TreeDelegate, TreeEvent, TreeNode, TreeState,
};

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
    });
}

async fn open<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(800.), px(600.)),
                ))),
                ..Default::default()
            },
            cx,
            move |window, cx| cx.new(|cx| build(window, cx)),
        )
    })
    .await
    .expect("open test window")
}

struct Buttons {
    clicks: Rc<Cell<usize>>,
    disabled_clicks: Rc<Cell<usize>>,
    tab_clicks: Rc<Cell<usize>>,
    closes: Rc<Cell<usize>>,
}

impl Render for Buttons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        let disabled = self.disabled_clicks.clone();
        let tab_clicks = self.tab_clicks.clone();
        let closes = self.closes.clone();
        let toolbar_clicks = self.clicks.clone();
        let widget_clicks = self.clicks.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                ActionButton::new("refresh", icons::general::REFRESH)
                    .tooltip("Refresh")
                    .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
            )
            .child(
                ActionButton::new("stop", icons::run::STOP)
                    .disabled(true)
                    .on_click(move |_, _, _| disabled.set(disabled.get() + 1)),
            )
            .child(
                ToolbarButton::icon("run", icons::run::RUN)
                    .on_click(move |_, _, _| toolbar_clicks.set(toolbar_clicks.get() + 1)),
            )
            .child(
                StatusBarWidget::new("encoding")
                    .text("UTF-8")
                    .on_click(move |_, _, _| widget_clicks.set(widget_clicks.get() + 1)),
            )
            .child(
                EditorTabStrip::new("tabs").tab(
                    EditorTab::new("tab-main", "main.rs")
                        .selected(true)
                        .on_click(move |_, _, _| tab_clicks.set(tab_clicks.get() + 1))
                        .on_close(move |_, _, _| closes.set(closes.get() + 1)),
                ),
            )
    }
}

#[gpui_kit::test]
async fn buttons_fire_their_click_handlers(cx: &mut TestAppContext) {
    setup(cx);
    let clicks = Rc::new(Cell::new(0));
    let disabled_clicks = Rc::new(Cell::new(0));
    let tab_clicks = Rc::new(Cell::new(0));
    let closes = Rc::new(Cell::new(0));
    let (handle, _) = open(cx, {
        let (clicks, disabled_clicks, tab_clicks, closes) = (
            clicks.clone(),
            disabled_clicks.clone(),
            tab_clicks.clone(),
            closes.clone(),
        );
        move |_, _| Buttons {
            clicks,
            disabled_clicks,
            tab_clicks,
            closes,
        }
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("refresh", cx);
        assert_eq!(clicks.get(), 1);
        window.click("run", cx);
        assert_eq!(clicks.get(), 2);
        window.click("encoding", cx);
        assert_eq!(clicks.get(), 3);

        window.click("stop", cx);
        assert_eq!(disabled_clicks.get(), 0, "a disabled button ignores clicks");

        window.click("tab-main", cx);
        assert_eq!((tab_clicks.get(), closes.get()), (1, 0));
        window.within("tab-main").click("close", cx);
        assert_eq!(
            (tab_clicks.get(), closes.get()),
            (1, 1),
            "the close button does not activate the tab"
        );
    })
    .unwrap();
}

struct ActionHost;

impl Render for ActionHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_action(actions::handle_run_action)
            .child(ActionButton::new("settings", icons::general::SETTINGS).action("ShowSettings"))
    }
}

#[gpui_kit::test]
async fn an_action_button_dispatches_its_action(cx: &mut TestAppContext) {
    setup(cx);
    let runs = Rc::new(Cell::new(0));
    cx.update({
        let runs = runs.clone();
        |cx| {
            actions::ActionRegistry::global_mut(cx)
                .on_run("ShowSettings", move |_, _| runs.set(runs.get() + 1));
        }
    });
    let (handle, _) = open(cx, |_, _| ActionHost).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings", cx);
    })
    .unwrap();
    assert_eq!(runs.get(), 1);
}

/// `a` holds `a1` and `a2`; `a2` holds `a2x`; `b` is a leaf.
struct Delegate {
    loaded: Rc<Cell<usize>>,
}

impl TreeDelegate for Delegate {
    type NodeId = SharedString;

    fn roots(&self, _: &App) -> Vec<SharedString> {
        vec!["a".into(), "b".into()]
    }

    fn children(&self, node: &SharedString, _: &App) -> Vec<SharedString> {
        self.loaded.set(self.loaded.get() + 1);
        match node.as_ref() {
            "a" => vec!["a1".into(), "a2".into()],
            "a2" => vec!["a2x".into()],
            _ => Vec::new(),
        }
    }

    fn is_expandable(&self, node: &SharedString, _: &App) -> bool {
        matches!(node.as_ref(), "a" | "a2")
    }

    fn node(&self, node: &SharedString, _: &App) -> TreeNode {
        let label = match node.as_ref() {
            "a2x" => "Settings.kt",
            other => other,
        };
        TreeNode::new(label.to_owned())
    }
}

struct TreeHost {
    tree: Entity<TreeState<Delegate>>,
    events: Rc<std::cell::RefCell<Vec<TreeEvent<SharedString>>>>,
    _subscription: Subscription,
}

impl TreeHost {
    fn new(loaded: Rc<Cell<usize>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(Delegate { loaded }, cx));
        let events = Rc::new(std::cell::RefCell::new(Vec::new()));
        let subscription = cx.subscribe(&tree, {
            let events = events.clone();
            move |_, _, event: &TreeEvent<SharedString>, _| events.borrow_mut().push(event.clone())
        });
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        Self {
            tree,
            events,
            _subscription: subscription,
        }
    }
}

impl Render for TreeHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(LazyTree::new(&self.tree))
    }
}

fn visible(tree: &Entity<TreeState<Delegate>>, cx: &App) -> Vec<String> {
    tree.read(cx)
        .visible_nodes()
        .map(ToString::to_string)
        .collect()
}

fn selection(tree: &Entity<TreeState<Delegate>>, cx: &App) -> Vec<String> {
    tree.read(cx)
        .selection()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[gpui_kit::test]
async fn tree_keyboard_navigation_expands_lazily(cx: &mut TestAppContext) {
    setup(cx);
    let loaded = Rc::new(Cell::new(0));
    let (handle, host) = open(cx, {
        let loaded = loaded.clone();
        move |window, cx| TreeHost::new(loaded, window, cx)
    })
    .await;
    let tree = cx.update(|cx| host.read(cx).tree.clone());

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(visible(&tree, cx), ["a", "b"]);
        assert_eq!(loaded.get(), 0, "children load only on expansion");

        window.press("down", cx);
        assert_eq!(selection(&tree, cx), ["a"]);
        window.press("right", cx);
        assert_eq!(visible(&tree, cx), ["a", "a1", "a2", "b"]);
        window.press("right", cx);
        assert_eq!(
            selection(&tree, cx),
            ["a1"],
            "right on an expanded node enters it"
        );
        window.press("down", cx);
        window.press("enter", cx);
        assert_eq!(visible(&tree, cx), ["a", "a1", "a2", "a2x", "b"]);
        window.press("down", cx);
        window.press("enter", cx);
        assert_eq!(selection(&tree, cx), ["a2x"]);

        window.press("left", cx);
        assert_eq!(
            selection(&tree, cx),
            ["a2"],
            "left on a leaf goes to the parent"
        );
        window.press("left", cx);
        assert_eq!(visible(&tree, cx), ["a", "a1", "a2", "b"]);
        window.press("home", cx);
        window.press("left", cx);
        assert_eq!(visible(&tree, cx), ["a", "b"]);
    })
    .unwrap();

    let events = host.read_with(cx, |host, _| host.events.borrow().clone());
    assert!(events.contains(&TreeEvent::Activated("a2x".into())));
    assert!(events.contains(&TreeEvent::Expanded("a".into())));
    assert!(events.contains(&TreeEvent::Collapsed("a".into())));
}

#[gpui_kit::test]
async fn tree_mouse_selection_and_multi_select(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, host) = open(cx, |window, cx| {
        TreeHost::new(Rc::new(Cell::new(0)), window, cx)
    })
    .await;
    let tree = cx.update(|cx| host.read(cx).tree.clone());
    cx.update(|cx| tree.update(cx, |tree, cx| tree.expand(&"a".into(), cx)));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("a1", cx);
        assert_eq!(selection(&tree, cx), ["a1"]);

        let secondary = Modifiers::secondary_key(cx);
        window.click_with_modifiers("b", secondary, cx);
        assert_eq!(selection(&tree, cx), ["a1", "b"], "ctrl click adds");
        window.click_with_modifiers("a1", secondary, cx);
        assert_eq!(selection(&tree, cx), ["b"], "ctrl click removes");

        window.click("a", cx);
        window.click_with_modifiers("a2", Modifiers::shift(), cx);
        assert_eq!(
            selection(&tree, cx),
            ["a", "a1", "a2"],
            "shift click extends"
        );
        window.press("shift-down", cx);
        assert_eq!(selection(&tree, cx), ["a", "a1", "a2", "b"]);

        window.double_click("a", cx);
        assert_eq!(visible(&tree, cx), ["a", "b"], "double click toggles");

        window.right_click("b", cx);
        assert_eq!(selection(&tree, cx), ["b"]);
    })
    .unwrap();

    let events = host.read_with(cx, |host, _| host.events.borrow().clone());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TreeEvent::ContextMenu { node, .. } if node == "b"))
    );
}

#[gpui_kit::test]
async fn tree_speed_search_selects_and_highlights(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, host) = open(cx, |window, cx| {
        TreeHost::new(Rc::new(Cell::new(0)), window, cx)
    })
    .await;
    let tree = cx.update(|cx| host.read(cx).tree.clone());
    cx.update(|cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&"a".into(), cx);
            tree.expand(&"a2".into(), cx);
        })
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for key in ["s", "e", "t"] {
            window.press(key, cx);
        }
        assert_eq!(tree.read(cx).query(), "set");
        assert_eq!(selection(&tree, cx), ["a2x"]);
        assert_eq!(
            tree.read(cx).matches(&"a2x".into()),
            std::iter::once(0..3).collect::<Vec<_>>()
        );

        window.press("backspace", cx);
        assert_eq!(tree.read(cx).query(), "se");
        window.press("escape", cx);
        assert_eq!(tree.read(cx).query(), "");
        assert!(tree.read(cx).matches(&"a2x".into()).is_empty());
    })
    .unwrap();
}

struct HeaderWithMenus {
    title_built: Rc<Cell<usize>>,
    options_built: Rc<Cell<usize>>,
    title_clicks: Rc<Cell<usize>>,
}

impl Render for HeaderWithMenus {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let title_built = self.title_built.clone();
        let options_built = self.options_built.clone();
        let title_clicks = self.title_clicks.clone();
        div().size_full().child(
            ToolWindowHeader::new("header", "Project")
                // The toolbar shows while the tool window is in use.
                .active(true)
                .on_title_click(move |_, _, _| title_clicks.set(title_clicks.get() + 1))
                .title_menu(move |menu, _, _| {
                    title_built.set(title_built.get() + 1);
                    menu.item(PopupMenuItem::new("Project").checked(true))
                })
                .options_menu(move |menu, _, _| {
                    options_built.set(options_built.get() + 1);
                    menu.item(PopupMenuItem::new("Expand All"))
                })
                .action(ActionButton::new("hide", icons::general::HIDE).tooltip("Hide")),
        )
    }
}

#[gpui_kit::test]
async fn header_title_and_options_open_popup_menus(cx: &mut TestAppContext) {
    setup(cx);
    let title_built = Rc::new(Cell::new(0));
    let options_built = Rc::new(Cell::new(0));
    let title_clicks = Rc::new(Cell::new(0));
    let (handle, _) = open(cx, {
        let (title_built, options_built, title_clicks) = (
            title_built.clone(),
            options_built.clone(),
            title_clicks.clone(),
        );
        move |_, _| HeaderWithMenus {
            title_built,
            options_built,
            title_clicks,
        }
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_all_by_role(Role::Menu).is_empty());
        window.click("tool-window-options", cx);
        window.render_frame(cx);
        assert_eq!(options_built.get(), 1, "the options menu is built on open");
        assert_eq!(window.find_all_by_role(Role::Menu).len(), 1);
        assert!(window.try_find_by_label("Expand All").is_some());
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find_all_by_role(Role::Menu).is_empty(),
            "Escape closes the menu"
        );
        window.click("tool-window-title", cx);
        window.render_frame(cx);
        assert_eq!(title_clicks.get(), 1);
        assert_eq!(title_built.get(), 1, "the title menu is built on open");
        assert!(window.try_find_by_label("Project").is_some());
    })
    .unwrap();
}
