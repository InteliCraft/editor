//! UI integration tests of [`ConsoleView`] and a detached [`TerminalView`]
//! in a headless window.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Focusable as _, Render, TestAppContext,
    Window, WindowBounds, WindowOptions, point, px, size,
};
use terminal::{ConsoleView, TerminalView};

fn init(cx: &mut TestAppContext) {
    // The engine threads wake the executor.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
    });
}

async fn open<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let (handle, view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(640.), px(240.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| build(window, cx)),
            )
        })
        .await
        .expect("open the test window");
    (handle, view)
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

async fn screen_contains(cx: &mut TestAppContext, view: &Entity<TerminalView>, needle: &str) {
    let found = view.update(cx, |view, _| view.when_screen_contains(needle));
    let (expired, timeout) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(15));
        let _ = expired.send(());
    });
    match select(found, timeout).await {
        Either::Left((result, _)) => result.expect("the view is alive"),
        Either::Right(_) => panic!("timed out waiting for {needle:?}"),
    }
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn a_console_shows_output_and_forwards_typed_lines(cx: &mut TestAppContext) {
    init(cx);
    let (window, console) = open(cx, ConsoleView::new).await;
    let grid = console.read_with(cx, |console, _| console.grid().clone());
    let typed = Rc::new(RefCell::new(Vec::<String>::new()));

    console.update(cx, |console, cx| {
        console.feed_stdout(b"\x1b[32mcompiled\x1b[0m\nrunning\n", cx);
        console.feed_stderr(b"warning: careful\n", cx);
        console.print_system("\nProcess finished with exit code 0\n", cx);
    });
    win(cx, window, |window, cx| window.render_frame(cx));
    screen_contains(cx, &grid, "Process finished with exit code 0").await;
    let screen = console.read_with(cx, |console, cx| console.screen_text(cx));
    assert!(
        screen.starts_with("compiled\nrunning\nwarning: careful\n\nProcess finished"),
        "{screen:?}"
    );
    // The transcript has no escape sequences.
    assert_eq!(
        console.read_with(cx, |console, _| console.text()),
        "compiled\nrunning\nwarning: careful\n\nProcess finished with exit code 0\n"
    );

    // Without an input handler the console is read-only.
    win(cx, window, |window, cx| {
        let focus = console.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.render_frame(cx);
        window.input("ignored", cx);
    });
    cx.run_until_parked();
    assert!(typed.borrow().is_empty());

    // With one, a typed line is echoed and forwarded on Enter.
    console.update(cx, |console, cx| {
        let typed = typed.clone();
        console.set_input_handler(
            move |bytes, _| {
                typed
                    .borrow_mut()
                    .push(String::from_utf8_lossy(bytes).into_owned());
            },
            cx,
        );
    });
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("yex", cx);
        window.press("backspace", cx);
        window.input("s", cx);
    });
    cx.run_until_parked();
    assert!(typed.borrow().is_empty(), "nothing is sent before Enter");
    win(cx, window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(*typed.borrow(), ["yes\n"]);
    screen_contains(cx, &grid, "\nyes\n").await;

    console.update(cx, |console, cx| console.clear(cx));
    console.update(cx, |console, cx| console.feed_stdout(b"again\n", cx));
    screen_contains(cx, &grid, "again").await;
    let screen = console.read_with(cx, |console, cx| console.screen_text(cx));
    assert!(screen.starts_with("again\n"), "{screen:?}");
    assert_eq!(
        console.read_with(cx, |console, _| console.text()),
        "again\n"
    );
}

#[gpui_kit::test]
async fn a_grid_fits_its_bounds_and_selects_with_the_mouse(cx: &mut TestAppContext) {
    init(cx);
    let (window, view) = open(cx, TerminalView::detached).await;
    view.read_with(cx, |view, _| view.feed(b"hello world\r\nsecond line"));
    win(cx, window, |window, cx| window.render_frame(cx));
    screen_contains(cx, &view, "second line").await;
    // 640x240 minus the insets, on 8x17 cells of JetBrains Mono 13.
    let (cols, rows) = view.read_with(cx, |view, _| view.grid_size());
    assert!((70..=80).contains(&cols), "{cols} columns");
    assert!((10..=16).contains(&rows), "{rows} rows");
    assert!(!view.read_with(cx, |view, _| view.has_selection()));

    // Dragging over "world" selects it; Ctrl+Shift+C copies it.
    win(cx, window, |window, cx| {
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.render_frame(cx);
        let origin = window.find("terminal").bounds().origin;
        // The grid starts at the terminal insets (13, 6); cells are 8px wide.
        let cell = |col: f32| origin + point(px(13. + 8. * col + 2.), px(6. + 8.));
        window.drag(cell(6.), cell(10.), cx);
        window.press("ctrl-shift-c", cx);
    });
    // Commands and events keep their order: once this marker shows, the
    // copy has been answered.
    view.read_with(cx, |view, _| view.feed(b"\r\nmarker"));
    screen_contains(cx, &view, "marker").await;
    assert!(view.read_with(cx, |view, _| view.has_selection()));
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("world"));
}
