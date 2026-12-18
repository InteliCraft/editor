//! The notification model and the Notifications tool window.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use workspace::{
    NOTIFICATIONS_TOOL_WINDOW, Notification, NotificationCenter, NotificationKind,
    NotificationsView, ProjectInfo, Workspace,
};

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        workspace::init(cx);
    });
}

async fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    let (handle, workspace) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1280.), px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Workspace::new(
                            ProjectInfo::new("intelicraft", "/tmp/intelicraft-test"),
                            None,
                            window,
                            cx,
                        )
                    })
                },
            )
        })
        .await
        .expect("open test window");
    let descriptor = cx.read(|cx| NotificationsView::tool_window(&workspace, cx));
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.register_tool_window(descriptor, window, cx)
        });
    })
    .unwrap();
    (handle, workspace)
}

fn win<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap()
}

#[gpui_kit::test]
fn the_center_keeps_order_read_state_and_clears(cx: &mut TestAppContext) {
    let center = cx.new(|_| NotificationCenter::new());
    let (first, second) = center.update(cx, |center, cx| {
        let first = center.add(
            Notification::info("Pushed", "1 commit").with_timestamp(10),
            cx,
        );
        let second = center.add(Notification::error("Push failed", "rejected"), cx);
        (first, second)
    });
    center.read_with(cx, |center, _| {
        let ids: Vec<_> = center.entries().iter().map(|entry| entry.id()).collect();
        assert_eq!(ids, vec![second, first], "newest first");
        assert_eq!(center.entries()[1].notification().timestamp(), 10);
        assert!(center.entries()[0].notification().timestamp() > 10);
        assert_eq!(center.unread_count(), 2);
        assert_eq!(center.unread_kind(), Some(NotificationKind::Error));
    });

    // Opening the panel reads everything; the items stay highlighted until
    // it closes. Arrivals while it is open are read at once.
    center.update(cx, |center, cx| {
        center.set_panel_visible(true, cx);
        center.add(Notification::warning("Slow", ""), cx);
    });
    center.read_with(cx, |center, _| {
        assert_eq!(center.unread_count(), 0);
        assert_eq!(center.unread_kind(), None);
        assert!(center.entries().iter().all(|entry| entry.is_fresh()));
    });
    center.update(cx, |center, cx| center.set_panel_visible(false, cx));
    center.read_with(cx, |center, _| {
        assert!(center.entries().iter().all(|entry| !entry.is_fresh()));
    });

    center.update(cx, |center, cx| center.remove(first, cx));
    center.read_with(cx, |center, _| assert_eq!(center.entries().len(), 2));
    center.update(cx, |center, cx| center.clear(cx));
    center.read_with(cx, |center, _| assert!(center.is_empty()));
}

#[gpui_kit::test]
async fn notify_records_and_opening_the_window_reads(cx: &mut TestAppContext) {
    setup(cx);
    let (handle, workspace) = open(cx).await;
    win(cx, handle, |window, cx| {
        workspace::notify(
            window,
            Notification::info("Commit", "1 file committed: Fix the build"),
            cx,
        );
        window.render_frame(cx);
    });
    let center = cx.read(|cx| workspace.read(cx).notifications().clone());
    center.read_with(cx, |center, _| {
        assert_eq!(center.entries().len(), 1);
        assert_eq!(center.unread_count(), 1);
    });
    // The stripe button carries the badge while there is something unread.
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("stripe-Notifications", cx);
        window.render_frame(cx);
    });
    let visible = cx.read(|cx| {
        workspace
            .read(cx)
            .tool_windows()
            .read(cx)
            .is_visible(NOTIFICATIONS_TOOL_WINDOW)
    });
    assert!(visible);
    center.read_with(cx, |center, _| assert_eq!(center.unread_count(), 0));

    // Clear all empties the window.
    win(cx, handle, |window, cx| {
        window.click("notifications-clear-all", cx);
    });
    center.read_with(cx, |center, _| assert!(center.is_empty()));
}
