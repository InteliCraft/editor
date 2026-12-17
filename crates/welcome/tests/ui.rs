//! UI integration tests of the Welcome screen.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use actions::RunAction;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Action as _, AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use ij_theme::{ActiveIjTheme as _, IjThemeKind};
use project::{RecentProject, RecentProjects};
use welcome::{WelcomeEvent, WelcomeTab, WelcomeView};

async fn open(
    cx: &mut TestAppContext,
    projects: Vec<RecentProject>,
) -> (
    AnyWindowHandle,
    Entity<WelcomeView>,
    Rc<RefCell<Vec<WelcomeEvent>>>,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        welcome::init(cx);
        cx.set_global(RecentProjects::in_memory(projects));
    });
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1000.), px(700.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| WelcomeView::new(window, cx)),
            )
        })
        .await
        .expect("open test window");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &WelcomeEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.run_until_parked();
    (window, view, events)
}

#[gpui_kit::test]
async fn clicking_a_recent_project_opens_it(cx: &mut TestAppContext) {
    let projects = vec![
        RecentProject::new("/work/alpha", "alpha", 200),
        RecentProject::new("/work/beta", "beta", 100),
    ];
    let (window, view, events) = open(cx, projects).await;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("recent-project:/work/beta", cx);
    })
    .unwrap();
    assert_eq!(
        *events.borrow(),
        [WelcomeEvent::OpenProject(PathBuf::from("/work/beta"))]
    );

    // The search filters the list.
    // Manage Recent Projects focuses the search field.
    cx.update_window(window, |_, window, cx| {
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.dispatch_action(RunAction::new("ManageRecentProjects").boxed_clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.input("alp", cx))
        .unwrap();
    cx.run_until_parked();
    let names: Vec<String> = view.read_with(cx, |view, cx| {
        view.visible_projects(cx)
            .iter()
            .map(|project| project.name().to_owned())
            .collect()
    });
    assert_eq!(names, ["alpha"]);
}

#[gpui_kit::test]
async fn new_project_button_and_empty_state(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Vec::new()).await;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("welcome-new-project").is_none());
        window.click("welcome-empty-new-project", cx);
    })
    .unwrap();
    assert_eq!(*events.borrow(), [WelcomeEvent::NewProject]);
}

#[gpui_kit::test]
async fn the_theme_picker_switches_the_theme(cx: &mut TestAppContext) {
    let (window, view, _) = open(cx, Vec::new()).await;
    assert_eq!(
        cx.update(|cx| cx.ij_theme().kind()),
        IjThemeKind::IslandsDark
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("welcome-tab-Customize", cx);
    })
    .unwrap();
    assert_eq!(
        view.read_with(cx, |view, _| view.tab()),
        WelcomeTab::Customize
    );
    cx.update_window(window, |_, window, cx| {
        window.click("welcome-theme", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.ij_theme().kind()),
        IjThemeKind::IslandsLight
    );
}
