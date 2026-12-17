//! UI integration tests of the `UiNode` to element mapping, without a
//! plugin: the view is driven with hand-built trees.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Role, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use plugin_host::{ToolWindow, ToolWindowAnchor, UiEvent, UiKind, UiListItem, UiNode, UiTreeItem};
use plugin_ui::{PluginToolWindowEvent, PluginToolWindowView, node_element_id};

const KEY: &str = "sample/panel";

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
    });
}

fn id(node: &str) -> gpui_kit::ElementId {
    node_element_id(KEY, node)
}

fn text(id: &str, text: &str) -> UiNode {
    UiNode::new(
        id,
        UiKind::Text {
            text: text.to_owned().into(),
            muted: false,
            monospace: false,
        },
    )
}

fn input(value: &str) -> UiNode {
    UiNode::new(
        "name",
        UiKind::Input {
            value: value.to_owned().into(),
            placeholder: Some("Name".into()),
            enabled: true,
        },
    )
}

/// One node of every kind.
fn content(count: &str, name: &str) -> Arc<UiNode> {
    let buttons = UiNode::new("buttons", UiKind::Row { gap: 8, padding: 0 }).with_children(vec![
        UiNode::new(
            "increment",
            UiKind::Button {
                label: "Increment".into(),
                icon: Some("general/add".into()),
                primary: true,
                enabled: true,
            },
        ),
        UiNode::new(
            "disabled",
            UiKind::Button {
                label: "Disabled".into(),
                icon: None,
                primary: false,
                enabled: false,
            },
        ),
        UiNode::new(
            "logo",
            UiKind::Icon {
                icon: "general/add".into(),
            },
        ),
    ]);
    let list = UiNode::new(
        "files",
        UiKind::List {
            items: vec![
                UiListItem::new("a", "a.rs").with_icon(Some("fileTypes/rust".into())),
                UiListItem::new("b", "b.rs").with_secondary_text(Some("src".into())),
            ],
            selected: Some("a".into()),
        },
    );
    let tree = UiNode::new(
        "outline",
        UiKind::Tree {
            items: vec![
                UiTreeItem::new("module", None, "module").with_expanded(true),
                UiTreeItem::new("function", Some("module".into()), "function"),
                UiTreeItem::new("other", None, "other"),
            ],
            selected: None,
        },
    );
    Arc::new(
        UiNode::new(
            "root",
            UiKind::Column {
                gap: 8,
                padding: 12,
            },
        )
        .with_children(vec![
            text("count", count),
            UiNode::new(
                "caption",
                UiKind::Label {
                    text: "Name".into(),
                },
            ),
            buttons,
            UiNode::new("rule", UiKind::Separator),
            input(name),
            list,
            tree,
        ]),
    )
}

struct Fixture {
    window: AnyWindowHandle,
    view: Entity<PluginToolWindowView>,
    events: Rc<RefCell<Vec<(String, UiEvent)>>>,
}

impl Fixture {
    async fn open(cx: &mut TestAppContext) -> Self {
        setup(cx);
        let tool_window = ToolWindow::new(
            "sample",
            "panel",
            "Panel",
            "general/add",
            ToolWindowAnchor::Right,
        )
        .with_content(content("Clicked 0 times", "Ada"));
        let (window, view) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(640.), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| {
                        cx.new(|cx| PluginToolWindowView::new(&tool_window, window, cx))
                    },
                )
            })
            .await
            .expect("open test window");
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &PluginToolWindowEvent, _| {
                let PluginToolWindowEvent::Ui { node_id, event } = event else {
                    return;
                };
                sink.borrow_mut().push((node_id.to_string(), event.clone()));
            })
            .detach();
        });
        Self {
            window,
            view,
            events,
        }
    }

    fn take_events(&self) -> Vec<(String, UiEvent)> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    fn with_window<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
    ) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| f(window, cx))
            .unwrap();
        cx.run_until_parked();
        result
    }

    fn set_content(&self, content: Arc<UiNode>, cx: &mut TestAppContext) {
        let view = self.view.clone();
        self.with_window(cx, |window, cx| {
            view.update(cx, |view, cx| view.set_content(Some(content), window, cx));
            window.render_frame(cx);
        });
    }
}

#[gpui_kit::test]
async fn every_node_kind_renders_with_a_namespaced_id(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.with_window(cx, |window, cx| {
        window.render_frame(cx);
        let count = window.find(id("count"));
        assert_eq!(count.role(), Some(Role::Label));
        assert_eq!(count.label(), Some("Clicked 0 times"));
        assert_eq!(window.find(id("caption")).label(), Some("Name"));
        assert!(window.find(id("root")).visible());
        assert!(window.find(id("buttons")).visible());
        assert!(window.find(id("increment")).visible());
        assert_eq!(window.find(id("disabled")).disabled(), Some(true));
        assert_eq!(window.find(id("logo")).label(), Some("general/add"));
        assert_eq!(window.find(id("rule")).role(), Some(Role::Splitter));
        assert_eq!(window.find(id("name")).value(), Some("Ada"));
        assert_eq!(window.find(id("files")).role(), Some(Role::List));
        let row = window.find(id("files/a"));
        assert_eq!(row.label(), Some("a.rs"));
        assert_eq!(row.selected(), Some(true));
        assert_eq!(window.find(id("files/b")).selected(), Some(false));
        // The expanded tree row shows its child.
        let tree = window.within(id("outline"));
        assert!(tree.find("function").visible());
        assert!(tree.find("other").visible());
        // Layout follows the column: the count is above the buttons.
        assert!(
            window.find(id("count")).bounds().bottom() <= window.find(id("buttons")).bounds().top()
        );
    });
}

#[gpui_kit::test]
async fn buttons_report_clicks_unless_disabled(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.with_window(cx, |window, cx| {
        window.render_frame(cx);
        window.click(id("increment"), cx);
        window.click(id("disabled"), cx);
    });
    assert_eq!(
        fixture.take_events(),
        vec![("increment".to_owned(), UiEvent::Clicked)]
    );
}

#[gpui_kit::test]
async fn content_updates_rerender_text(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.set_content(content("Clicked 5 times", "Ada"), cx);
    fixture.with_window(cx, |window, _| {
        assert_eq!(window.find(id("count")).label(), Some("Clicked 5 times"));
    });
    assert!(fixture.take_events().is_empty());
}

#[gpui_kit::test]
async fn input_values_sync_both_ways_and_keep_focus(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.with_window(cx, |window, cx| {
        window.render_frame(cx);
        window.click(id("name"), cx);
        window.input("x", cx);
        assert_eq!(window.find(id("name")).value(), Some("Adax"));
    });
    assert_eq!(
        fixture.take_events(),
        vec![("name".to_owned(), UiEvent::InputChanged("Adax".into()))]
    );

    // A stale tree (the plugin has not seen "Adax" yet) leaves the field
    // alone, and so does the echo.
    fixture.set_content(content("Clicked 0 times", "Ada"), cx);
    fixture.with_window(cx, |window, cx| {
        window.input("y", cx);
    });
    assert_eq!(
        fixture.take_events(),
        vec![("name".to_owned(), UiEvent::InputChanged("Adaxy".into()))]
    );
    fixture.set_content(content("Clicked 0 times", "Adax"), cx);
    fixture.set_content(content("Clicked 0 times", "Adaxy"), cx);
    fixture.with_window(cx, |window, _| {
        let name = window.find(id("name"));
        assert_eq!(name.value(), Some("Adaxy"));
        assert_eq!(name.focused(), Some(true));
    });

    // A value the field never reported is the plugin's: it replaces the
    // text, without echoing a change back, and focus stays.
    fixture.set_content(content("Clicked 0 times", "Bob"), cx);
    fixture.with_window(cx, |window, cx| {
        let name = window.find(id("name"));
        assert_eq!(name.value(), Some("Bob"));
        assert_eq!(name.focused(), Some(true));
        window.press("enter", cx);
    });
    assert_eq!(
        fixture.take_events(),
        vec![("name".to_owned(), UiEvent::InputSubmitted("Bob".into()))]
    );
    let state = fixture
        .view
        .read_with(cx, |view, _| view.input_state("name").cloned());
    assert!(state.is_some());
}

#[gpui_kit::test]
async fn lists_select_and_activate_rows(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.with_window(cx, |window, cx| {
        window.render_frame(cx);
        window.click(id("files/b"), cx);
        assert_eq!(window.find(id("files/b")).selected(), Some(true));
        assert_eq!(window.find(id("files/a")).selected(), Some(false));
        window.press("up", cx);
        window.press("enter", cx);
    });
    assert_eq!(
        fixture.take_events(),
        vec![
            ("files".to_owned(), UiEvent::Selected("b".into())),
            ("files".to_owned(), UiEvent::Selected("a".into())),
            ("files".to_owned(), UiEvent::Activated("a".into())),
        ]
    );
}

#[gpui_kit::test]
async fn trees_report_selection_and_expansion(cx: &mut TestAppContext) {
    let fixture = Fixture::open(cx).await;
    fixture.with_window(cx, |window, cx| {
        window.render_frame(cx);
        window.within(id("outline")).click("function", cx);
    });
    // One update per input, as the platform delivers them: the tree reports
    // its selection when the update ends.
    for _ in 0..2 {
        fixture.with_window(cx, |window, cx| window.press("left", cx));
    }
    assert_eq!(
        fixture.take_events(),
        vec![
            ("outline".to_owned(), UiEvent::Selected("function".into())),
            ("outline".to_owned(), UiEvent::Selected("module".into())),
            ("outline".to_owned(), UiEvent::Collapsed("module".into())),
        ]
    );
    // Re-sending the plugin's unchanged tree does not undo the user's
    // collapse, nor report anything.
    fixture.set_content(content("Clicked 0 times", "Ada"), cx);
    fixture.with_window(cx, |window, _| {
        assert!(window.within(id("outline")).try_find("function").is_none());
    });
    assert!(fixture.take_events().is_empty());
}
